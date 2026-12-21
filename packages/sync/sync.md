# Sync

End-to-end-encrypted sync needs no Ardia server, Ardia account or Apple entitlement. With folder storage, each Mac reads
and writes sealed files in a folder the user picks; any service that syncs a folder carries them
between Macs. The default is `iCloud Drive › Ardia Sync`
(`~/Library/Mobile Documents/com~apple~CloudDocs/Ardia Sync`: iCloud Drive syncs any folder
under it, with no CloudKit container and no entitlement). Dropbox, a NAS or a USB drive work
the same way. A Mac that turned sync on before the rename keeps `Netnyahoo Sync`, and one setting up after it is
offered that folder while it holds the data (`SyncModule.defaultFolder`).

The UX follows Dia's sync (Settings › Account › Sync in Dia 1.50.1; its strings are quoted from
its binary below). Dia's data sits on its servers and devices pair with a 6-character code; here
the folder takes the servers' place and devices pair by entering the recovery phrase.

Code:
- `packages/sync/ios/Core`: plain Swift, also built by `packages/sync/Package.swift`.
  - `RecoveryPhrase.swift`: the phrase (BIP-39). Swift still splits the text into words exactly as it always has
    (`CharacterSet.lowercaseLetters`), then hands the Rust core only those words, with any that can't be a list word
    replaced by `x`, so trailing whitespace, letters Unicode tables disagree on and the core's 4 KB phrase cap never
    change what restores; the unknown word shown is the user's own at the index the core reports.
  - `SyncCrypto.swift`: `SyncKeys`, a thin wrapper over the Rust core's C ABI (`ArdiaCoreRS`): keys, the file format
    and names. Passwords decode without dropping a second leading U+FEFF (the core drops the one Foundation did).
    Every refusal throws, `scopeTag` included. Open failures are counted by code only while sharing is on, under the
    consent period they happened in (`SyncKeys.consentEpoch`, set by `SyncModule` from `ArdiaEvents.consentEpoch`;
    nothing sets it on the iPhone, so it never counts there).
  - `Wordlist.swift`: the English list, kept for `test_sync.py`, `scripts/e2e.mjs` and the wordlist checks.
  - `SealedLogins.swift`: this Mac's saved logins sealed for sync. A login that won't seal is listed as passwordless,
    as Windows lists one whose password it can't read, so sync leaves its copy alone instead of reading a deletion.
  - `SyncVault.swift`: the folder, with file coordination and partial files.
  - `SyncKeyStore.swift`: Keychain.
  - `RecoveryKit.swift`: PDF, text sheet and QR code.
- `packages/sync/ios/SyncModule.swift`: the Expo module (`ArdiaSync`). It also reads this app's saved passwords.
- `packages/sync/src`: the merge, in TypeScript with no dependencies.
  - `scope.ts`: replica, logs, snapshots, compaction.
  - `hlc.ts`: hybrid logical clocks.
  - `order.ts`: fractional positions.
  - `companion/`: the iPhone's adapters and cycle, bundled for JavaScriptCore (`apps/phone/ARCHITECTURE.md` › Sync on iPhone).
- `apps/browser/src/state/sync`:
  - `adapters.ts`: store ↔ records.
  - `pinned.ts`: the pinned area (`pin:`, `pinn:`, `pinrow:`, `pord:g:`, `tilefold:`, `pgc:`, `pgh:`). `pinnedAreaAdapters` gives
    its five adapters in the order they have to run: tile folders, rows, the row order, pinned group tabs' homes, then
    the pins.
  - `engine.ts`: state, setup flows, the cycle.
  - `menu.ts`: the overflow menu's synced devices and the tab menu's Send to <device>.
  - `devices.ts`: a `dev:` record's kind, whether it takes sent tabs, and its name and symbol.
  - `sentTabsAdapter.ts` and `sentTabs.ts`: `send:` records, and opening the tabs sent to this Mac.
  - `openTabs.ts`, `openTabsApply.ts`, `openTabsLocal.ts`, `openTabCloses.ts` and `openTabRecords.ts`: a profile's
    regular tabs when it syncs all open tabs (`otab:`), and the closes that go out with them.
- `apps/browser/src/components/settings/panes/SyncSection.tsx` and `SyncSheets.tsx`: Settings › General › Sync.

## Threat model

Protected against anyone who can read or write the sync folder but doesn't have the phrase:
Apple, Dropbox, whoever has the NAS or finds the USB drive, malware that reads cloud files.

- They can't read anything. File contents are AES-256-GCM. Folder and file names are keyed
  (HMAC) or random, and say nothing about profiles, sites or data kinds.
- They can't change anything undetected. Every file is authenticated. The associated data binds a
  file to its folder and name, so a file can't be renamed, moved or truncated without failing to
  open. Files that fail are never applied.
- Contents are padded to 1 KiB steps and not compressed. The size of a file says little, and
  attacker-chosen page titles can't be used to probe passwords through compression
  (CRIME-style).

What they do see (metadata): how many profiles sync (one folder each) and how many devices; when
and how much each writes (file count, times, sizes to 1 KiB); and that it's Ardia sync data
(the `NNS1` magic and `.nns` extension).

What they can do: delete or withhold files (denial of service). Withheld files show as
"waiting for N files to download". They can also replay an old file under its own name, which is
harmless: files are immutable, a replayed op merges as a no-op, and an old snapshot can't bring back
a record whose deletion was already applied (see Compaction). They can't forge, reorder
within a file, or move data between profiles.

Not protected against:
- Someone with the phrase. The phrase is the key, like Dia's.
- Someone with the unlocked Mac. They have the data in the clear anyway.
- A compromised Ardia binary.

The phrase's entropy is in each Mac's login Keychain (`Ardia Sync Key`, this device only,
never iCloud Keychain). Losing every Mac and the Recovery Kit loses the synced data. There's no
reset by email, because there's no one to email.

## Recovery phrase and keys

- 24 BIP-39 English words encode 256 bits from `SecRandomCopyBytes` plus an 8-bit checksum (the
  first byte of their SHA-256). The same format as Dia's (its errors: "Recovery phrase must be
  exactly 24 words.", "This recovery phrase is not valid. Please check for typos.", "“%@” is not
  a valid recovery phrase word.").
- Input is lenient: case, punctuation, the kit's numbering ("1. abandon") and 4-letter prefixes
  are all accepted.
- The wordlist is the standard one; a test checks its SHA-256
  (`2f5eed53…dbda`) and Trezor's reference vectors.
- Keys: HKDF-SHA256 over the entropy, salt `netnyahoo-sync/v1`. The magic and the salt keep the app's old name
  for good: every Mac on any version reads the same files (`LegacyName` in `packages/sync/ios/Core/LegacyMigration.swift`).
  - `file-key` (AES-256-GCM) seals every file.
  - `name-key` (HMAC-SHA256) names folders: the chain tag is `HMAC("chain")` and a scope's tag
    is `HMAC("scope/<scope id>")`, each cut to 128 bits and written in base32.
  - The phrase already has 256 bits of entropy, so no password stretching is needed.
- Where the entropy is kept: the login Keychain, as a generic password (`Ardia Sync Key`,
  account = this device's sync id, `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`, not
  synchronizable).
  - Test instances (`ARDIA_DATA_DIR`) keep it in a 0600 file in their data folder instead,
    as Chrome's mock keychain does for them.
  - A Debug build can't read an item an earlier build saved (no prompt, by design). Sync then
    shows "not syncing" with Enter Recovery Phrase…, and the same device carries on.
- The key never crosses to JS. The words do, only for the Recovery Kit and Connect Another Device
  sheets, or when the user types them.
