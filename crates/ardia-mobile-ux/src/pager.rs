#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BarGestureKind {
    None,
    Pager,
    DeckPull,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PagerConfig {
    pub maximum_velocity: f64,
    pub projection: f64,
    pub opposing_tolerance: f64,
    pub rubber_reach: f64,
    pub gap: f64,
    pub maximum_steps: i32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PagerSample {
    pub offset: f64,
    pub nearest: i32,
    pub visible_low: i32,
    pub visible_high: i32,
    pub is_armed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PagerLanding {
    pub steps: i32,
    pub rebased_offset: f64,
    pub before: i32,
    pub after: i32,
}

#[must_use]
pub const fn pager_default_config() -> PagerConfig {
    PagerConfig {
        maximum_velocity: 4000.0,
        projection: 0.15,
        opposing_tolerance: 240.0,
        rubber_reach: 60.0,
        gap: 12.0,
        maximum_steps: 3,
    }
}

#[must_use]
pub fn bar_gesture_intent(
    dx: f64,
    dy: f64,
    pull_enabled: bool,
    pager_enabled: bool,
) -> BarGestureKind {
    if !dx.is_finite() || !dy.is_finite() {
        return BarGestureKind::None;
    }
    let across = dx.abs();
    let up = -dy;
    if pager_enabled && across > dy.abs() {
        return BarGestureKind::Pager;
    }
    if pull_enabled && up > across {
        return BarGestureKind::DeckPull;
    }
    BarGestureKind::None
}

#[must_use]
pub fn pager_rubber_band(distance: f64, rubber_reach: f64) -> f64 {
    if !distance.is_finite() || !rubber_reach.is_finite() || rubber_reach <= 0.0 {
        return 0.0;
    }
    let magnitude = rubber_reach * (1.0 - 1.0 / (distance.abs() / rubber_reach + 1.0));
    if distance < 0.0 {
        -magnitude
    } else {
        magnitude
    }
}

#[must_use]
pub fn pager_drag(
    base: f64,
    translation: f64,
    stride: f64,
    before: i32,
    after: i32,
    config: PagerConfig,
) -> f64 {
    if !base.is_finite() || !translation.is_finite() || !stride.is_finite() || stride <= 0.0 {
        return 0.0;
    }
    let offset = base + translation;
    let upper = f64::from(before.max(0)) * stride;
    let lower = -f64::from(after.max(0)) * stride;
    if offset > upper {
        return upper + pager_rubber_band(offset - upper, config.rubber_reach);
    }
    if offset < lower {
        return lower + pager_rubber_band(offset - lower, config.rubber_reach);
    }
    offset
}

#[allow(clippy::cast_possible_truncation)]
fn f64_to_i32_saturated(value: f64) -> i32 {
    if !value.is_finite() {
        return 0;
    }
    value.clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32
}

fn clamp_steps(steps: i32, before: i32, after: i32) -> i32 {
    steps.clamp(-before.max(0), after.max(0))
}

#[must_use]
pub fn pager_sample(
    offset: f64,
    stride: f64,
    before: i32,
    after: i32,
    active: bool,
) -> PagerSample {
    if !offset.is_finite() || !stride.is_finite() || stride <= 0.0 {
        return PagerSample {
            offset: 0.0,
            nearest: 0,
            visible_low: 0,
            visible_high: 0,
            is_armed: false,
        };
    }
    let position = -offset / stride;
    let nearest = clamp_steps(f64_to_i32_saturated(position.round()), before, after);
    let (visible_low, visible_high) = if active && offset != 0.0 {
        let low = clamp_steps(f64_to_i32_saturated(position.floor()).min(0), before, after);
        let high = clamp_steps(f64_to_i32_saturated(position.ceil()).max(0), before, after);
        (low, high)
    } else {
        (0, 0)
    };
    PagerSample {
        offset,
        nearest,
        visible_low,
        visible_high,
        is_armed: nearest != 0,
    }
}

#[must_use]
pub fn pager_end(
    offset: f64,
    velocity: f64,
    stride: f64,
    before: i32,
    after: i32,
    config: PagerConfig,
) -> PagerLanding {
    let clean_before = before.max(0);
    let clean_after = after.max(0);
    if !offset.is_finite() || !stride.is_finite() || stride <= 0.0 {
        return PagerLanding {
            steps: 0,
            rebased_offset: 0.0,
            before: clean_before,
            after: clean_after,
        };
    }

    let defaults = pager_default_config();
    let max_velocity = if config.maximum_velocity.is_finite() && config.maximum_velocity > 0.0 {
        config.maximum_velocity
    } else {
        defaults.maximum_velocity
    };
    let projection = if config.projection.is_finite() {
        config.projection.max(0.0)
    } else {
        defaults.projection
    };
    let opposing_tolerance = if config.opposing_tolerance.is_finite() {
        config.opposing_tolerance.max(0.0)
    } else {
        defaults.opposing_tolerance
    };
    let maximum_steps = config.maximum_steps.max(0);

    let speed = if velocity.is_finite() {
        velocity.clamp(-max_velocity, max_velocity)
    } else {
        0.0
    };
    let position = -offset / stride;
    let mut steps = f64_to_i32_saturated((-(offset + speed * projection) / stride).round());

    if speed > opposing_tolerance {
        steps = steps.min(f64_to_i32_saturated(position.floor()));
        if position > 0.0 {
            steps = steps.max(0);
        }
    }
    if speed < -opposing_tolerance {
        steps = steps.max(f64_to_i32_saturated(position.ceil()));
        if position < 0.0 {
            steps = steps.min(0);
        }
    }

    let limited = steps.clamp(-maximum_steps, maximum_steps);
    let clamped = clamp_steps(limited, clean_before, clean_after);
    let rebased_offset = offset + f64::from(clamped) * stride;
    PagerLanding {
        steps: clamped,
        rebased_offset,
        before: clean_before.saturating_add(clamped),
        after: clean_after.saturating_sub(clamped),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_gesture_intent_arbitrates_and_guards_non_finite() {
        assert_eq!(
            bar_gesture_intent(20.0, -5.0, true, true),
            BarGestureKind::Pager
        );
        assert_eq!(
            bar_gesture_intent(5.0, -20.0, true, true),
            BarGestureKind::DeckPull
        );
        assert_eq!(
            bar_gesture_intent(5.0, 20.0, true, true),
            BarGestureKind::None
        );
        assert_eq!(
            bar_gesture_intent(20.0, -5.0, true, false),
            BarGestureKind::None
        );
        assert_eq!(
            bar_gesture_intent(5.0, -20.0, false, true),
            BarGestureKind::None
        );
        assert_eq!(
            bar_gesture_intent(f64::NAN, -20.0, true, true),
            BarGestureKind::None
        );
        assert_eq!(
            bar_gesture_intent(20.0, f64::INFINITY, true, true),
            BarGestureKind::None
        );
    }

    #[test]
    fn rubber_band_is_symmetric_monotonic_and_bounded() {
        let pos = pager_rubber_band(60.0, 60.0);
        let neg = pager_rubber_band(-60.0, 60.0);
        assert!((pos - 30.0).abs() < 1e-9);
        assert!((neg + 30.0).abs() < 1e-9);

        let far = pager_rubber_band(10_000.0, 60.0);
        assert!(far > pos && far < 60.0);
        assert!((pager_rubber_band(f64::NAN, 60.0) - 0.0).abs() < f64::EPSILON);
        assert!((pager_rubber_band(60.0, 0.0) - 0.0).abs() < f64::EPSILON);
    }

    #[test]
    fn pager_drag_constrains_beyond_edges_with_rubber_band() {
        let cfg = pager_default_config();
        let inside = pager_drag(0.0, -150.0, 400.0, 1, 2, cfg);
        assert!((inside + 150.0).abs() < 1e-9);

        let past_before = pager_drag(400.0, 60.0, 400.0, 1, 2, cfg);
        assert!((past_before - 430.0).abs() < 1e-9);

        let past_after = pager_drag(-800.0, -60.0, 400.0, 1, 2, cfg);
        assert!((past_after + 830.0).abs() < 1e-9);

        assert!((pager_drag(f64::NAN, 10.0, 400.0, 1, 1, cfg) - 0.0).abs() < f64::EPSILON);
        assert!((pager_drag(0.0, 10.0, 0.0, 1, 1, cfg) - 0.0).abs() < f64::EPSILON);
    }

    #[test]
    fn pager_sample_tracks_nearest_and_visible_span() {
        let idle = pager_sample(-100.0, 400.0, 2, 2, false);
        assert_eq!(idle.nearest, 0);
        assert_eq!((idle.visible_low, idle.visible_high), (0, 0));
        assert!(!idle.is_armed);

        let moving = pager_sample(-250.0, 400.0, 2, 2, true);
        assert_eq!(moving.nearest, 1);
        assert_eq!((moving.visible_low, moving.visible_high), (0, 1));
        assert!(moving.is_armed);

        let bad = pager_sample(f64::NAN, 400.0, 2, 2, true);
        assert_eq!(bad.nearest, 0);
        assert!(!bad.is_armed);
    }

    #[test]
    fn pager_end_respects_opposing_velocity_and_multi_step_clamp() {
        let cfg = pager_default_config();

        let opposing = pager_end(-220.0, 300.0, 400.0, 3, 3, cfg);
        assert_eq!(opposing.steps, 0);
        assert!((opposing.rebased_offset + 220.0).abs() < 1e-9);

        let fast_flick = pager_end(-100.0, -10_000.0, 100.0, 5, 5, cfg);
        assert_eq!(fast_flick.steps, 3);
        assert_eq!(fast_flick.before, 8);
        assert_eq!(fast_flick.after, 2);
        assert!((fast_flick.rebased_offset - 200.0).abs() < 1e-9);

        let edge_clamped = pager_end(-100.0, -10_000.0, 100.0, 5, 1, cfg);
        assert_eq!(edge_clamped.steps, 1);
        assert_eq!(edge_clamped.before, 6);
        assert_eq!(edge_clamped.after, 0);

        let nan_vel = pager_end(-250.0, f64::NAN, 400.0, 2, 2, cfg);
        assert_eq!(nan_vel.steps, 1);
    }
}
