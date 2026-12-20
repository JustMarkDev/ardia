# Desktop transition proofs

Run from the repository root with Kani 0.68.0 installed.

```sh
export CARGO_TARGET_DIR="$PWD/target/kani-transitions"
RUSTC_WRAPPER='' cargo kani --manifest-path crates/ardia-ui/proofs/Cargo.toml --target-dir "$CARGO_TARGET_DIR" -Z stubbing --output-format terse
```

For a failing harness, add `--harness NAME -Z concrete-playback --concrete-playback=print` and omit `--output-format terse`. Preserve the failing input before fixing the transition. The matching Rust tests run in the owning crates with ordinary `cargo test` on their supported platforms.

The small proof crate compiles the production modules by path. It supplies scalar IDs, event types, a duration measured from a fixed origin in place of the platform instant, and a layout callback boundary so Kani can run without AppKit or the full UI dependency graph. Keep these adapters free of transition logic.

| Harness | Scope |
| --- | --- |
| hidden_frame_quiescence | Every combination of pending demand, an incoming event and a callback requesting another frame for one window. The Rust test also enumerates every two-window pending, incoming and redraw set. A single timer serves all requests, the batch drains before callbacks and a new request wakes an idle scheduler. |
| frame_progress | Four events over a visible window with an initially paused link. Includes request, commit, draw, miss, chrome draw, visibility, detach, parking, resize, retry, pause, display notification and pending acquisition. A pending commit at 64 Hz must wait exactly two refresh intervals. A second yield at the deadline must still allow a layer commit. |
| ascii_table_slots | Six arbitrary hits and inserts over a four-slot thread text cache with six keys. The cache must match an independent move-to-front model slot for slot, never exceed its capacity, promote every hit to most recent and report an eviction only when a new key lands in a full cache. Rust tests walk every trace of up to six steps for one to three slots and run eight UI font sizes through the production sixteen slots without an eviction. |
| chrome_completion_budget | Every refresh interval, deferred owner and frame kind, with an optional 16-bit millisecond override. At standard refresh only owned chrome completions skip the wait by default. |
| handed_off_frames_keep_their_refresh_slots | Four gesture frames at 60, 90, 120, 144, 165 or 240 Hz, each delivered after any byte-sized fraction of the refresh, with an inline or handed-off first frame. A frame still with the GPU blocks a second present in its refresh, and every next frame must fall due on the next refresh slot, with no drift from GPU or main-queue latency (#12548). |
| a_late_handoff_never_reopens_an_earlier_slot | A handed-off frame delivered after a newer frame already presented, at any byte-sized delays. It must not reopen the newer frame's refresh. |
| acquisition_budget | Every resize, frame driver and pending state with symbolic failure counts. |
| monitor_ownership | Five monitor deliveries. A page hit and the GPUI delivery of the same begin must have one owner. |
| bounded_requests_settle_on_retirement | Five operations on two pending slots. The final disconnect must leave each submitted request settled once. The generated background and content scripts replay every trace in `bridge_wire_tests.rs`. |
| overflow_converges_after_drain | Eight drops or drains against the production loss tracker. A successful resnapshot on the final drain must recover the latest service revision, even when a noisy drop follows a lost service change. |
| released_page_flick | Both directions and both orders of the first update and overscroll after the begin ACK. Includes interrupted and uninterrupted releases. |
| dropped_end | Every pair of signed byte movements followed by a new MayBegin. A dropped end must produce exactly one cancellation for a tracked gesture. |
| list_dismissal | Four steps of activation, list presentation, folding or dismissal, including retained rows during a fade. |
| landing_after_profile_removal | Home indices 0 through 3 and new counts 2 through 5, with cancellation or either fast release direction. |
| profile_lift | Both axis decisions, direction changes and both terminal phases. |
| immediate_profile_follow | Both hold states and every byte-sized destination. Rust tests also sample animated follow slides at fixed times. |
| deletion_during_load | Ticket replacement, deletion batch ownership, and byte-sized visit and deletion masks. Rust tests also run the async alias carry for every subset of three URLs and exercise the history merge. |
| window_lifetime | Reentry and closure at one native address. Every map access must use that address. The Rust test runs the same traces with the production hash maps. |
| restore_progress | Two queued fullscreen windows, varying closure, observer, completion and whether the focus target draws. Once the restore is done, a further step for either window changes nothing, so `settle` on a steady render returns no new state and leaves the global unwritten. |
| group_confirmation | Two symbolic group members before and after a confirmation prompt. |
| pane_drop | Zero to three panes and arbitrary machine-word drag endpoints. |
| drop_tables_stay_bounded_and_fresh | Four steps of lookups, stores and window closes over three windows and three structural keys in a cache of two. The cache never holds more than its capacity or two slots for one window, and a lookup returns only the tables last stored for that window under the same key, so a newer structural generation always misses. The Rust test `every_four_step_trace_stays_bounded_and_never_serves_an_older_key` walks every such trace. |
| pane_focus | Clicked and active tab identities, including an absent active tab and a replacement root. |
| hoisted_tops_match_a_full_rescan | Zero to three listed rows, a symbolic dragged row, every gap kind and an arbitrary probe row. The gap anchor resolved once must open and lift the probe exactly as rescanning every row does. `group_tail` is stubbed with a last-match lookup so CBMC skips its string prefixes; the Rust sweep `hoisted_tops_match_a_full_rescan_across_every_small_list` covers the real group tail, NaN and infinite tops bit for bit. |
| hoisted_tops_match_for_every_listed_row | The same with the first row as the dragged row and every listed row as the probe. |
| ambient_hold_resumes_after_every_gesture | Four frames of any gesture pattern, byte-sized clock steps and every requested wake. A held ambient loop keeps its elapsed time, wakes on a timer instead of a frame, and resumes on the first frame without a gesture from where it stopped. |
| every_round_settles_once_and_never_strands_loading | Up to three asked previews and five steps of begin, shot, missing shot, failure, a dropped adapter and clearing, with overlapping rounds. Every begun preview or listing round settles exactly once, at most one round is current, and a settled or cleared round never leaves the picker loading. |
| thumbnails_stay_inside_the_bounds | Every `f64` requested width and content size, including NaN, infinities and negatives. Each thumbnail side stays between 1 and `MAX_THUMB_SIDE`. |
| late_answers_from_a_cleared_round_change_nothing | A round cleared mid-flight with or without a fresh round after it. Its late finish, arrivals, failure and second abandon change nothing. |
| frame_wait_attribution | Every 64-bit frame gap, draw time, previous submission and draw start. The wait before a draw never wraps, never exceeds the gap, and the time between frames never exceeds that wait. |

Progress assumes the run loop runs again. Kani checks the sequential decisions, including the eligibility of a fallback. It cannot establish timer delivery, GPU presentation, pixel freshness, callback cadence or thread scheduling. A chrome frame here means the renderer reported a successful draw.
