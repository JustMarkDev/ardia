use std::time::{Duration, Instant};

use ardia_theme::motion::{CubicBezier, PEEK_IN_MS, ease_in_out_cubic, ease_out_cubic};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    EaseOut,
    EaseInOut,
    EaseInQuad,
    EaseInOutQuad,
    DockSlide,
    StripSettle,
    Linear,
}

pub const PEEK_IN: Duration = Duration::from_millis(PEEK_IN_MS);
pub const PEEK_MOVE: (Duration, Curve) = (PEEK_IN, Curve::EaseOut);
pub const STRIP_PEEK_MOVE: (Duration, Curve) = (PEEK_IN, Curve::StripSettle);

pub(crate) fn begin_chrome_motion(window: &gpui::Window) {
    window.begin_material_motion();
    window.hold_interactive_motion();
}

const STRIP_SETTLE_SPAN: f32 = std::f32::consts::TAU
    / ardia_theme::motion::Spring::STRIP_DOCK.response as f32
    * PEEK_IN.as_secs_f32();

fn critically_damped(span: f32) -> f32 {
    1.0 - (1.0 + span) * (-span).exp()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockMove {
    Jump,
    Spring,
    HoverToDock,
    Slide,
}

pub fn dock_move(open: bool, animated: bool, strip: bool, peek_out: bool) -> DockMove {
    if !animated {
        DockMove::Jump
    } else if strip {
        DockMove::Slide
    } else if open && peek_out {
        DockMove::HoverToDock
    } else {
        DockMove::Spring
    }
}

pub const SETTLED_OFFSET: f32 = 0.002;
pub const SETTLED_SPEED: f32 = 0.05;
const SETTLE_SEARCH_WINDOW_MS: u32 = 1000;

impl Curve {
    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Curve::EaseOut => ease_out_cubic(f64::from(t)) as f32,
            Curve::EaseInOut => ease_in_out_cubic(f64::from(t)) as f32,
            Curve::EaseInQuad => t * t,
            Curve::EaseInOutQuad => {
                if t < 0.5 {
                    2.0 * t * t
                } else {
                    1.0 - (-2.0 * t + 2.0).powi(2) / 2.0
                }
            }
            Curve::DockSlide => CubicBezier::EASE_IN_OUT.ease(f64::from(t)) as f32,
            Curve::StripSettle => {
                critically_damped(STRIP_SETTLE_SPAN * t) / critically_damped(STRIP_SETTLE_SPAN)
            }
            Curve::Linear => t,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SpringFlight {
    offset: f32,
    velocity: f32,
    omega: f32,
}

impl SpringFlight {
    fn offset_at(self, seconds: f32) -> f32 {
        let a = self.offset;
        let b = self.velocity + self.omega * a;
        let x = (a + b * seconds) * (-self.omega * seconds).exp();
        if x * a < 0.0 { 0.0 } else { x }
    }

    fn velocity_at(self, seconds: f32) -> f32 {
        if self.offset_at(seconds) == 0.0 && seconds > 0.0 {
            return 0.0;
        }
        let a = self.offset;
        let b = self.velocity + self.omega * a;
        (self.velocity - self.omega * b * seconds) * (-self.omega * seconds).exp()
    }

    fn settles_after(self) -> Duration {
        (0..=SETTLE_SEARCH_WINDOW_MS)
            .map(|ms| ms as f32 / 1000.0)
            .find(|&t| {
                self.offset_at(t).abs() < SETTLED_OFFSET
                    && self.velocity_at(t).abs() < SETTLED_SPEED
            })
            .map_or(
                Duration::from_millis(u64::from(SETTLE_SEARCH_WINDOW_MS)),
                Duration::from_secs_f32,
            )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    from: f32,
    to: f32,
    start: Option<Instant>,
    duration: Duration,
    curve: Curve,
    spring: Option<SpringFlight>,
}

impl Motion {
    pub const fn rest(value: f32) -> Self {
        Motion {
            from: value,
            to: value,
            start: None,
            duration: Duration::ZERO,
            curve: Curve::Linear,
            spring: None,
        }
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    pub fn value(&self, now: Instant) -> f32 {
        let Some(start) = self.start else {
            return self.to;
        };
        if self.duration.is_zero() {
            return self.to;
        }
        let elapsed = now.saturating_duration_since(start);
        if elapsed >= self.duration {
            return self.to;
        }
        if let Some(flight) = self.spring {
            return self.to + flight.offset_at(elapsed.as_secs_f32());
        }
        let t = (elapsed.as_secs_f32() / self.duration.as_secs_f32()).min(1.0);
        self.from + (self.to - self.from) * self.curve.apply(t)
    }

    pub fn velocity(&self, now: Instant) -> f32 {
        let Some(start) = self.start.filter(|_| self.running(now)) else {
            return 0.0;
        };
        let elapsed = now.saturating_duration_since(start);
        if let Some(flight) = self.spring {
            return flight.velocity_at(elapsed.as_secs_f32());
        }
        let step = Duration::from_millis(1);
        let before = now
            .checked_sub(step)
            .filter(|at| *at >= start)
            .unwrap_or(now);
        let after = now + step;
        let span = after.saturating_duration_since(before).as_secs_f32();
        (self.value(after) - self.value(before)) / span
    }

    pub fn ends_at(&self) -> Option<Instant> {
        self.start.map(|start| start + self.duration)
    }

    pub fn running(&self, now: Instant) -> bool {
        self.start
            .is_some_and(|start| now.saturating_duration_since(start) < self.duration)
    }

    pub fn go(&mut self, to: f32, duration: Duration, curve: Curve, now: Instant) {
        if (self.to - to).abs() < f32::EPSILON && !self.running(now) {
            self.snap(to);
            return;
        }
        let from = self.value(now);
        *self = Motion {
            from,
            to,
            start: (!duration.is_zero()).then_some(now),
            duration,
            curve,
            spring: None,
        };
    }

    pub fn go_spring(&mut self, to: f32, spring: ardia_theme::motion::Spring, now: Instant) {
        let (from, velocity) = (self.value(now), self.velocity(now));
        let flight = SpringFlight {
            offset: from - to,
            velocity,
            omega: spring.angular_frequency() as f32,
        };
        let duration = if flight.omega.is_finite() && flight.omega > 0.0 {
            flight.settles_after()
        } else {
            Duration::ZERO
        };
        if duration.is_zero() {
            self.snap(to);
            return;
        }
        *self = Motion {
            from,
            to,
            start: Some(now),
            duration,
            curve: Curve::Linear,
            spring: Some(flight),
        };
    }

    pub fn snap(&mut self, value: f32) {
        *self = Motion::rest(value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motions_run_from_where_they_are_to_their_target_without_overshoot() {
        let start = Instant::now();
        let mut peek = Motion::rest(0.0);
        peek.go(1.0, Duration::from_millis(150), Curve::EaseOut, start);
        assert_eq!(peek.value(start), 0.0);
        let mid = peek.value(start + Duration::from_millis(75));
        assert!(mid > 0.5 && mid < 1.0);
        assert_eq!(peek.value(start + Duration::from_millis(150)), 1.0);
        assert!(peek.running(start + Duration::from_millis(10)));
        assert!(!peek.running(start + Duration::from_millis(200)));
        let samples: Vec<f32> = (0..=30)
            .map(|step| peek.value(start + Duration::from_millis(step * 5)))
            .collect();
        assert!(samples.windows(2).all(|pair| pair[1] >= pair[0]));
        assert!(samples.iter().all(|value| *value <= 1.0));
        peek.go(
            0.0,
            Duration::from_millis(150),
            Curve::EaseInOut,
            start + Duration::from_millis(75),
        );
        assert!((peek.value(start + Duration::from_millis(75)) - mid).abs() < 1e-5);
        peek.snap(1.0);
        assert_eq!(peek.target(), 1.0);
        assert!(!peek.running(start));
    }

    #[test]
    fn quad_curves_match_react_natives_easings() {
        assert_eq!(Curve::EaseInQuad.apply(0.5), 0.25);
        assert_eq!(Curve::EaseInOutQuad.apply(0.25), 0.125);
        assert_eq!(Curve::EaseInOutQuad.apply(0.75), 0.875);
        assert_eq!(Curve::EaseInOutQuad.apply(1.0), 1.0);
    }

    #[test]
    fn vertical_sidebars_dock_on_a_spring_and_a_peek_morphs_into_the_dock() {
        assert_eq!(dock_move(true, false, false, false), DockMove::Jump);
        assert_eq!(dock_move(true, false, false, true), DockMove::Jump);
        assert_eq!(dock_move(true, true, false, true), DockMove::HoverToDock);
        assert_eq!(dock_move(false, true, false, true), DockMove::Spring);
        assert_eq!(dock_move(false, true, false, false), DockMove::Spring);
        assert_eq!(dock_move(true, true, false, false), DockMove::Spring);
        assert_eq!(dock_move(true, true, true, true), DockMove::Slide);
        assert_eq!(dock_move(false, true, true, false), DockMove::Slide);
        assert!((Curve::DockSlide.apply(0.5) - 0.5).abs() < 1e-4);
        assert!(Curve::DockSlide.apply(0.25) < 0.25);
    }

    #[test]
    fn the_dock_spring_rises_without_overshoot_and_settles_in_time() {
        let start = Instant::now();
        let ms = |n: u64| start + Duration::from_millis(n);
        let mut dock = Motion::rest(0.0);
        dock.go_spring(1.0, ardia_theme::motion::Spring::SIDEBAR_DOCK, start);
        assert_eq!(dock.value(start), 0.0);
        let samples: Vec<f32> = (0..=400).map(|n| dock.value(ms(n))).collect();
        assert!(
            samples.windows(2).all(|pair| pair[1] >= pair[0]),
            "{samples:?}"
        );
        assert!(samples.iter().all(|value| (0.0..=1.0).contains(value)));
        let at = |n: u64| dock.value(ms(n));
        assert!((0.35..0.65).contains(&at(50)), "{}", at(50));
        assert!((0.75..0.9).contains(&at(100)), "{}", at(100));
        assert!(at(150) > 0.9 && at(200) > 0.97, "{} {}", at(150), at(200));
        let end = dock.ends_at().expect("a spring has an end");
        let settle = end.duration_since(start);
        assert!(
            settle >= Duration::from_millis(220) && settle <= Duration::from_millis(340),
            "{settle:?}"
        );
        assert!(dock.running(end - Duration::from_millis(1)));
        assert!(!dock.running(end));
        assert_eq!(dock.value(end), 1.0);
        assert_eq!(dock.velocity(end), 0.0);
    }

    #[test]
    fn a_dock_spring_reverses_mid_flight_keeping_its_place_and_speed() {
        let start = Instant::now();
        let ms = |n: u64| start + Duration::from_millis(n);
        let mut dock = Motion::rest(1.0);
        dock.go_spring(0.0, ardia_theme::motion::Spring::SIDEBAR_DOCK, start);
        let turn = ms(60);
        let (place, speed) = (dock.value(turn), dock.velocity(turn));
        assert!(speed < -1.0, "{speed}");
        dock.go_spring(1.0, ardia_theme::motion::Spring::SIDEBAR_DOCK, turn);
        assert!((dock.value(turn) - place).abs() < 1e-6);
        assert!((dock.velocity(turn) - speed).abs() < 1e-3);
        let after: Vec<f32> = (60..=500).map(|n| dock.value(ms(n))).collect();
        let lowest = after.iter().cloned().fold(f32::INFINITY, f32::min);
        assert!(lowest < place && lowest >= 0.0, "{lowest} {place}");
        let steps: Vec<f32> = after.windows(2).map(|pair| pair[1] - pair[0]).collect();
        assert!(
            steps.iter().all(|step| step.abs() < 0.03),
            "no jump: {steps:?}"
        );
        assert!(after.iter().all(|value| *value <= 1.0));
        assert_eq!(*after.last().expect("samples"), 1.0);
        assert!(!dock.running(ms(500)));
    }

    #[test]
    fn a_spring_aimed_where_it_rests_lands_at_once() {
        let now = Instant::now();
        let mut dock = Motion::rest(1.0);
        dock.go_spring(1.0, ardia_theme::motion::Spring::SIDEBAR_DOCK, now);
        assert!(!dock.running(now));
        assert_eq!(dock.value(now), 1.0);
    }

    #[test]
    fn a_timed_motion_hands_its_speed_to_a_spring() {
        let start = Instant::now();
        let mut peek = Motion::rest(0.0);
        peek.go(1.0, Duration::from_millis(200), Curve::Linear, start);
        let mid = start + Duration::from_millis(100);
        assert!(
            (peek.velocity(mid) - 5.0).abs() < 0.05,
            "{}",
            peek.velocity(mid)
        );
        let place = peek.value(mid);
        peek.go_spring(0.0, ardia_theme::motion::Spring::SIDEBAR_DOCK, mid);
        assert!((peek.value(mid) - place).abs() < 1e-6);
        assert!(peek.velocity(mid) > 4.9);
    }

    #[test]
    fn a_zero_duration_motion_lands_at_once() {
        let now = Instant::now();
        let mut dock = Motion::rest(1.0);
        dock.go(0.0, Duration::ZERO, Curve::EaseOut, now);
        assert_eq!(dock.value(now), 0.0);
        assert!(!dock.running(now));
    }
}
