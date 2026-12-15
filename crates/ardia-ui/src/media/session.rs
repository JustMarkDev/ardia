use std::collections::{HashMap, HashSet};

use ardia_state::model::PageKind;
use ardia_state::tabs::Tab;
use ardia_state::{BrowserState, ProfileId, TabId, WindowId};

use crate::host_data::MediaCapture;
use serde_json::Value;

pub const SKIP_SECONDS: f64 = 15.0;
const RESUME_SEEK_MIN_SECONDS: f64 = 5.0;
const MAX_TEXT: usize = 1024;
const MAX_ARTWORK: usize = 1 << 20;
const MAX_ACTION: usize = 64;
const MAX_ACTIONS: usize = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Playback {
    #[default]
    None,
    Paused,
    Playing,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub artwork: Option<String>,
    pub playback: Playback,
    pub position: f64,
    pub duration: Option<f64>,
    pub rate: f64,
    pub timestamp: f64,
    pub has_video: bool,
    pub actions: Vec<String>,
    pub controllable: bool,
    pub looping: bool,
    pub volume: Option<f64>,
}

fn clipped(value: Option<&Value>, max: usize) -> Option<String> {
    let text = value?.as_str()?;
    if text.chars().count() <= max {
        return Some(text.to_owned());
    }
    Some(text.chars().take(max).collect())
}

fn finite(value: Option<&Value>) -> Option<f64> {
    value?.as_f64().filter(|n| n.is_finite())
}

pub fn volume_level(value: f64) -> Option<f64> {
    (value.is_finite() && (0.0..=1.0).contains(&value)).then_some(value)
}

impl NowPlaying {
    pub fn sanitized(value: &Value) -> Option<NowPlaying> {
        let fields = value.as_object().filter(|map| !map.is_empty())?;
        let playback = match fields.get("playbackState").and_then(Value::as_str) {
            Some("playing") => Playback::Playing,
            Some("paused") => Playback::Paused,
            _ => Playback::None,
        };
        let actions = fields
            .get("actions")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_str)
                    .filter(|action| action.len() <= MAX_ACTION)
                    .take(MAX_ACTIONS)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        Some(NowPlaying {
            title: clipped(fields.get("title"), MAX_TEXT).unwrap_or_default(),
            artist: clipped(fields.get("artist"), MAX_TEXT).unwrap_or_default(),
            album: clipped(fields.get("album"), MAX_TEXT).unwrap_or_default(),
            artwork: clipped(fields.get("artwork"), MAX_ARTWORK),
            playback,
            position: finite(fields.get("position")).unwrap_or(0.0).max(0.0),
            duration: finite(fields.get("duration")).filter(|d| *d >= 0.0),
            rate: finite(fields.get("playbackRate")).unwrap_or(1.0),
            timestamp: finite(fields.get("timestamp")).unwrap_or(0.0),
            has_video: fields
                .get("hasVideo")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            actions,
            controllable: fields
                .get("controllable")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            looping: fields.get("loop").and_then(Value::as_bool).unwrap_or(false),
            volume: finite(fields.get("volume")).and_then(volume_level),
        })
    }

    pub fn is_playing(&self) -> bool {
        self.playback == Playback::Playing
    }

    fn controllably_playing(&self) -> bool {
        self.controllable && self.is_playing()
    }

    pub fn has_track_controls(&self) -> bool {
        self.actions
            .iter()
            .any(|a| a == "nexttrack" || a == "previoustrack")
    }

    pub fn is_live(&self) -> bool {
        self.duration.is_none()
    }

    fn has_action(&self, action: &str) -> bool {
        self.actions.iter().any(|a| a == action)
    }

    pub fn is_call(&self, capture: MediaCapture) -> bool {
        CALL_ACTIONS.iter().any(|action| self.has_action(action))
            || (self.is_live() && (capture.camera || capture.microphone))
    }

    pub fn position_at(&self, now_ms: f64) -> f64 {
        let elapsed = if self.is_playing() {
            (now_ms - self.timestamp) / 1000.0 * if self.rate == 0.0 { 1.0 } else { self.rate }
        } else {
            0.0
        };
        let position = (self.position + elapsed).max(0.0);
        match self.duration {
            Some(duration) if duration > 0.0 => {
                if self.looping && position >= duration {
                    position % duration
                } else {
                    position.min(duration)
                }
            }
            _ => position,
        }
    }
}

