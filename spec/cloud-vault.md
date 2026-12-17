# Cloud Vault: a zero-knowledge password manager on Plugins v3

Cloud Vault is an opt-in Plugins v3 plugin (`extras/plugins/cloud-vault/`) and its sync service
(`apps/vault/`, deployed from `infra/vault/` on Hexclave). It stores logins, verification codes, cards,
addresses, secure notes and passkey records, encrypts them on the device with a key derived from the master
password, and syncs only ciphertext. This spec records what came before, the threat model, the cryptography,
the sync protocol, the session flow, how the plugin uses Plugins v3, and the deployment.

## 1. What came before

### Luke's password-manager work (`ardia-browser/ardia` #1111, #2971–#2982)

None of it is on `main`. #1111 and every part of the 16-part stack (#2971–#2982, and the later #4045–#4048)
closed unmerged; `docs/password-managers.md` (1,310 lines, at #2982's head) is the fullest record.

- **#1111** filled logins from 1Password (`op`), Bitwarden (`bw`) and Proton Pass (`pass-cli`) by driving each
  vendor's CLI from native Swift (`VaultProvider` + `VaultRegistry`, serialized through a `VaultBroker` actor
  with one lane per manager). Secrets reached CLIs through the environment or stdin, never argv; Touch ID gated
  fills; saving honoured only trusted submits.
- **#2971 (1/16) building blocks**: a sealed store and key ring, origin matching on the full Public Suffix List,
  TOTP parsing, a WebAuthn codec, an EFF-wordlist generator, the iCloud file format and a hardened command runner.
- **#2972 (2/16) engine**: `VaultBroker` with fill, items, edit, lock, sign-in, store, TOTP and prefetch, the
  sealed cache and auto-lock policy. **#2973 (3/16)** put the three CLIs in-tree (later moved to plugins).
- **#2974–#2977 (4–7/16)**: UI kit, JS state (`ardia | none | plugin:<name>` per profile), a five-event page
  channel whose key badge is drawn natively above the web view (rects from the page clamped as untrusted), the
  ⌘\ fill menu and the save popover. Nothing fills on page load.
- **#2978 (8/16) TOTP**: QR or setup key to `otpauth://`, kept native under a random token; SHA-1/256/512,
  6–8 digits, 5–300 s, HOTP refused, at least 80 bits of secret for a new code.
- **#2979–#2982 (9–12/16)**: settings, passkeys (ES256, `none` attestation, Touch ID per use), Addresses and
  Cards (card numbers typed natively, never in JS), and the docs.

Lessons Cloud Vault keeps: secrets never reach page JS beyond the field they fill; https only (http on
loopback); match tiers exact › same host › `www` › registrable domain, never across a public suffix; every
lock wipes captured logins; clipboard copies expire; a reply that doesn't parse is an error, never an empty
vault; the server's copy can be stale or hostile, so merges are by stamp, never blind replaces.

### The Apple Passwords plugin (`ardia-browser/plugins@apple-passwords`, `apple-passwords-restore`)

A manifest 1 plugin made only of `plugin.json` and a README: `"passwordManager": {"fill": "system", "fields":
["login","oneTimeCode"], "verificationCodeSetup": "system", "passkeys": "system"}`. Ardia drew the key in the
field and opened macOS's Passwords panel, which authenticated and typed the login itself; no secret ever
crossed the plugin. It was retired when Ardia was approved for Apple Passwords directly. The `passwordManager`
contribution survives in the manifest 1/2 path (`crates/ardia-app/src/plugins/manifest.rs`,
`PasswordManagerSpec`, `tests/fixtures/plugins/password-manager/plugin.json`); Cloud Vault does **not** use it,
because it is legacy wiring with only `fill: "system"`.

### Ardia's current vault code on `main`

- **Ardia Sync** (`crates/ardia-sync/src/vault/mod.rs`, `crates/ardia-sync/src/keys.rs`, `crates/ardia-app/src/sync_engine/keys/mod.rs`, `packages/core-rs/crates/ardia-sync-core`)
  derives keys from 32 bytes of recovery-phrase entropy with HKDF-SHA256 and labelled infos (`file-key`,
  `password-key`, …), seals files with AES-256-GCM and associated data `MAGIC/chain/scope/file`, pads to 1 KiB,
  and keeps sealed files in an iCloud folder. The passwords adapter (`adapters/passwords.rs`) syncs Chromium's
  own saved logins as `pws:` records; `ac_passwords*.cc` and `ac_linux_sync_vault.cc` are the Chromium and Linux
  glue (`PasswordLoginRevision` = primary key + modified time).
