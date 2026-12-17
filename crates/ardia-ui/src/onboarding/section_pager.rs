use std::time::{Duration, Instant};

use crate::swipe_pager::{Phase, Release, SwipePager, Track, WheelBurst, release_target};

pub const TRACKING_SCALE: f32 = crate::swipe_pager::TRACKING_SCALE;
pub const LINE: f32 = 40.0;
pub const EDGE_REST: Duration = ardia_theme::motion::duration::SLOWER;
pub const AT_EDGE: f32 = 0.5;
const WHEEL_THRESHOLD: f32 = 0.0;
const UNIT: f32 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub lo: f32,
    pub hi: f32,
}

pub fn fit(height: f32, viewport: f32, edge: f32) -> Fit {
    if height + edge * 2.0 <= viewport {
        let centre = height / 2.0 - viewport / 2.0;
        return Fit {
            lo: centre,
            hi: centre,
        };
    }
    Fit {
        lo: -edge,
        hi: height + edge - viewport,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stops {
    pub back: Option<f32>,
    pub lo: f32,
    pub hi: f32,
    pub forward: Option<f32>,
}

impl Stops {
    pub fn of(
        viewport: f32,
        edge: f32,
        gap: f32,
        active: f32,
        before: Option<f32>,
        after: Option<f32>,
    ) -> Stops {
        let here = fit(active, viewport, edge);
        Stops {
            back: before.map(|height| -(gap + height) + fit(height, viewport, edge).hi),
            lo: here.lo,
            hi: here.hi,
            forward: after.map(|height| active + gap + fit(height, viewport, edge).lo),
        }
    }

    pub fn clamp(&self, y: f32) -> f32 {
        y.max(self.lo).min(self.hi)
    }

    pub fn tall(&self) -> bool {
        self.hi - self.lo > AT_EDGE
    }

    pub fn progress(&self, y: f32) -> (f32, i32) {
        if y < self.lo
            && let Some(back) = self.back
        {
            return (((self.lo - y) / (self.lo - back).max(1.0)).min(1.0), -1);
        }
        if y > self.hi
            && let Some(forward) = self.forward
        {
            return (((y - self.hi) / (forward - self.hi).max(1.0)).min(1.0), 1);
        }
        (0.0, 0)
    }

    fn reach(&self, y: f32) -> (f32, f32) {
        if self.tall() && y > self.lo + AT_EDGE && y < self.hi - AT_EDGE {
            return (self.lo, self.hi);
        }
        let low = self.back.map_or(self.lo, |back| back.min(self.lo));
        let high = self.forward.map_or(self.hi, |forward| forward.max(self.hi));
        let (lo, hi) = if !self.tall() {
            (low, high)
        } else if y <= self.lo + AT_EDGE {
            (low, self.hi)
        } else {
            (self.lo, high)
        };
        (lo.min(y), hi.max(y))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Back,
    Forward,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SectionPager {
    swipe: SwipePager,
    reach: Option<(f32, f32)>,
    wheel: WheelBurst,
    inside_at: Option<Instant>,
    coasting: bool,
    still: bool,
}

impl Default for SectionPager {
    fn default() -> Self {
        SectionPager {
            swipe: SwipePager::new(TRACKING_SCALE, 0.0),
            reach: None,
            wheel: WheelBurst::default(),
            inside_at: None,
            coasting: false,
            still: false,
        }
    }
}

impl SectionPager {
    pub fn position(&mut self, now: Instant) -> f32 {
        if self.still
            && let Some(to) = self.swipe.settling_to()
        {
            self.swipe.place(to);
        }
        self.swipe.position(now)
    }

    pub fn hold_still(&mut self, still: bool) {
        self.still = still;
    }

    pub fn running(&self) -> bool {
        self.swipe.moving()
    }

    pub fn engaged(&self) -> bool {
        self.swipe.engaged()
    }

    pub fn heading(&self) -> Option<f32> {
        self.swipe.settling_to()
    }

    pub fn place(&mut self, at: f32) {
        self.swipe.drop_gesture();
        self.reach = None;
        self.swipe.let_go();
        self.swipe.place(at);
    }

    pub fn shift(&mut self, by: f32) {
        self.swipe.shift(by);
        if let Some((lo, hi)) = self.reach.as_mut() {
            *lo += by;
            *hi += by;
        }
    }

    pub fn retarget(&mut self, to: f32, now: Instant) {
        if self
            .swipe
            .settling_to()
            .is_some_and(|target| (target - to).abs() <= AT_EDGE)
        {
            return;
        }
        let at = self.swipe.position(now);
        if self.swipe.settling_to().is_none() && (at - to).abs() <= AT_EDGE {
            self.swipe.place(to);
            return;
        }
        let velocity = self.swipe.settle_velocity(now);
        self.swipe.settle_to(to, velocity, now);
    }

    pub fn keep_in(&mut self, stops: Stops, now: Instant) {
        if self.swipe.engaged() {
            return;
        }
        let target = self
            .swipe
            .settling_to()
            .unwrap_or_else(|| self.swipe.position(now));
        let kept = stops.clamp(target);
        if (kept - target).abs() > AT_EDGE {
            self.coasting = false;
            self.retarget(kept, now);
        }
    }

    pub fn refused(&mut self, stops: Stops, now: Instant) {
        let at = self.swipe.position(now);
        self.retarget(stops.clamp(at), now);
    }

    pub fn gesture(
        &mut self,
        phase: Phase,
        dx: f32,
        dy: f32,
        stops: Stops,
        now: Instant,
        event_time: Option<Duration>,
    ) -> Option<Turn> {
        match phase {
            Phase::Prepare => {
                self.coasting = false;
                self.swipe.prepare(now);
                None
            }
            Phase::Started => {
                self.coasting = false;
                let at = self.swipe.position(now);
                let (lo, hi) = stops.reach(at);
                self.reach = Some((lo, hi));
                self.swipe.begin(lo, hi, now, event_time);
                self.track(dx, dy, stops, now, event_time);
                None
            }
            Phase::Moved => {
                self.track(dx, dy, stops, now, event_time);
                None
            }
            Phase::Ended | Phase::Cancelled => {
                let rest = stops.clamp(self.swipe.last_position());
                let release = self.swipe.end(dy, dx, UNIT, rest, now)?;
                let reach = self.reach.take().unwrap_or((stops.lo, stops.hi));
                if phase == Phase::Cancelled {
                    self.swipe
                        .land(stops.clamp(release.position), release, UNIT, now);
                    return None;
                }
                self.released(release, reach, stops, now)
            }
        }
    }

    fn released(
        &mut self,
        release: Release,
        reach: (f32, f32),
        stops: Stops,
        now: Instant,
    ) -> Option<Turn> {
        let y = release.position;
        if y < stops.lo {
            let back = stops.back.filter(|_| reach.0 < stops.lo - AT_EDGE);
            if let Some(back) = back {
                let page = 1.0 - (stops.lo - y) / (stops.lo - back).max(1.0);
                if release_target(page, release.velocity, 1, 2) == 0 {
                    self.swipe.land(back, release, UNIT, now);
                    return Some(Turn::Back);
                }
            }
            self.swipe.land(stops.lo, release, UNIT, now);
            return None;
        }
        if y > stops.hi {
            let forward = stops.forward.filter(|_| reach.1 > stops.hi + AT_EDGE);
            if let Some(forward) = forward {
                let page = (y - stops.hi) / (forward - stops.hi).max(1.0);
                if release_target(page, release.velocity, 0, 2) == 1 {
                    self.swipe.land(forward, release, UNIT, now);
                    return Some(Turn::Forward);
                }
            }
            self.swipe.land(stops.hi, release, UNIT, now);
            return None;
        }
        if stops.tall() {
            self.swipe.let_go();
            self.coasting = true;
        } else {
            self.swipe.land(stops.lo, release, UNIT, now);
        }
        None
    }

    fn track(&mut self, dx: f32, dy: f32, stops: Stops, now: Instant, at: Option<Duration>) {
        if self.swipe.step(dy, dx, UNIT, now, at) == Track::Rejected {
            self.reach = None;
            let rest = stops.clamp(self.swipe.last_position());
            self.swipe.abandon(rest, now);
        }
    }

    pub fn momentum(&mut self, dy: f32, ended: bool, stops: Stops, now: Instant) {
        if self.coasting && !self.swipe.engaged() {
            let at = self.swipe.position(now);
            let next = stops.clamp(at - dy * TRACKING_SCALE);
            self.swipe.place(next);
            if (next - at).abs() <= f32::EPSILON {
                self.coasting = false;
            }
        }
        if ended {
            self.coasting = false;
            self.swipe.momentum_ended();
        }
    }

    pub fn coasting(&self) -> bool {
        self.coasting
    }

    pub fn wheel(&mut self, by: f32, stops: Stops, now: Instant) -> Option<Turn> {
        self.coasting = false;
        if self.swipe.engaged() || by == 0.0 || !by.is_finite() || self.wheel.cooling(now) {
            return None;
        }
        let base = self
            .swipe
            .settling_to()
            .unwrap_or_else(|| self.swipe.position(now));
        if stops.tall() {
            let next = stops.clamp(base + by);
            if (next - base).abs() > AT_EDGE {
                self.inside_at = Some(now);
                self.retarget(next, now);
                return None;
            }
        }
        if self
            .inside_at
            .is_some_and(|at| now.saturating_duration_since(at) < EDGE_REST)
        {
            return None;
        }
        let (turn, stop) = match self.wheel.read(-by, WHEEL_THRESHOLD, now)? {
            step if step > 0 => (Turn::Forward, stops.forward?),
            _ => (Turn::Back, stops.back?),
        };
        self.inside_at = None;
        self.retarget(stop, now);
        Some(turn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: f32 = 600.0;
    const RATE: f32 = crate::sidebar::pager::TRACKING_SCALE;

    fn stops() -> Stops {
        Stops::of(ROOM, 32.0, 64.0, 300.0, Some(300.0), Some(300.0))
    }

    fn tall() -> Stops {
        Stops::of(ROOM, 32.0, 64.0, 900.0, Some(300.0), Some(300.0))
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn drive(
        pager: &mut SectionPager,
        stops: Stops,
        start: Instant,
        deltas: &[f32],
    ) -> (Option<Turn>, Vec<f32>) {
        let mut seen = Vec::new();
        let mut at = start;
        pager.gesture(Phase::Started, 0.0, 0.0, stops, at, Some(ms(0)));
        for (i, dy) in deltas.iter().enumerate() {
            at = start + ms(8 * (i as u64 + 1));
            pager.gesture(
                Phase::Moved,
                0.0,
                *dy,
                stops,
                at,
                Some(ms(8 * (i as u64 + 1))),
            );
            seen.push(pager.position(at));
        }
        let end = start + ms(8 * (deltas.len() as u64 + 1));
        let turn = pager.gesture(Phase::Ended, 0.0, 0.0, stops, end, None);
        (turn, seen)
    }

    fn rest_at(stops: Stops) -> SectionPager {
        let mut pager = SectionPager::default();
        pager.place(stops.lo);
        pager
    }

    #[test]
    fn the_stops_put_each_neighbour_where_its_section_rests() {
        let s = stops();
        assert_eq!((s.lo, s.hi), (-150.0, -150.0));
        assert_eq!(s.forward, Some(300.0 + 64.0 - 150.0));
        assert_eq!(s.back, Some(-(64.0 + 300.0) - 150.0));
        let t = tall();
        assert_eq!((t.lo, t.hi), (-32.0, 332.0));
    }

    #[test]
    fn the_section_follows_the_fingers_at_the_profile_swipes_rate() {
        assert_eq!(TRACKING_SCALE, crate::sidebar::pager::TRACKING_SCALE);
        let s = stops();
        let mut pager = rest_at(s);
        let now = Instant::now();
        let (_, seen) = drive(&mut pager, s, now, &[-10.0, -10.0, -10.0]);
        let expected = [1.0, 2.0, 3.0].map(|k| s.lo + 10.0 * RATE * k);
        for (seen, expected) in seen.iter().zip(expected) {
            assert!((seen - expected).abs() < 1e-3, "{seen} vs {expected}");
        }
    }

    #[test]
    fn the_old_steer_teleported_a_section_after_28_points_and_the_pager_does_not() {
        let s = stops();
        let mut pager = rest_at(s);
        let now = Instant::now();
        let (_, seen) = drive(&mut pager, s, now, &[-10.0; 6]);
        let jumps: Vec<f32> = seen.windows(2).map(|w| (w[1] - w[0]).abs()).collect();
        assert!(
            jumps.iter().all(|jump| *jump <= 10.0 * RATE + 1e-3),
            "{jumps:?}"
        );
        assert!((seen[5] - (s.lo + 60.0 * RATE)).abs() < 1e-3);
    }

    #[test]
    fn a_flick_turns_one_section_and_springs_onto_it() {
        let s = stops();
        let mut pager = rest_at(s);
        let now = Instant::now();
        let (turn, _) = drive(&mut pager, s, now, &[-3.0, -8.0, -16.0, -24.0]);
        assert_eq!(turn, Some(Turn::Forward));
        assert_eq!(pager.heading(), s.forward);
        let done = now + ms(800);
        assert!((pager.position(done) - s.forward.unwrap()).abs() < 1e-3);
        assert!(pager.swipe.swallows_momentum());
    }

    #[test]
    fn a_slow_short_drag_that_turns_back_settles_on_its_own_section() {
        let s = stops();
        let mut pager = rest_at(s);
        let now = Instant::now();
        let mut deltas = vec![-3.0; 10];
        deltas.extend([2.0; 14]);
        let (turn, _) = drive(&mut pager, s, now, &deltas);
        assert_eq!(turn, None);
        assert_eq!(pager.heading(), Some(s.lo));
    }

    #[test]
    fn a_drag_that_stops_before_lifting_takes_the_nearest_section() {
        let s = stops();
        let now = Instant::now();
        let mut deltas = vec![-20.0 / RATE; 12];
        deltas.extend([0.0; 14]);
        let mut pager = rest_at(s);
        let (turn, _) = drive(&mut pager, s, now, &deltas);
        assert_eq!(turn, Some(Turn::Forward));
        let mut deltas = vec![-10.0 / RATE; 12];
        deltas.extend([0.0; 14]);
        let mut pager = rest_at(s);
        let (turn, _) = drive(&mut pager, s, now, &deltas);
        assert_eq!(turn, None);
        assert_eq!(pager.heading(), Some(s.lo));
    }

    #[test]
    fn the_first_and_last_sections_rubber_band_and_spring_back() {
        let s = Stops::of(ROOM, 32.0, 64.0, 300.0, None, None);
        let mut pager = rest_at(s);
        let now = Instant::now();
        let (turn, seen) = drive(&mut pager, s, now, &[20.0; 20]);
        assert_eq!(turn, None);
        let pulled = s.lo - seen.last().copied().unwrap();
        assert!(pulled > 0.0 && pulled < 400.0 * 0.5, "{pulled}");
        assert_eq!(pager.heading(), Some(s.lo));
        let (turn, _) = drive(&mut pager, s, now + ms(2000), &[-20.0; 20]);
        assert_eq!(turn, None);
        assert!((pager.position(now + ms(4000)) - s.hi).abs() < 1e-3);
    }

    #[test]
    fn a_hand_on_the_trackpad_catches_a_settling_section_and_carries_on_from_there() {
        let s = stops();
        let mut pager = rest_at(s);
        let now = Instant::now();
        drive(&mut pager, s, now, &[-3.0, -8.0, -16.0, -24.0]);
        let caught_at = now + ms(120);
        pager.gesture(Phase::Prepare, 0.0, 0.0, s, caught_at, None);
        let held = pager.position(caught_at);
        assert!(held > s.lo && held < s.forward.unwrap(), "{held}");
        assert_eq!(pager.position(caught_at + ms(300)), held);
        let (turn, seen) = drive(&mut pager, s, caught_at, &[4.0, 8.0, 16.0]);
        assert!((seen[0] - (held - 4.0 * RATE)).abs() < 1e-3);
        assert_eq!(turn, None);
        assert_eq!(pager.heading(), Some(s.lo));
    }

    #[test]
    fn a_horizontal_swipe_never_moves_the_sections() {
        let s = stops();
        let mut pager = rest_at(s);
        let now = Instant::now();
        pager.gesture(Phase::Started, 0.0, 0.0, s, now, None);
        for i in 1..8 {
            pager.gesture(Phase::Moved, -14.0, -1.0, s, now + ms(8 * i), None);
        }
        assert_eq!(pager.position(now + ms(80)), s.lo);
        assert_eq!(
            pager.gesture(Phase::Ended, 0.0, 0.0, s, now + ms(90), None),
            None
        );
        assert!(!pager.running());
    }

    #[test]
    fn momentum_after_a_turn_is_swallowed_but_coasts_inside_a_tall_section() {
        let s = stops();
        let mut pager = rest_at(s);
        let now = Instant::now();
        drive(&mut pager, s, now, &[-3.0, -8.0, -16.0, -24.0]);
        let heading = pager.heading();
        pager.momentum(-30.0, false, s, now + ms(60));
        assert_eq!(pager.heading(), heading);

        let t = tall();
        let mut pager = rest_at(t);
        pager.place(100.0);
        let (turn, _) = drive(&mut pager, t, now, &[-6.0, -10.0, -14.0]);
        assert_eq!(turn, None);
        assert!(pager.coasting());
        pager.momentum(-12.0, false, t, now + ms(60));
        assert!((pager.position(now + ms(60)) - (100.0 + 42.0 * RATE)).abs() < 1e-3);
        pager.momentum(-500.0, false, t, now + ms(70));
        assert_eq!(pager.position(now + ms(70)), t.hi);
    }

    #[test]
    fn a_gesture_that_starts_inside_a_tall_section_stops_at_its_edge() {
        let t = tall();
        let mut pager = rest_at(t);
        pager.place(t.hi - 20.0);
        let now = Instant::now();
        let (turn, _) = drive(&mut pager, t, now, &[-10.0, -20.0, -30.0, -30.0]);
        assert_eq!(turn, None);
        assert_eq!(pager.heading(), Some(t.hi));
        pager.position(now + ms(900));
        let (turn, _) = drive(&mut pager, t, now + ms(1000), &[-10.0, -20.0, -30.0, -30.0]);
        assert_eq!(turn, Some(Turn::Forward));
    }

    #[test]
    fn a_wheel_notch_turns_one_section_then_cools_down() {
        let s = stops();
        let mut pager = rest_at(s);
        let now = Instant::now();
        assert_eq!(pager.wheel(LINE, s, now), Some(Turn::Forward));
        assert_eq!(pager.heading(), s.forward);
        assert_eq!(pager.wheel(LINE, s, now + ms(100)), None);
        assert_eq!(pager.wheel(-LINE, s, now + ms(400)), Some(Turn::Back));
    }

    #[test]
    fn wheel_notches_scroll_a_tall_section_and_rest_at_its_edge_before_turning() {
        let t = tall();
        let mut pager = rest_at(t);
        let now = Instant::now();
        assert_eq!(pager.wheel(LINE, t, now), None);
        assert_eq!(pager.heading(), Some(t.lo + LINE));
        pager.place(t.hi);
        assert_eq!(pager.wheel(LINE, t, now + ms(100)), None);
        assert_eq!(pager.wheel(LINE, t, now + ms(500)), Some(Turn::Forward));
    }

    #[test]
    fn a_refused_turn_springs_back_to_the_edge() {
        let s = stops();
        let mut pager = rest_at(s);
        let now = Instant::now();
        drive(&mut pager, s, now, &[-3.0, -8.0, -16.0, -24.0]);
        pager.refused(s, now + ms(50));
        assert_eq!(pager.heading(), Some(s.hi));
    }

    #[test]
    fn shifting_to_the_new_section_keeps_the_motion_continuous() {
        let s = stops();
        let mut pager = rest_at(s);
        let now = Instant::now();
        drive(&mut pager, s, now, &[-3.0, -8.0, -16.0, -24.0]);
        let mid = now + ms(100);
        let before = pager.position(mid);
        let offset = 300.0 + 64.0;
        pager.shift(-offset);
        assert!((pager.position(mid) - (before - offset)).abs() < 1e-3);
        assert_eq!(pager.heading(), Some(s.forward.unwrap() - offset));
        assert_eq!(pager.heading(), Some(s.lo));
    }
}
