pub use ardia_mobile_ux::{
    BarFoldInput, BarFoldPolicy, BarGestureKind, BarPresentation, BarSurfaceState, DeckPullSample,
    DeckTuckPose, PagerConfig, PagerLanding, PagerSample, ScrollDirection, ScrollOfferInput,
    ScrollOfferResult, ScrollTrackerState,
};

#[uniffi::remote(Enum)]
pub enum ScrollDirection {
    Up,
    Down,
}

#[uniffi::remote(Enum)]
pub enum BarPresentation {
    Expanded,
    Folded,
    Hidden,
}

#[uniffi::remote(Enum)]
pub enum BarSurfaceState {
    Normal,
    Failed,
    FindOpen,
    Fullscreen,
}

#[uniffi::remote(Enum)]
pub enum BarFoldPolicy {
    Enabled,
    Disabled,
}

#[uniffi::remote(Record)]
pub struct BarFoldInput {
    pub policy: BarFoldPolicy,
    pub scroll_direction: ScrollDirection,
    pub surface: BarSurfaceState,
    pub pill_tapped: bool,
    pub at_top: bool,
}

#[uniffi::remote(Record)]
pub struct ScrollTrackerState {
    pub direction: ScrollDirection,
    pub anchor: f64,
    pub threshold: f64,
    pub resize_settle_ms: i64,
    pub settles_until_ms: i64,
    pub finger_y: f64,
    pub drag_direction: Option<ScrollDirection>,
}

#[uniffi::remote(Record)]
pub struct ScrollOfferInput {
    pub offset: f64,
    pub content_height: f64,
    pub viewport_height: f64,
    pub velocity: f64,
    pub at_end: bool,
    pub unfold_at_end: bool,
    pub now_ms: i64,
}

#[uniffi::remote(Record)]
pub struct ScrollOfferResult {
    pub state: ScrollTrackerState,
    pub changed: Option<ScrollDirection>,
}

#[uniffi::remote(Enum)]
pub enum BarGestureKind {
    None,
    Pager,
    DeckPull,
}

#[uniffi::remote(Record)]
pub struct PagerConfig {
    pub maximum_velocity: f64,
    pub projection: f64,
    pub opposing_tolerance: f64,
    pub rubber_reach: f64,
    pub gap: f64,
    pub maximum_steps: i32,
}

#[uniffi::remote(Record)]
pub struct PagerSample {
    pub offset: f64,
    pub nearest: i32,
    pub visible_low: i32,
    pub visible_high: i32,
    pub is_armed: bool,
}

#[uniffi::remote(Record)]
pub struct PagerLanding {
    pub steps: i32,
    pub rebased_offset: f64,
    pub before: i32,
    pub after: i32,
}

#[uniffi::remote(Record)]
pub struct DeckPullSample {
    pub shrink: f64,
    pub progress: f64,
    pub rise: f64,
    pub is_armed: bool,
}

#[uniffi::remote(Record)]
pub struct DeckTuckPose {
    pub x: f64,
    pub y: f64,
    pub scale: f64,
}

#[uniffi::export]
#[must_use]
pub fn bar_presentation(input: BarFoldInput) -> BarPresentation {
    ardia_mobile_ux::bar_presentation(input)
}

#[uniffi::export]
#[must_use]
pub fn scroll_tracker_initial(threshold: f64, resize_settle_ms: i64) -> ScrollTrackerState {
    ardia_mobile_ux::scroll_tracker_initial(threshold, resize_settle_ms)
}

#[uniffi::export]
#[must_use]
pub fn scroll_tracker_offer(
    state: ScrollTrackerState,
    input: ScrollOfferInput,
) -> ScrollOfferResult {
    ardia_mobile_ux::scroll_tracker_offer(state, input)
}

#[uniffi::export]
#[must_use]
pub fn scroll_tracker_resized(state: ScrollTrackerState, now_ms: i64) -> ScrollTrackerState {
    ardia_mobile_ux::scroll_tracker_resized(state, now_ms)
}

#[uniffi::export]
#[must_use]
pub fn scroll_tracker_touch(state: ScrollTrackerState, y: f64) -> ScrollTrackerState {
    ardia_mobile_ux::scroll_tracker_touch(state, y)
}

#[uniffi::export]
#[must_use]
pub fn scroll_tracker_drag(state: ScrollTrackerState, y: f64) -> ScrollTrackerState {
    ardia_mobile_ux::scroll_tracker_drag(state, y)
}

#[uniffi::export]
#[must_use]
pub fn scroll_tracker_release(state: ScrollTrackerState) -> ScrollTrackerState {
    ardia_mobile_ux::scroll_tracker_release(state)
}

