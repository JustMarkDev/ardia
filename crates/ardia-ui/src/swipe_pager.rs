use std::time::{Duration, Instant};

pub const TRACKING_SCALE: f32 = 0.5;
pub const RUBBER_LIMIT: f32 = 255.0;
pub const RUBBER_COEFFICIENT: f32 = 0.15;
pub const RELEASE_VELOCITY: f32 = 5.0;
pub const SETTLE_RESPONSE: f32 = 0.25;
pub const WHEEL_BURST: Duration = Duration::from_millis(49);
pub const WHEEL_COOLDOWN: Duration = Duration::from_millis(250);
pub const WHEEL_QUIET: Duration = Duration::from_millis(150);
const SAMPLE_WINDOW: Duration = Duration::from_millis(100);
pub const START_DISTANCE: f32 = 4.0;
pub const START_DOMINANCE: f32 = 1.5;
pub const CANCEL_DOMINANCE: f32 = 2.0;
pub const CROSS_INTENT: f32 = 3.0 * START_DISTANCE;
pub const TOUCHPAD_PIXEL_THRESHOLD: f32 = 24.0;
const TOUCHPAD_LINE_THRESHOLD: f32 = 0.5;
pub const LINE_CROSS_INTENT: f32 = 0.15;
pub const REST: f32 = 0.0005;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Prepare,
    Started,
    Moved,
    Ended,
    Cancelled,
}

pub fn rubber_band(over: f32) -> f32 {
    if over <= 0.0 {
        return 0.0;
    }
    RUBBER_LIMIT * (1.0 - 1.0 / (RUBBER_COEFFICIENT * over / RUBBER_LIMIT + 1.0))
}

pub fn banded(points: f32, last: f32) -> f32 {
    if points < 0.0 {
        -rubber_band(-points)
    } else if points > last {
        last + rubber_band(points - last)
    } else {
        points
    }
}

pub fn banded_between(raw: f32, lo: f32, hi: f32, unit: f32) -> f32 {
    if raw > hi {
        hi + rubber_band((raw - hi) * unit) / unit
    } else if raw < lo {
        lo - rubber_band((lo - raw) * unit) / unit
    } else {
        raw
    }
}

pub fn release_target(position: f32, velocity: f32, began: usize, pages: usize) -> usize {
    if pages == 0 {
        return 0;
    }
    let last = (pages - 1) as f32;
    let raw = if velocity.abs() >= RELEASE_VELOCITY {
        if velocity > 0.0 {
            position.floor() + 1.0
        } else {
            position.ceil() - 1.0
        }
    } else {
        position.round()
    };
    let began = (began as f32).min(last);
    raw.clamp(0.0, last)
        .clamp((began - 1.0).max(0.0), (began + 1.0).min(last)) as usize
}

pub fn settle_omega() -> f32 {
    const PROFILE_SETTLE_SPAN: f32 = 11.0;
    PROFILE_SETTLE_SPAN / SETTLE_RESPONSE
}

pub fn critically_damped(from: f32, to: f32, velocity: f32, elapsed: f32) -> (f32, f32) {
    let omega = settle_omega();
    let limit = omega * (to - from);
    let velocity = velocity.clamp(limit.min(0.0), limit.max(0.0));
    spring_sample(from, to, velocity, elapsed, omega)
}

fn spring_sample(from: f32, to: f32, velocity: f32, elapsed: f32, omega: f32) -> (f32, f32) {
    let x0 = from - to;
    let b = velocity + omega * x0;
    let decay = (-omega * elapsed).exp();
    let x = (x0 + b * elapsed) * decay;
    let v = (b - omega * (x0 + b * elapsed)) * decay;
    (to + x, v)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    Wait,
    Track,
    Reject,
}

pub fn start_gate(along: f32, across: f32) -> Gate {
    if across.abs() >= CROSS_INTENT && CANCEL_DOMINANCE * along.abs() < across.abs() {
        Gate::Reject
    } else if along == 0.0 || START_DOMINANCE * along.abs() < across.abs() {
        Gate::Wait
    } else {
        Gate::Track
    }
}

