//! The presentation session: which page is up, which transition is playing, when `/Dur` advances
//! and when the HUD hides. A pure, clock-free machine in the shape of `media::machine`: one
//! `step` takes the state and one event at an absolute `now_ms`, and returns the effects to
//! perform. No clock, thread, file or platform type is touched here.
//!
//! The timings are the standard's, not a platform's:
//!
//! * `/Dur` belongs to the page being *displayed*, so its timer starts when the page is fully
//!   visible (after the incoming transition), never during `WaitingReady` or `Transitioning`.
//! * The transition into a page is that page's `/Trans`; a page with none is a cut.
//! * Any manual navigation cancels the pending timer, and an in-flight transition is finalised
//!   to its target first, so no timer outlives the page it was armed for.

use crate::action::NamedAction;
use crate::transition::{NonFullScreenPageMode, PagePresentation, PageTransition, TransitionStyle};
use std::collections::BTreeSet;

/// The page count, the viewer's policy (loop, Reduce Motion) and two timings, injected at
/// construction so a host and its tests drive the same code with another budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresentationConfig {
    pub page_count: usize,
    /// The platform's Reduce Motion preference at entry; `SetReducedMotion` changes it later.
    pub reduced_motion: bool,
    /// A viewer preference, never a document property: no PDF says "loop".
    pub loop_at_end: bool,
    /// How long the old page stays up while the new one is prepared before the transition runs
    /// anyway (the page never blanks).
    pub hold_ready_ms: u64,
    /// The HUD's own auto-hide, from `DESIGN.md`.
    pub hud_hide_ms: u64,
}

impl Default for PresentationConfig {
    fn default() -> Self {
        Self { page_count: 0, reduced_motion: false, loop_at_end: false, hold_ready_ms: 150, hud_hide_ms: 2500 }
    }
}

/// What the presentation is doing. `current_page()` is the page on screen: the old one while
/// waiting for a page's texture, and the target once a transition has finished.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PresentationPhase {
    Inactive,
    /// The target's texture is not resident yet: the old page stays up until `PageReady` or the
    /// 150 ms deadline.
    WaitingReady { from: usize, to: usize, transition: PageTransition, deadline_ms: u64 },
    Transitioning { from: usize, to: usize, transition: PageTransition, started_ms: u64, duration_ms: u64 },
    /// Fully visible. The `/Dur` hold, when there is one, is armed here and nowhere else.
    Displaying { page: usize, auto_advance_at_ms: Option<u64>, auto_advance_started_ms: Option<u64>, auto_advance_duration_ms: Option<u64> },
}

/// One input. Navigation and named actions are the person's; `PageReady` and `Tick` are the
/// host's.
#[derive(Clone, Debug, PartialEq)]
pub enum PresentationEvent {
    Enter { page: usize },
    Exit,
    Next,
    Prev,
    First,
    Last,
    GoTo { page: usize, use_transition: bool },
    Named(NamedAction),
    PageReady { page: usize },
    TogglePause,
    SetPaused(bool),
    PointerMoved,
    HudHover(bool),
    SetReducedMotion(bool),
    Tick,
}

/// What the host performs. `WakeAt` asks for one timer; the host folds several into its earliest.
#[derive(Clone, Debug, PartialEq)]
pub enum PresentationEffect {
    EnterFullScreen,
    ExitFullScreen { restore_page_mode: Option<NonFullScreenPageMode> },
    /// Render the page's texture for the transition; never draw it partially before it is ready.
    PreRender { page: usize },
    StartTransition { from: usize, to: usize, transition: PageTransition },
    SnapToPage { page: usize },
    FinishTransition { page: usize },
    HudVisible(bool),
    WakeAt { ms: u64 },
    /// Print, Back or Forward: the tab's own history and the system print dialog, not a page.
    ExternalNamed(NamedAction),
}

/// A presentation session.
pub struct Presentation {
    config: PresentationConfig,
    pages: Vec<PagePresentation>,
    non_full_screen_page_mode: Option<NonFullScreenPageMode>,
    phase: PresentationPhase,
    current: usize,
    paused: bool,
    reduced_motion: bool,
    ready: BTreeSet<usize>,
    hud_visible: bool,
    hud_hovered: bool,
    hud_hide_at: Option<u64>,
    /// The hold left when paused; `None` while running (or before a hold is armed).
    paused_hold_ms: Option<u64>,
    now: u64,
}

