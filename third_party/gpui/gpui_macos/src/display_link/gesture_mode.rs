const PHASE_BEGAN: u64 = 1;
const PHASE_STATIONARY: u64 = 2;
const PHASE_CHANGED: u64 = 4;
const PHASE_ENDED: u64 = 8;
const PHASE_CANCELLED: u64 = 16;
const MOVING: u64 = PHASE_BEGAN | PHASE_STATIONARY | PHASE_CHANGED;
const FINISHED: u64 = PHASE_ENDED | PHASE_CANCELLED;

use super::vsync_clock::VsyncClock;

const IDLE_TIMEOUT: f64 = 0.1;
const ENDING_GRACE: f64 = 0.05;
const REFRESH_SLACK: f64 = 0.001;
const MATERIAL_MEMORY: f64 = 1.0;

/// Where a trackpad gesture is, from an `NSEvent`'s `phase` and `momentumPhase`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GesturePhase {
    /// The fingers or the momentum that follows them are moving.
    Moving,
    /// The gesture, and any momentum after it, has ended.
    Finished,
    /// The event isn't part of a phased gesture, like a mouse wheel tick.
    Unphased,
}

impl GesturePhase {
    /// Classifies the raw `NSEventPhase` bits of an event.
    pub fn from_bits(phase: u64, momentum: u64) -> Self {
        if phase & MOVING != 0 || momentum & MOVING != 0 {
            GesturePhase::Moving
        } else if momentum & FINISHED != 0 || (phase & FINISHED != 0 && momentum == 0) {
            GesturePhase::Finished
        } else {
            GesturePhase::Unphased
        }
    }
}

/// A change to how the window presents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GestureTransition {
    /// Detach the display link and present with the Core Animation transaction.
    Enter,
    /// Present with the display link again.
    Exit,
    /// Keep presenting as before.
    Stay,
}

/// Decides when a window presents synchronously during a trackpad gesture.
///
/// A gesture that dirties the window enters gesture mode. While in it the
/// window draws right after the events that dirty it, at most once per
/// refresh, and keeps drawing on a timer while it stays dirty. It leaves a
/// short while after the gesture and its momentum end, or once events stop.
/// Once frames report when they reached the display, a frame presents only
/// if it reaches a later refresh than the last one. Times are host-time
/// seconds.
#[derive(Debug, Default)]
pub struct GesturePresenter {
    active: bool,
    last_event: f64,
    first_present: f64,
    last_present: Option<f64>,
    last_commit: Option<f64>,
    finished_at: Option<f64>,
    clock: VsyncClock,
    defers_to_material_motion: bool,
    last_material_motion: Option<f64>,
}

impl GesturePresenter {
    pub(crate) fn deferring_to_material_motion() -> Self {
        Self {
            defers_to_material_motion: true,
            ..Self::default()
        }
    }

    fn enters_on_gesture(&self, now: f64) -> bool {
        !self.defers_to_material_motion
            || self
                .last_material_motion
                .is_some_and(|moved| now - moved < MATERIAL_MEMORY)
    }

    /// Whether the window is in gesture mode.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Records an event after its dispatch, which `dirtied` the window or not.
    pub fn after_event(
        &mut self,
        now: f64,
        phase: GesturePhase,
        dirtied: bool,
    ) -> GestureTransition {
        match phase {
            GesturePhase::Moving => {
                self.finished_at = None;
                if self.active {
                    self.last_event = now;
                    GestureTransition::Stay
                } else if dirtied && self.enters_on_gesture(now) {
                    self.active = true;
                    self.last_event = now;
                    self.last_present = None;
                    self.last_commit = None;
                    GestureTransition::Enter
                } else {
                    GestureTransition::Stay
                }
            }
            GesturePhase::Finished if self.active => {
                self.last_event = now;
                self.finished_at.get_or_insert(now);
                GestureTransition::Stay
            }
            GesturePhase::Finished | GesturePhase::Unphased => GestureTransition::Stay,
        }
    }

    /// Whether a frame may present now without a second present in one
    /// refresh of `refresh_interval` seconds.
    pub fn may_present(&self, now: f64, refresh_interval: f64) -> bool {
        if !self.active {
            return false;
        }
        let shown = |at| self.clock.display_time(at, refresh_interval);
        match self.last_commit.map(shown) {
            Some(Some(last_shown)) => shown(now).is_some_and(|next| next > last_shown),
            _ => self
                .last_present
                .is_none_or(|last| now >= last + refresh_interval - REFRESH_SLACK),
        }
    }

