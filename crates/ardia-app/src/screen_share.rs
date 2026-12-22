use std::collections::{HashMap, HashSet};

use ardia_engine::{
    EngineEvent, EngineQuery, EngineTabId, EngineWindowId, GlobalCommand, PageMessage, TabAction,
    TabCommand,
};
use ardia_state::TabId;
use ardia_state::actions::Action;
use ardia_state::model::PageEngine;
use ardia_ui::host_data::HostTopics;
use ardia_ui::media::share::{AudioOffer, DisplayRequest, TabShare};
use serde_json::{Value, json};

use crate::coordinator::{AppCoordinator, ShellEffect};

mod bar;
mod native;
mod popups;

const MAX_PENDING: usize = 16;
const MAX_POPUP_NESTING: usize = 8;
const TAB_SOURCE: &str = "web-contents-media-stream://";

#[derive(Clone, Debug)]
pub(crate) struct Pending {
    pub(crate) view: DisplayRequest,
    pub(crate) frame: String,
    pub(crate) page_id: u32,
    pub(crate) page_url: String,
    pub(crate) webkit: bool,
    pub(crate) popup: Option<EngineTabId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SharingPage {
    Listed,
    Popup(EngineTabId),
}

#[derive(Clone, Copy, Debug)]
struct PopupOrigin {
    home: EngineWindowId,
    opener: Option<EngineTabId>,
    profile: Option<ardia_engine::EngineProfileId>,
}

#[derive(Debug, Default)]
pub struct ShareState {
    pub(crate) requests: HashMap<TabId, Pending>,
    popups: HashMap<EngineTabId, PopupOrigin>,
    shares: HashMap<TabId, Vec<TabShare>>,
    popup_shares: HashMap<EngineTabId, Vec<TabShare>>,
    next_share_id: u64,
    native_picks: HashMap<EngineTabId, String>,
    popup_capturing: HashSet<EngineTabId>,
    picker_set: bool,
    native_picker: Option<bool>,
    capturing: HashSet<TabId>,
    previews: HashMap<TabId, (std::sync::Arc<gpui::Image>, std::time::Instant)>,
    previewing: HashSet<TabId>,
    preview_gen: u64,
}

pub const TAB_PREVIEW_REFRESH: std::time::Duration = std::time::Duration::from_millis(5000);
pub const TAB_PREVIEW_DEADLINE: std::time::Duration = std::time::Duration::from_millis(4000);
pub const TAB_PREVIEW_TTL: std::time::Duration = std::time::Duration::from_secs(60);
pub const MAX_TAB_PREVIEWS: usize = 64;
pub const MAX_TAB_PREVIEW_CEILING: usize = 256;

impl ShareState {
    pub(crate) fn preview_limit(open: Option<&ardia_state::BrowserState>) -> usize {
        open.map_or(MAX_TAB_PREVIEWS, |state| {
            MAX_TAB_PREVIEWS.max(state.tabs.len().min(MAX_TAB_PREVIEW_CEILING))
        })
    }

    pub(crate) fn forget_tab(&mut self, tab: &TabId) -> bool {
        self.previews.remove(tab);
        self.previewing.remove(tab);
        let had_request = self
            .requests
            .get(tab)
            .is_some_and(|held| held.popup.is_none())
            && self.requests.remove(tab).is_some();
        self.shares.remove(tab);
        self.capturing.remove(tab);
        had_request && self.clear_previews_if_idle()
    }

    pub(crate) fn prune_previews(
        &mut self,
        open: Option<&ardia_state::BrowserState>,
        now: std::time::Instant,
    ) {
        self.previews.retain(|tab, (_, at)| {
            now.saturating_duration_since(*at) < TAB_PREVIEW_TTL
                && open.is_none_or(|state| state.tab(tab.as_str()).is_some())
        });
    }

    pub(crate) fn store_preview(
        &mut self,
        tab: TabId,
        image: std::sync::Arc<gpui::Image>,
        open: Option<&ardia_state::BrowserState>,
        now: std::time::Instant,
    ) {
        self.prune_previews(open, now);
        if open.is_some_and(|state| state.tab(tab.as_str()).is_none()) {
            return;
        }
        if let Some((existing, at)) = self.previews.get_mut(&tab)
            && existing.id() == image.id()
            && existing.bytes == image.bytes
        {
            *at = now;
            return;
        }
        self.previews.insert(tab, (image, now));
        let limit = Self::preview_limit(open);
        while self.previews.len() > limit {
            let Some(oldest) = self
                .previews
                .iter()
                .min_by_key(|(_, (_, at))| *at)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            self.previews.remove(&oldest);
        }
    }

    pub(crate) fn admit_preview(
        &mut self,
        tab: &TabId,
        state: &ardia_state::BrowserState,
        now: std::time::Instant,
        priority: bool,
    ) -> (Option<std::sync::Arc<gpui::Image>>, Option<u64>) {
        self.prune_previews(Some(state), now);
        let known = self.previews.get(tab).cloned();
        let limit = Self::preview_limit(Some(state));
        let within_cap =
            priority || known.is_some() || self.previews.len() + self.previewing.len() < limit;
        let stale = within_cap
            && !self.previewing.contains(tab)
            && state.tab(tab.as_str()).is_some()
            && known
                .as_ref()
                .is_none_or(|(_, at)| now.saturating_duration_since(*at) >= TAB_PREVIEW_REFRESH);
        let capture_gen = stale.then(|| {
            self.previewing.insert(tab.clone());
            self.preview_gen
        });
        (known.map(|(image, _)| image), capture_gen)
    }

    pub(crate) fn complete_preview(
        &mut self,
        tab: TabId,
        generation: u64,
        image: Option<std::sync::Arc<gpui::Image>>,
        open: Option<&ardia_state::BrowserState>,
        now: std::time::Instant,
    ) -> bool {
        if self.preview_gen != generation {
            return false;
        }
        self.previewing.remove(&tab);
        if let Some(image) = image {
            self.store_preview(tab, image, open, now);
        }
        true
    }

    pub(crate) fn clear_previews_if_idle(&mut self) -> bool {
        if self.requests.is_empty() {
            self.previews.clear();
            self.previewing.clear();
            self.preview_gen = self.preview_gen.wrapping_add(1);
            true
        } else {
            false
        }
    }
}
const SHARE_END_GRACE: std::time::Duration = std::time::Duration::from_millis(1500);
pub(crate) const ENGINE_OPENED_POPUP: &str = "popup_window";

pub fn audio_offer(message: &Value, support: &Value) -> Option<AudioOffer> {
    if message.get("audio").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let flag = |v: &Value, key: &str| v.get(key).and_then(Value::as_bool).unwrap_or(false);
    let system = flag(support, "system");
    let application = flag(support, "application");
    let window = match message.get("windowAudio").and_then(Value::as_str) {
        Some("window") if application => Some("application"),
        Some("window") if system => Some("system"),
        Some("system") if system => Some("system"),
        _ => None,
    };
    Some(AudioOffer {
        tab: true,
        screen: system && flag(message, "systemAudio"),
        window: window.map(str::to_owned),
    })
}

fn native_pick(source: &str) -> Option<bool> {
    use ardia_ui::media::share::{NATIVE_SCREEN_PICK, NATIVE_WINDOW_PICK};
    match source {
        NATIVE_WINDOW_PICK => Some(true),
        NATIVE_SCREEN_PICK => Some(false),
        _ => None,
    }
}

pub fn audio_for(offer: Option<&AudioOffer>, source: &str) -> Option<String> {
    let offer = offer?;
    if source.starts_with("screen:") {
        return offer.screen.then(|| "system".to_owned());
    }
    if source.starts_with("window:") {
        return offer.window.clone();
    }
    if source.starts_with(TAB_SOURCE) {
        return offer.tab.then(|| "tab".to_owned());
    }
    None
}

fn origin_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .map(|u| u.origin().ascii_serialization())
        .filter(|o| o != "null")
        .unwrap_or_default()
}