impl Presentation {
    pub fn new(config: PresentationConfig, pages: Vec<PagePresentation>, non_full_screen_page_mode: Option<NonFullScreenPageMode>) -> Self {
        let reduced_motion = config.reduced_motion;
        Self {
            config,
            pages,
            non_full_screen_page_mode,
            phase: PresentationPhase::Inactive,
            current: 0,
            // DESIGN.md: under Reduce Motion loops stop, so an entry does not auto-advance until
            // the person presses Play.
            paused: reduced_motion,
            reduced_motion,
            ready: BTreeSet::new(),
            hud_visible: false,
            hud_hovered: false,
            hud_hide_at: None,
            paused_hold_ms: None,
            now: 0,
        }
    }

    // ---- Queries ----

    pub fn phase(&self) -> &PresentationPhase {
        &self.phase
    }

    pub fn is_active(&self) -> bool {
        self.phase != PresentationPhase::Inactive
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn hud_visible(&self) -> bool {
        self.hud_visible
    }

    pub fn current_page(&self) -> usize {
        self.current
    }

    pub fn page_presentation(&self, page: usize) -> Option<&PagePresentation> {
        if page < self.config.page_count { self.pages.get(page) } else { None }
    }

    /// Whether the displayed page has a `/Dur` hold (armed, or paused before/during it).
    pub fn has_auto_advance(&self) -> bool {
        if matches!(self.phase, PresentationPhase::Displaying { auto_advance_duration_ms: Some(_), .. }) {
            return true;
        }
        matches!(self.phase, PresentationPhase::Displaying { .. })
            && self.next_target().is_some()
            && self.pages.get(self.current).and_then(|p| p.duration_secs()).is_some()
    }

    /// Where the displayed page's `/Dur` hold is, 0..=1 (elapsed fraction); `None` without a hold.
    pub fn auto_advance_progress(&self, now_ms: u64) -> Option<f32> {
        let PresentationPhase::Displaying { auto_advance_at_ms, auto_advance_duration_ms, .. } = self.phase else { return None };
        let total = auto_advance_duration_ms?;
        if total == 0 {
            return Some(1.0);
        }
        let remaining = match self.paused_hold_ms {
            Some(rem) => rem,
            None => auto_advance_at_ms?.saturating_sub(now_ms),
        };
        let elapsed = total.saturating_sub(remaining);
        Some((elapsed as f32 / total as f32).clamp(0.0, 1.0))
    }

    /// Where the in-flight transition is, 0..=1; `None` when none is playing.
    pub fn transition_progress(&self, now_ms: u64) -> Option<f32> {
        let PresentationPhase::Transitioning { started_ms, duration_ms, .. } = self.phase else { return None };
        if duration_ms == 0 {
            return Some(1.0);
        }
        let elapsed = now_ms.saturating_sub(started_ms);
        Some((elapsed as f32 / duration_ms as f32).clamp(0.0, 1.0))
    }

    // ---- Ready pages ----

    pub fn mark_ready(&mut self, page: usize) {
        if page < self.config.page_count {
            self.ready.insert(page);
        }
    }

    pub fn evict_ready(&mut self, page: usize) {
        self.ready.remove(&page);
    }

    // ---- The machine ----

    pub fn step(&mut self, event: PresentationEvent, now_ms: u64) -> Vec<PresentationEffect> {
        // A host clock that jumps backwards cannot rewind state; all arithmetic saturates.
        self.now = self.now.max(now_ms);
        let now = self.now;
        let mut fx = Vec::new();
        match event {
            PresentationEvent::Enter { page } => self.enter(page, now, &mut fx),
            PresentationEvent::Exit => self.exit(&mut fx),
            PresentationEvent::Next => {
                if let Some(to) = self.next_target() {
                    self.navigate(to, true, now, &mut fx);
                }
            }
            PresentationEvent::Prev => self.navigate(self.current.saturating_sub(1), true, now, &mut fx),
            PresentationEvent::First => self.navigate(0, true, now, &mut fx),
            PresentationEvent::Last => {
                if self.config.page_count > 0 {
                    self.navigate(self.config.page_count - 1, true, now, &mut fx);
                }
            }
            PresentationEvent::GoTo { page, use_transition } => self.navigate(page, use_transition, now, &mut fx),
            PresentationEvent::Named(action) => self.named(action, now, &mut fx),
            PresentationEvent::PageReady { page } => self.page_ready(page, now, &mut fx),
            PresentationEvent::TogglePause => {
                let paused = !self.paused;
                self.set_paused(paused, now, &mut fx);
            }
            PresentationEvent::SetPaused(paused) => self.set_paused(paused, now, &mut fx),
            PresentationEvent::PointerMoved => self.pointer_moved(now, &mut fx),
            PresentationEvent::HudHover(hovered) => self.hud_hover(hovered, now, &mut fx),
            PresentationEvent::SetReducedMotion(reduced) => self.set_reduced_motion(reduced, now, &mut fx),
            PresentationEvent::Tick => self.tick(now, &mut fx),
        }
        fx
    }

    fn count(&self) -> usize {
        self.config.page_count
    }

    /// The page an automatic advance goes to: the next one, or page 0 when looping (never under
    /// Reduce Motion, never for a single page).
    fn next_target(&self) -> Option<usize> {
        if self.count() == 0 {
            return None;
        }
        if self.current + 1 < self.count() {
            return Some(self.current + 1);
        }
        (self.config.loop_at_end && self.count() > 1 && !self.reduced_motion).then_some(0)
    }

    fn enter(&mut self, page: usize, now: u64, fx: &mut Vec<PresentationEffect>) {
        if self.count() == 0 {
            return;
        }
        self.current = page.min(self.count() - 1);
        self.paused = self.reduced_motion;
        self.paused_hold_ms = None;
        self.set_displaying(self.current);
        fx.push(PresentationEffect::EnterFullScreen);
        fx.push(PresentationEffect::SnapToPage { page: self.current });
        if self.current + 1 < self.count() {
            fx.push(PresentationEffect::PreRender { page: self.current + 1 });
        }
        // "presentation starts the timer with the HUD visible" (the UX note).
        self.show_hud(fx);
        if !self.hud_hovered {
            self.schedule_hide(now, fx);
        }
        if !self.paused {
            self.arm_hold(now, fx);
        }
    }

    fn exit(&mut self, fx: &mut Vec<PresentationEffect>) {
        if self.phase == PresentationPhase::Inactive {
            return;
        }
        self.phase = PresentationPhase::Inactive;
        self.clear_timer();
        if self.hud_visible {
            self.hud_visible = false;
            self.hud_hide_at = None;
            fx.push(PresentationEffect::HudVisible(false));
        }
        fx.push(PresentationEffect::ExitFullScreen { restore_page_mode: self.non_full_screen_page_mode });
    }

    fn named(&mut self, action: NamedAction, now: u64, fx: &mut Vec<PresentationEffect>) {
        if let Some(page) = action.target_page(self.current, self.count()) {
            self.navigate(page, true, now, fx);
            return;
        }
        // Print and the tab's own history are the host's; a name this build doesn't do is
        // ignored, never a no-op page turn.
        if matches!(action, NamedAction::Print | NamedAction::GoBack | NamedAction::GoForward) {
            fx.push(PresentationEffect::ExternalNamed(action));
        }
    }

    /// Go to `target`, through its `/Trans`. The only place a transition or a cut begins.
    fn navigate(&mut self, target: usize, use_transition: bool, now: u64, fx: &mut Vec<PresentationEffect>) {
        if self.count() == 0 || !self.is_active() {
            return;
        }
        let target = target.min(self.count() - 1);
        // Finalise an in-flight transition to its destination (no old-page flash), or drop a
        // pending wait; either way the page on screen is known again.
        let mut finished = false;
        match self.phase {
            PresentationPhase::Transitioning { to, .. } => {
                self.current = to;
                self.set_displaying(to);
                fx.push(PresentationEffect::SnapToPage { page: to });
                finished = true;
            }
            // Dropping a wait returns to the page that was already up; its hold re-arms below.
            PresentationPhase::WaitingReady { .. } => {
                self.set_displaying(self.current);
                finished = true;
            }
            _ => {}
        }
        if target == self.current {
            // Already there: no transition and no timer reset. A finalised transition still needs
            // its own hold armed unless paused, since its page has only just become visible.
            if finished && !self.paused {
                self.arm_hold(now, fx);
            }
            return;
        }
        self.clear_timer();
        let spec = self.spec_for(target, use_transition);
        if spec.style == TransitionStyle::Replace || spec.duration_ms() == 0 {
            self.snap(target, now, fx);
        } else if self.ready.contains(&target) {
            self.begin_transition(self.current, target, spec, now, fx);
        } else {
            let deadline_ms = now.saturating_add(self.config.hold_ready_ms);
            self.phase = PresentationPhase::WaitingReady { from: self.current, to: target, transition: spec, deadline_ms };
            fx.push(PresentationEffect::PreRender { page: target });
            fx.push(PresentationEffect::WakeAt { ms: deadline_ms });
        }
    }

    /// The target's own `/Trans`, reduced if the platform asks, or a cut when `use_transition` is
    /// false (`/OpenAction`, a link that names no transition).
    fn spec_for(&self, page: usize, use_transition: bool) -> PageTransition {
        if !use_transition {
            return PageTransition::default();
        }
        self.pages.get(page).and_then(|p| p.transition).unwrap_or_default().effective(self.reduced_motion)
    }

    fn snap(&mut self, page: usize, now: u64, fx: &mut Vec<PresentationEffect>) {
        self.current = page;
        self.set_displaying(page);
        fx.push(PresentationEffect::SnapToPage { page });
        if page + 1 < self.count() {
            fx.push(PresentationEffect::PreRender { page: page + 1 });
        }
        if !self.paused {
            self.arm_hold(now, fx);
        }
    }

    fn begin_transition(&mut self, from: usize, to: usize, spec: PageTransition, now: u64, fx: &mut Vec<PresentationEffect>) {
        let duration_ms = spec.duration_ms();
        self.phase = PresentationPhase::Transitioning { from, to, transition: spec, started_ms: now, duration_ms };
        fx.push(PresentationEffect::StartTransition { from, to, transition: spec });
        fx.push(PresentationEffect::WakeAt { ms: now.saturating_add(duration_ms) });
    }

    fn finish(&mut self, page: usize, now: u64, fx: &mut Vec<PresentationEffect>) {
        self.current = page;
        self.set_displaying(page);
        fx.push(PresentationEffect::FinishTransition { page });
        if page + 1 < self.count() {
            fx.push(PresentationEffect::PreRender { page: page + 1 });
        }
        if !self.paused {
            self.arm_hold(now, fx);
        }
    }

    fn set_displaying(&mut self, page: usize) {
        self.phase = PresentationPhase::Displaying { page, auto_advance_at_ms: None, auto_advance_started_ms: None, auto_advance_duration_ms: None };
        self.paused_hold_ms = None;
    }

    fn page_ready(&mut self, page: usize, now: u64, fx: &mut Vec<PresentationEffect>) {
        self.mark_ready(page);
        if let PresentationPhase::WaitingReady { from, to, transition, .. } = self.phase
            && to == page
        {
            self.begin_transition(from, to, transition, now, fx);
        }
    }

    fn tick(&mut self, now: u64, fx: &mut Vec<PresentationEffect>) {
        if let PresentationPhase::WaitingReady { from, to, transition, deadline_ms } = self.phase
            && now >= deadline_ms
        {
            // The texture did not arrive in time: the old page is still up, so play the
            // transition anyway rather than blank.
            self.begin_transition(from, to, transition, now, fx);
        }
        if let PresentationPhase::Transitioning { to, started_ms, duration_ms, .. } = self.phase
            && now >= started_ms.saturating_add(duration_ms)
        {
            self.finish(to, now, fx);
        }
        if let PresentationPhase::Displaying { auto_advance_at_ms: Some(at), .. } = self.phase
            && !self.paused
            && now >= at
        {
            match self.next_target() {
                Some(to) => self.navigate(to, true, now, fx),
                None => self.clear_timer(),
            }
        }
        if self.hud_visible
            && !self.hud_hovered
            && let Some(at) = self.hud_hide_at
            && now >= at
        {
            self.hud_visible = false;
            self.hud_hide_at = None;
            fx.push(PresentationEffect::HudVisible(false));
        }
    }

    /// Arm the displayed page's `/Dur` hold, if it has one and there is somewhere to advance to.
    fn arm_hold(&mut self, now: u64, fx: &mut Vec<PresentationEffect>) {
        if self.next_target().is_none() {
            self.clear_timer();
            return;
        }
        let Some(secs) = self.pages.get(self.current).and_then(|p| p.duration_secs()) else {
            self.clear_timer();
            return;
        };
        let ms = (f64::from(secs) * 1000.0).round().clamp(0.0, 86_400_000.0) as u64;
        let at = now.saturating_add(ms);
        if let PresentationPhase::Displaying { auto_advance_at_ms, auto_advance_started_ms, auto_advance_duration_ms, .. } = &mut self.phase {
            *auto_advance_at_ms = Some(at);
            *auto_advance_started_ms = Some(now);
            *auto_advance_duration_ms = Some(ms);
        }
        fx.push(PresentationEffect::WakeAt { ms: at });
    }

    fn clear_timer(&mut self) {
        if let PresentationPhase::Displaying { auto_advance_at_ms, auto_advance_started_ms, auto_advance_duration_ms, .. } = &mut self.phase {
            *auto_advance_at_ms = None;
            *auto_advance_started_ms = None;
            *auto_advance_duration_ms = None;
        }
        self.paused_hold_ms = None;
    }

    fn set_paused(&mut self, paused: bool, now: u64, fx: &mut Vec<PresentationEffect>) {
        if self.paused == paused || !self.is_active() {
            return;
        }
        self.paused = paused;
        if paused {
            // Freeze the hold at its remaining time; `started_ms` is left alone so the progress
            // bar keeps its position on resume.
            if let PresentationPhase::Displaying { auto_advance_at_ms: Some(at), .. } = self.phase {
                self.paused_hold_ms = Some(at.saturating_sub(now));
                if let PresentationPhase::Displaying { auto_advance_at_ms, .. } = &mut self.phase {
                    *auto_advance_at_ms = None;
                }
            }
            return;
        }
        if !matches!(self.phase, PresentationPhase::Displaying { .. }) {
            return;
        }
        match self.paused_hold_ms.take() {
            // Resume from the remaining time, never a full restart.
            Some(remaining) => {
                let at = now.saturating_add(remaining);
                if let PresentationPhase::Displaying { auto_advance_at_ms, auto_advance_started_ms, auto_advance_duration_ms, .. } = &mut self.phase {
                    *auto_advance_at_ms = Some(at);
                    if let Some(total) = *auto_advance_duration_ms {
                        *auto_advance_started_ms = Some(now.saturating_sub(total.saturating_sub(remaining)));
                    }
                }
                fx.push(PresentationEffect::WakeAt { ms: at });
            }
            None => self.arm_hold(now, fx),
        }
    }

    fn set_reduced_motion(&mut self, reduced: bool, now: u64, fx: &mut Vec<PresentationEffect>) {
        if self.reduced_motion == reduced {
            return;
        }
        self.reduced_motion = reduced;
        if !reduced {
            return;
        }
        // Turning it on mid-flight cuts to the target; travel or scale must not continue. A page
        // still being prepared is played as the short fade instead.
        match self.phase {
            PresentationPhase::Transitioning { to, .. } => {
                self.current = to;
                self.set_displaying(to);
                fx.push(PresentationEffect::SnapToPage { page: to });
                if !self.paused {
                    self.arm_hold(now, fx);
                }
            }
            PresentationPhase::WaitingReady { from, to, transition, deadline_ms } => {
                self.phase = PresentationPhase::WaitingReady { from, to, transition: transition.effective(true), deadline_ms };
            }
            _ => {}
        }
    }

    fn pointer_moved(&mut self, now: u64, fx: &mut Vec<PresentationEffect>) {
        if !self.is_active() {
            return;
        }
        self.show_hud(fx);
        if !self.hud_hovered {
            self.schedule_hide(now, fx);
        }
    }

    fn hud_hover(&mut self, hovered: bool, now: u64, fx: &mut Vec<PresentationEffect>) {
        if self.hud_hovered == hovered || !self.is_active() {
            return;
        }
        self.hud_hovered = hovered;
        if hovered {
            self.hud_hide_at = None;
        } else if self.hud_visible {
            self.schedule_hide(now, fx);
        }
    }

    fn show_hud(&mut self, fx: &mut Vec<PresentationEffect>) {
        if !self.hud_visible {
            self.hud_visible = true;
            self.hud_hide_at = None;
            fx.push(PresentationEffect::HudVisible(true));
        }
    }

    fn schedule_hide(&mut self, now: u64, fx: &mut Vec<PresentationEffect>) {
        if self.config.hud_hide_ms == 0 {
            return;
        }
        let at = now.saturating_add(self.config.hud_hide_ms);
        self.hud_hide_at = Some(at);
        fx.push(PresentationEffect::WakeAt { ms: at });
    }
}