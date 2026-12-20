# State verification

Run the bounded proofs from the repository root with Kani 0.68.0. Use a separate target directory for each checkout. Leave the compiler wrapper disabled for Kani so Cargo queries the bundled toolchain directly.

```sh
export CARGO_TARGET_DIR=target/kani-state
RUSTC_WRAPPER='' cargo kani -p ardia-state -Z stubbing --target-dir "$CARGO_TARGET_DIR" --output-format terse -j 3
RUSTFLAGS='--edition=2024 -Copt-level=1' kani --target-dir "$CARGO_TARGET_DIR" --output-format terse crates/ardia-state/proofs/unload.rs
```

The Cargo command runs 26 harnesses. Append `--harness pair_shares` to select one. Keep unwinding assertions enabled. For a failing assertion, append `-Z concrete-playback --concrete-playback print` and check the input against native Rust.

- Sidebar checks vary all surviving subsets of three selected rows. Window adoption checks all three-position orders of unsuitable, fallback and matching windows.
- Split proofs cover arbitrary pairs, invalid three-pane sizes, extreme values, three-pane combinations of 1 and 2, and resizing a pane or stack.
- Group depth uses a single group with no parent, a self-reference or a missing parent. Layout checks cover all three-node parent graphs with valid indices and chains at and just beyond the depth limit.
- The URI proof checks every offset into three arbitrary bytes. The clock proof checks acceptance and numeric value for four ASCII base-36 counter digits. Kani-only entry points expose the private parsers in the browsing and sync crates.
- Frame and individual progress checks use arbitrary floating-point inputs. Aggregate progress combines an unknown-size download with a completed byte count for a known size. Frecency covers the fallback visit time. The cleanup timer varies both timestamps and the retry flag.
- Map fixtures replace OS entropy with symbolic hash state and use a deterministic hasher for parent lookups. The proofs check sequential operations and omit teardown of large fixtures.
- Deselection times live in sorted shards of a copy-on-write map. The shard proof puts two arbitrary entries over three keys. Each key then reads like a plain table, the shard stays sorted with no repeated key, and its length matches the table. CBMC passes 1 GB once it reads through `Arc::make_mut`, so the sharing itself is covered by `cargo test -p ardia-state --lib times`. That test runs every four-step mix of inserts and retains and checks that each earlier copy still reads as before.
- The session save skips a write whose bytes match the last write. Its proof runs three saves of arbitrary two-byte documents against a modelled disk that a failed write may leave in any state. A skipped save always matches what the disk holds.
- `engine_mute_settles` runs five arbitrary steps over a tab's mute: asking to mute or unmute (always resent), a reconcile, a reload that drops an untagged engine mute, a delivered or lost engine report, and a resync that reads the engine. An engine that tags Ardia's mute never plays a muted tab aloud, and once no report is lost the engine settles on Ardia's mute without ping-pong. `cargo test -p ardia-state --lib mute` walks every six-step mix of the same model and shows the untagged engine does play aloud.
- `engine_zoom_settles` runs four arbitrary steps over a tab's zoom: a user zoom, a reconcile, an in-range or out-of-range page zoom, a delivered or lost engine report, and a resync that reads the engine. Ardia's zoom never leaves 25%–500%, a resync refreshes Ardia's record of the engine zoom, never drops a zoom Ardia has not sent yet, and adopts an in-range engine zoom whose report was lost, and once no report is lost the engine settles on Ardia's zoom without ping-pong. `cargo test -p ardia-state --lib zoom` walks every five-step mix of the same model.
- `moving_tabs_across_windows_never_drops_or_orphans_a_group` checks the production carry plan (`group_carry::carry_plan`) for every three-group forest over four tabs, with arbitrary moved and arrived tab sets. A group lands in the new window exactly when every one of its tabs arrived, it keeps its parent only when that parent lands too, and a landed child stays inside its landed parent. `cargo test -p ardia-state --test integration group_window_moves` walks every route that moves tabs between windows (group menu, new window, tear-off, Move to Window, drag at each landing, Merge All Windows) over 2,600 window layouts.
- `window_equality_ignores_only_the_command_bar` builds two windows with arbitrary kinds, creation times, maximized and full-screen states, tab lists, sidebar peeks, pager offsets (NaN included), popover generations, download flags, link pointers and command bars. Comparing them field by field while skipping the command bar always agrees with the former check that cloned the new window, put the old command bar back and compared the whole window. `cargo test -p ardia-state --lib ignoring_the_command_bar` checks every pair of windows one field apart the same way.
- The family index that answers a deselection without walking every tab is checked against the original whole-tab scan by `cargo test -p ardia-state --lib deselected`. The test runs every four-step mix of deselections, closes, reopens with the same id, new tabs, pin key and profile changes (including encoded profile ids) and title edits.

The standalone command runs the twenty-seventh proof. It includes the production group unload decision with a model of one window, one visible pane and two group members. It varies tab availability, collapsed state and both minus-button modes. The single-element set checks that only one tab is visible.

## Desktop lifecycles

See [Desktop transition proofs](../ardia-ui/proofs/README.md) for the related fullscreen, focus, drag and group confirmation harnesses. Run `cargo test -p ardia-state --test model_check desktop::` for reducer traces covering tab selection and transfer, rejected group moves, Little Ardia promotion, and split closure with Peek and Cast.