- **Password app pairing** (`password_app_pairing.rs`) helps the 1Password app pair with its extension.
- The TypeScript paths the issue named (`apps/browser/src/lib/pluginPasswordManager.ts`,
  `state/site/passwordManager*.ts`, the settings panes) are gone with the move to GPUI.

Cloud Vault borrows Ardia Sync's shape (HKDF-labelled keys, AES-256-GCM with structured associated data, size
padding) but uses a password-derived key, because the vault must open on a new device from the master password
alone and the server is a third party.

## 2. Threat model

**Protects against** a fully compromised server or database (including its operator), network attackers,
other users, and hostile web pages.

- The server learns: the account email, the KDF salt and iteration count, a hash of the derived *auth key* (useless
  for decryption), the number of items, each item's id, kind, version, padded size and timestamps, and
  which sessions exist. It never learns the master password, the vault key, or any item field.
- A malicious server can withhold data or deny service. It cannot read items, forge or edit them, move an item
  between ids or users, or roll an item back to an older version this device already saw.
- Pages see only what is filled into their own fields, and only after a fill the user asked for.

**Out of scope**: malware on the device, a compromised renderer that controls the very page it is on, and
offline guessing of a weak master password from a stolen database (bounded by PBKDF2 cost; the client refuses
fewer than 600,000 rounds).

## 3. Cryptography

| Step | Construction |
| --- | --- |
| Master key | `PBKDF2-SHA256(NFKC(password), salt16, iterations ≥ 600000) → 32 bytes` |
| Auth key | `HKDF-SHA256(masterKey, salt, "acv1/auth") → 32 bytes`, sent base64url as the Better Auth password |
| Wrapping key | `HKDF-SHA256(masterKey, salt, "acv1/wrap") → 32 bytes`, never leaves the device |
| Vault key | 32 random bytes, `AES-256-GCM(wrapKey, iv96, vaultKey, aad = "acv1|key|<user>|<keyVersion>|1")` |
| Item | `AES-256-GCM(vaultKey, iv96, pad256(len32 ‖ JSON), aad = "acv1|item|<user>|<item>|<version>|<kind>|1")` |
| Tombstone | The same item envelope over `{"tombstone":"acv1-tombstone","deletedAt":<ms>}` at the delete's version |
| Envelope | `base64url(0x01 ‖ iv ‖ ciphertext ‖ tag)` |

- The server stores the auth key only as Better Auth's scrypt hash of it, so the database holds a hash of a
  derived value, never the master password. HKDF domain separation means the auth key reveals nothing about
  the wrapping key.
- Every envelope has a fresh random 96-bit IV. The associated data binds user, item id, per-item version, kind
  and schema, so swapping envelopes between items or users, replaying an old version under a new one, or
  relabelling a login as a note fails authentication (tests: `extras/plugins/cloud-vault/test/crypto.test.ts`).
- Plaintext is padded to 256-byte blocks (Ardia Sync pads to 1 KiB) to hide small size differences.
- Lock wipes the vault key buffer and every decrypted item; derived keys are wiped right after use.
- KDF settings are created at sign-up and stored on the user row, so a new device fetches them
  (`GET /api/v1/prelogin`) before it can derive anything. Unknown emails get a stable decoy derived with
  HMAC from the server secret, so prelogin can't enumerate accounts.

