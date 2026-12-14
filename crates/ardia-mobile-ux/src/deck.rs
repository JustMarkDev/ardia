pub const DECK_MIN_REACH: f64 = 80.0;
pub const DECK_TRAVEL_SHARE: f64 = 0.34;
pub const DECK_FOLLOW_RESPONSE: f64 = 0.12;
pub const DECK_TUCK_SCALE: f64 = 0.8;
pub const DECK_OVERSHOOT: f64 = 0.35;
pub const DECK_MAX_SPEED: f64 = 14.0;
pub const DECK_LAND_TRAVEL: f64 = 90.0;
pub const DECK_FLICK_SPEED: f64 = 900.0;
pub const DECK_FLICK_TRAVEL: f64 = 16.0;
pub const DECK_DOWN_VETO: f64 = 250.0;
pub const DECK_GLYPHS_FADE_FROM: f64 = 8.0;
pub const DECK_GLYPHS_GONE_AT: f64 = 44.0;
pub const DECK_GHOSTS_FROM: f64 = 36.0;
pub const DECK_GHOSTS_WHOLE_AT: f64 = 66.0;
pub const DECK_BAR_CLEARANCE: f64 = 4.0;
pub const DECK_BAR_RETURN_SLACK: f64 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeckPullSample {
    pub shrink: f64,
    pub progress: f64,
    pub rise: f64,
    pub is_armed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeckTuckPose {
    pub x: f64,
    pub y: f64,
    pub scale: f64,
}

fn finite_or_zero(value: f64) -> f64 {
    if value.is_finite() { value } else { 0.0 }
}

fn lerp(from: f64, to: f64, t: f64) -> f64 {
    from + (to - from) * t
}

#[must_use]
pub fn deck_pull_update(travel: f64, pull: f64, reach: f64) -> DeckPullSample {
    let safe_travel = finite_or_zero(travel);
    let safe_pull = if pull.is_finite() { pull.max(1.0) } else { 1.0 };
    let safe_reach = finite_or_zero(reach).max(0.0);

    let raw = safe_travel.max(0.0) / safe_pull;
    let shrink = if raw <= 1.0 {
        raw
    } else {
        1.0 + DECK_OVERSHOOT * (1.0 - (-(raw - 1.0) / DECK_OVERSHOOT).exp())
    };
    let progress = shrink.min(1.0);
    let rise = shrink.max(0.0) * safe_reach;
    DeckPullSample {
        shrink,
        progress,
        rise,
        is_armed: safe_travel >= DECK_LAND_TRAVEL,
    }
}

#[must_use]
pub fn deck_pull_lands(travel: f64, velocity_y: f64) -> bool {
    let safe_travel = finite_or_zero(travel);
    let safe_velocity = finite_or_zero(velocity_y);
    if safe_velocity >= DECK_DOWN_VETO {
        return false;
    }
    if safe_travel >= DECK_LAND_TRAVEL {
        return true;
    }
    -safe_velocity >= DECK_FLICK_SPEED && safe_travel >= DECK_FLICK_TRAVEL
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

#[must_use]
pub fn deck_pull_bar_glyphs(rise: f64) -> f64 {
    let safe_rise = finite_or_zero(rise);
    let t = ((safe_rise - DECK_GLYPHS_FADE_FROM) / (DECK_GLYPHS_GONE_AT - DECK_GLYPHS_FADE_FROM))
        .clamp(0.0, 1.0);
    1.0 - t
}

#[must_use]
pub fn deck_pull_bar_ghosts(rise: f64) -> f64 {
    let safe_rise = finite_or_zero(rise);
    ((safe_rise - DECK_GHOSTS_FROM) / (DECK_GHOSTS_WHOLE_AT - DECK_GHOSTS_FROM)).clamp(0.0, 1.0)
}

#[must_use]
pub fn deck_pull_clears_bar(rise: f64, bar_top: f64, cleared: bool) -> bool {
    let safe_rise = finite_or_zero(rise);
    let clear = finite_or_zero(bar_top) + DECK_BAR_CLEARANCE;
    safe_rise
        >= if cleared {
            clear - DECK_BAR_RETURN_SLACK
        } else {
            clear
        }
}

#[must_use]
pub fn deck_pull_bar_shift(rise: f64, bar_top: f64, drop: f64) -> f64 {
    let safe_rise = finite_or_zero(rise);
    let safe_drop = finite_or_zero(drop);
    let span = (finite_or_zero(bar_top) + DECK_BAR_CLEARANCE).max(1.0);
    safe_drop * (safe_rise / span).clamp(0.0, 1.0)
}

#[must_use]
pub fn deck_pull_tuck(
    behind_x: f64,
    behind_y: f64,
    slot_x: f64,
    slot_y: f64,
    slot_scale: f64,
    reveal: f64,
) -> DeckTuckPose {
    let out = finite_or_zero(reveal).clamp(0.0, 1.0);
    let bx = finite_or_zero(behind_x);
    let by = finite_or_zero(behind_y);
    let sx = finite_or_zero(slot_x);
    let sy = finite_or_zero(slot_y);
    let ss = if slot_scale.is_finite() {
        slot_scale
    } else {
        1.0
    };
    DeckTuckPose {
        x: lerp(bx, sx, out),
        y: lerp(by, sy, out),
        scale: lerp(DECK_TUCK_SCALE, ss, out),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pull_update_linear_then_overshoots_with_rise() {
        let mid = deck_pull_update(150.0, 300.0, 120.0);
        assert!((mid.shrink - 0.5).abs() < 1e-9);
        assert!((mid.progress - 0.5).abs() < 1e-9);
        assert!((mid.rise - 60.0).abs() < 1e-9);
        assert!(mid.is_armed);

        let over = deck_pull_update(900.0, 300.0, 120.0);
        assert!(over.shrink > 1.0 && over.shrink < 1.0 + DECK_OVERSHOOT);
        assert!((over.progress - 1.0).abs() < 1e-9);
        assert!(over.rise > 120.0);
        assert!(over.is_armed);
    }

    #[test]
    fn lands_matches_expo_pull_lands() {
        assert!(!deck_pull_lands(200.0, 250.0));
        assert!(deck_pull_lands(90.0, 0.0));
        assert!(!deck_pull_lands(89.9, 0.0));
        assert!(deck_pull_lands(16.0, -900.0));
        assert!(!deck_pull_lands(15.9, -900.0));
        assert!(!deck_pull_lands(30.0, -899.9));
        assert!(!deck_pull_lands(f64::NAN, -1000.0));
    }

    #[test]
    fn bar_glyphs_ghosts_clearance_and_shift_match_expo() {
        assert!((deck_pull_bar_glyphs(8.0) - 1.0).abs() < 1e-9);
        assert!((deck_pull_bar_glyphs(26.0) - 0.5).abs() < 1e-9);
        assert!((deck_pull_bar_glyphs(44.0) - 0.0).abs() < 1e-9);

        assert!((deck_pull_bar_ghosts(36.0) - 0.0).abs() < 1e-9);
        assert!((deck_pull_bar_ghosts(51.0) - 0.5).abs() < 1e-9);
        assert!((deck_pull_bar_ghosts(66.0) - 1.0).abs() < 1e-9);

        assert!(!deck_pull_clears_bar(53.9, 50.0, false));
        assert!(deck_pull_clears_bar(54.0, 50.0, false));
        assert!(deck_pull_clears_bar(46.0, 50.0, true));
        assert!(!deck_pull_clears_bar(45.9, 50.0, true));

        assert!((deck_pull_bar_shift(27.0, 50.0, 20.0) - 10.0).abs() < 1e-9);
        assert!((deck_pull_bar_shift(100.0, 50.0, 20.0) - 20.0).abs() < 1e-9);
    }

    #[test]
    fn tuck_interpolates_from_behind_to_slot() {
        let tucked = deck_pull_tuck(100.0, 200.0, 200.0, 240.0, 1.0, 0.0);
        assert!((tucked.x - 100.0).abs() < 1e-9);
        assert!((tucked.y - 200.0).abs() < 1e-9);
        assert!((tucked.scale - DECK_TUCK_SCALE).abs() < 1e-9);

        let mid = deck_pull_tuck(100.0, 200.0, 200.0, 240.0, 1.0, 0.5);
        assert!((mid.x - 150.0).abs() < 1e-9);
        assert!((mid.y - 220.0).abs() < 1e-9);
        assert!((mid.scale - 0.9).abs() < 1e-9);
    }

    #[test]
    fn travel_for_shrink_inverts_update_and_guards_non_finite() {
        let pull = 297.16;
        for travel in [0.0, 75.0, 297.16, 450.0] {
            let sample = deck_pull_update(travel, pull, 120.0);
            let recovered = deck_pull_travel_for_shrink(sample.shrink, pull);
            assert!((recovered - travel).abs() < 1e-6);
        }
        let tiny = deck_pull_update(0.75, 0.5, 120.0);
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
