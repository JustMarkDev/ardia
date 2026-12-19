use std::time::Duration;
#[cfg(kani)]
use std::time::Duration as Instant;
#[cfg(not(kani))]
use std::time::Instant;

#[derive(Debug, Default)]
pub(super) struct CommitRequest {
    require_presentation: bool,
    pending: bool,
    observing: bool,
    yield_until: Option<Instant>,
    link_deadline: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BeforeWaiting {
    Idle,
    Commit,
    AfterCallback,
    YieldFor(Duration),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LinkCommit {
    None,
    Schedule,
    CancelMotion,
}

impl CommitRequest {
    pub(super) fn after_link_frame(
        &mut self,
        missed: bool,
        pending_motion: bool,
        idle: bool,
    ) -> LinkCommit {
        let schedule = if missed {
            self.request()
        } else if pending_motion {
            if idle && !self.requested() && !self.is_pending() {
                return LinkCommit::CancelMotion;
            }
            self.display()
        } else {
            false
        };
        if schedule {
            LinkCommit::Schedule
        } else {
            LinkCommit::None
        }
    }

    pub(super) fn requested(&self) -> bool {
        self.require_presentation
    }

    pub(super) fn is_pending(&self) -> bool {
        self.pending
    }

    pub(super) fn hand_off_to_next_frame(&mut self) -> bool {
        let requested = self.take();
        if requested {
            self.require_next_frame();
        }
        requested
    }

    pub(super) fn require_next_frame(&mut self) {
        self.require_presentation = true;
    }

    pub(super) fn request(&mut self) -> bool {
        self.require_next_frame();
        self.display()
    }

    pub(super) fn display(&mut self) -> bool {
        self.pending = true;
        !std::mem::replace(&mut self.observing, true)
    }

    pub(super) fn yield_until(&mut self, until: Instant) {
        if self.require_presentation && self.link_deadline.is_none() {
            self.yield_until = Some(until);
        }
    }

    pub(super) fn link_deadline(&self) -> Option<Instant> {
        self.link_deadline
    }

    pub(super) fn yield_to_link(&mut self, now: Instant, interval: f64) {
        let refresh = if (0.001..=0.1).contains(&interval) {
            interval
        } else {
            1. / 60.
        };
        self.link_deadline
            .get_or_insert_with(|| now + Duration::from_secs_f64(refresh * 2.));
    }

    pub(super) fn retry_after_acquisition(&mut self, pending: bool, failures: u32) {
        if pending && failures < super::PRESENT_RETRIES {
            self.require_next_frame();
        }
    }

    pub(super) fn take_for_layer(&mut self, acquisition_pending: bool) -> bool {
        !acquisition_pending && self.take()
    }

    pub(super) fn take(&mut self) -> bool {
        let requested = std::mem::take(&mut self.require_presentation);
        if std::mem::take(&mut self.pending) {
            self.observing = false;
            self.yield_until = None;
            self.link_deadline = None;
        }
        requested
    }

    pub(super) fn before_waiting(&mut self, closed: bool, now: Instant) -> BeforeWaiting {
        if closed || !self.pending {
            self.observing = false;
            self.yield_until = None;
            self.link_deadline = None;
            return BeforeWaiting::Idle;
        }
        if super::layout_writes::in_layout_or_display_callback() {
            return BeforeWaiting::AfterCallback;
        }
        match self.link_deadline.or(self.yield_until) {
            Some(until) if until > now => BeforeWaiting::YieldFor(until - now),
            _ => {
                self.yield_until = None;
                self.observing = false;
                BeforeWaiting::Commit
            }
        }
    }

    pub(super) fn observer_failed(&mut self) -> bool {
        self.observing = false;
        self.pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const YIELD: Duration = Duration::from_millis(7);

    #[test]
    fn an_empty_link_tick_does_not_rearm_a_consumed_material_request() {
        let mut commit = CommitRequest::default();
        assert_eq!(
            commit.after_link_frame(false, true, false),
            LinkCommit::Schedule
        );
        assert!(!commit.take());
        assert_eq!(
            commit.after_link_frame(false, true, true),
            LinkCommit::CancelMotion
        );
        assert_eq!(
            commit.before_waiting(false, Instant::now()),
            BeforeWaiting::Idle
        );
        assert!(!commit.is_pending());
    }

    #[test]
    fn a_missed_drawable_or_a_new_request_keeps_the_material_handoff() {
        let mut commit = CommitRequest::default();
        assert_eq!(
            commit.after_link_frame(true, true, true),
            LinkCommit::Schedule
        );
        assert!(commit.take());
        assert!(commit.request());
        assert_eq!(commit.after_link_frame(false, true, true), LinkCommit::None);
        assert_eq!(
            commit.before_waiting(false, Instant::now()),
            BeforeWaiting::Commit
        );
        assert!(commit.take());
    }

    #[test]
    fn an_unpark_without_a_drawable_waits_for_a_native_frame_without_forcing_a_commit() {
        let mut commit = CommitRequest::default();
        commit.require_next_frame();
        assert_eq!(
            commit.before_waiting(false, Instant::now()),
            BeforeWaiting::Idle
        );
        assert!(commit.take());
        assert!(!commit.take());
    }

    #[test]
    fn a_nested_run_loop_cannot_commit_during_layout_or_display() {
        use crate::window::layout_writes::{enter_display_callback, enter_layout_callback};

        let mut commit = CommitRequest::default();
        let now = Instant::now();
        assert!(commit.request());
        let layout = enter_layout_callback();
        let display = enter_display_callback();
        assert_ne!(commit.before_waiting(false, now), BeforeWaiting::Commit);
        drop(display);
        assert_ne!(commit.before_waiting(false, now), BeforeWaiting::Commit);
        drop(layout);
        let display = enter_display_callback();
        assert_ne!(commit.before_waiting(false, now), BeforeWaiting::Commit);
        drop(display);
        assert!(!commit.request());
        assert_eq!(commit.before_waiting(false, now), BeforeWaiting::Commit);
        assert!(commit.take());
    }

    #[test]
    fn an_unparked_window_presents_its_required_frame_before_this_turn_waits() {
        let mut commit = CommitRequest::default();
        let now = Instant::now();
        assert!(commit.request());
        assert!(!commit.request());
        assert_eq!(commit.before_waiting(false, now), BeforeWaiting::Commit);
        assert!(commit.take());
        assert_eq!(commit.before_waiting(false, now), BeforeWaiting::Idle);
    }

    #[test]
    fn display_notifications_coalesce_without_forcing_or_losing_a_requested_present() {
        let mut commit = CommitRequest::default();
        let now = Instant::now();
        assert!(commit.display());
        assert!(!commit.display());
        assert_eq!(commit.before_waiting(false, now), BeforeWaiting::Commit);
        assert!(!commit.take());
        assert!(commit.display());
        assert!(!commit.request());
        assert!(!commit.display());
        assert!(commit.take());
        assert_eq!(commit.before_waiting(false, now), BeforeWaiting::Idle);
    }

    #[test]
    fn an_animation_can_take_a_commit_but_cannot_postpone_it_forever() {
        let now = Instant::now();
        let mut commit = CommitRequest::default();
        for _ in 0..120 {
            assert!(commit.request());
            commit.yield_to_link(now, 0.008);
            assert_eq!(
                commit.before_waiting(false, now),
                BeforeWaiting::YieldFor(Duration::from_millis(16))
            );
            assert!(commit.take());
            assert!(commit.link_deadline().is_none());
            assert_eq!(commit.before_waiting(false, now), BeforeWaiting::Idle);
        }
        assert!(commit.request());
        commit.yield_to_link(now, 0.008);
        let late = now + Duration::from_millis(16);
        commit.yield_to_link(late, 0.008);
        commit.yield_until(late + YIELD);
        assert_eq!(commit.before_waiting(false, late), BeforeWaiting::Commit);
        assert!(commit.take());
        assert!(!commit.take());
    }

    #[test]
    fn a_wake_without_a_pending_draw_leaves_no_deadline_for_a_later_draw() {
        let now = Instant::now();
        let mut commit = CommitRequest::default();
        commit.yield_until(now + YIELD);
        assert!(
            commit.request(),
            "the later draw schedules its own observer"
        );
        assert_eq!(commit.before_waiting(false, now), BeforeWaiting::Commit);
    }

    #[test]
    fn a_wake_paired_with_its_draw_yields_before_committing() {
        let now = Instant::now();
        let mut commit = CommitRequest::default();
        assert!(commit.request());
        commit.yield_until(now + YIELD);
        assert_eq!(
            commit.before_waiting(false, now),
            BeforeWaiting::YieldFor(YIELD)
        );
        assert!(
            !commit.request(),
            "a draw in the yield joins the pending observer"
        );
        assert_eq!(
            commit.before_waiting(false, now + YIELD),
            BeforeWaiting::Commit
        );
    }

    #[test]
    fn a_draw_after_a_native_frame_took_the_request_gets_its_own_commit() {
        let now = Instant::now();
        let mut commit = CommitRequest::default();
        assert!(commit.request());
        commit.yield_until(now + YIELD);
        assert_eq!(
            commit.before_waiting(false, now),
            BeforeWaiting::YieldFor(YIELD)
        );
        assert!(commit.take(), "a native frame presents the requested draw");
        assert!(
            commit.request(),
            "the next draw schedules an observer instead of waiting on the old yield"
        );
        assert_eq!(commit.before_waiting(false, now), BeforeWaiting::Commit);
    }

    #[test]
    fn a_frame_that_did_not_present_puts_its_request_back() {
        let now = Instant::now();
        let mut commit = CommitRequest::default();
        assert!(commit.request());
        assert!(commit.take());
        assert!(!commit.requested());
        assert!(
            commit.request(),
            "restoring the request schedules a commit again"
        );
        assert_eq!(commit.before_waiting(false, now), BeforeWaiting::Commit);
    }

    #[test]
    fn nothing_commits_once_the_window_closes_or_nothing_was_asked() {
        let now = Instant::now();
        let mut commit = CommitRequest::default();
        assert_eq!(commit.before_waiting(false, now), BeforeWaiting::Idle);
        assert!(commit.request());
        assert_eq!(commit.before_waiting(true, now), BeforeWaiting::Idle);
        assert!(commit.request());
        assert!(commit.observer_failed());
    }

    #[test]
    fn hand_off_to_next_frame_clears_pending_and_preserves_required_presentation() {
        let now = Instant::now();
        let mut commit = CommitRequest::default();
        assert!(commit.display());
        assert!(commit.is_pending());
        assert!(!commit.hand_off_to_next_frame());
        assert!(!commit.is_pending());
        assert!(!commit.requested());
        assert_eq!(commit.before_waiting(false, now), BeforeWaiting::Idle);

        assert!(commit.request());
        assert!(commit.is_pending());
        assert!(commit.hand_off_to_next_frame());
        assert!(!commit.is_pending());
        assert!(commit.requested());
        assert_eq!(commit.before_waiting(false, now), BeforeWaiting::Idle);
        assert!(commit.take());
    }
}
