use gpui::ScrollPhase;

#[cfg_attr(target_os = "macos", path = "scroll_phase/macos/mod.rs")]
mod platform;

pub use platform::*;

pub const POST_END_COOLDOWN_SECS: f64 = 0.2;
pub const MOMENTUM_COOLDOWN_SECS: f64 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollEventKind {
    MayBegin,
    Began,
    Changed,
    Stationary,
    Ended,
    Cancelled,
    Momentum { ended: bool },
    Discrete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveScroll {
    pub view: u64,
    pub window: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct CooldownScroll {
    target: ActiveScroll,
    until: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhaseAction {
    Pass,
    CancelBeforeForward(ActiveScroll),
}

pub fn classify_phases(phase: ScrollPhase, momentum: ScrollPhase) -> ScrollEventKind {
    match phase {
        ScrollPhase::MayBegin => ScrollEventKind::MayBegin,
        ScrollPhase::Began => ScrollEventKind::Began,
        ScrollPhase::Changed => ScrollEventKind::Changed,
        ScrollPhase::Stationary => ScrollEventKind::Stationary,
        ScrollPhase::Ended => ScrollEventKind::Ended,
        ScrollPhase::Cancelled => ScrollEventKind::Cancelled,
        ScrollPhase::None => match momentum {
            ScrollPhase::None => ScrollEventKind::Discrete,
            ScrollPhase::Ended | ScrollPhase::Cancelled => {
                ScrollEventKind::Momentum { ended: true }
            }
            ScrollPhase::MayBegin
            | ScrollPhase::Began
            | ScrollPhase::Changed
            | ScrollPhase::Stationary => ScrollEventKind::Momentum { ended: false },
        },
    }
}

fn matches_window(window: u64, event_window: Option<u64>) -> bool {
    event_window == Some(window)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollPhaseGuard {
    active: Option<ActiveScroll>,
    latched: Option<ActiveScroll>,
    cooldown: Option<CooldownScroll>,
}

impl ScrollPhaseGuard {
    pub fn active(&self) -> Option<ActiveScroll> {
        self.active
    }

    pub fn latched(&self) -> Option<ActiveScroll> {
        self.latched
    }

    pub fn cooldown_target(&self, now: f64) -> Option<ActiveScroll> {
        self.cooldown
            .filter(|cd| now <= cd.until)
            .map(|cd| cd.target)
    }

    fn prune_cooldown(&mut self, now: f64) {
        if self.cooldown.is_some_and(|cd| now > cd.until) {
            self.cooldown = None;
        }
    }

    pub fn needs_target_lookup(&self, kind: ScrollEventKind, event_window: Option<u64>) -> bool {
        match kind {
            ScrollEventKind::Began => true,
            ScrollEventKind::Changed | ScrollEventKind::Stationary => {
                self.active.is_none()
                    && !self
                        .latched
                        .is_some_and(|latched| matches_window(latched.window, event_window))
            }
            ScrollEventKind::MayBegin
            | ScrollEventKind::Ended
            | ScrollEventKind::Cancelled
            | ScrollEventKind::Momentum { .. }
            | ScrollEventKind::Discrete => false,
        }
    }

    pub fn on_scroll(
        &mut self,
        kind: ScrollEventKind,
        target: Option<ActiveScroll>,
        event_window: Option<u64>,
        now: f64,
    ) -> PhaseAction {
        self.prune_cooldown(now);
        match kind {
            ScrollEventKind::MayBegin => {
                if let Some(previous) = self.active.take() {
                    self.latched = None;
                    self.cooldown = None;
                    return PhaseAction::CancelBeforeForward(previous);
                }
                if let Some(cd) = self.cooldown.take() {
                    return PhaseAction::CancelBeforeForward(cd.target);
                }
                PhaseAction::Pass
            }
            ScrollEventKind::Began => {
                let previous_active = self.active.take();
                let previous_cooldown = self.cooldown.take();
                self.active = target;
                self.latched = target;
                if let Some(previous) = previous_active {
                    return PhaseAction::CancelBeforeForward(previous);
                }
                if let Some(cd) = previous_cooldown {
                    return PhaseAction::CancelBeforeForward(cd.target);
                }
                PhaseAction::Pass
            }
            ScrollEventKind::Changed | ScrollEventKind::Stationary => {
                if self.active.is_none() {
                    if let Some(latched) = self
                        .latched
                        .filter(|latched| matches_window(latched.window, event_window))
                    {
                        self.active = Some(latched);
                        self.cooldown = None;
                    } else if let Some(target) = target {
                        let previous_cooldown = self.cooldown.take();
                        self.active = Some(target);
                        self.latched = Some(target);
                        if let Some(cd) = previous_cooldown
                            && target != cd.target
                        {
                            return PhaseAction::CancelBeforeForward(cd.target);
                        }
                    }
                }
                PhaseAction::Pass
            }
            ScrollEventKind::Ended => {
                if self
                    .active
                    .is_some_and(|active| matches_window(active.window, event_window))
                    && let Some(ended) = self.active.take()
                {
                    self.cooldown = Some(CooldownScroll {
                        target: ended,
                        until: now + POST_END_COOLDOWN_SECS,
                    });
                }
                if self
                    .latched
                    .is_some_and(|latched| matches_window(latched.window, event_window))
                {
                    self.latched = None;
                }
                PhaseAction::Pass
            }
            ScrollEventKind::Cancelled => {
                if self
                    .active
                    .is_some_and(|active| matches_window(active.window, event_window))
                {
                    self.active = None;
                }
                if self
                    .latched
                    .is_some_and(|latched| matches_window(latched.window, event_window))
                {
                    self.latched = None;
                }
                if self
                    .cooldown
                    .is_some_and(|cd| matches_window(cd.target.window, event_window))
                {
                    self.cooldown = None;
                }
                PhaseAction::Pass
            }
            ScrollEventKind::Momentum { ended } => {
                if self
                    .active
                    .is_some_and(|active| matches_window(active.window, event_window))
                {
                    if self
                        .latched
                        .is_some_and(|latched| matches_window(latched.window, event_window))
                    {
                        self.latched = None;
                    }
                    self.cooldown = None;
                    if let Some(previous) = self.active.take() {
                        return PhaseAction::CancelBeforeForward(previous);
                    }
                }
                if ended {
                    if self
                        .cooldown
                        .is_some_and(|cd| matches_window(cd.target.window, event_window))
                    {
                        self.cooldown = None;
                    }
                } else if let Some(cd) = &mut self.cooldown
                    && matches_window(cd.target.window, event_window)
                {
                    cd.until = now + MOMENTUM_COOLDOWN_SECS;
                }
                PhaseAction::Pass
            }
            ScrollEventKind::Discrete => {
                let pending = self
                    .active
                    .take()
                    .or_else(|| self.cooldown.take().map(|cd| cd.target));
                match pending {
                    Some(previous) => PhaseAction::CancelBeforeForward(previous),
                    None => PhaseAction::Pass,
                }
            }
        }
    }

    pub fn on_mouse_down(&mut self, event_window: Option<u64>, now: f64) -> PhaseAction {
        self.prune_cooldown(now);
        if self
            .latched
            .is_some_and(|latched| event_window.is_some_and(|win| win != latched.window))
        {
            self.latched = None;
        }
        let pending = self
            .active
            .take()
            .or_else(|| self.cooldown.take().map(|cd| cd.target));
        match pending {
            Some(previous) => PhaseAction::CancelBeforeForward(previous),
            None => PhaseAction::Pass,
        }
    }

    pub fn on_cancel_window(&mut self, window: u64, keep_latch: bool, now: f64) -> PhaseAction {
        self.prune_cooldown(now);
        if !keep_latch && self.latched.is_some_and(|latched| latched.window == window) {
            self.latched = None;
        }
        if self.active.is_some_and(|active| active.window == window)
            && let Some(previous) = self.active.take()
        {
            if self.cooldown.is_some_and(|cd| cd.target.window == window) {
                self.cooldown = None;
            }
            return PhaseAction::CancelBeforeForward(previous);
        }
        if self.cooldown.is_some_and(|cd| cd.target.window == window)
            && let Some(cd) = self.cooldown.take()
        {
            return PhaseAction::CancelBeforeForward(cd.target);
        }
        PhaseAction::Pass
    }

    pub fn on_window_inactive(&mut self, window: u64, now: f64) -> PhaseAction {
        self.on_cancel_window(window, false, now)
    }

    pub fn on_cancel_view(&mut self, view: u64, now: f64) -> PhaseAction {
        self.prune_cooldown(now);
        if self.latched.is_some_and(|latched| latched.view == view) {
            self.latched = None;
        }
        if self.active.is_some_and(|active| active.view == view)
            && let Some(previous) = self.active.take()
        {
            if self.cooldown.is_some_and(|cd| cd.target.view == view) {
                self.cooldown = None;
            }
            return PhaseAction::CancelBeforeForward(previous);
        }
        if self.cooldown.is_some_and(|cd| cd.target.view == view)
            && let Some(cd) = self.cooldown.take()
        {
            return PhaseAction::CancelBeforeForward(cd.target);
        }
        PhaseAction::Pass
    }

    pub fn on_cancel_active(&mut self, now: f64) -> PhaseAction {
        self.prune_cooldown(now);
        self.latched = None;
        let pending = self
            .active
            .take()
            .or_else(|| self.cooldown.take().map(|cd| cd.target));
        match pending {
            Some(previous) => PhaseAction::CancelBeforeForward(previous),
            None => PhaseAction::Pass,
        }
    }
}

#[cfg(any(target_os = "macos", test))]
fn dispatch_cancel_events<E>(
    responds_to_short_circuit: bool,
    build_cancel: impl FnOnce() -> Option<E>,
    build_teardown: impl FnOnce() -> Option<E>,
    send: impl FnOnce(&E, Option<&E>) -> bool,
    counts_on_success: &[&'static str],
) -> bool {
    let Some(cancel_event) = build_cancel() else {
        ardia_telemetry::counts::count("scroll_phase_cancel_failures");
        return false;
    };
    let teardown_event = if responds_to_short_circuit {
        let Some(event) = build_teardown() else {
            ardia_telemetry::counts::count("scroll_phase_cancel_failures");
            return false;
        };
        Some(event)
    } else {
        None
    };
    if !send(&cancel_event, teardown_event.as_ref()) {
        return false;
    }
    ardia_telemetry::counts::count("scroll_phase_cancellations");
    for name in counts_on_success {
        ardia_telemetry::counts::count(name);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE_A: ActiveScroll = ActiveScroll {
        view: 0x1000,
        window: 0xA,
    };
    const PAGE_A_SPLIT: ActiveScroll = ActiveScroll {
        view: 0x1500,
        window: 0xA,
    };
    const PAGE_B: ActiveScroll = ActiveScroll {
        view: 0x2000,
        window: 0xB,
    };

    #[test]
    fn normal_trackpad_gesture_passes_without_synthetic_cancel() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(ScrollEventKind::MayBegin, None, Some(PAGE_A.window), 1.0),
            PhaseAction::Pass
        );
        assert!(guard.needs_target_lookup(ScrollEventKind::Began, Some(PAGE_A.window)));
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.01,
            ),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_A));
        assert!(!guard.needs_target_lookup(ScrollEventKind::Changed, Some(PAGE_A.window)));
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Changed, None, Some(PAGE_A.window), 1.02),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.05),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), None);
        assert_eq!(guard.cooldown_target(1.10), Some(PAGE_A));
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Momentum { ended: false },
                None,
                Some(PAGE_A.window),
                1.08,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Momentum { ended: true },
                None,
                Some(PAGE_A.window),
                1.20,
            ),
            PhaseAction::Pass
        );
        assert_eq!(guard.cooldown_target(1.20), None);
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_A.window), 1.25),
            PhaseAction::Pass
        );
    }

    #[test]
    fn discrete_wheel_within_post_ended_cooldown_cancels_first() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                10.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 10.05),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_A.window), 10.08),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.cooldown_target(10.08), None);
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_A.window), 10.10),
            PhaseAction::Pass
        );
    }

    #[test]
    fn discrete_wheel_after_post_ended_cooldown_expiry_passes() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                10.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 10.05),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Discrete,
                None,
                Some(PAGE_A.window),
                10.05 + POST_END_COOLDOWN_SECS + 0.05,
            ),
            PhaseAction::Pass
        );
    }

    #[test]
    fn discrete_wheel_during_momentum_cancels_original_view() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.05),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Momentum { ended: false },
                None,
                Some(PAGE_A.window),
                1.20,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_A.window), 1.30),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
    }

    #[test]
    fn touch_within_post_ended_cooldown_ends_the_earlier_gesture_on_the_same_view_first() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.05),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::MayBegin, None, Some(PAGE_A.window), 1.08),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.cooldown_target(1.08), None);
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.09,
            ),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_A));
    }

    #[test]
    fn began_without_may_begin_within_cooldown_ends_the_earlier_gesture_on_the_same_view_first() {
        let mut guard = ScrollPhaseGuard::default();
        guard.on_scroll(
            ScrollEventKind::Began,
            Some(PAGE_A),
            Some(PAGE_A.window),
            1.0,
        );
        guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.05);
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.07,
            ),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.active(), Some(PAGE_A));
        assert_eq!(guard.cooldown_target(1.07), None);
    }

    #[test]
    fn touch_during_momentum_ends_the_coasting_gesture_first() {
        let mut guard = ScrollPhaseGuard::default();
        guard.on_scroll(
            ScrollEventKind::Began,
            Some(PAGE_A),
            Some(PAGE_A.window),
            1.0,
        );
        guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.05);
        guard.on_scroll(
            ScrollEventKind::Momentum { ended: false },
            None,
            Some(PAGE_A.window),
            1.06,
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::MayBegin, None, Some(PAGE_A.window), 1.6),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
    }

    #[test]
    fn touch_after_post_ended_cooldown_expiry_passes() {
        let mut guard = ScrollPhaseGuard::default();
        guard.on_scroll(
            ScrollEventKind::Began,
            Some(PAGE_A),
            Some(PAGE_A.window),
            1.0,
        );
        guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.05);
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::MayBegin,
                None,
                Some(PAGE_A.window),
                1.05 + POST_END_COOLDOWN_SECS + 0.01,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.05 + POST_END_COOLDOWN_SECS + 0.02,
            ),
            PhaseAction::Pass
        );
    }

    #[test]
    fn discrete_wheel_during_active_trackpad_scroll_cancels_first() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Changed, None, Some(PAGE_A.window), 1.01),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_A.window), 1.02),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.active(), None);
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_A.window), 1.03),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.04),
            PhaseAction::Pass
        );
    }

    #[test]
    fn split_pane_rearm_stays_latched_to_original_view_without_hit_testing() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_A.window), 1.02),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.active(), None);
        assert_eq!(guard.latched(), Some(PAGE_A));
        assert!(!guard.needs_target_lookup(ScrollEventKind::Changed, Some(PAGE_A.window)));
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Changed,
                Some(PAGE_A_SPLIT),
                Some(PAGE_A.window),
                1.03,
            ),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_A));
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_A.window), 1.04),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.05),
            PhaseAction::Pass
        );
        assert_eq!(guard.latched(), None);
    }

    #[test]
    fn late_ended_or_cancelled_from_other_window_does_not_clear_active_window() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_B),
                Some(PAGE_B.window),
                1.02,
            ),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.03),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_B));
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Cancelled, None, Some(PAGE_A.window), 1.04),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_B));
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Momentum { ended: false },
                None,
                Some(PAGE_A.window),
                1.05,
            ),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_B));
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_B.window), 1.06),
            PhaseAction::CancelBeforeForward(PAGE_B)
        );
    }

    #[test]
    fn replacement_began_or_may_begin_cancels_unended_trackpad_scroll() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_B),
                Some(PAGE_B.window),
                1.02,
            ),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.active(), Some(PAGE_B));
        assert_eq!(
            guard.on_scroll(ScrollEventKind::MayBegin, None, Some(PAGE_B.window), 1.03),
            PhaseAction::CancelBeforeForward(PAGE_B)
        );
        assert_eq!(guard.active(), None);
    }

    #[test]
    fn orphaned_momentum_cancels_unended_trackpad_scroll() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Momentum { ended: false },
                None,
                Some(PAGE_A.window),
                1.02,
            ),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.active(), None);
    }

    #[test]
    fn view_and_window_scoped_cancels_do_not_disturb_other_windows() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(guard.on_cancel_view(PAGE_B.view, 1.01), PhaseAction::Pass);
        assert_eq!(
            guard.on_window_inactive(PAGE_B.window, 1.01),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_A));
        assert_eq!(
            guard.on_cancel_view(PAGE_A.view, 1.02),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.active(), None);
        assert_eq!(guard.latched(), None);

        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                2.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 2.05),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_cancel_view(PAGE_A.view, 2.08),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.cooldown_target(2.08), None);
    }

    #[test]
    fn mouse_down_and_window_deactivation_cancel_active_trackpad_scroll() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_mouse_down(Some(PAGE_A.window), 1.02),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.active(), None);

        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                2.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_window_inactive(PAGE_B.window, 2.01),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_A));
        assert_eq!(
            guard.on_window_inactive(PAGE_A.window, 2.02),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.active(), None);
    }

    #[test]
    fn chrome_scroll_does_not_arm_page_cancel() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Began, None, Some(PAGE_A.window), 1.0),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), None);
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_A.window), 1.02),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_mouse_down(Some(PAGE_A.window), 1.03),
            PhaseAction::Pass
        );
        assert_eq!(guard.on_cancel_active(1.04), PhaseAction::Pass);
    }

    #[test]
    fn phase_classification_distinguishes_discrete_momentum_and_trackpad() {
        assert_eq!(
            classify_phases(ScrollPhase::None, ScrollPhase::None),
            ScrollEventKind::Discrete
        );
        assert_eq!(
            classify_phases(ScrollPhase::None, ScrollPhase::Changed),
            ScrollEventKind::Momentum { ended: false }
        );
        assert_eq!(
            classify_phases(ScrollPhase::None, ScrollPhase::Ended),
            ScrollEventKind::Momentum { ended: true }
        );
        assert_eq!(
            classify_phases(ScrollPhase::None, ScrollPhase::Cancelled),
            ScrollEventKind::Momentum { ended: true }
        );
        assert_eq!(
            classify_phases(ScrollPhase::Began, ScrollPhase::None),
            ScrollEventKind::Began
        );
        assert_eq!(
            classify_phases(ScrollPhase::Ended, ScrollPhase::None),
            ScrollEventKind::Ended
        );
        assert_eq!(
            classify_phases(ScrollPhase::Cancelled, ScrollPhase::None),
            ScrollEventKind::Cancelled
        );
    }

    #[test]
    fn windowless_terminal_or_momentum_event_does_not_clear_active_window() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_B),
                Some(PAGE_B.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Cancelled, None, None, 1.02),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_B));
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, None, 1.03),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_B));
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Momentum { ended: true }, None, None, 1.04,),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_B));
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_B.window), 1.05),
            PhaseAction::CancelBeforeForward(PAGE_B)
        );
    }

    #[test]
    fn momentum_update_gap_beyond_post_end_window_retains_cancel_target() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.05),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Momentum { ended: false },
                None,
                Some(PAGE_A.window),
                1.10,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Momentum { ended: false },
                None,
                Some(PAGE_A.window),
                1.35,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_A.window), 1.36),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
    }

    #[test]
    fn changed_on_different_window_cancels_live_cooldown() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.05),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Changed,
                Some(PAGE_B),
                Some(PAGE_B.window),
                1.08,
            ),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.active(), Some(PAGE_B));
        assert_eq!(guard.cooldown_target(1.08), None);
    }

    #[test]
    fn failed_teardown_build_aborts_dispatch_and_counts_failure() {
        use serde_json::Value;

        let _started = crate::telemetry::test_client::start_isolated(true);
        let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());

        let mut sent = Vec::new();
        let dispatched = dispatch_cancel_events(
            true,
            || Some("cancel"),
            || None,
            |cancel, teardown| {
                sent.push((*cancel, teardown.copied()));
                true
            },
            &[],
        );
        assert!(!dispatched);
        assert!(sent.is_empty());

        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(
            counts
                .get("scroll_phase_cancel_failures")
                .and_then(Value::as_u64),
            Some(1),
            "{counts:?}"
        );
        assert_eq!(
            counts
                .get("scroll_phase_cancellations")
                .and_then(Value::as_u64),
            None,
            "{counts:?}"
        );

        let dispatched_both = dispatch_cancel_events(
            true,
            || Some("cancel"),
            || Some("teardown"),
            |cancel, teardown| {
                sent.push((*cancel, teardown.copied()));
                true
            },
            &[],
        );
        assert!(dispatched_both);
        assert_eq!(sent, vec![("cancel", Some("teardown"))]);

        let mut teardown_built = false;
        let dispatched_scroll_only = dispatch_cancel_events(
            false,
            || Some("cancel"),
            || {
                teardown_built = true;
                Some("teardown")
            },
            |cancel, teardown| {
                sent.push((*cancel, teardown.copied()));
                true
            },
            &[],
        );
        assert!(dispatched_scroll_only);
        assert!(!teardown_built);
        assert_eq!(sent, vec![("cancel", Some("teardown")), ("cancel", None)]);

        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(
            counts
                .get("scroll_phase_cancellations")
                .and_then(Value::as_u64),
            Some(2),
            "{counts:?}"
        );
        assert_eq!(
            counts
                .get("scroll_phase_cancel_failures")
                .and_then(Value::as_u64),
            None,
            "{counts:?}"
        );
    }

    #[test]
    fn counts_named_for_a_cancel_are_taken_only_when_it_is_sent() {
        use serde_json::Value;

        let _started = crate::telemetry::test_client::start_isolated(true);
        let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        let retouch = &["scroll_phase_retouch_cancellations"];

        assert!(!dispatch_cancel_events(
            true,
            || None::<&str>,
            || Some("teardown"),
            |_, _| true,
            retouch,
        ));
        assert!(!dispatch_cancel_events(
            true,
            || Some("cancel"),
            || None,
            |_, _| true,
            retouch,
        ));
        assert!(!dispatch_cancel_events(
            true,
            || Some("cancel"),
            || Some("teardown"),
            |_, _| false,
            retouch,
        ));
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(
            counts
                .get("scroll_phase_retouch_cancellations")
                .and_then(Value::as_u64),
            None,
            "{counts:?}"
        );

        assert!(dispatch_cancel_events(
            true,
            || Some("cancel"),
            || Some("teardown"),
            |_, _| true,
            retouch,
        ));
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(
            counts
                .get("scroll_phase_retouch_cancellations")
                .and_then(Value::as_u64),
            Some(1),
            "{counts:?}"
        );
        assert_eq!(
            counts
                .get("scroll_phase_cancellations")
                .and_then(Value::as_u64),
            Some(1),
            "{counts:?}"
        );
    }

    #[test]
    fn resting_touch_without_motion_leaves_no_gesture_behind() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(ScrollEventKind::MayBegin, None, Some(PAGE_A.window), 1.0),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Cancelled, None, Some(PAGE_A.window), 1.2),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), None);
        assert_eq!(guard.latched(), None);
        assert_eq!(guard.cooldown_target(1.2), None);
        assert_eq!(
            guard.on_scroll(ScrollEventKind::MayBegin, None, Some(PAGE_A.window), 1.25),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.26,
            ),
            PhaseAction::Pass
        );
    }

    #[test]
    fn stationary_after_a_latch_keeping_cancel_rearms_the_same_view_without_hit_testing() {
        let mut guard = ScrollPhaseGuard::default();
        guard.on_scroll(
            ScrollEventKind::Began,
            Some(PAGE_A),
            Some(PAGE_A.window),
            1.0,
        );
        assert_eq!(
            guard.on_cancel_window(PAGE_A.window, true, 1.01),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.active(), None);
        assert_eq!(guard.latched(), Some(PAGE_A));
        assert!(!guard.needs_target_lookup(ScrollEventKind::Stationary, Some(PAGE_A.window)));
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Stationary, None, Some(PAGE_A.window), 1.02),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_A));
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.03),
            PhaseAction::Pass
        );
        assert_eq!(guard.cooldown_target(1.03), Some(PAGE_A));
    }
}
