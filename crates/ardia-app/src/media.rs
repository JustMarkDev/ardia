mod pip;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use ardia_engine::{
    BrowserEngine, EngineEvent, EngineTabId, PageMessage, PipKind, Services, TabCommand,
};
use ardia_state::actions::{Action, PageUpdate};
use ardia_state::model::PageKind;
use ardia_state::tabs::Tab;
use ardia_state::{ProfileId, TabId, WindowId};
use ardia_ui::host_data::HostTopics;
use ardia_ui::media::mini_player::now_ms;
use ardia_ui::media::session::{
    FrameReports, MediaAction, MediaBook, MediaCommand, NowPlaying, Playback, Session,
    can_report_media, resume_commands,
};

use ardia_ui::{HostCommand, UiHost};
use serde_json::Value;

use crate::coordinator::AppCoordinator;

pub(crate) fn can_resume_discarded_page(tab: &Tab) -> bool {
    tab.live.discarded && !matches!(tab.page.kind, PageKind::Asleep | PageKind::Frozen { .. })
}

fn url_origin(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .map(|u| u.origin().ascii_serialization())
        .filter(|o| o != "null")
        .unwrap_or_default()
}

pub fn autoplay_blocked(settings: &Value, everywhere: bool) -> bool {
    let settings = settings
        .get("settings")
        .filter(|inner| inner.is_object())
        .unwrap_or(settings);
    let autoplay = settings.get("autoplay").filter(|entry| entry.is_object());
    let blocked = autoplay
        .and_then(|entry| entry.get("value"))
        .and_then(Value::as_str)
        == Some("block");
    let default = autoplay.is_none_or(|entry| {
        entry
            .get("isDefault")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    });
    blocked || (everywhere && default)
}

const WAKE_TO_PLAY: Duration = Duration::from_secs(20);
const LOADED_WITHOUT_SESSION: Duration = Duration::from_millis(1500);

#[derive(Clone, Debug)]
pub struct Wake {
    before: Option<Session>,
    saw_loading: bool,
    generation: u64,
}

#[derive(Debug, Default)]
pub struct MediaState {
    pub book: MediaBook,
    pub frames: HashMap<TabId, FrameReports>,
    pub waking: HashMap<TabId, Wake>,
    pub pip_kinds: HashMap<TabId, PipKind>,
    pub waiting_for_wake: HashSet<TabId>,
    pub auto_pip_applied: Option<bool>,
    pub video_upscaling_applied: Option<bool>,
    pub pip_close_pauses_video_applied: Option<bool>,
    pub pip_glass_applied: Option<bool>,
    pub autoplay_blocked_at: HashMap<TabId, std::time::Instant>,
    pub full_screen_refused_at: HashMap<TabId, std::time::Instant>,
    pub full_screen_pip_hold: FullScreenPipHold,
    pub webkit_faults: crate::webkit::telemetry::SessionFaults,
    generation: u64,
}

pub const AUTOPLAY_BLOCKED_EVERY: std::time::Duration = std::time::Duration::from_secs(1);
pub const FULL_SCREEN_REFUSED_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

