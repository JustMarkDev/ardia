use std::collections::HashMap;
use std::time::{Duration, Instant};

use ardia_state::TabId;
use ardia_state::model::PageEngine;
use ardia_state::unread::Unread;
use ardia_theme::motion::CubicBezier;

use crate::host_data::CaptureBadge;
use crate::primitives::favicon::Favicon;
use crate::sidebar::motion_clock;

pub const BADGE_MS: u64 = ardia_theme::motion::duration::BASE.as_millis() as u64;
pub const MUTE_SWAP_MS: u64 = BADGE_MS;
pub const BADGE_SCALE_FROM: f32 = 0.72;
pub const SWAP_SCALE_FROM: f32 = 0.76;
pub const BADGE_CURVE: CubicBezier = CubicBezier::EMIL_EASE_OUT;

#[derive(Clone, Copy, Debug)]
struct Presence {
    on: bool,
    at: Instant,
    settled: bool,
}

impl Presence {
    fn settled(on: bool, now: Instant) -> Self {
        Self {
            on,
            at: now,
            settled: true,
        }
    }

    fn value(&mut self, now: Instant, still: bool) -> (f32, bool) {
        if self.settled || still {
            self.settled = true;
            return (if self.on { 1.0 } else { 0.0 }, false);
        }
        let elapsed = now.saturating_duration_since(self.at);
        let dur = Duration::from_millis(BADGE_MS);
        if elapsed >= dur {
            self.settled = true;
            return (if self.on { 1.0 } else { 0.0 }, false);
        }
        let t = elapsed.as_secs_f64() / dur.as_secs_f64();
        let eased = BADGE_CURVE.ease(t.clamp(0.0, 1.0)) as f32;
        (if self.on { eased } else { 1.0 - eased }, true)
    }

    fn observe(&mut self, want: bool, now: Instant, still: bool) -> (f32, bool, Option<Instant>) {
        if self.on != want {
            if still {
                *self = Self::settled(want, now);
                return (if want { 1.0 } else { 0.0 }, false, None);
            }
            let (current, moving) = self.value(now, false);
            let dur = Duration::from_millis(BADGE_MS);
            let elapsed = if moving {
                let target = if want { current } else { 1.0 - current };
                dur.mul_f32(BADGE_CURVE.invert(f64::from(target)) as f32)
            } else {
                Duration::ZERO
            };
            self.on = want;
            self.at = now - elapsed;
            self.settled = false;
            let (value, now_moving) = self.value(now, false);
            let until = now_moving.then(|| self.at + dur);
            return (value, now_moving, until);
        }
        let (value, moving) = self.value(now, still);
        let until = moving.then(|| self.at + Duration::from_millis(BADGE_MS));
        (value, moving, until)
    }
}

#[derive(Clone, Copy, Debug)]
struct SpeakerState {
    presence: Presence,
    muted: bool,
    swap_at: Option<Instant>,
}

#[derive(Clone, Copy, Debug)]
struct CaptureState {
    presence: Presence,
    badge: Option<CaptureBadge>,
}

#[derive(Clone, Debug)]
struct UnreadState {
    presence: Presence,
    unread: Option<Unread>,
}

#[derive(Clone, Debug)]
struct PeekMarkState {
    presence: Presence,
    favicon: Option<Favicon>,
}

#[derive(Clone, Copy, Debug)]
struct EngineMarkState {
    presence: Presence,
    engine: Option<PageEngine>,
}

#[derive(Default)]
struct TabBadges {
    moving_until: Option<Instant>,
    speaker: Option<SpeakerState>,
    pip: Option<Presence>,
    capture: Option<CaptureState>,
    loading: Option<Presence>,
    unread: Option<UnreadState>,
    peek_mark: Option<PeekMarkState>,
    engine_mark: Option<EngineMarkState>,
}

impl TabBadges {
    fn note_moving(&mut self, until: Option<Instant>) {
        if let Some(end) = until {
            self.moving_until = Some(match self.moving_until {
                Some(prev) => prev.max(end),
                None => end,
            });
        }
    }
}

