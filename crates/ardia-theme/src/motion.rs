use std::f64::consts::TAU;
use std::time::Duration;

pub const PEEK_IN_MS: u64 = 150;
pub const HOVER_CARD_FADE_MS: u64 = 100;
pub const HOVER_CARD_DELAY_MS: u64 = 800;
pub const HOVER_CARD_LEAVE_TOWARD_MS: u64 = 160;
pub const HOVER_IN_MS: u64 = 50;
pub const HOVER_OUT_MS: u64 = 200;
pub const SCROLL_EDGE_FADE_MS: u64 = 100;
pub const PROFILE_SETTLE_MS: u64 = 250;
pub const COMMAND_BAR_OPEN_MS: u64 = 140;
pub const SPINNER_PERIOD_MS: u64 = 940;
pub const CALENDAR_REFRESH_PERIOD_MS: u64 = 1880;
pub const FAST_MS: u64 = 100;
pub const BASE_MS: u64 = 150;
pub const SLOW_MS: u64 = 250;
pub const LONG_MS: u64 = 400;

pub mod live {
    use std::time::Duration;

    use super::Spring;
    use crate::dev_tokens::{TokenSlot, duration_ms_or, spring_or};

    fn ms(slot: TokenSlot, default_ms: u64) -> Duration {
        Duration::from_millis(duration_ms_or(slot, default_ms))
    }

    pub fn fast() -> Duration {
        ms(TokenSlot::DurationFastMs, super::FAST_MS)
    }

    pub fn base() -> Duration {
        ms(TokenSlot::DurationBaseMs, super::BASE_MS)
    }

    pub fn slow() -> Duration {
        ms(TokenSlot::DurationSlowMs, super::SLOW_MS)
    }

    pub fn long() -> Duration {
        ms(TokenSlot::DurationLongMs, super::LONG_MS)
    }

    pub fn hover_in() -> Duration {
        ms(TokenSlot::HoverInMs, super::HOVER_IN_MS)
    }

    pub fn hover_out() -> Duration {
        ms(TokenSlot::HoverOutMs, super::HOVER_OUT_MS)
    }

    pub fn peek_in() -> Duration {
        ms(TokenSlot::PeekInMs, super::PEEK_IN_MS)
    }

    pub fn sidebar_show() -> Spring {
        spring_or(
            TokenSlot::SpringSidebarResponse,
            TokenSlot::SpringSidebarDamping,
            Spring::SIDEBAR_SHOW,
        )
    }

    pub fn snappy() -> Spring {
        spring_or(
            TokenSlot::SpringSnappyResponse,
            TokenSlot::SpringSnappyDamping,
            Spring::SNAPPY,
        )
    }

    pub fn smooth() -> Spring {
        spring_or(
            TokenSlot::SpringSmoothResponse,
            TokenSlot::SpringSmoothDamping,
            Spring::SMOOTH,
        )
    }

    pub fn pill() -> Spring {
        spring_or(
            TokenSlot::SpringPillResponse,
            TokenSlot::SpringPillDamping,
            Spring::PILL,
        )
    }
}