fn without_fragment(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

fn shown_in_its_window(state: &ardia_state::BrowserState, tab: &TabId) -> bool {
    state.tab(tab.as_str()).is_some_and(|listed| {
        state
            .window(listed.window_id.as_str())
            .is_some_and(|window| window.profile_id == listed.profile_id)
    })
}

fn ids_of(live: &[TabShare]) -> Vec<u64> {
    live.iter().map(|held| held.id).collect()
}

fn drop_ended(live: &mut Vec<TabShare>, ended: &[u64]) -> bool {
    let before = live.len();
    live.retain(|held| !ended.contains(&held.id));
    live.len() != before
}

fn display_id(data: &Value) -> Option<u32> {
    data.get("id")
        .and_then(Value::as_f64)
        .filter(|id| {
            id.is_finite() && *id >= 1.0 && *id <= f64::from(i32::MAX) && id.fract() == 0.0
        })
        .map(|id| id as u32)
}

impl AppCoordinator {
    pub(crate) fn note_capture_activity(&self, bridge: &crate::coordinator::Bridge, started: bool) {
        use std::sync::atomic::Ordering;
        if started {
            self.capture_possible.store(true, Ordering::Release);
        } else if self.capture_possible.load(Ordering::Relaxed)
            && bridge.share.capturing.is_empty()
            && bridge.share.popup_capturing.is_empty()
            && !bridge
                .tab_runtime
                .values()
                .any(|runtime| runtime.capturing())
        {
            self.capture_possible.store(false, Ordering::Release);
        }
    }

    pub(crate) fn note_share_event(&self, event: &EngineEvent) {
        match event {
            EngineEvent::PageMessage { tab, message } => match self.state_tab(*tab) {
                Some(listed) => self.share_page_message(&listed, None, message),
                None => self.popup_page_message(*tab, message),
            },
            EngineEvent::MediaAccessChanged { tab, access } => match self.state_tab(*tab) {
                Some(listed) => self.capture_changed(&listed, access.screen),
                None => self.popup_capture_changed(*tab, access.screen),
            },
            EngineEvent::UrlChanged { tab, url } => match self.state_tab(*tab) {
                Some(listed) => self.cancel_on_navigation(&listed),
                None => self.cancel_popup_request_on_navigation(*tab, url),
            },
            EngineEvent::DocumentCommitted { tab } => {
                self.refuse_requests(|_, held| held.popup == Some(*tab));
            }
            EngineEvent::TabWillClose { tab } => self.forget_share_popup(*tab),
            EngineEvent::TabInserted {
                window,
                tab,
                opener,
                disposition,
            } if disposition == ENGINE_OPENED_POPUP => {
                self.note_share_popup(*tab, *window, *opener)
            }
            _ => {}
        }
    }

    fn ensure_page_picker(&self) {
        if std::mem::replace(&mut self.bridge.lock().share.picker_set, true) {
            return;
        }
        if let Some(engine) = self.engine()
            && let Err(problem) =
                engine.global(GlobalCommand::SetPagesPickDisplayMedia { enabled: true })
        {
            log::debug!("pages couldn't take over the screen share picker: {problem}");
        }
    }

    fn call_engine_frame(&self, engine_tab: EngineTabId, frame: &str, kind: &str, json: String) {
        let Some(engine) = self.engine() else {
            return;
        };
        let command = if frame.is_empty() {
            TabCommand::CallPage {
                kind: kind.into(),
                json,
            }
        } else {
            TabCommand::CallFrame {
                frame: frame.into(),
                kind: kind.into(),
                json,
            }
        };
        if let Err(problem) = engine.tab_command(engine_tab, command) {
            log::debug!("{engine_tab} didn't take {kind}: {problem}");
        }
    }

    fn share_page_message(&self, tab: &TabId, popup: Option<EngineTabId>, message: &PageMessage) {
        match message.kind.as_str() {
            "displayMediaHello" => {
                self.ensure_page_picker();
                let Some(page) = popup.or_else(|| self.engine_tab(tab)) else {
                    return;
                };
                self.call_engine_frame(
                    page,
                    &message.frame_id,
                    "config",
                    json!({ "displayMediaPicker": true }).to_string(),
                );
            }
            "displayMedia" => {
                self.ensure_page_picker();
                let Some(data) = message.data() else {
                    return;
                };
                let Some(page_id) = display_id(&data) else {
                    return;
                };
                let refuse = || {
                    if let Some(page) = popup.or_else(|| self.engine_tab(tab)) {
                        self.answer_engine_page(page, &message.frame_id, page_id, None, false);
                    }
                };
                let Some(sender) = message.origin.clone().filter(|o| !o.is_empty()) else {
                    refuse();
                    return;
                };
                let support = self
                    .engine()
                    .and_then(|engine| engine.query(EngineQuery::DesktopCaptureAudio).ok())
                    .unwrap_or(Value::Null);
                let page_url = match popup {
                    Some(popup) => self
                        .engine()
                        .and_then(|engine| engine.tab_info(popup).ok())
                        .map(|info| info.url),
                    None => self
                        .store
                        .snapshot()
                        .tab(tab.as_str())
                        .map(|t| t.url.clone()),
                }
                .unwrap_or_default();
                let page_origin = Some(origin_of(&page_url))
                    .filter(|o| !o.is_empty())
                    .unwrap_or_else(|| sender.clone());
                let pending: Vec<(TabId, Option<EngineTabId>)> = self
                    .bridge
                    .lock()
                    .share
                    .requests
                    .iter()
                    .map(|(shown, held)| (shown.clone(), held.popup))
                    .collect();
                let state = self.store.snapshot();
                let window_of =
                    |shown: &TabId| state.tab(shown.as_str()).map(|t| t.window_id.clone());
                let home = window_of(tab);
                let taken = pending.iter().any(|(shown, owner)| {
                    *owner != popup
                        && (shown == tab
                            || (popup.is_some() && home.is_some() && window_of(shown) == home))
                });
                if taken {
                    refuse();
                    return;
                }
                if popup.is_some() {
                    self.refuse_requests(|shown, held| held.popup == popup && shown != tab);
                }
                let full = {
                    let bridge = self.bridge.lock();
                    bridge.share.requests.len() >= MAX_PENDING
                        && !bridge.share.requests.contains_key(tab)
                };
                if full {
                    refuse();
                    return;
                }
                if let Some(page) = popup.or_else(|| self.engine_tab(tab)) {
                    self.bridge.lock().share.native_picks.remove(&page);
                }
                let stale = {
                    let mut bridge = self.bridge.lock();
                    let request = Pending {
                        view: DisplayRequest {
                            id: uuid::Uuid::new_v4().to_string(),
                            origin: page_origin,
                            frame_origin: sender,
                            audio: audio_offer(&data, &support),
                            controller: data.get("controller").and_then(Value::as_bool)
                                == Some(true),
                        },
                        frame: message.frame_id.clone(),
                        page_id,
                        page_url,
                        webkit: false,
                        popup,
                    };
                    bridge.share.requests.insert(tab.clone(), request)
                };
                if let Some(stale) = stale {
                    self.answer_page(tab, &stale, None, false);
                }
                if popup.is_some() || self.opened_a_share_popup(tab) {
                    self.bring_forward(tab);
                }
                self.signal.emit(HostTopics::PAGE);
            }
            _ => {}
        }
    }

    pub(crate) fn answer_page(
        &self,
        tab: &TabId,
        request: &Pending,
        source: Option<&str>,
        audio: bool,
    ) {
        if request.webkit {
            crate::webkit::permissions::answer_display(tab, source);
            return;
        }
        if let Some(page) = request.popup.or_else(|| self.engine_tab(tab)) {
            self.answer_engine_page(page, &request.frame, request.page_id, source, audio);
        }
    }

    fn answer_engine_page(
        &self,
        page: EngineTabId,
        frame: &str,
        page_id: u32,
        source: Option<&str>,
        audio: bool,
    ) {
        self.call_engine_frame(
            page,
            frame,
            "displayMedia",
            json!({ "id": page_id, "sourceId": source, "audio": audio }).to_string(),
        );
    }

    pub(crate) fn tab_preview_for(
        &self,
        tab: &TabId,
        priority: bool,
    ) -> Option<std::sync::Arc<gpui::Image>> {
        let state = self.store.snapshot();
        let now = std::time::Instant::now();
        let (known, capture_gen) = self
            .bridge
            .lock()
            .share
            .admit_preview(tab, &state, now, priority);
        if let Some(generation) = capture_gen {
            self.capture_tab_preview(tab.clone(), generation);
        }
        known
    }

    fn capture_tab_preview(&self, tab: TabId, generation: u64) {
        let (Some(engine_tab), Some(engine)) = (self.engine_tab(&tab), self.engine()) else {
            let mut bridge = self.bridge.lock();
            if bridge.share.preview_gen == generation {
                bridge.share.previewing.remove(&tab);
            }
            return;
        };
        let reply = engine.devtools_call(
            engine_tab,
            "Page.captureScreenshot",
            Some(json!({ "format": "jpeg", "quality": 70, "optimizeForSpeed": true })),
            TAB_PREVIEW_DEADLINE,
        );
        let me = self.weak();
        self.spawn(async move {
            let answer = reply.await;
            let Some(me) = me.upgrade() else {
                return;
            };
            let image = answer
                .ok()
                .and_then(|value| value.get("data").and_then(Value::as_str).map(str::to_owned))
                .and_then(|data| {
                    use base64::Engine as _;
                    base64::engine::general_purpose::STANDARD.decode(data).ok()
                })
                .map(|bytes| {
                    std::sync::Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Jpeg, bytes))
                });
            let updated = {
                let state = me.store.snapshot();
                let mut bridge = me.bridge.lock();
                bridge.share.complete_preview(
                    tab,
                    generation,
                    image,
                    Some(&state),
                    std::time::Instant::now(),
                )
            };
            if updated {
                me.signal.emit(HostTopics::PAGE);
            }
        });
    }

    pub(crate) fn display_request_for(&self, tab: &TabId) -> Option<DisplayRequest> {
        self.bridge
            .lock()
            .share
            .requests
            .get(tab)
            .map(|p| p.view.clone())
    }

    pub(crate) fn answer_display_request(
        &self,
        tab: &TabId,
        shown: Option<&str>,
        source: Option<String>,
        share_audio: bool,
    ) {
        self.answer_request(tab, shown, source, share_audio, None);
    }

    fn answer_request(
        &self,
        tab: &TabId,
        shown: Option<&str>,
        source: Option<String>,
        share_audio: bool,
        share: Option<TabShare>,
    ) {
        let (request, idle) = {
            let mut bridge = self.bridge.lock();
            let current = bridge
                .share
                .requests
                .get(tab)
                .is_some_and(|held| shown.is_none_or(|id| held.view.id == id));
            let Some(request) = current.then(|| bridge.share.requests.remove(tab)).flatten() else {
                return;
            };
            let idle = bridge.share.clear_previews_if_idle();
            (request, idle)
        };
        if idle {
            crate::screen_capture::clear_thumbs();
        }
        let source = source
            .filter(|s| !s.is_empty())
            .filter(|s| crate::screen_capture::may_capture(s, self.hidden_instance()));
        if let Some(window) = source.as_deref().and_then(native_pick) {
            self.pick_natively(tab.clone(), request, window, share_audio);
            return;
        }
        self.answer_with(tab, request, source, share_audio, share);
    }

    pub(crate) fn native_display_picker(&self, tab: &TabId) -> bool {
        let (webkit, cached) = {
            let bridge = self.bridge.lock();
            (
                bridge.share.requests.get(tab).is_some_and(|p| p.webkit),
                bridge.share.native_picker,
            )
        };
        if webkit {
            return false;
        }
        if let Some(available) = cached {
            return available;
        }
        let Some(engine) = self.engine() else {
            return false;
        };
        let available = engine
            .query(EngineQuery::NativeDisplayPicker)
            .ok()
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
        self.bridge.lock().share.native_picker = Some(available);
        available
    }

    fn asking_page(&self, tab: &TabId, request: &Pending) -> Option<EngineTabId> {
        request.popup.or_else(|| self.engine_tab(tab))
    }

    fn answer_with(
        &self,
        tab: &TabId,
        request: Pending,
        source: Option<String>,
        share_audio: bool,
        share: Option<TabShare>,
    ) -> bool {
        let audio = source
            .as_deref()
            .filter(|_| share_audio)
            .and_then(|s| audio_for(request.view.audio.as_ref(), s));
        if let (false, Some(source), Some(engine_tab), Some(engine)) = (
            request.webkit,
            source.as_deref(),
            self.asking_page(tab, &request),
            self.engine(),
        ) {
            let frame = (!request.frame.is_empty()).then_some(request.frame.as_str());
            if let Err(problem) = engine.allow_desktop_capture(
                source,
                engine_tab,
                frame,
                Some(&request.view.frame_origin),
                audio.as_deref(),
            ) {
                log::warn!("{tab} couldn't capture {source}: {problem}");
                self.answer_page(tab, &request, None, false);
                self.signal.emit(HostTopics::PAGE);
                return false;
            }
            self.note_grant(tab, request.popup, share);
        }
        self.answer_page(tab, &request, source.as_deref(), audio.is_some());
        self.signal.emit(HostTopics::PAGE);
        true
    }

    fn cancel_on_navigation(&self, tab: &TabId) {
        let url = self
            .store
            .snapshot()
            .tab(tab.as_str())
            .map(|t| t.url.clone());
        let moved = self.bridge.lock().share.requests.get(tab).is_some_and(|p| {
            p.popup.is_none()
                && url
                    .as_deref()
                    .is_some_and(|u| without_fragment(u) != without_fragment(&p.page_url))
        });
        if moved {
            self.answer_display_request(tab, None, None, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_offers_follow_what_the_engine_can_capture() {
        let support = json!({ "system": true, "application": false });
        let offer = audio_offer(
            &json!({ "audio": true, "systemAudio": true, "windowAudio": "window" }),
            &support,
        )
        .unwrap();
        assert!(offer.tab && offer.screen);
        assert_eq!(offer.window.as_deref(), Some("system"));
        assert!(audio_offer(&json!({ "audio": false }), &support).is_none());
        let no_system =
            audio_offer(&json!({ "audio": true, "systemAudio": true }), &json!({})).unwrap();
        assert!(!no_system.screen && no_system.window.is_none());
        assert_eq!(
            audio_for(Some(&offer), "screen:1:0").as_deref(),
            Some("system")
        );
        assert_eq!(
            audio_for(Some(&offer), "web-contents-media-stream://1:2").as_deref(),
            Some("tab")
        );
        assert_eq!(audio_for(None, "screen:1:0"), None);
        assert_eq!(
            audio_for(Some(&offer), ardia_ui::media::share::NATIVE_SCREEN_PICK).as_deref(),
            Some("system")
        );
        assert_eq!(
            audio_for(Some(&offer), "window:7:0:s").as_deref(),
            Some("system")
        );
        assert_eq!(
            native_pick(ardia_ui::media::share::NATIVE_WINDOW_PICK),
            Some(true)
        );
        assert_eq!(
            native_pick(ardia_ui::media::share::NATIVE_SCREEN_PICK),
            Some(false)
        );
        assert_eq!(native_pick("screen:1:0"), None);
    }

    fn offer_for(
        system_audio: bool,
        window_audio: &str,
        captures_system: bool,
        captures_app: bool,
    ) -> AudioOffer {
        audio_offer(
            &json!({ "audio": true, "systemAudio": system_audio, "windowAudio": window_audio }),
            &json!({ "system": captures_system, "application": captures_app }),
        )
        .expect("the page asked for audio")
    }

    #[test]
    fn system_audio_governs_screens_and_window_audio_governs_windows_as_in_the_spec_and_chromium() {
        const APP: Option<&str> = Some("application");
        const SYSTEM: Option<&str> = Some("system");
        let window_rows = [
            ("exclude", false, false, None),
            ("exclude", false, true, None),
            ("exclude", true, false, None),
            ("exclude", true, true, None),
            ("window", false, false, None),
            ("window", false, true, APP),
            ("window", true, false, SYSTEM),
            ("window", true, true, APP),
            ("system", false, false, None),
            ("system", false, true, None),
            ("system", true, false, SYSTEM),
            ("system", true, true, SYSTEM),
        ];
        let screen_rows = [
            (false, false, None),
            (false, true, None),
            (true, false, None),
            (true, true, SYSTEM),
        ];
        for (window_audio, captures_system, captures_app, on_window) in window_rows {
            for (system_audio, screen_support, on_screen) in screen_rows {
                if screen_support != captures_system {
                    continue;
                }
                let offer = offer_for(system_audio, window_audio, captures_system, captures_app);
                let case = format!(
                    "systemAudio {system_audio}, windowAudio {window_audio}, captures system {captures_system}, app {captures_app}"
                );
                let granted = |source| audio_for(Some(&offer), source);
                assert_eq!(offer.window.as_deref(), on_window, "{case}");
                assert_eq!(granted("window:7:0:s").as_deref(), on_window, "{case}");
                assert_eq!(offer.screen, on_screen.is_some(), "{case}");
                assert_eq!(granted("screen:1:0").as_deref(), on_screen, "{case}");
                assert_eq!(
                    granted("web-contents-media-stream://1:2").as_deref(),
                    Some("tab"),
                    "{case}"
                );
                assert_eq!(granted("other:1"), None, "{case}");
                for audio in [json!(false), Value::Null] {
                    let silent = json!({ "audio": audio, "systemAudio": system_audio, "windowAudio": window_audio });
                    let support = json!({ "system": captures_system, "application": captures_app });
                    assert_eq!(audio_offer(&silent, &support), None, "{case}");
                }
            }
        }
    }

    #[test]
    fn window_audio_window_falls_back_to_system_audio_without_app_capture_even_with_system_audio_excluded()
     {
        let offer = offer_for(false, "window", true, false);
        assert_eq!(offer.window.as_deref(), Some("system"));
        assert!(!offer.screen);
    }

    fn share_test_app() -> (
        crate::control_scope::Entered,
        std::sync::Arc<AppCoordinator>,
        std::sync::Arc<ardia_engine::MockBrowserEngine>,
        TabId,
    ) {
        let scope = crate::control_scope::ControlScope::isolated();
        let store = std::sync::Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("shares"),
        ));
        let engine = std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        let shared: std::sync::Arc<dyn ardia_engine::BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(store, shared, crate::CoordinatorConfig::default());
        app.set_waker(|| {});
        app.start();
        pump_share(&app);
        let tab = app
            .store
            .snapshot()
            .tabs
            .keys()
            .next()
            .cloned()
            .expect("initial tab");
        app.dispatch_quietly(ardia_state::actions::Action::UpdatePage {
            tab: tab.clone(),
            update: ardia_state::PageUpdate {
                url: Some("https://meet.example/call".into()),
                ..Default::default()
            },
        });
        (scope, app, engine, tab)
    }

    fn pump_share(app: &AppCoordinator) {
        for _ in 0..24 {
            if app.pump().rounds == 0 && app.poll_parked() == 0 {
                break;
            }
        }
    }

    fn send_display_request(app: &AppCoordinator, tab: &TabId, id: u32) {
        app.note_share_event(&EngineEvent::PageMessage {
            tab: app.engine_tab(tab).expect("the tab's page"),
            message: PageMessage {
                kind: "displayMedia".into(),
                json: json!({
                    "id": id,
                    "audio": true,
                    "systemAudio": true,
                    "windowAudio": "window",
                    "controller": true
                })
                .to_string(),
                frame_id: "frame-1".into(),
                origin: Some("https://meet.example".into()),
                main_frame: true,
            },
        });
    }

    #[test]
    fn native_pick_grants_and_answers_on_pick_and_cancels_cleanly() {
        let (_scope, app, engine, tab) = share_test_app();
        engine.set_native_display_picker(true);
        send_display_request(&app, &tab, 1);
        assert!(app.native_display_picker(&tab));

        engine.push_native_display_pick(Some("window:42:0:s".into()));
        app.answer_display_request(
            &tab,
            None,
            Some(ardia_ui::media::share::NATIVE_WINDOW_PICK.into()),
            false,
        );
        pump_share(&app);
        let calls = engine.calls();
        assert!(calls.iter().any(|call| matches!(
            call,
            ardia_engine::mock::MockCall::PickNativeDisplaySource { window: true }
        )));
        assert!(calls.iter().any(|call| matches!(
            call,
            ardia_engine::mock::MockCall::Global(GlobalCommand::AllowDesktopCapture {
                source_id,
                ..
            }) if source_id == "window:42:0:s"
        )));

        send_display_request(&app, &tab, 2);
        engine.push_native_display_pick(None);
        app.answer_display_request(
            &tab,
            None,
            Some(ardia_ui::media::share::NATIVE_SCREEN_PICK.into()),
            false,
        );
        pump_share(&app);
        let grants = engine
            .calls()
            .into_iter()
            .filter(|call| {
                matches!(
                    call,
                    ardia_engine::mock::MockCall::Global(GlobalCommand::AllowDesktopCapture { .. })
                )
            })
            .count();
        assert_eq!(grants, 1);
    }

    #[test]
    fn native_pick_closes_session_without_grant_when_requesting_frame_is_gone() {
        let (_scope, app, engine, tab) = share_test_app();
        engine.set_native_display_picker(true);
        engine.hold_native_display_picks(true);
        send_display_request(&app, &tab, 8);
        app.answer_display_request(
            &tab,
            None,
            Some(ardia_ui::media::share::NATIVE_SCREEN_PICK.into()),
            false,
        );
        engine.remove_frame("frame-1");
        assert!(engine.finish_native_display_pick(Some("screen:3:0:s".into())));
        pump_share(&app);
        let calls = engine.calls();
        assert!(calls.iter().any(|call| matches!(
            call,
            ardia_engine::mock::MockCall::Global(GlobalCommand::CloseNativeDisplaySource { source_id })
                if source_id == "screen:3:0:s"
        )));
        assert!(!calls.iter().any(|call| matches!(
            call,
            ardia_engine::mock::MockCall::Global(GlobalCommand::AllowDesktopCapture { .. })
        )));
    }

    #[test]
    fn native_pick_closes_session_without_grant_when_tab_navigates_away_and_back() {
        let (_scope, app, engine, tab) = share_test_app();
        let engine_tab = app.engine_tab(&tab).expect("engine tab");
        let load = |url: &str| {
            ardia_engine::BrowserEngine::tab_command(
                engine.as_ref(),
                engine_tab,
                TabCommand::LoadUrl {
                    url: url.into(),
                    user_initiated: true,
                },
            )
            .expect("load");
            pump_share(&app);
        };
        load("https://meet.example/call");
        engine.set_native_display_picker(true);
        engine.hold_native_display_picks(true);
        send_display_request(&app, &tab, 9);
        app.answer_display_request(
            &tab,
            None,
            Some(ardia_ui::media::share::NATIVE_WINDOW_PICK.into()),
            false,
        );
        load("https://other.example/next");
        load("https://meet.example/call");
        assert_eq!(
            app.store
                .snapshot()
                .tab(tab.as_str())
                .map(|t| t.url.clone()),
            Some("https://meet.example/call".into())
        );
        assert!(engine.finish_native_display_pick(Some("window:77:0:s".into())));
        pump_share(&app);
        let calls = engine.calls();
        assert!(calls.iter().any(|call| matches!(
            call,
            ardia_engine::mock::MockCall::Global(GlobalCommand::CloseNativeDisplaySource { source_id })
                if source_id == "window:77:0:s"
        )));
        assert!(!calls.iter().any(|call| matches!(
            call,
            ardia_engine::mock::MockCall::Global(GlobalCommand::AllowDesktopCapture { .. })
        )));
    }

    #[test]
    fn native_pick_closes_session_without_grant_when_tab_navigates() {
        let (_scope, app, engine, tab) = share_test_app();
        engine.set_native_display_picker(true);
        engine.hold_native_display_picks(true);
        send_display_request(&app, &tab, 7);
        app.answer_display_request(
            &tab,
            None,
            Some(ardia_ui::media::share::NATIVE_WINDOW_PICK.into()),
            false,
        );
        app.dispatch_quietly(ardia_state::actions::Action::UpdatePage {
            tab,
            update: ardia_state::PageUpdate {
                url: Some("https://other.example/next".into()),
                ..Default::default()
            },
        });
        assert!(engine.finish_native_display_pick(Some("window:99:0:s".into())));
        pump_share(&app);
        let calls = engine.calls();
        assert!(calls.iter().any(|call| matches!(
            call,
            ardia_engine::mock::MockCall::Global(GlobalCommand::CloseNativeDisplaySource { source_id })
                if source_id == "window:99:0:s"
        )));
        assert!(!calls.iter().any(|call| matches!(
            call,
            ardia_engine::mock::MockCall::Global(GlobalCommand::AllowDesktopCapture { .. })
        )));
    }

    #[test]
    fn a_prioritized_tab_gets_a_preview_when_the_picker_is_past_its_cap() {
        let (_scope, app, _engine, _tab) = share_test_app();
        let window = app
            .store()
            .snapshot()
            .windows
            .keys()
            .next()
            .cloned()
            .expect("win");
        while app.store().snapshot().tabs.len() <= MAX_TAB_PREVIEW_CEILING + 4 {
            let _ = app.store().dispatch(ardia_state::Action::NewTab {
                window: window.clone(),
                tab: ardia_state::actions::NewTab::default(),
            });
        }
        let state = app.store().snapshot();
        let mut tabs: Vec<TabId> = state.tabs.keys().cloned().collect();
        tabs.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        let mut share = ShareState::default();
        let start = std::time::Instant::now();
        let image = |b: u8| {
            std::sync::Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Jpeg,
                vec![b, 7, 7],
            ))
        };
        for (i, tab) in tabs.iter().take(MAX_TAB_PREVIEW_CEILING).enumerate() {
            let (_, generation) = share.admit_preview(tab, &state, start, false);
            let generation = generation.expect("room below the cap");
            assert!(share.complete_preview(
                tab.clone(),
                generation,
                Some(image((i % 250) as u8)),
                Some(&state),
                start + std::time::Duration::from_millis(i as u64),
            ));
        }
        assert_eq!(share.previews.len(), MAX_TAB_PREVIEW_CEILING);

        let later = tabs[MAX_TAB_PREVIEW_CEILING + 2].clone();
        let now = start + std::time::Duration::from_secs(1);
        assert_eq!(
            share.admit_preview(&later, &state, now, false),
            (None, None)
        );
        let (known, generation) = share.admit_preview(&later, &state, now, true);
        assert!(known.is_none());
        let generation = generation.expect("a selected tab past the cap still asks for a preview");
        assert!(share.complete_preview(
            later.clone(),
            generation,
            Some(image(251)),
            Some(&state),
            now,
        ));
        assert_eq!(share.previews.len(), MAX_TAB_PREVIEW_CEILING);
        assert!(share.previews.contains_key(&later));
        assert!(!share.previews.contains_key(&tabs[0]));
        let (known, generation) = share.admit_preview(&later, &state, now, true);
        assert!(known.is_some());
        assert_eq!(generation, None);
    }

    #[test]
    fn tab_previews_prune_closed_expired_and_excess_entries_and_reuse_identical_bytes() {
        let mut share = ShareState::default();
        let start = std::time::Instant::now();
        let make = |b: u8| {
            std::sync::Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Jpeg,
                vec![b, 2, 3],
            ))
        };
        for i in 0..(MAX_TAB_PREVIEWS + 8) {
            share.store_preview(
                TabId::from(format!("tab-{i}")),
                make((i % 250) as u8),
                None,
                start + std::time::Duration::from_millis(i as u64),
            );
        }
        assert_eq!(share.previews.len(), MAX_TAB_PREVIEWS);
        assert!(!share.previews.contains_key(&TabId::from("tab-0")));

        let kept = TabId::from(format!("tab-{}", MAX_TAB_PREVIEWS + 4));
        let before = std::sync::Arc::clone(&share.previews.get(&kept).expect("kept").0);
        share.store_preview(
            kept.clone(),
            make(((MAX_TAB_PREVIEWS + 4) % 250) as u8),
            None,
            start + std::time::Duration::from_secs(6),
        );
        let after = std::sync::Arc::clone(&share.previews.get(&kept).expect("still kept").0);
        assert!(std::sync::Arc::ptr_eq(&before, &after));

        let requester = TabId::from("tab-req");
        share.requests.insert(
            requester.clone(),
            Pending {
                view: DisplayRequest {
                    id: "req-1".into(),
                    origin: "https://meet.example".into(),
                    frame_origin: "https://meet.example".into(),
                    audio: None,
                    controller: false,
                },
                frame: String::new(),
                page_id: 1,
                page_url: "https://meet.example".into(),
                webkit: false,
                popup: None,
            },
        );
        assert!(!share.forget_tab(&kept));
        assert!(!share.previews.contains_key(&kept));
        assert!(!share.previews.is_empty());

        assert!(share.forget_tab(&requester));
        assert!(!share.requests.contains_key(&requester));
        assert!(share.previews.is_empty());

        share.store_preview(TabId::from("tab-ttl"), make(99), None, start);
        share.prune_previews(
            None,
            start + TAB_PREVIEW_TTL + std::time::Duration::from_secs(10),
        );
        assert!(share.previews.is_empty());

        let (_scope, app, _engine, _tab) = share_test_app();
        let window = app
            .store()
            .snapshot()
            .windows
            .keys()
            .next()
            .cloned()
            .expect("win");
        for _ in 0..70 {
            let _ = app.store().dispatch(ardia_state::Action::NewTab {
                window: window.clone(),
                tab: ardia_state::actions::NewTab::default(),
            });
        }
        let open_state = app.store().snapshot();
        assert!(open_state.tabs.len() >= 70);
        let tabs: Vec<TabId> = open_state.tabs.keys().cloned().collect();
        for (i, tab) in tabs.iter().enumerate() {
            share.store_preview(
                tab.clone(),
                make((i % 250) as u8),
                Some(&open_state),
                start + std::time::Duration::from_millis(i as u64),
            );
        }
        assert_eq!(
            share.previews.len(),
            open_state.tabs.len(),
            "a 70-tab picker must retain all active tab previews without thrashing"
        );

        let stale_gen = share.preview_gen;
        let first_tab = tabs[0].clone();
        share.previewing.insert(first_tab.clone());
        assert!(share.clear_previews_if_idle());
        assert!(share.previews.is_empty());
        assert!(!share.complete_preview(
            first_tab,
            stale_gen,
            Some(make(9)),
            Some(&open_state),
            start + std::time::Duration::from_secs(1),
        ));
        assert!(
            share.previews.is_empty(),
            "late capture from before dismissal must not refill the cleared cache"
        );
    }

    fn huddle_popup(
        app: &AppCoordinator,
        engine: &ardia_engine::MockBrowserEngine,
        opener: &TabId,
    ) -> ardia_engine::EngineTabId {
        let home = app
            .engine_window(&app.window_of(opener).expect("the opener's window"))
            .expect("the opener's engine window");
        let opener_page = app.engine_tab(opener).expect("the opener's page");
        let popup = engine
            .simulate_link_tab(home, opener_page, "popup")
            .expect("a popup");
        pump_share(app);
        load_popup(app, engine, popup, "https://huddle.example/room");
        popup
    }

    fn load_popup(
        app: &AppCoordinator,
        engine: &ardia_engine::MockBrowserEngine,
        popup: ardia_engine::EngineTabId,
        url: &str,
    ) {
        ardia_engine::BrowserEngine::tab_command(
            engine,
            popup,
            TabCommand::LoadUrl {
                url: url.into(),
                user_initiated: false,
            },
        )
        .expect("load");
        pump_share(app);
    }

    fn popup_asks_to_share(
        app: &AppCoordinator,
        engine: &ardia_engine::MockBrowserEngine,
        popup: ardia_engine::EngineTabId,
        id: u32,
    ) {
        engine.emit(EngineEvent::PageMessage {
            tab: popup,
            message: PageMessage {
                kind: "displayMedia".into(),
                json: json!({
                    "id": id,
                    "audio": false,
                    "systemAudio": false,
                    "windowAudio": "system",
                    "controller": false
                })
                .to_string(),
                frame_id: "popup-frame".into(),
                origin: Some("https://huddle.example".into()),
                main_frame: true,
            },
        });
        pump_share(app);
    }

    fn answers_to(
        engine: &ardia_engine::MockBrowserEngine,
        popup: ardia_engine::EngineTabId,
    ) -> Vec<Value> {
        engine
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                ardia_engine::mock::MockCall::Tab(
                    tab,
                    TabCommand::CallFrame { frame, kind, json },
                ) if tab == popup && frame == "popup-frame" && kind == "displayMedia" => {
                    serde_json::from_str(&json).ok()
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_popup_windows_share_request_gets_the_picker_in_its_home_window_and_the_answer_in_the_popup()
     {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        assert!(
            app.state_tab(popup).is_none(),
            "a popup window isn't listed"
        );
        let _ = app.take_effects();

        popup_asks_to_share(&app, &engine, popup, 3);
        let request = app
            .display_request_for(&tab)
            .expect("the window that opened the popup shows the picker");
        assert_eq!(request.origin, "https://huddle.example");
        assert!(
            app.take_effects().iter().any(|effect| matches!(
                effect,
                crate::coordinator::ShellEffect::FocusWindow { window }
                    if Some(window) == app.window_of(&tab).as_ref()
            )),
            "the window with the picker comes forward"
        );
        assert!(answers_to(&engine, popup).is_empty());

        app.answer_display_request(&tab, None, Some("screen:1:0".into()), false);
        pump_share(&app);
        assert!(app.display_request_for(&tab).is_none());
        let popup_page = engine.calls().into_iter().any(|call| {
            matches!(
                call,
                ardia_engine::mock::MockCall::Global(GlobalCommand::AllowDesktopCapture {
                    source_id,
                    tab: granted,
                    ..
                }) if source_id == "screen:1:0" && granted == popup
            )
        });
        assert!(popup_page, "the grant goes to the popup's page");
        assert_eq!(
            answers_to(&engine, popup),
            vec![json!({ "id": 3, "sourceId": "screen:1:0", "audio": false })]
        );
        let opener_page = app.engine_tab(&tab).expect("the opener's page");
        assert!(!engine.calls().into_iter().any(|call| matches!(
            call,
            ardia_engine::mock::MockCall::Tab(tab, TabCommand::CallFrame { kind, .. })
                if tab == opener_page && kind == "displayMedia"
        )));
    }

    fn focuses_window_of(app: &AppCoordinator, tab: &TabId) -> bool {
        app.take_effects().iter().any(|effect| {
            matches!(
                effect,
                crate::coordinator::ShellEffect::FocusWindow { window }
                    if Some(window) == app.window_of(tab).as_ref()
            )
        })
    }

    #[test]
    fn an_opener_asking_to_share_for_its_huddle_popup_brings_its_picker_forward() {
        let (_scope, app, engine, tab) = share_test_app();
        send_display_request(&app, &tab, 6);
        pump_share(&app);
        assert!(app.display_request_for(&tab).is_some());
        assert!(
            !focuses_window_of(&app, &tab),
            "a tab without a popup asks in place"
        );
        app.answer_display_request(&tab, None, None, false);
        pump_share(&app);

        let _popup = huddle_popup(&app, &engine, &tab);
        let _ = app.take_effects();
        send_display_request(&app, &tab, 7);
        pump_share(&app);
        assert!(
            app.display_request_for(&tab).is_some(),
            "the opener's own request shows the picker in its window"
        );
        assert!(
            focuses_window_of(&app, &tab),
            "the click was in the huddle popup, so the opener's window comes forward with the picker"
        );
    }

    #[test]
    fn a_popup_windows_share_request_ends_when_it_navigates_or_closes() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);

        popup_asks_to_share(&app, &engine, popup, 4);
        assert!(app.display_request_for(&tab).is_some());
        load_popup(&app, &engine, popup, "https://huddle.example/left");
        assert!(app.display_request_for(&tab).is_none());
        assert_eq!(
            answers_to(&engine, popup),
            vec![json!({ "id": 4, "sourceId": null, "audio": false })]
        );

        popup_asks_to_share(&app, &engine, popup, 5);
        assert!(app.display_request_for(&tab).is_some());
        engine.emit(EngineEvent::TabWillClose { tab: popup });
        pump_share(&app);
        assert!(app.display_request_for(&tab).is_none());
        assert_eq!(answers_to(&engine, popup).len(), 1);
    }

    #[test]
    fn a_popup_windows_share_request_is_refused_not_left_pending_when_nothing_can_show_it() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        let home = app
            .engine_window(&app.window_of(&tab).expect("the opener's window"))
            .expect("the opener's engine window");
        let opener_page = app.engine_tab(&tab).expect("the opener's page");
        {
            let mut bridge = app.bridge.lock();
            bridge.tabs.remove_right(&opener_page);
            bridge.windows.remove_right(&home);
        }

        popup_asks_to_share(&app, &engine, popup, 6);
        assert!(app.display_request_for(&tab).is_none());
        assert_eq!(
            answers_to(&engine, popup),
            vec![json!({ "id": 6, "sourceId": null, "audio": false })]
        );
    }

    #[test]
    fn a_popup_windows_share_request_does_not_take_over_a_picker_its_window_already_shows() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        send_display_request(&app, &tab, 1);

        popup_asks_to_share(&app, &engine, popup, 7);
        assert_eq!(
            app.display_request_for(&tab).map(|request| request.origin),
            Some("https://meet.example".into())
        );
        assert_eq!(
            answers_to(&engine, popup),
            vec![json!({ "id": 7, "sourceId": null, "audio": false })]
        );
    }

    fn second_tab(app: &AppCoordinator, url: &str) -> TabId {
        let window = app
            .store
            .snapshot()
            .windows
            .keys()
            .next()
            .cloned()
            .expect("a window");
        let before: HashSet<TabId> = app.store.snapshot().tabs.keys().cloned().collect();
        app.dispatch_quietly(Action::NewTab {
            window,
            tab: ardia_state::actions::NewTab {
                url: Some(url.into()),
                ..Default::default()
            },
        });
        pump_share(app);
        let added = app
            .store
            .snapshot()
            .tabs
            .keys()
            .find(|tab| !before.contains(*tab))
            .cloned()
            .expect("the new tab");
        app.dispatch_quietly(Action::UpdatePage {
            tab: added.clone(),
            update: ardia_state::PageUpdate {
                url: Some(url.into()),
                ..Default::default()
            },
        });
        added
    }

    fn stopped(engine: &ardia_engine::MockBrowserEngine, page: ardia_engine::EngineTabId) -> bool {
        engine.calls().into_iter().any(|call| {
            matches!(
                call,
                ardia_engine::mock::MockCall::TabAction(tab, TabAction::StopCapture) if tab == page
            )
        })
    }

    #[test]
    fn a_popup_opened_by_a_popup_window_gets_the_picker_too() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        let home = app
            .engine_window(&app.window_of(&tab).expect("the opener's window"))
            .expect("the opener's engine window");
        let nested = engine
            .simulate_link_tab(home, popup, ENGINE_OPENED_POPUP)
            .expect("a popup opened by the popup");
        pump_share(&app);
        assert!(
            app.state_tab(nested).is_none(),
            "a nested popup isn't listed"
        );
        let other = second_tab(&app, "https://other.example/");
        app.dispatch_quietly(Action::ActivateTab { tab: other.clone() });

        popup_asks_to_share(&app, &engine, nested, 11);
        assert!(
            app.display_request_for(&tab).is_some(),
            "the picker opens where the outer popup's picker would"
        );
        assert!(app.display_request_for(&other).is_none());
        app.answer_display_request(&tab, None, Some("screen:1:0".into()), false);
        pump_share(&app);
        assert!(answers_to(&engine, nested).contains(&json!({
            "id": 11,
            "sourceId": "screen:1:0",
            "audio": false
        })));
    }

    #[test]
    fn a_popup_windows_share_request_is_refused_when_the_tab_showing_its_picker_closes() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        popup_asks_to_share(&app, &engine, popup, 12);
        assert!(app.display_request_for(&tab).is_some());

        let other = second_tab(&app, "https://other.example/");
        app.dispatch_quietly(Action::CloseTabs {
            tabs: vec![tab.clone()],
            last_closes_window: false,
        });
        pump_share(&app);
        assert!(app.store.snapshot().tab(other.as_str()).is_some());
        assert!(app.display_request_for(&tab).is_none());
        assert_eq!(
            answers_to(&engine, popup),
            vec![json!({ "id": 12, "sourceId": null, "audio": false })]
        );
    }

    #[test]
    fn a_popup_windows_share_request_ends_when_it_reloads_the_same_page() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        popup_asks_to_share(&app, &engine, popup, 13);
        assert!(app.display_request_for(&tab).is_some());

        ardia_engine::BrowserEngine::tab_command(engine.as_ref(), popup, TabCommand::Reload)
            .expect("reload");
        pump_share(&app);
        assert!(app.display_request_for(&tab).is_none());
        assert_eq!(
            answers_to(&engine, popup),
            vec![json!({ "id": 13, "sourceId": null, "audio": false })]
        );
    }

    #[test]
    fn a_popup_windows_newer_share_request_replaces_its_older_one_in_another_tab() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        let home = app
            .engine_window(&app.window_of(&tab).expect("the opener's window"))
            .expect("the opener's engine window");
        app.note_share_popup(popup, home, None);
        popup_asks_to_share(&app, &engine, popup, 14);
        assert!(app.display_request_for(&tab).is_some());

        let other = second_tab(&app, "https://other.example/");
        app.dispatch_quietly(Action::ActivateTab { tab: other.clone() });
        popup_asks_to_share(&app, &engine, popup, 15);
        assert!(app.display_request_for(&tab).is_none());
        assert!(app.display_request_for(&other).is_some());
        assert_eq!(
            answers_to(&engine, popup),
            vec![json!({ "id": 14, "sourceId": null, "audio": false })]
        );

        engine.emit(EngineEvent::TabWillClose { tab: popup });
        pump_share(&app);
        assert!(app.bridge.lock().share.requests.is_empty());
    }

    #[test]
    fn a_popup_windows_capture_shows_on_the_tab_that_showed_its_picker_and_can_be_stopped() {
        use ardia_ui::host::UiHost as _;
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        let other = second_tab(&app, "https://docs.example/");
        let other_page = app.engine_tab(&other).expect("the shared tab's page");
        engine
            .set_capture_source(other_page, Some("web-contents-media-stream://9:9"))
            .expect("capture source");
        send_display_request(&app, &tab, 1);
        app.share_tab_with(&tab, None, &other, false);
        pump_share(&app);

        popup_asks_to_share(&app, &engine, popup, 16);
        app.share_tab_with(&tab, None, &other, false);
        pump_share(&app);
        assert!(answers_to(&engine, popup).contains(&json!({
            "id": 16,
            "sourceId": "web-contents-media-stream://9:9",
            "audio": false
        })));
        assert!(app.tab_capture(&tab).is_none());

        engine.simulate_capture(popup, true).expect("capture");
        pump_share(&app);
        assert_eq!(
            app.tab_capture(&tab),
            Some(ardia_ui::host_data::CaptureBadge::Screen)
        );
        assert!(app.media_access(&tab).screen);
        assert!(app.shared_tab(&other));
        use ardia_state::tab_use::TabUse;
        let sharing = |tab: &TabId| app.store.snapshot().tabs[tab].live.in_use == TabUse::SHARING;
        assert!(sharing(&tab) && sharing(&other));
        assert_eq!(
            app.tab_capture(&other),
            Some(ardia_ui::host_data::CaptureBadge::Screen)
        );
        let (capturer, share) = app.share_bar_for(&other).expect("the share bar");
        assert_eq!(capturer, tab);
        assert_eq!(share.captured, other);

        app.stop_sharing(&capturer, &share);
        assert!(stopped(&engine, popup));
        assert!(!stopped(
            &engine,
            app.engine_tab(&tab).expect("the opener's page")
        ));

        engine.simulate_capture(popup, false).expect("capture ends");
        pump_share(&app);
        assert!(app.tab_capture(&tab).is_none());
        assert!(!app.shared_tab(&other));
        assert!(!sharing(&tab) && !sharing(&other));
        assert!(
            !app.capture_possible
                .load(std::sync::atomic::Ordering::Acquire)
        );
    }

    #[test]
    fn share_bar_actions_act_on_the_share_the_bar_shows() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        let other = second_tab(&app, "https://docs.example/");
        let tab_page = app.engine_tab(&tab).expect("the opener's page");
        let other_page = app.engine_tab(&other).expect("the shared tab's page");
        engine
            .set_capture_source(other_page, Some("web-contents-media-stream://9:9"))
            .expect("capture source");
        send_display_request(&app, &tab, 1);
        app.share_tab_with(&tab, None, &other, false);
        engine.simulate_capture(tab_page, true).expect("capture");
        pump_share(&app);
        let (_, own) = app.share_bar_for(&other).expect("the tab's own bar");
        app.dismiss_share_bar(&tab, &own, &other);

        popup_asks_to_share(&app, &engine, popup, 17);
        app.share_tab_with(&tab, None, &other, false);
        engine.simulate_capture(popup, true).expect("capture");
        pump_share(&app);
        let (capturer, shown) = app.share_bar_for(&other).expect("the popup's bar");
        assert_eq!(shown.origin, "https://huddle.example");

        app.stop_sharing(&capturer, &shown);
        assert!(stopped(&engine, popup));
        assert!(
            !stopped(&engine, tab_page),
            "the dismissed share keeps going"
        );

        app.dismiss_share_bar(&capturer, &shown, &other);
        assert!(app.share_bar_for(&other).is_none());
    }

    #[test]
    fn an_outgoing_share_bar_never_acts_on_another_capture() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        let other = second_tab(&app, "https://docs.example/");
        let tab_page = app.engine_tab(&tab).expect("the opener's page");
        let other_page = app.engine_tab(&other).expect("the shared tab's page");
        engine
            .set_capture_source(other_page, Some("web-contents-media-stream://9:9"))
            .expect("capture source");
        popup_asks_to_share(&app, &engine, popup, 25);
        app.share_tab_with(&tab, None, &other, false);
        engine.simulate_capture(popup, true).expect("capture");
        pump_share(&app);
        let (capturer, shown) = app.share_bar_for(&other).expect("the popup's bar");

        engine.simulate_capture(popup, false).expect("capture ends");
        engine
            .simulate_capture(tab_page, true)
            .expect("the opener shares a screen");
        pump_share(&app);
        app.stop_sharing(&capturer, &shown);
        assert!(!stopped(&engine, tab_page));
        assert!(!stopped(&engine, popup));
    }

    #[test]
    fn cancelling_a_second_request_keeps_the_live_tab_shares_controls() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        let other = second_tab(&app, "https://docs.example/");
        let other_page = app.engine_tab(&other).expect("the shared tab's page");
        engine
            .set_capture_source(other_page, Some("web-contents-media-stream://9:9"))
            .expect("capture source");
        popup_asks_to_share(&app, &engine, popup, 21);
        app.share_tab_with(&tab, None, &other, false);
        engine.simulate_capture(popup, true).expect("capture");
        pump_share(&app);
        assert!(app.shared_tab(&other));

        engine.set_native_display_picker(true);
        engine.push_native_display_pick(None);
        popup_asks_to_share(&app, &engine, popup, 22);
        app.answer_display_request(
            &tab,
            None,
            Some(ardia_ui::media::share::NATIVE_SCREEN_PICK.into()),
            false,
        );
        pump_share(&app);
        assert!(app.shared_tab(&other));
        assert!(app.share_bar_for(&other).is_some());
    }

    #[test]
    fn a_picker_click_answers_only_the_request_it_showed() {
        let (_scope, app, engine, tab) = share_test_app();
        send_display_request(&app, &tab, 1);
        let shown = app.display_request_for(&tab).expect("the first picker").id;
        send_display_request(&app, &tab, 2);

        app.answer_display_request(&tab, Some(&shown), Some("screen:1:0".into()), false);
        pump_share(&app);
        assert!(
            app.display_request_for(&tab)
                .is_some_and(|newer| newer.id != shown)
        );
        assert!(!engine.calls().into_iter().any(|call| matches!(
            call,
            ardia_engine::mock::MockCall::Global(GlobalCommand::AllowDesktopCapture { .. })
        )));
    }

    #[test]
    fn a_popup_pick_in_flight_is_dropped_when_the_tab_showing_its_picker_closes() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        let other = second_tab(&app, "https://other.example/");
        engine.set_native_display_picker(true);
        engine.hold_native_display_picks(true);
        popup_asks_to_share(&app, &engine, popup, 26);
        app.answer_display_request(
            &tab,
            None,
            Some(ardia_ui::media::share::NATIVE_SCREEN_PICK.into()),
            false,
        );
        app.dispatch_quietly(Action::CloseTabs {
            tabs: vec![tab],
            last_closes_window: false,
        });
        pump_share(&app);
        assert!(app.store.snapshot().tab(other.as_str()).is_some());

        assert!(engine.finish_native_display_pick(Some("screen:3:0:s".into())));
        pump_share(&app);
        let calls = engine.calls();
        assert!(calls.iter().any(|call| matches!(
            call,
            ardia_engine::mock::MockCall::Global(GlobalCommand::CloseNativeDisplaySource { source_id })
                if source_id == "screen:3:0:s"
        )));
        assert!(!calls.iter().any(|call| matches!(
            call,
            ardia_engine::mock::MockCall::Global(GlobalCommand::AllowDesktopCapture { .. })
        )));
    }

    fn popup_share_ids(app: &AppCoordinator, popup: ardia_engine::EngineTabId) -> Vec<u64> {
        app.bridge
            .lock()
            .share
            .popup_shares
            .get(&popup)
            .map(|live| ids_of(live))
            .unwrap_or_default()
    }

    #[test]
    fn an_ended_share_cleanup_leaves_a_newer_share_alone() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        let other = second_tab(&app, "https://docs.example/");
        let other_page = app.engine_tab(&other).expect("the shared tab's page");
        engine
            .set_capture_source(other_page, Some("web-contents-media-stream://9:9"))
            .expect("capture source");
        popup_asks_to_share(&app, &engine, popup, 27);
        app.share_tab_with(&tab, None, &other, false);
        let ended = popup_share_ids(&app, popup);

        popup_asks_to_share(&app, &engine, popup, 28);
        app.share_tab_with(&tab, None, &other, false);
        let newest = popup_share_ids(&app, popup);
        app.end_idle_popup_share(popup, &ended);
        assert_eq!(popup_share_ids(&app, popup), newest);

        app.end_idle_popup_share(popup, &newest);
        assert!(popup_share_ids(&app, popup).is_empty());
    }

    #[test]
    fn share_bar_controls_act_on_the_popups_share_when_the_opener_shares_the_same_tab() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        load_popup(&app, &engine, popup, "https://meet.example/huddle");
        let other = second_tab(&app, "https://docs.example/");
        let third = second_tab(&app, "https://notes.example/");
        let tab_page = app.engine_tab(&tab).expect("the opener's page");
        let other_page = app.engine_tab(&other).expect("the shared tab's page");
        engine
            .set_capture_source(other_page, Some("web-contents-media-stream://9:9"))
            .expect("capture source");
        send_display_request(&app, &tab, 1);
        app.share_tab_with(&tab, None, &other, false);
        engine.simulate_capture(tab_page, true).expect("capture");
        pump_share(&app);
        let (_, own) = app.share_bar_for(&other).expect("the opener's bar");
        app.dismiss_share_bar(&tab, &own, &other);

        popup_asks_to_share(&app, &engine, popup, 29);
        app.share_tab_with(&tab, None, &other, false);
        engine.simulate_capture(popup, true).expect("capture");
        pump_share(&app);
        let (capturer, shown) = app.share_bar_for(&other).expect("the popup's bar");
        assert_eq!(capturer, tab);
        assert_eq!(
            (&shown.captured, &shown.origin),
            (&own.captured, &own.origin)
        );
        assert_ne!(shown.id, own.id);

        app.share_instead(&capturer, &shown, &third);
        let held = |app: &AppCoordinator| {
            let bridge = app.bridge.lock();
            (
                bridge
                    .share
                    .shares
                    .get(&tab)
                    .and_then(|live| live.first())
                    .map(|own| own.captured.clone()),
                bridge
                    .share
                    .popup_shares
                    .get(&popup)
                    .and_then(|live| live.first())
                    .map(|popups| popups.captured.clone()),
            )
        };
        assert_eq!(held(&app), (Some(other), Some(third.clone())));

        let switched = app.bridge.lock().share.popup_shares[&popup][0].clone();
        assert_eq!(switched.id, shown.id);
        app.dismiss_share_bar(&capturer, &switched, &third);
        {
            let bridge = app.bridge.lock();
            assert!(
                bridge.share.popup_shares[&popup][0]
                    .dismissed
                    .contains(&third)
            );
            assert!(!bridge.share.shares[&tab][0].dismissed.contains(&third));
        }

        app.stop_sharing(&capturer, &switched);
        assert!(stopped(&engine, popup));
        assert!(!stopped(&engine, tab_page));
    }

    #[test]
    fn a_popup_picker_skips_an_opener_moved_out_of_the_popups_window() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        if let Some(origin) = app.bridge.lock().share.popups.get_mut(&popup) {
            origin.home = ardia_engine::EngineWindowId::from_raw(999_999).expect("an id");
        }

        popup_asks_to_share(&app, &engine, popup, 30);
        assert!(app.display_request_for(&tab).is_none());
        assert_eq!(
            answers_to(&engine, popup),
            vec![json!({ "id": 30, "sourceId": null, "audio": false })]
        );
    }

    #[test]
    fn a_tab_share_record_changes_only_once_the_engine_grants_the_new_tab() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        let first = second_tab(&app, "https://docs.example/");
        let next = second_tab(&app, "https://notes.example/");
        for (shared, source) in [
            (&first, "web-contents-media-stream://9:9"),
            (&next, "web-contents-media-stream://9:10"),
        ] {
            let page = app.engine_tab(shared).expect("the shared tab's page");
            engine
                .set_capture_source(page, Some(source))
                .expect("capture source");
        }
        popup_asks_to_share(&app, &engine, popup, 31);
        app.share_tab_with(&tab, None, &first, false);
        engine.simulate_capture(popup, true).expect("capture");
        pump_share(&app);

        engine.refuse_desktop_capture(popup, true);
        popup_asks_to_share(&app, &engine, popup, 32);
        app.share_tab_with(&tab, None, &next, false);
        pump_share(&app);
        assert!(app.shared_tab(&first));
        assert!(!app.shared_tab(&next));

        engine.refuse_desktop_capture(popup, false);
        popup_asks_to_share(&app, &engine, popup, 33);
        app.share_tab_with(&tab, None, &next, false);
        pump_share(&app);
        assert!(app.shared_tab(&next));
        assert!(app.shared_tab(&first), "the first share keeps streaming");
    }

    #[test]
    fn a_popup_sharing_two_tabs_keeps_both_marked_while_it_captures() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        let first = second_tab(&app, "https://docs.example/");
        let next = second_tab(&app, "https://notes.example/");
        for (shared, source) in [
            (&first, "web-contents-media-stream://9:9"),
            (&next, "web-contents-media-stream://9:10"),
        ] {
            let page = app.engine_tab(shared).expect("the shared tab's page");
            engine
                .set_capture_source(page, Some(source))
                .expect("capture source");
        }
        popup_asks_to_share(&app, &engine, popup, 36);
        app.share_tab_with(&tab, None, &first, false);
        engine.simulate_capture(popup, true).expect("capture");
        pump_share(&app);

        popup_asks_to_share(&app, &engine, popup, 37);
        app.share_tab_with(&tab, None, &next, false);
        pump_share(&app);
        assert!(app.shared_tab(&first), "the earlier share is still sent");
        assert!(app.shared_tab(&next));
        assert!(app.share_bar_for(&first).is_some());

        engine
            .simulate_capture(popup, false)
            .expect("every capture ends");
        pump_share(&app);
        assert!(!app.shared_tab(&first));
        assert!(!app.shared_tab(&next));
    }

    #[test]
    fn a_screen_share_after_a_tab_share_ended_does_not_revive_its_bar() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        let other = second_tab(&app, "https://docs.example/");
        let other_page = app.engine_tab(&other).expect("the shared tab's page");
        engine
            .set_capture_source(other_page, Some("web-contents-media-stream://9:9"))
            .expect("capture source");
        popup_asks_to_share(&app, &engine, popup, 34);
        app.share_tab_with(&tab, None, &other, false);
        engine.simulate_capture(popup, true).expect("capture");
        pump_share(&app);
        engine
            .simulate_capture(popup, false)
            .expect("the tab share ends");
        pump_share(&app);

        popup_asks_to_share(&app, &engine, popup, 35);
        app.answer_display_request(&tab, None, Some("screen:1:0".into()), false);
        engine
            .simulate_capture(popup, true)
            .expect("a screen share starts");
        pump_share(&app);
        assert!(!app.shared_tab(&other));
        assert!(app.share_bar_for(&other).is_none());
    }

    #[test]
    fn a_popup_capture_keeps_its_host_while_the_successor_tab_has_no_page_yet() {
        use ardia_ui::host::UiHost as _;
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        engine.simulate_capture(popup, true).expect("capture");
        pump_share(&app);
        let opener_page = app.engine_tab(&tab).expect("the opener's page");
        app.bridge.lock().tabs.remove_right(&opener_page);

        app.settle_popup_shares_of_closed_tabs(&app.store.snapshot());
        assert!(!stopped(&engine, popup));
        assert_eq!(
            app.tab_capture(&tab),
            Some(ardia_ui::host_data::CaptureBadge::Screen)
        );
    }

    #[test]
    fn a_tabs_own_request_does_not_take_over_a_popups_picker_it_shows() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        popup_asks_to_share(&app, &engine, popup, 20);

        send_display_request(&app, &tab, 2);
        assert_eq!(
            app.display_request_for(&tab).map(|request| request.origin),
            Some("https://huddle.example".into())
        );
        let tab_page = app.engine_tab(&tab).expect("the tab's page");
        assert!(engine.calls().into_iter().any(|call| matches!(
            call,
            ardia_engine::mock::MockCall::Tab(page, TabCommand::CallFrame { kind, json, .. })
                if page == tab_page && kind == "displayMedia" && json.contains("\"sourceId\":null")
        )));
        assert!(answers_to(&engine, popup).is_empty());
    }

    #[test]
    fn a_popup_windows_share_request_is_refused_when_its_fallback_tab_has_no_matching_page() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        let home = app
            .engine_window(&app.window_of(&tab).expect("the opener's window"))
            .expect("the opener's engine window");
        app.note_share_popup(popup, home, None);
        if let Some(origin) = app.bridge.lock().share.popups.get_mut(&popup) {
            origin.profile = ardia_engine::EngineProfileId::from_raw(999_999);
        }

        popup_asks_to_share(&app, &engine, popup, 23);
        assert!(app.display_request_for(&tab).is_none());
        assert_eq!(
            answers_to(&engine, popup),
            vec![json!({ "id": 23, "sourceId": null, "audio": false })]
        );
    }

    #[test]
    fn a_popup_windows_share_request_from_an_opaque_origin_is_refused() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        engine.emit(EngineEvent::PageMessage {
            tab: popup,
            message: PageMessage {
                kind: "displayMedia".into(),
                json: json!({ "id": 24 }).to_string(),
                frame_id: "popup-frame".into(),
                origin: None,
                main_frame: true,
            },
        });
        pump_share(&app);
        assert!(app.display_request_for(&tab).is_none());
        assert_eq!(
            answers_to(&engine, popup),
            vec![json!({ "id": 24, "sourceId": null, "audio": false })]
        );
    }

    #[test]
    fn an_unlisted_page_that_is_no_known_popup_is_refused_not_left_pending() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        app.bridge.lock().share.popups.remove(&popup);

        popup_asks_to_share(&app, &engine, popup, 18);
        assert!(app.display_request_for(&tab).is_none());
        assert_eq!(
            answers_to(&engine, popup),
            vec![json!({ "id": 18, "sourceId": null, "audio": false })]
        );
    }

    #[test]
    fn a_share_request_past_the_pending_limit_is_refused_not_left_pending() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        {
            let mut bridge = app.bridge.lock();
            for n in 0..MAX_PENDING {
                bridge.share.requests.insert(
                    TabId::new(format!("elsewhere-{n}")),
                    Pending {
                        view: DisplayRequest {
                            id: format!("elsewhere-{n}"),
                            origin: String::new(),
                            frame_origin: String::new(),
                            audio: None,
                            controller: false,
                        },
                        frame: String::new(),
                        page_id: 1,
                        page_url: String::new(),
                        webkit: false,
                        popup: None,
                    },
                );
            }
        }

        popup_asks_to_share(&app, &engine, popup, 19);
        assert!(app.display_request_for(&tab).is_none());
        assert_eq!(
            answers_to(&engine, popup),
            vec![json!({ "id": 19, "sourceId": null, "audio": false })]
        );
    }

    #[test]
    fn a_popup_windows_capture_stops_when_no_tab_can_show_it() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        engine.simulate_capture(popup, true).expect("capture");
        pump_share(&app);
        assert!(!stopped(&engine, popup), "a shown capture keeps running");

        let home = app
            .engine_window(&app.window_of(&tab).expect("the opener's window"))
            .expect("the opener's engine window");
        let opener_page = app.engine_tab(&tab).expect("the opener's page");
        {
            let mut bridge = app.bridge.lock();
            bridge.tabs.remove_right(&opener_page);
            bridge.windows.remove_right(&home);
        }
        app.settle_popup_shares_of_closed_tabs(&app.store.snapshot());
        assert!(stopped(&engine, popup));
    }

    fn seed_preview(app: &AppCoordinator, tab: &TabId) -> u64 {
        let mut bridge = app.bridge.lock();
        let image = std::sync::Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Jpeg,
            vec![1, 2, 3],
        ));
        bridge
            .share
            .previews
            .insert(tab.clone(), (image, std::time::Instant::now()));
        bridge.share.preview_gen
    }

    #[test]
    fn a_popup_picker_closed_by_navigation_or_close_drops_its_previews() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);

        popup_asks_to_share(&app, &engine, popup, 38);
        let before = seed_preview(&app, &tab);
        load_popup(&app, &engine, popup, "https://huddle.example/left");
        {
            let bridge = app.bridge.lock();
            assert!(bridge.share.previews.is_empty());
            assert_ne!(
                bridge.share.preview_gen, before,
                "late previews can't refill it"
            );
        }

        popup_asks_to_share(&app, &engine, popup, 39);
        let before = seed_preview(&app, &tab);
        engine.emit(EngineEvent::TabWillClose { tab: popup });
        pump_share(&app);
        let bridge = app.bridge.lock();
        assert!(bridge.share.previews.is_empty());
        assert_ne!(bridge.share.preview_gen, before);
    }

    fn switch_home_profile(app: &AppCoordinator, tab: &TabId) {
        let window = app.window_of(tab).expect("the opener's window");
        let work = ardia_state::ProfileId::new("work");
        app.dispatch_quietly(Action::CreateProfileAs {
            id: work.clone(),
            name: "Work".into(),
            color: None,
            icon: None,
        });
        app.dispatch_quietly(Action::SwitchProfile {
            window,
            profile: work,
        });
        pump_share(app);
    }

    #[test]
    fn a_popup_capture_stops_when_its_opener_is_hidden_by_a_profile_switch() {
        use ardia_ui::host::UiHost as _;
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        engine.simulate_capture(popup, true).expect("capture");
        pump_share(&app);
        assert!(!stopped(&engine, popup));

        switch_home_profile(&app, &tab);
        app.settle_popup_shares_of_closed_tabs(&app.store.snapshot());
        assert!(stopped(&engine, popup));
        assert!(app.tab_capture(&tab).is_none());
    }

    #[test]
    fn a_popup_request_is_refused_when_a_profile_switch_hides_its_picker() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        popup_asks_to_share(&app, &engine, popup, 40);
        assert!(app.display_request_for(&tab).is_some());

        switch_home_profile(&app, &tab);
        app.settle_popup_shares_of_closed_tabs(&app.store.snapshot());
        assert!(app.display_request_for(&tab).is_none());
        assert_eq!(
            answers_to(&engine, popup),
            vec![json!({ "id": 40, "sourceId": null, "audio": false })]
        );
    }

    #[test]
    fn the_share_bar_on_a_shared_tab_shows_that_tabs_share() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        let first = second_tab(&app, "https://docs.example/");
        let next = second_tab(&app, "https://notes.example/");
        for (shared, source) in [
            (&first, "web-contents-media-stream://9:9"),
            (&next, "web-contents-media-stream://9:10"),
        ] {
            let page = app.engine_tab(shared).expect("the shared tab's page");
            engine
                .set_capture_source(page, Some(source))
                .expect("capture source");
        }
        popup_asks_to_share(&app, &engine, popup, 41);
        app.share_tab_with(&tab, None, &first, false);
        popup_asks_to_share(&app, &engine, popup, 42);
        app.share_tab_with(&tab, None, &next, false);
        engine.simulate_capture(popup, true).expect("capture");
        pump_share(&app);

        for viewed in [&first, &next] {
            let (_, share) = app.share_bar_for(viewed).expect("a share bar");
            assert_eq!(&share.captured, viewed);
        }
    }

    #[test]
    fn a_popup_does_not_hide_a_picker_its_window_already_shows() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        let other = second_tab(&app, "https://other.example/");
        app.dispatch_quietly(Action::ActivateTab { tab: other.clone() });
        send_display_request(&app, &other, 1);
        let shown = app
            .display_request_for(&other)
            .expect("the other tab's picker");

        popup_asks_to_share(&app, &engine, popup, 43);
        assert_eq!(app.display_request_for(&other), Some(shown));
        assert!(app.display_request_for(&tab).is_none());
        assert_eq!(
            answers_to(&engine, popup),
            vec![json!({ "id": 43, "sourceId": null, "audio": false })]
        );
        let window = app.window_of(&other).expect("the window");
        assert_eq!(
            app.store
                .snapshot()
                .active_tab(window.as_str())
                .map(|active| active.id.clone()),
            Some(other)
        );
    }

    #[test]
    fn a_native_pick_replaced_by_a_newer_request_is_dropped() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        engine.set_native_display_picker(true);
        engine.hold_native_display_picks(true);
        popup_asks_to_share(&app, &engine, popup, 44);
        app.answer_display_request(
            &tab,
            None,
            Some(ardia_ui::media::share::NATIVE_SCREEN_PICK.into()),
            false,
        );
        popup_asks_to_share(&app, &engine, popup, 45);
        assert!(app.display_request_for(&tab).is_some());

        assert!(engine.finish_native_display_pick(Some("screen:5:0:s".into())));
        pump_share(&app);
        let calls = engine.calls();
        assert!(calls.iter().any(|call| matches!(
            call,
            ardia_engine::mock::MockCall::Global(GlobalCommand::CloseNativeDisplaySource { source_id })
                if source_id == "screen:5:0:s"
        )));
        assert!(!calls.iter().any(|call| matches!(
            call,
            ardia_engine::mock::MockCall::Global(GlobalCommand::AllowDesktopCapture { .. })
        )));
        assert!(
            app.display_request_for(&tab).is_some(),
            "the newer request stays"
        );
        assert_eq!(
            answers_to(&engine, popup),
            vec![json!({ "id": 44, "sourceId": null, "audio": false })]
        );
    }

    #[test]
    fn a_failed_capture_grant_answers_with_a_refusal() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        engine.refuse_desktop_capture(popup, true);
        popup_asks_to_share(&app, &engine, popup, 46);
        app.answer_display_request(&tab, None, Some("screen:1:0".into()), false);
        pump_share(&app);
        assert_eq!(
            answers_to(&engine, popup),
            vec![json!({ "id": 46, "sourceId": null, "audio": false })]
        );

        engine.set_native_display_picker(true);
        engine.push_native_display_pick(Some("window:8:0:s".into()));
        popup_asks_to_share(&app, &engine, popup, 47);
        app.answer_display_request(
            &tab,
            None,
            Some(ardia_ui::media::share::NATIVE_WINDOW_PICK.into()),
            false,
        );
        pump_share(&app);
        assert!(engine.calls().iter().any(|call| matches!(
            call,
            ardia_engine::mock::MockCall::Global(GlobalCommand::CloseNativeDisplaySource { source_id })
                if source_id == "window:8:0:s"
        )));
        assert!(answers_to(&engine, popup).contains(&json!({
            "id": 47,
            "sourceId": null,
            "audio": false
        })));
    }

    fn popup_sharing(
        app: &AppCoordinator,
        engine: &ardia_engine::MockBrowserEngine,
        tab: &TabId,
        shared: &[&TabId],
    ) -> ardia_engine::EngineTabId {
        let popup = huddle_popup(app, engine, tab);
        for (at, page) in shared.iter().enumerate() {
            let engine_tab = app.engine_tab(page).expect("the shared tab's page");
            engine
                .set_capture_source(
                    engine_tab,
                    Some(&format!("web-contents-media-stream://9:{at}")),
                )
                .expect("capture source");
            popup_asks_to_share(app, engine, popup, 50 + at as u32);
            app.share_tab_with(tab, None, page, false);
        }
        engine.simulate_capture(popup, true).expect("capture");
        pump_share(app);
        popup
    }

    fn switched(engine: &ardia_engine::MockBrowserEngine) -> bool {
        engine.calls().into_iter().any(|call| {
            matches!(
                call,
                ardia_engine::mock::MockCall::TabAction(
                    _,
                    TabAction::ShareThisTabInsteadFor { .. }
                )
            )
        })
    }

    #[test]
    fn a_page_sharing_two_tabs_offers_no_switch_and_ignores_one() {
        let (_scope, app, engine, tab) = share_test_app();
        let first = second_tab(&app, "https://docs.example/");
        let next = second_tab(&app, "https://notes.example/");
        let third = second_tab(&app, "https://other.example/");
        popup_sharing(&app, &engine, &tab, &[&first, &next]);

        let (capturer, shown) = app.share_bar_for(&third).expect("the share bar");
        assert!(!shown.switchable);
        app.share_instead(&capturer, &shown, &third);
        assert!(!switched(&engine));
        assert!(app.shared_tab(&first) && app.shared_tab(&next));
        assert!(!app.shared_tab(&third));
    }

    #[test]
    fn a_page_sharing_one_tab_offers_the_switch_and_makes_it() {
        let (_scope, app, engine, tab) = share_test_app();
        let first = second_tab(&app, "https://docs.example/");
        let third = second_tab(&app, "https://other.example/");
        popup_sharing(&app, &engine, &tab, &[&first]);

        let (capturer, shown) = app.share_bar_for(&third).expect("the share bar");
        assert!(shown.switchable);
        app.share_instead(&capturer, &shown, &third);
        assert!(switched(&engine));
        assert!(app.shared_tab(&third));
        assert!(!app.shared_tab(&first));
    }

    #[test]
    fn a_popup_windows_hello_gets_the_picker_config_in_the_popup() {
        let (_scope, app, engine, tab) = share_test_app();
        let popup = huddle_popup(&app, &engine, &tab);
        engine.emit(EngineEvent::PageMessage {
            tab: popup,
            message: PageMessage {
                kind: "displayMediaHello".into(),
                json: "{}".into(),
                frame_id: "popup-frame".into(),
                origin: Some("https://huddle.example".into()),
                main_frame: true,
            },
        });
        pump_share(&app);
        assert!(engine.calls().into_iter().any(|call| matches!(
            call,
            ardia_engine::mock::MockCall::Tab(tab, TabCommand::CallFrame { frame, kind, .. })
                if tab == popup && frame == "popup-frame" && kind == "config"
        )));
    }
}