    /// When the next frame may present.
    pub fn next_present_at(&self, now: f64, refresh_interval: f64) -> f64 {
        let next_refresh = self
            .last_commit
            .and_then(|commit| self.clock.next_refresh_commit(commit, refresh_interval));
        match (next_refresh, self.last_present) {
            (Some(at), _) => at.max(now),
            (None, Some(last)) => {
                let elapsed = last - self.first_present;
                let slots = (elapsed / refresh_interval).round();
                let late = (elapsed - slots * refresh_interval).clamp(0., REFRESH_SLACK);
                (last + refresh_interval - late).max(now)
            }
            (None, None) => now,
        }
    }

    /// Records that a frame that started drawing at `started` committed at
    /// `committed`.
    pub fn presented(&mut self, started: f64, committed: f64) {
        if self.last_present.is_none() {
            self.first_present = started;
        }
        self.last_present = Some(started);
        self.last_commit = Some(committed);
    }

    #[allow(missing_docs)]
    pub fn claimed(&mut self, started: f64) {
        if self.last_present.is_none() {
            self.first_present = started;
        }
        self.last_present = Some(self.last_present.map_or(started, |last| last.max(started)));
        self.last_commit = Some(self.last_commit.map_or(started, |last| last.max(started)));
    }

    #[allow(missing_docs)]
    pub fn presented_after_handoff(&mut self, started: f64, delivered: f64) {
        self.claimed(started.min(delivered));
        self.last_commit = self.last_commit.map(|last| last.max(delivered));
    }

    /// Records that a frame committed at `committed` reached the display at
    /// `presented`.
    pub fn observe_display(&mut self, committed: f64, presented: f64) {
        self.clock.observe(committed, presented);
    }

    pub(super) fn deadline(&self) -> f64 {
        let idle = self.last_event + IDLE_TIMEOUT;
        self.finished_at
            .map_or(idle, |finished| idle.min(finished + ENDING_GRACE))
    }

    /// Checks whether the gesture is over, leaving gesture mode if so.
    pub fn tick(&mut self, now: f64) -> GestureTransition {
        if !self.active {
            return GestureTransition::Stay;
        }
        if now >= self.deadline() {
            self.active = false;
            GestureTransition::Exit
        } else {
            GestureTransition::Stay
        }
    }

    pub fn note_material_motion(&mut self, now: f64) {
        self.last_material_motion = Some(now);
        self.continue_motion(now);
    }

    pub(super) fn continue_motion(&mut self, now: f64) {
        if !self.active {
            return;
        }
        self.last_event = now;
        if self.finished_at.is_some() {
            self.finished_at = Some(now);
        }
    }

    pub fn enter_for_material_motion(&mut self, now: f64) -> GestureTransition {
        self.last_material_motion = Some(now);
        if self.active {
            self.note_material_motion(now);
            return GestureTransition::Stay;
        }
        self.active = true;
        self.last_event = now;
        self.finished_at = Some(now);
        self.last_present = None;
        self.last_commit = None;
        GestureTransition::Enter
    }

    /// Leaves gesture mode without a transition, because another path took
    /// the presentation back.
    pub fn abandon(&mut self) {
        self.active = false;
    }
}

#[cfg(any(test, kani))]
const HANDOFF_RATES: [f64; 6] = [60., 90., 120., 144., 165., 240.];

#[cfg(any(test, kani))]
fn check_handoff_cadence(rate: u8, latencies: [u8; 4], inline_first: bool) {
    let interval = 1. / HANDOFF_RATES[usize::from(rate) % HANDOFF_RATES.len()];
    let mut presenter = GesturePresenter::default();
    presenter.after_event(1., GesturePhase::Moving, true);
    let mut start = 1.;
    for (frame, latency) in latencies.into_iter().enumerate() {
        assert!(presenter.may_present(start, interval));
        let delivered = start + (interval - REFRESH_SLACK) * f64::from(latency % 16) / 16.;
        if frame == 0 && inline_first {
            presenter.presented(start, delivered);
        } else {
            presenter.claimed(start);
            assert!(!presenter.may_present(start + (delivered - start) / 2., interval));
            presenter.presented_after_handoff(start, delivered);
        }
        assert!(!presenter.may_present(delivered, interval));
        let due = presenter.next_present_at(delivered, interval);
        let slot = 1. + (frame + 1) as f64 * interval;
        assert!((due - slot).abs() < 1e-9, "{due} drifted from {slot}");
        start = due;
    }
}