const CALL_ACTIONS: [&str; 3] = ["togglemicrophone", "togglecamera", "hangup"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransportIcons {
    pub back: &'static str,
    pub ahead: &'static str,
    pub back_tip: &'static str,
    pub ahead_tip: &'static str,
}

pub fn transport_icons(now: &NowPlaying) -> TransportIcons {
    if now.has_track_controls() {
        TransportIcons {
            back: "backward.end.fill",
            ahead: "forward.end.fill",
            back_tip: "Play Previous Track",
            ahead_tip: "Play Next Track",
        }
    } else {
        TransportIcons {
            back: "gobackward.15",
            ahead: "goforward.15",
            back_tip: "Skip back 15 seconds",
            ahead_tip: "Skip ahead 15 seconds",
        }
    }
}

pub fn format_time(seconds: f64) -> String {
    let total = if seconds.is_finite() {
        seconds.max(0.0).floor() as u64
    } else {
        0
    };
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[derive(Clone, Debug, Default)]
pub struct FrameReports {
    frames: HashMap<String, NowPlaying>,
    main_frames: HashSet<String>,
    selected: Option<String>,
}

impl FrameReports {
    fn rank(&self, frame: Option<&String>) -> i32 {
        let Some(state) = frame.and_then(|f| self.frames.get(f)) else {
            return -1;
        };
        let main = frame.is_some_and(|f| self.main_frames.contains(f));
        (if state.controllable { 4 } else { 0 })
            + (if state.is_playing() { 2 } else { 0 })
            + i32::from(main)
    }

    pub fn note(
        &mut self,
        frame: &str,
        page: Option<NowPlaying>,
        main: bool,
    ) -> Option<NowPlaying> {
        let reported = page.is_some();
        match page {
            Some(state) => {
                self.frames.insert(frame.to_owned(), state);
                if main {
                    self.main_frames.insert(frame.to_owned());
                } else {
                    self.main_frames.remove(frame);
                }
            }
            None => {
                self.frames.remove(frame);
                self.main_frames.remove(frame);
            }
        }
        let mut best = if reported {
            Some(frame.to_owned())
        } else {
            self.frames.keys().min().cloned()
        };
        let mut others: Vec<&String> = self.frames.keys().collect();
        others.sort();
        for other in others {
            if self.rank(Some(other)) > self.rank(best.as_ref()) {
                best = Some(other.clone());
            }
        }
        self.selected = best;
        self.selected().cloned()
    }

    pub fn selected(&self) -> Option<&NowPlaying> {
        self.selected.as_ref().and_then(|f| self.frames.get(f))
    }

    pub fn selected_frame(&self) -> &str {
        self.selected.as_deref().unwrap_or("")
    }

    pub fn reset(&mut self) -> bool {
        let had = !self.frames.is_empty();
        self.frames.clear();
        self.main_frames.clear();
        self.selected = None;
        had
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub now: NowPlaying,
    pub played_at: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MediaCommand {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    SeekBy(f64),
    SeekTo(f64),
    SetVolume(f64),
}

impl MediaCommand {
    pub fn wire(self) -> (&'static str, f64) {
        match self {
            MediaCommand::Play => ("play", 0.0),
            MediaCommand::Pause => ("pause", 0.0),
            MediaCommand::Toggle => ("toggle", 0.0),
            MediaCommand::Next => ("next", 0.0),
            MediaCommand::Previous => ("previous", 0.0),
            MediaCommand::SeekBy(seconds) => ("seekBy", seconds),
            MediaCommand::SeekTo(seconds) => ("seekTo", seconds),
            MediaCommand::SetVolume(level) => ("volume", level),
        }
    }

    pub fn starts_playback(self) -> bool {
        matches!(self, MediaCommand::Play | MediaCommand::Toggle)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MediaAction {
    Toggle,
    Back,
    Ahead,
    SeekTo(f64),
    SetVolume(f64),
}

pub const VOLUME_STEP: f64 = 0.05;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VolumeStep {
    pub mute: Option<bool>,
    pub volume: Option<f64>,
}

pub fn shown_volume(volume: Option<f64>, silenced: bool) -> f64 {
    if silenced {
        0.0
    } else {
        volume.and_then(volume_level).unwrap_or(1.0)
    }
}

pub fn volume_step(level: f64, silenced: bool, settled: bool, restore: Option<f64>) -> VolumeStep {
    let Some(level) = volume_level(level) else {
        return VolumeStep::default();
    };
    if level > 0.0 {
        return VolumeStep {
            mute: silenced.then_some(false),
            volume: Some(level),
        };
    }
    VolumeStep {
        mute: (!silenced).then_some(true),
        volume: restore
            .and_then(volume_level)
            .filter(|r| settled && *r > 0.0),
    }
}

pub fn keyed_volume(shown: f64, key: &str) -> Option<f64> {
    let next = match key {
        "right" | "up" => shown + VOLUME_STEP,
        "left" | "down" => shown - VOLUME_STEP,
        "pageup" => shown + 2.0 * VOLUME_STEP,
        "pagedown" => shown - 2.0 * VOLUME_STEP,
        "home" => 0.0,
        "end" => 1.0,
        _ => return None,
    };
    let steps = (1.0 / VOLUME_STEP).round();
    Some(((next.clamp(0.0, 1.0) * steps).round() / steps).clamp(0.0, 1.0))
}

pub fn resume_commands(
    before: Option<&Session>,
    after: Option<&NowPlaying>,
    now_ms: f64,
) -> Vec<MediaCommand> {
    if after.is_some_and(NowPlaying::is_playing) {
        return Vec::new();
    }
    let at = before.map_or(0.0, |b| b.now.position_at(now_ms));
    let same_media = match after {
        None => true,
        Some(after) => {
            before.is_some_and(|b| !b.now.title.is_empty() && b.now.title == after.title)
        }
    };
    let moved = after.is_none_or(|after| (after.position - at).abs() > RESUME_SEEK_MIN_SECONDS);
    if same_media && at > RESUME_SEEK_MIN_SECONDS && moved {
        vec![MediaCommand::SeekTo(at), MediaCommand::Play]
    } else {
        vec![MediaCommand::Play]
    }
}

pub fn note_position_report(before: Option<&NowPlaying>, report: &NowPlaying) {
    let Some(before) = before.filter(|b| b.is_playing()) else {
        return;
    };
    let rate = if before.rate == 0.0 { 1.0 } else { before.rate };
    let extrapolated = before.position + (report.timestamp - before.timestamp) / 1000.0 * rate;
    if report.looping && report.position + 1.0 < extrapolated {
        ardia_telemetry::counts::count("now_playing_loop_restarts");
        return;
    }
    if report.position < extrapolated - 1.0 {
        ardia_telemetry::counts::count("media_position_rewinds");
    }
    if before
        .duration
        .is_some_and(|d| d > 0.0 && !before.looping && extrapolated > d + 2.0)
    {
        ardia_telemetry::counts::count("media_reports_past_end");
    }
}

#[derive(Clone, Debug, Default)]
pub struct MediaBook {
    pub sessions: HashMap<TabId, Session>,
    pub dismissed: HashSet<TabId>,
    pub left_paused: HashSet<TabId>,
    pub pip_open: HashSet<TabId>,
    hidden_before: HashSet<TabId>,
    shared_players: HashMap<WindowId, Option<TabId>>,
    own_players: HashMap<(WindowId, ProfileId), TabId>,
}

fn active_of(
    state: &BrowserState,
    window: &WindowId,
    profile: Option<&ProfileId>,
) -> Option<TabId> {
    let w = state.window(window.as_str())?;
    let id = w.active_tab_ids.get(profile.unwrap_or(&w.profile_id))?;
    state
        .tab(id.as_str())
        .filter(|t| &t.window_id == window)
        .map(|t| t.id.clone())
}

pub fn is_tab_shown(state: &BrowserState, tab: &TabId, profile: Option<&ProfileId>) -> bool {
    let Some(window) = state.tab(tab.as_str()).map(|t| t.window_id.clone()) else {
        return false;
    };
    let Some(active) = active_of(state, &window, profile) else {
        return false;
    };
    if &active == tab {
        return true;
    }
    let peeked = state.window(window.as_str()).is_some_and(|w| {
        w.chrome.peek.as_ref().is_some_and(|peek| {
            &peek.tab_id == tab
                && peek.source_tab_id.as_ref().is_none_or(|s| s == &active)
                && state
                    .tab(peek.tab_id.as_str())
                    .is_some_and(|t| t.window_id == window)
        })
    });
    peeked
        || state
            .split_of(active.as_str())
            .is_some_and(|split| split.contains(tab.as_str()))
}

pub fn can_report_media(tab: &Tab) -> bool {
    !matches!(tab.page.kind, PageKind::Asleep | PageKind::Frozen { .. }) && !tab.live.discarded
}

fn is_hidden_player_tab(state: &BrowserState, tab: &TabId) -> bool {
    let Some(t) = state.tab(tab.as_str()).filter(|t| can_report_media(t)) else {
        return false;
    };
    let Some(w) = state.window(t.window_id.as_str()) else {
        return false;
    };
    let profile = if state.settings.playing_now_across_profiles {
        &w.profile_id
    } else {
        &t.profile_id
    };
    state.settings.sidebar_media_controls && !is_tab_shown(state, tab, Some(profile))
}

fn pinned_with_media_controls(state: &BrowserState, tab: &TabId) -> bool {
    state.settings.sidebar_media_controls
        && state
            .tab(tab.as_str())
            .is_some_and(|t| t.pin.is_some() && can_report_media(t))
}

fn mini_player_candidate(session: &Session) -> bool {
    session.now.controllable
        && session.now.playback != Playback::None
        && (!session.now.title.is_empty() || session.now.artwork.is_some())
}

impl MediaBook {
    pub fn forget(&mut self, tab: &TabId) -> bool {
        let had_session = self.sessions.remove(tab).is_some();
        self.dismissed.remove(tab);
        self.left_paused.remove(tab);
        self.pip_open.remove(tab);
        self.hidden_before.remove(tab);
        self.own_players.retain(|_, picked| picked != tab);
        self.shared_players
            .retain(|_, picked| picked.as_ref() != Some(tab));
        had_session
    }

    pub fn session(&self, tab: &TabId) -> Option<&Session> {
        self.sessions.get(tab)
    }

    pub fn has_player(&self, tab: &TabId) -> bool {
        self.sessions.get(tab).is_some_and(|s| {
            s.now.controllable
                && !self.dismissed.contains(tab)
                && s.played_at > 0.0
                && s.now.playback != Playback::None
        })
    }

    pub fn shows_mini_player(&self, state: &BrowserState, tab: &TabId) -> bool {
        pinned_with_media_controls(state, tab)
            && self
                .sessions
                .get(tab)
                .is_some_and(|s| mini_player_candidate(s) && s.played_at > 0.0)
    }

    pub fn hover_player_waits_for_playback(&self, state: &BrowserState, tab: &TabId) -> bool {
        pinned_with_media_controls(state, tab)
            && self
                .sessions
                .get(tab)
                .is_some_and(|s| mini_player_candidate(s) && s.played_at <= 0.0)
    }

    pub fn apply(
        &mut self,
        state: &BrowserState,
        tab: &TabId,
        report: Option<NowPlaying>,
        now_ms: f64,
    ) -> bool {
        let Some(report) = report else {
            return self.sessions.remove(tab).is_some();
        };
        let before = self.sessions.get(tab);
        note_position_report(before.map(|b| &b.now), &report);
        let started =
            report.controllably_playing() && !before.is_some_and(|b| b.now.controllably_playing());
        let played_at = if started {
            now_ms
        } else {
            before.map_or(0.0, |b| b.played_at)
        };
        let next = Session {
            now: report,
            played_at,
        };
        let changed = before != Some(&next);
        self.sessions.insert(tab.clone(), next);
        if started {
            for peer in self.paused_peers(state, tab) {
                self.left_paused.insert(peer);
            }
            self.dismissed.remove(tab);
        }
        changed || started
    }

    fn paused_peers(&self, state: &BrowserState, tab: &TabId) -> Vec<TabId> {
        let Some(t) = state.tab(tab.as_str()) else {
            return Vec::new();
        };
        let across = state.settings.playing_now_across_profiles;
        self.sessions
            .iter()
            .filter(|(id, session)| {
                *id != tab
                    && !session.now.is_playing()
                    && state.tab(id.as_str()).is_some_and(|other| {
                        other.window_id == t.window_id
                            && (across || other.profile_id == t.profile_id)
                    })
            })
            .map(|(id, _)| id.clone())
            .collect()
    }

    pub fn note_left_paused(&mut self, state: &BrowserState) {
        if self.hidden_before.is_empty() && self.sessions.is_empty() {
            return;
        }
        let hidden: HashSet<TabId> = self
            .sessions
            .keys()
            .filter(|id| is_hidden_player_tab(state, id))
            .cloned()
            .collect();
        let left: HashSet<TabId> = hidden
            .iter()
            .filter(|id| {
                !self.sessions.get(*id).is_some_and(|s| s.now.is_playing())
                    && (self.left_paused.contains(*id) || !self.hidden_before.contains(*id))
            })
            .cloned()
            .collect();
        self.hidden_before = hidden;
        self.left_paused = left;
    }

    fn hidden_player_tabs(
        &self,
        state: &BrowserState,
        window: &WindowId,
        profile: &ProfileId,
    ) -> Vec<TabId> {
        let Some(w) = state.window(window.as_str()) else {
            return Vec::new();
        };
        let across = state.settings.playing_now_across_profiles;
        let mut ids: Vec<TabId> =
            self.sessions
                .keys()
                .filter(|id| {
                    state.tab(id.as_str()).is_some_and(|t| {
                        &t.window_id == window && (across || &t.profile_id == profile)
                    }) && is_hidden_player_tab(state, id)
                })
                .cloned()
                .collect();
        let order = |id: &TabId| {
            (
                w.tab_ids.iter().position(|t| t == id).unwrap_or(usize::MAX),
                id.clone(),
            )
        };
        ids.sort_by_key(order);
        ids
    }

    fn sidebar_candidates(
        &self,
        state: &BrowserState,
        window: &WindowId,
        profile: &ProfileId,
    ) -> Vec<TabId> {
        self.hidden_player_tabs(state, window, profile)
            .into_iter()
            .filter(|id| !self.left_paused.contains(id))
            .collect()
    }

    pub fn sidebar_player_tabs(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        profile: &ProfileId,
    ) -> Vec<TabId> {
        let Some(primary) = self.sidebar_player_tab(state, window, profile) else {
            return Vec::new();
        };
        let candidates: Vec<TabId> = self
            .sidebar_candidates(state, window, profile)
            .into_iter()
            .filter(|id| *id == primary || self.has_player(id))
            .collect();
        let after = candidates
            .iter()
            .position(|id| *id == primary)
            .map_or(0, |at| at + 1);
        let others = candidates[after..]
            .iter()
            .chain(&candidates[..after])
            .filter(|id| **id != primary)
            .cloned();
        std::iter::once(primary.clone()).chain(others).collect()
    }

    pub fn choose_sidebar_player(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        profile: &ProfileId,
        tab: &TabId,
    ) -> bool {
        self.note_left_paused(state);
        if !self.has_player(tab)
            || !self
                .sidebar_candidates(state, window, profile)
                .contains(tab)
        {
            return false;
        }
        let key = (window.clone(), profile.clone());
        let before = if state.settings.playing_now_across_profiles {
            self.shared_players
                .insert(window.clone(), Some(tab.clone()))
        } else {
            self.own_players.get(&key).cloned().map(Some)
        };
        self.own_players.insert(key, tab.clone());
        let switched = before.flatten().as_ref() != Some(tab);
        if switched {
            ardia_telemetry::counts::count("sidebar_player_session_switches");
        }
        switched
    }

    pub fn player_tab_for(&self, tabs: &[TabId], current: Option<&TabId>) -> Option<TabId> {
        if let Some(current) = current.filter(|c| tabs.contains(c) && self.has_player(c)) {
            return Some(current.clone());
        }
        let rank = |s: &Session| i32::from(s.now.is_playing());
        let mut best: Option<(&TabId, &Session)> = None;
        for id in tabs {
            if !self.has_player(id) {
                continue;
            }
            let Some(session) = self.sessions.get(id) else {
                continue;
            };
            let better = match best {
                None => true,
                Some((_, b)) => {
                    rank(session) > rank(b)
                        || (rank(session) == rank(b) && session.played_at > b.played_at)
                }
            };
            if better {
                best = Some((id, session));
            }
        }
        best.map(|(id, _)| id.clone())
    }

    pub fn sidebar_player_tab(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        profile: &ProfileId,
    ) -> Option<TabId> {
        self.note_left_paused(state);
        let candidates = self.sidebar_candidates(state, window, profile);
        let across = state.settings.playing_now_across_profiles;
        let key = (window.clone(), profile.clone());
        let current = if across {
            self.shared_players.get(window).cloned().flatten()
        } else {
            self.own_players.get(&key).cloned()
        };
        let picked = self.player_tab_for(&candidates, current.as_ref());
        if across {
            self.shared_players.insert(window.clone(), picked.clone());
        } else {
            self.shared_players.remove(window);
        }
        match &picked {
            Some(tab) => {
                if self.own_players.get(&key) != Some(tab)
                    && state
                        .tab(tab.as_str())
                        .is_some_and(|t| &t.profile_id != profile)
                {
                    ardia_telemetry::counts::count("sidebar_player_from_other_profile");
                }
                self.own_players.insert(key, tab.clone());
            }
            None => {
                self.own_players.remove(&key);
            }
        }
        picked
    }

    pub fn dismiss(&mut self, tab: &TabId) -> bool {
        self.dismissed.insert(tab.clone())
    }

    pub fn set_pip(&mut self, tab: &TabId, open: bool) -> bool {
        if open {
            self.pip_open.insert(tab.clone())
        } else {
            self.pip_open.remove(tab)
        }
    }

    pub fn action(
        &mut self,
        tab: &TabId,
        action: MediaAction,
        now_ms: f64,
    ) -> Option<MediaCommand> {
        let session = self.sessions.get_mut(tab)?;
        Some(match action {
            MediaAction::Toggle => MediaCommand::Toggle,
            MediaAction::SetVolume(level) => {
                let level = volume_level(level)?;
                session.now.volume = Some(level);
                MediaCommand::SetVolume(level)
            }
            MediaAction::SeekTo(seconds) => {
                session.now.position = seconds;
                session.now.timestamp = now_ms;
                MediaCommand::SeekTo(seconds)
            }
            MediaAction::Back | MediaAction::Ahead if session.now.has_track_controls() => {
                if action == MediaAction::Back {
                    MediaCommand::Previous
                } else {
                    MediaCommand::Next
                }
            }
            MediaAction::Back | MediaAction::Ahead => {
                let seconds = if action == MediaAction::Back {
                    -SKIP_SECONDS
                } else {
                    SKIP_SECONDS
                };
                let limit = session.now.duration.unwrap_or(f64::INFINITY);
                session.now.position =
                    (session.now.position_at(now_ms) + seconds).clamp(0.0, limit.max(0.0));
                session.now.timestamp = now_ms;
                MediaCommand::SeekBy(seconds)
            }
        })
    }

    pub fn prune(&mut self, state: &BrowserState) -> bool {
        let gone = |id: &TabId| state.tab(id.as_str()).is_none();
        let before = self.sessions.len()
            + self.dismissed.len()
            + self.left_paused.len()
            + self.pip_open.len();
        self.sessions.retain(|id, _| !gone(id));
        self.dismissed.retain(|id| !gone(id));
        self.left_paused.retain(|id| !gone(id));
        self.pip_open.retain(|id| !gone(id));
        self.hidden_before.retain(|id| !gone(id));
        before
            != self.sessions.len()
                + self.dismissed.len()
                + self.left_paused.len()
                + self.pip_open.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn report(state: &str, controllable: bool) -> NowPlaying {
        NowPlaying::sanitized(&json!({
            "title": "Song",
            "artist": "Band",
            "playbackState": state,
            "position": 10.0,
            "duration": 200.0,
            "playbackRate": 1.0,
            "timestamp": 1000.0,
            "actions": ["play", "pause"],
            "controllable": controllable,
        }))
        .unwrap()
    }

    fn live(actions: &[&str]) -> NowPlaying {
        NowPlaying::sanitized(&json!({
            "title": "Meet - abc-defg-hij",
            "playbackState": "playing",
            "duration": null,
            "hasVideo": true,
            "actions": actions,
            "controllable": true,
        }))
        .unwrap()
    }

    #[test]
    fn a_call_is_told_from_playback_by_call_actions_or_a_camera_or_microphone() {
        let none = MediaCapture::default();
        let mic = MediaCapture {
            microphone: true,
            ..MediaCapture::default()
        };
        let screen = MediaCapture {
            screen: true,
            ..MediaCapture::default()
        };
        assert!(
            live(&["togglemicrophone", "togglecamera", "hangup"]).is_call(none),
            "a page with Media Session call actions is a call"
        );
        assert!(
            live(&[]).is_call(mic),
            "a live session in a tab using the microphone is a call"
        );
        assert!(
            !live(&["play", "pause"]).is_call(none),
            "a live stream keeps its playback controls"
        );
        assert!(
            !live(&["play", "pause"]).is_call(screen),
            "sharing the screen alone doesn't make a live stream a call"
        );
        assert!(
            !report("playing", true).is_call(mic),
            "a video with a length is never a call"
        );
    }

    #[test]
    fn reports_are_sanitized_like_the_native_reader() {
        let now = NowPlaying::sanitized(&json!({
            "playbackState": "weird",
            "position": -5,
            "duration": "x",
            "actions": ["nexttrack", 3, "a".repeat(80)],
            "artwork": "https://a/b.png",
        }))
        .unwrap();
        assert_eq!(now.playback, Playback::None);
        assert_eq!(now.position, 0.0);
        assert_eq!(now.duration, None);
        assert_eq!(now.actions, vec!["nexttrack".to_owned()]);
        assert_eq!(now.rate, 1.0);
        assert!(now.has_track_controls());
        assert!(NowPlaying::sanitized(&json!(null)).is_none());
        assert!(NowPlaying::sanitized(&json!({})).is_none());
    }

    #[test]
    fn the_playing_controllable_frame_wins() {
        let mut frames = FrameReports::default();
        frames.note("main", Some(report("paused", false)), true);
        frames.note("ad", Some(report("playing", true)), false);
        assert_eq!(frames.selected_frame(), "ad");
        frames.note("main", Some(report("paused", false)), true);
        assert_eq!(frames.selected_frame(), "ad");
        frames.note("ad", None, false);
        assert_eq!(frames.selected_frame(), "main");
        assert!(frames.reset());
        assert!(frames.selected().is_none());
        assert!(!frames.reset());
    }

    #[test]
    fn positions_advance_while_playing_and_wrap_when_looping() {
        let mut now = report("playing", true);
        assert_eq!(now.position_at(3000.0), 12.0);
        now.playback = Playback::Paused;
        assert_eq!(now.position_at(3000.0), 10.0);
        now.playback = Playback::Playing;
        now.looping = true;
        assert_eq!(now.position_at(1000.0 + 195_000.0), 5.0);
        now.looping = false;
        assert_eq!(now.position_at(1000.0 + 195_000.0), 200.0);
    }

    #[test]
    fn times_format_like_the_old_player() {
        assert_eq!(format_time(0.0), "0:00");
        assert_eq!(format_time(65.9), "1:05");
        assert_eq!(format_time(3725.0), "1:02:05");
        assert_eq!(format_time(-3.0), "0:00");
        assert_eq!(format_time(f64::NAN), "0:00");
    }

    #[test]
    fn transport_icons_follow_track_actions() {
        let mut now = report("playing", true);
        assert_eq!(transport_icons(&now).back, "gobackward.15");
        assert_eq!(transport_icons(&now).ahead_tip, "Skip ahead 15 seconds");
        now.actions.push("nexttrack".into());
        assert_eq!(transport_icons(&now).ahead, "forward.end.fill");
        assert_eq!(transport_icons(&now).back_tip, "Play Previous Track");
    }

    #[test]
    fn transport_icons_draw_without_sf_symbols() {
        let mut now = report("playing", true);
        let skip = transport_icons(&now);
        now.actions.push("nexttrack".into());
        let tracks = transport_icons(&now);
        for icons in [skip, tracks] {
            crate::icon_picker::symbols::assert_draws_own_bundled_glyph(icons.back);
            crate::icon_picker::symbols::assert_draws_own_bundled_glyph(icons.ahead);
        }
    }

    #[test]
    fn skipping_seeks_optimistically_and_tracks_use_next_previous() {
        let mut book = MediaBook::default();
        let state = BrowserState::default();
        let tab = TabId::from("t1");
        book.apply(&state, &tab, Some(report("paused", true)), 1000.0);
        assert_eq!(
            book.action(&tab, MediaAction::Ahead, 2000.0),
            Some(MediaCommand::SeekBy(15.0))
        );
        assert_eq!(book.session(&tab).unwrap().now.position, 25.0);
        assert_eq!(
            book.action(&tab, MediaAction::Back, 2000.0),
            Some(MediaCommand::SeekBy(-15.0))
        );
        assert_eq!(
            book.action(&tab, MediaAction::Back, 2000.0),
            Some(MediaCommand::SeekBy(-15.0))
        );
        assert_eq!(book.session(&tab).unwrap().now.position, 0.0);
        assert_eq!(
            book.action(&tab, MediaAction::SeekTo(50.0), 3000.0),
            Some(MediaCommand::SeekTo(50.0))
        );
        book.sessions
            .get_mut(&tab)
            .unwrap()
            .now
            .actions
            .push("previoustrack".into());
        assert_eq!(
            book.action(&tab, MediaAction::Back, 3000.0),
            Some(MediaCommand::Previous)
        );
        assert_eq!(
            book.action(&tab, MediaAction::Toggle, 3000.0),
            Some(MediaCommand::Toggle)
        );
        assert_eq!(
            book.action(&TabId::from("none"), MediaAction::Toggle, 0.0),
            None
        );
    }

    #[test]
    fn a_player_needs_a_controllable_session_that_has_played_and_is_not_dismissed() {
        let mut book = MediaBook::default();
        let state = BrowserState::default();
        let tab = TabId::from("t1");
        book.apply(&state, &tab, Some(report("paused", true)), 1000.0);
        assert!(!book.has_player(&tab));
        book.apply(&state, &tab, Some(report("playing", true)), 2000.0);
        assert!(book.has_player(&tab));
        book.dismiss(&tab);
        assert!(!book.has_player(&tab));
        book.apply(&state, &tab, Some(report("paused", true)), 3000.0);
        assert!(!book.has_player(&tab));
        book.apply(&state, &tab, Some(report("playing", true)), 4000.0);
        assert!(book.has_player(&tab));
        assert_eq!(book.session(&tab).unwrap().played_at, 4000.0);
        book.apply(&state, &tab, None, 5000.0);
        assert!(book.session(&tab).is_none());
    }

    #[test]
    fn the_playing_or_most_recent_tab_gets_the_player_and_the_current_one_sticks() {
        let mut book = MediaBook::default();
        let state = BrowserState::default();
        let (a, b) = (TabId::from("a"), TabId::from("b"));
        book.apply(&state, &a, Some(report("playing", true)), 1000.0);
        book.apply(&state, &b, Some(report("playing", true)), 2000.0);
        let tabs = vec![a.clone(), b.clone()];
        assert_eq!(book.player_tab_for(&tabs, None), Some(b.clone()));
        assert_eq!(book.player_tab_for(&tabs, Some(&a)), Some(a.clone()));
        book.apply(&state, &b, Some(report("paused", true)), 3000.0);
        assert_eq!(book.player_tab_for(&tabs, None), Some(a.clone()));
    }

    #[test]
    fn only_a_shown_sidebar_session_can_be_chosen() {
        let mut book = MediaBook::default();
        let state = BrowserState::default();
        let (window, profile) = (WindowId::from("w"), ProfileId::new("p"));
        let tab = TabId::from("t1");
        book.apply(&state, &tab, Some(report("playing", true)), 1000.0);
        assert!(book.has_player(&tab));
        assert!(
            !book.choose_sidebar_player(&state, &window, &profile, &tab),
            "a tab outside the window is never put in its sidebar"
        );
        assert!(
            book.sidebar_player_tabs(&state, &window, &profile)
                .is_empty()
        );
        assert!(book.own_players.is_empty() && book.shared_players.is_empty());
    }

    #[test]
    fn a_page_volume_is_kept_only_as_a_finite_level_from_zero_to_one() {
        let volume = |v: Value| {
            NowPlaying::sanitized(&json!({ "title": "Song", "volume": v }))
                .expect("a report")
                .volume
        };
        assert_eq!(volume(json!(0.42)), Some(0.42));
        assert_eq!(volume(json!(0)), Some(0.0));
        assert_eq!(volume(json!(1)), Some(1.0));
        for hostile in [
            json!(-0.01),
            json!(1.01),
            json!(1e308),
            json!("0.5"),
            json!(true),
            json!(null),
            json!([0.5]),
            json!({"level": 0.5}),
        ] {
            assert_eq!(volume(hostile.clone()), None, "{hostile}");
        }
        assert_eq!(volume_level(f64::NAN), None);
        assert_eq!(volume_level(f64::INFINITY), None);
        assert_eq!(shown_volume(None, false), 1.0);
        assert_eq!(shown_volume(Some(0.3), false), 0.3);
        assert_eq!(shown_volume(Some(0.3), true), 0.0);
        assert_eq!(shown_volume(Some(f64::NAN), false), 1.0);
    }

    #[test]
    fn the_volume_slider_mutes_at_zero_and_keeps_the_level_to_come_back_to() {
        assert_eq!(
            volume_step(0.4, false, false, Some(0.8)),
            VolumeStep {
                mute: None,
                volume: Some(0.4)
            }
        );
        assert_eq!(
            volume_step(0.4, true, false, Some(0.8)),
            VolumeStep {
                mute: Some(false),
                volume: Some(0.4)
            },
            "dragging up from muted unmutes"
        );
        assert_eq!(
            volume_step(0.0, false, false, Some(0.8)),
            VolumeStep {
                mute: Some(true),
                volume: None
            },
            "reaching 0 mid-drag mutes and never sends 0"
        );
        assert_eq!(
            volume_step(0.0, true, true, Some(0.8)),
            VolumeStep {
                mute: None,
                volume: Some(0.8)
            },
            "letting go at 0 puts back the level the drag started from"
        );
        assert_eq!(
            volume_step(0.0, false, true, Some(0.0)),
            VolumeStep {
                mute: Some(true),
                volume: None
            }
        );
        assert_eq!(
            volume_step(f64::NAN, false, true, Some(0.8)),
            VolumeStep::default()
        );
        assert_eq!(volume_step(-1.0, false, true, None), VolumeStep::default());
        assert_eq!(volume_step(0.0, false, true, Some(7.0)).volume, None);

        assert_eq!(keyed_volume(0.5, "right"), Some(0.55));
        assert_eq!(keyed_volume(0.5, "up"), Some(0.55));
        assert_eq!(keyed_volume(0.5, "left"), Some(0.45));
        assert_eq!(keyed_volume(0.5, "pagedown"), Some(0.4));
        assert_eq!(keyed_volume(0.98, "right"), Some(1.0));
        assert_eq!(keyed_volume(0.03, "down"), Some(0.0));
        assert_eq!(keyed_volume(0.5, "home"), Some(0.0));
        assert_eq!(keyed_volume(0.5, "end"), Some(1.0));
        assert_eq!(keyed_volume(0.5, "space"), None);

        let mut book = MediaBook::default();
        let tab = TabId::new("t");
        book.sessions.insert(
            tab.clone(),
            Session {
                now: NowPlaying {
                    volume: Some(1.0),
                    ..NowPlaying::default()
                },
                played_at: 1.0,
            },
        );
        assert_eq!(
            book.action(&tab, MediaAction::SetVolume(0.25), 0.0),
            Some(MediaCommand::SetVolume(0.25))
        );
        assert_eq!(book.session(&tab).and_then(|s| s.now.volume), Some(0.25));
        assert_eq!(book.action(&tab, MediaAction::SetVolume(1.5), 0.0), None);
        assert_eq!(
            book.action(&tab, MediaAction::SetVolume(f64::NAN), 0.0),
            None
        );
        assert_eq!(book.session(&tab).and_then(|s| s.now.volume), Some(0.25));
        assert_eq!(MediaCommand::SetVolume(0.25).wire(), ("volume", 0.25));
    }

    #[test]
    fn resuming_a_woken_tab_seeks_back_to_where_it_was() {
        let before = Session {
            now: NowPlaying {
                title: "Song".into(),
                position: 60.0,
                timestamp: 0.0,
                playback: Playback::Paused,
                ..NowPlaying::default()
            },
            played_at: 1.0,
        };
        assert_eq!(
            resume_commands(Some(&before), None, 0.0),
            vec![MediaCommand::SeekTo(60.0), MediaCommand::Play]
        );
        let mut after = before.now.clone();
        after.position = 0.0;
        assert_eq!(
            resume_commands(Some(&before), Some(&after), 0.0),
            vec![MediaCommand::SeekTo(60.0), MediaCommand::Play]
        );
        after.title = "Other".into();
        assert_eq!(
            resume_commands(Some(&before), Some(&after), 0.0),
            vec![MediaCommand::Play]
        );
        after.playback = Playback::Playing;
        assert!(resume_commands(Some(&before), Some(&after), 0.0).is_empty());
    }
}