pub const AUTO_PIP_FULL_SCREEN_TAIL: std::time::Duration = std::time::Duration::from_secs(2);
pub const AUTO_PIP_FULL_SCREEN_ENTRY: std::time::Duration = std::time::Duration::from_millis(2500);

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FullScreenPipHold {
    full_screen_windows: Vec<WindowId>,
    window_moves_since: Option<std::time::Instant>,
    window_moves_for: std::time::Duration,
    recheck_asked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PipHoldStep {
    pub held: bool,
    pub began: bool,
    pub recheck_after: Option<std::time::Duration>,
}

impl FullScreenPipHold {
    pub fn recheck_not_scheduled(&mut self) {
        self.recheck_asked = false;
    }

    pub fn note(&mut self, mut windows: Vec<WindowId>, now: std::time::Instant) -> PipHoldStep {
        windows.sort();
        windows.dedup();
        let entered = windows
            .iter()
            .any(|window| !self.full_screen_windows.contains(window));
        let left = self
            .full_screen_windows
            .iter()
            .any(|window| !windows.contains(window));
        self.full_screen_windows = windows;
        if entered {
            self.hold_for(now, AUTO_PIP_FULL_SCREEN_ENTRY);
        } else if left {
            self.hold_for(now, AUTO_PIP_FULL_SCREEN_TAIL);
        }
        match self.moving_for(now) {
            Some(rest) => {
                let ask = !std::mem::replace(&mut self.recheck_asked, true);
                PipHoldStep {
                    held: true,
                    began: entered,
                    recheck_after: ask.then_some(rest),
                }
            }
            None => {
                self.window_moves_since = None;
                self.recheck_asked = false;
                PipHoldStep {
                    held: false,
                    began: entered,
                    recheck_after: None,
                }
            }
        }
    }

    pub(crate) fn hold_for(&mut self, now: std::time::Instant, duration: std::time::Duration) {
        self.window_moves_for = duration.max(self.moving_for(now).unwrap_or_default());
        self.window_moves_since = Some(now);
        self.recheck_asked = false;
    }

    fn moving_for(&self, now: std::time::Instant) -> Option<std::time::Duration> {
        let since = self.window_moves_since?;
        self.window_moves_for
            .checked_sub(now.saturating_duration_since(since))
            .filter(|rest| !rest.is_zero())
    }
}

pub fn full_screen_refusal_fields(data: Option<&Value>) -> &'static [&'static str] {
    match data
        .and_then(|data| data.as_object())
        .map(|data| data.get("focused"))
    {
        Some(Some(Value::Bool(false))) => &[
            "page_full_screen_refused",
            "page_full_screen_refused_unfocused",
        ],
        Some(Some(Value::Bool(true))) => &["page_full_screen_refused"],
        _ => &[],
    }
}

pub fn autoplay_blocked_count(data: Option<&Value>) -> u64 {
    match data.and_then(|data| data.get("count")) {
        Some(Value::Number(count)) => count
            .as_f64()
            .filter(|count| count.is_finite() && *count >= 1.0)
            .map_or(0, |count| count.min(20.0) as u64),
        _ => 0,
    }
}

pub const CLOSE_DOCUMENT_PIP: &str = "window.documentPictureInPicture?.window?.close()";

impl AppCoordinator {
    pub(crate) fn media_tab_is_live(&self, tab: &TabId) -> bool {
        let state = self.store.snapshot();
        state.tab(tab.as_str()).is_some_and(|listed| {
            state.window(listed.window_id.as_str()).is_some() && can_report_media(listed)
        })
    }

    pub(crate) fn engine_media_tab(&self, engine_tab: EngineTabId) -> Option<TabId> {
        let tab = {
            let bridge = self.bridge.lock();
            let tab = bridge.tabs.by_right(&engine_tab)?;
            if bridge.runtime(tab).asleep() || bridge.media.waiting_for_wake.contains(tab) {
                return None;
            }
            tab.clone()
        };
        self.media_tab_is_live(&tab).then_some(tab)
    }

