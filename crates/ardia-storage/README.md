# ardia-storage

SQLite session store meant to replace the whole-document `session.json` rewrite. This crate is self-contained. `ardia-state` and `ardia-app` do not call it yet, so wiring it in is follow-up work tracked from #12427.

## Layout

- `session.db` uses WAL mode with `synchronous = NORMAL`, `foreign_keys = ON`, a `schema_version` table with forward migrations, and a `quick_check` on every open.
- Each top-level key of `session.json` becomes a slot. `profiles`, `windows`, `tabs`, `groups` and `splits` become row tables holding each row's original JSON plus indexed `window_id` and `profile_id` columns. Other keys go into `meta`. `Snapshot::to_document` rebuilds the original document, including key order, legacy id-keyed tables, duplicate or missing ids and unknown fields.
- `open_session_store(dir)` opens `session.db`, or migrates `session.json`. Migration writes a byte-verified `session-premigration-sqlite.json`, imports in one transaction into `session.db-migrating`, checks that the import reproduces the document, checkpoints the WAL and renames the file into place. `session.json` is left untouched so older builds still start. If the primary file is unreadable, the store migrates from the backup. A corrupt database is moved to `session.db.corrupt-N` and rebuilt from JSON. When the JSON and the backup are both unreadable, the store refuses to open rather than starting empty.

## Tiered boot

`Store::hydrate()` opens one read transaction, so both tiers come from the same WAL snapshot even while another connection commits. On that `Hydration`, `load_active_window_fast` reads the boot meta keys (`version`, `focusedWindowId`, `windowOrder`, `profileOrder`, `lastProfileId`, `settings`, `settingsMeta`). It then picks the focused window, falling back to the first live entry of `windowOrder` and then to the first window. It loads that window, its active Space's profile, and that Space's tabs, groups and splits, plus the active tab even when that tab lives elsewhere. `load_deferred_tabs` returns the exact complement. Both queries use `IS` so that rows with no `windowId` or `profileId` land in exactly one tier. `Snapshot::merge(boot, deferred) == load_full()` is asserted for every small topology in `tests/hydration.rs`. The same file moves a tab across the tier boundary on a second connection between the two calls, and checks that it is still loaded exactly once.

## Writer

`StorageActor` owns the connection on a `ardia-storage-writer` thread at utility QoS on macOS, nice 10 on Linux and below-normal priority on Windows. `send` only locks an in-memory mailbox, so the caller never touches the disk.

- Every delta gets a sequence number. `writer.applied_seq` is committed in the same transaction as the deltas, so a replayed or older delta is skipped.
- Each delta declares what it overwrites and what it reads (`mailbox::Footprint`). A newer whole-row write drops an earlier pending one only when nothing in between read that row or its class. The newer delta also inherits the dropped one's creation position, so applying a coalesced batch gives the same database as applying every delta one at a time.
- A burst is applied as one transaction. The mailbox is bounded: once dropped entries outnumber live ones, the backing vector is compacted, so it never holds more than `2 * capacity + 17` slots. When it is full, `send` returns `SendError::Full` and `stats().needs_checkpoint` is set until the caller sends `FullCheckpoint`, which supersedes everything still pending.
- `flush` waits for every sent delta. `shutdown` and `Drop` drain the mailbox, checkpoint the WAL and join the thread.

## Search

`SearchIndex` is an FTS5 table over history titles and URLs with prefix indexes. Results are ranked by a stored frecency key, `ln(visits) + last_visit / half_life * ln 2`. This key orders rows the same way as `visits * 2^(age / half_life)` at any query time, so it never needs recomputing.

## Verification

```sh
export CARGO_TARGET_DIR=target/storage
cargo test -p ardia-storage
cargo test -p ardia-storage --release --test bench -- --ignored --nocapture
RUSTC_WRAPPER='' cargo kani -p ardia-storage --target-dir target/kani-storage --output-format terse -j 4
```

Run the Kani harnesses one at a time (`--harness proofs::<name>`). Together they can exhaust a 24 GB machine.

The Kani harnesses in `src/proofs.rs` cover the following:

- `stale_sequences_never_overwrite`: a delta at or below `applied_seq` is a no-op.
- `interrupted_migration_recovers_the_original_session`: a crash before any migration step, a corrupt published database, and a corrupt primary JSON each still recover the original session.
- `recovery_never_starts_empty_while_a_copy_is_readable`: the store never starts empty while any copy is readable or any corrupt or quarantined database exists. It quarantines a database only when a JSON copy will rebuild the store.

CBMC cannot finish the mailbox, layout and hydration invariants over the `HashMap` and symbolic `Vec`s involved, so exhaustive tests check them on every `cargo test` instead:

- `tests/mailbox_exhaustive.rs` runs every sequence of four model deltas over two rows, a window list and whole-table edits, at mailbox capacity 2. Each sequence runs under every schedule of 256: after each step it does nothing, drains a batch and holds it in flight, commits, or fails and restores the in-flight batch (7,311,616 runs). Every commit must equal the raw prefix as of its drain. Sequence numbers strictly increase, replaying a batch changes nothing, and queued plus in-flight entries stay within `capacity + 1` while producers keep sending.

`tests/layout_exhaustive.rs` covers the rest:

- Group moves, tab moves and tab removal run over every layout of two windows, two possibly nested or cyclic groups and three tabs, with every active tab (589,824 layouts). They assert the same properties the removed harnesses did. Every moved tab is listed exactly once, in the destination window. A same-window group move changes nothing, and descendants travel with their parent. No window keeps a removed tab, or a tab that moved away, as active. Missing windows, groups and tabs are refused without changes.
- Tier selection runs over every boot window, focus, order, active tab and Space, and every three-tab topology with tied positions (2,654,208 cases). The tiers merge back into the full ordered load.

`tests/crash.rs` runs the same scenarios against real files. It stops the migration before each step, writes torn staging files, and corrupts the database. It also truncates the live WAL at 25 offsets, with and without a flipped checksum byte, and checks that every reopened database equals one of the committed states with consistent group membership.