**Where crypto runs.** The Plugins v3 QuickJS VM has no WebCrypto and no secure random source. Rather than add a
host module (and collide with the open Plugins v3 PR #7412) or ship slow pure-JS PBKDF2, the bundled companion
extension's background service worker runs WebCrypto as a stateless engine (`ext/engine.js`). It holds no keys
between jobs. Jobs travel as *replies* to the companion's own `crypto.wait` request and results come back with
`send`, so key material is never broadcast to other bridge clients. The same engine file runs in the Node
tests, so the tests exercise the exact code the extension runs.

## 4. Sync protocol

Every item row on the server is `(user_id, item_id, kind, version, revision, deleted, data, updated_at)`.

- **Version** counts edits of one item (1, 2, 3 …) and is bound into the envelope's associated data.
- **Revision** is a per-user counter. Writes lock the user's `vault_cursors` row (`SELECT … FOR UPDATE`), so
  revisions are handed out in commit order and a reader with `since = n` never misses a later commit.
- **Pull**: `GET /api/v1/vault/items?since=<cursor>&limit=<n>` returns envelopes and tombstones in revision
  order with `nextRevision` and `hasMore`. The client ignores the server's `nextRevision`: its cursor only ever
  moves to the highest revision it actually applied, so a hostile server can't make it skip updates, and a page
  that sets `hasMore` without advancing the cursor ends the pull instead of looping.
- **Optimistic concurrency**: every write names `expectedVersion`. A mismatch returns `409` with
  `{conflicts, stale, conflictsTruncated, missing}`; nothing is written. `conflicts` carries full envelopes up to
  the same 2 MiB response budget pages use (always at least one), and the rest come back in `stale` as
  `{id, kind, version, revision, deleted}` with `conflictsTruncated: true`, so a batch of 100 large stale edits
  can't produce a 10 MB reply. The client resolves the bodies it got, then pulls the rest with paged `GET`s.
  It only acts on `conflicts`, `stale` and `missing` ids that were in the batch it sent.
- **Batch**: `POST /api/v1/vault/sync {since, changes[]}` applies up to 100 changes in one transaction, all or
  none, then returns what was applied plus everything since `since`.
- **Tombstones**: a delete is `{deleted: true, data: <sealed tombstone>}` at a new version and revision
  (`DELETE /api/v1/vault/items/:id {version, data}` or a sync change), and the server stores and serves its
  ciphertext; `vault_items.data` is `NOT NULL`. A client accepts a deletion only after opening the tombstone with
  the vault key under the item's user, id, version and kind, and checks that the plaintext's tombstone marker
  agrees with the `deleted` flag in both directions, so the server can neither forge a delete nor turn a real
  item into one (or back). A tombstone can be revived by a write that expects its version.
- **Quotas**: inside the write transaction, a user may hold at most 2,000 live items and 16 MiB of ciphertext
  (tombstones included). A write that would grow past either answers `413 {"error": "vault storage quota
  exceeded"}`; edits that shrink usage and deletes always go through. The audit log keeps the newest 500 events
  per user and prunes the rest on every insert.
- **Client**: edits are sealed immediately into an encrypted pending queue in plugin storage (offline-safe),
  pushed with `expectedVersion = baseVersion` in batches of at most 100 changes and 1.5 MiB, one after another
  until the queue drains. Every envelope the server sends is opened with the vault key before it touches local
  state: one that fails to open never replaces the saved copy and never counts as a delete, so a pending edit is
  re-sealed on top of it and pushed (repairing the server), and the panel reports how many replies it refused.
  On a conflict between authenticated copies the newer `updatedAt` (from inside the ciphertext, never the
  server's column) wins; a losing local edit is dropped and the panel says so; a winning one is re-sealed on top
  of the server's version and pushed again (3 attempts). An edit always beats a tombstone, whose time the server
  could forge. When the server reports an item `missing`, a pending edit is uploaded as a copy under a fresh id
  at version 1 (reusing the old id would restart its version, which every device that saw a higher one rejects
  as a rollback) and a pending delete is dropped, but the device's last trusted copy of the original stays, so a
  compromised server can't wipe it; when it holds a different kind under the same id (`409`), the edit is kept as
  a copy under a new id too. Deleting an item whose first upload hasn't been acknowledged queues a sealed
  tombstone at version 1: if the upload landed (its reply arrives, or the delete gets a `409`), the tombstone is
  re-sealed on top of it and pushed, and if it never landed (`missing`) the delete is dropped, so an in-flight
  create can never resurrect a deleted login. Recording a fill (`lastUsedAt`) keeps the item's `updatedAt`, so using a login on one device
  never outranks a real edit made on another. An envelope older than the version this device has already seen
  raises `RollbackError`; one with no trusted local copy is set aside as damaged while the rest of the vault
  keeps working.
- **Durable before visible**: every change to local state (saves, deletes, each pulled page with its cursor,
  each sync reply, conflict recovery, the vault key record) is built on a copy, sealed, and written to plugin
  storage first; only after `storage.set` succeeds does it replace the in-memory state and the decrypted view.
  A failed write leaves memory exactly as it was and reports an actionable error, so an offline edit or a cursor
  move never shows up and then vanishes on restart. A lock mid-way through a page aborts the whole page, so a
  rebased edit and the acknowledged envelope it rests on always move together, and an equal-version conflict
  seen again on retry is rebased instead of skipped. Writes run one at a time.
- **Storage budget**: Ardia caps each plugin's storage at 4 MiB (`MAX_STORE_BYTES` in
  `crates/ardia-app/src/plugins/v3/host/storage.rs`), settings included. Cloud Vault keeps the serialized vault
  at most 4 MiB minus 64 KiB and refuses (before writing) a change that would grow it past that, asking the user
  to delete items. A delete drops the item's ciphertext from the local copy, so it always shrinks the vault and
  goes through even when the vault is full. A change that leaves the state as it was (such as recording a fill
  within a day of the last one, checked against the decrypted copy before any crypto) skips the disk write. That, not the server's 16 MiB quota, bounds how much one Mac can cache.
- **Lock races**: the vault counts locks. Unlock, item decrypts, saves and sync capture the count before every
  crypto call and drop the answer (wiping any returned key) when a lock landed in between, so a late reply
  can't reinstall the vault key or repopulate items. Fills, verification-code copies, sign-in and re-auth capture
  the controller's lock epoch before their first await and check it after every one, so a lock mid-way never
  releases a password, writes the clipboard (a code that raced a lock is cleared again) or installs a key.
- **One at a time**: syncs are single-flight (a sync asked for while one runs gets one more pass afterwards), and
  sign-up, sign-in, re-auth, unlock, sign-out and changing the server run in order, and each sign-in keeps the
  server it started on, so changing servers mid-sign-in can never send one server's token to another. Key setup is bound to the session token, user id
  and epoch that started it, so two sign-ins started together can't store one account's key under another. The panel clears its editor, search, selection, typed
  secrets and error banners on every lock or account change, and a generated password that arrives after a
  lock or after the editor closed is discarded.

## 5. Sessions (Better Auth)

- `POST /api/auth/sign-up/email {email, password: authKey, name, kdf}`: `kdf` is a Better Auth
  `additionalFields` entry checked in a `databaseHooks.user.create.before` hook (algorithm, 600,000 to
  10,000,000 iterations, 16 to 64 byte salt). Passwords must be exactly 43 characters, the length of a
  base64url auth key, so a raw master password is refused.
- `POST /api/auth/sign-in/email` returns a session token in `set-auth-token` (bearer plugin). The plugin keeps
  `{server, token, userId, email}` only in `ardia/secrets` (the keychain), never in plugin storage.
- `GET /api/v1/vault/session` revalidates on start; a `401` forgets the token. `POST /api/auth/sign-out` ends it.
- **Only five Better Auth routes are public**: `POST /api/auth/sign-up/email`, `POST /api/auth/sign-in/email`,
  `POST /api/auth/sign-out`, `GET /api/auth/verify-email` and `POST /api/auth/send-verification-email`. Every other
  `/api/auth/*` path answers `404` before Better Auth sees it, even with a valid bearer token, so
  `list-sessions` can't leak session tokens and `update-user` can't rewrite an account.
- **The account's `kdf` is write-once**: `update-user` is unreachable, and a Postgres trigger
  (`user_kdf_write_once`) refuses any `UPDATE` that changes it.
- **Unverified sign-ups can't squat an address**: when verification is required, signing up with an email whose
  account is still unverified and has no vault key deletes that placeholder first (its sessions cascade, and
  Better Auth binds each emailed link to the old user id, so those links stop working). A verified account, or
  one that holds a vault key, is never touched.
- A `401` while signed in marks the session expired without touching local data. The panel shows "Session
  expired — Sign in again to resume sync"; the master password signs in again for the same account
  (`Controller.reauthenticate`, refused if the server answers with a different user id), stores the new token,
  unlocks if needed and pushes the queued edits. Only an explicit Sign Out deletes the local encrypted vault.
- **Email verification** (`VAULT_REQUIRE_EMAIL_VERIFICATION=1`): sign-up still returns a session, Better Auth
  emails a 24-hour link from `/api/auth/verify-email`, and every vault route (`GET`/`PUT /api/v1/vault/key`,
  `/items*`, `/sync`, `/session`, `/devices*`) answers `403` until `emailVerified` is true, so nobody can create or
  read a vault for an address they don't control. A user whose link expired asks for a new one from the panel
  (Resend Verification Email → `POST /api/auth/send-verification-email`), limited to 3 per address per 10 minutes
  by the service and by Better Auth's own rate limiter. Links go through
  the `sendVerificationEmail` hook in `apps/vault/src/auth.ts`; `src/mail.ts` posts them to an HTTPS mail relay
  (`VAULT_VERIFICATION_WEBHOOK` with bearer `VAULT_VERIFICATION_WEBHOOK_TOKEN`). Self-hosted and test servers
  leave it off and take the key straight away.
- **The wrapped vault key is write-once**: `PUT /api/v1/vault/key {expectedKeyVersion: 0, wrappedKey}` creates
  version 1 only when the account has no key; any later write answers `409` with the stored key and changes
  nothing, until a master-password-authenticated rotation protocol exists. A lost creation race reads the winner
  on the same database connection.
- The plugin keeps a vault key only once the server holds it: a new key is wrapped and sent with
  `PUT /api/v1/vault/key` before it is installed or written to plugin storage. A `403` wipes it, signs the
  session out and asks the user to verify their email and sign in again, which re-runs `GET`/`PUT`; a `409`
  (another device won the race) adopts the server's key instead, so every device shares one key.
- `GET /api/v1/vault/devices` lists the account's sessions without tokens; `DELETE /api/v1/vault/devices/:id`
  revokes one through Better Auth.
- Sessions last 30 days and refresh daily; cookies are `httpOnly`, `sameSite=strict` and secure on https.
  Better Auth rate limits sign-in to 5 a minute and sign-up to 5 an hour per client address, stored in Postgres.
  The service rewrites `x-forwarded-for` to the one address its proxy vouches for before Better Auth reads it
  (see §7), so a client that writes its own forwarded hops can't dodge the limit or share a bucket with others.

## 6. Plugin architecture (Plugins v3, manifest 3)

| Capability | Why |
| --- | --- |
| `net` | Talk to the Cloud Vault server (vault.ardia.dev or a self-hosted one) |
| `secrets` | Keep the session token in the keychain |
| `clipboard` | Copy passwords and codes, and clear them after 30 s if still there |
| `tabs` | Know the active tab's URL to rank and gate fills |
| `chrome` | Commands and notifications |
| `extensions` | The companion: WebCrypto engine and the page fill/save relay |

`storage` (always available) holds only settings and ciphertext. No `scripts`, `process`, `fs`, `cdp`,
`browser`, `webview` or `privateWindows`: the plugin never appears in private windows.

**Autofill path.** `ext/autofill.js` (top frame only, ISOLATED world, never touches the plugin bridge) shows a
key button in a closed shadow root when a login field is focused, reacting only to trusted events. It asks the
companion background with `chrome.runtime.sendMessage`. The background (`ext/relay.js`) stamps the request
with Chrome's `MessageSender` facts (URL checked against `sender.origin`, frame id, whether the tab is active in
the focused window) and forwards it with `ardiaPluginBridge.request`. The plugin (`src/bridge.ts`,
`src/autofill.ts`) refuses anything not sourced from the background, any frame but 0, any unfocused or
inactive tab, any origin that differs from the `ardia/tabs` active URL, and any non-https page except
loopback. Queries return titles and usernames only; a fill returns a login only when it matches the page.
Each fill is bound to the form it was asked for: the page script captures the focused field, its form and the
username, password and code fields with a generation that any new picker or hide bumps, and types only if those
fields are still connected, visible and in the same form, and focus hasn't moved to another form. Plugin-started
fills (the Fill command) send only an item id; the companion first asks the page to identify itself, and the
page answers with a request number for its focused field; the fill must carry that document's newest number and
the tab origin it was checked for, so a navigation or a later request drops it. Before typing, the page script
also checks that its origin is unchanged and that it still has focus, and the companion rechecks that the same
tab is still active and focused. Submitted logins are captured in memory (at
most 3, wiped on lock) and offered in the panel as Save or Update.

