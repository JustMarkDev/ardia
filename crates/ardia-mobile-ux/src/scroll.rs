use crate::bar::ScrollDirection;

pub const DEFAULT_SCROLL_THRESHOLD: f64 = 24.0;
pub const DEFAULT_RESIZE_SETTLE_MS: i64 = 1_000;
pub const SCROLL_PROJECTION_SECONDS: f64 = 0.12;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollTrackerState {
    pub direction: ScrollDirection,
    pub anchor: f64,
    pub threshold: f64,
    pub resize_settle_ms: i64,
    pub settles_until_ms: i64,
    pub finger_y: f64,
    pub drag_direction: Option<ScrollDirection>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollOfferInput {
    pub offset: f64,
    pub content_height: f64,
    pub viewport_height: f64,
    pub velocity: f64,
    pub at_end: bool,
    pub unfold_at_end: bool,
    pub now_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollOfferResult {
    pub state: ScrollTrackerState,
    pub changed: Option<ScrollDirection>,
}

#[must_use]
pub fn scroll_tracker_initial(threshold: f64, resize_settle_ms: i64) -> ScrollTrackerState {
    let clean_threshold = if threshold.is_finite() && threshold > 0.0 {
        threshold
    } else {
        DEFAULT_SCROLL_THRESHOLD
    };
    ScrollTrackerState {
        direction: ScrollDirection::Up,
        anchor: 0.0,
        threshold: clean_threshold,
        resize_settle_ms: resize_settle_ms.max(0),
        settles_until_ms: i64::MIN,
        finger_y: 0.0,
        drag_direction: None,
    }
}

fn apply_direction(
    state: &mut ScrollTrackerState,
    next: ScrollDirection,
) -> Option<ScrollDirection> {
    if next == state.direction {
        return None;
    }
    state.direction = next;
    Some(next)
}

#[must_use]
pub fn scroll_tracker_offer(
    mut state: ScrollTrackerState,
    input: ScrollOfferInput,
) -> ScrollOfferResult {
    if !input.offset.is_finite()
        || !input.content_height.is_finite()
        || !input.viewport_height.is_finite()
    {
        return ScrollOfferResult {
            state,
            changed: None,
        };
    }

    let has_bounds = input.content_height > 0.0 || input.viewport_height > 0.0;
    let max_offset = (input.content_height - input.viewport_height).max(0.0);

    if input.offset <= 0.0 || (has_bounds && max_offset <= 0.0) {
        state.anchor = 0.0;
        let changed = apply_direction(&mut state, ScrollDirection::Up);
        return ScrollOfferResult { state, changed };
    }

    let reached_end = input.at_end || (has_bounds && input.offset >= max_offset - 1.0);
    if input.unfold_at_end && reached_end {
        state.anchor = input.offset;
        let changed = apply_direction(&mut state, ScrollDirection::Up);
        return ScrollOfferResult { state, changed };
    }

    let projected = if input.velocity.is_finite() {
        input.velocity * SCROLL_PROJECTION_SECONDS
    } else {
        0.0
    };
    let delta = input.offset - state.anchor + projected;
    let heading = if delta > 0.0 {
        ScrollDirection::Down
    } else {
        ScrollDirection::Up
    };

    let moved_by_resize =
        input.now_ms < state.settles_until_ms && state.drag_direction != Some(heading);
    let bounced_off_end = !input.unfold_at_end && reached_end && heading == ScrollDirection::Up;
    if moved_by_resize || bounced_off_end {
        state.anchor = input.offset;
        return ScrollOfferResult {
            state,
            changed: None,
        };
    }

    let threshold = if state.threshold.is_finite() && state.threshold > 0.0 {
        state.threshold
    } else {
        DEFAULT_SCROLL_THRESHOLD
    };
    let turned = match state.direction {
        ScrollDirection::Up => delta > threshold,
        ScrollDirection::Down => delta < -threshold,
    };
    if turned {
        state.anchor = input.offset;
        let changed = apply_direction(&mut state, heading);
        return ScrollOfferResult { state, changed };
    }

    let continuing = match state.direction {
        ScrollDirection::Down => delta > 0.0,
        ScrollDirection::Up => delta < 0.0,
    };
    if continuing {
        state.anchor = input.offset;
    }

    ScrollOfferResult {
        state,
        changed: None,
    }
}

#[must_use]
pub const fn scroll_tracker_resized(
    mut state: ScrollTrackerState,
    now_ms: i64,
) -> ScrollTrackerState {
    state.settles_until_ms = now_ms.saturating_add(state.resize_settle_ms);
    state.drag_direction = None;
    state
}

#[must_use]
pub fn scroll_tracker_touch(mut state: ScrollTrackerState, y: f64) -> ScrollTrackerState {
    state.settles_until_ms = i64::MIN;
    if y.is_finite() {
        state.finger_y = y;
    }
    state
}

#[must_use]
pub fn scroll_tracker_drag(mut state: ScrollTrackerState, y: f64) -> ScrollTrackerState {
    if !y.is_finite() {
        return state;
    }
    let travel = state.finger_y - y;
    let threshold = if state.threshold.is_finite() && state.threshold > 0.0 {
        state.threshold
    } else {
        DEFAULT_SCROLL_THRESHOLD
    };
    if travel.abs() <= threshold {
        return state;
    }
    state.drag_direction = Some(if travel > 0.0 {
        ScrollDirection::Down
    } else {
        ScrollDirection::Up
    });
    state.finger_y = y;
    state
}

#[must_use]
pub const fn scroll_tracker_release(mut state: ScrollTrackerState) -> ScrollTrackerState {
    state.drag_direction = None;
    state
}

#[must_use]
pub const fn scroll_tracker_reset(mut state: ScrollTrackerState) -> ScrollTrackerState {
    state.direction = ScrollDirection::Up;
    state.anchor = 0.0;
    state
}

#[must_use]
pub fn scroll_tracker_snap_to(mut state: ScrollTrackerState, offset: f64) -> ScrollTrackerState {
    state.direction = ScrollDirection::Up;
    if offset.is_finite() {
        state.anchor = offset;
    }
    state
}

#[must_use]
pub fn scroll_tracker_move_anchor(
    mut state: ScrollTrackerState,
    offset: f64,
) -> ScrollTrackerState {
    if offset.is_finite() {
        state.anchor = offset;
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;

    fn android_offer(
        state: ScrollTrackerState,
        offset: f64,
        at_end: bool,
        now_ms: i64,
    ) -> ScrollOfferResult {
        scroll_tracker_offer(
            state,
            ScrollOfferInput {
                offset,
                content_height: 0.0,
                viewport_height: 0.0,
                velocity: 0.0,
                at_end,
                unfold_at_end: false,
                now_ms,
            },
        )
    }

    fn ios_offer(
        state: ScrollTrackerState,
        offset: f64,
        content_height: f64,
        viewport_height: f64,
        velocity: f64,
    ) -> ScrollOfferResult {
        scroll_tracker_offer(
            state,
            ScrollOfferInput {
                offset,
                content_height,
                viewport_height,
                velocity,
                at_end: false,
                unfold_at_end: true,
                now_ms: 0,
            },
        )
    }

    #[test]
    fn ignores_non_finite_inputs() {
        let s = scroll_tracker_initial(f64::NAN, -50);
        assert!((s.threshold - DEFAULT_SCROLL_THRESHOLD).abs() < f64::EPSILON);
        assert_eq!(s.resize_settle_ms, 0);

        let r = ios_offer(s, f64::NAN, 2000.0, 800.0, 0.0);
        assert_eq!(r.changed, None);
        assert_eq!(r.state, s);

        let r2 = ios_offer(s, 100.0, f64::INFINITY, 800.0, 0.0);
        assert_eq!(r2.changed, None);
        assert_eq!(r2.state, s);

        let r3 = ios_offer(s, 100.0, 2000.0, f64::NEG_INFINITY, 0.0);
        assert_eq!(r3.changed, None);
        assert_eq!(r3.state, s);

        let r4 = ios_offer(s, 30.0, 2000.0, 800.0, f64::NAN);
        assert_eq!(r4.changed, Some(ScrollDirection::Down));
    }

    #[test]
    fn velocity_projection_flips_direction_early() {
        let s = scroll_tracker_initial(24.0, 1_000);
        let r = ios_offer(s, 10.0, 2000.0, 800.0, 200.0);
        assert_eq!(r.changed, Some(ScrollDirection::Down));
        assert_eq!(r.state.direction, ScrollDirection::Down);

        let r_up = ios_offer(r.state, 8.0, 2000.0, 800.0, -300.0);
        assert_eq!(r_up.changed, Some(ScrollDirection::Up));
    }

    #[test]
    fn ios_unfolds_at_top_short_page_and_bottom() {
        let s = scroll_tracker_initial(24.0, 1_000);
        let r = ios_offer(s, 200.0, 2000.0, 800.0, 0.0);
        assert_eq!(r.changed, Some(ScrollDirection::Down));

        let at_bottom = ios_offer(r.state, 1199.0, 2000.0, 800.0, 0.0);
        assert_eq!(at_bottom.changed, Some(ScrollDirection::Up));
        assert_eq!(at_bottom.state.direction, ScrollDirection::Up);

        let down_again = ios_offer(at_bottom.state, 1100.0, 2000.0, 800.0, 0.0);
        let down_again = ios_offer(down_again.state, 1150.0, 2000.0, 800.0, 0.0);
        assert_eq!(down_again.changed, Some(ScrollDirection::Down));

        let short_page = ios_offer(down_again.state, 50.0, 600.0, 800.0, 0.0);
        assert_eq!(short_page.changed, Some(ScrollDirection::Up));

        let down3 = ios_offer(short_page.state, 100.0, 2000.0, 800.0, 0.0);
        assert_eq!(down3.changed, Some(ScrollDirection::Down));
        let top = ios_offer(down3.state, 0.0, 2000.0, 800.0, 0.0);
        assert_eq!(top.changed, Some(ScrollDirection::Up));
    }

    #[test]
    fn android_bottom_bounce_does_not_flip_direction() {
        let s = scroll_tracker_initial(24.0, 1_000);
        let r = android_offer(s, 600.0, false, 0);
        assert_eq!(r.changed, Some(ScrollDirection::Down));
        let r = android_offer(r.state, 1_200.0, true, 0);
        assert_eq!(r.changed, None);
        let r = android_offer(r.state, 1_150.0, true, 0);
        assert_eq!(r.changed, None);
        assert_eq!(r.state.direction, ScrollDirection::Down);
    }

    #[test]
    fn resize_settle_suppresses_layout_scroll_until_settled_or_dragged() {
        let s = scroll_tracker_initial(24.0, 1_000);
        let r = android_offer(s, 600.0, false, 0);
        assert_eq!(r.changed, Some(ScrollDirection::Down));

        let s = scroll_tracker_resized(r.state, 1_000);
        let r = android_offer(s, 560.0, false, 1_500);
        assert_eq!(r.changed, None);
        assert_eq!(r.state.direction, ScrollDirection::Down);

        let r = android_offer(r.state, 550.0, false, 2_000);
        assert_eq!(r.changed, None);
        let r = android_offer(r.state, 520.0, false, 2_016);
        assert_eq!(r.changed, Some(ScrollDirection::Up));
    }

    #[test]
    fn touch_and_drag_override_resize_suppression_and_release_restores_it() {
        let s = scroll_tracker_initial(24.0, 1_000);
        let r = android_offer(s, 1_200.0, false, 0);
        assert_eq!(r.changed, Some(ScrollDirection::Down));

        let s = scroll_tracker_touch(r.state, 1_000.0);
        let s = scroll_tracker_resized(s, 1_000);
        let s = scroll_tracker_drag(s, 1_040.0);
        let r = android_offer(s, 1_190.0, false, 1_016);
        assert_eq!(r.changed, None);

        let s = scroll_tracker_release(r.state);
        let r = android_offer(s, 1_156.0, false, 1_050);
        assert_eq!(r.changed, None);
        assert_eq!(r.state.direction, ScrollDirection::Down);

        let s = scroll_tracker_touch(r.state, 1_000.0);
        let r = android_offer(s, 1_120.0, false, 1_060);
        assert_eq!(r.changed, Some(ScrollDirection::Up));
    }

    #[test]
    fn reset_snap_to_and_move_anchor_behave_deterministically() {
        let s = scroll_tracker_initial(24.0, 1_000);
        let r = android_offer(s, 600.0, false, 0);
        assert_eq!(r.state.direction, ScrollDirection::Down);

        let snapped = scroll_tracker_snap_to(r.state, 1_000.0);
        assert_eq!(snapped.direction, ScrollDirection::Up);
        let r = android_offer(snapped, 1_000.0, false, 0);
        assert_eq!(r.changed, None);
        let r = android_offer(r.state, 1_030.0, false, 0);
        assert_eq!(r.changed, Some(ScrollDirection::Down));

        let moved = scroll_tracker_move_anchor(r.state, 4_000.0);
        assert_eq!(moved.direction, ScrollDirection::Down);
        let r = android_offer(moved, 4_080.0, false, 0);
        assert_eq!(r.changed, None);
        let r = android_offer(r.state, 4_040.0, false, 0);
        assert_eq!(r.changed, Some(ScrollDirection::Up));

        let reset = scroll_tracker_reset(r.state);
        assert_eq!(reset.direction, ScrollDirection::Up);
        assert!((reset.anchor - 0.0).abs() < f64::EPSILON);
    }
}