#[uniffi::export]
#[must_use]
pub fn scroll_tracker_reset(state: ScrollTrackerState) -> ScrollTrackerState {
    ardia_mobile_ux::scroll_tracker_reset(state)
}

#[uniffi::export]
#[must_use]
pub fn scroll_tracker_snap_to(state: ScrollTrackerState, offset: f64) -> ScrollTrackerState {
    ardia_mobile_ux::scroll_tracker_snap_to(state, offset)
}

#[uniffi::export]
#[must_use]
pub fn scroll_tracker_move_anchor(state: ScrollTrackerState, offset: f64) -> ScrollTrackerState {
    ardia_mobile_ux::scroll_tracker_move_anchor(state, offset)
}

#[uniffi::export]
#[must_use]
pub fn bar_gesture_intent(
    dx: f64,
    dy: f64,
    pull_enabled: bool,
    pager_enabled: bool,
) -> BarGestureKind {
    ardia_mobile_ux::bar_gesture_intent(dx, dy, pull_enabled, pager_enabled)
}

#[uniffi::export]
#[must_use]
pub fn pager_default_config() -> PagerConfig {
    ardia_mobile_ux::pager_default_config()
}

#[uniffi::export]
#[must_use]
pub fn pager_rubber_band(distance: f64, rubber_reach: f64) -> f64 {
    ardia_mobile_ux::pager_rubber_band(distance, rubber_reach)
}

#[uniffi::export]
#[must_use]
pub fn pager_drag(
    base: f64,
    translation: f64,
    stride: f64,
    before: i32,
    after: i32,
    config: PagerConfig,
) -> f64 {
    ardia_mobile_ux::pager_drag(base, translation, stride, before, after, config)
}

#[uniffi::export]
#[must_use]
pub fn pager_sample(
    offset: f64,
    stride: f64,
    before: i32,
    after: i32,
    active: bool,
) -> PagerSample {
    ardia_mobile_ux::pager_sample(offset, stride, before, after, active)
}

#[uniffi::export]
#[must_use]
pub fn pager_end(
    offset: f64,
    velocity: f64,
    stride: f64,
    before: i32,
    after: i32,
    config: PagerConfig,
) -> PagerLanding {
    ardia_mobile_ux::pager_end(offset, velocity, stride, before, after, config)
}

#[uniffi::export]
#[must_use]
pub fn deck_pull_update(travel: f64, pull: f64, reach: f64) -> DeckPullSample {
    ardia_mobile_ux::deck_pull_update(travel, pull, reach)
}

#[uniffi::export]
#[must_use]
pub fn deck_pull_lands(travel: f64, velocity_y: f64) -> bool {
    ardia_mobile_ux::deck_pull_lands(travel, velocity_y)
}

#[uniffi::export]
#[must_use]
pub fn deck_pull_travel_for_shrink(shrink: f64, pull: f64) -> f64 {
    ardia_mobile_ux::deck_pull_travel_for_shrink(shrink, pull)
}

#[uniffi::export]
#[must_use]
pub fn deck_pull_speed(velocity_y: f64, pull: f64) -> f64 {
    ardia_mobile_ux::deck_pull_speed(velocity_y, pull)
}

#[uniffi::export]
#[must_use]
pub fn deck_pull_bar_glyphs(rise: f64) -> f64 {
    ardia_mobile_ux::deck_pull_bar_glyphs(rise)
}

#[uniffi::export]
#[must_use]
pub fn deck_pull_bar_ghosts(rise: f64) -> f64 {
    ardia_mobile_ux::deck_pull_bar_ghosts(rise)
}

#[uniffi::export]
#[must_use]
pub fn deck_pull_clears_bar(rise: f64, bar_top: f64, cleared: bool) -> bool {
    ardia_mobile_ux::deck_pull_clears_bar(rise, bar_top, cleared)
}

#[uniffi::export]
#[must_use]
pub fn deck_pull_bar_shift(rise: f64, bar_top: f64, drop: f64) -> f64 {
    ardia_mobile_ux::deck_pull_bar_shift(rise, bar_top, drop)
}

#[uniffi::export]
#[must_use]
pub fn deck_pull_tuck(
    behind_x: f64,
    behind_y: f64,
    slot_x: f64,
    slot_y: f64,
    slot_scale: f64,
    reveal: f64,
) -> DeckTuckPose {
    ardia_mobile_ux::deck_pull_tuck(behind_x, behind_y, slot_x, slot_y, slot_scale, reveal)
}