pub const fn millis(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

pub mod duration {
    use std::time::Duration;

    pub const INSTANT: Duration = Duration::from_millis(50);
    pub const MICRO: Duration = Duration::from_millis(75);
    pub const FAST: Duration = Duration::from_millis(100);
    pub const BASE: Duration = Duration::from_millis(150);
    pub const MEDIUM: Duration = Duration::from_millis(200);
    pub const SLOW: Duration = Duration::from_millis(250);
    pub const SLOWER: Duration = Duration::from_millis(300);
    pub const LONG: Duration = Duration::from_millis(400);
    pub const LONGER: Duration = Duration::from_millis(500);
    pub const SCENE: Duration = Duration::from_millis(700);

    pub const SCALE: [Duration; 10] = [
        INSTANT, MICRO, FAST, BASE, MEDIUM, SLOW, SLOWER, LONG, LONGER, SCENE,
    ];

    pub const fn ms(duration: Duration) -> f32 {
        duration.as_millis() as f32
    }
}

pub const DRAG_PILL_SETTLE: Duration = millis(30);
pub const DRAG_CARD_MORPH: Duration = millis(60);
pub const MARQUEE_PAUSE: Duration = millis(1500);
pub const COPY_FEEDBACK: Duration = Duration::from_secs(2);
pub const SETTINGS_PREVIEW_DELAY_MS: u64 = 140;
pub const TAB_SWITCHER_DELAY: Duration = millis(140);

pub mod tile_transition {
    use super::duration;
    pub const SHORTEST_MS: f32 = duration::ms(duration::MEDIUM);
    pub const PER_CELL_MS: f32 = 10.0;
    pub const LONGEST_EXTRA_MS: f32 = 20.0;
    pub const FADE_OUT_MS: f32 = 110.0;
    pub const FADE_IN_MS: f32 = 120.0;
    pub const MEMBER_SWAP_MS: f32 = duration::ms(duration::BASE);
    pub const SHORTEST_RETARGET_DRAIN_MS: f32 = 35.0;
    pub const SHORTEST_REVERSE_FILL_MS: f32 = 40.0;
}

pub mod ease {
    pub fn linear(t: f32) -> f32 {
        t.clamp(0.0, 1.0)
    }

    pub fn in_quad(t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        t * t
    }

    pub fn in_cubic(t: f32) -> f32 {
        t.clamp(0.0, 1.0).powi(3)
    }

    pub fn out_quad(t: f32) -> f32 {
        1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(2)
    }

    pub fn out_cubic(t: f32) -> f32 {
        1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
    }

    pub fn out_quart(t: f32) -> f32 {
        1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(4)
    }

    pub fn in_out_quad(t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        if t < 0.5 {
            2.0 * t * t
        } else {
            1.0 - (-2.0 * t + 2.0).powi(2) / 2.0
        }
    }

    pub fn in_out_cubic(t: f32) -> f32 {
        super::ease_in_out_cubic(f64::from(t)) as f32
    }

    pub fn smoothstep(t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    pub fn smoothstep_between(edge0: f32, edge1: f32, x: f32) -> f32 {
        if (edge1 - edge0).abs() <= f32::EPSILON {
            return if x >= edge1 { 1.0 } else { 0.0 };
        }
        smoothstep((x - edge0) / (edge1 - edge0))
    }

    pub fn lerp(from: f32, to: f32, t: f32) -> f32 {
        from + (to - from) * t
    }

    pub fn progress(elapsed_ms: f32, span_ms: f32) -> f32 {
        if span_ms <= 0.0 {
            return 1.0;
        }
        (elapsed_ms / span_ms).clamp(0.0, 1.0)
    }

    pub fn bezier(curve: super::CubicBezier, t: f32) -> f32 {
        curve.ease(f64::from(t.clamp(0.0, 1.0))) as f32
    }
}

pub fn ease_out_cubic(progress: f64) -> f64 {
    let t = progress.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

pub fn ease_in_out_cubic(progress: f64) -> f64 {
    let t = progress.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

pub fn rubber_band(overshoot: f64) -> f64 {
    let x = overshoot.abs();
    (255.0 * (1.0 - 1.0 / (0.15 * x / 255.0 + 1.0))).copysign(overshoot)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CubicBezier {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

impl CubicBezier {
    pub const LINEAR: Self = Self::new(0.0, 0.0, 1.0, 1.0);
    pub const CORE_ANIMATION_DEFAULT: Self = Self::new(0.25, 0.1, 0.25, 1.0);
    pub const EASE_OUT: Self = Self::new(0.0, 0.0, 0.58, 1.0);
    pub const EASE_IN_OUT: Self = Self::new(0.42, 0.0, 0.58, 1.0);
    pub const EASE_OUT_CUBIC: Self = Self::new(0.215, 0.61, 0.355, 1.0);
    pub const EMIL_EASE_OUT: Self = Self::new(0.23, 1.0, 0.32, 1.0);
    pub const HOVER_CARD: Self = Self::new(0.25, 0.46, 0.45, 0.94);
    pub const EASE_IN: Self = Self::new(0.42, 0.0, 1.0, 1.0);
    pub const EASE_IN_OUT_SINE: Self = Self::new(0.37, 0.0, 0.63, 1.0);
    pub const EASE_OUT_STRONG: Self = Self::new(0.33, 1.0, 0.68, 1.0);

    pub const fn new(x1: f64, y1: f64, x2: f64, y2: f64) -> Self {
        Self { x1, y1, x2, y2 }
    }

    pub fn ease(&self, progress: f64) -> f64 {
        if progress <= 0.0 {
            return 0.0;
        }
        if progress >= 1.0 {
            return 1.0;
        }
        let t = self.solve_x(progress);
        sample(self.y1, self.y2, t)
    }

    pub fn invert(&self, target: f64) -> f64 {
        let goal = target.clamp(0.0, 1.0);
        let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
        for _ in 0..24 {
            let mid = 0.5 * (lo + hi);
            if self.ease(mid) < goal {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    }

    fn solve_x(&self, x: f64) -> f64 {
        let mut t = x;
        for _ in 0..8 {
            let error = sample(self.x1, self.x2, t) - x;
            if error.abs() < 1e-7 {
                return t;
            }
            let slope = slope(self.x1, self.x2, t);
            if slope.abs() < 1e-6 {
                break;
            }
            t -= error / slope;
        }
        let (mut low, mut high) = (0.0, 1.0);
        t = x;
        for _ in 0..64 {
            let value = sample(self.x1, self.x2, t);
            if (value - x).abs() < 1e-7 {
                break;
            }
            if value < x {
                low = t
            } else {
                high = t
            }
            t = (low + high) / 2.0;
        }
        t
    }
}

fn sample(p1: f64, p2: f64, t: f64) -> f64 {
    let c = 3.0 * p1;
    let b = 3.0 * (p2 - p1) - c;
    let a = 1.0 - c - b;
    ((a * t + b) * t + c) * t
}

fn slope(p1: f64, p2: f64, t: f64) -> f64 {
    let c = 3.0 * p1;
    let b = 3.0 * (p2 - p1) - c;
    let a = 1.0 - c - b;
    (3.0 * a * t + 2.0 * b) * t + c
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub response: f64,
    pub damping_ratio: f64,
}

pub(crate) fn scaled_damping_ratio(ratio: f64, scale: f64) -> f64 {
    (ratio * scale).max(ratio.min(1.0))
}

impl Spring {
    pub const SIDEBAR_SHOW: Self = Self::new(0.215, 0.79);
    pub const SIDEBAR_DOCK: Self = Self::new(0.215, 1.0);
    pub const STRIP_DOCK: Self = Self::new(0.13, 1.0);
    pub const REORDER: Self = Self::new(TAU / 90.0, 1.0);
    pub const COLOR_ENTER: Self = Self::new(0.20, 1.0);
    pub const COLOR_EXIT: Self = Self::new(0.15, 1.0);
    pub const COLOR_PRESET: Self = Self::new(0.28, 0.63);
    pub const PROFILE_SETTLE: Self = Self::new(0.25, 1.0);
    pub const SPLIT_SIZE: Self = Self::new(0.2, 0.9);
    pub const SNAPPY: Self = Self::new(0.18, 1.0);
    pub const SMOOTH: Self = Self::new(0.4, 0.85);
    pub const PILL: Self = Self::new(0.27, 0.9);

    pub const fn new(response: f64, damping_ratio: f64) -> Self {
        Self {
            response,
            damping_ratio,
        }
    }

    pub fn angular_frequency(&self) -> f64 {
        TAU / crate::plugin_style::response(self.response).max(1e-6)
    }

    pub fn stiffness(&self) -> f64 {
        self.angular_frequency().powi(2)
    }

    pub fn damping(&self) -> f64 {
        4.0 * std::f64::consts::PI * crate::plugin_style::damping(self.damping_ratio)
            / crate::plugin_style::response(self.response).max(1e-6)
    }

    pub fn snapshot(&self) -> SpringCurve {
        SpringCurve {
            frequency: self.angular_frequency(),
            damping: crate::plugin_style::damping(self.damping_ratio).max(0.0),
        }
    }

    pub fn value(&self, seconds: f64, initial_velocity: f64) -> f64 {
        self.snapshot().value(seconds, initial_velocity)
    }

    pub fn settling_time(&self, epsilon: f64) -> f64 {
        self.snapshot().settling_time(epsilon)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringCurve {
    frequency: f64,
    damping: f64,
}

impl SpringCurve {
    pub fn value(&self, seconds: f64, initial_velocity: f64) -> f64 {
        if seconds <= 0.0 {
            return 0.0;
        }
        let w = self.frequency;
        let z = self.damping;
        let v0 = initial_velocity;
        if (z - 1.0).abs() < 1e-9 {
            return 1.0 + (-1.0 + (v0 - w) * seconds) * (-w * seconds).exp();
        }
        if z < 1.0 {
            let wd = w * (1.0 - z * z).sqrt();
            let decay = (-z * w * seconds).exp();
            return 1.0
                + decay * (-(wd * seconds).cos() + ((v0 - z * w) / wd) * (wd * seconds).sin());
        }
        let root = (z * z - 1.0).sqrt();
        let r1 = -w * (z - root);
        let r2 = -w * (z + root);
        let c1 = (v0 + r2) / (r1 - r2);
        let c2 = -1.0 - c1;
        1.0 + c1 * (r1 * seconds).exp() + c2 * (r2 * seconds).exp()
    }

    pub fn settling_time(&self, epsilon: f64) -> f64 {
        const STEP: f64 = 1.0 / 240.0;
        const MAX_STEPS: usize = 2401;
        static SAMPLE_TIMES: [f64; MAX_STEPS] = {
            let mut times = [0.0; MAX_STEPS];
            let mut t = 0.0;
            let mut i = 0;
            while i < MAX_STEPS {
                times[i] = t;
                t += STEP;
                i += 1;
            }
            times
        };
        if epsilon.is_nan() || (epsilon.is_infinite() && epsilon.is_sign_positive()) {
            return STEP;
        }
        if !epsilon.is_finite() || epsilon < 0.0 {
            return SAMPLE_TIMES[MAX_STEPS - 1] + STEP;
        }
        const FAST_EPSILON_FLOOR: f64 = 1e-12;
        let z = self.damping;
        let w = self.frequency;
        let upper_step = if epsilon >= FAST_EPSILON_FLOOR && z > 0.0 && z < 1.0 {
            let amp = 1.0 / (1.0 - z * z).sqrt();
            let bound = (amp / epsilon).ln().max(0.0) / (z * w);
            ((bound / STEP).ceil() as usize)
                .saturating_add(1)
                .min(MAX_STEPS - 1)
        } else if epsilon >= FAST_EPSILON_FLOOR && z >= 1.0 {
            let mut lo = 0usize;
            let mut hi = MAX_STEPS - 1;
            if (self.value(SAMPLE_TIMES[hi], 0.0) - 1.0).abs() > epsilon {
                return SAMPLE_TIMES[hi] + STEP;
            }
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                if (self.value(SAMPLE_TIMES[mid], 0.0) - 1.0).abs() > epsilon {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            return if lo == 0 {
                STEP
            } else {
                SAMPLE_TIMES[lo - 1] + STEP
            };
        } else {
            MAX_STEPS - 1
        };
        for idx in (0..=upper_step).rev() {
            let t = SAMPLE_TIMES[idx];
            if (self.value(t, 0.0) - 1.0).abs() > epsilon {
                return t + STEP;
            }
        }
        STEP
    }
}

pub const SPLIT_MOVE_MS: u64 = 300;
pub const SPLIT_MOVE: CubicBezier = CubicBezier::EASE_OUT_CUBIC;

pub fn split_move() -> Duration {
    crate::plugin_style::transition(millis(SPLIT_MOVE_MS))
}

pub const STRIP_REFLOW: Duration = millis(BASE_MS);
pub const STRIP_SCROLL: Duration = millis(BASE_MS);
pub const STRIP_SNAP_QUIET: Duration = millis(260);
pub const STRIP_TOGGLE: Duration = millis(180);

pub fn strip_ease(progress: f64) -> f64 {
    ease_out_cubic(progress)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bezier_endpoints_and_monotone_ease_out() {
        for curve in [
            CubicBezier::EASE_OUT,
            CubicBezier::HOVER_CARD,
            CubicBezier::CORE_ANIMATION_DEFAULT,
            CubicBezier::EASE_IN_OUT,
        ] {
            assert_eq!(curve.ease(0.0), 0.0);
            assert_eq!(curve.ease(1.0), 1.0);
            let mut last = 0.0;
            for i in 1..=100 {
                let v = curve.ease(i as f64 / 100.0);
                assert!(v >= last - 1e-9);
                last = v;
            }
        }
        assert!((CubicBezier::LINEAR.ease(0.37) - 0.37).abs() < 1e-6);
    }

    #[test]
    fn ease_out_cubic_peek_lands_on_the_measured_frames() {
        let at = |ms: f64| ease_out_cubic(ms / PEEK_IN_MS as f64);
        for (ms, expected) in [
            (17.0, 0.30),
            (33.0, 0.53),
            (50.0, 0.70),
            (67.0, 0.83),
            (83.0, 0.91),
            (100.0, 0.96),
            (117.0, 0.99),
        ] {
            assert!((at(ms) - expected).abs() < 0.012, "{ms} {}", at(ms));
        }
        assert_eq!(at(150.0), 1.0);
        assert!((ease_in_out_cubic(0.5) - 0.5).abs() < 1e-12);
    }

    #[test]
    fn duration_scale_is_strictly_increasing_and_matches_the_measured_steps() {
        let ms: Vec<u128> = duration::SCALE.iter().map(|d| d.as_millis()).collect();
        assert_eq!(ms, [50, 75, 100, 150, 200, 250, 300, 400, 500, 700]);
        assert!(ms.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(duration::INSTANT.as_millis(), u128::from(HOVER_IN_MS));
        assert_eq!(duration::MEDIUM.as_millis(), u128::from(HOVER_OUT_MS));
        assert_eq!(duration::BASE.as_millis(), u128::from(PEEK_IN_MS));
        assert_eq!(duration::ms(duration::SLOW), 250.0);
    }

    #[test]
    fn f32_easings_match_the_copies_they_replace() {
        for i in 0..=40 {
            let t = i as f32 / 40.0;
            assert!((ease::out_cubic(t) - (1.0 - (1.0 - t).powi(3))).abs() < 1e-6);
            assert!((ease::out_quad(t) - (1.0 - (1.0 - t).powi(2))).abs() < 1e-6);
            assert!((ease::out_quart(t) - (1.0 - (1.0 - t).powi(4))).abs() < 1e-6);
            assert!((ease::in_quad(t) - t * t).abs() < 1e-6);
            assert!((ease::in_cubic(t) - t.powi(3)).abs() < 1e-6);
            assert!((ease::smoothstep(t) - t * t * (3.0 - 2.0 * t)).abs() < 1e-6);
            assert!((ease::out_cubic(t) - ease_out_cubic(f64::from(t)) as f32).abs() < 1e-6);
            assert!((ease::in_out_cubic(t) - ease_in_out_cubic(f64::from(t)) as f32).abs() < 1e-6);
        }
        assert_eq!(ease::in_out_quad(0.25), 0.125);
        assert_eq!(ease::in_out_quad(0.75), 0.875);
        assert_eq!(ease::out_cubic(1.5), 1.0);
        assert_eq!(ease::in_quad(-1.0), 0.0);
        assert_eq!(ease::linear(2.0), 1.0);
        assert_eq!(ease::smoothstep_between(10.0, 20.0, 15.0), 0.5);
        assert_eq!(ease::smoothstep_between(5.0, 5.0, 5.0), 1.0);
        assert_eq!(ease::smoothstep_between(5.0, 5.0, 4.0), 0.0);
        assert_eq!(ease::lerp(2.0, 6.0, 0.25), 3.0);
        assert_eq!(ease::progress(75.0, 150.0), 0.5);
        assert_eq!(ease::progress(10.0, 0.0), 1.0);
    }

    #[test]
    fn named_beziers_keep_their_control_points() {
        assert_eq!(CubicBezier::EASE_IN, CubicBezier::new(0.42, 0.0, 1.0, 1.0));
        assert_eq!(
            CubicBezier::EASE_IN_OUT_SINE,
            CubicBezier::new(0.37, 0.0, 0.63, 1.0)
        );
        assert_eq!(
            CubicBezier::EASE_OUT_STRONG,
            CubicBezier::new(0.33, 1.0, 0.68, 1.0)
        );
        assert!((ease::bezier(CubicBezier::EASE_IN_OUT_SINE, 0.5) - 0.5).abs() < 1e-4);
        assert!(ease::bezier(CubicBezier::EASE_IN, 0.3) < 0.3);
        assert!(ease::bezier(CubicBezier::EASE_OUT_STRONG, 0.3) > 0.5);
    }

    #[test]
    fn rubber_band_follows_the_paging_formula() {
        assert_eq!(rubber_band(0.0), 0.0);
        assert!((rubber_band(255.0) - 255.0 * (1.0 - 1.0 / 1.15)).abs() < 1e-9);
        assert_eq!(rubber_band(-100.0), -rubber_band(100.0));
        assert!(rubber_band(1e9) < 255.0);
    }

    #[test]
    fn sidebar_spring_covers_ninety_percent_in_a_tenth_of_a_second() {
        let v = Spring::SIDEBAR_SHOW.value(0.1, 0.0);
        assert!((v - 0.896).abs() < 0.01, "{v}");
        let peak = (1..120)
            .map(|i| Spring::SIDEBAR_SHOW.value(i as f64 / 240.0, 0.0))
            .fold(0.0, f64::max);
        assert!(peak > 1.0 && peak < 1.03);
    }

    #[test]
    fn theme_damping_preserves_spring_floors() {
        for spring in [
            Spring::SIDEBAR_SHOW,
            Spring::SIDEBAR_DOCK,
            Spring::REORDER,
            Spring::PROFILE_SETTLE,
            Spring::SPLIT_SIZE,
            Spring::SNAPPY,
            Spring::SMOOTH,
            Spring::PILL,
        ] {
            let ratio = spring.damping_ratio;
            assert!(
                super::scaled_damping_ratio(ratio, 0.75) >= ratio.min(1.0),
                "{spring:?}"
            );
            if ratio < 1.0 {
                assert!(super::scaled_damping_ratio(ratio, 1.5) > ratio);
            }
        }
        assert_eq!(super::scaled_damping_ratio(1.2, 0.75), 1.0);
    }

    #[test]
    fn theme_damping_keeps_snappy_from_overshooting() {
        let mut curve = Spring::SNAPPY.snapshot();
        curve.damping = super::scaled_damping_ratio(Spring::SNAPPY.damping_ratio, 0.75);
        for frame in 1..=240 {
            let value = curve.value(f64::from(frame) / 240.0, 0.0);
            assert!(value <= 1.0, "frame {frame}: {value}");
        }
    }

    #[test]
    fn critical_and_overdamped_springs_never_overshoot() {
        for spring in [
            Spring::PROFILE_SETTLE,
            Spring::new(0.3, 1.4),
            Spring::REORDER,
        ] {
            for i in 0..2400 {
                let v = spring.value(i as f64 / 240.0, 0.0);
                assert!(v <= 1.0 + 1e-9, "{spring:?} {v}");
            }
        }
        assert!(Spring::REORDER.settling_time(0.01) < 0.12);
    }

    #[test]
    fn spring_coefficients_follow_response_and_ratio() {
        let s = Spring::new(0.25, 0.75);
        assert!((s.stiffness() - (TAU / 0.25).powi(2)).abs() < 1e-9);
        assert!((s.damping() - 4.0 * std::f64::consts::PI * 0.75 / 0.25).abs() < 1e-9);
    }

    #[test]
    fn analytical_settling_time_matches_grid_scan() {
        let step = 1.0 / 240.0;
        for spring in [
            Spring::SIDEBAR_SHOW,
            Spring::REORDER,
            Spring::PROFILE_SETTLE,
            Spring::SPLIT_SIZE,
            Spring::SNAPPY,
            Spring::new(0.3, 1.4),
            Spring::new(0.3, 0.0),
            Spring::new(0.3, 1.0 - 1e-10),
        ] {
            for eps in [0.0, 0.01, 0.001, 1.5] {
                let mut t = 0.0;
                let mut last_outside = 0.0;
                while t < 10.0 {
                    if (spring.value(t, 0.0) - 1.0).abs() > eps {
                        last_outside = t;
                    }
                    t += step;
                }
                let expected = last_outside + step;
                assert!(
                    (spring.settling_time(eps) - expected).abs() <= 1e-9,
                    "{spring:?} eps={eps} got={} expected={expected}",
                    spring.settling_time(eps)
                );
            }
        }
        let slow_critical = Spring::new(20.0, 1.0);
        let exact_10s_eps = (slow_critical.value(10.0, 0.0) - 1.0).abs();
        let mut t = 0.0;
        let mut last_outside = 0.0;
        while t < 10.0 {
            if (slow_critical.value(t, 0.0) - 1.0).abs() > exact_10s_eps {
                last_outside = t;
            }
            t += step;
        }
        assert_eq!(
            slow_critical.settling_time(exact_10s_eps),
            last_outside + step
        );
        let max_boundary = 2401.0 * step;
        assert!((Spring::SNAPPY.settling_time(-0.1) - max_boundary).abs() <= 1e-9);
        assert!((Spring::SNAPPY.settling_time(f64::NEG_INFINITY) - max_boundary).abs() <= 1e-9);
        assert_eq!(Spring::SNAPPY.settling_time(f64::NAN), step);
        assert_eq!(Spring::SNAPPY.settling_time(f64::INFINITY), step);
        for (spring, eps) in [
            (Spring::SIDEBAR_SHOW, 1e-320),
            (Spring::SIDEBAR_SHOW, f64::EPSILON),
            (Spring::SIDEBAR_SHOW, 2.2e-16),
            (Spring::new(0.18, 1.000000001), 1e-16),
            (Spring::new(1.0, 1.00000001), 1e-15),
            (Spring::new(0.2, 0.3), 1.49 * f64::EPSILON),
            (Spring::new(0.18, 1.000000001), 1e-12),
            (Spring::new(0.3, 1e-20), 0.01),
            (Spring::new(0.3, 0.97), f64::MIN_POSITIVE),
        ] {
            let mut t = 0.0;
            let mut last_outside = 0.0;
            while t < 10.0 {
                if (spring.value(t, 0.0) - 1.0).abs() > eps {
                    last_outside = t;
                }
                t += step;
            }
            assert!(
                (spring.settling_time(eps) - (last_outside + step)).abs() <= 1e-9,
                "{spring:?} eps={eps}"
            );
        }
    }
}