**Panel.** A right dock (`src/panel.tsx`) with sign-in, unlock (masked entry), search, per-site matches, item
detail (fill, copy username, password, code, card number), an editor with the generator, capture prompts, sync
status and Lock. All hooks live in the top view because nested function components share its hook list.

**Lifecycle.** The VM has no timers, so the companion sends a `tick` every 15 s; ticks expire crypto jobs,
clear the clipboard, lock after 15 idle minutes and sync every minute while unlocked. Every fill, query and
capture checks the idle deadline too, so a vault whose companion stops ticking still locks before it answers.

## 7. Service and deployment

`apps/vault` is Elysia (typed `t.Object` schemas, extra fields refused) with Better Auth behind the five-route
allowlist at `/api/auth/*`, served by `srvx` on Node 26 from a pinned, multi-stage Alpine image that runs as `node`.

- Postgres schema: `migrations/0001_auth.sql` (Better Auth tables plus `kdf` and `rateLimit`, checked against
  Better Auth's own schema diff in tests) and `0002_vault.sql` (`vault_keys`, `vault_cursors`, `vault_items`,
  `vault_audit_events`, all `ON DELETE CASCADE` from `user`, with check constraints on kinds, ids, versions,
  envelope sizes and non-null ciphertext for every row, tombstones included, a unique `(user_id, revision)`
  index, and the write-once `kdf` trigger). Migrations run under an
  advisory lock, so several instances can start at once.
