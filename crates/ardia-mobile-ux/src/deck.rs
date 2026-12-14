pub const DECK_MIN_REACH: f64 = 80.0;
pub const DECK_TRAVEL_SHARE: f64 = 0.34;
pub const DECK_OVERSHOOT: f64 = 0.35;
pub const DECK_MAX_SPEED: f64 = 14.0;
pub const DECK_LAND_TRAVEL: f64 = 90.0;
pub const DECK_HYSTERESIS: f64 = 12.0;
pub const DECK_PROJECTION: f64 = 0.2;
pub const DECK_DOWN_VETO: f64 = 250.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeckPullSample {
    pub shrink: f64,
    pub progress: f64,
    pub rise: f64,
    pub is_armed: bool,
}

fn is_armed(travel: f64, was_armed: bool) -> bool {
    let threshold = if was_armed {
        DECK_LAND_TRAVEL - DECK_HYSTERESIS
    } else {
        DECK_LAND_TRAVEL
    };
    travel >= threshold
}

#[must_use]
pub fn deck_pull_update(travel: f64, pull: f64, reach: f64, was_armed: bool) -> DeckPullSample {
    let safe_travel = if travel.is_finite() { travel } else { 0.0 };
    let safe_pull = if pull.is_finite() { pull.max(1.0) } else { 1.0 };
    let safe_reach = if reach.is_finite() {
        reach.max(0.0)
    } else {
        0.0
    };

    let raw = safe_travel.max(0.0) / safe_pull;
    let shrink = if raw <= 1.0 {
        raw
    } else {
        1.0 + DECK_OVERSHOOT * (1.0 - (-(raw - 1.0) / DECK_OVERSHOOT).exp())
    };
    let progress = shrink.min(1.0);
    let rise = (shrink - 1.0).max(0.0) * safe_reach;
    DeckPullSample {
        shrink,
        progress,
        rise,
        is_armed: is_armed(safe_travel, was_armed),
    }
}

#[must_use]
pub fn deck_pull_lands(travel: f64, velocity_y: f64, was_armed: bool) -> bool {
    let safe_travel = if travel.is_finite() { travel } else { 0.0 };
    let safe_velocity = if velocity_y.is_finite() {
        velocity_y
    } else {
        0.0
    };
    if safe_velocity >= DECK_DOWN_VETO {
        return false;
    }
    if is_armed(safe_travel, was_armed) {
        return true;
    }
    let projected = safe_travel.max(0.0) - safe_velocity * DECK_PROJECTION;
    projected >= DECK_LAND_TRAVEL
}

#[must_use]
pub fn deck_pull_travel_for_shrink(shrink: f64, pull: f64) -> f64 {
    if !shrink.is_finite() || !pull.is_finite() || pull <= 0.0 {
        return 0.0;
    }
    let safe_pull = pull.max(1.0);
    let share = shrink.max(0.0);
    if share <= 1.0 {
        return share * safe_pull;
    }
    let limit = ((share - 1.0) / DECK_OVERSHOOT).min(0.999);
    safe_pull * (1.0 - DECK_OVERSHOOT * (1.0 - limit).ln())
}

#[must_use]
pub fn deck_pull_speed(velocity_y: f64, pull: f64) -> f64 {
    if !velocity_y.is_finite() {
        return 0.0;
    }
    let safe_pull = if pull.is_finite() { pull.max(1.0) } else { 1.0 };
    (-velocity_y / safe_pull).clamp(-DECK_MAX_SPEED, DECK_MAX_SPEED)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pull_update_linear_then_overshoots_with_rise() {
        let mid = deck_pull_update(150.0, 300.0, 120.0, false);
        assert!((mid.shrink - 0.5).abs() < 1e-9);
        assert!((mid.progress - 0.5).abs() < 1e-9);
        assert!((mid.rise - 0.0).abs() < 1e-9);
        assert!(mid.is_armed);

        let over = deck_pull_update(900.0, 300.0, 120.0, true);
        assert!(over.shrink > 1.0 && over.shrink < 1.0 + DECK_OVERSHOOT);
        assert!((over.progress - 1.0).abs() < 1e-9);
        assert!(over.rise > 0.0);
        assert!(over.is_armed);
    }

    #[test]
    fn hysteresis_arms_at_90_and_disarms_below_78() {
        assert!(!deck_pull_update(89.9, 300.0, 120.0, false).is_armed);
        assert!(deck_pull_update(90.0, 300.0, 120.0, false).is_armed);
        assert!(deck_pull_update(78.0, 300.0, 120.0, true).is_armed);
        assert!(!deck_pull_update(77.9, 300.0, 120.0, true).is_armed);
    }

    #[test]
    fn lands_respects_down_veto_hysteresis_and_fast_flick() {
        assert!(!deck_pull_lands(200.0, 250.0, true));
        assert!(deck_pull_lands(80.0, 0.0, true));
        assert!(!deck_pull_lands(80.0, 0.0, false));
        assert!(deck_pull_lands(30.0, -400.0, false));
        assert!(!deck_pull_lands(30.0, -200.0, false));
    }

    #[test]
    fn travel_for_shrink_inverts_update_and_guards_non_finite() {
        let pull = 297.16;
        for travel in [0.0, 75.0, 297.16, 450.0] {
            let sample = deck_pull_update(travel, pull, 120.0, false);
            let recovered = deck_pull_travel_for_shrink(sample.shrink, pull);
            assert!((recovered - travel).abs() < 1e-6);
        }
        let tiny = deck_pull_update(0.75, 0.5, 120.0, false);
        assert!((deck_pull_travel_for_shrink(tiny.shrink, 0.5) - 0.75).abs() < 1e-6);
        assert!((deck_pull_travel_for_shrink(f64::NAN, pull) - 0.0).abs() < f64::EPSILON);
        assert!((deck_pull_travel_for_shrink(0.5, 0.0) - 0.0).abs() < f64::EPSILON);
    }

    #[test]
    fn speed_clamps_and_guards_non_finite() {
        assert!((deck_pull_speed(-300.0, 300.0) - 1.0).abs() < 1e-9);
        assert!((deck_pull_speed(-100_000.0, 100.0) - DECK_MAX_SPEED).abs() < 1e-9);
        assert!((deck_pull_speed(100_000.0, 100.0) + DECK_MAX_SPEED).abs() < 1e-9);
        assert!((deck_pull_speed(f64::NAN, 300.0) - 0.0).abs() < f64::EPSILON);
        assert!((deck_pull_speed(-50.0, f64::NAN) + 14.0).abs() > 1e-9);
        assert!((deck_pull_speed(-50.0, f64::NAN) - DECK_MAX_SPEED).abs() < 1e-9);
    }
}
