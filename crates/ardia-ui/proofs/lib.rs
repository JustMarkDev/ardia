#![cfg(kani)]
#![allow(dead_code)]

mod desktop;
mod row_frames;

mod sidebar {
    pub(crate) mod drag {
        pub(crate) use crate::row_frames::DropSpot;
    }
}

type TabId = u8;
type WindowId = u8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScrollPhase {
    None,
    MayBegin,
    Began,
    Changed,
    Stationary,
    Ended,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HistoryDirection {
    Back,
    Forward,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SwipePhase {
    Began,
    Changed,
    Ended,
    Cancelled,
    Swipe,
}

#[derive(Clone, Debug, PartialEq)]
struct PageSwipe {
    tab: TabId,
    phase: SwipePhase,
    direction: HistoryDirection,
    distance: f32,
    dy: f32,
    velocity: f32,
}

#[path = "../src/sidebar/pager/landing.rs"]
mod landing;
#[path = "../../ardia-app/src/page_swipe/owner.rs"]
mod owner;
#[path = "../src/swipe_pager.rs"]
mod swipe_pager;
#[path = "../src/window/swipe_tracker.rs"]
mod swipe_tracker;

extern crate self as gpui;
#[derive(Clone, Copy, PartialEq, Eq)]
enum TouchPhase {
    Started,
    Moved,
    Ended,
    Cancelled,
}

#[path = "../../../third_party/gpui/gpui_macos/src/window/drawable_budget.rs"]
mod drawable_budget;
use drawable_budget::PRESENT_RETRIES;
mod layout_writes {
    pub fn in_layout_or_display_callback() -> bool {
        false
    }
}
#[path = "../../../third_party/gpui/gpui_macos/src/window/commit_request.rs"]
mod commit_request;
#[path = "../../../third_party/gpui/gpui_macos/src/display_link/demand.rs"]
mod demand;
mod display_link {
    pub(crate) use crate::demand::FrameDemand;
}
#[path = "../../../third_party/gpui/gpui_macos/src/window/frame_sequences.rs"]
mod frame_sequences;
#[path = "../../../third_party/gpui/gpui_macos/src/display_link/vsync_clock.rs"]
mod vsync_clock;
#[path = "../../../third_party/gpui/gpui_macos/src/display_link/gesture_mode.rs"]
mod gesture_mode;

#[kani::proof]
#[kani::unwind(6)]
fn frame_progress() {
    frame_sequences::check(kani::any());
}

#[path = "../src/primitives/ambient/hold.rs"]
mod ambient_hold;
#[path = "../../ardia-profile/src/record/cadence/waits.rs"]
mod frame_waits;

#[path = "../src/window/swipe_overlay/activity.rs"]
mod activity;
#[path = "../src/window/profile_pager/intent.rs"]
mod intent;

#[path = "../../ardia-app/src/hidden_frames/batch.rs"]
mod hidden_frames;
#[path = "../../ardia-app/src/history_sync/load.rs"]
mod load;
#[path = "../../ardia-app/src/screen_capture/lifecycle.rs"]
mod screen_capture_lifecycle;

#[kani::proof]
fn acquisition_budget() {
    frame_sequences::acquisition(kani::any(), kani::any(), kani::any(), kani::any());
}

#[path = "../../../third_party/gpui/gpui_apple/src/fast/ascii_tables.rs"]
mod ascii_tables;

#[kani::proof]
#[kani::unwind(8)]
fn ascii_table_slots() {
    ascii_tables::check::<4, 6>(kani::any());
}

#[path = "../../../third_party/gpui/gpui_apple/src/metal_renderer/transaction_wait.rs"]
mod transaction_wait;

#[kani::proof]
fn chrome_completion_budget() {
    use std::time::Duration;
    let deferred = kani::any();
    let chrome = kani::any();
    let interval: f64 = kani::any();
    let wait = kani::any::<bool>().then(|| Duration::from_millis(kani::any::<u16>().into()));
    let actual = transaction_wait::budget(deferred, chrome, interval, wait);
    if let Some(wait) = wait {
        assert_eq!(actual, wait);
    } else if !deferred {
        assert_eq!(actual, Duration::from_millis(50));
    } else if chrome {
        assert_eq!(actual, Duration::ZERO);
    } else if interval.is_finite() && interval >= 1.0 / 60.5 {
        assert_eq!(actual, Duration::from_millis(8));
    } else {
        assert_eq!(actual, Duration::from_millis(2));
    }
}