- Every vault query is scoped by `user_id = $1` (asserted in tests). Envelopes must be base64url, version 1 and
  at least 29 bytes; wrapped keys 40–512 characters. Bodies over 2 MB get `413`; 300 requests a minute per user
  and 600 per client address get `429`, with the limiter's buckets capped. The client address is the header
  named by `VAULT_CLIENT_IP_HEADER` (`fly-client-ip` on Hexclave; otherwise only the last `x-forwarded-for` hop,
  the one the proxy added), and it must parse as an IP. Every response is `Cache-Control: no-store`, `nosniff`, `DENY`, a `none` CSP and
  HSTS on https. CORS answers only `VAULT_ALLOWED_ORIGINS`. Nothing logs bodies, tokens or secrets.
- Tests run on an in-memory repository and on PGlite (real Postgres in WebAssembly), so CI needs no database.

**Hexclave topology** (`infra/vault/hexclave.deploy.ts`, group `vault`):

| Service | Type | Notes |
| --- | --- | --- |
| `ardia-vault` | serverless, public, port 3000, 2–4 instances | Built from `apps/vault/Dockerfile`; `PG*` env to the database, `BETTER_AUTH_SECRET`, `BETTER_AUTH_URL=https://vault.ardia.dev`, `VAULT_CLIENT_IP_HEADER=fly-client-ip`, `VAULT_REQUIRE_EMAIL_VERIFICATION=1`, `VAULT_VERIFICATION_WEBHOOK` and `VAULT_VERIFICATION_WEBHOOK_TOKEN` |
| `ardia-vault-db` | server, private, port 5432, 10 GB volume | `postgres:17.7-alpine` pinned by digest |