#[cfg(any(test, kani))]
fn check_late_handoff_never_rewinds(newer: u8, older: u8) {
    let interval = 1. / 120.;
    let mut presenter = GesturePresenter::default();
    presenter.after_event(1., GesturePhase::Moving, true);
    let newer_start = 1. + interval;
    let newer_commit = newer_start + interval * f64::from(newer % 8) / 16.;
    presenter.presented(newer_start, newer_commit);
    let older_delivery = newer_commit + interval * f64::from(older % 8) / 16.;
    presenter.presented_after_handoff(1., older_delivery);
    assert!(!presenter.may_present(newer_start + interval / 2., interval));
    assert!(
        presenter.next_present_at(older_delivery, interval)
            >= newer_start + interval - REFRESH_SLACK
    );
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(5)]
fn handed_off_frames_keep_their_refresh_slots() {
    check_handoff_cadence(kani::any(), kani::any(), kani::any());
}

#[cfg(kani)]
#[kani::proof]
fn a_late_handoff_never_reopens_an_earlier_slot() {
    check_late_handoff_never_rewinds(kani::any(), kani::any());
}

#[cfg(test)]
mod tests {
    use super::*;

    const REFRESH: f64 = 1.0 / 120.0;

    #[test]
    fn frames_handed_off_to_the_gpu_keep_the_refresh_cadence_at_every_rate() {
        for rate in 0..HANDOFF_RATES.len() as u8 {
            for a in 0..16 {
                for b in 0..16 {
                    for inline_first in [false, true] {
                        check_handoff_cadence(rate, [a, b, 15 - a, (a + b) % 16], inline_first);
                    }
                }
            }
        }
    }

    #[test]
    fn a_handoff_delivered_after_a_newer_frame_keeps_the_newer_slot() {
        for newer in 0..8 {
            for older in 0..8 {
                check_late_handoff_never_rewinds(newer, older);
            }
        }
    }

    #[test]
    fn phases_come_from_the_gesture_and_its_momentum() {
        assert_eq!(
            GesturePhase::from_bits(PHASE_BEGAN, 0),
            GesturePhase::Moving
        );
        assert_eq!(
            GesturePhase::from_bits(PHASE_CHANGED, 0),
            GesturePhase::Moving
        );
        assert_eq!(
            GesturePhase::from_bits(0, PHASE_CHANGED),
            GesturePhase::Moving
        );
        assert_eq!(
            GesturePhase::from_bits(PHASE_ENDED, 0),
            GesturePhase::Finished
        );
        assert_eq!(
            GesturePhase::from_bits(0, PHASE_ENDED),
            GesturePhase::Finished
        );
        assert_eq!(
            GesturePhase::from_bits(0, PHASE_CANCELLED),
            GesturePhase::Finished
        );
        assert_eq!(GesturePhase::from_bits(0, 0), GesturePhase::Unphased);
        assert_eq!(GesturePhase::from_bits(32, 0), GesturePhase::Unphased);
    }

    #[test]
    fn a_moving_gesture_enters_only_once_it_dirties_the_window() {
        let mut presenter = GesturePresenter::default();
        assert_eq!(
            presenter.after_event(1.0, GesturePhase::Moving, false),
            GestureTransition::Stay
        );
        assert!(!presenter.is_active());
        assert_eq!(
            presenter.after_event(1.0, GesturePhase::Unphased, true),
            GestureTransition::Stay,
            "a wheel tick never enters"
        );
        assert_eq!(
            presenter.after_event(1.0, GesturePhase::Finished, true),
            GestureTransition::Stay
        );
        assert_eq!(
            presenter.after_event(1.01, GesturePhase::Moving, true),
            GestureTransition::Enter
        );
        assert!(presenter.is_active());
        assert_eq!(
            presenter.after_event(1.02, GesturePhase::Moving, true),
            GestureTransition::Stay
        );
    }