#[derive(Default)]
struct WindowBadges {
    moving_until: Option<Instant>,
    tabs: HashMap<TabId, TabBadges>,
}

impl WindowBadges {
    fn note_moving(&mut self, tab: &TabId, until: Option<Instant>) {
        if let Some(end) = until {
            self.moving_until = Some(match self.moving_until {
                Some(prev) => prev.max(end),
                None => end,
            });
            if let Some(tb) = self.tabs.get_mut(tab) {
                tb.note_moving(Some(end));
            }
        }
    }

    fn tab_mut(&mut self, tab: &TabId) -> &mut TabBadges {
        if !self.tabs.contains_key(tab) {
            self.tabs.insert(tab.clone(), TabBadges::default());
        }
        self.tabs.get_mut(tab).expect("inserted")
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpeakerFrame {
    pub presence: f32,
    pub muted: bool,
    pub swap: f32,
    pub moving: bool,
}

impl SpeakerFrame {
    pub fn visible(self) -> bool {
        self.presence > 0.001 || self.moving
    }

    pub fn scale(self) -> f32 {
        BADGE_SCALE_FROM + (1.0 - BADGE_SCALE_FROM) * self.presence
    }

    pub fn incoming_scale(self) -> f32 {
        SWAP_SCALE_FROM + (1.0 - SWAP_SCALE_FROM) * self.swap
    }

    pub fn outgoing_scale(self) -> f32 {
        SWAP_SCALE_FROM + (1.0 - SWAP_SCALE_FROM) * (1.0 - self.swap)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PipFrame {
    pub presence: f32,
    pub moving: bool,
}

impl PipFrame {
    pub fn visible(self) -> bool {
        self.presence > 0.001 || self.moving
    }

    pub fn scale(self) -> f32 {
        BADGE_SCALE_FROM + (1.0 - BADGE_SCALE_FROM) * self.presence
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaptureFrame {
    pub active: bool,
    pub presence: f32,
    pub badge: Option<CaptureBadge>,
    pub moving: bool,
}

impl CaptureFrame {
    pub fn visible(self) -> bool {
        self.badge.is_some() && (self.presence > 0.001 || self.moving)
    }

    pub fn scale(self) -> f32 {
        BADGE_SCALE_FROM + (1.0 - BADGE_SCALE_FROM) * self.presence
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoadingFrame {
    pub presence: f32,
    pub moving: bool,
}

impl LoadingFrame {
    pub fn visible(self) -> bool {
        self.presence > 0.001 || self.moving
    }

    pub fn scale(self) -> f32 {
        BADGE_SCALE_FROM + (1.0 - BADGE_SCALE_FROM) * self.presence
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct UnreadFrame {
    pub presence: f32,
    pub unread: Option<Unread>,
    pub moving: bool,
}

impl UnreadFrame {
    pub fn visible(&self) -> bool {
        self.unread.is_some() && (self.presence > 0.001 || self.moving)
    }

    pub fn scale(&self) -> f32 {
        BADGE_SCALE_FROM + (1.0 - BADGE_SCALE_FROM) * self.presence
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PeekMarkFrame {
    pub presence: f32,
    pub favicon: Option<Favicon>,
    pub moving: bool,
}

impl PeekMarkFrame {
    pub fn visible(&self) -> bool {
        self.favicon.is_some() && (self.presence > 0.001 || self.moving)
    }

    pub fn scale(&self) -> f32 {
        BADGE_SCALE_FROM + (1.0 - BADGE_SCALE_FROM) * self.presence
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EngineMarkFrame {
    pub presence: f32,
    pub engine: Option<PageEngine>,
    pub moving: bool,
}

impl EngineMarkFrame {
    pub fn visible(self) -> bool {
        self.engine.is_some() && (self.presence > 0.001 || self.moving)
    }

    pub fn scale(self) -> f32 {
        BADGE_SCALE_FROM + (1.0 - BADGE_SCALE_FROM) * self.presence
    }
}

crate::window::forget::window_state! {
    static BADGES: HashMap<String, WindowBadges>;
}

fn with_window<R>(window: &str, f: impl FnOnce(&mut WindowBadges) -> R) -> R {
    BADGES.with(|cell| {
        let mut map = cell.borrow_mut();
        if let Some(entry) = map.get_mut(window) {
            f(entry)
        } else {
            let entry = map.entry(window.to_owned()).or_default();
            f(entry)
        }
    })
}

pub fn forget_tabs(window: &str, closed: &[TabId]) {
    if closed.is_empty() {
        return;
    }
    BADGES.with(|m| {
        let mut map = m.borrow_mut();
        let Some(wb) = map.get_mut(window) else {
            return;
        };
        for tab in closed {
            wb.tabs.remove(tab);
        }
        if wb.tabs.is_empty() {
            map.remove(window);
        }
    });
}

pub fn retain_tabs(window: &str, alive: impl Fn(&TabId) -> bool) {
    BADGES.with(|m| {
        let mut map = m.borrow_mut();
        let Some(wb) = map.get_mut(window) else {
            return;
        };
        wb.tabs.retain(|tab, _| alive(tab));
        if wb.tabs.is_empty() {
            map.remove(window);
        }
    });
}

pub fn in_motion(window: &str) -> bool {
    if motion_clock::still() {
        return false;
    }
    let now = motion_clock::now();
    BADGES.with(|cell| {
        let mut map = cell.borrow_mut();
        let Some(entry) = map.get_mut(window) else {
            return false;
        };
        match entry.moving_until {
            Some(until) if now < until => true,
            Some(_) => {
                entry.moving_until = None;
                false
            }
            None => false,
        }
    })
}

pub fn tab_in_motion(window: &str, tab: &TabId) -> bool {
    if motion_clock::still() {
        return false;
    }
    let now = motion_clock::now();
    BADGES.with(|cell| {
        let mut map = cell.borrow_mut();
        let Some(entry) = map.get_mut(window) else {
            return false;
        };
        match entry.moving_until {
            Some(until) if now < until => {}
            Some(_) => {
                entry.moving_until = None;
                return false;
            }
            None => return false,
        }
        let Some(tb) = entry.tabs.get_mut(tab) else {
            return false;
        };
        match tb.moving_until {
            Some(until) if now < until => true,
            Some(_) => {
                tb.moving_until = None;
                false
            }
            None => false,
        }
    })
}

pub fn speaker(window: &str, tab: &TabId, shown: bool, muted: bool) -> SpeakerFrame {
    let now = motion_clock::now();
    let still = motion_clock::still();
    with_window(window, |wb| {
        let slot = &mut wb.tab_mut(tab).speaker;
        let state = slot.get_or_insert_with(|| SpeakerState {
            presence: Presence::settled(shown, now),
            muted,
            swap_at: None,
        });
        let was_visible = state.presence.on;
        let (presence, pres_moving, pres_until) = state.presence.observe(shown, now, still);
        if shown && state.muted != muted {
            let dur = Duration::from_millis(MUTE_SWAP_MS);
            let current_swap = state.swap_at.and_then(|at| {
                let elapsed = now.saturating_duration_since(at);
                (elapsed < dur).then(|| {
                    let t = elapsed.as_secs_f64() / dur.as_secs_f64();
                    BADGE_CURVE.ease(t.clamp(0.0, 1.0)) as f32
                })
            });
            state.muted = muted;
            state.swap_at = if still || !was_visible {
                None
            } else if let Some(s) = current_swap {
                let elapsed = dur.mul_f32(BADGE_CURVE.invert(f64::from(1.0 - s)) as f32);
                Some(now - elapsed)
            } else {
                Some(now)
            };
        }
        let (swap, swap_moving, swap_until) = match state.swap_at {
            Some(at) if !still => {
                let dur = Duration::from_millis(MUTE_SWAP_MS);
                let elapsed = now.saturating_duration_since(at);
                if elapsed >= dur {
                    state.swap_at = None;
                    (1.0, false, None)
                } else {
                    let t = elapsed.as_secs_f64() / dur.as_secs_f64();
                    (
                        BADGE_CURVE.ease(t.clamp(0.0, 1.0)) as f32,
                        true,
                        Some(at + dur),
                    )
                }
            }
            _ => {
                state.swap_at = None;
                (1.0, false, None)
            }
        };
        let state_muted = state.muted;
        wb.note_moving(tab, pres_until);
        wb.note_moving(tab, swap_until);
        SpeakerFrame {
            presence,
            muted: state_muted,
            swap,
            moving: pres_moving || swap_moving,
        }
    })
}

pub fn speaker_held(window: &str, tab: &TabId, muted: bool) -> SpeakerFrame {
    let now = motion_clock::now();
    with_window(window, |wb| {
        wb.tab_mut(tab).speaker = Some(SpeakerState {
            presence: Presence::settled(false, now),
            muted,
            swap_at: None,
        });
    });
    SpeakerFrame {
        presence: 0.0,
        muted,
        swap: 1.0,
        moving: false,
    }
}

pub fn pip(window: &str, tab: &TabId, shown: bool) -> PipFrame {
    let now = motion_clock::now();
    let still = motion_clock::still();
    with_window(window, |wb| {
        let entry = wb
            .tab_mut(tab)
            .pip
            .get_or_insert_with(|| Presence::settled(shown, now));
        let (presence, moving, until) = entry.observe(shown, now, still);
        wb.note_moving(tab, until);
        PipFrame { presence, moving }
    })
}

pub fn capture(window: &str, tab: &TabId, badge: Option<CaptureBadge>) -> CaptureFrame {
    let now = motion_clock::now();
    let still = motion_clock::still();
    with_window(window, |wb| {
        let entry = wb.tab_mut(tab).capture.get_or_insert_with(|| CaptureState {
            presence: Presence::settled(badge.is_some(), now),
            badge,
        });
        if let Some(kind) = badge {
            entry.badge = Some(kind);
        }
        let (presence, moving, until) = entry.presence.observe(badge.is_some(), now, still);
        let visible = presence > 0.001 || moving;
        if !visible && !entry.presence.on {
            entry.badge = None;
        }
        let kept = visible.then_some(entry.badge).flatten();
        wb.note_moving(tab, until);
        CaptureFrame {
            active: badge.is_some(),
            presence,
            badge: kept,
            moving,
        }
    })
}

pub fn loading(window: &str, tab: &TabId, shown: bool) -> LoadingFrame {
    let now = motion_clock::now();
    let still = motion_clock::still();
    with_window(window, |wb| {
        let entry = wb
            .tab_mut(tab)
            .loading
            .get_or_insert_with(|| Presence::settled(shown, now));
        let (presence, moving, until) = entry.observe(shown, now, still);
        wb.note_moving(tab, until);
        LoadingFrame { presence, moving }
    })
}

pub fn unread(window: &str, tab: &TabId, unread: Option<Unread>) -> UnreadFrame {
    let now = motion_clock::now();
    let still = motion_clock::still();
    let shown = unread.is_some();
    with_window(window, |wb| {
        let entry = wb.tab_mut(tab).unread.get_or_insert_with(|| UnreadState {
            presence: Presence::settled(shown, now),
            unread: unread.clone(),
        });
        if let Some(next) = unread {
            entry.unread = Some(next);
        }
        let (presence, moving, until) = entry.presence.observe(shown, now, still);
        let visible = presence > 0.001 || moving;
        if !visible && !entry.presence.on {
            entry.unread = None;
        }
        let kept = visible.then(|| entry.unread.clone()).flatten();
        wb.note_moving(tab, until);
        UnreadFrame {
            presence,
            unread: kept,
            moving,
        }
    })
}

pub fn peek_mark(window: &str, tab: &TabId, favicon: Option<Favicon>) -> PeekMarkFrame {
    let now = motion_clock::now();
    let still = motion_clock::still();
    let shown = favicon.is_some();
    with_window(window, |wb| {
        let entry = wb
            .tab_mut(tab)
            .peek_mark
            .get_or_insert_with(|| PeekMarkState {
                presence: Presence::settled(shown, now),
                favicon: favicon.clone(),
            });
        if let Some(next) = favicon {
            entry.favicon = Some(next);
        }
        let (presence, moving, until) = entry.presence.observe(shown, now, still);
        let visible = presence > 0.001 || moving;
        if !visible && !entry.presence.on {
            entry.favicon = None;
        }
        let kept = visible.then(|| entry.favicon.clone()).flatten();
        wb.note_moving(tab, until);
        PeekMarkFrame {
            presence,
            favicon: kept,
            moving,
        }
    })
}

pub fn engine_mark(window: &str, tab: &TabId, engine: Option<PageEngine>) -> EngineMarkFrame {
    let now = motion_clock::now();
    let still = motion_clock::still();
    let shown = engine.is_some();
    with_window(window, |wb| {
        let entry = wb
            .tab_mut(tab)
            .engine_mark
            .get_or_insert_with(|| EngineMarkState {
                presence: Presence::settled(shown, now),
                engine,
            });
        if let Some(next) = engine {
            entry.engine = Some(next);
        }
        let (presence, moving, until) = entry.presence.observe(shown, now, still);
        let visible = presence > 0.001 || moving;
        if !visible && !entry.presence.on {
            entry.engine = None;
        }
        let kept = visible.then_some(entry.engine).flatten();
        wb.note_moving(tab, until);
        EngineMarkFrame {
            presence,
            engine: kept,
            moving,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_speaker_returns_with_a_fresh_fade_in() {
        motion_clock::step_by_hand();
        let win = "badge-test-speaker-held";
        let tab = TabId::from("tab-1");
        crate::window::forget::forget_registered(win);

        let _ = speaker(win, &tab, true, false);
        let leaving = speaker(win, &tab, false, false);
        assert!(leaving.moving && leaving.presence > 0.95);

        motion_clock::advance(Duration::from_millis(BADGE_MS / 4));
        let held = speaker_held(win, &tab, true);
        assert!(!held.visible());
        assert!(held.muted);

        motion_clock::advance(Duration::from_millis(BADGE_MS / 4));
        let back = speaker(win, &tab, true, true);
        assert!(back.moving);
        assert!(back.muted);
        assert_eq!(back.swap, 1.0, "a held mute change never swaps on return");
        assert!(
            back.presence < 0.01,
            "the return starts from zero, not from {}",
            back.presence
        );

        crate::window::forget::forget_registered(win);
        motion_clock::run_freely();
    }

    #[test]
    fn speaker_animates_in_mutes_and_animates_out_smoothly() {
        motion_clock::step_by_hand();
        let win = "badge-test-speaker";
        let tab = TabId::from("tab-1");
        crate::window::forget::forget_registered(win);

        let initial = speaker(win, &tab, false, false);
        assert!(!initial.visible());
        assert!(!in_motion(win));

        let started = speaker(win, &tab, true, false);
        assert!(started.visible());
        assert!(started.moving);
        assert!(in_motion(win));
        assert!(started.presence < 0.05);

        motion_clock::advance(Duration::from_millis(BADGE_MS / 2));
        let mid = speaker(win, &tab, true, false);
        assert!(mid.moving);
        assert!(mid.presence > 0.5 && mid.presence < 1.0);

        motion_clock::advance(Duration::from_millis(BADGE_MS));
        let settled = speaker(win, &tab, true, false);
        assert!(!settled.moving);
        assert_eq!(settled.presence, 1.0);
        assert!(!in_motion(win));

        let muted_start = speaker(win, &tab, true, true);
        assert!(muted_start.moving);
        assert!(muted_start.muted);
        assert!(muted_start.swap < 0.05);

        motion_clock::advance(Duration::from_millis(MUTE_SWAP_MS));
        let muted_done = speaker(win, &tab, true, true);
        assert!(!muted_done.moving);
        assert_eq!(muted_done.swap, 1.0);

        let leaving = speaker(win, &tab, false, false);
        assert!(leaving.moving);
        assert!(leaving.muted);
        assert!(leaving.presence > 0.95);

        motion_clock::advance(Duration::from_millis(BADGE_MS));
        let gone = speaker(win, &tab, false, false);
        assert!(!gone.visible());
        assert!(!gone.moving);
        assert!(!in_motion(win));

        crate::window::forget::forget_registered(win);
        motion_clock::run_freely();
    }

    #[test]
    fn a_mute_toggle_cross_fades_the_glyphs_at_full_badge_size() {
        motion_clock::step_by_hand();
        let win = "badge-test-mute-size";
        let tab = TabId::from("tab-1");
        crate::window::forget::forget_registered(win);

        let _ = speaker(win, &tab, true, false);
        motion_clock::advance(Duration::from_millis(BADGE_MS * 2));
        assert_eq!(speaker(win, &tab, true, false).scale(), 1.0);

        let mut swaps = Vec::new();
        let mut frame = speaker(win, &tab, true, true);
        while frame.moving {
            assert_eq!(
                frame.scale(),
                1.0,
                "the badge keeps its size through the swap at {}",
                frame.swap
            );
            swaps.push(frame.swap);
            motion_clock::advance(Duration::from_millis(8));
            frame = speaker(win, &tab, true, true);
        }
        assert!(swaps.len() > 4, "the swap animates: {swaps:?}");
        assert!(
            swaps.windows(2).all(|pair| pair[1] >= pair[0]),
            "the incoming glyph only fades in: {swaps:?}"
        );
        assert_eq!(frame.swap, 1.0);
        assert_eq!(frame.scale(), 1.0);

        crate::window::forget::forget_registered(win);
        motion_clock::run_freely();
    }

    #[test]
    fn pip_reverses_mid_flight_without_jumping() {
        motion_clock::step_by_hand();
        let win = "badge-test-pip";
        let tab = TabId::from("tab-2");
        crate::window::forget::forget_registered(win);

        assert!(!pip(win, &tab, false).visible());
        let _ = pip(win, &tab, true);
        motion_clock::advance(Duration::from_millis(40));
        let before_reverse = pip(win, &tab, true);
        assert!(before_reverse.moving);
        let reversed = pip(win, &tab, false);
        assert!(reversed.moving);
        assert!((reversed.presence - before_reverse.presence).abs() < 0.01);

        crate::window::forget::forget_registered(win);
        motion_clock::run_freely();
    }

    #[test]
    fn capture_animates_in_on_first_appearance_and_out_cleanly() {
        motion_clock::step_by_hand();
        let win = "badge-test-capture";
        let tab = TabId::from("tab-3");
        crate::window::forget::forget_registered(win);

        assert!(!capture(win, &tab, None).visible());
        let started = capture(win, &tab, Some(CaptureBadge::Recording));
        assert!(started.visible() && started.moving && started.presence < 0.05);

        motion_clock::advance(Duration::from_millis(BADGE_MS));
        let settled = capture(win, &tab, Some(CaptureBadge::Recording));
        assert!(!settled.moving && settled.presence == 1.0);

        let leaving = capture(win, &tab, None);
        assert!(leaving.visible() && leaving.moving);
        assert_eq!(leaving.badge, Some(CaptureBadge::Recording));

        motion_clock::advance(Duration::from_millis(BADGE_MS));
        assert!(!capture(win, &tab, None).visible());

        crate::window::forget::forget_registered(win);
        motion_clock::run_freely();
    }

    #[test]
    fn speaker_mute_reversal_continues_without_jumping() {
        motion_clock::step_by_hand();
        let win = "badge-test-mute-rev";
        let tab = TabId::from("tab-4");
        crate::window::forget::forget_registered(win);

        let _ = speaker(win, &tab, true, false);
        let _ = speaker(win, &tab, true, true);
        motion_clock::advance(Duration::from_millis(45));
        let mid = speaker(win, &tab, true, true);
        let reversed = speaker(win, &tab, true, false);
        assert!(reversed.moving);
        assert!((reversed.swap - (1.0 - mid.swap)).abs() < 0.01);

        crate::window::forget::forget_registered(win);
        motion_clock::run_freely();
    }

    #[test]
    fn loading_unread_peek_and_engine_animate_in_and_out_without_jump() {
        motion_clock::step_by_hand();
        let win = "badge-test-all-four";
        let tab = TabId::from("tab-5");
        crate::window::forget::forget_registered(win);

        assert!(!loading(win, &tab, false).visible());
        assert!(loading(win, &tab, true).moving);
        motion_clock::advance(Duration::from_millis(BADGE_MS));
        assert_eq!(loading(win, &tab, true).presence, 1.0);
        assert!(loading(win, &tab, false).moving);
        motion_clock::advance(Duration::from_millis(BADGE_MS));
        assert!(!loading(win, &tab, false).visible());

        let count = Unread::Count("3".into());
        assert!(!unread(win, &tab, None).visible());
        let u_start = unread(win, &tab, Some(count.clone()));
        assert!(u_start.visible() && u_start.moving);
        motion_clock::advance(Duration::from_millis(BADGE_MS));
        assert!(!unread(win, &tab, Some(count.clone())).moving);
        let u_leave = unread(win, &tab, None);
        assert!(u_leave.visible() && u_leave.moving && u_leave.unread == Some(count));
        motion_clock::advance(Duration::from_millis(BADGE_MS));
        assert!(!unread(win, &tab, None).visible());

        let fav = Favicon::Letter('A');
        assert!(!peek_mark(win, &tab, None).visible());
        let p_start = peek_mark(win, &tab, Some(fav.clone()));
        assert!(p_start.visible() && p_start.moving);
        motion_clock::advance(Duration::from_millis(BADGE_MS));
        let p_leave = peek_mark(win, &tab, None);
        assert!(p_leave.visible() && p_leave.moving && p_leave.favicon == Some(fav));
        motion_clock::advance(Duration::from_millis(BADGE_MS));
        assert!(!peek_mark(win, &tab, None).visible());

        assert!(!engine_mark(win, &tab, None).visible());
        let e_start = engine_mark(win, &tab, Some(PageEngine::Webkit));
        assert!(e_start.visible() && e_start.moving);
        motion_clock::advance(Duration::from_millis(BADGE_MS));
        let e_leave = engine_mark(win, &tab, None);
        assert!(e_leave.visible() && e_leave.moving && e_leave.engine == Some(PageEngine::Webkit));
        motion_clock::advance(Duration::from_millis(BADGE_MS));
        assert!(!engine_mark(win, &tab, None).visible());

        crate::window::forget::forget_registered(win);
        motion_clock::run_freely();
    }

    #[test]
    fn settled_exit_drops_retained_payloads_and_closed_tabs_are_forgotten() {
        motion_clock::step_by_hand();
        let win = "badge-test-cleanup";
        let a = TabId::from("tab-a");
        let b = TabId::from("tab-b");
        crate::window::forget::forget_registered(win);

        let fav = Favicon::Letter('Z');
        let count = Unread::Count("5".into());
        assert!(!peek_mark(win, &a, None).visible());
        assert!(peek_mark(win, &a, Some(fav)).moving);
        assert!(!unread(win, &a, None).visible());
        assert!(unread(win, &a, Some(count)).moving);
        assert!(!pip(win, &b, false).visible());
        assert!(pip(win, &b, true).moving);
        assert!(tab_in_motion(win, &a));
        assert!(tab_in_motion(win, &b));

        motion_clock::advance(Duration::from_millis(BADGE_MS));
        assert!(!peek_mark(win, &a, None).moving || peek_mark(win, &a, None).visible());
        assert!(unread(win, &a, None).moving);
        motion_clock::advance(Duration::from_millis(BADGE_MS));
        assert!(!peek_mark(win, &a, None).visible());
        assert!(!unread(win, &a, None).visible());
        BADGES.with(|m| {
            let map = m.borrow();
            let tb = map.get(win).and_then(|w| w.tabs.get(&a)).expect("tab a");
            assert!(
                tb.peek_mark
                    .as_ref()
                    .and_then(|p| p.favicon.as_ref())
                    .is_none()
            );
            assert!(tb.unread.as_ref().and_then(|u| u.unread.as_ref()).is_none());
        });

        forget_tabs(win, std::slice::from_ref(&a));
        assert_eq!(
            crate::window::forget::kept_named(win, "tab_badge_motion::BADGES"),
            1
        );

        retain_tabs(win, |id| id != &b);
        assert_eq!(
            crate::window::forget::kept_named(win, "tab_badge_motion::BADGES"),
            0
        );

        motion_clock::run_freely();
    }
}