- Every native call that hands out the phrase (Show Words, the QR code, Save, Save as Text, Copy
  and Share of the kit, Copy Words, Copy Recovery Code) first asks macOS for device-owner
  authentication (Touch ID or the login password). A success is good for 60 s, like the
  Passwords pane; Stop Syncing ends it early. Cancelling returns nothing and changes nothing.
  The kit preview in the sheet is drawn with dots instead of the words. Hidden test instances
  never prompt: `ARDIA_TEST=reauth=granted` grants, anything else denies (#241).
- The temporary kit for Copy and Share (`$TMPDIR/Ardia Recovery Kit/`) is deleted at launch.

A wrong phrase is caught in one of two ways. A typo fails the checksum. A valid but different
phrase derives a chain tag that isn't in the folder: "This recovery phrase doesn’t match the
synced data in this folder".

## Folder layout and file format

```
<sync folder>/
  <chain tag>/                 one per phrase (several people can share one folder)
    <scope tag>/               "app" (settings, profiles, devices) or "p:<profile sync id>"
      <file id>.nns            128 random bits, base32
```

A file is `"NNS1" | nonce (12) | AES-GCM ciphertext | tag (16)`.
- AAD: `"NNS1" + "<chain>/<scope>/<file>"`.
- Plaintext: `length (u32 BE) | UTF-8 JSON | zero padding` to the next 1024 bytes.

The JSON is one of:

```jsonc
// A log: a batch of one device's changes. seq counts up per device and scope.
{ "v": 1, "kind": "log", "device": "<id>", "seq": 7, "at": 1790000000000,
  "ops": [{ "k": "bm:<uuid>", "h": "<hlc>", "v": { … } }, { "k": "h:https://…", "h": "…", "v": null }] }
// A snapshot: a device's whole merged replica, and the seqs it covers per device.
{ "v": 1, "kind": "snapshot", "device": "<id>", "at": …, "vv": { "<device>": 41, … },
  "seen": { "<device>": <ms> }, "records": { "<key>": { "h": "<hlc>", "v": …, "o": ["<device>", <seq>] } } }
```

Writing:
- A device only ever creates files, each under a fresh random name, and never changes one. Two
  Macs never write the same file, so the sync service never sees a conflict.
- A file is written whole in a same-volume temporary folder, then moved in inside a coordinated
  write (`NSFileCoordinator`, `.forReplacing`). The sync client never sees half a file under a
  real name.
- A log's seq is never reused. A batch gets its seq and is saved, sealed, to `sync-journal.nns` in
  the app's data folder before it's written (`persist`); a batch whose write fails stays queued
  with its seq. After a crash, `restoreJournal` puts the journalled batches back into the last
  saved state and the next cycle writes them again, byte for byte, before anything new. If the
  first write did land, the folder has the same batch twice, which reads as a no-op on every
  version. The journal is local only (no format change) and is emptied once the saved state
  has its batches. Every journal and state write goes through one queue (`syncFiles.ts`), so a
  state save takes its snapshot, the last part it covers and the clock when its turn comes, and
  removes the parts only after it has landed. Quitting waits for that queue, with the state saved
  last, for up to 3 s before the app answers the quit (`saveBeforeQuit`). From the moment the app starts quitting,
  sync applies nothing (`holdApply`; no pairing or extension installs either, and an apply already waiting on Chrome, an
  extension install or a password save, checks again after each wait and stops, leaving its records unapplied): what a pull brings during the wait
  stays unapplied and the scope doesn't switch to joined, so the saved state never holds a base ahead of the session
  saved when quitting began (tested).

Reading (`SyncVault.read`) handles files that aren't there in full yet:
- iCloud placeholders (`.<id>.nns.icloud` stubs, or dataless files whose
  `ubiquitousItemDownloadingStatus` isn't current) are reported as pending, and
  `startDownloadingUbiquitousItem` is asked for them.
- Files mid-copy (Dropbox, SMB) and empty files fail to open. They're reported as damaged, with
  their age, and retried next cycle; a file that still fails after a day is given up on: it stops holding anything
  back (no damage, no download counted), but every pull still asks for it and reads it once it opens, so a file that
  arrives whole later is applied like a late file. A given-up file used to be skipped for good: a Mac that joined
  while the other Mac's files couldn't be read for a day paired on its own and never listed that Mac's profiles,
  while the other Mac listed its Personal (#514, tested in `fileHealth.test.ts` and `sharedData.test.mjs`).
- Everything else is read in a coordinated read.
- Nothing half-arrived is ever applied.

### Google Drive storage

Google Drive is an optional sync location for macOS and Android. Both clients use Drive API v3 with
`https://www.googleapis.com/auth/drive.appdata`, under OAuth clients in the same Google Cloud project.
Drive carries the same sealed files as folder sync. Google can see the account, the opaque names, file
sizes and timestamps. The recovery phrase and encryption keys stay on the device. iPhone keeps folder
sync for now and can use this transport when its Google authorization is added.

Each object lives directly under `appDataFolder`. The adapters expose directories to the sync engine by
mapping them onto flat names. Drive supports prefix queries on names, so one paged scope listing finds
all its files, even when clients race to create the same directory. There is no Drive folder ID to
choose, cache or distribute between devices.

| Logical path | Drive name | Content |
| --- | --- | --- |
| `<chain>/` | `ardia-sync-v1.root.<chain>.chain` | Empty marker |
| Deleted chain | `ardia-sync-v1.root.<chain>.deleted` | Empty marker |
| `<chain>/<scope>/` | `ardia-sync-v1.<chain>.<scope>.scope` | Empty marker |
| `<chain>/<scope>/<id>.nns` | `ardia-sync-v1.<chain>.<scope>.<id>.nns` | Original NNS1 sealed file |

`chain`, `scope` and `id` are the existing 26-character lowercase base32 tags. Readers validate
returned names against the exact namespace and requested path, check metadata and bound response
sizes. The flat name changes only where the file is stored. AES-GCM still authenticates the original
logical path. One multipart `files.create` publishes metadata and complete sealed media together. Each Drive file
is at most 4 MB to bound transfer time and Android decryption memory. Devices split large groups of
edits into consecutive logs before journaling. When a whole-replica snapshot exceeds the limit, the
Mac keeps the logs. A record that exceeds the file limit stays local and leaves the outgoing queue.
Ardia counts the skip once for that version and shows the number and types of affected items in Sync settings.
The last successful sync time stays put while those versions remain unsent. A newer, smaller value
clears the warning once it syncs. The Mac keeps
the existing logs while the skipped record remains, so a snapshot cannot publish it or erase its last synced version.
An upload uses a pre-generated Drive ID to retry the same bytes. After an ambiguous create, the
client confirms the file name, size and checksum at that ID. A truncated download or a file that
fails authentication never reaches merge.

Drive allows duplicate names. A directory exists as soon as one valid marker is present. A listing
returns each logical name once. For media, try copies in ascending Drive file ID order until one
passes the sealed-file checks. Copies of an immutable write are interchangeable. If all copies are
damaged, keep the logical file visible as damaged and use the youngest copy's age. Age comes from
Drive's RFC 3339 `modifiedTime` and is clamped at zero for a future timestamp. The sync engine
still measures the damage grace period from its first failed read. Compaction permanently deletes
all visible copies of a covered logical file. A 404 for a previously listed ID is an idempotent
delete. Removing a chain writes its deletion marker before removing media and scope markers, then
removes the chain marker. An absent marker makes an existing chain temporarily unavailable. Only
the deletion marker means the chain was deleted. That marker takes precedence if a device already in a cycle
finishes a write. A late upload can leave sealed data in Drive that no device will merge. Setting up
again after deletion requires a new chain and recovery phrase.

Network failure, a timed-out request, or an incomplete or unfinished listing stalls the cycle. These failures must
never look like an empty folder or a damaged file. A completed listing can return pending media
when its read budget runs out. Deferred scopes take turns getting the next cycle’s budget, and each
scope starts after the last file it tried. Unchanged damaged media is retried after five minutes.
The existing local journal keeps pending edits
until the next successful cycle. Drive's HTTP 429 and rate-limit 403 responses use bounded exponential
backoff with jitter and honor `Retry-After`. A delay beyond the cycle's retry budget carries over to
later cycles. A full Drive pauses writes and keeps authorization. Permission 403 and expired or
revoked authorization follow the access flow. Background
cycles can renew silently and must never open a sign-in prompt.

On the Mac, Settings › General › Sync offers **Use Google Drive…** next to **Choose Folder…**.
On Android, Settings › Sync With Mac offers the same choice in setup and when changing the sync
location. The Android choice uses the existing lab build switch. The Mac shows the choice in builds
with its OAuth client configured and `ARDIA_GOOGLE_DRIVE_MAC_LAB=1` at build time. In both apps the same Google account and recovery phrase identify
the chain. To move from iCloud Drive, turn off sync on the Mac, start a fresh Drive chain there, then
join it from Android using the new phrase. An Android device that already syncs to a folder also needs
fresh setup. Reconnect keeps the current replica only when the Drive account and chain still match.

Android uses the Google Identity authorization API. Play Services associates the app with its OAuth
client through the package and signing certificate, and holds the underlying authorization for silent
renewal. Ardia keeps its access token in memory. The Mac opens Google's consent in the system browser,
checks state and PKCE on an ephemeral loopback callback, and saves a refresh token in Keychain.

Both clients bind the saved location to Drive's `user.permissionId` and verify it after authorization
and renewal. Revocation or a different account pauses Drive sync and offers **Reconnect Google Drive…**.
The local replica and journal stay in place. Disconnecting clears local credentials and leaves the
Drive objects in place. The Mac's stop dialog separately offers to delete the shared chain. Telemetry
records connection, access and oversized record counts. Cross-client visibility in one Cloud project still needs a
paired real-account check.

## Merge

Each scope holds a replica: `key → { h: HLC, v: value | null, o: [device, seq] }`.

- **Last writer wins per record** by hybrid logical clock. The HLC is
  `wall(ms, base 36, 9 digits).counter(4).device`, fixed width, so string comparison is clock
  comparison and the device id breaks ties. If an entire stamp repeats, a deletion wins over
  a live record, then the greater origin device id and sequence number win. Device ids compare
  in UTF-16 order. Each device and sequence pair identifies one immutable log.
- A deletion is a record with `v: null`, a tombstone.
- Merging is a join: commutative, associative and idempotent. Devices converge whatever order
  files arrive in, and a file read twice changes nothing.
- **Clock skew.** A replica defers a stamp more than 30 days ahead. It merges valid neighbors,
  keeps the vector below the deferred write, and retries the file when its earliest deferred stamp
  enters range. A deferred file counts as pending so missing spaces cannot be treated as deleted
  while a valid write waits. The retry cache lasts one process session. Malformed stamps leave the same gap
  and wait until restart. A clock never goes below the newest timestamp it has accepted, so an edit made
  after seeing another device's edit is newer even if this Mac's clock is behind. Only truly
  concurrent edits are ordered by the (possibly skewed) wall clocks. A Mac whose clock is days
  ahead wins edits concurrent with it, but the next edit anywhere after it syncs wins again (tested).
- **Base, three-way.** Each scope keeps `base`: what the local store held after the last publish
  or apply. A local value different from base is a local edit and becomes an op. A key in base
  but gone locally is a local deletion. Remote changes are applied only over keys with no
  unpublished edits. Each adapter publishes and then applies, with no wait in between, so an
  edit made while files were being read wins and isn't overwritten (tested).
- **Rebase when the session went back in time** (#1577). The base lives in `sync.json` and the data it
  describes partly in `session.json` (pins, settings, profiles and their looks), so a session restored from
  a backup, an older build's own session file or a fresh start leaves the base ahead of the store, and the
  three-way rule would read every pin the session lacks as deleted here and delete it on every Mac. Both
  files carry a mark (`syncMark` in the session, `sessionMark` in `sync.json`). It is a revision, not a
  launch id. Before any write that makes sync's saved state reflect a change to a session-backed adapter (the outgoing
  batch's journal entry, a journal part with the cycle's base, the sealed checkpoint), and before the one that records a
  finished rebase, `sync.json` gets a new mark (`markBeforeDurable` in `syncFiles.ts`). That `sync.json` save is awaited
  before the write starts; if it fails, the write fails too and the mark stays owed for the next one, so nothing lands
  that the mark doesn't cover. The store takes the mark only once a `sync.json` save holding that exact mark has landed
  (`docSaved` in `sessionMarks.ts`, #4759), so the session saved next carries it, and that save holds everything the
  write reflects; a mark `sync.json` never saved never reaches the session, nor does one acknowledged after the setup changed
  or moved to a newer mark. Starting over (turning sync on, Stop Syncing) saves `sync.json` first and waits for
  it, then clears the sealed checkpoint (awaited) and the journal. Until that lands the start-over stays owed:
  nothing else writes `sync.json`, and every journal, apply or checkpoint write tries it first and refuses to
  write without it, so a `sync.json` that didn't save reopens with all its recorded data. A newer start-over
  replaces an older one still waiting, and only the newer one's follow-up runs. Stop Syncing forgets the sync key
  only once its start-over has landed, and turning sync on or joining waits for any Stop still saving. Turning
  sync on or joining waits for its own save too, and if that fails it puts sync back off, forgets the new key
  and says so. Each checkpoint names the device that sealed it (`device`), and a setup never loads another
  device's checkpoint; a setup made since then (`deviceCheckpoints` in `sync.json`) takes no checkpoint without
  a name either, so one left behind by a reset that stopped part-way can't leak into the next setup.
  Telemetry: `sync_mark_saves_refused` and `sync_start_overs_refused`. Equal marks therefore always mean the session on disk covers the sync state on disk; a
  crash anywhere in between leaves them apart. While quitting, `sync.json` still moves on but the store doesn't (the
  session has saved for the quit), so a write that lands during the quit leaves the marks apart and the next launch
  rebases. A backup or an older build's file from earlier in the same launch holds an older mark too. When the marks
  differ at launch, every scope starts a rebase (`startRebase`) under a new recovery id, and `sync.json` maps each scope
  that owes one to that id (`rebaseScopes`); a scope leaves the map only once its own saved state, holding rebase flags
  with that id (`rebaseId`), is on disk, and flags left from an earlier recovery never count for a later one. The
  launch leaves the marks apart: only the rebase's own progress, journalled after its repair reached the store, moves
  them on again. So a crash before the repaired session is saved rebases again on the next launch; a rebase already
  under way when the app stops carries on from its saved flags; and a scope that hadn't saved anything yet when another
  scope's progress made the marks match still rebases, from the list. A `sync.json` from before
  the marks existed that already holds a base rebases once on the first launch that reads it. While an adapter that reads the
  session (`sessionBacked`: the pinned area, settings and the profile, theme, Top Apps and All Open Tabs
  records) rebases, it publishes only keys no device has a record of, and no deletions; the cycle applies
  every record it has, tombstones included, so the store takes the synced state back. The exception is a value
  the adapter can show is newer than the record: a setting chosen here after the record was written (each explicit choice
  keeps its time in `settingsMeta.chosenAt`, saved with the session, so the value and its time are always saved together
  and every desktop window shares them) or a pin placement
  still in `pinChoices`, including a tile turned into a row or back and a pinned group moved among the rows; those go
  out instead (`keepLocal`), also when the value is the one in the base while a different synced value waits (only
  while rebasing, so a skewed clock can't make an old choice win in a normal sync). On Linux and Windows the chosen
  times reach the sync authority with the session the windows share, before its first cycle. A rebasing adapter publishes after the cycle's pull,
  and while anything in the scope is still downloading or damaged it neither publishes nor applies anything (its keys wait for the next cycle), so a
  record on its way can't be outrun by an older session value. An adapter told it's rebasing takes the synced
  value even where it would otherwise keep a local one that differs from its base (a pinned group tab's home). The rebase ends for an adapter once it applied
  without deferring and with nothing held back. The scope keeps the list of adapters that finished, so one that
  isn't running yet (Settings turned off in What Syncs, pinned tabs off) still rebases on its first cycle when it
  comes back. Bookmarks, history, passwords and extensions live in Chrome's own files and aren't affected; open
  tabs already send only closes made here. A local edit to an existing record that has neither a stamp nor a
  pending choice (for example a profile's colour changed in the moments before a crash) loses to the synced record
  in a rebase (tested in `packages/sync/src/scope.test.ts`, `state/sync/syncDataLoss.test.mjs` and
  `state/sync/settingEditsRebase.test.mjs`: an older session, a backup from the same launch, a rebase cut short, a
  setting changed before a crash).
- **Desktop settings replay.** The session saves a per-setting choice revision with each explicit edit. A local
  receipt pairs the revision with the exact sync record when startup queues it or when the store applies it.
  The store checks the expected revision under the same lock as the replay write. A subsequent local edit keeps
  its value and can publish even if the clock stood still or moved backward. Older time-only receipts still use
  the saved choice time. Remote record ordering still uses the sync clock.
- **Joining.** A scope set to wait for the other devices (`awaitRemote`: the app scope of a Mac
  that connected with a recovery phrase, and each profile scope it paired) joins once it has read
  a file from another device and nothing in it is still downloading or damaged, or a day after
  that held it back, and in any case a day after the scope first waited (`awaitSince`), so a scope whose
  only file from another device never downloads doesn't wait for good. That day is a fallback with a known risk: a
  scope that joins by it without having read a file from another device starts publishing its own settings, profile
  names, colours and switches, stamped now, so a file that was still downloading and arrives later loses to them where
  both hold the same record. The alternative, waiting with no limit, would leave a Mac in "First sync in progress" for
  good when a file never arrives (#1945; before, the first file from
  another device was enough, so a Mac whose
  iCloud Drive was still downloading published its own settings, colours and switches over the
  ones still on their way). Local data is published before remote data is applied, so joining is a union: no
  local bookmark, visit or password is lost. Settings and profile names are the exception
  (`adoptRemoteOnJoin`): a joining Mac takes the synced values and doesn't publish its defaults
  until it has read another device's file (`awaitRemote`). Pinned tabs, pinned groups and open tabs are keyed by each
  computer's own tab and group ids, so a union would give a computer that joins with the same pins, groups and tabs a
  second copy of each (#12569). Their adapters publish nothing until the profile scope has joined, and the joining
  apply first lets each local pinned group, pin and open tab that has never synced take the key of an unclaimed
  remote record for the same thing: a pinned group with the same name, a standalone pin with the same home page
  (never the page it happens to show), a group member with the same page or home in the same group, an open tab with
  the same page. Claims run before any pinned-area adapter applies, so a remote row or tile folder lands on the
  claimed tab, and a claimed group keeps the members only this computer had, which then publish into it. Each record
  and each local item is claimed at most once, only a computer joining another one claims, and nothing is deleted,
  so a pin only one computer had is kept (tested for every overlap of two computers' pins and groups in
  `crates/ardia-sync/src/join_claims_tests.rs`). Duplicates made by
  earlier builds stay until removed by hand. Data that existed before sync was
  turned on (passwords, history) is published with its own creation time
  (`Clock.at(editedAt)`), so it doesn't beat a later edit made elsewhere.
- **Version vectors.** `vv[device]` is the highest seq such that every file of that device up to
  it is in the replica. Seqs that arrive out of order wait in `extra` until the gap fills
  (tested).

### Compaction

- **When.** A device writes a snapshot of its replica when no snapshot has been written in 10 minutes
  and the logs it would newly cover (applied here, not covered by the newest snapshot in the folder) number
  more than 40 and either reach 400 or weigh a quarter of that snapshot. Files an earlier snapshot already
  covers, waiting out their hour, don't count, nor do logs past a gap that no snapshot can retire. A snapshot
  is the whole replica (a profile with full history is about 3 MB), so this keeps a day of browsing, a log
  per 15-second cycle, to a few snapshots instead of one every 10 minutes (#1118; tested in
  `scope.test.ts`: 8 hours of steady edits write 5, not 48). With no snapshot yet, 40 logs are enough.
  Each snapshot goes to the folder once, under a new file name.
- **What it leaves out.** Tombstones older than 45 days are dropped from the snapshot, and so are
  history records older than 90 days.
- **What it removes.** Then it removes, once they're an hour old, the files the snapshot covers:
  logs `(d, s)` with `s ≤ vv[d]`, and snapshots whose `vv` it dominates. A cycle that writes no snapshot
  removes the logs this device's newest snapshot covers once they're an hour old, so covered logs don't wait
  for the next snapshot. It never removes a snapshot: only a cycle that has just written a replacement does,
  since two Macs' snapshots with equal vectors dominate each other and pruning each other's without a
  replacement would empty the folder for a Mac joining later (tested: concurrent compaction, then concurrent
  idle cycles an hour later, then a new Mac joins and gets every record).
- **Why that's safe.** A snapshot is self-contained, so any device can start from it, and
  concurrent compactions only remove files covered by their own snapshot.
- **Missing logs keep tombstones.** While a replica is missing a log that a later one from the
  same device skipped past (its version vector has a gap), compaction keeps tombstones up to
  90 days instead of 45, since that log could hold an older write that would otherwise come
  back. A log that never shows up holds them for 90 days at most (tested).
- **Known residuals** (each pinned in a test):
  - A log delivered after the hold (45 days, or 90 while this replica sees a gap) can bring a
    deleted record back.
  - A snapshot doesn't carry its writer's gaps, so a Mac that joins from it while a log is still
    missing, and doesn't see a later log of that device itself, holds tombstones 45 days, not 90.
  - A log that never arrives keeps its gap open, and the later logs of its device that the gap
    keeps from being covered stay in the folder.
- **Not done: causal stability.** Dropping a tombstone only once every device has applied it and
  everything written before it would close these, but it's a separate project. An attempt
  (reverted in 7b334d07) showed what it has to get right: stability must count writers whose files
  haven't arrived yet; rebasing a device must not clear the base adapters rely on (the passwords
  adapter then republished an old password over a newer one); a device's incarnation and its
  journal must be saved together, or a restart drops a durable batch; and a restored backup
  must not reuse an incarnation and sequence numbers, or its edits are ignored. It also has to
  run its upkeep in small scopes (under 40 files) and not trust wall clocks for retirement.
- **Collected tombstones.** A device that missed a deletion whose tombstone has since been
  collected still learns of it. Applying a snapshot drops every local record whose origin file
  the snapshot covers but which the snapshot doesn't contain (`ingestSnapshot`). A log a snapshot
  covers is never replayed after it, so a collected deletion can't come back.
- **Old snapshots.** The same holds the other way round. A snapshot record whose origin this
  replica has already applied (its version vector, which is never collected), for a key the
  replica no longer has, is a deletion already applied and is skipped. So a snapshot put back in
  the folder after its tombstones were collected (a replay, a late backup restore) brings nothing
  back (tested). There's no format change. A 0.2.10 Mac still takes such records in, but the
  next snapshot from a newer Mac covers them and leaves them out, which removes them there again.
- **A device offline for weeks.** It reads the newest snapshot and whatever logs came after,
  applies them, and publishes its offline edits (tested). The one gap: an edit made offline to a
  record that was deleted elsewhere, whose tombstone was collected more than 45 days ago, comes
  back as a new record.

### Order

Bookmark folders and the pinned container are ordered by fractional positions (`order.ts`,
base 62, never ending in "0"). A move changes the moved item's position only. Positions are
assigned by keeping the longest increasing run of known positions, so two Macs reordering
different items merge. Equal positions (two inserts in the same place) sort by id and are
separated on the next publish.

## What syncs

Per profile: each synced profile is its own scope, with its own opt-in (Settings › General › Sync ›
Profiles).
- On joining, Personal pairs with the synced default profile and other profiles pair by name.
  - Pairing waits until the folder shows what to pair with: the synced default profile's record, or other profiles'
    records with nothing left downloading or damaged in the app scope. A Mac that joined while the other Mac hadn't
    written its profiles yet, or while iCloud Drive was still downloading that file, used to pair with what it had
    read so far: Personal got an id of its own, received none of the other Mac's Personal data, and both Macs then
    offered the other's Personal as a new profile (#514). A day after joining it pairs with whatever it has, so a folder
    whose other devices sync no profile doesn't keep it waiting. Until it pairs, no profile is offered to add. Pairing
    also waits while anything in the app scope is still downloading or damaged, even once the default record is in, so
    a profile whose record is in a later file pairs by name instead of getting an id of its own and showing on the other
    Mac as a second copy (#1945, tested in `state/sync/syncDataLoss.test.mjs`). A theme or preset picked on a profile
    before it pairs is kept (`themesChosenWhileJoining`). Known residual: a Mac that paired early before these fixes
    keeps its pairing, with two records left in the folder.
- A profile missing from this Mac's session keeps its link (#1577): a build that reads an older or newer `session.json`
  than the one sync last saw, or a session restored from a backup, can lack profiles `sync.json` still links. The link
  stays, its scope is left alone, the profile is offered as Add to This Mac, and adding it gives it back its old id, so a
  session that still has it lines up again. The scope starts over from what's synced, but keeps its sequence number,
  outbox and journal, so the other devices take this Mac's next batch instead of reading it as one they already have,
  and the records those queued batches hold are put back and applied, so a pin still waiting to be sent comes back too.
  The new scope also owes a rebase (`rebaseScopes`, saved before its first journal entry), so if a crash leaves the old
  scope's checkpoint on disk with only the new scope's later changes on top, the old base entries can't be read as pins
  deleted here.
  When the old id can't be reused (its data is still waiting to be deleted), the link moves to the new id. A link
  retires only when the profile is deleted on this Mac (the store's `deleteProfile` tells the engine; on Linux and
  Windows a window that isn't the sync authority forwards it as `retireProfile`, which the authority applies once the
  deletion reaches its own store; a forward no authority answers is tried again every 15 s for 10 minutes, and a window
  that has become the authority meanwhile retires the profile itself). Before, a missing profile was taken out of sync at once and came back under a new
  sync id, a second copy on every Mac.
- A synced profile this Mac lacks is offered as "Add to This Mac", with "Add All" when there are several.
- Profiles that share another's data (Dia's "Share data with another profile") sync their tabs;
  the shared data syncs with the profile that owns it.
- Which profile's data a profile shares travels as `share:<sync id>` (the owner's sync id), so "Add to This Mac" makes
  it share this Mac's own copy of that owner, adding the owners it leads to first when this Mac lacks them (the whole
  chain is worked out before anything is created). When an owner's `prof:` record hasn't arrived yet, the profile
  waits ("Waiting for the profile it shares data with to sync") rather than getting data of its own. Records from
  different Macs can disagree, even into a cycle; the lowest sync id in a cycle owns the data, so every Mac resolves it
  alike. A profile already here keeps the data it has.
- A profile's sharing is fixed for its life, so `share:` is written once: a Mac publishes it for a profile that shares a
  synced owner's data only while the scope has no record of that key (one a 0.2.38 Mac kept unapplied counts), and
  only after the cycle's own pull of the app scope, and only when that pull left no download and no damaged file
  unresolved (`publishAfterPull`, decided in `fileHealth.ts`; a download stops counting a day after the scope first saw
  it pending, kept as `pendingSince`, and a damaged file is set aside a day after it was first damaged, kept in
  `damaged`, whatever it did in between; a time ahead of the clock counts as now, so a file iCloud never brings down
  can't hold it back for good), so a Mac back on an older saved state sees what's out there first. Such an adapter
  still takes its timestamps in the cycle's first pass, before the pull, so a newer edit from another Mac pulled in
  the same cycle beats an older one held back here (pinned homes rely on it). A sharing profile's `prof:` goes out with its `share:`, in the same batch, so no
  Mac offers it without its sharing. Local deletion preserves the record, so a profile offered again by "Add to This Mac"
  shares as before. Sync keeps any existing local data assignment. Known residual: a value another Mac published that this Mac
  hasn't pulled yet can lose to this Mac's, when a profile's owner starts syncing here mid-session (the cycle's first
  publish runs before its pull); both Macs then keep their own data.
- Removing a profile from Sync checks incoming `share:` records against local data ownership and the synced profile
  lists published by other desktops. A pending download or a desktop without a profile list keeps the dependency
  protected. Once no desktop uses it, explicit removal also tombstones the stale sharing record at its confirmed
  version. This leaves the sharing profile and its local browser data intact.
- Limit: a profile that shares the data of an owner deleted on its Mac publishes no `share:`; on other Macs it gets
  data of its own, as before 0.2.39. That data group's bookmarks, history and passwords no longer sync from that Mac
  anyway: only a profile without `dataId` syncs data.

| Key | Scope | What | Notes |
|---|---|---|---|
| `set:<name>` | app | the settings that follow the user (`SYNCED_SETTINGS`: search engine and custom engines, appearance, address bar, tab layout and behaviour, bookmarks bar, full URL, muted sites, clean-up, keyboard shortcuts…) | not window sizes, battery saver, extension engines or the default profile id. A setting this Mac doesn't follow yet (one added in a newer version, received while it ran an older one, which counted it applied) takes the synced value once it does, unless it was chosen on this Mac: each time the saved state loads (an update always relaunches), any synced setting whose value differs from this Mac's and that this Mac never chose goes back to the settings adapter, and waits there while settings sync is off (tested) |
| `prof:<sync id>` | app | a profile's name, colour, icon (`d` for the default) | deleting a profile on one Mac doesn't delete it on another. A `th` field written by development builds of 0.2.40 is read once, as the profile's theme, when it has none |
| `pth:<sync id>` | app | a profile's custom theme `{ t }`, or `{ preset: true }` after going back to a preset colour | its own record, so a rename and a theme change on two Macs both survive, and Macs before 0.2.40, which rebuild `prof:` from what they know, never strip or republish it (tested with a 0.2.38 adapter). Written once a profile has had a custom theme. A profile paired on joining takes the synced theme (or a legacy `th`) before it can publish its own, and a legacy `th` never applies once a `pth:` record is known (tested). A profile paired on joining or added from sync is adopting (`themeAdopting` on its link in `sync.json`, so a restart keeps it): its theme isn't published, with no time limit, until its `pth:` record is applied (also by an older build: a valid `pth:` already in the base ends it when the state loads and after each app-scope sync), a pull with nothing downloading, damaged or given up as bad shows there is none, or the user edits its theme or picks a preset on this Mac. Every change to the flag is made in `syncThemes.ts`, the same as v0.2.43-nightly.4 would (tested against its code). Turning the profile's sync off and on keeps it adopting. Other profiles, and links from before this flag, publish edits at once, whatever else is still downloading; none publishes over a `pth:` record that has arrived but isn't applied yet (tested). Older Macs keep showing the preset colour, which choosing a custom theme doesn't change |
| `share:<sync id>` | app | `{ o }`: the sync id of the profile whose data this one shares | its own key, not a field of `prof:`, so Macs before 0.2.39 keep it untouched instead of republishing `prof:` without it on every cycle; written once while both sync, retained on local deletion and cleared on explicit removal from Sync |
| `ptab:<sync id>` | app | `{ on }`: whether the profile syncs all open tabs | modelled on `pta:` (adopted on joining, by pairing and by Add to This Mac). No released adapter's prefix starts it (`pta:` needs the colon), so older Macs keep it unapplied |
| `dev:<device id>` | app | `{ n (name), k (kind: "mac" or "phone"), f (what it takes: ["send"]) }` | removed when it stops syncing. `k` and `f` are new (the iPhone, and Macs on this build, which republish their record once); a record without them is a Mac that takes no sent tabs, and older Macs read only `n` |
| `bm:<sync key>` | profile | `{ k, p (parent: its sync key, "bar" or "other"), t, u, a (added), pos }` | Bookmarks are Chrome's (BookmarkModel). A node's sync key is its Chrome UUID, or, for a bookmark synced before 0.2.20, its old id (`bm-…`, kept on Chrome's node as meta info `ac_sync_key`); every Mac makes an old key the node `bookmarkUuidFor` gives it, so Macs on either version name a bookmark alike (no renames, no duplicates; tested). Favicons stay local. A node whose folder was deleted elsewhere lands in Other Bookmarks; a cycle from two concurrent moves is broken the same way on every Mac (tested). Nothing is published or applied until the tree has been read from Chrome |
| `h:<url>` | profile | `{ t, n (visits), vt (last 50 visit times) }` for pages visited in the last 90 days | History is Chrome's (HistoryService). Applying a record adds the visits Chrome lacks; a local edit is a visit the record doesn't have, so Macs settle on the union of their visits (tested). Not deletions: older history (it stays on the Mac that has it and is dropped from snapshots), URLs past the newest 100,000 the app reads, and pages Chrome doesn't keep (`ardia://`) |
| `tabs:<device id>` | profile | `{ n (device name), k?, tabs: [{ u, t }] }`: that device's 30 most recent open tabs | only its device writes it. It feeds the overflow menu's "Your Devices". The iPhone adds `k: "phone"`; Macs leave it out and read the kind from `dev:` |
| `otab:t:<tab key>`, `otab:g:<group key>`, `otab:on` | profile | a regular tab `{ u, t, pos, g, a }` (its page and title, its place in the profile's one order, its innermost regular group's key or `null`, and when it was last selected, to the minute) and a regular group `{ n, i, c, p }` (name, icon, colour, parent group's key or `null`); `otab:on` is `{ on }`, written beside them when the switch goes off or on | only while the profile syncs all open tabs; see All open tabs. The key is the tab's or group's `pinKey`, else its id. No released adapter's prefix starts `otab` (the pinned area's claims `pin…`), so older Macs and the iPhone keep the records in their replica and snapshots and never tombstone them (tested with the 0.2.40 adapters) |
| `send:<uuid>` | profile | `{ u, t, to (device id), from (device id), at (ms) }`: a tab sent to another device | Send Tab to Device; see below |
| `pin:t:<tab id>`, `pin:g:<group id>` | profile | pinned tabs `{ g, u, t, i, ti, pos }` and pinned groups `{ n, i, c, pos }` (Dia's pinned container) | they arrive as unloaded tiles in the window showing the profile and load when selected; when no window shows the profile they join its parked pins. A pinned group's members always live in the group's window, and sync never moves a tab between two open windows: a pin synced into a parked group is parked with it, a parked member joins a group open in a window, a group whose member is open in another window moves to that page's window (the mirror then gives the profile's other windows unloaded copies), and a member open in a third window stays there as a regular tab while the group gets an unloaded copy. A key resolves to the profile's pinned tab or pinned-group member; only when there is none does it fall back to a regular tab that still carries the key (a pin unpinned on this Mac, kept open), preferring one with a page, so another Mac's re-pin takes that page back instead of adding a second tab. A tab sync pins as a tile or row leaves any regular group it was in, as pinning it here would. A member whose pinned group has a tombstone (unpinned or deleted elsewhere) becomes a standalone pin, even if a regular group with that id is still here; one whose group has no record yet (its batch hasn't arrived) shows as a standalone pin meanwhile, its record keeps that group and position while local edits to its other fields (a rename, a new icon) still publish, and it joins the group when the group arrives. A missing group counts as not arrived only when this Mac never had it, has no record of it, and first saw the wait less than 90 days ago, by its own clock (the deadline is saved with the session), as long as a gap holds tombstones (Compaction). Past it the member publishes as a standalone pin, checked on every sync, so an idle Mac gets there too (tested). A tombstone removes only what is still in the pinned container: a group or tab this Mac already kept as regular stays. A pinned group record for a group this Mac keeps as regular (it unpinned it, and another Mac restyled or re-pinned the pinned one) becomes a separate pinned group, so the regular group keeps its name, style and tabs (tested); a member record that names such a group while its pinned group has a tombstone leaves the regular member where it is. One conflict is left: a page change on a member made while another Mac unpins its group can win the member's record. Depending on which Mac syncs first, the member then either follows the unpin, or stays pinned on its own and the unpinning Mac's regular group goes if that was its only tab; both Macs agree and the tab is kept (tested). Settling it needs placement times in the records. Pinning, unpinning into or out of a pinned group, moving a tab between tiles, rows and groups, re-pinning a group or moving a pin to another profile records a pending placement choice (`pinChoices`, like the row choices), so the next sync republishes that record with a fresh timestamp even when its value is unchanged and a later explicit choice outranks an older edit still in transit. A pin's page is published as 0.2.38 does: a member sends the page its copy shows, a tile sends its home URL, both send the copy's title, and applying a record sets the page of a copy that isn't loaded. The copy published is the one in the profile's frontmost window. Known residual: two Macs with the same pin loaded at different pages keep sending their own page on each sync, so the record moves back and forth between them (tested). Nothing is lost, and it stops once either copy unloads or both show the same page. Earlier builds held a page back until it changed locally, but every version of that (a per-copy baseline) let a real navigation go unsent in some case, so it's gone. The group a member waits for and its deadline live in `pinSync`, a side table by profile and pin key saved with the session and pruned like `pinChoices`, so parking, reopening, mirroring and relaunching keep them. Unpinning on one Mac removes the tile on the others. A record's key is matched only to that profile's tabs and groups: when the id is already another profile's tab or group on this Mac (a pin moved between profiles), the pin gets a new local id with the key kept as `pinKey`, so neither profile's records touch the other's pin. A group's `c`, here and in a nested pinned group's `pinn:g:` record, is `null` for Neutral or one of Chrome's nine colours, the values every released version can draw; a group set to None (no background or outline, issue #206) sends `null` there and its None in a `pgc:` record |
| `pinrow:<tab id>` | profile | `1` for a pinned tab shown as a row, `0` for one this Mac chose as a tile | Rows are pinned tabs: their `pin:t:` record is the same as a tile's (order included), so a Mac on a version before rows shows them as tiles, and since it never writes `pinrow:` keys its edits can't turn a row into a tile. A Mac publishes `0` for a tile once it has seen a mark for it. Each tile or row the user chooses there (pins it, or moves it between tiles and rows) is a pending choice kept per profile and pin key (`pinChoices`, saved with the session, so closing windows, parking and mirroring can't lose it); the next sync republishes its mark with a fresh timestamp even when the value is unchanged (unless that mark is already queued in the scope's outbox or journal, or the scope already holds a record whose HLC is not older than the choice's: each choice is stamped with an HLC from the sync clock when it's made (`editClock.ts`, the clock the cycles run on, which has observed every record pulled, unapplied ones included), so a choice made after seeing a record outranks it even when another Mac's clock runs ahead, and once its own publication or a later edit from another Mac is in, a choice restored with an older session is inert and can't be stamped again over that later edit; tested), and drops the choice only once that batch is on disk, so a later choice outranks an older mark still in transit and survives a crash. A pin moved to another profile takes a new choice there, and the source keeps its own while a window there (or the parked set) still has the pin; a choice goes when its pin is unpinned or its profile deleted (also when loading a session, which also raises the generation counter above every loaded choice); a tile it only received publishes nothing, and a mark for a tab it has never had is never deleted. A mark that arrives before its tab is applied when the tab's `pin:t:` record lands, also when that tab is still open there from before an unpin. Unpinning deletes the mark (the rows adapter runs before `pin:`, so it still sees the tab's `pin:t:` record). A mark deleted by a pull (an unpin on another Mac, or a snapshot that left it out) changes nothing here: the `pin:` adapter applies the unpin, so the tab is never turned into a tile first and sent back over the deletion as a local edit (a pinned row deleted on another Mac while this one was away past tombstone retention came back as a tile; tested). A tab unpinned on an older Mac leaves its mark behind, unused unless that tab id is pinned again |
| `tilefold:<tab id>`, `tilefold:n:<folder id>` | profile | `{ f }`: the tile folder a pinned tile is in; `{ n }`: a folder's name | Tiles can sit in a folder tile in Top Apps (2026-10-23). A member's `pin:t:` record is a tile's (order included), so a Mac on a released version shows the folder's tabs as plain tiles side by side and loses none of them; it never writes `tilefold:` keys, so its edits (rename, reorder, close) leave the folder alone, and its unpin takes the tab out of the folder here. Member records carry membership only. A folder's name lives in its `tilefold:n:` record alone, so the newest write wins, by the record's sync timestamp like any record. A Mac writes it only for a name chosen on it (a rename, or a new folder given a name); a name it took from sync, or a folder whose name hasn't arrived yet (it shows as "Folder"), writes nothing, so joining, waiting or tidying can never make an older name look newer. Like `pinrow:`, the folder adapter runs before `pin:`: a mark that arrives before its tab files the tab when its `pin:t:` record lands, a mark for a tab never seen is never deleted, and an unpin deletes the mark, here or on any Mac (a released Mac's unpin leaves a `pin:t:` tombstone, and the mark goes with it). A folder's name record is deleted by the Mac that sees the folder go. A folder left with one tab on any Mac becomes that tile again there, parked pins included, and the deleted marks carry that to the others; a member moved to another profile leaves its folder. Tested against the 0.2.38 adapter, delayed files (concurrent renames, a name arriving after its tabs), a Mac joining and parked pins (state/sync/tileFolders.test.mjs) |
| `pgc:<group key>` | profile | `"none"` while a pinned group (top-level or nested) is set to None | Released top strips look a group's colour up in a table of nine and throw on any other value, so `pin:g:` and `pinn:g:` carry None as `null` (Neutral, which those builds draw, and which since #154 shows no box at rest) and this record says it's None. No released version's prefix starts it, so older Macs keep it unapplied. A group is None here only while its `c` is `null` and this record is live: a colour chosen on an older Mac (a non-null `c`) wins over a stale record, and the next current Mac to sync deletes the record; a rename there sends `null` again and keeps None. The record is deleted when the group here takes any other colour, or when both its group records are deleted; one for a group this Mac doesn't have yet is kept. Its adapter runs before `pin:`, and `pin:` reads it when it applies a group, so a group arriving with its record arrives as None (state/sync/pinned.test.mjs, with the 0.2.40 adapters) |
| `pgh:<pin key>` | profile | the home URL of a tab in a pinned group, as a string (the page it was on when it joined, or the one Replace Pin or Edit Pinned Page set) | Tiles and rows keep their home in `pin:t:`'s `u`; a member's `pin:t:` still sends its current page, as 0.2.38 reads it, so this record carries the home beside it. No released version's prefix starts it (their pin adapter claims every `pin…` key, so it can't be one), so older Macs keep the records unapplied in their replica and snapshots and never delete them. The homes adapter runs before `pin:`: a tab that lands in the same pull as its home gets that home, and one already here is updated, unless its home was changed here since the last sync (that edit is published and wins). A Mac that gets a member before its home takes the page as its home, and publishes a home only over its own last synced one or when the scope has no live record for it, and only after a pull with nothing downloading or damaged this session, so a guess never replaces a home chosen elsewhere that it has seen. A member that leaves its pinned groups here deletes the record, and so does an unpin from any Mac, an older one included (its `pin:t:` tombstone). A deletion pulled from elsewhere changes no tab; the `pin:` adapter decides where the tab goes. Known residual: a home chosen in a Mac's first cycle of a session goes out in the batch after its pin's, and a Mac that has read the pin and not that batch, with no download pending, sends its guess (the pin's page, usually the same URL). Tested with a member arriving with its home, an edit, and the 0.2.40 adapters (state/sync/pinned.test.mjs) |
| `pord:g:<group key>` | profile | `{ a }`: the pin key of the row a top-level pinned group follows in the pinned section, or `null` above every row | Since 0.2.40 rows and pinned groups share one order. The `pin:` records keep the older shape and order (tiles, then rows, then groups, each in the user's order), so Macs on older versions, which sort rows ahead of groups, find nothing to correct and never publish their sorted order back; the interleaving lives only in these records, which they don't read, own or tombstone (no key of theirs starts with `pord`). Applying sorts rows and groups by `pin:` and then puts each group after its row, so an older Mac's reorder among rows or among groups still comes through and the groups follow their rows; a group with no record, or whose row is gone, goes after the last row. Published from the profile's frontmost window, or from its parked pins when no window shows it, and applied to both. A record whose group hasn't arrived yet is kept, and so is one whose row isn't a row here yet: it is never republished while it waits, with no deadline and nothing read from the local clock. The row counts as arrived only as a row (a tile that another Mac turned into a row waits for its `pinrow:` marker), and the wait ends early only on evidence, newer than the order record, that the row stopped being one: its `pin:t:` tombstone, a `pin:t:` record putting it in a group, or a `pinrow:` marker saying it's a tile. Any other change to the row (its title, its icon) and anything older than the order record leave the wait alone. Meanwhile every group whose record names a row this Mac doesn't have goes after the last row, in `pin:` order, so Macs holding the same records show the same order; a group with no record at all keeps the place `pin:` gives it. Only an explicit local choice replaces it: moving a pinned group or row on this Mac (a drag, Move Up/Down, a menu command, pinning or unpinning into a place) marks the groups whose place among the rows changed as chosen (`order:<group>` in `pinChoices`; rows added or removed, sync's own changes and the waiting fallback never do), and the next sync republishes their records with a fresh timestamp and clears the mark. A row deleted for good, whose tombstone was compacted away, leaves its record waiting until someone moves the group. Known and accepted: a Mac that was away past tombstone retention gets that deletion from a snapshot, which leaves no tombstone, so it can't tell the departed row from one still on its way and keeps the group waiting after the last row, so the group can sit in a different place there than on Macs that saw the tombstone, until someone moves it (skipped test in state/sync/adapters.test.mjs). Only the group's own `pin:g:` tombstone removes a record, never not finding it (tested against a pre-0.2.40 adapter, 0.2.38, out-of-order delivery and parked pins) |
| `pw:<origin>\n<username>` | profile | `{ o, u, p }` | see below |
| `ext:<id>` | profile | an extension: `{ on, inc, pin }`, or `{ removed: true }` once the user removes it (older `ext:v:<id>` approval records are ignored and no longer published) | Chrome Web Store extensions only; see below |

### All open tabs

A profile can sync every open tab, not just its pinned ones, Arc-style: Settings › General › Sync › All Open Tabs, one switch per
synced profile, or Settings › Profiles › the profile › Sync All Open Tabs. The switch is `Profile.syncTabs` and syncs as
`ptab:`. Tab sync runs for a profile when it syncs on this Mac, its switch is on and What Syncs › Open Tabs is on here.
It covers profiles that share another's data (tabs are each profile's own).
- **What goes.** The profile's regular tabs in its main windows (not pinned, not in a pinned group, not a peek, not a
  live folder's item) whose page is http or https. Private windows, Little Ardia, blank New Tab pages and `file:` pages
  stay local; a tab that navigates to one keeps its last record. Positions are one order per profile, but a Mac keeps a
  position as long as it's in order within that tab's window, so two Macs that spread the same tabs over different
  windows settle instead of resending the order (tested). Collapsed groups, splits, zoom and mute stay local.
- **Arriving.** A record for a tab this Mac doesn't have opens it unloaded (like a lazily restored tab) in the window
  showing the profile (`homeWindow`), at its place among the synced tabs, never selected and never in front. Its id is
  the key when that's free, else a new id carrying the key as `pinKey`. A record's page and title reach a copy that
  isn't loaded; a loaded copy keeps its page. A page is sent only when this Mac's copy navigated since it last looked,
  so two Macs showing the same tab at different pages don't send theirs back and forth (unlike pins). The last-selected
  time takes the later of the two, so Clean Up agrees across Macs. Moves and group changes rearrange the synced tabs
  within each window; sync never moves a tab between windows, so a group whose tabs sit in two windows here is two
  groups with one key.
- **Closing.** Only a close made here goes out as a deletion: a store watcher (`closed_open_tabs` in
  `crates/ardia-sync/src/adapters/pinned/open_tabs.rs`) records each regular
  tab (whatever its page, so one that navigated to a page that doesn't sync still closes its old record) that leaves while its window stays, while another main window still shows the profile, or by ⌘W on a window's last
  tab, and keeps the list in `sync.json` (`tabCloses`) until its batch is on disk. A tab moved to another profile, or whose
  key changes, counts as closed in the profile it left. Clean Up, by hand or automatic, stays on this Mac: a tab that
  goes to Recently Cleaned sends no deletion, so one Mac's clean-up never closes tabs another Mac is using. This Mac
  doesn't reopen a tab whose key is in its Recently Cleaned list, even when another Mac edits it: the list is the
  memory, saved with the session in the same change as the sweep. Bringing one back from Recently Cleaned restores it
  under its old key when no tab or parked pin holds that key, so the other Mac's tab isn't doubled, whatever page
  either Mac is on. Once the entry leaves Recently Cleaned (it keeps 100 entries, or a whole larger sweep, and drops
  entries older than a week), a tab still open on another Mac comes back unloaded (tested). A
  deletion from another Mac closes the tab here and puts it in Recently Closed, so it can be reopened; a selected tab hands the selection to its neighbour as a normal close does, and a window left
  with nothing gets a New Tab page instead of closing.
- **Quiet profiles.** When no main window here shows or holds the profile (its last window closed, the app windowless,
  a launch without session restore), its adapter publishes only the closes it has recorded and applies nothing. Every
  sync with a window for the profile checks for live records that have no local tab and weren't closed here, and opens
  them unloaded; a tab reopened with the window whose page matches such a record takes its key instead, so nothing
  doubles. The check needs no memory of the window closing, so closing and reopening between two syncs works too. Quitting and relaunching with the
  session restored publishes nothing (tab ids survive a relaunch; tested).
- **Pins.** A tab pinned on one Mac deletes its `otab:t:` record and goes out as `pin:t:` under the same key; the pin
  adapter, which runs first, pins the other Mac's regular tab, so it isn't doubled. Unpinning gives it back. A pin's
  page counts as looked at when the pin adapter writes it: `applyPinned` compares the profile's tabs and parked pins
  before and after it applies, and hands every page it set (a pin another Mac brings back, a sleeping copy a `pin:t:`
  record moved, and the copies the mirror moves with it) to `openTabsPinPageWrites`, which keeps them in the open-tabs
  memory of that scope (weakly keyed by the scope, so a deleted scope takes them along). A loaded pin whose page the
  record left alone gets nothing. Pages are taken only while the profile syncs all open tabs and no newer `otab:on`
  says it went off, and every hand-over and extraction drops pages for keys no tab or parked pin holds and pages no copy
  or parked pin still shows. On unpin, a copy whose page is the one looked at, or one the pin adapter set, keeps the
  other Mac's newer record; any other page is a navigation made here and is sent. A pin this Mac hasn't seen as an open
  tab or had a page set on by the pin adapter since launch has no page looked at, so it keeps the newer record unless
  the record is gone. The remembered page of a key goes once no tab or parked pin has it and its record is
  deleted or compacted away, also while the profile has no window (tested).
- **Turning it off.** The Mac where the switch went off tombstones every `otab:` record of the profile and writes
  `otab:on` `{ on: false }` in the same batch (and keeps tombstoning stragglers while it stays off, `tabsRetire` on the
  profile's link; it stops as soon as a newer `otab:on` `{ on: true }` shows the switch went back on elsewhere, even
  before that Mac's `ptab:` arrives). A Mac still on reads that marker first: when it is newer than its own `ptab:` record it publishes and
  applies nothing for the profile, so the deletions never close its tabs even when the profile's files arrive before the
  app scope's (tested); a Mac that sees it go off from
  elsewhere, or turns Open Tabs off, forgets its base for them. Every Mac keeps the tabs it has. Turning it on is a
  union: this Mac's tabs publish and the live records arrive, matched by page as above.
- **Known residuals.** A page a Mac navigated to just before quitting, before a sync sent it, isn't sent after the
  relaunch until that copy navigates again. A tab closed in the last moments before a crash (not a quit) can come back.
  A tab another Mac changes while this one closes it can come back by last-writer-wins. A Mac offline while the switch
  went off and on again sees only the newer `otab:on`, so the deletions close the tabs only it had. Two Macs that turn
  the switch on before either has synced, with the same page open under different tabs, keep both copies. Tabs another Mac published
  before it saw the switch go off stay live until the Mac that turned it off deletes them on its next sync. Tested in
  `state/sync/openTabs.test.mjs`.

### Sent tabs

A tab sent to another device (the tab menu's "Send to <device>" on a Mac; the iPhone sends from its own app).
- **Sending.** The tab's page and title go out as a `send:` record in its profile's scope, under a fresh lowercase UUID,
  addressed to one device. A Mac lists only the devices whose `dev:` record has `f` containing `"send"`, other than
  itself: an iPhone always (it syncs every profile), a Mac only if it has written to that profile's scope. The send
  waits in `sync.json` (`sends`) until its batch is journalled, so it survives a quit before the next cycle.
- **Receiving.** A record addressed to this Mac opens as a new background tab in the frontmost regular window showing
  its profile (a new window if none), never taking the current tab's place, with a toast ("Tab from iPhone", the
  page's title, Show). Only http and https pages open; anything else addressed here is deleted unopened. The session
  is written before the send is marked as received, and the received mark (in `sync.json`) before the record is deleted
  by the next publish. A crash before that can open it twice; it can never lose it. A send that can't open yet (its
  profile isn't here) waits and is retried.
- **Cleaning up.** The receiver deletes the record (a tombstone) once it's open. The sender deletes its own sends
  after 7 days if nobody took them. Nobody else ever touches a send: records addressed to other devices are left as
  they are. A Mac before this build has no adapter for `send:`, so it keeps the records in its replica and snapshots
  untouched, and opens its own once it updates (tested).

### Extensions

What Chrome Sync does for extensions, through our folder (`packages/sync/src/extensions.ts`, the app's host in
`apps/browser/src/state/sync/extensions.ts`, Chrome's side in `engine/chromium/…/ardia/ac_extensions_sync.cc`).
- **What syncs.** Extensions from the Chrome Web Store that Chrome itself would sync (`sync_util::ShouldSync`:
  installed by the user from the store, not by default, policy or a component, not blocklisted, no other update
  URL), and not themes or apps. Unpacked extensions, Ardia Scripts and uBlock Origin (bundled) stay on their Mac. Per
  extension: on or off (the user's choice, Chrome's `DISABLE_USER_ACTION`), allowed in private windows, pinned to
  the toolbar (Chrome's saved pin, not whether it shows now). Not synced: its data and settings (`storage.sync`
  included), site access.
- **Installing.** A record for an extension this Mac lacks hands Chrome a sync install
  (`PendingExtensionManager::AddFromSync`, as `ExtensionSyncService` does) with `on: false` and `inc: false` and no
  synced permission grant, and first saves a `held` note in `sync-extensions.json` (if saving that note fails, the
  install is skipped). Chrome fetches it from the Web Store turned off and out of incognito, and sync never turns a
  held extension on or grants it permissions; while it is held and off, this device skips publishing its state so it
  doesn't turn the extension off on other devices, and ends the hold once the user turns it on here. Joining also
  never turns on an extension that is already installed and off here. So serving an older authentic copy of the sync
  folder to a joining device cannot silently re-enable a removed extension with its old permissions. `ext:v:` approval
  records from older builds are ignored and no longer published. A record that arrives while an install is pending
  updates its pin before it lands, and an install isn't published until it has taken the synced state. One that never
  lands is retried once per session, then hourly.
- **Removing.** Only the user's own removal (Settings › Extensions, the extension's menu, the Web Store, Chrome's
  extension page) is recorded, from the event Chrome reports (never from an extension going missing), with a
  revision Chrome's side mints so a quick remove and reinstall isn't lost. The record becomes `{ removed: true }`, a
  live value rather than a tombstone, so compaction and older Macs keep it. Sync never uninstalls anything: the
  other Macs keep their copy, stop installing it, cancel a sync install of it that's still waiting, and don't
  publish their copy back. An install of it that was already downloading still lands there, and isn't counted as
  the user's. Installing it again anywhere writes a newer record, which wins.
- **Joining** is a union: a joining Mac takes the synced state for extensions both have, keeps its own (and
  publishes them, also one the record says was removed). A Mac that was already syncing before this version
  doesn't publish an extension it holds a record for until it has applied that record.
- **Older Macs** (0.2.38, the 0.2.39 nightlies) keep `ext:` records in their replica and snapshots without
  applying them. A build whose engine lacks `ac_extensions_sync_*` publishes and applies nothing for extensions.
- Settings › General › Sync › What Syncs › Extensions turns it off; a profile that shares another's data has its owner's
  extensions.

### Passwords

Saved passwords are Chrome's (its password manager).
- **Reading.** Chrome's own API (`passwordsPrivate`) reveals a password only after device
  authentication, so sync asks the engine instead: `ac_passwords_logins` reads both of the profile's password stores
  through Chrome's `PasswordStoreInterface::GetAllLogins`, with no Touch ID prompt. The reply is built in one buffer
  that is wiped after it is sent, the bridge parses it from bytes it then wipes, and every `PasswordString` Chrome
  made for the read is zeroed when it goes (`chromium-password-string-erase.patch`). The strings Foundation parses
  can't be wiped; they live until the seal.
- **All or nothing.** A list reaches the adapter only when the engine answered with one. On the Mac one password that
  doesn't decrypt fails Chrome's whole read (`SkipUndecryptablePasswords` is off there, and nothing is deleted:
  Chrome never clears undecryptable passwords when `--user-data-dir` is set, which ArdiaHost always sets), and the
  engine refuses to read at all with that feature on. A store error, the profile going away mid-read, no reply within
  30 s or a malformed entry all give `null`, so the cycle skips passwords and nothing is tombstoned.
- **Passwordless logins.** Chrome can successfully read an empty stored password blob. Omitting that login from
  a successful read would tell Sync to delete it on other devices. The engine returns `"passwordless": true`
  without a password for these rows, excluding blocked sites and federated sign-ins. When the selected copy is
  passwordless, Sync skips publishing or deleting that key and defers incoming changes to it. Other logins
  continue syncing (#1933).
- **Sealed for JS.** Plain passwords never reach JS (#241). The native read gives JS each login's
  origin, username, creation time and the password sealed with the sync key (AES-256-GCM, its
  own HKDF key, bound to origin and username). The nonce is an HMAC of the login and password,
  so the same password seals the same on every Mac and the adapter can compare without opening
  it. Applying a remote password hands the sealed value back to `ArdiaSync.savePassword`, which
  opens it for that login only and writes through Chrome's API.
- **Keys.** Records are `pws:<origin>\n<username>` → `{ o, u, s }`. Builds before this used
  `pw:` with the plain password; new builds ignore `pw:` records and never tombstone them, so a
  Mac still on an old build keeps its passwords and syncs them only with other old builds until
  it updates. Those legacy records still never reach JS in the clear: `read` and `openLocal`
  seal each `pw:` value's `p` into `s` the same way and drop `pw:` entries from the local base,
  and `write` opens `s` back into `p`, so the folder keeps the old format and an old build's
  records survive a new build's compaction unchanged. The next local state checkpoint holds only
  the sealed form. A document with `pw:` records that can't be parsed or sealed (after replacing
  lone surrogate escapes, which `JSONSerialization` rejects) is never handed over in the clear:
  a folder file is reported as damaged, and a local state or journal file reads as missing while
  `sealLocal` and `write` refuse for the rest of the session, so the files on disk and the
  folder stay as they were and sync shows an error instead of saving a rebuilt state over them.
- **Writing.** Writes go through Chrome's API (`ArdiaServices.savePassword` from the sync module,
  `deletePassword` in `@ardia/ardiacore`), so Chrome's in-memory store and autofill see them at
  once. A changed password is a delete plus an add, done natively only after the sealed value
  opens: the update API needs the device check.
- **Safety.**
  - A read that finds any row it can't decrypt is skipped (a partial list would read as
    deletions).
  - After applying, sync waits until Chrome's store on disk shows the change before reading it
    again.
  - A login changed here but not read yet isn't overwritten.
  - Turning sync off, or turning Passwords off, never removes a password. Only a password
    deleted on another Mac is deleted here.
- **Phones.** The iPhone and Android phones read `pws:` records and never write them. The companion view hands each
  profile its sealed logins with canonical https origins only (`fillableOrigin`) and the profile that owns them
  (`loginsOwner`); native code opens them only for filling inside Ardia after device-owner authentication
  (`apps/phone/ARCHITECTURE.md` › Passwords on iPhone). This never writes a password back to the synced records.
- **Cadence.** Passwords are read at most every 30 s (and at once with Sync Now; pressed while a cycle runs, the cycle after it reads them).

## UX (from Dia's binary)

Settings › General › Sync. Dia puts sync in Account › Sync, with the section icon
`arrow.triangle.2.circlepath`.

- **Off.** The row reads "Sync · Off", with **Turn On Sync** and **Enter Recovery Phrase…**. If
  the folder already has sync data, the primary button is **Enter Recovery Phrase…**, next to
  **Other Options** (Dia's menu: "Set Up Without Another Device", "Enter Recovery Phrase").
  Below is the sync folder, with Choose…. If iCloud Drive is off it says so, links to iCloud
  settings, and offers another folder; test instances never default to iCloud Drive.
  On Linux there's no cloud drive to default to: until a folder is chosen, the button is **Turn On…**, which asks
  where the folder goes and makes an `Ardia Sync` folder inside the one picked. Two picks are used as they are: a
  folder already named `Ardia Sync`, and a folder that already holds sync data, which goes to **Enter Recovery
  Phrase…** instead of starting a second chain (`scripts/linux/linux-port.md` › Sync).
- **Turn On Sync** makes a phrase and shows **Save Your Recovery Kit**, with Dia's copy:
  - "Your Recovery Kit contains all you need to recover your data should you lose access to
    this device."
  - "Save a copy of your Recovery Kit to another device or to the cloud. You'll need it if you
    lose access to this device.", with "another" underlined.
  - A preview of the page.
  - Buttons: Save…, Close, and Other Options (Copy, Share…, Save as Text…).
  - The PDF is "Ardia Recovery Kit.pdf", US Letter as Dia's, with the 24 words and a QR code.
- **Connect with Recovery Phrase.**
  - Dia's copy: "Enter your 24-word recovery phrase to sync with another device.", the
    placeholder "Enter your 24-word recovery phrase", the "%d/%d words" counter, "too many
    words", and Connect / "Connecting…" / Cancel.
  - Once connected, the sheet says "This Mac Is Syncing" and lists the synced profiles this Mac lacks, each with Add
    to This Mac, and Add All (Settings › General › Sync › Profiles offers the same). Until the profiles have paired it says
    "Looking for the profiles on your other devices…", with the files still downloading.
  - It also shows the folder the phrase is checked against, with Change….
- **On.**
  - The status line uses Dia's words: "starting up", "updating", "updated just now" and "not
    syncing · last synced %@", plus "Sync folder unavailable" when the folder itself isn't there (a drive is
    unplugged, iCloud Drive is off, or the folder was deleted), with the reason under the row. Downloads still to come
    add "· waiting for N files to download". A cycle that finds the folder or this phrase's data gone at any point,
    at its start, on a write or on a read, reports that state and never "updated": a whole folder gone is "Sync
    folder unavailable", this phrase's folder gone from a folder that is there is the waiting state below. A failed
    write is placed by asking for the folder's state (the Mac's `ERR_SYNC_CHAIN_MISSING` and the Linux and Windows
    engine's `ERR_SYNC_FOLDER` alike), Recreate's first upload included; when the folder and chain are already back
    by then (a drive that reconnected), the cycle runs again at once instead of reporting anything, and only a second
    such failure in a row counts as missing. Each outage is one record in `sync.json` (`chainOutage`: the folder, the
    consent token it was first seen under, and whether it was counted), cleared only by a cycle that finds the chain
    healthy. It is counted at most once, and only if that token is still the current one, so an outage first seen with
    sharing off is never counted, and a relaunch neither loses nor repeats the count. The Mac's read reports a missing chain itself. Linux and Windows read a missing
    chain as an empty folder, so an empty read of a scope whose files this computer knew checks the chain at once,
    and an empty read of a scope with no known files has the cycle check the chain once before "updated".
  - **Recreate Folder…** takes the place of Connect Another Device… only when the folder is missing ("Sync folder
    unavailable"), never in the waiting state: a cloud folder can look empty, or hold only `.DS_Store`, while its files
    are still downloading, and a new chain there would race the one arriving (`folderRecovery.ts`). After a confirm it
    saves what this Mac owes the new folder to `sync.json` first (the scopes whose snapshot is owed, and a mark that a
    whole cycle is owed), checks the folder again, stops if the app is quitting, and then calls
    `createChainInNewFolder`. Recreate never deletes, replaces or merges into anything it didn't make in that call:
    if anything is at the folder's path when it gets there, empty or holding only Finder files included, it refuses
    and the waiting state shows. On the Mac the call builds the folder and this phrase's chain in a temporary folder on
    the same volume and renames it into place with `RENAME_EXCL`, so the pair appears at once or not at all. Where
    the volume can't do that rename (ExFAT and FAT32 answer `ENOTSUP`; SMB and AFP shares take the same path and
    haven't been tried live), it makes the folder with an exclusive mkdir, opens it (`O_DIRECTORY | O_NOFOLLOW`), and
    goes on only if the open folder is the one at the path and empty. It makes the chain inside it with `mkdirat` and
    reports success only if the path still leads to that folder and that chain. Any mismatch, or a chain already there,
    answers that a folder is there, uploads nothing and removes nothing. The one cleanup is an `rmdir` of the folder
    it made when its chain couldn't be made, and only while that folder is still the one at the path and empty. A known limit
    of these volumes: an empty folder put at the path between the mkdir and the open passes that check and gets the
    chain, since macOS has no exclusive open for a folder and a plain rename replaces an empty one. A failed try leaves
    nothing behind, so it never blocks the next. Linux and Windows serve the call in `hostSync.ts`: they refuse a
    folder that is there and otherwise use the engine's `createChain`, which keeps a short window and can leave an
    empty folder if its second mkdir fails, until their engines get the same call (#4638). Pairing stays off until a
    whole cycle has completed against the new folder, so every owed snapshot and every write queued while the folder
    was gone has landed.
  - **Connect Another Device…** shows the steps for the other Mac and a QR code of the phrase: the
    iPhone app scans it (Sync With Mac), or the iPhone's camera copies it to paste on another Mac with Universal
    Clipboard. It also has Show
    Words and Copy Words. Dia's version is an OTP between signed-in devices, which needs its
    server.
  - **Advanced…** has Save Recovery Kit…, Copy Recovery Code (Dia's ⌥ item, copied as
    `org.nspasteboard.ConcealedType`), Sync Now, Show Sync Folder in Finder and Stop Syncing….
  - On Linux the Sync Folder row has **Move…** (and Advanced… has Move Sync Folder…): it copies this phrase's files to
    the folder picked and syncs through it from then on, or just points at a folder that already holds them, and
    never touches the old folder (`state/sync/folderMove.ts`, `scripts/linux/linux-port.md` › Sync).
  - Then Profiles (toggles, and Add to This Mac), All Open Tabs (a switch per synced profile: "Every open tab syncs, not
    just pinned ones. Closing a tab closes it on your other Macs too."), What Syncs (Bookmarks, History, Open Tabs,
    Pinned Tabs and Groups, Passwords, Extensions, Settings) and Devices (each with "last synced …").
- **Stop Syncing This Device?** Dia's copy, reworded so it also fits setting sync up afresh: "To sync with your
  other devices again, you'll need one that is still syncing, or the recovery phrase from your Recovery Kit. You
  can also set up sync from scratch in an empty folder. Everything on this Mac stays as it is.", with Save
  Recovery Kit / Cancel / Stop Syncing.
  - Then **Delete Sync Data?**: "Would you also like to permanently delete your synced data
    from the sync folder? …", the checkbox "I understand this cannot be undone", and Keep Sync
    Data / Delete My Sync Data.
  - Stopping removes this Mac's tabs and name from the other devices and forgets the key. It
    keeps all local data.
  - Deleting removes this phrase's chain folder. The other Macs then show Dia's "This device is
    out of sync. Sync may have been reset from another device.", followed by "or the sync folder hasn't
    finished syncing" (a cloud drive that hasn't delivered the folder or evicted it looks the same), and
    stall. They keep their data, their key, their setup and their unsent changes, write nothing to the
    folder, and carry on from where they were if the chain comes back. A chain deleted while a cycle runs
    is never recreated by its writes: only turning sync on creates the chain, a write into a missing one fails with
    `ERR_SYNC_CHAIN_MISSING` (Mac and Linux vaults), and the cycle stalls the same way. The line ends with "To set
    sync up again, choose Stop Syncing.": Stop Syncing is how a Mac lets go, for example to join a new chain
    another Mac set up in the same folder (issue #302). The phone apps still reset here.
- **Overflow menu.** One other device with open tabs shows "Your %@ Tabs" (the kind of Mac, from
  its name: "Your MacBook Pro Tabs"; "Your iPhone Tabs" for an iPhone). Several roll up into **Your Devices**
  (`macbook.and.iphone`), a submenu per device (`iphone` for a phone, `laptopcomputer` or `desktopcomputer` for a
  Mac). Each lists "Recent Tabs"; picking one opens it in a new tab. The fallback name is "Unknown Device".
- **Send to <device>** in a tab's menu sends it (see Sent tabs); with several devices it's **Send to Device**, a
  submenu. Settings › General › Sync › Devices shows each device with its symbol.

## Cycle

The engine (`apps/browser/src/state/sync/engine.ts`) runs a cycle 15 s after the last one, 3 s after a
bookmark, settings, profile or group edit, and on Sync Now. A cycle:
1. Checks the chain folder: gone means stalled until it's back (nothing read or written, nothing
   forgotten); the folder missing means offline.
2. Syncs the app scope and links profiles.
3. Syncs each synced profile's scope, publishing, flushing, pulling, and then publishing and
   applying per adapter.
4. Compacts when due.
5. Saves `sync.json` (in the app's data folder): links, settings of sync and the last seq written
   per scope; and `sync-state.nns`, sealed: the replica, base, version vectors and known files.

## Tests

- `pnpm --filter @ardia/sync test` runs four things:
  - `swift test` (`packages/sync/tests`):
    - `SyncCoreTests`: BIP39 reference vectors; tampering and truncation are detected; the wrong phrase opens nothing;
      the folder holds no plaintext in names or contents; deleting one chain leaves another; a missing scope reads
      empty while an unreadable one throws; removing skips files already gone and reports the rest.
    - `SyncVectorsTests`: the Swift side of the test vectors the phone's Kotlin `SyncVectorsTest` shares, in
      `tests/fixtures/sync-vectors`. `inputs.json` fixes two entropies, the scopes, logins, payloads, file ids and
      nonces; both sides seal them to exactly the bytes in `expected.json` and `vault/`, open every sealed file to its
      plaintext, read the vault's exact inventory (with one damaged and two pending files), and reject tampered and
      wrong-scope, wrong-file and wrong-chain opens. `swift/` and `kotlin/` are random-nonce sets each side wrote once
      with its own code; both sides open both. `ARDIA_SYNC_VECTORS_WRITE=<that folder> swift test --filter
      SyncVectorsTests/testWriteVectors` rewrites `expected.json`, `vault/` and `swift/`; the same variable on a
      `corex-test` run of `KotlinSyncVectorSetTest` rewrites `kotlin/`. A sealing change that moves a byte fails both.
    - `SyncCoordinationTests`: work a coordinated read or write had started when the timeout came isn't reported as
      timed out; a shared folder whose file presenter never answers times out instead of blocking, and the next change
      goes through.
    - `SyncKeyStoreTests`: saving again replaces the key; a save the keychain refuses keeps the key it would have
      replaced; a test instance's key file is never wider than 0600 and nothing is left beside it.
    - `SharedFolderDirectoryTests`: the shared folders' reads and writes (symlinks, conflicts, size caps, permissions).
    - `LegacyMigrationTests`, `LegacyKeychainTests`, `LegacyDockTileTests`: the Netnyahoo → Ardia migration.
  - `node --test` (`packages/sync/src/**/*.test.ts`):
    - `scope.test.ts`, `fileHealth.test.ts`: concurrent edits converge in any order; deletes, re-adds and
      edit-after-delete; clock skew; late, out-of-order, half-copied and given-up files; an edit during a read; an
      old snapshot put back after its tombstones were collected; a tombstone kept past its age limit while an older
      log is missing, for twice the limit at most; a write that fails before or after the file lands; an apply held
      while quitting; 40 randomized three-device runs with flaky delivery, compaction and crashes.
    - `hlc.test.ts`: stamps stay in order when a clock held back by a peer far ahead runs past the counter's last
      digit, and a longer counter from an older peer is still beaten by the next tick.
    - `extensions.test.ts`: install with state and approval, no echo; on/off, incognito and pin both ways; a
      removal as a live record, never reinstalled, beaten by a reinstall; union on joining; no grant for a newer store
      version or other permissions; pending installs (retried, changed, cancelled by a removal); older Macs keep the
      records through their snapshots; on a framework without the engine calls nothing is published or applied.
    - `companion/companion.test.ts`: the iPhone's adapters and cycle.
  - `apps/phone/scripts/bundle-shared.mjs --check`: the iPhone's bundle of this code is up to date.
  - `pnpm -C packages/sync run test:bundle`: `companion.test.ts` again, against that bundle instead of the sources, the way
    Android's `compileDebugSyncBundle` runs it, so a name the tests import that the bundle's entry
    (`companion/index.ts`) doesn't export fails here and not only in the Android build.
  - `scripts/legacy-migration-e2e.mjs`: the migration tool run end to end on a scratch install.
- Rust core (`packages/core-rs`; the Mac app, the iPhone and Linux link it, Windows still has its own C++):
  `packages/core-rs/scripts/build-xcframework.sh` builds `ArdiaCoreRS.xcframework` (Mac, iPhone, simulator; release,
  `panic = abort`, RustCrypto) into `packages/sync/ios/Frameworks`, untracked. The `ArdiaSync` podspec runs it at
  `pod install` and vendors it, `packages/sync/Package.swift` takes it as a `binaryTarget` (so `swift test`, `ArdiaKit`
  and `PhoneSync` link it), the iPhone's Podfile runs it before Xcode resolves its packages, and `scripts/agent/build-app`,
  `apps/phone/scripts/build-sim-app` and `release-ios` run it before building. It does nothing while its inputs'
  hash is unchanged. CI installs the toolchain with `.github/actions/core-rs-xcframework`. `ardia-sync-core` is this format and the recovery
  phrase once more, matching Swift byte for byte, behind `ardia-crypto` (RustCrypto under cargo, BoringSSL inside
  Chromium's GN build: [linux-port.md](../../scripts/linux/linux-port.md) › The Rust sync core in the engine build) and a C ABI in `ardia-ffi` (`include/ardia_core.h`; ownership, caps and error rules in
  `packages/core-rs/ABI.md`). `cargo test` reproduces every byte in `sync-vectors`, opens the Swift and Kotlin
  random-nonce sets, both `windows-interop` vaults and `sealed-0.2.32.b64`, and checks every platform's wordlist copy.
  `tests/phrase-cases.json` and `tests/password-read-cases.json` freeze how each platform reads unusual phrases and
  sealed passwords today (Rust follows Swift, including Foundation's lenient base64 and its dropped leading U+FEFF);
  `tests/linux-sync/test_linux_sync.py` runs Linux's `ac_linux_sync_keys.cc`, linked to the core, against the same vectors and cases. The Rust workflow (`.github/workflows/rust.yml`) runs all of it on
  macOS, Linux and Windows.
- `pnpm --filter @ardia/browser test` runs `src/state/sync/adapters.test.mjs` (4 tests against the real
  store: delete versus add, concurrent moves that would make a cycle, parked pinned tabs, passwords
  both ways), `src/state/sync/send.test.mjs` (sent tabs: one addressed elsewhere is never touched; it opens once and
  is deleted by its receiver; dropped by its sender after 7 days; waits while it can't open; a crash opens it twice
  rather than losing it, and a sender's crash never sends it again over the deletion; a Mac before this build keeps
  the records and opens its own once it updates; only http and https open), `src/state/sync/pinned.test.mjs` (the pinned area's adapters in their order: a row and a tile folder land as
  such, an unpin deletes the marks with the pin, the app's old names are read as today's, pinned group tabs' homes go across and
  survive a Mac on the previous version) and `src/state/sync/engine.test.mjs` (the engine against a fake native module: a crash the
  moment a batch lands re-sends the journalled batches byte for byte and numbers the next one after
  them; nothing is published before its journal is on disk; a sent tab opens once in the background of the window
  showing its profile, is deleted, and doesn't open again after a relaunch; only devices that take sent tabs are offered),
  and `src/state/sync/openTabs.test.mjs` (all open tabs between two Macs: arriving unloaded, closes, merged reorders and
  groups, pages on unloaded and loaded copies, pin and unpin, the last window closed and reopened, a relaunch, the
  switch off and on, the switch itself, a 0.2.40 Mac keeping the records, and what never publishes).
- End to end: `node packages/sync/scripts/e2e.mjs [Debug app] [work dir]` drives two hidden
  instances (then a third) with their own data folders through a temporary sync folder, never
  iCloud Drive, over the dev harness. It checks 54 things, and all 54 passed on 2026-10-21 (Debug
  build), including pinned rows, tiles and a pinned group, an unpin, and B quit and relaunched.
  - Extensions, with real Chrome Web Store extensions over the network (Picture-in-Picture by Google, Google
    Translate): A installs one through Chrome's updater with no prompt; it comes in off for its permissions until
    A's user accepts Chrome's prompt; then it reaches B approved and on (same version, same permissions). A's
    disable turns it off on B; B's enable and pin reach A. B quit while an install was pending installs it after
    relaunching. B's removal makes the record `{ removed: true }` on both; B doesn't install it again, and A keeps its
    copy without publishing it back.
  - B rejects four wrong phrases: someone else's valid phrase ("mismatch"), two words swapped
    (checksum), a word not on the list, and 23 words. Then it joins with the kit's numbered, upper-case lines.
  - After joining: A's bookmarks, history, pinned tab (unloaded) and password (in Chrome's password
    manager) are on B, and B's own bookmark and password are on A. B took the synced settings.
    The two converge.
  - B's rename, delete and new bookmark, history delete and new visit, settings (a null one
    included), and password change and delete all reach A. A's move out of a folder, folder
    delete, new bookmark in Other Bookmarks, new pinned tab and new password reach B.
  - Open tabs: A shows B's tabs but not its pinned ones. "Your … Tabs" with "Recent Tabs" for one
    device, "Your Devices" for two.
  - Concurrent edits to one bookmark, one setting and one password converge, and the later edit
    wins. Idle rounds write no files.
  - A half-copied file and an iCloud placeholder aren't applied ("waiting for 1 file"). Both apply
    once whole.
  - The folder: no plaintext in names or contents (13 strings searched: titles, URLs, the password,
    usernames, device and setting names), every file padded to 1 KiB. Each Mac's own sync state
    holds no plaintext password.
  - A third Mac joins from the folder as it is (logs and a snapshot) and converges.
  - Turning sync off on B keeps its bookmarks, history, settings, pinned tabs and passwords, and
    removes its key. A drops B's device and tabs, and what B does while off stays on B.
  - Delete My Sync Data on A empties the folder. C shows Dia's out of sync message and stalls with
    its key and setup kept, and A and C keep all their data.

  The runs found and fixed:
  - Settings whose value is null bounced between Macs: a null record is a tombstone, so settings
    are now wrapped.
  - Two instances launched in the same millisecond made the same store ids: `newId` now has a
    random part.

## iPhone

Ardia for iPhone is one more device in the same chain, with the same file format: it writes `dev:` (`k: "phone"`),
`tabs:`, history visits by the union rule, bookmarks it adds to Other Bookmarks and `send:` records, and keeps every
other record untouched. It never compacts. Its side is in `apps/phone/ARCHITECTURE.md` › Sync on iPhone.

## Left for a person

A real two-Mac run over iCloud Drive: turn on sync on one Mac, save the kit, enter the phrase on
the other, and watch bookmarks, history, pinned tabs, passwords and settings go both ways. Then a Mac and an
iPhone: the iPhone's tabs in "Your iPhone Tabs", a tab sent each way (it opens once, in the background, with the
toast, and the record goes), and one sent to a Mac that's quit, which opens when it relaunches. Also
check the iCloud Drive permission prompt, if macOS shows one the first time. The tests use a
temporary folder, never iCloud Drive.