    #[test]
    fn gesture_mode_ends_after_the_gesture_and_momentum_finish() {
        let mut presenter = GesturePresenter::default();
        presenter.after_event(1.0, GesturePhase::Moving, true);
        presenter.after_event(1.01, GesturePhase::Finished, false);
        assert_eq!(presenter.tick(1.03), GestureTransition::Stay);
        presenter.after_event(1.04, GesturePhase::Moving, true);
        assert_eq!(
            presenter.tick(1.07),
            GestureTransition::Stay,
            "momentum after the fingers lift keeps gesture mode"
        );
        presenter.after_event(1.08, GesturePhase::Finished, false);
        assert_eq!(presenter.tick(1.12), GestureTransition::Stay);
        assert_eq!(presenter.tick(1.131), GestureTransition::Exit);
        assert!(!presenter.is_active());
        assert_eq!(presenter.tick(1.2), GestureTransition::Stay);
    }

    #[test]
    fn gesture_mode_ends_when_events_stop() {
        let mut presenter = GesturePresenter::default();
        presenter.after_event(1.0, GesturePhase::Moving, true);
        presenter.after_event(1.05, GesturePhase::Moving, false);
        assert_eq!(presenter.tick(1.14), GestureTransition::Stay);
        assert_eq!(presenter.tick(1.151), GestureTransition::Exit);
    }

    #[test]
    fn frames_present_at_most_once_per_refresh() {
        let mut presenter = GesturePresenter::default();
        assert!(!presenter.may_present(1.0, REFRESH), "only in gesture mode");
        presenter.after_event(1.0, GesturePhase::Moving, true);
        assert!(presenter.may_present(1.0, REFRESH));
        presenter.presented(1.0, 1.001);
        assert!(
            !presenter.may_present(1.004, REFRESH),
            "a second event in the same refresh doesn't present again"
        );
        assert_eq!(presenter.next_present_at(1.004, REFRESH), 1.0 + REFRESH);
        assert!(presenter.may_present(1.0 + REFRESH - 0.0005, REFRESH));
        assert_eq!(presenter.next_present_at(1.02, REFRESH), 1.02);
    }

    #[test]
    fn timer_jitter_does_not_accumulate_before_the_first_display_timestamp() {
        for hz in [60., 90., 120., 144., 165., 240.] {
            let interval = 1. / hz;
            let mut presenter = GesturePresenter::default();
            presenter.after_event(1., GesturePhase::Moving, true);
            let mut start = 1.;
            for step in 1..=240 {
                let end = start + 0.0015;
                presenter.presented(start, end);
                let due = presenter.next_present_at(end, interval);
                assert!(due >= start + interval - REFRESH_SLACK - 1e-9);
                let jitter = [0.0001, 0.0006, 0.0003, 0.0008][step % 4];
                start = due + jitter;
                assert!(presenter.may_present(start, interval));
                let expected = 1. + step as f64 * interval;
                assert!((start - expected).abs() <= 0.00081, "{hz} Hz at {step}");
            }
        }
    }

    #[test]
    fn an_overrun_does_not_trigger_catch_up_frames_or_cross_gestures() {
        let mut presenter = GesturePresenter::default();
        presenter.after_event(1., GesturePhase::Moving, true);
        presenter.presented(1., 1.002);
        let late = 1. + 4. * REFRESH + 0.002;
        presenter.presented(late, late + 0.001);
        assert!(!presenter.may_present(late + 0.001, REFRESH));
        assert!(presenter.next_present_at(late, REFRESH) >= late + REFRESH - REFRESH_SLACK);
        presenter.abandon();
        presenter.enter_for_material_motion(2.001);
        presenter.presented(2.001, 2.003);
        assert_eq!(presenter.next_present_at(2.003, REFRESH), 2.001 + REFRESH);
    }

    #[test]
    fn switching_refresh_rates_preserves_the_draw_floor_until_feedback_takes_over() {
        let mut presenter = GesturePresenter::default();
        presenter.enter_for_material_motion(1.);
        let mut start = 1.;
        for hz in [60., 120., 120., 60., 120.] {
            let interval = 1. / hz;
            presenter.presented(start, start + 0.001);
            let due = presenter.next_present_at(start, interval);
            assert!((start + interval - REFRESH_SLACK..=start + interval).contains(&due));
            assert!(presenter.may_present(due, interval));
            start = due + 0.0006;
        }
        presenter.observe_display(1.103, 1.13);
        presenter.presented(1.109, 1.110);
        let opens = presenter.next_present_at(1.111, 0.01);
        assert!(opens > 1.113 && opens < 1.1131);
        let missed = opens + 0.011;
        presenter.presented(missed, missed + 0.001);
        assert!(!presenter.may_present(missed + 0.002, 0.01));
        let recovered = presenter.next_present_at(missed + 0.002, 0.01);
        assert!((recovered - opens - 0.02).abs() < 1e-9);
    }

