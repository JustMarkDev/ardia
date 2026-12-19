mod landing;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use ardia_state::ProfileId;

pub use crate::swipe_pager::{
    CANCEL_DOMINANCE, Gate, Phase, RELEASE_VELOCITY, RUBBER_COEFFICIENT, RUBBER_LIMIT,
    SETTLE_RESPONSE, START_DISTANCE, START_DOMINANCE, WHEEL_BURST, WHEEL_COOLDOWN, WHEEL_QUIET,
    banded, banded_between, critically_damped, release_target, rubber_band, sample_velocity,
    settle_omega, start_gate, stray_phase,
};
use crate::swipe_pager::{REST, SwipePager, Track, WheelBurst};

pub const TRACKING_SCALE: f32 = crate::swipe_pager::TRACKING_SCALE;
pub const WHEEL_THRESHOLD: f32 = 1.0;

pub fn drag_bounds(home: usize, position: f32, pages: usize) -> (usize, usize) {
    let last = pages.saturating_sub(1);
    let lo = (home.saturating_sub(1) as f32)
        .min(position.floor())
        .max(0.0) as usize;
    let hi = ((home + 1).min(last) as f32)
        .max(position.ceil())
        .min(last as f32) as usize;
    (lo, hi)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SwipeOutcome {
    pub target: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Pages {
    home: usize,
}

fn profile_wheel() -> WheelBurst {
    profile_wheel_on(ardia_state::platform::Platform::current())
}

fn profile_wheel_on(platform: ardia_state::platform::Platform) -> WheelBurst {
    if ardia_state::platform::PlatformProfile::for_os(platform)
        .input
        .wheel_burst_quiet_hold
    {
        WheelBurst::held_until_quiet(WHEEL_QUIET)
    } else {
        WheelBurst::default()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pager {
    profile: Option<ProfileId>,
    swipe: SwipePager,
    pages: Option<Pages>,
    index: usize,
    wheel: WheelBurst,
    own_switch: Option<ProfileId>,
}

impl Default for Pager {
    fn default() -> Self {
        Pager {
            profile: None,
            swipe: SwipePager::profiles(),
            pages: None,
            index: 0,
            wheel: profile_wheel(),
            own_switch: None,
        }
    }
}

impl Pager {
    pub fn sync(&mut self, profile: &ProfileId, index: Option<usize>, now: Instant) -> f32 {
        let Some(index) = index else {
            self.index = 0;
            self.profile = Some(profile.clone());
            self.pages = None;
            self.swipe.reset(0.0);
            return 0.0;
        };
        self.index = index;
        if self.profile.as_ref() != Some(profile) {
            let ours = self.own_switch.as_ref() == Some(profile);
            self.own_switch = None;
            self.profile = Some(profile.clone());
            if !ours {
                self.pages = None;
                self.swipe.reset(index as f32);
            }
        }
        if self.swipe.idle() && (self.swipe.last_position() - index as f32).abs() > REST {
            self.swipe.place(index as f32);
        }
        self.position(now)
    }

    pub fn position(&mut self, now: Instant) -> f32 {
        self.swipe.position(now)
    }

    pub fn moving(&self) -> bool {
        self.swipe.moving()
    }

    pub fn tracking(&self) -> bool {
        self.swipe.decided()
    }

    pub fn engaged(&self) -> bool {
        self.swipe.engaged()
    }

    pub fn animating(&self) -> bool {
        self.swipe.animating()
    }

    pub fn motion_mark(&self) -> (bool, bool, u32, Option<u32>) {
        (
            self.moving(),
            self.engaged(),
            self.swipe.last_position().to_bits(),
            self.swipe.settling_to().map(f32::to_bits),
        )
    }

    pub fn swallows_momentum(&self) -> bool {
        self.swipe.swallows_momentum()
    }

    pub fn momentum_ended(&mut self) {
        self.swipe.momentum_ended();
    }

    pub fn release(&mut self, now: Instant) -> bool {
        if !self.engaged() {
            return false;
        }
        self.pages = None;
        self.swipe.abandon(self.index as f32, now);
        true
    }

    pub fn follow(&mut self, profile: &ProfileId, index: usize, now: Instant, animate: bool) {
        let aimed = self.own_switch.as_ref().or(self.profile.as_ref());
        if aimed.is_none_or(|aimed| aimed == profile) {
            return;
        }
        if animate {
            ardia_telemetry::counts::count("profile_pager_follow_slides");
        }
        self.page_to(profile, index, now, animate);
    }

    pub fn page_to(&mut self, profile: &ProfileId, index: usize, now: Instant, animate: bool) {
        self.position(now);
        self.swipe.drop_gesture();
        self.pages = None;
        self.own_switch = Some(profile.clone());
        if animate {
            let velocity = self.swipe.settle_velocity(now);
            self.swipe.settle_to(index as f32, velocity, now);
        } else {
            self.swipe.place(index as f32);
        }
    }

    pub fn swipe(
        &mut self,
        phase: Phase,
        dx: f32,
        dy: f32,
        width: f32,
        pages: usize,
        now: Instant,
    ) -> SwipeOutcome {
        self.swipe_at(phase, dx, dy, width, pages, now, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn swipe_at(
        &mut self,
        phase: Phase,
        dx: f32,
        dy: f32,
        width: f32,
        pages: usize,
        now: Instant,
        event_time: Option<Duration>,
    ) -> SwipeOutcome {
        let none = SwipeOutcome::default();
        if width <= 0.0 || pages < 2 {
            self.pages = None;
            self.swipe
                .reset(self.index.min(pages.saturating_sub(1)) as f32);
            return none;
        }
        let rest = self.index.min(pages - 1) as f32;
        match phase {
            Phase::Prepare => {
                self.swipe.prepare(now);
                none
            }
            Phase::Started => {
                let position = self.position(now);
                let home = self.index.min(pages - 1);
                let (lo, hi) = drag_bounds(home, position, pages);
                self.swipe.begin(lo as f32, hi as f32, now, event_time);
                self.pages = Some(Pages { home });
                self.track(dx, dy, width, now, event_time)
            }
            Phase::Moved => self.track(dx, dy, width, now, event_time),
            Phase::Ended | Phase::Cancelled => {
                let Some(release) = self.swipe.end(dx, dy, width, rest, now) else {
                    return none;
                };
                let home = self.pages.take().map_or(self.index, |pages| pages.home);
                let target =
                    landing::target(phase, release.position, release.velocity, home, pages);
                self.swipe.land(target as f32, release, width, now);
                SwipeOutcome {
                    target: Some(target),
                }
            }
        }
    }

    fn track(
        &mut self,
        dx: f32,
        dy: f32,
        width: f32,
        now: Instant,
        event_time: Option<Duration>,
    ) -> SwipeOutcome {
        let none = SwipeOutcome::default();
        match self.swipe.step(dx, dy, width, now, event_time) {
            Track::Waiting => none,
            Track::Rejected => {
                self.pages = None;
                self.swipe.abandon(self.index as f32, now);
                none
            }
            Track::Moved(_) => none,
        }
    }

    pub fn note_switch(&mut self, profile: &ProfileId) {
        self.own_switch = Some(profile.clone());
    }

    pub fn wheel(
        &mut self,
        dx: f32,
        dy: f32,
        lines: bool,
        now: Instant,
        accept: impl FnOnce(i32) -> bool,
    ) -> Option<i32> {
        self.wheel
            .read_axis(dx, dy, lines, WHEEL_THRESHOLD, now, accept)
    }
}

crate::window::forget::window_state! {
    static PAGERS: HashMap<String, Pager>;
}

pub fn gesture_phase(event: &gpui::ScrollEvent, window: &str) -> Option<Phase> {
    use gpui::{ScrollDelta, ScrollPhase, TouchPhase};
    match event.gesture_phase {
        ScrollPhase::MayBegin => Some(Phase::Prepare),
        ScrollPhase::Began => Some(Phase::Started),
        ScrollPhase::Changed | ScrollPhase::Stationary => Some(Phase::Moved),
        ScrollPhase::Ended => Some(Phase::Ended),
        ScrollPhase::Cancelled => Some(Phase::Cancelled),
        ScrollPhase::None => match (event.delta, event.touch_phase) {
            (ScrollDelta::Pixels(_), TouchPhase::Started) => Some(Phase::Started),
            (ScrollDelta::Pixels(_), TouchPhase::Ended) => Some(Phase::Ended),
            (ScrollDelta::Pixels(_), TouchPhase::Cancelled) => Some(Phase::Cancelled),
            (ScrollDelta::Pixels(_), TouchPhase::Moved)
                if with_pager(window, |pager| pager.tracking()) =>
            {
                Some(Phase::Moved)
            }
            _ => None,
        },
    }
}

pub fn with_pager<R>(window: &str, f: impl FnOnce(&mut Pager) -> R) -> R {
    PAGERS.with(|pagers| {
        let mut pagers = pagers.borrow_mut();
        f(pagers.entry(window.to_owned()).or_default())
    })
}

pub fn tint_between(order: &[ProfileId], position: f32) -> Option<(ProfileId, ProfileId, f32)> {
    let last = order.len().checked_sub(1)?;
    let at = position.clamp(0.0, last as f32);
    let below = at.floor();
    let fraction = at - below;
    let lower = below as usize;
    let page = |index: usize| order.get(index.min(last)).cloned();
    if fraction < REST {
        let only = page(lower)?;
        Some((only.clone(), only, 0.0))
    } else if fraction > 1.0 - REST {
        let only = page(lower + 1)?;
        Some((only.clone(), only, 0.0))
    } else {
        Some((page(lower)?, page(lower + 1)?, fraction))
    }
}

pub fn paging(window: &str) -> bool {
    PAGERS.with(|pagers| pagers.borrow().get(window).is_some_and(Pager::moving))
}

pub fn settling(window: &str) -> bool {
    PAGERS.with(|pagers| pagers.borrow().get(window).is_some_and(Pager::animating))
}

pub fn active(window: &str) -> bool {
    PAGERS.with(|pagers| {
        pagers
            .borrow()
            .get(window)
            .is_some_and(|pager| pager.moving() || pager.engaged())
    })
}

pub fn pager_position(window: &str, now: Instant) -> Option<f32> {
    PAGERS.with(|pagers| {
        pagers
            .borrow_mut()
            .get_mut(window)
            .filter(|pager| pager.moving())
            .map(|pager| pager.position(now))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_switch_back_before_the_next_render_settles_on_the_page_it_came_from() {
        let (first, second) = (ProfileId::new("a"), ProfileId::new("b"));
        let start = Instant::now();
        let mut pager = Pager::default();
        pager.sync(&first, Some(0), start);
        pager.follow(&second, 1, start, true);
        pager.follow(&first, 0, start, true);
        let late = start + Duration::from_secs(1);
        assert_eq!(pager.position(late), 0.0);
        assert_eq!(pager.sync(&first, Some(0), late), 0.0);
    }

    #[test]
    fn the_backdrop_blends_the_two_pages_either_side_of_the_pager() {
        let order: Vec<ProfileId> = ["a", "b", "c"].into_iter().map(ProfileId::new).collect();
        let (a, b, c) = (order[0].clone(), order[1].clone(), order[2].clone());
        assert_eq!(tint_between(&order, 1.0), Some((b.clone(), b.clone(), 0.0)));
        assert_eq!(
            tint_between(&order, 1.25),
            Some((b.clone(), c.clone(), 0.25))
        );
        assert_eq!(tint_between(&order, 0.5), Some((a.clone(), b.clone(), 0.5)));
        assert_eq!(
            tint_between(&order, -0.2),
            Some((a.clone(), a.clone(), 0.0))
        );
        assert_eq!(tint_between(&order, 2.3), Some((c.clone(), c, 0.0)));
        assert_eq!(
            tint_between(&order, 0.2),
            Some((a, b, 0.2)),
            "a jump across a page starts from the page it left, not from the target's neighbour"
        );
        assert_eq!(tint_between(&[], 0.5), None);
    }

    #[test]
    fn the_rubber_band_follows_dias_curve() {
        assert_eq!(rubber_band(0.0), 0.0);
        let at = rubber_band(255.0);
        assert!((at - 255.0 * (1.0 - 1.0 / 1.15)).abs() < 1e-3);
        assert!(rubber_band(10_000.0) < 255.0);
        assert_eq!(banded(-0.0, 100.0), 0.0);
        assert!(banded(150.0, 100.0) < 150.0);
    }

    #[test]
    fn a_fast_release_goes_to_the_next_page_and_a_slow_one_to_the_nearest() {
        assert_eq!(release_target(1.2, 6.0, 1, 4), 2);
        assert_eq!(release_target(1.8, -6.0, 1, 4), 1);
        assert_eq!(release_target(1.4, 1.0, 1, 4), 1);
        assert_eq!(release_target(1.6, 1.0, 1, 4), 2);
    }

    #[test]
    fn a_release_moves_at_most_one_page_from_where_it_began() {
        assert_eq!(release_target(2.7, 100.0, 1, 4), 2);
        assert_eq!(release_target(-0.4, -100.0, 0, 4), 0);
        assert_eq!(release_target(3.3, 100.0, 3, 4), 3);
    }

    #[test]
    fn a_release_after_profiles_were_deleted_mid_swipe_lands_on_the_last_page() {
        assert_eq!(release_target(4.6, 100.0, 5, 2), 1);
        assert_eq!(release_target(0.2, -100.0, 7, 3), 1);
        assert_eq!(release_target(0.0, 0.0, 3, 1), 0);
    }

    #[test]
    fn the_settle_is_critically_damped_and_done_in_a_quarter_second() {
        let (start, _) = critically_damped(0.0, 1.0, 0.0, 0.0);
        assert_eq!(start, 0.0);
        let mut last = 0.0;
        for step in 1..=25 {
            let (x, _) = critically_damped(0.0, 1.0, 0.0, step as f32 * 0.01);
            assert!(x >= last && x <= 1.0 + 1e-6);
            last = x;
        }
        assert!(1.0 - critically_damped(0.0, 1.0, 0.0, 0.25).0 < 0.02);
        assert!(1.0 - critically_damped(0.0, 1.0, 0.0, 0.4).0 < 0.001);
    }

    #[test]
    fn a_profile_slide_finishes_redrawing_within_a_quarter_second() {
        let start = crate::sidebar::motion_clock::now();
        let mut pager = Pager::default();
        pager.sync(&ProfileId::new("a"), Some(0), start);
        pager.page_to(&ProfileId::new("b"), 1, start, true);
        let halfway = pager.position(start + Duration::from_millis(100));
        assert!((0.9..1.0).contains(&halfway), "{halfway}");
        assert_eq!(pager.position(start + Duration::from_millis(250)), 1.0);
        assert!(!pager.moving());
    }

    #[test]
    fn fast_profile_flicks_stop_at_the_target_without_reversing() {
        let start = crate::sidebar::motion_clock::now();
        let ms = Duration::from_millis;
        for direction in [-1.0, 1.0] {
            let mut pager = Pager::default();
            pager.sync(&ProfileId::new("a"), Some(1), start);
            pager.swipe(Phase::Started, -320.0 * direction, 0.0, 200.0, 3, start);
            pager.swipe(
                Phase::Moved,
                -76.0 * direction,
                0.0,
                200.0,
                3,
                start + ms(8),
            );
            let lift = start + ms(9);
            let target = 1.0 + direction;
            let outcome = pager.swipe(Phase::Ended, 0.0, 0.0, 200.0, 3, lift);
            assert_eq!(outcome.target, Some(target as usize));
            let mut previous = pager.position(lift);
            for tick in 1..=30 {
                let position = pager.position(lift + ms(tick * 8));
                assert!((position - previous) * direction >= 0.0);
                assert!((target - position) * direction >= 0.0, "{position}");
                previous = position;
            }
            assert!(!pager.moving());
        }
    }

    #[test]
    fn a_still_swipe_tick_leaves_the_motion_mark_alone_and_a_move_changes_it() {
        let now = crate::sidebar::motion_clock::now();
        let mut pager = Pager::default();
        pager.sync(&ProfileId::new("a"), Some(1), now);
        pager.swipe(Phase::Started, 0.0, 0.0, 200.0, 3, now);
        pager.swipe(Phase::Moved, -40.0, 0.0, 200.0, 3, now);
        assert!(pager.moving());
        let tracked = pager.motion_mark();
        pager.swipe(Phase::Moved, 0.0, 0.0, 200.0, 3, now);
        assert_eq!(pager.motion_mark(), tracked);
        pager.swipe(Phase::Moved, -20.0, 0.0, 200.0, 3, now);
        assert_ne!(pager.motion_mark(), tracked);
        let moved = pager.motion_mark();
        pager.swipe(Phase::Ended, 0.0, 0.0, 200.0, 3, now);
        assert_ne!(pager.motion_mark(), moved);
    }

    #[test]
    fn tracking_moves_at_half_the_scroll_distance() {
        let now = crate::sidebar::motion_clock::now();
        let mut pager = Pager::default();
        let profile = ProfileId::new("a");
        pager.sync(&profile, Some(1), now);
        pager.swipe(Phase::Started, 0.0, 0.0, 200.0, 3, now);
        pager.swipe(Phase::Moved, -40.0, 0.0, 200.0, 3, now);
        assert!((pager.position(now) - 1.1).abs() < 1e-5);
        let outcome = pager.swipe(
            Phase::Ended,
            0.0,
            0.0,
            200.0,
            3,
            now + Duration::from_millis(16),
        );
        assert_eq!(outcome.target, Some(1));
        assert!(pager.moving());
        assert!(pager.swallows_momentum());
    }

    #[test]
    fn the_start_waits_for_a_dominant_horizontal_motion() {
        assert_eq!(start_gate(0.0, 0.0), Gate::Wait);
        assert_eq!(start_gate(3.0, 5.0), Gate::Wait);
        assert_eq!(start_gate(6.0, 3.0), Gate::Track);
        assert_eq!(start_gate(2.0, 12.0), Gate::Reject);
        assert_eq!(start_gate(7.0, 12.0), Gate::Wait);
    }

    #[test]
    fn release_velocity_reads_the_event_timestamps_not_the_handling_time() {
        let now = crate::sidebar::motion_clock::now();
        let ms = Duration::from_millis;
        let mut pager = Pager::default();
        pager.sync(&ProfileId::new("a"), Some(1), now);
        pager.swipe_at(Phase::Started, 0.0, 0.0, 200.0, 3, now, Some(ms(1000)));
        pager.swipe_at(Phase::Moved, -10.0, 0.0, 200.0, 3, now, Some(ms(1008)));
        pager.swipe_at(Phase::Moved, -10.0, 0.0, 200.0, 3, now, Some(ms(1016)));
        pager.swipe_at(Phase::Moved, -10.0, 0.0, 200.0, 3, now, None);
        pager.swipe_at(Phase::Moved, -10.0, 0.0, 200.0, 3, now, Some(ms(1032)));
        let velocity = pager.swipe.tracked_velocity();
        assert!((velocity - 30.0 * 0.5 / 0.024).abs() < 1e-2);
        assert_eq!(sample_velocity(&[(ms(5), 0.0), (ms(5), 40.0)]), 0.0);
        assert_eq!(sample_velocity(&[(ms(5), 40.0)]), 0.0);
        assert!((sample_velocity(&[(ms(0), 0.0), (ms(2), 10.0)]) - 5000.0).abs() < 1e-2);
    }

    #[test]
    fn vertical_gestures_never_page() {
        let now = crate::sidebar::motion_clock::now();
        let mut pager = Pager::default();
        pager.sync(&ProfileId::new("a"), Some(0), now);
        pager.swipe(Phase::Started, 0.0, 0.0, 200.0, 3, now);
        pager.swipe(Phase::Moved, -2.0, -30.0, 200.0, 3, now);
        pager.swipe(Phase::Moved, -80.0, 0.0, 200.0, 3, now);
        assert_eq!(pager.position(now), 0.0);
        assert_eq!(
            pager.swipe(Phase::Ended, 0.0, 0.0, 200.0, 3, now).target,
            None
        );
    }

    #[test]
    fn a_slight_vertical_start_still_pages_once_horizontal_wins() {
        let now = crate::sidebar::motion_clock::now();
        let mut pager = Pager::default();
        pager.sync(&ProfileId::new("a"), Some(0), now);
        pager.swipe(Phase::Started, 0.0, 0.0, 200.0, 3, now);
        pager.swipe(Phase::Moved, -1.0, -2.0, 200.0, 3, now);
        assert!(!pager.tracking());
        pager.swipe(Phase::Moved, -40.0, 0.0, 200.0, 3, now);
        assert!(pager.tracking());
        assert!((pager.position(now) - 41.0 * 0.5 / 200.0).abs() < 1e-5);
    }

    #[test]
    fn dragging_stops_one_page_away_with_a_rubber_band() {
        let now = crate::sidebar::motion_clock::now();
        let mut pager = Pager::default();
        pager.sync(&ProfileId::new("a"), Some(0), now);
        pager.swipe(Phase::Started, 0.0, 0.0, 200.0, 4, now);
        for _ in 0..20 {
            assert_eq!(
                pager.swipe(Phase::Moved, -100.0, 0.0, 200.0, 4, now),
                SwipeOutcome::default()
            );
        }
        let position = pager.position(now);
        assert!(position > 1.0 && position < 2.0);
    }

    #[test]
    fn a_finger_down_holds_a_settling_page_and_lifting_resettles_it() {
        let now = crate::sidebar::motion_clock::now();
        let mut pager = Pager::default();
        pager.sync(&ProfileId::new("a"), Some(0), now);
        pager.page_to(&ProfileId::new("b"), 1, now, true);
        pager.sync(&ProfileId::new("b"), Some(1), now);
        let later = now + Duration::from_millis(40);
        pager.swipe(Phase::Prepare, 0.0, 0.0, 200.0, 3, later);
        pager.sync(&ProfileId::new("b"), Some(1), later);
        let held = pager.position(later);
        assert!(held < 1.0);
        assert_eq!(pager.position(later + Duration::from_millis(100)), held);
        pager.swipe(Phase::Ended, 0.0, 0.0, 200.0, 3, later);
        assert_eq!(pager.position(later + Duration::from_millis(600)), 1.0);
    }

    #[test]
    fn a_switch_while_a_finger_rests_slides_to_its_page_and_stops_paging() {
        let (a, b) = (ProfileId::new("a"), ProfileId::new("b"));
        let now = crate::sidebar::motion_clock::now();
        let mut pager = Pager::default();
        pager.sync(&a, Some(0), now);
        pager.page_to(&b, 1, now, true);
        pager.sync(&b, Some(1), now);
        let rested = now + Duration::from_millis(40);
        pager.swipe(Phase::Prepare, 0.0, 0.0, 200.0, 3, rested);
        pager.follow(&a, 0, rested, true);
        let later = rested + Duration::from_secs(1);
        assert_eq!(pager.sync(&a, Some(0), later), 0.0);
        assert!(!pager.moving());
        assert!(!pager.engaged());
    }

    #[test]
    fn rapid_follow_and_reversal_always_settle_on_the_latest_profile() {
        let profiles = [
            ProfileId::new("a"),
            ProfileId::new("b"),
            ProfileId::new("c"),
        ];
        let start = crate::sidebar::motion_clock::now();
        for mut code in 0..6usize.pow(4) {
            let mut pager = Pager::default();
            let mut current = 0;
            pager.sync(&profiles[current], Some(current), start);
            for step in 0..4 {
                let now = start + Duration::from_millis(24 * step);
                let event = code % 6;
                code /= 6;
                let next = (current + 1 + event % 2) % 3;
                let from = pager.position(now);
                if event >= 2 {
                    pager.swipe(Phase::Prepare, 0.0, 0.0, 200.0, 3, now);
                }
                let animate = event < 4;
                pager.follow(&profiles[next], next, now, animate);
                pager.sync(&profiles[next], Some(next), now);
                assert!(!pager.engaged());
                let to = next as f32;
                let mut previous = from;
                for ms in [0, 8, 16, 24] {
                    let position = pager.position(now + Duration::from_millis(ms));
                    assert!((position - previous) * (to - from) >= -1e-6);
                    assert!((to - position) * (to - from) >= -1e-6);
                    previous = position;
                }
                current = next;
            }
            assert_eq!(
                pager.position(start + Duration::from_secs(1)),
                current as f32
            );
            assert!(!pager.animating() && !pager.engaged());
        }
    }

    #[test]
    fn losing_the_last_neighbour_or_width_releases_a_swipe() {
        for (width, count) in [(0.0, 3), (200.0, 1), (200.0, 0)] {
            let now = crate::sidebar::motion_clock::now();
            let mut pager = Pager::default();
            pager.sync(&ProfileId::new("b"), Some(1), now);
            pager.swipe(Phase::Started, 70.0, 0.0, 200.0, 3, now);
            assert!(pager.engaged());
            pager.swipe(Phase::Ended, 0.0, 0.0, width, count, now);
            assert!(!pager.engaged() && !pager.animating());
        }
    }

    #[test]
    fn a_profile_switched_elsewhere_lets_go_of_a_resting_finger() {
        let (a, b, c) = (
            ProfileId::new("a"),
            ProfileId::new("b"),
            ProfileId::new("c"),
        );
        let now = crate::sidebar::motion_clock::now();
        let mut pager = Pager::default();
        pager.sync(&a, Some(0), now);
        pager.page_to(&b, 1, now, true);
        pager.sync(&b, Some(1), now);
        let rested = now + Duration::from_millis(40);
        pager.swipe(Phase::Prepare, 0.0, 0.0, 200.0, 3, rested);
        assert_eq!(pager.sync(&c, Some(2), rested), 2.0);
        assert!(!pager.moving());
        assert!(!pager.engaged());
        pager.swipe(Phase::Prepare, 0.0, 0.0, 200.0, 3, rested);
        assert_eq!(pager.sync(&c, None, rested), 0.0);
        assert!(!pager.engaged());
    }

    #[test]
    fn a_release_settles_a_swipe_whose_lift_never_arrived_back_on_its_page() {
        let a = ProfileId::new("a");
        let now = crate::sidebar::motion_clock::now();
        let mut pager = Pager::default();
        pager.sync(&a, Some(1), now);
        assert!(!pager.release(now));
        pager.swipe(Phase::Started, 0.0, 0.0, 200.0, 3, now);
        pager.swipe(Phase::Moved, 60.0, 0.0, 200.0, 3, now);
        let stuck = pager.sync(&a, Some(1), now + Duration::from_secs(5));
        assert!((stuck - 1.0).abs() > 0.05, "{stuck}");
        let pressed = now + Duration::from_secs(5);
        assert!(pager.release(pressed));
        assert!(!pager.engaged());
        assert!(pager.animating());
        assert_eq!(
            pager.sync(&a, Some(1), pressed + Duration::from_secs(1)),
            1.0
        );
        assert!(!pager.moving());
        assert_eq!(
            pager
                .swipe(Phase::Moved, 60.0, 0.0, 200.0, 3, pressed)
                .target,
            None
        );
        assert_eq!(pager.position(pressed + Duration::from_secs(2)), 1.0);
    }

    #[test]
    fn momentum_after_the_lift_is_ignored() {
        let now = crate::sidebar::motion_clock::now();
        let mut pager = Pager::default();
        pager.sync(&ProfileId::new("a"), Some(0), now);
        pager.swipe(Phase::Started, 0.0, 0.0, 200.0, 3, now);
        pager.swipe(Phase::Ended, 0.0, 0.0, 200.0, 3, now);
        assert_eq!(
            pager.swipe(Phase::Moved, -80.0, 0.0, 200.0, 3, now).target,
            None
        );
        assert_eq!(pager.position(now), 0.0);
    }

    #[test]
    fn a_gesture_that_ends_outside_the_sidebar_still_settles_on_a_page() {
        let now = crate::sidebar::motion_clock::now();
        let mut pager = Pager::default();
        let a = ProfileId::new("a");
        pager.sync(&a, Some(1), now);
        pager.swipe(Phase::Started, 0.0, 0.0, 200.0, 3, now);
        pager.swipe(Phase::Moved, 60.0, 0.0, 200.0, 3, now);
        assert!(pager.engaged());
        let stuck = pager.sync(&a, Some(1), now + Duration::from_secs(2));
        assert!((stuck - 1.0).abs() > 0.05, "{stuck}");
        let phase =
            stray_phase(gpui::ScrollPhase::Ended, gpui::TouchPhase::Moved).expect("an end phase");
        let at = now + Duration::from_secs(2);
        let outcome = pager.swipe(phase, 0.0, 0.0, 200.0, 3, at);
        assert_eq!(outcome.target, Some(1));
        assert!(!pager.engaged());
        let settled = pager.sync(&a, Some(1), at + Duration::from_millis(800));
        assert_eq!(settled, 1.0);
        assert!(!pager.moving());
    }

    #[test]
    fn a_new_gesture_elsewhere_releases_a_held_page() {
        let now = crate::sidebar::motion_clock::now();
        let mut pager = Pager::default();
        let a = ProfileId::new("a");
        let b = ProfileId::new("b");
        pager.sync(&a, Some(0), now);
        pager.page_to(&b, 1, now, true);
        pager.sync(&b, Some(1), now);
        let later = now + Duration::from_millis(40);
        pager.swipe(Phase::Prepare, 0.0, 0.0, 200.0, 3, later);
        assert!(pager.engaged());
        let phase =
            stray_phase(gpui::ScrollPhase::Began, gpui::TouchPhase::Started).expect("a release");
        pager.swipe(phase, 0.0, 0.0, 200.0, 3, later);
        assert!(!pager.engaged());
        assert_eq!(
            pager.sync(&b, Some(1), later + Duration::from_millis(800)),
            1.0
        );
        assert_eq!(
            stray_phase(gpui::ScrollPhase::None, gpui::TouchPhase::Moved),
            None
        );
    }

    #[test]
    fn a_wheel_burst_pages_once_then_cools_down() {
        let now = crate::sidebar::motion_clock::now();
        let mut pager = cooled_pager();
        assert_eq!(pager.wheel(-0.6, 0.0, false, now, any), None);
        assert_eq!(
            pager.wheel(-0.6, 0.0, false, now + Duration::from_millis(20), any),
            Some(1)
        );
        assert_eq!(
            pager.wheel(-5.0, 0.0, false, now + Duration::from_millis(100), any),
            None
        );
        assert_eq!(
            pager.wheel(3.0, 0.0, false, now + Duration::from_millis(400), any),
            Some(-1)
        );
    }

    #[test]
    fn a_line_notch_uses_its_direction_after_uncommitted_pixel_input() {
        let now = crate::sidebar::motion_clock::now();
        let mut pager = cooled_pager();
        assert_eq!(pager.wheel(0.5, 0.0, false, now, any), None);
        assert_eq!(
            pager.wheel(-0.1, 0.0, true, now + Duration::from_millis(20), any),
            Some(1)
        );
        assert_eq!(
            pager.wheel(-0.6, 0.0, false, now + Duration::from_millis(30), any),
            None
        );
    }

    #[test]
    fn every_notch_of_a_slow_horizontal_wheel_pages() {
        let now = crate::sidebar::motion_clock::now();
        let mut pager = Pager::default();
        for (i, step) in [1, 1, -1].into_iter().enumerate() {
            let at = now + Duration::from_millis(600 * i as u64);
            assert_eq!(
                pager.wheel(-step as f32, 0.0, true, at, any),
                Some(step),
                "notch {i}, 600 ms after the last, pages on its own"
            );
        }
        let fast = now + Duration::from_secs(5);
        assert_eq!(pager.wheel(-1.0, 0.0, true, fast, any), Some(1));
        for ms in [16, 32, 48, 64] {
            assert_eq!(
                pager.wheel(-1.0, 0.0, true, fast + Duration::from_millis(ms), any),
                None,
                "a fast spin pages once, then cools down"
            );
        }
    }

    struct Stream {
        span: Duration,
        every: Duration,
        delta: (f32, f32),
        lines: bool,
        accept: fn(i32) -> bool,
    }

    fn stream(span_ms: u64, every_ms: u64, dx: f32, lines: bool) -> Stream {
        Stream {
            span: Duration::from_millis(span_ms),
            every: Duration::from_millis(every_ms),
            delta: (dx, 0.0),
            lines,
            accept: any,
        }
    }

    fn unphased_swipe(pager: &mut Pager, from: Instant, stream: Stream) -> Vec<i32> {
        let mut pages = Vec::new();
        let mut at = Duration::ZERO;
        let (dx, dy) = stream.delta;
        while at <= stream.span {
            pages.extend(pager.wheel(dx, dy, stream.lines, from + at, stream.accept));
            at += stream.every;
        }
        pages
    }

    fn any(_: i32) -> bool {
        true
    }

    fn first_of_three(step: i32) -> bool {
        (0..3).contains(&step)
    }

    fn linux_pager() -> Pager {
        Pager {
            wheel: WheelBurst::held_until_quiet(WHEEL_QUIET),
            ..Pager::default()
        }
    }

    fn cooled_pager() -> Pager {
        Pager {
            wheel: WheelBurst::default(),
            ..Pager::default()
        }
    }

    #[test]
    fn one_unphased_x11_touchpad_swipe_pages_at_most_one_profile() {
        let now = crate::sidebar::motion_clock::now();
        let mut held = linux_pager();
        assert_eq!(
            unphased_swipe(&mut held, now, stream(1200, 8, -0.15, true)),
            vec![1],
            "an X11 smooth-scroll swipe arrives as phaseless Lines events and must page once"
        );
        let mut cooled = cooled_pager();
        assert!(
            unphased_swipe(&mut cooled, now, stream(1200, 8, -0.15, true)).len() > 3,
            "a cooldown alone re-arms mid-swipe and blows through every profile"
        );
    }

    #[test]
    fn one_unphased_wayland_touchpad_swipe_pages_at_most_one_profile() {
        let now = crate::sidebar::motion_clock::now();
        let mut pager = linux_pager();
        assert_eq!(
            unphased_swipe(&mut pager, now, stream(900, 10, 6.0, false)),
            vec![-1],
            "a Wayland finger swipe arrives as phaseless Pixels events and must page once"
        );
    }

    #[test]
    fn lifting_between_linux_swipes_pages_once_per_swipe() {
        let now = crate::sidebar::motion_clock::now();
        let ms = Duration::from_millis;
        let mut pager = linux_pager();
        let first = unphased_swipe(&mut pager, now, stream(600, 8, -6.0, false));
        let lift = now + ms(600) + WHEEL_QUIET + ms(40);
        let second = unphased_swipe(&mut pager, lift, stream(600, 8, -6.0, false));
        let back = lift + ms(600) + WHEEL_QUIET + ms(40);
        let third = unphased_swipe(&mut pager, back, stream(600, 8, 6.0, false));
        assert_eq!((first, second, third), (vec![1], vec![1], vec![-1]));
    }

    #[test]
    fn a_pause_inside_the_quiet_window_stays_one_linux_swipe() {
        let now = crate::sidebar::motion_clock::now();
        let ms = Duration::from_millis;
        let mut pager = linux_pager();
        let first = unphased_swipe(&mut pager, now, stream(300, 8, -0.2, true));
        let resume = now + ms(296) + WHEEL_QUIET;
        let rest = unphased_swipe(&mut pager, resume, stream(500, 8, -0.2, true));
        assert_eq!((first, rest), (vec![1], vec![]));
    }

    #[test]
    fn a_refused_step_past_the_first_profile_leaves_the_reversal_free() {
        let now = crate::sidebar::motion_clock::now();
        let ms = Duration::from_millis;
        let mut pager = linux_pager();
        let outward = Stream {
            accept: first_of_three,
            ..stream(400, 8, 6.0, false)
        };
        assert_eq!(unphased_swipe(&mut pager, now, outward), Vec::<i32>::new());
        let inward = Stream {
            accept: first_of_three,
            ..stream(400, 8, -6.0, false)
        };
        assert_eq!(
            unphased_swipe(&mut pager, now + ms(408), inward),
            vec![1],
            "an outward step with no profile to land on must not hold the inward reversal"
        );
    }

    #[test]
    fn a_cross_axis_stretch_inside_one_linux_swipe_keeps_the_hold() {
        let now = crate::sidebar::motion_clock::now();
        let ms = Duration::from_millis;
        let mut pager = linux_pager();
        let across = unphased_swipe(&mut pager, now, stream(200, 8, -6.0, false));
        let down = Stream {
            delta: (0.5, -8.0),
            ..stream(300, 8, 0.0, false)
        };
        let vertical = unphased_swipe(&mut pager, now + ms(208), down);
        let back_across = unphased_swipe(&mut pager, now + ms(516), stream(300, 8, -6.0, false));
        assert_eq!((across, vertical, back_across), (vec![1], vec![], vec![]));
    }

    #[test]
    fn only_linux_holds_the_wheel_until_quiet() {
        use ardia_state::platform::Platform;
        assert_eq!(
            profile_wheel_on(Platform::Linux),
            WheelBurst::held_until_quiet(WHEEL_QUIET)
        );
        assert_eq!(profile_wheel_on(Platform::Mac), WheelBurst::default());
        assert_eq!(profile_wheel_on(Platform::Windows), WheelBurst::default());
        assert_eq!(
            Pager::default().wheel,
            profile_wheel_on(Platform::current())
        );
    }

    #[test]
    fn vertical_wayland_scroll_with_horizontal_drift_never_switches_profiles() {
        let now = crate::sidebar::motion_clock::now();
        let ms = Duration::from_millis;
        let mut pager = linux_pager();
        let mut pages = Vec::new();
        for i in 0..12 {
            pages.extend(pager.wheel(1.5, -14.0, false, now + ms(8 * i), any));
        }
        for i in 12..18 {
            pages.extend(pager.wheel(2.5, -0.8, false, now + ms(8 * i), any));
        }
        assert_eq!(pages, Vec::<i32>::new());
    }

    #[test]
    fn repeated_up_and_down_vertical_wayland_scrolls_keep_the_axis_lock() {
        let now = crate::sidebar::motion_clock::now();
        let ms = Duration::from_millis;
        let mut pager = linux_pager();
        let mut pages = Vec::new();
        let frames = [
            (1.0, -5.0),
            (1.0, 5.0),
            (1.0, -5.0),
            (1.0, 5.0),
            (2.0, -12.0),
            (-2.0, 12.0),
            (6.0, -0.5),
            (6.0, -0.5),
            (6.0, -0.5),
            (6.0, -0.5),
            (6.0, -0.5),
        ];
        for (i, (dx, dy)) in frames.into_iter().enumerate() {
            pages.extend(pager.wheel(dx, dy, false, now + ms(8 * i as u64), any));
        }
        assert_eq!(pages, Vec::<i32>::new());
    }

    #[test]
    fn diagonal_wayland_scroll_never_switches_profiles() {
        let now = crate::sidebar::motion_clock::now();
        let mut steep = linux_pager();
        let steep_stream = Stream {
            delta: (9.0, -10.0),
            ..stream(200, 8, 0.0, false)
        };
        assert_eq!(
            unphased_swipe(&mut steep, now, steep_stream),
            Vec::<i32>::new()
        );
        let mut shallow = linux_pager();
        let shallow_stream = Stream {
            delta: (10.0, -9.0),
            ..stream(200, 8, 0.0, false)
        };
        assert_eq!(
            unphased_swipe(&mut shallow, now, shallow_stream),
            Vec::<i32>::new()
        );
    }

    #[test]
    fn tiny_horizontal_finger_placement_jitter_never_switches_profiles() {
        let now = crate::sidebar::motion_clock::now();
        let ms = Duration::from_millis;
        let mut pager = linux_pager();
        let mut pages = Vec::new();
        for i in 0..3 {
            pages.extend(pager.wheel(2.0, 0.0, false, now + ms(8 * i), any));
        }
        assert_eq!(pages, Vec::<i32>::new());
    }

    #[test]
    fn intentional_horizontal_wayland_swipe_with_initial_vertical_jitter_switches_once() {
        let now = crate::sidebar::motion_clock::now();
        let ms = Duration::from_millis;
        let mut pager = linux_pager();
        let mut pages = Vec::new();
        pages.extend(pager.wheel(-1.0, -0.8, false, now, any));
        for i in 1..=10 {
            pages.extend(pager.wheel(-8.0, -0.5, false, now + ms(8 * i), any));
        }
        assert_eq!(pages, vec![1]);
    }

    #[test]
    fn lifting_after_vertical_wayland_scroll_allows_a_fresh_horizontal_swipe() {
        let now = crate::sidebar::motion_clock::now();
        let ms = Duration::from_millis;
        let mut pager = linux_pager();
        let vertical = Stream {
            delta: (1.5, -14.0),
            ..stream(200, 8, 0.0, false)
        };
        assert_eq!(unphased_swipe(&mut pager, now, vertical), Vec::<i32>::new());
        let after_lift = now + ms(200) + WHEEL_QUIET + ms(40);
        let horizontal = Stream {
            delta: (-8.0, -0.5),
            ..stream(200, 8, 0.0, false)
        };
        assert_eq!(unphased_swipe(&mut pager, after_lift, horizontal), vec![1]);
    }

    #[test]
    fn vertical_x11_smooth_scroll_with_horizontal_drift_never_switches_profiles() {
        let now = crate::sidebar::motion_clock::now();
        let ms = Duration::from_millis;
        let mut pager = linux_pager();
        let mut pages = Vec::new();
        for i in 0..10 {
            pages.extend(pager.wheel(0.03, -0.15, true, now + ms(8 * i), any));
        }
        for i in 10..16 {
            pages.extend(pager.wheel(0.12, -0.02, true, now + ms(8 * i), any));
        }
        assert_eq!(pages, Vec::<i32>::new());
    }

    #[test]
    fn pure_horizontal_mouse_wheel_notch_pages_immediately_on_linux() {
        let now = crate::sidebar::motion_clock::now();
        let mut pager = linux_pager();
        assert_eq!(pager.wheel(-1.0, 0.0, true, now, any), Some(1));
        let later = now + WHEEL_COOLDOWN + Duration::from_millis(50);
        assert_eq!(pager.wheel(1.0, 0.0, true, later, any), Some(-1));
    }

    #[test]
    fn x11_split_axis_vertical_scroll_with_leading_horizontal_jitter_never_switches_profiles() {
        let now = crate::sidebar::motion_clock::now();
        let ms = Duration::from_millis;
        let mut pager = linux_pager();
        let mut pages = Vec::new();
        for i in 0..16 {
            let base = now + ms(16 * i);
            pages.extend(pager.wheel(0.03, 0.0, true, base, any));
            pages.extend(pager.wheel(0.0, -0.15, true, base + ms(8), any));
        }
        assert_eq!(pages, Vec::<i32>::new());
    }

    #[test]
    fn a_refused_edge_swipe_with_slight_vertical_drift_still_allows_reversal() {
        let now = crate::sidebar::motion_clock::now();
        let ms = Duration::from_millis;
        let mut pager = linux_pager();
        let outward = Stream {
            accept: first_of_three,
            ..stream(40, 8, 8.0, false)
        };
        assert_eq!(unphased_swipe(&mut pager, now, outward), Vec::<i32>::new());
        let mut pages = Vec::new();
        for i in 1..=45 {
            pages.extend(pager.wheel(-8.0, 1.0, false, now + ms(40 + 8 * i), first_of_three));
        }
        assert_eq!(pages, vec![1]);
    }

    #[test]
    fn an_outside_switch_jumps_and_our_own_switch_slides() {
        let now = crate::sidebar::motion_clock::now();
        let mut pager = Pager::default();
        let a = ProfileId::new("a");
        let b = ProfileId::new("b");
        let c = ProfileId::new("c");
        pager.sync(&a, Some(0), now);
        assert_eq!(pager.sync(&c, Some(2), now), 2.0);
        assert!(!pager.moving());
        pager.page_to(&b, 1, now, true);
        assert_eq!(pager.sync(&b, Some(1), now), 2.0);
        assert!(pager.moving());
        let later = now + Duration::from_millis(600);
        assert_eq!(pager.sync(&b, Some(1), later), 1.0);
        assert!(!pager.moving());
    }

    #[test]
    fn a_batch_release_then_catch_keeps_a_finite_position_between_pages() {
        let now = crate::sidebar::motion_clock::now();
        let mut pager = Pager::default();
        let a = ProfileId::new("a");
        let b = ProfileId::new("b");
        pager.sync(&a, Some(0), now);
        pager.swipe(Phase::Started, 0.0, 0.0, 233.0, 4, now);
        let mut at = now;
        for dx in [-80.0, -80.0, -60.0] {
            at += Duration::from_millis(8);
            pager.swipe(Phase::Moved, dx, 0.0, 233.0, 4, at);
        }
        let now = at + Duration::from_millis(8);
        let outcome = pager.swipe(Phase::Ended, 0.0, 0.0, 233.0, 4, now);
        assert_eq!(outcome.target, Some(1));
        pager.note_switch(&b);
        pager.swipe(Phase::Prepare, 0.0, 0.0, 233.0, 4, now);
        let held = pager.sync(&b, Some(1), now);
        assert!(held.is_finite() && held > 0.0 && held < 1.0, "{held}");
    }

    #[test]
    fn a_burst_of_events_arriving_together_does_not_fling_the_page() {
        let now = crate::sidebar::motion_clock::now();
        let mut pager = Pager::default();
        pager.sync(&ProfileId::new("a"), Some(0), now);
        let mut stamp = Duration::from_secs(10);
        pager.swipe_at(Phase::Started, 0.0, 0.0, 233.0, 4, now, Some(stamp));
        let mut at = now;
        for _ in 0..3 {
            at += Duration::from_micros(20);
            stamp += Duration::from_millis(16);
            pager.swipe_at(Phase::Moved, -70.0, 0.0, 233.0, 4, at, Some(stamp));
        }
        pager.swipe_at(Phase::Ended, 0.0, 0.0, 233.0, 4, at, Some(stamp));
        let later = at + Duration::from_millis(30);
        let position = pager.position(later);
        assert!((0.0..=1.2).contains(&position), "{position}");
    }
}
