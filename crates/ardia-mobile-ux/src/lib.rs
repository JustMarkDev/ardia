#![deny(unsafe_code)]
#![warn(clippy::pedantic)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
#![allow(clippy::module_name_repetitions)]
#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

pub mod bar;
pub mod deck;
pub mod pager;
pub mod scroll;

pub use bar::{
    BarFoldInput, BarFoldPolicy, BarPresentation, BarSurfaceState, ScrollDirection,
    bar_presentation,
};
pub use deck::{
    DECK_DOWN_VETO, DECK_HYSTERESIS, DECK_LAND_TRAVEL, DECK_MAX_SPEED, DECK_MIN_REACH,
    DECK_OVERSHOOT, DECK_PROJECTION, DECK_TRAVEL_SHARE, DeckPullSample, deck_pull_lands,
    deck_pull_speed, deck_pull_travel_for_shrink, deck_pull_update,
};
pub use pager::{
    BarGestureKind, PagerConfig, PagerLanding, PagerSample, bar_gesture_intent,
    pager_default_config, pager_drag, pager_end, pager_rubber_band, pager_sample,
};
pub use scroll::{
    DEFAULT_RESIZE_SETTLE_MS, DEFAULT_SCROLL_THRESHOLD, SCROLL_PROJECTION_SECONDS,
    ScrollOfferInput, ScrollOfferResult, ScrollTrackerState, scroll_tracker_drag,
    scroll_tracker_initial, scroll_tracker_move_anchor, scroll_tracker_offer,
    scroll_tracker_release, scroll_tracker_reset, scroll_tracker_resized, scroll_tracker_snap_to,
    scroll_tracker_touch,
};