    pub(crate) fn note_media_event(&self, event: &EngineEvent) {
        match event {
            EngineEvent::PageMessage { tab, message } => {
                let tab = if message.kind == "nowPlaying" {
                    self.engine_media_tab(*tab)
                } else {
                    self.state_tab(*tab)
                };
                if let Some(tab) = tab {
                    self.media_page_message(&tab, message);
                }
            }
            EngineEvent::RendererGone { tab, .. } => {
                if let Some(tab) = self.state_tab(*tab) {
                    self.clear_page_media(&tab);
                }
            }
            EngineEvent::PipChanged { tab, state } => self.note_pip_changed(*tab, state),
            EngineEvent::LoadingChanged { tab, loading } => {
                if let Some(tab) = self.state_tab(*tab) {
                    self.waking_load_changed(&tab, *loading);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn media_page_message(&self, tab: &TabId, message: &PageMessage) {
        match message.kind.as_str() {
            "nowPlaying" => {
                let report = message.data().as_ref().and_then(NowPlaying::sanitized);
                let selected = {
                    let mut bridge = self.bridge.lock();
                    bridge.media.frames.entry(tab.clone()).or_default().note(
                        &message.frame_id,
                        report,
                        message.main_frame,
                    )
                };
                self.set_now_playing(tab, selected);
            }
            "fullscreenRefused" => {
                let fields = full_screen_refusal_fields(message.data().as_ref());
                if fields.is_empty() {
                    return;
                }
                let now = std::time::Instant::now();
                let due = {
                    let mut bridge = self.bridge.lock();
                    let refused = &mut bridge.media.full_screen_refused_at;
                    let due = refused.get(tab).is_none_or(|last| {
                        now.saturating_duration_since(*last) >= FULL_SCREEN_REFUSED_EVERY
                    });
                    if due {
                        refused.retain(|_, at| {
                            now.saturating_duration_since(*at) < FULL_SCREEN_REFUSED_EVERY
                        });
                        refused.insert(tab.clone(), now);
                    }
                    due
                };
                if due {
                    for field in fields {
                        ardia_telemetry::counts::count(field);
                    }
                }
            }
            "autoplayBlocked" => {
                let count = autoplay_blocked_count(message.data().as_ref());
                if count == 0 {
                    return;
                }
                let now = std::time::Instant::now();
                let due = {
                    let mut bridge = self.bridge.lock();
                    let last = bridge.media.autoplay_blocked_at.get(tab).copied();
                    let due = last.is_none_or(|last| {
                        now.saturating_duration_since(last) >= AUTOPLAY_BLOCKED_EVERY
                    });
                    if due {
                        bridge.media.autoplay_blocked_at.retain(|_, at| {
                            now.saturating_duration_since(*at) < AUTOPLAY_BLOCKED_EVERY
                        });
                        bridge.media.autoplay_blocked_at.insert(tab.clone(), now);
                    }
                    due
                };
                if due {
                    ardia_telemetry::counts::add("autoplay_plays_blocked", count);
                }
            }
            "hello" => {
                let discarded = self
                    .store
                    .snapshot()
                    .tab(tab.as_str())
                    .is_some_and(|t| t.page.is_asleep());
                if message.main_frame && !discarded {
                    self.reset_page_media(tab);
                }
                self.answer_autoplay(tab, message);
            }
            _ => {}
        }
    }

    fn answer_autoplay(&self, tab: &TabId, message: &PageMessage) {
        let state = self.store.snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return;
        };
        let origin = message
            .origin
            .clone()
            .filter(|origin| message.main_frame && !origin.is_empty())
            .unwrap_or_else(|| url_origin(&listed.url));
        if !origin.starts_with("http") {
            return;
        }
        let (Some(engine), Some(dir)) =
            (self.engine(), self.service_profile_dir(&listed.profile_id))
        else {
            return;
        };
        let everywhere = state.settings.block_autoplay_everywhere;
        let reply = Services::new(engine.as_ref(), &dir)
            .sites()
            .settings(&origin);
        let me = self.weak();
        let tab = tab.clone();
        let frame = message.frame_id.clone();
        self.spawn(async move {
            let settings = match reply.await {
                Ok(value) => value,
                Err(problem) => {
                    log::debug!("autoplay settings didn't load: {problem}");
                    Value::Null
                }
            };
            if !autoplay_blocked(&settings, everywhere) {
                return;
            }
            if let Some(me) = me.upgrade() {
                me.send_page_config(&tab, &frame);
            }
        });
    }

    fn send_page_config(&self, tab: &TabId, frame: &str) {
        let (Some(engine_tab), Some(engine)) = (self.engine_tab(tab), self.engine()) else {
            return;
        };
        let state = self.store.snapshot();
        let peek: Value =
            serde_json::from_str(&crate::peek_links::peek_config(&state, tab)).unwrap_or_default();
        let json = serde_json::json!({
            "blockAutoplay": true,
            "displayMediaPicker": true,
            "peek": peek.get("modifier"),
            "split": peek.get("split"),
            "peekTrace": peek.get("trace"),
            "peekOtherSites": peek.get("otherSites"),
        })
        .to_string();
        let command = if frame.is_empty() {
            TabCommand::CallPage {
                kind: "config".into(),
                json,
            }
        } else {
            TabCommand::CallFrame {
                frame: frame.into(),
                kind: "config".into(),
                json,
            }
        };
        if let Err(problem) = engine.tab_command(engine_tab, command) {
            log::debug!("{tab} didn't take the page config: {problem}");
        }
    }

    pub(crate) fn reset_page_media(&self, tab: &TabId) {
        let had = self
            .bridge
            .lock()
            .media
            .frames
            .get_mut(tab)
            .is_some_and(FrameReports::reset);
        if had {
            self.set_now_playing(tab, None);
        }
    }

    pub(crate) fn clear_page_media(&self, tab: &TabId) {
        let (card, pip, capture) = {
            let mut bridge = self.bridge.lock();
            let media = &mut bridge.media;
            media.frames.remove(tab);
            media.waking.remove(tab);
            media.autoplay_blocked_at.remove(tab);
            media.full_screen_refused_at.remove(tab);
            media.pip_kinds.remove(tab);
            let pip = media.book.pip_open.contains(tab);
            let card = media.book.forget(tab);
            (
                card,
                pip,
                bridge
                    .tab_runtime
                    .get_mut(tab)
                    .and_then(|runtime| runtime.media_access.take())
                    .is_some(),
            )
        };
        if self
            .store
            .snapshot()
            .tab(tab.as_str())
            .is_some_and(|listed| listed.live.audible)
        {
            self.dispatch_quietly(Action::UpdatePage {
                tab: tab.clone(),
                update: PageUpdate {
                    audible: Some(false),
                    ..PageUpdate::default()
                },
            });
        }
        if card || pip {
            self.wake_lifecycle();
        }
        if !self.is_shutting_down() {
            if card {
                ardia_telemetry::counts::count("media_cards_cleared");
            }
            if capture {
                ardia_telemetry::counts::count("capture_indicators_cleared");
            }
        }
        if card || pip || capture {
            self.signal.emit(HostTopics::PAGE);
        }
    }

    pub(crate) fn suspend_media_for_discard(&self, tab: &TabId) {
        self.bridge
            .lock()
            .media
            .waiting_for_wake
            .insert(tab.clone());
        self.clear_page_media(tab);
    }

    pub(crate) fn resume_media_after_discard(&self, tab: &TabId) -> bool {
        {
            let mut bridge = self.bridge.lock();
            if !bridge.media.waiting_for_wake.remove(tab) {
                return false;
            }
            if let Some(applied) = bridge
                .tab_runtime
                .get_mut(tab)
                .and_then(|runtime| runtime.engine.applied.as_mut())
            {
                applied.asleep = false;
            }
        }
        if let Some(listed) = self.store.snapshot().tab(tab.as_str())
            && (listed.page.is_asleep() || listed.live.discarded)
        {
            self.mark_page_awake(listed);
        }
        true
    }

    fn set_now_playing(&self, tab: &TabId, report: Option<NowPlaying>) {
        let state = self.store.snapshot();
        let now = now_ms();
        let (changed, resume) = {
            let mut bridge = self.bridge.lock();
            let media = &mut bridge.media;
            let resume = media
                .waking
                .get(tab)
                .filter(|_| {
                    report
                        .as_ref()
                        .is_some_and(|r| r.playback != Playback::None)
                })
                .map(|wake| resume_commands(wake.before.as_ref(), report.as_ref(), now));
            if resume.is_some() {
                media.waking.remove(tab);
            }
            (media.book.apply(&state, tab, report, now), resume)
        };
        for command in resume.unwrap_or_default() {
            self.send_media_command(tab, command);
        }
        if changed {
            self.signal.emit(HostTopics::PAGE);
            self.wake_lifecycle();
        }
    }

    pub(crate) fn send_media_command(&self, tab: &TabId, command: MediaCommand) {
        if self.webkit_media_command(tab, command) {
            return;
        }
        let (Some(engine_tab), Some(engine)) = (self.engine_tab(tab), self.engine()) else {
            return;
        };
        let frame = self
            .bridge
            .lock()
            .media
            .frames
            .get(tab)
            .map(|f| f.selected_frame().to_owned())
            .unwrap_or_default();
        if command.starts_playback()
            && let Err(problem) = engine.tab_command(
                engine_tab,
                TabCommand::GrantUserActivation {
                    frame: frame.clone(),
                },
            )
        {
            log::debug!("{tab} didn't get user activation for media: {problem}");
        }
        let (action, seconds) = command.wire();
        let json = serde_json::json!({ "action": action, "seconds": seconds }).to_string();
        let call = if frame.is_empty() {
            TabCommand::CallPage {
                kind: "media".into(),
                json,
            }
        } else {
            TabCommand::CallFrame {
                frame,
                kind: "media".into(),
                json,
            }
        };
        if let Err(problem) = engine.tab_command(engine_tab, call) {
            log::debug!("{tab} didn't take the media command {action}: {problem}");
        }
    }

    pub(crate) fn run_media_action(&self, tab: TabId, action: MediaAction) {
        let asleep = self
            .store
            .snapshot()
            .tab(tab.as_str())
            .is_some_and(|t| t.page.is_asleep());
        let (command, before) = {
            let mut bridge = self.bridge.lock();
            let before = bridge.media.book.session(&tab).cloned();
            (bridge.media.book.action(&tab, action, now_ms()), before)
        };
        let Some(command) = command else {
            return;
        };
        self.signal.emit(HostTopics::PAGE);
        self.wake_lifecycle();
        if !asleep {
            self.send_media_command(&tab, command);
        } else if command.starts_playback() {
            self.wake_to_play(tab, before);
        }
    }

    fn wake_to_play(&self, tab: TabId, before: Option<Session>) {
        let generation = {
            let mut bridge = self.bridge.lock();
            let media = &mut bridge.media;
            if media.waking.contains_key(&tab) {
                return;
            }
            media.generation += 1;
            let generation = media.generation;
            media.waking.insert(
                tab.clone(),
                Wake {
                    before,
                    saw_loading: false,
                    generation,
                },
            );
            generation
        };
        self.send(HostCommand::Reload(tab.clone(), false));
        self.media_after(WAKE_TO_PLAY, move |me| {
            let mut bridge = me.bridge.lock();
            if bridge
                .media
                .waking
                .get(&tab)
                .is_some_and(|w| w.generation == generation)
            {
                bridge.media.waking.remove(&tab);
            }
        });
    }

    fn waking_load_changed(&self, tab: &TabId, loading: bool) {
        let generation = {
            let mut bridge = self.bridge.lock();
            let Some(wake) = bridge.media.waking.get_mut(tab) else {
                return;
            };
            if loading {
                wake.saw_loading = true;
                return;
            }
            if !wake.saw_loading {
                return;
            }
            wake.generation
        };
        let tab = tab.clone();
        self.media_after(LOADED_WITHOUT_SESSION, move |me| {
            let wake = {
                let mut bridge = me.bridge.lock();
                let current = bridge
                    .media
                    .waking
                    .get(&tab)
                    .is_some_and(|w| w.generation == generation);
                if current {
                    bridge.media.waking.remove(&tab)
                } else {
                    None
                }
            };
            if let Some(wake) = wake {
                for command in resume_commands(wake.before.as_ref(), None, now_ms()) {
                    me.send_media_command(&tab, command);
                }
            }
        });
    }

    fn media_after(&self, delay: Duration, job: impl FnOnce(&AppCoordinator) + Send + 'static) {
        self.later_under("ardia-media-timer", crate::counted::token(), delay, job);
    }

    pub(crate) fn media_session_of(&self, tab: &TabId) -> Option<Session> {
        self.bridge.lock().media.book.session(tab).cloned()
    }

    pub(crate) fn dismiss_media_player(&self, tab: &TabId) {
        if self.bridge.lock().media.book.dismiss(tab) {
            self.signal.emit(HostTopics::PAGE);
            self.wake_lifecycle();
        }
    }

    pub(crate) fn shows_mini_player_for(&self, tab: &TabId) -> bool {
        let state = self.store.snapshot();
        self.bridge.lock().media.book.shows_mini_player(&state, tab)
    }

    pub(crate) fn hover_player_waits_for_playback_for(&self, tab: &TabId) -> bool {
        let state = self.store.snapshot();
        self.bridge
            .lock()
            .media
            .book
            .hover_player_waits_for_playback(&state, tab)
    }

    pub(crate) fn sidebar_player_for(
        &self,
        window: &WindowId,
        profile: &ProfileId,
    ) -> Option<TabId> {
        let state = self.store.snapshot();
        let mut bridge = self.bridge.lock();
        if bridge.media.book.sessions.is_empty() {
            return None;
        }
        bridge.media.book.prune(&state);
        bridge
            .media
            .book
            .sidebar_player_tab(&state, window, profile)
    }

    pub(crate) fn sidebar_players_for(&self, window: &WindowId, profile: &ProfileId) -> Vec<TabId> {
        let state = self.store.snapshot();
        let mut bridge = self.bridge.lock();
        if bridge.media.book.sessions.is_empty() {
            return Vec::new();
        }
        bridge.media.book.prune(&state);
        bridge
            .media
            .book
            .sidebar_player_tabs(&state, window, profile)
    }

    pub(crate) fn choose_sidebar_player_for(
        &self,
        window: &WindowId,
        profile: &ProfileId,
        tab: &TabId,
    ) {
        let state = self.store.snapshot();
        let changed = self
            .bridge
            .lock()
            .media
            .book
            .choose_sidebar_player(&state, window, profile, tab);
        if changed {
            self.signal.emit(HostTopics::PAGE);
            self.touch(window.clone());
            self.wake();
        }
    }

    pub(crate) fn media_pip_open_for(&self, tab: &TabId) -> bool {
        self.bridge.lock().media.book.pip_open.contains(tab)
    }

    pub(crate) fn toggle_pip_for(&self, tab: TabId) {
        if !self.media_pip_open_for(&tab) {
            self.send(HostCommand::EnterPip(tab));
            return;
        }
        if self.webkit_set_pip(&tab, false, false) {
            return;
        }
        let document =
            self.bridge.lock().media.pip_kinds.get(&tab).copied() == Some(PipKind::Document);
        let exit = if document {
            TabCommand::ExecuteJavaScript {
                code: CLOSE_DOCUMENT_PIP.into(),
                frame: None,
            }
        } else {
            TabCommand::ExitPictureInPicture
        };
        self.with_media_tab(&tab, exit);
        let changed = {
            let mut bridge = self.bridge.lock();
            bridge.media.pip_kinds.remove(&tab);
            bridge.media.book.set_pip(&tab, false)
        };
        if changed {
            self.signal.emit(HostTopics::PAGE);
            self.wake_lifecycle();
        }
    }

    pub(crate) fn apply_auto_pip_for(
        &self,
        state: &ardia_state::BrowserState,
        engine: &Arc<dyn BrowserEngine>,
    ) {
        let full_screen_windows: Vec<WindowId> = state
            .window_order
            .iter()
            .filter(|window| state.fullscreen_tab(window.as_str()).is_some())
            .cloned()
            .collect();
        let now = self.clock_now();
        let step = self
            .bridge
            .lock()
            .media
            .full_screen_pip_hold
            .note(full_screen_windows, now);
        if step.began && state.settings.auto_picture_in_picture {
            ardia_telemetry::counts::count("auto_pip_held_for_page_full_screen");
        }
        if let Some(wait) = step.recheck_after {
            let scheduled = self.later_under(
                "ardia-auto-pip-full-screen-tail",
                crate::counted::token(),
                wait + std::time::Duration::from_millis(20),
                |me| me.reconcile(),
            );
            if !scheduled {
                self.bridge
                    .lock()
                    .media
                    .full_screen_pip_hold
                    .recheck_not_scheduled();
            }
        }
        self.apply_auto_pip(state.settings.auto_picture_in_picture && !step.held, engine);
    }

    pub(crate) fn apply_auto_pip(&self, enabled: bool, engine: &Arc<dyn BrowserEngine>) {
        if self.bridge.lock().media.auto_pip_applied == Some(enabled) {
            return;
        }
        match engine.set_auto_pip(enabled) {
            Ok(()) => self.bridge.lock().media.auto_pip_applied = Some(enabled),
            Err(problem) => log::debug!("the engine didn't take the auto PiP setting: {problem}"),
        }
    }

    pub(crate) fn apply_pip_close_pauses_video(
        &self,
        pauses: bool,
        engine: &Arc<dyn BrowserEngine>,
    ) {
        if self.bridge.lock().media.pip_close_pauses_video_applied == Some(pauses) {
            return;
        }
        match engine.set_pip_close_pauses_video(pauses) {
            Ok(()) => self.bridge.lock().media.pip_close_pauses_video_applied = Some(pauses),
            Err(problem) => {
                log::debug!("the engine didn't take the PiP close setting: {problem}")
            }
        }
    }

    pub(crate) fn apply_pip_glass(&self, glass: bool, engine: &Arc<dyn BrowserEngine>) {
        if !cfg!(target_os = "macos") || self.bridge.lock().media.pip_glass_applied == Some(glass) {
            return;
        }
        match engine.set_pip_glass(glass) {
            Ok(()) => self.bridge.lock().media.pip_glass_applied = Some(glass),
            Err(problem) => log::debug!("the engine didn't take the PiP glass setting: {problem}"),
        }
    }

    pub(crate) fn apply_video_upscaling(&self, enabled: bool, engine: &Arc<dyn BrowserEngine>) {
        if self.bridge.lock().media.video_upscaling_applied == Some(enabled) {
            return;
        }
        match engine.set_video_upscaling(enabled) {
            Ok(()) => self.bridge.lock().media.video_upscaling_applied = Some(enabled),
            Err(problem) => {
                log::debug!("the engine didn't take the video upscaling setting: {problem}")
            }
        }
    }

    fn with_media_tab(&self, tab: &TabId, command: TabCommand) {
        let (Some(engine_tab), Some(engine)) = (self.engine_tab(tab), self.engine()) else {
            return;
        };
        if let Err(problem) = engine.tab_command(engine_tab, command) {
            log::debug!("{tab} didn't take a picture-in-picture command: {problem}");
        }
    }
}

#[cfg(test)]
mod autoplay_tests {
    use super::autoplay_blocked;
    use serde_json::json;

    #[test]
    fn a_blocked_site_blocks_autoplay_like_the_old_hello_answer() {
        let blocked =
            json!({ "settings": { "autoplay": { "value": "block", "isDefault": false } } });
        assert!(autoplay_blocked(&blocked, false));
        let allowed = json!({ "autoplay": { "value": "allow", "isDefault": false } });
        assert!(!autoplay_blocked(&allowed, true));
        let default = json!({ "autoplay": { "value": "allow", "isDefault": true } });
        assert!(autoplay_blocked(&default, true));
        assert!(!autoplay_blocked(&default, false));
        assert!(autoplay_blocked(&json!(null), true));
        assert!(!autoplay_blocked(&json!(null), false));
    }
}

#[cfg(test)]
mod full_screen_pip_hold_tests {
    use super::{AUTO_PIP_FULL_SCREEN_ENTRY, AUTO_PIP_FULL_SCREEN_TAIL, FullScreenPipHold};
    use ardia_state::WindowId;
    use std::time::{Duration, Instant};

    fn windows(names: &[&str]) -> Vec<WindowId> {
        names.iter().map(WindowId::new).collect()
    }

    #[test]
    fn auto_pip_is_held_while_the_window_moves_in_and_out_of_full_screen_only() {
        let start = Instant::now();
        let mut hold = FullScreenPipHold::default();
        let idle = hold.note(windows(&[]), start);
        assert!(!idle.held && !idle.began && idle.recheck_after.is_none());
        let entering = hold.note(windows(&["a"]), start);
        assert!(entering.held && entering.began);
        assert_eq!(entering.recheck_after, Some(AUTO_PIP_FULL_SCREEN_ENTRY));
        let moving = hold.note(windows(&["a"]), start + AUTO_PIP_FULL_SCREEN_ENTRY / 2);
        assert!(moving.held && !moving.began);
        assert_eq!(moving.recheck_after, None, "one recheck per move");
        let settled = hold.note(windows(&["a"]), start + AUTO_PIP_FULL_SCREEN_ENTRY);
        assert!(
            !settled.held,
            "a settled full-screen page may pop out when the user leaves for another app"
        );
        let left = start + Duration::from_secs(30);
        let leaving = hold.note(windows(&[]), left);
        assert!(
            leaving.held,
            "the window's way out of full screen is held too"
        );
        assert_eq!(leaving.recheck_after, Some(AUTO_PIP_FULL_SCREEN_TAIL));
        let later = hold.note(windows(&[]), left + AUTO_PIP_FULL_SCREEN_TAIL / 2);
        assert!(later.held);
        assert_eq!(later.recheck_after, None, "one recheck per way out");
        hold.recheck_not_scheduled();
        assert!(
            hold.note(windows(&[]), left + AUTO_PIP_FULL_SCREEN_TAIL * 3 / 4)
                .recheck_after
                .is_some(),
            "a recheck that couldn't be scheduled is asked for again"
        );
        let done = hold.note(windows(&[]), left + AUTO_PIP_FULL_SCREEN_TAIL);
        assert!(!done.held && done.recheck_after.is_none());
    }

    #[test]
    fn a_delayed_native_exit_gets_a_fresh_hold_after_the_page_left() {
        let start = Instant::now();
        let mut hold = FullScreenPipHold::default();
        hold.note(windows(&["video"]), start);
        let left = start + AUTO_PIP_FULL_SCREEN_ENTRY;
        hold.note(Vec::new(), left);
        let back = left + AUTO_PIP_FULL_SCREEN_TAIL * 2;
        assert!(!hold.note(Vec::new(), back).held);
        hold.hold_for(back, AUTO_PIP_FULL_SCREEN_TAIL);
        let exiting = hold.note(Vec::new(), back);
        assert!(exiting.held && !exiting.began);
        assert_eq!(exiting.recheck_after, Some(AUTO_PIP_FULL_SCREEN_TAIL));
        assert_eq!(hold.note(Vec::new(), back).recheck_after, None);
        assert!(!hold.note(Vec::new(), back + AUTO_PIP_FULL_SCREEN_TAIL).held);
    }

    #[test]
    fn a_second_window_going_full_screen_starts_its_own_hold() {
        let start = Instant::now();
        let mut hold = FullScreenPipHold::default();
        hold.note(windows(&["a"]), start);
        let a_settled = start + AUTO_PIP_FULL_SCREEN_ENTRY + Duration::from_millis(1);
        assert!(!hold.note(windows(&["a"]), a_settled).held);
        let b_enters = hold.note(windows(&["b", "a"]), a_settled);
        assert!(b_enters.held && b_enters.began, "window b's move is held");
        assert_eq!(b_enters.recheck_after, Some(AUTO_PIP_FULL_SCREEN_ENTRY));
        let a_leaves = hold.note(windows(&["b"]), a_settled + Duration::from_millis(100));
        assert!(a_leaves.held && !a_leaves.began);
        assert_eq!(
            a_leaves.recheck_after,
            Some(AUTO_PIP_FULL_SCREEN_ENTRY - Duration::from_millis(100)),
            "a shorter move never cuts a longer one short"
        );
        let both_settled = a_settled + AUTO_PIP_FULL_SCREEN_ENTRY;
        assert!(!hold.note(windows(&["b"]), both_settled).held);
    }
}

#[cfg(test)]
mod full_screen_refusal_tests {
    use super::full_screen_refusal_fields;
    use serde_json::{Value, json};

    #[test]
    fn only_a_plain_false_counts_a_refusal_as_unfocused() {
        assert_eq!(
            full_screen_refusal_fields(Some(&json!({ "focused": false }))),
            [
                "page_full_screen_refused",
                "page_full_screen_refused_unfocused"
            ]
        );
        assert_eq!(
            full_screen_refusal_fields(Some(&json!({ "focused": true }))),
            ["page_full_screen_refused"]
        );
        for hostile in [
            None,
            Some(Value::Null),
            Some(json!([])),
            Some(json!([false])),
            Some(json!("focused")),
            Some(json!({})),
            Some(json!({ "focused": "false" })),
            Some(json!({ "focused": 0 })),
            Some(json!({ "focused": null })),
            Some(json!({ "focused": { "false": false } })),
        ] {
            assert!(
                full_screen_refusal_fields(hostile.as_ref()).is_empty(),
                "{hostile:?}"
            );
        }
    }
}
