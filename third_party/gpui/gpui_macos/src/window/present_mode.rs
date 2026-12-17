use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};

const DIRECT_PRESENT_ENV: &str = "ARDIA_GPUI_DIRECT_PRESENT";
pub(super) const BURST_WINDOW: Duration = Duration::from_millis(24);
pub(super) const DETACH_AFTER: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Presentation {
    IdleDetached,
    AnimatedDisplayLink,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FrameRoute {
    Direct,
    DisplayLink,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Detach {
    Now,
    After(Duration),
    Never,
}

#[derive(Debug)]
pub(super) struct PresentMode {
    direct: bool,
    presentation: Presentation,
    last_discrete: Option<Instant>,
    last_link_activity: Option<Instant>,
    escalations: u64,
    direct_frames: u64,
}

impl Default for PresentMode {
    fn default() -> Self {
        Self::new(direct_present_enabled())
    }
}

fn direct_present_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED
        .get_or_init(|| allows_direct_present(std::env::var(DIRECT_PRESENT_ENV).ok().as_deref()))
}

fn allows_direct_present(value: Option<&str>) -> bool {
    !matches!(value.map(str::trim), Some("0" | "false" | "off" | "no"))
}

impl PresentMode {
    pub(super) fn new(direct: bool) -> Self {
        Self {
            direct,
            presentation: if direct {
                Presentation::IdleDetached
            } else {
                Presentation::AnimatedDisplayLink
            },
            last_discrete: None,
            last_link_activity: None,
            escalations: 0,
            direct_frames: 0,
        }
    }

    pub(super) fn is_direct(&self) -> bool {
        self.direct
    }

    pub(super) fn presentation(&self) -> Presentation {
        self.presentation
    }

    pub(super) fn wants_link(&self) -> bool {
        self.presentation == Presentation::AnimatedDisplayLink
    }

    pub(super) fn on_wake(&mut self, now: Instant) -> FrameRoute {
        if self.wants_link() {
            self.last_link_activity = Some(now);
            return FrameRoute::DisplayLink;
        }
        if self
            .last_discrete
            .is_some_and(|last| now.saturating_duration_since(last) < BURST_WINDOW)
        {
            self.escalate(now);
            return FrameRoute::DisplayLink;
        }
        FrameRoute::Direct
    }

    pub(super) fn after_discrete_frame(&mut self, wants_more: bool, now: Instant) -> FrameRoute {
        if !self.direct {
            return FrameRoute::DisplayLink;
        }
        if self.presentation == Presentation::IdleDetached {
            self.direct_frames += 1;
            self.last_discrete = Some(now);
        }
        if wants_more {
            self.escalate(now);
        }
        if self.wants_link() {
            FrameRoute::DisplayLink
        } else {
            FrameRoute::Direct
        }
    }

    pub(super) fn wake_commit_yield(&self, link_yield: Duration) -> Option<Duration> {
        (!self.direct || self.wants_link()).then_some(link_yield)
    }

    pub(super) fn note_link_frame(&mut self, now: Instant) {
        self.last_link_activity = Some(now);
    }

    pub(super) fn detach_due(&self, link_idle: bool, now: Instant) -> Detach {
        if !self.direct || !self.wants_link() {
            return Detach::Never;
        }
        if !link_idle {
            return Detach::After(DETACH_AFTER);
        }
        let idle_for = self
            .last_link_activity
            .map_or(DETACH_AFTER, |last| now.saturating_duration_since(last));
        if idle_for >= DETACH_AFTER {
            Detach::Now
        } else {
            Detach::After(DETACH_AFTER - idle_for)
        }
    }

    pub(super) fn finish_gesture(&mut self, has_work: bool) -> bool {
        if !self.direct || has_work {
            return true;
        }
        self.detached();
        self.last_discrete = None;
        false
    }

    pub(super) fn detached(&mut self) {
        if self.direct {
            self.presentation = Presentation::IdleDetached;
            self.last_link_activity = None;
        }
    }

    pub(super) fn debug_state(&self) -> serde_json::Value {
        serde_json::json!({
            "direct_present": self.direct,
            "presentation": match self.presentation() {
                Presentation::IdleDetached => "idle_detached",
                Presentation::AnimatedDisplayLink => "animated_display_link",
            },
            "direct_frames": self.direct_frames,
            "escalations": self.escalations,
        })
    }

    fn escalate(&mut self, now: Instant) {
        if self.presentation == Presentation::IdleDetached {
            self.escalations += 1;
        }
        self.presentation = Presentation::AnimatedDisplayLink;
        self.last_link_activity = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    #[test]
    fn idle_gestures_retire_burst_state_without_reattaching() {
        let now = Instant::now();
        let mut mode = PresentMode::new(true);
        assert_eq!(
            mode.after_discrete_frame(true, now),
            FrameRoute::DisplayLink
        );
        assert!(mode.finish_gesture(true));
        assert!(mode.wants_link());
        assert!(!mode.finish_gesture(false));
        assert!(!mode.wants_link());
        assert_eq!(mode.on_wake(now), FrameRoute::Direct);
        assert!(PresentMode::new(false).finish_gesture(false));
    }

    #[test]
    fn direct_present_is_on_unless_switched_off() {
        assert!(allows_direct_present(None));
        assert!(allows_direct_present(Some("1")));
        assert!(allows_direct_present(Some("")));
        for off in ["0", " 0 ", "false", "off", "no"] {
            assert!(!allows_direct_present(Some(off)), "{off:?}");
        }
    }

    #[test]
    fn the_kill_switch_keeps_the_display_link_attached_forever() {
        let start = Instant::now();
        let mut mode = PresentMode::new(false);
        assert_eq!(mode.presentation(), Presentation::AnimatedDisplayLink);
        assert!(mode.wants_link());
        assert_eq!(mode.on_wake(start), FrameRoute::DisplayLink);
        assert_eq!(
            mode.after_discrete_frame(false, start + ms(500)),
            FrameRoute::DisplayLink
        );
        assert_eq!(mode.detach_due(true, start + ms(10_000)), Detach::Never);
        mode.detached();
        assert!(mode.wants_link());
    }

    #[test]
    fn an_idle_window_presents_a_discrete_frame_directly_and_stays_detached() {
        let start = Instant::now();
        let mut mode = PresentMode::new(true);
        assert_eq!(mode.presentation(), Presentation::IdleDetached);
        assert_eq!(mode.on_wake(start), FrameRoute::Direct);
        assert_eq!(mode.after_discrete_frame(false, start), FrameRoute::Direct);
        assert_eq!(mode.presentation(), Presentation::IdleDetached);
        assert_eq!(mode.on_wake(start + ms(200)), FrameRoute::Direct);
        assert_eq!(mode.detach_due(true, start + ms(500)), Detach::Never);
    }

    #[test]
    fn a_frame_that_still_wants_more_escalates_to_the_display_link() {
        let start = Instant::now();
        let mut mode = PresentMode::new(true);
        assert_eq!(mode.on_wake(start), FrameRoute::Direct);
        assert_eq!(
            mode.after_discrete_frame(true, start),
            FrameRoute::DisplayLink
        );
        assert_eq!(mode.presentation(), Presentation::AnimatedDisplayLink);
        assert_eq!(mode.on_wake(start + ms(5)), FrameRoute::DisplayLink);
    }

    #[test]
    fn two_discrete_frames_within_the_burst_window_escalate() {
        let start = Instant::now();
        let mut mode = PresentMode::new(true);
        assert_eq!(mode.on_wake(start), FrameRoute::Direct);
        mode.after_discrete_frame(false, start);
        assert_eq!(mode.on_wake(start + BURST_WINDOW), FrameRoute::Direct);
        mode.after_discrete_frame(false, start + BURST_WINDOW);
        assert_eq!(
            mode.on_wake(start + BURST_WINDOW + ms(23)),
            FrameRoute::DisplayLink
        );
        assert_eq!(mode.presentation(), Presentation::AnimatedDisplayLink);
    }

    #[test]
    fn the_link_detaches_only_after_the_idle_hysteresis() {
        let start = Instant::now();
        let mut mode = PresentMode::new(true);
        mode.after_discrete_frame(true, start);
        assert_eq!(
            mode.detach_due(false, start + ms(500)),
            Detach::After(DETACH_AFTER)
        );
        mode.note_link_frame(start + ms(40));
        assert_eq!(
            mode.detach_due(true, start + ms(100)),
            Detach::After(ms(40))
        );
        assert_eq!(mode.on_wake(start + ms(120)), FrameRoute::DisplayLink);
        assert_eq!(
            mode.detach_due(true, start + ms(200)),
            Detach::After(ms(20))
        );
        assert_eq!(mode.detach_due(true, start + ms(220)), Detach::Now);
        mode.detached();
        assert_eq!(mode.presentation(), Presentation::IdleDetached);
        assert_eq!(mode.detach_due(true, start + ms(400)), Detach::Never);
        assert_eq!(mode.on_wake(start + ms(400)), FrameRoute::Direct);
    }

    #[test]
    fn a_woken_view_commits_without_yielding_only_while_presenting_directly() {
        let start = Instant::now();
        let link_yield = ms(7);
        let mut mode = PresentMode::new(true);
        assert_eq!(mode.wake_commit_yield(link_yield), None);
        mode.after_discrete_frame(true, start);
        assert_eq!(mode.wake_commit_yield(link_yield), Some(link_yield));
        mode.detached();
        assert_eq!(mode.wake_commit_yield(link_yield), None);
        assert_eq!(
            PresentMode::new(false).wake_commit_yield(link_yield),
            Some(link_yield)
        );
    }

    #[test]
    fn a_link_frame_does_not_count_toward_a_later_burst() {
        let start = Instant::now();
        let mut mode = PresentMode::new(true);
        mode.after_discrete_frame(true, start);
        mode.after_discrete_frame(false, start + ms(50));
        mode.detached();
        assert_eq!(mode.on_wake(start + ms(60)), FrameRoute::Direct);
    }
}