    #[test]
    fn with_display_feedback_one_frame_presents_per_refresh_slot() {
        let refresh = 0.01;
        let mut presenter = GesturePresenter::default();
        presenter.observe_display(1.003, 1.03);
        presenter.observe_display(1.012, 1.04);
        presenter.after_event(1.05, GesturePhase::Moving, true);
        presenter.presented(1.049, 1.0505);
        assert!(
            !presenter.may_present(1.0525, refresh),
            "a commit before the same deadline would replace the last frame unseen"
        );
        let opens = presenter.next_present_at(1.0525, refresh);
        assert!(opens > 1.053 && opens < 1.0531, "{opens}");
        assert!(
            presenter.may_present(1.0535, refresh),
            "the next refresh may present sooner than a full interval after the last start"
        );
    }

    #[test]
    fn abandoning_leaves_without_a_transition() {
        let mut presenter = GesturePresenter::default();
        presenter.after_event(1.0, GesturePhase::Moving, true);
        presenter.abandon();
        assert!(!presenter.is_active());
        assert_eq!(presenter.tick(2.0), GestureTransition::Stay);
        assert!(!presenter.may_present(2.0, REFRESH));
    }

    #[test]
    fn material_motion_keeps_gesture_mode_alive_through_settle() {
        let mut presenter = GesturePresenter::default();
        assert_eq!(
            presenter.after_event(1.0, GesturePhase::Moving, true),
            GestureTransition::Enter
        );
        presenter.after_event(1.01, GesturePhase::Finished, false);
        presenter.note_material_motion(1.04);
        assert_eq!(presenter.tick(1.07), GestureTransition::Stay);
        presenter.note_material_motion(1.08);
        assert_eq!(presenter.tick(1.12), GestureTransition::Stay);
        assert_eq!(presenter.tick(1.131), GestureTransition::Exit);
        assert!(!presenter.is_active());
    }

    #[test]
    fn every_interactive_frame_keeps_the_same_presenter_until_settle_ends() {
        let mut presenter = GesturePresenter::default();
        presenter.continue_motion(0.);
        assert!(!presenter.is_active());
        presenter.after_event(0.99, GesturePhase::Moving, true);
        presenter.after_event(1.0, GesturePhase::Finished, true);
        for step in 1..=30 {
            let now = 1.0 + f64::from(step) * REFRESH;
            if step > 2 {
                presenter.observe_display(now - 2. * REFRESH + 0.003, now);
            }
            assert_eq!(presenter.tick(now), GestureTransition::Stay, "{step}");
            assert!(presenter.may_present(now, REFRESH));
            presenter.continue_motion(now);
            presenter.presented(now, now + 0.003);
        }
        assert_eq!(presenter.tick(1.25 + ENDING_GRACE), GestureTransition::Exit);
        assert!(presenter.last_material_motion.is_none());
    }

    #[test]
    fn a_deferring_presenter_keeps_pure_gpui_scrolls_on_the_display_link() {
        let mut presenter = GesturePresenter::deferring_to_material_motion();
        assert_eq!(
            presenter.after_event(1.0, GesturePhase::Moving, true),
            GestureTransition::Stay
        );
        assert!(!presenter.is_active());
        assert_eq!(
            presenter.enter_for_material_motion(1.1),
            GestureTransition::Enter
        );
        assert_eq!(presenter.tick(1.2), GestureTransition::Exit);
        assert_eq!(
            presenter.after_event(1.5, GesturePhase::Moving, true),
            GestureTransition::Enter,
            "a gesture soon after native views moved enters eagerly"
        );
        presenter.abandon();
        assert_eq!(
            presenter.after_event(1.2 + MATERIAL_MEMORY, GesturePhase::Moving, true),
            GestureTransition::Stay
        );
    }

    #[test]
    fn programmatic_material_motion_enters_and_exits_after_grace() {
        let mut presenter = GesturePresenter::default();
        assert_eq!(
            presenter.enter_for_material_motion(2.0),
            GestureTransition::Enter
        );
        assert!(presenter.is_active());
        assert_eq!(
            presenter.enter_for_material_motion(2.02),
            GestureTransition::Stay
        );
        assert_eq!(presenter.tick(2.06), GestureTransition::Stay);
        assert_eq!(presenter.tick(2.071), GestureTransition::Exit);
        assert!(!presenter.is_active());
    }
}