Hexclave has no managed Postgres or health-check field, so the database is a `server` service with a volume and
the image carries a `HEALTHCHECK` on `/healthz`. Two instances give rolling deploys without downtime. Secrets
`VAULT_BETTER_AUTH_SECRET`, `VAULT_POSTGRES_PASSWORD`, `VAULT_VERIFICATION_WEBHOOK` and
`VAULT_VERIFICATION_WEBHOOK_TOKEN` must exist in the Hexclave project before the first `infra/vault/deploy.sh`;
the deploy workflow does not deploy this service, so going live stays a deliberate step.

Production always requires email verification: `ardia-vault` sets `VAULT_REQUIRE_EMAIL_VERIFICATION=1` and reads
the mail relay from the `VAULT_VERIFICATION_WEBHOOK` (an HTTPS endpoint) and `VAULT_VERIFICATION_WEBHOOK_TOKEN`
(32+ characters) secrets. Run the SMTP relay as a private Hexclave service (or use the mail provider's HTTPS send
API) that accepts `POST {to, subject, text}` with that bearer token and holds the SMTP credentials itself. The
deploy fails closed twice: Hexclave refuses to deploy while a `secret()` has no value, and the service refuses to
start with verification on and no webhook, so links can't silently go nowhere and nobody can claim an address
they don't control. `infra/vault/test/deploy.test.mjs` (run by `deploy.sh build` and CI) feeds the deploy file's
environment through the service's own `readConfig`.

## 8. Not yet

- Master-password change and vault-key rotation. The server keeps the wrapped key write-once until a rotation
  protocol that proves the master password exists.
- Filling WebKit tabs (the companion is a Chromium extension), inline card and address fill, and passkey
  creation; passkey records are metadata only.
- Pruning old tombstones.

The optional site-wide match mode uses the full Mozilla Public Suffix List, ICANN and private sections
(`src/psl.ts`, regenerated with `node scripts/psl.mjs public_suffix_list.dat` from
https://publicsuffix.org/list/public_suffix_list.dat), with the standard algorithm: exact, wildcard (`*.foo`) and
exception (`!bar.foo`) rules, longest match wins, lowercase and punycode, and `*` for unlisted TLDs. So
`a.duckdns.org` and `b.duckdns.org`, or two `*.compute.amazonaws.com` hosts, never share a login, while
`mail.google.com` and `accounts.google.com` do. The default exact-origin mode needs none of it.