pub fn sample_velocity(samples: &[(Duration, f32)]) -> f32 {
    let (Some(first), Some(last)) = (samples.first(), samples.last()) else {
        return 0.0;
    };
    let span = last.0.saturating_sub(first.0).as_secs_f32();
    if span <= 0.0 {
        return 0.0;
    }
    (last.1 - first.1) / span
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum SampleClock {
    Event,
    Handled(Instant),
}

impl SampleClock {
    fn starting(now: Instant, event_time: Option<Duration>) -> Self {
        match event_time.filter(|at| !at.is_zero()) {
            Some(_) => SampleClock::Event,
            None => SampleClock::Handled(now),
        }
    }

    fn read(self, now: Instant, event_time: Option<Duration>) -> Option<Duration> {
        match self {
            SampleClock::Event => event_time.filter(|at| !at.is_zero()),
            SampleClock::Handled(origin) => Some(now.saturating_duration_since(origin)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Settle {
    from: f32,
    to: f32,
    velocity: f32,
    start: Instant,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Motion {
    Free,
    Profile,
}

impl Motion {
    fn sample(self, settle: Settle, now: Instant) -> (f32, f32) {
        let elapsed = now.saturating_duration_since(settle.start).as_secs_f32();
        let Settle {
            from, to, velocity, ..
        } = settle;
        match self {
            Self::Free => spring_sample(
                from,
                to,
                velocity,
                elapsed,
                std::f32::consts::TAU / SETTLE_RESPONSE,
            ),
            Self::Profile => critically_damped(from, to, velocity, elapsed),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Gesture {
    start: f32,
    lo: f32,
    hi: f32,
    along: f32,
    across: f32,
    samples: Vec<(Duration, f32)>,
    clock: SampleClock,
    decided: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Track {
    Waiting,
    Rejected,
    Moved(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Release {
    pub position: f32,
    pub velocity: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SwipePager {
    scale: f32,
    motion: Motion,
    position: f32,
    settle: Option<Settle>,
    gesture: Option<Gesture>,
    holding: bool,
    ignoring_momentum: bool,
    swallowing: bool,
}

impl SwipePager {
    pub fn new(scale: f32, position: f32) -> Self {
        SwipePager {
            scale,
            motion: Motion::Free,
            position,
            settle: None,
            gesture: None,
            holding: false,
            ignoring_momentum: false,
            swallowing: false,
        }
    }

    pub(crate) fn profiles() -> Self {
        Self {
            motion: Motion::Profile,
            ..Self::new(TRACKING_SCALE, 0.0)
        }
    }

    pub fn position(&mut self, now: Instant) -> f32 {
        if let Some(settle) = self.settle {
            let (x, v) = self.motion.sample(settle, now);
            if (x - settle.to).abs() < REST && v.abs() < 0.01 {
                self.position = settle.to;
                self.settle = None;
            } else {
                self.position = x;
            }
        }
        self.position
    }

    pub fn last_position(&self) -> f32 {
        self.position
    }

    pub fn settling_to(&self) -> Option<f32> {
        self.settle.map(|settle| settle.to)
    }

    pub fn settle_velocity(&self, now: Instant) -> f32 {
        self.settle.map_or(0.0, |s| self.motion.sample(s, now).1)
    }

    pub fn idle(&self) -> bool {
        self.gesture.is_none() && self.settle.is_none() && !self.holding
    }

    pub fn moving(&self) -> bool {
        self.settle.is_some() || self.holding || self.decided()
    }

    pub fn decided(&self) -> bool {
        self.gesture.as_ref().is_some_and(|g| g.decided)
    }

    pub fn engaged(&self) -> bool {
        self.holding || self.gesture.is_some()
    }

    pub fn animating(&self) -> bool {
        self.settle.is_some()
    }

    pub fn swallows_momentum(&self) -> bool {
        self.swallowing
    }

    pub fn momentum_ended(&mut self) {
        self.swallowing = false;
    }

    pub fn tracked_velocity(&self) -> f32 {
        self.gesture
            .as_ref()
            .map_or(0.0, |g| sample_velocity(&g.samples))
    }

    pub fn place(&mut self, at: f32) {
        self.settle = None;
        self.position = at;
    }

    pub fn drop_gesture(&mut self) {
        self.gesture = None;
        self.holding = false;
    }

    pub fn reset(&mut self, at: f32) {
        self.drop_gesture();
        self.place(at);
    }

    pub fn shift(&mut self, by: f32) {
        self.position += by;
        if let Some(settle) = self.settle.as_mut() {
            settle.from += by;
            settle.to += by;
        }
        if let Some(gesture) = self.gesture.as_mut() {
            gesture.start += by;
            gesture.lo += by;
            gesture.hi += by;
        }
    }

    pub fn settle_to(&mut self, to: f32, velocity: f32, now: Instant) {
        self.holding = false;
        self.settle = Some(Settle {
            from: self.position,
            to,
            velocity,
            start: now,
        });
    }

    pub fn abandon(&mut self, rest: f32, now: Instant) {
        self.gesture = None;
        if self.holding || (self.position - rest).abs() > REST {
            self.settle_to(rest, 0.0, now);
        }
    }

    pub fn prepare(&mut self, now: Instant) {
        self.swallowing = false;
        self.ignoring_momentum = false;
        if self.settle.is_some() {
            self.position(now);
            self.settle = None;
            self.holding = true;
        }
    }

    pub fn begin(&mut self, lo: f32, hi: f32, now: Instant, event_time: Option<Duration>) {
        self.swallowing = false;
        self.ignoring_momentum = false;
        let position = self.position(now);
        self.settle = None;
        self.gesture = Some(Gesture {
            start: position,
            lo,
            hi,
            along: 0.0,
            across: 0.0,
            samples: Vec::new(),
            clock: SampleClock::starting(now, event_time),
            decided: false,
        });
    }

    pub fn step(
        &mut self,
        along: f32,
        across: f32,
        unit: f32,
        now: Instant,
        event_time: Option<Duration>,
    ) -> Track {
        if self.ignoring_momentum {
            return Track::Waiting;
        }
        let Some(mut gesture) = self.gesture.take() else {
            return Track::Waiting;
        };
        gesture.along += along;
        gesture.across += across;
        if !gesture.decided {
            match start_gate(gesture.along, gesture.across) {
                Gate::Reject => return Track::Rejected,
                Gate::Wait => {
                    self.gesture = Some(gesture);
                    return Track::Waiting;
                }
                Gate::Track => {
                    gesture.decided = true;
                    self.holding = false;
                }
            }
        }
        let position = self.placed(&gesture, unit);
        self.position = position;
        if let Some(at) = gesture.clock.read(now, event_time) {
            gesture.samples.push((at, position * unit));
            gesture
                .samples
                .retain(|(sampled, _)| at.saturating_sub(*sampled) <= SAMPLE_WINDOW);
        }
        self.gesture = Some(gesture);
        Track::Moved(position)
    }

    pub fn end(
        &mut self,
        along: f32,
        across: f32,
        unit: f32,
        rest: f32,
        now: Instant,
    ) -> Option<Release> {
        self.ignoring_momentum = true;
        let Some(mut gesture) = self.gesture.take() else {
            if self.holding {
                self.abandon(rest, now);
            }
            return None;
        };
        if !gesture.decided {
            self.abandon(rest, now);
            return None;
        }
        gesture.along += along;
        gesture.across += across;
        self.position = self.placed(&gesture, unit);
        Some(Release {
            position: self.position,
            velocity: sample_velocity(&gesture.samples),
        })
    }

    pub fn land(&mut self, target: f32, release: Release, unit: f32, now: Instant) {
        let toward = (target - self.position) * release.velocity > 0.0;
        self.swallowing = true;
        self.settle_to(
            target,
            if toward { release.velocity / unit } else { 0.0 },
            now,
        );
    }

    pub fn let_go(&mut self) {
        self.holding = false;
        self.swallowing = false;
        self.settle = None;
    }

    fn placed(&self, gesture: &Gesture, unit: f32) -> f32 {
        let raw = gesture.start - gesture.along * self.scale / unit;
        banded_between(raw, gesture.lo, gesture.hi, unit)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum WheelUnit {
    #[default]
    Pixels,
    Lines,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WheelBurst {
    sum: f32,
    cross: f32,
    unit: WheelUnit,
    last: Option<Instant>,
    trigger: Option<Instant>,
    hold_until_quiet: Option<Duration>,
    held: bool,
}

impl WheelBurst {
    pub fn held_until_quiet(quiet: Duration) -> Self {
        WheelBurst {
            hold_until_quiet: Some(quiet),
            ..WheelBurst::default()
        }
    }

    fn holding(&mut self, now: Instant) -> bool {
        let Some(quiet) = self.hold_until_quiet.filter(|_| self.held) else {
            return false;
        };
        let streaming = self
            .last
            .is_some_and(|at| now.saturating_duration_since(at) <= quiet);
        if streaming {
            self.last = Some(now);
        } else {
            self.held = false;
            self.sum = 0.0;
            self.cross = 0.0;
        }
        streaming
    }

    pub fn read_axis(
        &mut self,
        along: f32,
        across: f32,
        lines: bool,
        pixel_threshold: f32,
        now: Instant,
        accept: impl FnOnce(i32) -> bool,
    ) -> Option<i32> {
        if !along.is_finite() || !across.is_finite() {
            return None;
        }
        let Some(quiet) = self.hold_until_quiet else {
            if along.abs() <= across.abs() * START_DOMINANCE {
                return None;
            }
            return if lines {
                self.read_line_toward(along, now, accept)
            } else {
                self.read_toward(along, pixel_threshold, now, accept)
            };
        };
        if self.holding(now) || self.cooling(now) {
            return None;
        }
        let unit = if lines {
            WheelUnit::Lines
        } else {
            WheelUnit::Pixels
        };
        if self
            .last
            .is_none_or(|at| now.saturating_duration_since(at) > quiet)
            || self.unit != unit
        {
            self.sum = 0.0;
            self.cross = 0.0;
            self.unit = unit;
        }
        self.last = Some(now);
        self.cross += across.abs();
        self.sum += along;
        let (threshold, cross_lock) = if lines {
            (TOUCHPAD_LINE_THRESHOLD, LINE_CROSS_INTENT)
        } else {
            (TOUCHPAD_PIXEL_THRESHOLD, CROSS_INTENT)
        };
        if self.cross >= cross_lock && self.sum.abs() <= self.cross * START_DOMINANCE {
            self.sum = 0.0;
            self.cross = 0.0;
            self.held = true;
            return None;
        }
        if self.sum.abs() <= threshold || self.sum.abs() <= self.cross * START_DOMINANCE {
            return None;
        }
        let step = if self.sum > 0.0 { -1 } else { 1 };
        self.sum = 0.0;
        self.cross = 0.0;
        self.trigger = Some(now);
        if !accept(step) {
            return None;
        }
        self.held = true;
        Some(step)
    }

    pub fn read(&mut self, delta: f32, threshold: f32, now: Instant) -> Option<i32> {
        self.read_toward(delta, threshold, now, |_| true)
    }

    pub fn read_toward(
        &mut self,
        delta: f32,
        threshold: f32,
        now: Instant,
        accept: impl FnOnce(i32) -> bool,
    ) -> Option<i32> {
        if self.holding(now) {
            return None;
        }
        if self
            .trigger
            .is_some_and(|at| now.saturating_duration_since(at) <= WHEEL_COOLDOWN)
        {
            return None;
        }
        if self
            .last
            .is_none_or(|at| now.saturating_duration_since(at) > WHEEL_BURST)
        {
            self.sum = 0.0;
        }
        self.last = Some(now);
        self.sum += delta;
        if self.sum.abs() <= threshold {
            return None;
        }
        let step = if self.sum > 0.0 { -1 } else { 1 };
        self.sum = 0.0;
        self.trigger = Some(now);
        if !accept(step) {
            return None;
        }
        self.held = self.hold_until_quiet.is_some();
        Some(step)
    }

    pub fn read_line(&mut self, delta: f32, now: Instant) -> Option<i32> {
        self.read_line_toward(delta, now, |_| true)
    }

    pub fn read_line_toward(
        &mut self,
        delta: f32,
        now: Instant,
        accept: impl FnOnce(i32) -> bool,
    ) -> Option<i32> {
        self.sum = 0.0;
        self.read_toward(delta, 0.0, now, accept)
    }

    pub fn cooling(&self, now: Instant) -> bool {
        self.trigger
            .is_some_and(|at| now.saturating_duration_since(at) <= WHEEL_COOLDOWN)
    }
}

pub fn stray_phase(gesture: gpui::ScrollPhase, touch: gpui::TouchPhase) -> Option<Phase> {
    match gesture {
        gpui::ScrollPhase::MayBegin | gpui::ScrollPhase::Began => Some(Phase::Cancelled),
        gpui::ScrollPhase::Changed | gpui::ScrollPhase::Stationary => Some(Phase::Moved),
        gpui::ScrollPhase::Ended => Some(Phase::Ended),
        gpui::ScrollPhase::Cancelled => Some(Phase::Cancelled),
        gpui::ScrollPhase::None => match touch {
            gpui::TouchPhase::Ended => Some(Phase::Ended),
            gpui::TouchPhase::Cancelled => Some(Phase::Cancelled),
            _ => None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shift_moves_the_spring_and_the_gesture_together() {
        let now = Instant::now();
        let mut pager = SwipePager::new(1.0, 100.0);
        pager.settle_to(300.0, 0.0, now);
        let later = now + Duration::from_millis(60);
        let before = pager.position(later);
        pager.shift(-200.0);
        assert!((pager.position(later) - (before - 200.0)).abs() < 1e-3);
        assert_eq!(pager.settling_to(), Some(100.0));
    }

    #[test]
    fn events_stamped_zero_fall_back_to_the_handling_clock() {
        let start = Instant::now();
        let mut pager = SwipePager::new(1.0, 0.0);
        pager.begin(-500.0, 500.0, start, Some(Duration::ZERO));
        for i in 1..=4 {
            pager.step(
                -10.0,
                0.0,
                1.0,
                start + Duration::from_millis(8 * i),
                Some(Duration::ZERO),
            );
        }
        assert!((pager.tracked_velocity() - 30.0 / 0.024).abs() < 1.0);
    }

    #[test]
    fn a_wheel_burst_pages_once_then_cools_down() {
        let now = Instant::now();
        let mut wheel = WheelBurst::default();
        assert_eq!(wheel.read(-0.6, 1.0, now), None);
        assert_eq!(
            wheel.read(-0.6, 1.0, now + Duration::from_millis(20)),
            Some(1)
        );
        assert!(wheel.cooling(now + Duration::from_millis(100)));
        assert_eq!(
            wheel.read(-5.0, 1.0, now + Duration::from_millis(100)),
            None
        );
        assert_eq!(
            wheel.read(3.0, 1.0, now + Duration::from_millis(400)),
            Some(-1)
        );
    }

    #[test]
    fn held_wheel_axis_lock_holds_through_vertical_stream_until_quiet() {
        let now = Instant::now();
        let ms = Duration::from_millis;
        let mut wheel = WheelBurst::held_until_quiet(WHEEL_QUIET);
        assert_eq!(
            wheel.read_axis(f32::NAN, 0.0, false, 1.0, now, |_| true),
            None
        );
        assert_eq!(wheel.read_axis(1.0, -14.0, false, 1.0, now, |_| true), None);
        for i in 1..=6 {
            assert_eq!(
                wheel.read_axis(-10.0, -0.5, false, 1.0, now + ms(8 * i), |_| true),
                None
            );
        }
        let after_lift = now + ms(48) + WHEEL_QUIET + ms(20);
        let mut triggered = None;
        for i in 0..5 {
            triggered = triggered.or(wheel.read_axis(
                -8.0,
                -0.5,
                false,
                1.0,
                after_lift + ms(8 * i),
                |_| true,
            ));
        }
        assert_eq!(triggered, Some(1));
    }
}

#[cfg(any(test, kani))]
#[cfg_attr(kani, path = "swipe_pager/proofs.rs")]
mod proofs;
