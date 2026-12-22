use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_engine::EngineEvent;
use ardia_state::actions::{NewTab, PageUpdate};
use ardia_state::engines::{
    self, can_switch_engine, chosen_engine, chromium_only, google_sign_in, mode_engine_for,
    needs_chromium, single_engine, site_of, tab_engine, web_store_page,
};
use ardia_state::model::PageEngine;
use ardia_state::new_tab_home::NewTabHome;
use ardia_state::settings::{EngineMode, SettingsPatch};
use ardia_state::tabs::FindState;
use ardia_state::windows::ToastKind;
use ardia_state::{Action, BrowserState, ProfileId, TabId, WindowId};
use ardia_telemetry::Consent;
use ardia_ui::host::HostTabView;
use futures::FutureExt as _;
use futures::channel::oneshot;
use futures::future::LocalBoxFuture;

use super::page::{self, PageSpec};
use super::site_sync::WebKitStoreBinding;
use super::telemetry::{self, SiteMoveOutcome};
use super::{WebKitEvent, WebKitNavigation, WebKitSink};
use crate::control_tabs::held_by_cli;
use crate::coordinator::{AppCoordinator, ShellEffect};
use crate::new_tab_pages::stale_home_placeholder;

mod home;

pub const UNSAVED_WORK: &str = r#"(() => {
  const fields = Array.from(document.querySelectorAll("input:not([type=hidden]):not([type=password]):not([type=submit]):not([type=button]), textarea, select"));
  const changed = (f) => f.type === "checkbox" || f.type === "radio" ? f.checked !== f.defaultChecked : f.tagName === "SELECT" ? Array.from(f.options).some((o) => o.selected !== o.defaultSelected) : f.value !== f.defaultValue;
  const editing = document.activeElement && document.activeElement.isContentEditable;
  return fields.some(changed) || !!editing;
})()"#;

pub const UNSAVED_DEADLINE: Duration = Duration::from_millis(1500);
pub const SITE_MOVE_SPACING: Duration = Duration::from_millis(engines::SITE_MOVE_SPACING_MS);
pub(crate) const HAS_OPENER: &str = r#"post("result", String(!!window.opener))"#;
const OPENER_CHECK: Duration = Duration::from_millis(400);
pub(crate) const OPENER_RETRY: Duration = Duration::from_millis(250);
pub(crate) const OPENER_GIVE_UP: Duration = Duration::from_millis(4000);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpenerState {
    Live,
    Gone,
    Unknown,
}

fn opener_answer(answer: Option<&serde_json::Value>) -> OpenerState {
    match answer.and_then(serde_json::Value::as_bool) {
        Some(true) => OpenerState::Live,
        Some(false) => OpenerState::Gone,
        None => OpenerState::Unknown,
    }
}

type StillWanted = Rc<dyn Fn(&AppCoordinator) -> bool>;
type Stayed = Rc<dyn Fn(&AppCoordinator)>;
type PageIdentity = (u64, Option<u64>);
const MODE_SWITCH_ROUNDS: u32 = 16;

struct SwitchPlan {
    engine: PageEngine,
    navigation: Option<u64>,
    document: Option<u64>,
    save_rule: Option<Option<PageEngine>>,
    unsaved: Option<LocalBoxFuture<'static, bool>>,
    window: WindowId,
    check_work: bool,
    routed: Option<RoutedHere>,
    stayed: Option<Stayed>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EngineOffer {
    pub site: String,
    pub host: String,
    pub key_system: String,
    pub can_remember: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConfirmRequest {
    pub id: u64,
    pub window: Option<WindowId>,
    pub title: String,
    pub message: String,
    pub confirm: String,
    pub cancel: String,
    pub destructive: bool,
}

impl ConfirmRequest {
    pub fn prompt(&self) -> ardia_ui::host::ConfirmationPrompt<'_> {
        ardia_ui::host::confirmation_prompt(
            self.destructive,
            &self.message,
            &self.confirm,
            &self.cancel,
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
struct SiteMove {
    to: PageEngine,
    url: String,
    previous: String,
    delayed: bool,
    for_video: bool,
    consent: Option<Consent>,
}

type RoutedHere = Rc<dyn Fn(&AppCoordinator, &str) -> bool>;

fn routed_to(state: &BrowserState, tab: &TabId, engine: PageEngine, url: &str) -> bool {
    let Some(listed) = state.tab(tab.as_str()) else {
        return false;
    };
    let site_engine = if single_engine(&state.settings).is_some() {
        mode_engine_for(state, listed, url)
    } else {
        chosen_engine(&state.settings, url)
    };
    site_engine == Some(engine)
        && (can_switch_engine(url) || (engine == PageEngine::Chromium && web_store_page(url)))
}

fn note_move(mv: &SiteMove, outcome: SiteMoveOutcome, opened: bool) {
    ardia_telemetry::counts::counting_under(mv.consent.clone(), || {
        telemetry::note_site_move(outcome, opened);
    });
}

fn queue_move(book: &mut WebKitBook, tab: &TabId, mv: SiteMove) {
    let keeps_earlier = book
        .pending_moves
        .get(tab)
        .is_some_and(|kept| mv.for_video && !kept.for_video && kept.to == mv.to);
    if !keeps_earlier {
        book.pending_moves.insert(
            tab.clone(),
            SiteMove {
                delayed: true,
                ..mv
            },
        );
    }
}

#[derive(Default)]
pub struct WebKitBook {
    pub offers: HashMap<TabId, EngineOffer>,
    declined: HashSet<String>,
    told_chromium_mode: HashSet<String>,
    switching: HashSet<TabId>,
    pub mode_pending: Option<EngineMode>,
    last_moved: HashMap<TabId, Instant>,
    pending_moves: HashMap<TabId, SiteMove>,
    moving: HashSet<TabId>,
    cooling: HashSet<TabId>,
    kept_for_cli: HashSet<TabId>,
    visits: HashMap<TabId, u64>,
    documents: HashMap<TabId, u64>,
    reported_urls: HashMap<TabId, String>,
    mode_generation: u64,
    probing_video: HashSet<TabId>,
    pub(crate) confirms: HashMap<u64, oneshot::Sender<bool>>,
    pub(crate) next_confirm: u64,
    pub(crate) applied_zoom: HashMap<TabId, f64>,
    pub(crate) applied_muted: HashMap<TabId, bool>,
    stores: HashMap<TabId, (String, bool)>,
    finding: HashMap<TabId, String>,
    pub engine_back: HashMap<TabId, (PageEngine, String)>,
    real_can_go_back: HashMap<TabId, bool>,
    webkit_sites: HashMap<TabId, String>,
    pub(crate) profile_binding_epochs: HashMap<ProfileId, u64>,
    pub(crate) committed_sites: super::site_sync::WebKitVisits,
    policies_loaded: bool,
    private_sessions: HashSet<String>,
}

struct ModeCarryPage {
    tab: TabId,
    identity: PageIdentity,
    profile_generation: u64,
}

struct ModeCarry {
    binding: WebKitStoreBinding,
    pages: Vec<ModeCarryPage>,
}

fn mode_moves(state: &BrowserState, mode: EngineMode) -> Vec<(TabId, PageEngine, String)> {
    let mut target = (*state.settings).clone();
    target.engine_mode = mode;
    state
        .tabs
        .values()
        .filter(|tab| !engines::current_url(tab).is_empty())
        .filter_map(|tab| {
            let to = engines::engine_under_mode(state, &target, tab);
            (tab_engine(state, tab.id.as_str()) != to)
                .then(|| (tab.id.clone(), to, engines::current_url(tab).to_owned()))
        })
        .collect()
}

fn webkit_shown_tabs(state: &BrowserState) -> HashSet<TabId> {
    let mut shown: HashSet<TabId> = state
        .windows
        .values()
        .filter(|window| window.kind.has_tabs())
        .flat_map(|window| crate::reconcile::shown_tabs(state, window))
        .collect();
    shown.extend(crate::reader::shown_tabs(state));
    shown
}

pub fn private_sessions(state: &BrowserState) -> HashSet<String> {
    state
        .windows
        .values()
        .filter(|window| window.profile_id.is_incognito())
        .map(|window| page::private_base(&state.engine_profile(&window.profile_id)).to_owned())
        .collect()
}

pub fn confirm_for_switch(engine: PageEngine) -> (String, String, String) {
    let name = engines::engine_name(engine);
    (
        format!("Open this page in {name}?"),
        format!("The page reloads in {name}, so changes you made on it may not be saved."),
        format!("Open in {name}"),
    )
}

pub fn confirm_for_mode(mode: EngineMode, unsaved: usize) -> (String, String, String) {
    let name = engines::mode_name(mode);
    let pages = if unsaved == 1 {
        "A page with unsaved changes reloads".to_owned()
    } else {
        format!("{unsaved} pages with unsaved changes reload")
    };
    (
        format!("Switch to {name}?"),
        format!("{pages}, so the changes may be lost."),
        format!("Switch to {name}"),
    )
}

pub const OPEN_SETTINGS: &str = ardia_ui::popovers::toast::ENGINE_VIDEO_SETTINGS_ACTION;

pub fn chromium_mode_toast(site: &str) -> String {
    format!(
        "Protected video won't play in Chromium\n{} plays in WebKit. Set Engine to Automatic or WebKit in Settings.",
        engines::host_label(site)
    )
}

fn stage_of(json: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    value.get("stage")?.as_str().map(str::to_owned)
}

fn key_system_of(json: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    value
        .get("keySystem")
        .and_then(serde_json::Value::as_str)
        .filter(|system| !system.is_empty() && system.len() <= 128)
        .map(str::to_owned)
}

impl AppCoordinator {
    pub fn offers_webkit(&self) -> bool {
        #[cfg(test)]
        if crate::race_lab::offers_webkit_here() {
            return true;
        }
        Self::SUPPORTS_WEBKIT && self.backend() == ardia_engine::EngineBackend::Mac
    }

    pub fn page_engine_of(&self, state: &BrowserState, tab: &TabId) -> PageEngine {
        if self.offers_webkit() {
            tab_engine(state, tab.as_str())
        } else {
            PageEngine::Chromium
        }
    }

    pub fn is_webkit_page(&self, tab: &TabId) -> bool {
        page::has(tab)
    }

    fn webkit_sink(&self, generation: u64) -> WebKitSink {
        let me = self.weak();
        Arc::new(move |tab: TabId, event: WebKitEvent| {
            if let Some(coordinator) = me.upgrade() {
                coordinator.post(move |c| c.on_webkit_event(tab, generation, event));
            }
        })
    }

    fn webkit_spec(&self, state: &BrowserState, tab: &TabId) -> Option<PageSpec> {
        let listed = state.tab(tab.as_str())?;
        let url = webkit_destination(listed).to_owned();
        let generation = page::next_generation();
        Some(PageSpec {
            tab: tab.clone(),
            profile: state.engine_profile(&listed.profile_id),
            private: listed.is_incognito(),
            muted: webkit_silenced(state, listed),
            url,
            zoom: listed.zoom,
            inspectable: true,
            hidden_until_painted: super::retiring::hides_until_painted(
                listed.live.peek,
                super::retiring::retired_of(tab).is_some(),
            ),
            backdrop: Some(crate::reconcile::contents_background(
                state,
                &listed.window_id,
                self.system_dark(),
            )),
            generation,
            sink: self.webkit_sink(generation),
        })
    }

    pub(crate) fn backdrop_targets(
        &self,
        state: &BrowserState,
        live: &[TabId],
    ) -> Vec<(TabId, ardia_engine::Rgba)> {
        let system_dark = self.system_dark();
        let mut colors = HashMap::new();
        let held = super::retiring::retired_webkit_tabs_of(self.retiring_owner);
        let mut seen = HashSet::new();
        live.iter()
            .chain(held.iter())
            .filter(|tab| seen.insert((*tab).clone()))
            .filter_map(|tab| {
                let listed = state.tab(tab.as_str())?;
                let color = *colors.entry(listed.window_id.clone()).or_insert_with(|| {
                    crate::reconcile::contents_background(state, &listed.window_id, system_dark)
                });
                Some((tab.clone(), color))
            })
            .collect()
    }

    fn recolor_backdrops(&self, state: &BrowserState, live: &[TabId]) {
        for (tab, color) in self.backdrop_targets(state, live) {
            page::recolor_backdrop(&tab, color);
        }
    }

    pub(crate) fn materialize_webkit(&self, state: &BrowserState, tab: &TabId) -> bool {
        if !self.offers_webkit() {
            return false;
        }
        let engine = tab_engine(state, tab.as_str());
        if engine == PageEngine::Chromium {
            if page::has(tab) {
                self.close_webkit_page(tab);
            }
            return false;
        }
        if let (Some(engine_tab), Some(chromium)) = (self.engine_tab(tab), self.engine()) {
            self.retire_engine_tab(tab, engine_tab, &chromium);
        }
        if !page::has(tab) {
            let Some(spec) = self.webkit_spec(state, tab) else {
                return true;
            };
            {
                let mut bridge = self.bridge.lock();
                bridge.webkit.applied_zoom.insert(tab.clone(), spec.zoom);
                bridge.webkit.applied_muted.insert(tab.clone(), spec.muted);
                bridge
                    .webkit
                    .stores
                    .insert(tab.clone(), (spec.profile.clone(), spec.private));
            }
            if page::open(spec).is_some() {
                log::debug!("{tab} opens in WebKit");
                self.mark_dirty();
            }
        }
        true
    }

    pub(crate) fn close_webkit_page(&self, tab: &TabId) {
        self.forget_webkit_page(tab);
        page::close(tab);
        if let Some(listed) = self.store().snapshot().tab(tab.as_str()) {
            self.touch(listed.window_id.clone());
        }
    }

    pub(crate) fn forget_webkit_page(&self, tab: &TabId) {
        crate::scroll_zoom::forget_tab(tab);
        self.drop_page_requests(tab, true);
        page::forget_external_asks(tab);
        self.end_upload_arms_for_unbound_tab(tab);
        self.leave_webkit_site(tab);
        self.webkit_services_closed(tab);
        let mut bridge = self.bridge.lock();
        bridge.webkit.applied_zoom.remove(tab);
        bridge.webkit.applied_muted.remove(tab);
        bridge.webkit.stores.remove(tab);
        bridge.webkit.finding.remove(tab);
        bridge.webkit.reported_urls.remove(tab);
        bridge.webkit.webkit_sites.remove(tab);
        bridge.clear_tab_icon(tab);
        bridge.take_theme_stale(tab);
        drop(bridge);
        self.clear_recorded_visit(tab);
        self.mark_dirty();
    }

    fn end_closed_private_sessions(&self, state: &BrowserState) -> Vec<String> {
        let open = private_sessions(state);
        let ended: Vec<String> = {
            let mut bridge = self.bridge.lock();
            let ended = bridge
                .webkit
                .private_sessions
                .difference(&open)
                .cloned()
                .collect();
            bridge.webkit.private_sessions = open;
            ended
        };
        for base in &ended {
            page::end_private_session(base);
            super::site_settings::end_private_session(base);
        }
        ended
    }

    pub(crate) fn reconcile_webkit(&self, state: &BrowserState) {
        if !self.offers_webkit() {
            return;
        }
        let first = !std::mem::replace(&mut self.bridge.lock().webkit.policies_loaded, true);
        if first {
            super::content_rules::start(self.config().data_dir.as_deref(), None);
            self.install_webkit_services();
            self.load_webkit_policies();
            super::telemetry::set_allowed(ardia_ui::UiHost::sharing(self));
        }
        let live: Vec<TabId> = state
            .tabs
            .keys()
            .filter(|tab| page::has(tab))
            .cloned()
            .collect();
        self.webkit_reconsider_sight();
        self.settle_retiring();
        self.recolor_backdrops(state, &live);
        self.sync_site_data_watch();
        let gone: Vec<TabId> = {
            let bridge = self.bridge.lock();
            bridge
                .webkit
                .applied_zoom
                .keys()
                .filter(|tab| state.tab(tab.as_str()).is_none())
                .cloned()
                .collect()
        };
        for tab in gone {
            self.close_webkit_page(&tab);
            let mut bridge = self.bridge.lock();
            bridge.webkit.offers.remove(&tab);
            bridge.webkit.pending_moves.remove(&tab);
            bridge.webkit.last_moved.remove(&tab);
        }
        {
            let mut bridge = self.bridge.lock();
            retain_open_webkit_tabs(&mut bridge.webkit, state);
        }
        page::keep_copied_history(|tab| {
            state.tab(tab.as_str()).is_some()
                && tab_engine(state, tab.as_str()) == PageEngine::Webkit
        });
        self.end_closed_private_sessions(state);
        let shown = webkit_shown_tabs(state);
        for tab in live {
            let Some(listed) = state.tab(tab.as_str()) else {
                continue;
            };
            if tab_engine(state, tab.as_str()) != PageEngine::Webkit {
                self.close_webkit_page(&tab);
                continue;
            }
            if self.webkit_store_changed(state, listed) {
                log::info!(
                    "{tab} moved to another profile, so its page reopens in that profile's store"
                );
                ardia_telemetry::counts::count("webkit_pages_reopened_in_new_profile");
                self.close_webkit_page(&tab);
                continue;
            }
            if self.webkit_page_rests(listed, &shown) {
                ardia_telemetry::counts::count("webkit_pages_closed_to_sleep");
                self.close_webkit_page(&tab);
                continue;
            }
            let (zoom, muted) = {
                let bridge = self.bridge.lock();
                (
                    bridge.webkit.applied_zoom.get(&tab).copied(),
                    bridge.webkit.applied_muted.get(&tab).copied(),
                )
            };
            if zoom.is_none_or(|zoom| (zoom - listed.zoom).abs() > 1e-6) {
                page::set_zoom(&tab, listed.zoom);
                self.bridge
                    .lock()
                    .webkit
                    .applied_zoom
                    .insert(tab.clone(), listed.zoom);
            }
            if let Some(silenced) = webkit_mute_change(state, listed, muted) {
                page::set_muted(&tab, silenced);
                self.bridge
                    .lock()
                    .webkit
                    .applied_muted
                    .insert(tab.clone(), silenced);
            }
        }
    }

    fn webkit_store_changed(&self, state: &BrowserState, listed: &ardia_state::tabs::Tab) -> bool {
        let wanted = (
            state.engine_profile(&listed.profile_id),
            listed.is_incognito(),
        );
        self.bridge
            .lock()
            .webkit
            .stores
            .get(&listed.id)
            .is_some_and(|bound| *bound != wanted)
    }

    fn webkit_page_rests(&self, listed: &ardia_state::tabs::Tab, shown: &HashSet<TabId>) -> bool {
        if shown.contains(&listed.id) {
            return false;
        }
        match listed.page.kind {
            ardia_state::model::PageKind::Frozen { .. } => true,
            ardia_state::model::PageKind::Asleep => {
                if self.tab_in_use(listed) {
                    log::info!("{} stays awake: it's busy", listed.id);
                    self.mark_page_awake(listed);
                    false
                } else {
                    true
                }
            }
            _ => false,
        }
    }

    pub(crate) fn webkit_views(&self, tab: &TabId) -> Option<HostTabView> {
        let handle = page::view(tab)?;
        Some(HostTabView {
            tab_id: tab.clone(),
            page_view: Some(handle),
            devtools_view: None,
        })
    }

    pub(crate) fn webkit_load(&self, tab: &TabId, url: &str) -> bool {
        if !self.offers_webkit() {
            return false;
        }
        let state = self.store().snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return false;
        };
        let target = engines::typed_navigation_engine(&state, listed, url);
        let current = tab_engine(&state, tab.as_str());
        let live = page::has(tab) || self.engine_tab(tab).is_some();
        if target != current || (live && (target == PageEngine::Webkit) != page::has(tab)) {
            if target != current {
                self.forget_page_made_tab(tab);
            }
            self.dispatch_quietly(Action::SetEngine {
                tab: tab.clone(),
                engine: Some(target),
            });
            self.drop_live_page(tab);
            self.mark_dirty();
            return true;
        }
        if page::has(tab) {
            page::load(tab, url);
            return true;
        }
        if target == PageEngine::Webkit {
            self.mark_dirty();
            return true;
        }
        false
    }

    fn drop_live_page(&self, tab: &TabId) {
        self.retire_for_swap(tab);
        if page::has(tab) {
            self.close_webkit_page(tab);
        }
        if let (Some(engine_tab), Some(engine)) = (self.engine_tab(tab), self.engine()) {
            self.retire_engine_tab(tab, engine_tab, &engine);
        }
    }

    pub(crate) fn webkit_go_back(&self, tab: &TabId) -> bool {
        page::has(tab).then(|| page::go_back(tab)).is_some()
    }

    pub(crate) fn webkit_go_forward(&self, tab: &TabId) -> bool {
        page::has(tab).then(|| page::go_forward(tab)).is_some()
    }

    pub(crate) fn note_reload(&self, tab: &TabId) {
        self.dispatch_quietly(Action::RequestAgain { tab: tab.clone() });
    }

    pub(crate) fn webkit_reload(&self, tab: &TabId, ignore_cache: bool) -> bool {
        page::has(tab)
            .then(|| page::reload(tab, ignore_cache))
            .is_some()
    }

    pub(crate) fn webkit_stop(&self, tab: &TabId) -> bool {
        page::has(tab).then(|| page::stop(tab)).is_some()
    }

    pub(crate) fn webkit_zoom_step(&self, tab: &TabId, direction: i32) -> bool {
        page::has(tab)
            .then(|| page::zoom_step(tab, direction))
            .is_some()
    }

    pub(crate) fn webkit_find(&self, tab: &TabId, query: &str, forward: bool) -> bool {
        if !page::has(tab) {
            return false;
        }
        if query.is_empty() {
            page::stop_finding(tab);
            self.bridge.lock().webkit.finding.remove(tab);
        } else {
            self.bridge
                .lock()
                .webkit
                .finding
                .insert(tab.clone(), query.to_owned());
            page::find(tab, query, forward);
        }
        true
    }

    pub(crate) fn webkit_stop_finding(&self, tab: &TabId) -> bool {
        if !page::has(tab) {
            return false;
        }
        page::stop_finding(tab);
        self.bridge.lock().webkit.finding.remove(tab);
        true
    }

    fn sent_by_current_page(
        &self,
        state: &BrowserState,
        listed: &ardia_state::tabs::Tab,
        generation: u64,
    ) -> bool {
        page::generation(&listed.id).is_some_and(|current| {
            current == generation && !self.webkit_store_changed(state, listed)
        })
    }

    pub(crate) fn webkit_navigation_update(
        &self,
        tab: &TabId,
        listed: &ardia_state::tabs::Tab,
        nav: &WebKitNavigation,
    ) -> (PageUpdate, bool) {
        if stale_home_placeholder(listed, &nav.url) {
            return (PageUpdate::default(), false);
        }
        let mut update = PageUpdate {
            title: Some(nav.title.clone()),
            loading: Some(nav.loading),
            can_go_back: Some(nav.can_go_back),
            can_go_forward: Some(nav.can_go_forward),
            theme_color: Some(
                nav.theme_color
                    .as_deref()
                    .and_then(ardia_theme::RgbaColor::parse),
            ),
            ..PageUpdate::default()
        };
        let moved = !nav.url.is_empty()
            && nav.url != listed.url
            && !(nav.url != nav.committed_url
                && crate::live::oauth::is_google_callback_address(&nav.url));
        let blank = nav.url == "about:blank" && listed.url.is_empty();
        let has_committed =
            !nav.committed_url.is_empty() && !stale_home_placeholder(listed, &nav.committed_url);
        let restored = listed.page.kind == ardia_state::model::PageKind::Idle
            && !nav.committed_url.is_empty()
            && nav.url == nav.committed_url;
        let finished = has_committed
            && !nav.loading
            && !nav.url.is_empty()
            && nav.url == listed.url
            && listed.live.navigation.as_deref() == Some(nav.url.as_str());
        if (moved || restored) && !blank {
            self.webkit_page_address(listed, &nav.url, &mut update);
        } else if finished {
            update.url = Some(nav.url.clone());
        }
        if nav.title.is_empty() || blank {
            update.title = None;
        }
        if !nav.loading {
            update.progress = Some(0.0);
        }
        self.adjust_page_update(tab, &mut update);
        let history_changed = update
            .can_go_back
            .is_some_and(|v| v != listed.live.can_go_back)
            || update
                .can_go_forward
                .is_some_and(|v| v != listed.live.can_go_forward);
        if listed.live.new_tab_home == Some(NewTabHome::Opening)
            && update.loading == Some(false)
            && !has_committed
            && !history_changed
        {
            update.new_tab_home = Some(Some(NewTabHome::Opening));
        }
        (update, moved && !blank)
    }

    pub(crate) fn on_webkit_event(&self, tab: TabId, generation: u64, event: WebKitEvent) {
        let state = self.store().snapshot();
        let listed = state.tab(tab.as_str()).cloned();
        let current = listed
            .as_ref()
            .is_some_and(|listed| self.sent_by_current_page(&state, listed, generation));
        if listed.is_some() && !current {
            ardia_telemetry::counts::count("webkit_events_dropped_from_replaced_pages");
        }
        let Some(listed) = listed.filter(|_| current) else {
            if let WebKitEvent::OpenPopup { held, .. } = &event {
                page::drop_held(held);
            }
            return;
        };
        match event {
            WebKitEvent::Navigation(nav) => {
                let previous = listed.url.clone();
                let (update, moved) = self.webkit_navigation_update(&tab, &listed, &nav);
                self.dispatch_quietly(Action::UpdatePage {
                    tab: tab.clone(),
                    update,
                });
                if !listed.is_incognito() {
                    self.note_webkit_commit(
                        &tab,
                        &state.engine_profile(&listed.profile_id),
                        &nav.committed_url,
                    );
                }
                self.note_webkit_visit(&tab, &nav, listed.live.loading && !nav.loading);
                crate::control_events::note_webkit_navigation(
                    &self.store().snapshot(),
                    &tab,
                    &nav.committed_url,
                );
                self.note_webkit_page_settled(&tab, &nav.url, &nav.committed_url, nav.loading);
                if moved {
                    self.webkit_address_changed(&tab, &nav.url, &previous);
                }
            }
            WebKitEvent::Progress(progress) => {
                let mut update = PageUpdate {
                    progress: Some(progress.clamp(0.0, 1.0) as f32),
                    ..PageUpdate::default()
                };
                self.adjust_page_update(&tab, &mut update);
                if update.progress.is_some() {
                    self.dispatch_quietly(Action::UpdatePage { tab, update });
                }
            }
            WebKitEvent::Committed {
                url,
                finished_pending,
            } => {
                self.apply_webkit_commit(&listed, &url);
                if !listed.is_incognito() {
                    self.note_webkit_commit(&tab, &state.engine_profile(&listed.profile_id), &url);
                }
                if finished_pending {
                    self.finish_webkit_load(&tab);
                }
                self.drop_app_link_asks_of_left_document(Some(&tab), None);
                self.note_document(&tab, PageEngine::Webkit);
                self.note_document_committed_for_file_arms();
                crate::control_events::note_webkit_commit(&tab);
                self.webkit_document_committed(&tab);
                self.webkit_services_committed(&tab);
            }
            WebKitEvent::PendingLoadEnded => self.finish_webkit_load(&tab),
            WebKitEvent::Message(message) => self.on_webkit_message(&tab, message),
            WebKitEvent::Zoom(zoom) => {
                self.bridge
                    .lock()
                    .webkit
                    .applied_zoom
                    .insert(tab.clone(), zoom);
                if zoom.is_finite()
                    && (0.25..=5.0).contains(&zoom)
                    && (listed.zoom - zoom).abs() > 1e-6
                {
                    self.dispatch_quietly(Action::SetZoom { tab, zoom });
                }
            }
            WebKitEvent::Icons(icons) => self.webkit_icons(&tab, icons),
            WebKitEvent::FindMatches(count, active) => {
                let current = listed.live.find.clone();
                if current.open {
                    self.dispatch_quietly(Action::SetFind {
                        tab,
                        find: FindState {
                            count,
                            active: if count.unwrap_or(0) == 0 {
                                0
                            } else if active > 0 {
                                active
                            } else {
                                current.active.max(1)
                            },
                            ..current
                        },
                    });
                }
            }
            WebKitEvent::Page(event) => self.on_webkit_page_event(&tab, &listed, event),
            WebKitEvent::Media { audible } => {
                if self.media_tab_is_live(&tab) {
                    self.dispatch_quietly(Action::UpdatePage {
                        tab,
                        update: PageUpdate {
                            audible: Some(audible),
                            ..PageUpdate::default()
                        },
                    });
                    self.wake_lifecycle();
                }
            }
            WebKitEvent::Fullscreen(on) => {
                if on {
                    self.webkit_watch_sight();
                }
                self.dispatch_quietly(Action::UpdatePage {
                    tab,
                    update: PageUpdate {
                        fullscreen: Some(on),
                        ..PageUpdate::default()
                    },
                });
            }
            WebKitEvent::ActivateForPictureInPicture { from_other_app } => {
                crate::pip_telemetry::note_back_to_tab(true, from_other_app);
                self.dispatch_quietly(Action::ActivateTab { tab });
                self.dispatch_quietly(Action::FocusWindow {
                    window: listed.window_id.clone(),
                });
                self.effect(ShellEffect::FocusWindow {
                    window: listed.window_id.clone(),
                });
                self.mark_dirty();
            }
            WebKitEvent::OpenUrl { url, background } => {
                self.dispatch_quietly(Action::NewTab {
                    window: listed.window_id.clone(),
                    tab: NewTab {
                        url: Some(url),
                        profile: Some(listed.profile_id.clone()),
                        opener: Some(tab),
                        background,
                        ..NewTab::default()
                    },
                });
                self.mark_dirty();
            }
            WebKitEvent::OpenPopup {
                held,
                url,
                background,
            } => self.adopt_webkit_popup(&listed, &held, url, background),
            WebKitEvent::WindowClose => {
                let _ = self.dispatch_action(Action::CloseTabs {
                    tabs: vec![tab],
                    last_closes_window: false,
                });
            }
            WebKitEvent::Crashed => self.apply_webkit_crash(&listed),
            WebKitEvent::Menu(command) => self.on_webkit_menu(&listed, command),
            WebKitEvent::UnclaimedEscape => {
                self.handle_unclaimed_escape_in_window(listed.window_id.clone());
            }
            WebKitEvent::PersonInput => {
                self.person_pressed_page(&tab);
                self.page_pressed_in(listed.window_id.clone());
            }
            WebKitEvent::ProtectedMedia { .. } | WebKitEvent::Unsaved(_) => {}
        }
    }

    fn adopt_webkit_popup(
        &self,
        opener: &ardia_state::tabs::Tab,
        held: &str,
        url: String,
        background: bool,
    ) {
        self.adopt_held_tab(
            opener.window_id.clone(),
            opener.profile_id.clone(),
            Some(opener.id.clone()),
            held,
            url,
            background,
        );
    }

    pub(crate) fn adopt_held_tab(
        &self,
        window: WindowId,
        profile: ardia_state::ProfileId,
        opener: Option<TabId>,
        held: &str,
        url: String,
        background: bool,
    ) {
        if !page::holds(held) {
            if page::closed_before_adoption(held) {
                log::debug!("a WebKit popup closed before it got a tab");
            }
            return;
        }
        let by_page = opener.is_some();
        let outcome = self.dispatch_quietly(Action::NewTab {
            window: window.clone(),
            tab: NewTab {
                url: Some(url.clone()),
                profile: Some(profile),
                opener,
                background,
                by_page,
                ..NewTab::default()
            },
        });
        let Some(made) = outcome.and_then(|outcome| outcome.tab) else {
            page::drop_held(held);
            return;
        };
        self.note_page_made_tab(&made, PageEngine::Webkit);
        if by_page && !background {
            self.note_link_tab_in_front(&window, &made, "foreground");
        }
        let state = self.store().snapshot();
        match self.webkit_spec(&state, &made) {
            Some(spec) if !page::held_in_store(held, &spec.profile, spec.private) => {
                log::info!(
                    "{made} opens fresh: its WebKit popup belongs to another profile's store"
                );
                ardia_telemetry::counts::count("webkit_popups_opened_fresh_in_their_store");
                page::drop_held(held);
            }
            Some(spec) => {
                {
                    let mut bridge = self.bridge.lock();
                    bridge.webkit.applied_zoom.insert(made.clone(), spec.zoom);
                    bridge.webkit.applied_muted.insert(made.clone(), spec.muted);
                    bridge
                        .webkit
                        .stores
                        .insert(made.clone(), (spec.profile.clone(), spec.private));
                }
                if page::adopt_held(held, spec).is_none() {
                    log::debug!("{made} couldn't take its WebKit popup");
                } else {
                    self.arrived_on_first_page(&made, &url);
                }
            }
            None => page::drop_held(held),
        }
        self.mark_dirty();
    }

    pub(crate) fn note_engine_event(&self, event: &EngineEvent) {
        if !self.offers_webkit() {
            return;
        }
        match event {
            EngineEvent::UrlChanged { tab, url } => {
                let Some(state_tab) = self.state_tab(*tab) else {
                    return;
                };
                let state = self.store().snapshot();
                let Some(listed) = state.tab(state_tab.as_str()) else {
                    return;
                };
                let previous = self
                    .bridge
                    .lock()
                    .webkit
                    .reported_urls
                    .get(&state_tab)
                    .cloned()
                    .unwrap_or_else(|| listed.url.clone());
                if url == "about:blank" || *url == previous {
                    return;
                }
                self.bridge
                    .lock()
                    .webkit
                    .reported_urls
                    .insert(state_tab.clone(), url.clone());
                if listed.engine.is_none()
                    && listed.page.made_by.is_none()
                    && single_engine(&state.settings).is_none()
                    && tab_engine(&state, state_tab.as_str()) == PageEngine::Chromium
                {
                    self.dispatch_quietly(Action::SetEngine {
                        tab: state_tab.clone(),
                        engine: Some(PageEngine::Chromium),
                    });
                }

                let url = url.clone();
                let me = self.weak();
                self.post(move |c| {
                    if me.upgrade().is_some() {
                        c.note_site_visit(&state_tab, PageEngine::Chromium, &url);
                        c.note_chromium_address(&state_tab, &url);
                        c.follow_site_choice(&state_tab, PageEngine::Chromium, &url, &previous);
                    }
                });
            }
            EngineEvent::DocumentCommitted { tab } => {
                if let Some(state_tab) = self.state_tab(*tab) {
                    self.note_document(&state_tab, PageEngine::Chromium);
                }
            }
            EngineEvent::PageMessage { tab, message } if message.kind == "drm" => {
                let Some(state_tab) = self.state_tab(*tab) else {
                    return;
                };
                let state = self.store().snapshot();
                if let Some(listed) = state.tab(state_tab.as_str()) {
                    telemetry::note_protected_video_refusal(
                        stage_of(&message.json).as_deref(),
                        engines::protected_video_site(&listed.url),
                        chosen_engine(&state.settings, &listed.url) == Some(PageEngine::Webkit),
                    );
                }
                if let Some(key_system) = key_system_of(&message.json) {
                    self.offer_webkit(&state_tab, &key_system);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn follow_site_choice(
        &self,
        tab: &TabId,
        engine: PageEngine,
        url: &str,
        previous: &str,
    ) {
        let state = self.store().snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return;
        };
        if tab_engine(&state, tab.as_str()) != engine {
            return;
        }
        let consent = ardia_telemetry::counts::consent_in_scope();
        self.drop_moves_left_behind(tab, url);
        if site_of(url) != site_of(previous) {
            *self
                .bridge
                .lock()
                .webkit
                .visits
                .entry(tab.clone())
                .or_default() += 1;
        }
        let site_move = |to: PageEngine| SiteMove {
            to,
            url: url.to_owned(),
            previous: previous.to_owned(),
            delayed: false,
            for_video: false,
            consent: consent.clone(),
        };
        if single_engine(&state.settings).is_some() {
            let owed = self.owed_after_cli(
                tab,
                google_sign_in(url) || !(can_switch_engine(url) || needs_chromium(url)),
            );
            let forced = mode_engine_for(&state, listed, url);
            let left_for_chromium = web_store_page(previous) || google_sign_in(previous);
            let follows_mode = owed
                || forced == Some(PageEngine::Chromium)
                || chromium_only(previous)
                || (left_for_chromium && !google_sign_in(url));
            if let Some(forced) = forced
                && forced != engine
                && follows_mode
                && (can_switch_engine(url) || needs_chromium(url))
            {
                self.start_site_move(tab, site_move(forced));
            }
            return;
        }
        let site = site_of(url);
        let owed = self.owed_after_cli(tab, site.is_none());
        let Some(site) = site else {
            return;
        };
        if site_of(previous).as_deref() == Some(site.as_str()) && !owed {
            return;
        }
        let Some(chosen) = chosen_engine(&state.settings, url) else {
            return;
        };
        if chosen == engine {
            return;
        }
        if self.opened_by_page(tab) {
            return self.move_opened_tab(tab, site_move(chosen), engine);
        }
        self.start_site_move(tab, site_move(chosen));
    }

    #[cfg(test)]
    pub(crate) fn site_move_pending(&self, tab: &TabId) -> bool {
        self.bridge.lock().webkit.pending_moves.contains_key(tab)
    }

    pub(crate) fn begin_engine_events(&self) {
        self.bridge.lock().webkit.reported_urls.clear();
    }

    pub(crate) fn note_page_made_tab(&self, tab: &TabId, engine: PageEngine) {
        if !self.offers_webkit() {
            return;
        }
        self.dispatch_quietly(Action::MarkPageMade {
            tab: tab.clone(),
            engine: Some(engine),
        });
    }

    fn forget_page_made_tab(&self, tab: &TabId) {
        self.dispatch_quietly(Action::MarkPageMade {
            tab: tab.clone(),
            engine: None,
        });
    }

    pub(crate) fn arrived_on_first_page(&self, tab: &TabId, url: &str) {
        if url.is_empty() || url == "about:blank" || !self.opened_by_page(tab) {
            return;
        }
        let engine = tab_engine(&self.store().snapshot(), tab.as_str());
        let (tab, url) = (tab.clone(), url.to_owned());
        let me = self.weak();
        self.post(move |c| {
            if me.upgrade().is_some() {
                c.follow_site_choice(&tab, engine, &url, "");
            }
        });
    }

    pub(crate) fn note_document(&self, tab: &TabId, from: PageEngine) {
        if tab_engine(&self.store().snapshot(), tab.as_str()) != from {
            return;
        }
        *self
            .bridge
            .lock()
            .webkit
            .documents
            .entry(tab.clone())
            .or_default() += 1;
    }

    fn document_of(&self, tab: &TabId) -> u64 {
        self.bridge
            .lock()
            .webkit
            .documents
            .get(tab)
            .copied()
            .unwrap_or_default()
    }

    fn visit_of(&self, tab: &TabId) -> u64 {
        self.bridge
            .lock()
            .webkit
            .visits
            .get(tab)
            .copied()
            .unwrap_or_default()
    }

    fn mode_still_holds(&self) -> impl Fn(&AppCoordinator) -> bool + 'static {
        let mode = self.store().snapshot().settings.engine_mode;
        let generation = self.bridge.lock().webkit.mode_generation;
        move |c: &AppCoordinator| {
            let book = &c.bridge.lock().webkit;
            book.mode_generation == generation
                && book.mode_pending.is_none()
                && c.store().snapshot().settings.engine_mode == mode
        }
    }

    fn move_opened_tab(&self, tab: &TabId, mv: SiteMove, from: PageEngine) {
        let holds = self.mode_still_holds();
        let visit = self.visit_of(tab);
        let state = self.store().snapshot();
        let seq = state
            .tab(tab.as_str())
            .and_then(|t| t.page.navigation_seq());
        let site = site_of(&mv.url);
        let still: StillWanted = {
            let tab = tab.clone();
            Rc::new(move |c: &AppCoordinator| {
                let now = c.store().snapshot();
                holds(c)
                    && c.visit_of(&tab) == visit
                    && now.tab(tab.as_str()).is_some_and(|t| {
                        t.page.navigation_seq() == seq
                            && site_of(engines::current_url(t)) == site
                            && tab_engine(&now, tab.as_str()) == from
                    })
            })
        };
        let probe = self.opener_state(tab, still.clone());
        let me = self.weak();
        let tab = tab.clone();
        self.spawn(async move {
            let opener = probe.await;
            let Some(me) = me.upgrade() else {
                return;
            };
            let state = me.store().snapshot();
            let routed = state
                .tab(tab.as_str())
                .is_some_and(|t| routed_to(&state, &tab, mv.to, engines::current_url(t)));
            if !still(&me) || !routed {
                return;
            }
            match opener {
                OpenerState::Live => note_move(&mv, SiteMoveOutcome::KeptForOpener, true),
                OpenerState::Unknown => note_move(&mv, SiteMoveOutcome::Dropped, true),
                OpenerState::Gone => me.start_site_move(
                    &tab,
                    SiteMove {
                        delayed: true,
                        ..mv
                    },
                ),
            }
        });
    }

    pub(crate) fn opener_state(
        &self,
        tab: &TabId,
        still: StillWanted,
    ) -> LocalBoxFuture<'static, OpenerState> {
        let me = self.weak();
        let tab = tab.clone();
        let clock = self.clock();
        async move {
            let until = clock.now() + OPENER_GIVE_UP;
            loop {
                let ask = match me.upgrade() {
                    Some(c) if still(&c) => c.evaluate_page_within(&tab, HAS_OPENER, OPENER_CHECK),
                    _ => return OpenerState::Unknown,
                };
                let answer = opener_answer(ask.await.as_ref());
                if answer != OpenerState::Unknown {
                    return answer;
                }
                if clock.now() + OPENER_RETRY > until {
                    return OpenerState::Unknown;
                }
                if clock.sleep("opener-check", OPENER_RETRY).await.is_err() {
                    return OpenerState::Unknown;
                }
            }
        }
        .boxed_local()
    }

    fn drop_moves_left_behind(&self, tab: &TabId, url: &str) {
        let mut bridge = self.bridge.lock();
        if bridge
            .webkit
            .pending_moves
            .get(tab)
            .is_some_and(|pending| site_of(&pending.url) != site_of(url))
        {
            bridge.webkit.pending_moves.remove(tab);
        }
    }

    fn owed_after_cli(&self, tab: &TabId, deferred: bool) -> bool {
        if deferred || held_by_cli(tab) {
            return false;
        }
        self.bridge.lock().webkit.kept_for_cli.remove(tab)
    }

    pub(crate) fn opened_by_page(&self, tab: &TabId) -> bool {
        let state = self.store().snapshot();
        state
            .tab(tab.as_str())
            .and_then(|listed| listed.page.adopted_from())
            .is_some_and(|made| made == tab_engine(&state, tab.as_str()))
    }

    fn keep_for_cli(&self, tab: &TabId, mv: &SiteMove) {
        self.bridge.lock().webkit.kept_for_cli.insert(tab.clone());
        note_move(mv, SiteMoveOutcome::KeptForCli, self.opened_by_page(tab));
    }

    fn note_webkit_site(&self, tab: &TabId, url: &str) {
        let site = site_of(url);
        let fresh = {
            let mut bridge = self.bridge.lock();
            match &site {
                None => {
                    bridge.webkit.webkit_sites.remove(tab);
                    false
                }
                Some(site) => {
                    bridge
                        .webkit
                        .webkit_sites
                        .insert(tab.clone(), site.clone())
                        .as_ref()
                        != Some(site)
                }
            }
        };
        let state = self.store().snapshot();
        if fresh
            && engines::rule_for(&state.settings, url).is_none()
            && engines::built_in_engine(&state.settings, url).is_some()
        {
            telemetry::note_streaming_list_visit();
        }
    }

    fn declined_video(&self, mv: &SiteMove) -> bool {
        mv.for_video
            && site_of(&mv.url)
                .is_some_and(|site| self.bridge.lock().webkit.declined.contains(&site))
    }

    fn start_site_move(&self, tab: &TabId, mv: SiteMove) {
        if self.declined_video(&mv) {
            return;
        }
        if held_by_cli(tab) {
            return self.keep_for_cli(tab, &mv);
        }
        let now = self.clock_now();
        let wait = {
            let mut bridge = self.bridge.lock();
            if bridge.webkit.moving.contains(tab) || bridge.webkit.cooling.contains(tab) {
                queue_move(&mut bridge.webkit, tab, mv);
                return;
            }
            let wait = bridge
                .webkit
                .last_moved
                .get(tab)
                .filter(|_| !mv.for_video)
                .map(|at| SITE_MOVE_SPACING.saturating_sub(now.saturating_duration_since(*at)))
                .filter(|left| !left.is_zero());
            if wait.is_none() {
                bridge.webkit.pending_moves.remove(tab);
            }
            wait
        };
        if let Some(wait) = wait {
            {
                let mut bridge = self.bridge.lock();
                bridge.webkit.cooling.insert(tab.clone());
                queue_move(&mut bridge.webkit, tab, mv);
            }
            let wait = self.clock().sleep("ardia-engine-move", wait);
            let me = self.weak();
            let tab = tab.clone();
            self.spawn_under(crate::counted::token(), async move {
                let elapsed = wait.await.is_ok();
                let Some(me) = me.upgrade() else {
                    return;
                };
                me.bridge.lock().webkit.cooling.remove(&tab);
                if elapsed {
                    return me.settle_pending_move(&tab);
                }
                let pending = me.bridge.lock().webkit.pending_moves.remove(&tab);
                if let Some(pending) = pending {
                    me.run_site_move(&tab, pending);
                }
            });
            return;
        }
        self.run_site_move(tab, mv);
    }

    fn run_site_move(&self, tab: &TabId, mv: SiteMove) {
        let state = self.store().snapshot();
        if state.tab(tab.as_str()).is_none() {
            return;
        }
        let from = tab_engine(&state, tab.as_str());
        let opened = self.opened_by_page(tab);
        let stopped_for_cli = Rc::new(Cell::new(false));
        let routed: RoutedHere = {
            let stopped = stopped_for_cli.clone();
            let tab = tab.clone();
            let to = mv.to;
            Rc::new(move |c: &AppCoordinator, url: &str| {
                if !stopped.get() && held_by_cli(&tab) {
                    stopped.set(true);
                    c.bridge.lock().webkit.kept_for_cli.insert(tab.clone());
                }
                !stopped.get() && routed_to(&c.store().snapshot(), &tab, to, url)
            })
        };
        let stayed: Option<Stayed> =
            mv.for_video.then(|| {
                let (tab, site) = (tab.clone(), site_of(&mv.url));
                Rc::new(move |c: &AppCoordinator| {
                    let Some(site) = &site else {
                        return;
                    };
                    let mut bridge = c.bridge.lock();
                    bridge.webkit.declined.insert(site.clone());
                    if bridge.webkit.pending_moves.get(&tab).is_some_and(|kept| {
                        kept.for_video && site_of(&kept.url).as_ref() == Some(site)
                    }) {
                        bridge.webkit.pending_moves.remove(&tab);
                    }
                }) as Stayed
            });
        self.bridge.lock().webkit.moving.insert(tab.clone());
        let check_work = mv.delayed || mv.for_video;
        let Some(work) =
            self.switch_engine_routed(tab, mv.to, None, check_work, Some(routed), stayed)
        else {
            self.bridge.lock().webkit.moving.remove(tab);
            self.count_site_move(tab, &mv, false, stopped_for_cli.get(), opened);
            self.settle_pending_move(tab);
            return;
        };
        let me = self.weak();
        let tab = tab.clone();
        self.spawn(async move {
            let moved = work.await;
            let Some(me) = me.upgrade() else {
                return;
            };
            me.bridge.lock().webkit.moving.remove(&tab);
            me.count_site_move(&tab, &mv, moved, stopped_for_cli.get(), opened);
            if moved && (can_switch_engine(&mv.previous) || needs_chromium(&mv.previous)) {
                me.bridge
                    .lock()
                    .webkit
                    .engine_back
                    .insert(tab.clone(), (from, mv.previous.clone()));
                me.dispatch_quietly(Action::UpdatePage {
                    tab: tab.clone(),
                    update: PageUpdate {
                        can_go_back: Some(true),
                        ..PageUpdate::default()
                    },
                });
            }
            me.settle_pending_move(&tab);
        });
    }

    fn count_site_move(
        &self,
        tab: &TabId,
        mv: &SiteMove,
        moved: bool,
        stopped_for_cli: bool,
        opened: bool,
    ) {
        if !moved && stopped_for_cli {
            note_move(mv, SiteMoveOutcome::KeptForCli, opened);
        } else if !mv.for_video
            && (moved || !self.bridge.lock().webkit.pending_moves.contains_key(tab))
        {
            note_move(
                mv,
                if moved {
                    SiteMoveOutcome::Moved
                } else {
                    SiteMoveOutcome::Dropped
                },
                opened,
            );
        }
    }

    fn settle_pending_move(&self, tab: &TabId) {
        let Some(pending) = self.bridge.lock().webkit.pending_moves.remove(tab) else {
            return;
        };
        let state = self.store().snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return;
        };
        let here = engines::current_url(listed);
        if site_of(here) != site_of(&pending.url)
            || self.declined_video(&pending)
            || tab_engine(&state, tab.as_str()) == pending.to
            || !routed_to(&state, tab, pending.to, here)
        {
            return;
        }
        self.start_site_move(tab, pending);
    }

    pub(crate) fn offer_webkit(&self, tab: &TabId, key_system: &str) {
        let state = self.store().snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return;
        };
        if tab_engine(&state, tab.as_str()) == PageEngine::Webkit {
            return;
        }
        let Some(site) = site_of(&listed.url) else {
            return;
        };
        match single_engine(&state.settings) {
            Some(PageEngine::Chromium) => return self.tell_chromium_mode_blocks(listed, &site),
            Some(_) => return,
            None => {}
        }
        let rule = chosen_engine(&state.settings, &listed.url);
        if rule == Some(PageEngine::Chromium) || self.bridge.lock().webkit.declined.contains(&site)
        {
            return;
        }
        if rule == Some(PageEngine::Webkit) {
            return self.move_for_protected_video(tab, &site, key_system);
        }
        if !can_switch_engine(&listed.url) {
            return;
        }
        self.show_engine_offer(listed, &site, key_system);
    }

    fn move_for_protected_video(&self, tab: &TabId, site: &str, key_system: &str) {
        if self.bridge.lock().webkit.probing_video.contains(tab) {
            return;
        }
        let holds = self.mode_still_holds();
        let consent = ardia_telemetry::counts::consent_in_scope();
        let document = self.document_of(tab);
        let on_site: StillWanted = {
            let (tab, site) = (tab.clone(), site.to_owned());
            Rc::new(move |c: &AppCoordinator| {
                let now = c.store().snapshot();
                holds(c)
                    && c.document_of(&tab) == document
                    && now.tab(tab.as_str()).is_some_and(|t| {
                        site_of(engines::current_url(t)).as_deref() == Some(site.as_str())
                            && tab_engine(&now, tab.as_str()) != PageEngine::Webkit
                    })
            })
        };
        let (key, offered_site, still) = (key_system.to_owned(), site.to_owned(), on_site.clone());
        let video = move |c: &AppCoordinator, tab: &TabId, opener: OpenerState| {
            let state = c.store().snapshot();
            let Some(listed) = state.tab(tab.as_str()) else {
                return;
            };
            let here = engines::current_url(listed);
            let declined = c.bridge.lock().webkit.declined.contains(&offered_site);
            if declined || !still(c) || !routed_to(&state, tab, PageEngine::Webkit, here) {
                return;
            }
            let mv = SiteMove {
                to: PageEngine::Webkit,
                url: here.to_owned(),
                previous: String::new(),
                delayed: false,
                for_video: true,
                consent: consent.clone(),
            };
            match opener {
                OpenerState::Gone => c.start_site_move(tab, mv),
                OpenerState::Live => {
                    note_move(&mv, SiteMoveOutcome::KeptForOpener, true);
                    c.show_engine_offer(listed, &offered_site, &key);
                }
                OpenerState::Unknown => {
                    note_move(&mv, SiteMoveOutcome::Dropped, true);
                    c.show_engine_offer(listed, &offered_site, &key);
                }
            }
        };
        if !self.opened_by_page(tab) {
            return video(self, tab, OpenerState::Gone);
        }
        self.bridge.lock().webkit.probing_video.insert(tab.clone());
        let probe = self.opener_state(tab, on_site.clone());
        let me = self.weak();
        let tab = tab.clone();
        self.spawn(async move {
            let opener = probe.await;
            let Some(me) = me.upgrade() else {
                return;
            };
            me.bridge.lock().webkit.probing_video.remove(&tab);
            video(&me, &tab, opener);
        });
    }

    fn show_engine_offer(&self, listed: &ardia_state::tabs::Tab, site: &str, key_system: &str) {
        let state = self.store().snapshot();
        if !state.settings.offer_webkit_for_protected_video {
            return;
        }
        let mut bridge = self.bridge.lock();
        if bridge
            .webkit
            .offers
            .get(&listed.id)
            .is_some_and(|offer| offer.site == site)
        {
            return;
        }
        bridge.webkit.offers.insert(
            listed.id.clone(),
            EngineOffer {
                site: site.to_owned(),
                host: engines::host_label(site),
                key_system: key_system.to_owned(),
                can_remember: !listed.is_incognito(),
            },
        );
        drop(bridge);
        self.touch(listed.window_id.clone());
        self.mark_dirty();
    }

    fn tell_chromium_mode_blocks(&self, listed: &ardia_state::tabs::Tab, site: &str) {
        if !self
            .bridge
            .lock()
            .webkit
            .told_chromium_mode
            .insert(site.to_owned())
        {
            return;
        }
        telemetry::note_engine_mode_video_notice(false);
        let mut toast = ardia_ui::popovers::toast::toast(
            chromium_mode_toast(site),
            ToastKind::Info,
            Some(OPEN_SETTINGS),
            ardia_state::store::now_ms(),
        );
        toast.icon = Some("play.rectangle".into());
        self.dispatch_quietly(Action::PushToast {
            window: listed.window_id.clone(),
            toast,
        });
    }

    pub fn engine_offer_of(&self, tab: &TabId) -> Option<EngineOffer> {
        self.bridge.lock().webkit.offers.get(tab).cloned()
    }

    fn clear_engine_offer(&self, tab: &TabId) {
        let removed = self.bridge.lock().webkit.offers.remove(tab);
        if removed.is_some() {
            self.mark_dirty();
        }
    }

    pub fn answer_engine_offer(&self, tab: &TabId, accept: bool, remember: bool) {
        if accept {
            self.open_page_in_engine(
                tab,
                PageEngine::Webkit,
                Some(Some(PageEngine::Webkit)),
                true,
            );
            return;
        }
        let offer = self.bridge.lock().webkit.offers.get(tab).cloned();
        if let Some(offer) = offer {
            self.bridge
                .lock()
                .webkit
                .declined
                .insert(offer.site.clone());
            if remember && offer.can_remember {
                self.set_website_engine(&offer.site, Some(PageEngine::Chromium));
            }
        }
        self.clear_engine_offer(tab);
    }

    pub fn set_website_engine(&self, url: &str, engine: Option<PageEngine>) {
        let state = self.store().snapshot();
        let Some(rules) =
            engines::with_website_engine(&state.settings.website_engines, url, engine)
        else {
            return;
        };
        self.dispatch_quietly(Action::UpdateSettings {
            patch: SettingsPatch::new().set("websiteEngines", &rules),
            from_sync: false,
        });
    }

    pub fn toggle_engine_of(&self, tab: &TabId) {
        let state = self.store().snapshot();
        let to = engines::other_engine(tab_engine(&state, tab.as_str()));
        self.open_page_in_engine(tab, to, None, true);
    }

    pub fn open_page_in_engine(
        &self,
        tab: &TabId,
        engine: PageEngine,
        rule: Option<Option<PageEngine>>,
        check_work: bool,
    ) {
        if let Some(work) = self.switch_engine(tab, engine, rule, check_work) {
            self.spawn(async move {
                work.await;
            });
        }
    }

    pub(crate) fn switch_engine(
        &self,
        tab: &TabId,
        engine: PageEngine,
        rule: Option<Option<PageEngine>>,
        check_work: bool,
    ) -> Option<LocalBoxFuture<'static, bool>> {
        self.switch_engine_routed(tab, engine, rule, check_work, None, None)
    }

    fn switch_engine_routed(
        &self,
        tab: &TabId,
        engine: PageEngine,
        rule: Option<Option<PageEngine>>,
        check_work: bool,
        routed: Option<RoutedHere>,
        stayed: Option<Stayed>,
    ) -> Option<LocalBoxFuture<'static, bool>> {
        if !self.offers_webkit() {
            return None;
        }
        let me = self.weak().upgrade()?;
        if !self.bridge.lock().webkit.switching.insert(tab.clone()) {
            return None;
        }
        let state = self.store().snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            self.bridge.lock().webkit.switching.remove(tab);
            return None;
        };
        let url = engines::current_url(listed).to_owned();
        let reachable =
            can_switch_engine(&url) || (engine == PageEngine::Chromium && web_store_page(&url));
        let forced = mode_engine_for(&state, listed, &url);
        if !reachable
            || forced.is_some_and(|forced| forced != engine)
            || routed.as_ref().is_some_and(|routed| !routed(self, &url))
        {
            self.bridge.lock().webkit.switching.remove(tab);
            return None;
        }
        let save_rule = rule.filter(|_| !listed.is_incognito());
        self.clear_engine_offer(tab);
        if tab_engine(&state, tab.as_str()) == engine {
            if let Some(rule) = save_rule {
                self.set_website_engine(&url, rule);
            }
            self.bridge.lock().webkit.switching.remove(tab);
            return Some(futures::future::ready(true).boxed_local());
        }
        let asks = check_work && state.settings.engine_switch_asks_about_unsaved_work;
        let window = listed.window_id.clone();
        let navigation = listed.page.navigation_seq();
        let document = check_work.then(|| self.document_of(tab));
        let tab = tab.clone();
        let unsaved = asks.then(|| self.has_unsaved_work(&tab));
        let consent = ardia_telemetry::counts::consent_in_scope();
        Some(
            ardia_telemetry::counts::counting_in(consent, async move {
                let moved = me
                    .run_switch(
                        &tab,
                        &url,
                        SwitchPlan {
                            engine,
                            navigation,
                            document,
                            save_rule,
                            unsaved,
                            window,
                            check_work,
                            routed,
                            stayed,
                        },
                    )
                    .await;
                me.bridge.lock().webkit.switching.remove(&tab);
                moved
            })
            .boxed_local(),
        )
    }

    async fn run_switch(self: &Arc<Self>, tab: &TabId, url: &str, plan: SwitchPlan) -> bool {
        let SwitchPlan {
            engine,
            navigation,
            document,
            save_rule,
            unsaved,
            window,
            check_work,
            routed,
            stayed,
        } = plan;
        let holds = self.mode_still_holds();
        let still: Rc<dyn Fn() -> bool> = {
            let me = Arc::downgrade(self);
            let tab = tab.clone();
            let url = url.to_owned();
            let same_site_will_do = !check_work && routed.is_some();
            Rc::new(move || {
                let Some(me) = me.upgrade() else {
                    return false;
                };
                let state = me.store().snapshot();
                holds(&me)
                    && document.is_none_or(|document| me.document_of(&tab) == document)
                    && state.tab(tab.as_str()).is_some_and(|now| {
                        let at = engines::current_url(now);
                        now.page.navigation_seq() == navigation
                            && routed.as_ref().is_none_or(|routed| routed(&me, at))
                            && if same_site_will_do {
                                site_of(at) == site_of(&url)
                            } else {
                                at == url
                            }
                    })
            })
        };
        if let Some(unsaved) = unsaved
            && unsaved.await
        {
            if !still() {
                return false;
            }
            let (title, message, confirm) = confirm_for_switch(engine);
            let confirmed = self
                .ask_confirm(Some(window), title, message, confirm)
                .await
                .unwrap_or(false);
            if !confirmed
                && still()
                && let Some(stayed) = &stayed
            {
                stayed(self);
            }
            if !still() || !confirmed {
                return false;
            }
        }
        if !still() {
            return false;
        }
        if self.carries_site_data() {
            self.carry_sign_in(tab, url, engine, Some(still.clone()))
                .await;
        }
        if !still() {
            return false;
        }
        let from = tab_engine(&self.store().snapshot(), tab.as_str());
        let held = if from != engine {
            self.hold_page_for_swap(tab, engine, url, true).await
        } else {
            None
        };
        if !still() {
            self.drop_swap(tab, held);
            return false;
        }
        if let Some(rule) = save_rule {
            self.set_website_engine(url, rule);
        }
        if tab_engine(&self.store().snapshot(), tab.as_str()) == engine {
            self.drop_swap(tab, held);
            return true;
        }
        self.switch_tab_engine(tab, engine, url);
        if held.is_some() {
            self.watch_first_paint(tab);
        }
        true
    }

    fn switch_tab_engine(&self, tab: &TabId, engine: PageEngine, url: &str) {
        let state = self.store().snapshot();
        if tab_engine(&state, tab.as_str()) == engine
            && state
                .tab(tab.as_str())
                .is_some_and(|t| t.engine == Some(engine))
        {
            return;
        }
        self.dispatch_quietly(Action::MovePage {
            tab: tab.clone(),
            engine,
        });
        self.drop_live_page(tab);
        let now = self.clock_now();
        self.bridge
            .lock()
            .webkit
            .last_moved
            .insert(tab.clone(), now);
        let state = self.store().snapshot();
        if let Some(listed) = state.tab(tab.as_str())
            && listed.url.is_empty()
            && !url.is_empty()
        {
            self.dispatch_quietly(Action::Navigate {
                tab: tab.clone(),
                input: url.to_owned(),
            });
        }
        if let Some(listed) = state.tab(tab.as_str()) {
            self.touch(listed.window_id.clone());
        }
        self.mark_dirty();
    }

    fn has_unsaved_work(&self, tab: &TabId) -> LocalBoxFuture<'static, bool> {
        if !page::has(tab) && self.engine_tab(tab).is_none() {
            return futures::future::ready(false).boxed_local();
        }
        let body = format!("post(\"result\", JSON.stringify({UNSAVED_WORK}))");
        self.evaluate_page_within(tab, &body, UNSAVED_DEADLINE)
            .map(|answer| answer.and_then(|v| v.as_bool()).unwrap_or(false))
            .boxed_local()
    }

    pub(crate) fn ask_confirm(
        &self,
        window: Option<WindowId>,
        title: String,
        message: String,
        confirm: String,
    ) -> oneshot::Receiver<bool> {
        self.ask_confirm_with(window, title, message, confirm, "Stay on Page")
    }

    pub(crate) fn ask_confirm_with(
        &self,
        window: Option<WindowId>,
        title: String,
        message: String,
        confirm: String,
        cancel: &str,
    ) -> oneshot::Receiver<bool> {
        self.ask_confirmation(
            window,
            ardia_ui::host::Confirmation {
                title,
                message,
                confirm,
                destructive: false,
            },
            cancel,
        )
    }

    pub(crate) fn ask_confirmation(
        &self,
        window: Option<WindowId>,
        question: ardia_ui::host::Confirmation,
        cancel: &str,
    ) -> oneshot::Receiver<bool> {
        let (answer, reply) = oneshot::channel();
        let id = {
            let mut bridge = self.bridge.lock();
            bridge.webkit.next_confirm += 1;
            let id = bridge.webkit.next_confirm;
            bridge.webkit.confirms.insert(id, answer);
            id
        };
        self.effect(ShellEffect::Confirm(ConfirmRequest {
            id,
            window,
            title: question.title,
            message: question.message,
            confirm: question.confirm,
            cancel: cancel.to_owned(),
            destructive: question.destructive,
        }));
        reply
    }

    pub fn unanswered_confirm(&self, id: u64) {
        let waiting = self.bridge.lock().webkit.confirms.remove(&id);
        if waiting.is_some() {
            log::info!("a confirmation found no window to ask in, so it stays unanswered");
        }
        drop(waiting);
    }

    pub fn answer_confirm(&self, id: u64, confirmed: bool) {
        if let Some(answer) = self.bridge.lock().webkit.confirms.remove(&id) {
            let _ = answer.send(confirmed);
        }
    }

    pub fn engine_mode_pending(&self) -> Option<EngineMode> {
        self.bridge.lock().webkit.mode_pending
    }

    fn mode_carries(
        &self,
        state: &BrowserState,
        moving: &[(TabId, PageEngine, String)],
        identities: &HashMap<TabId, PageIdentity>,
    ) -> HashMap<(ProfileId, String, PageEngine), ModeCarry> {
        let mut groups = HashMap::new();
        for (id, to, url) in moving {
            let tab = &state.tabs[id];
            let Some(origin) = site_of(url).filter(|_| !tab.is_incognito()) else {
                continue;
            };
            groups
                .entry((tab.profile_id.clone(), origin, *to))
                .or_insert_with(|| ModeCarry {
                    binding: WebKitStoreBinding::new(
                        self,
                        state.engine_profile(&tab.profile_id),
                        Some(tab.profile_id.clone()),
                    ),
                    pages: Vec::new(),
                })
                .pages
                .push(ModeCarryPage {
                    tab: id.clone(),
                    identity: identities[id],
                    profile_generation: tab.profile_generation,
                });
        }
        groups
    }

    async fn carry_mode_pages(
        self: &Arc<Self>,
        state: &BrowserState,
        moving: &[(TabId, PageEngine, String)],
        checked: &HashMap<TabId, PageIdentity>,
    ) {
        let carries = self.mode_carries(state, moving, checked).into_iter().map(
            |((profile, origin, to), group)| {
                let weak = self.weak();
                let pages = group.pages;
                let expected_origin = origin.clone();
                let still = Rc::new(move || {
                    weak.upgrade().is_some_and(|app| {
                        let state = app.store().snapshot();
                        pages.iter().any(|page| {
                            state.tabs.get(&page.tab).is_some_and(|tab| {
                                tab.profile_id == profile
                                    && tab.profile_generation == page.profile_generation
                                    && site_of(engines::current_url(tab)).as_ref()
                                        == Some(&expected_origin)
                                    && (app.document_of(&page.tab), tab.page.navigation_seq())
                                        == page.identity
                            })
                        })
                    })
                });
                self.carry_sign_in_for_origin(group.binding, origin, to, still)
            },
        );
        futures::future::join_all(carries).await;
    }

    pub fn change_engine_mode(&self, mode: EngineMode) {
        let before = self.store().snapshot();
        if self.bridge.lock().webkit.mode_pending.is_some() || before.settings.engine_mode == mode {
            return;
        }
        let Some(me) = self.weak().upgrade() else {
            return;
        };
        self.bridge.lock().webkit.mode_pending = Some(mode);
        self.mark_dirty();
        let moving = mode_moves(&before, mode);
        let asks = before.settings.engine_switch_asks_about_unsaved_work;
        let first_checked: HashMap<TabId, PageIdentity> = moving
            .iter()
            .map(|(tab, _, _)| (tab.clone(), self.page_identity(tab)))
            .collect();
        let checks: Vec<_> = if asks {
            moving
                .iter()
                .map(|(tab, _, _)| self.has_unsaved_work(tab))
                .collect()
        } else {
            Vec::new()
        };
        let window = self.command_window(&before);
        let consent = ardia_telemetry::counts::consent_in_scope();
        let started_in = before.settings.engine_mode;
        let generation = self.bridge.lock().webkit.mode_generation;
        self.spawn(ardia_telemetry::counts::counting_in(consent, async move {
            let unsaved = futures::future::join_all(checks)
                .await
                .into_iter()
                .filter(|dirty| *dirty)
                .count();
            if unsaved > 0 {
                let (title, message, confirm) = confirm_for_mode(mode, unsaved);
                let answer = me.ask_confirm_with(window.clone(), title, message, confirm, "Cancel");
                if !answer.await.unwrap_or(false) {
                    telemetry::note_engine_mode_change(true, 0);
                    me.bridge.lock().webkit.mode_pending = None;
                    me.mark_dirty();
                    return;
                }
            }
            let mut checked = first_checked;
            let still_this_switch = |me: &AppCoordinator| {
                me.store().snapshot().settings.engine_mode == started_in
                    && me.bridge.lock().webkit.mode_generation == generation
            };
            let mut holds = HashMap::new();
            let mut rounds = 0;
            let mut carry_recent = mode != EngineMode::Automatic;
            loop {
                loop {
                    if !still_this_switch(&me) || rounds >= MODE_SWITCH_ROUNDS {
                        me.stand_down_mode_switch(holds, None);
                        return;
                    }
                    let stale: Vec<TabId> = mode_moves(&me.store().snapshot(), mode)
                        .into_iter()
                        .map(|(tab, _, _)| tab)
                        .filter(|tab| checked.get(tab) != Some(&me.page_identity(tab)))
                        .collect();
                    if stale.is_empty() {
                        break;
                    }
                    rounds += 1;
                    for tab in &stale {
                        checked.insert(tab.clone(), me.page_identity(tab));
                    }
                    if !asks {
                        continue;
                    }
                    let checks: Vec<_> = stale.iter().map(|tab| me.has_unsaved_work(tab)).collect();
                    let unsaved = futures::future::join_all(checks)
                        .await
                        .into_iter()
                        .filter(|dirty| *dirty)
                        .count();
                    if unsaved > 0 {
                        let (title, message, confirm) = confirm_for_mode(mode, unsaved);
                        let answer =
                            me.ask_confirm_with(window.clone(), title, message, confirm, "Cancel");
                        if !answer.await.unwrap_or(false) {
                            me.stand_down_mode_switch(holds, Some(true));
                            return;
                        }
                    }
                }
                let current = me.store().snapshot();
                let moving = mode_moves(&current, mode);
                if me.carries_site_data() {
                    me.carry_mode_pages(&current, &moving, &checked).await;
                    if std::mem::take(&mut carry_recent) {
                        let to = if mode == EngineMode::Webkit {
                            PageEngine::Webkit
                        } else {
                            PageEngine::Chromium
                        };
                        me.carry_recent_sites(to).await;
                    }
                }
                if !still_this_switch(&me) {
                    me.stand_down_mode_switch(holds, None);
                    return;
                }
                let after_carry = me.store().snapshot();
                let ready = mode_moves(&after_carry, mode);
                let targets: HashMap<_, _> = moving
                    .iter()
                    .map(|(tab, to, url)| (tab, (*to, site_of(url))))
                    .collect();
                if ready.iter().any(|(tab, to, url)| {
                    targets.get(tab) != Some(&(*to, site_of(url)))
                        || checked.get(tab) != Some(&me.page_identity(tab))
                        || current.tabs[tab].profile_generation
                            != after_carry.tabs[tab].profile_generation
                }) {
                    rounds += 1;
                    continue;
                }
                let reads: Vec<_> = ready
                    .into_iter()
                    .map(|(tab, to, url)| {
                        let hold = me.hold_page_for_swap(&tab, to, &url, true);
                        async move { (tab, hold.await) }
                    })
                    .collect();
                for (tab, held) in futures::future::join_all(reads).await {
                    if let Some(id) = held {
                        holds.insert(tab, id);
                    }
                }
                let settled = still_this_switch(&me)
                    && mode_moves(&me.store().snapshot(), mode)
                        .iter()
                        .all(|(tab, _, _)| checked.get(tab) == Some(&me.page_identity(tab)));
                if settled {
                    break;
                }
                rounds += 1;
                for (tab, held) in holds.drain() {
                    me.drop_swap(&tab, Some(held));
                }
            }
            let moved = me.apply_engine_mode(mode, &holds);
            telemetry::note_engine_mode_change(false, moved);
        }));
    }

    fn page_identity(&self, tab: &TabId) -> PageIdentity {
        let seq = self
            .store()
            .snapshot()
            .tab(tab.as_str())
            .and_then(|t| t.page.navigation_seq());
        (self.document_of(tab), seq)
    }

    fn stand_down_mode_switch(&self, holds: HashMap<TabId, u64>, cancelled: Option<bool>) {
        for (tab, held) in holds {
            self.drop_swap(&tab, Some(held));
        }
        if let Some(cancelled) = cancelled {
            telemetry::note_engine_mode_change(cancelled, 0);
        }
        self.bridge.lock().webkit.mode_pending = None;
        self.mark_dirty();
    }

    fn apply_engine_mode(self: &Arc<Self>, mode: EngineMode, holds: &HashMap<TabId, u64>) -> u64 {
        self.bridge.lock().webkit.mode_generation += 1;
        let now = self.store().snapshot();
        let mut next = (*now.settings).clone();
        next.engine_mode = mode;
        let plan: Vec<(TabId, PageEngine, PageEngine, Option<PageEngine>)> = now
            .tabs
            .values()
            .map(|tab| {
                (
                    tab.id.clone(),
                    tab_engine(&now, tab.id.as_str()),
                    engines::engine_under_mode(&now, &next, tab),
                    tab.engine,
                )
            })
            .collect();
        self.dispatch_quietly(Action::UpdateSettings {
            patch: SettingsPatch::new().set("engineMode", mode),
            from_sync: false,
        });
        self.bridge.lock().webkit.engine_back.clear();
        let mut moved = 0;
        for (tab, from, to, pinned) in plan {
            if from == to {
                if pinned.is_some_and(|engine| engine != to) {
                    self.dispatch_quietly(Action::SetEngine {
                        tab: tab.clone(),
                        engine: Some(to),
                    });
                }
                self.drop_swap(&tab, holds.get(&tab).copied());
                continue;
            }
            moved += 1;
            self.dispatch_quietly(Action::MovePage {
                tab: tab.clone(),
                engine: to,
            });
            self.drop_live_page(&tab);
            if holds.contains_key(&tab) {
                self.watch_first_paint(&tab);
            }
        }
        {
            let mut bridge = self.bridge.lock();
            if mode != EngineMode::Automatic {
                bridge.webkit.offers.clear();
            }
            bridge.webkit.mode_pending = None;
        }
        self.mark_dirty();
        moved
    }

    pub(crate) fn engine_back_of(&self, tab: &TabId) -> Option<(PageEngine, String)> {
        self.bridge.lock().webkit.engine_back.get(tab).cloned()
    }

    pub(crate) fn adjust_page_update(&self, tab: &TabId, update: &mut PageUpdate) {
        super::swap::hold(tab, update);
        if let Some(real) = update.can_go_back {
            let mut bridge = self.bridge.lock();
            bridge.webkit.real_can_go_back.insert(tab.clone(), real);
            if !real && bridge.webkit.engine_back.contains_key(tab) {
                update.can_go_back = Some(true);
            }
        }
    }

    pub(crate) fn go_back_across_engines(&self, tab: &TabId) -> bool {
        let Some((engine, url)) = self.engine_back_of(tab) else {
            return false;
        };
        let state = self.store().snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return false;
        };
        if self
            .bridge
            .lock()
            .webkit
            .real_can_go_back
            .get(tab)
            .copied()
            .unwrap_or(false)
        {
            return false;
        }
        let forced = mode_engine_for(&state, listed, &url);
        if forced.is_some_and(|forced| forced != engine) {
            self.bridge.lock().webkit.engine_back.remove(tab);
            return false;
        }
        let Some(me) = self.weak().upgrade() else {
            return false;
        };
        let from = engines::current_url(listed).to_owned();
        let navigation = listed.live.navigation.clone();
        let window = listed.window_id.clone();
        let asks = state.settings.engine_switch_asks_about_unsaved_work;
        let unsaved = asks.then(|| self.has_unsaved_work(tab));
        let tab = tab.clone();
        self.spawn(async move {
            let still = |me: &Arc<Self>| {
                let state = me.store().snapshot();
                state.tab(tab.as_str()).is_some_and(|now| {
                    engines::current_url(now) == from && now.live.navigation == navigation
                }) && me
                    .engine_back_of(&tab)
                    .as_ref()
                    .map(|(e, u)| (e, u.as_str()))
                    == Some((&engine, url.as_str()))
            };
            if let Some(unsaved) = unsaved
                && unsaved.await
            {
                if !still(&me) {
                    return;
                }
                let (title, message, confirm) = confirm_for_back(engine);
                if !me
                    .ask_confirm(Some(window), title, message, confirm)
                    .await
                    .unwrap_or(false)
                {
                    return;
                }
            }
            if !still(&me) {
                return;
            }
            let held = me.hold_page_for_swap(&tab, engine, &url, false).await;
            if !still(&me) {
                me.drop_swap(&tab, held);
                return;
            }
            me.bridge.lock().webkit.engine_back.remove(&tab);
            me.dispatch_quietly(Action::SetEngine {
                tab: tab.clone(),
                engine: Some(engine),
            });
            me.drop_live_page(&tab);
            me.dispatch_quietly(Action::Navigate {
                tab: tab.clone(),
                input: url.clone(),
            });
            if held.is_some() {
                me.watch_first_paint(&tab);
            }
            me.mark_dirty();
        });
        true
    }
}

pub fn confirm_for_back(engine: PageEngine) -> (String, String, String) {
    (
        "Go back to the previous page?".to_owned(),
        format!(
            "It opens in {}, so changes you made on this page may not be saved.",
            engines::engine_name(engine)
        ),
        "Go Back".to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_state::BrowserStore;
    use ardia_state::ids::IdGen;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use ardia_state::windows::WindowKind;

    #[test]
    fn a_webkit_home_settles_without_a_redirect_and_retires_on_the_first_link() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let home = "https://home.example/";
        for document_commit in [true, false] {
            let app = confirming_app();
            let tab = app
                .dispatch_quietly(Action::OpenWindow {
                    kind: WindowKind::Main,
                    profile: None,
                    url: None,
                    frame: None,
                })
                .unwrap()
                .tab
                .unwrap();
            app.dispatch_quietly(Action::Navigate {
                tab: tab.clone(),
                input: home.into(),
            });
            app.dispatch_quietly(NewTabHome::opening(tab.clone()));
            let current = || app.store().snapshot().tabs[&tab].clone();
            let navigate = |url: &str, can_go_back| {
                let nav = WebKitNavigation {
                    url: url.into(),
                    committed_url: url.into(),
                    can_go_back,
                    loading: false,
                    ..Default::default()
                };
                let (update, _) = app.webkit_navigation_update(&tab, &current(), &nav);
                app.dispatch_quietly(Action::UpdatePage {
                    tab: tab.clone(),
                    update,
                });
            };
            app.apply_webkit_commit(&current(), "about:blank");
            navigate("about:blank", false);
            assert_eq!(current().live.new_tab_home, Some(NewTabHome::Opening));
            assert_eq!(current().live.navigation.as_deref(), Some(home));
            if document_commit {
                app.apply_webkit_commit(&current(), home);
                assert_eq!(current().live.new_tab_home, Some(NewTabHome::Committed));
                assert_eq!(current().live.navigation, None);
            }
            navigate(home, false);
            assert_eq!(current().live.new_tab_home, Some(NewTabHome::Committed));
            assert_eq!(current().live.navigation, None);
            navigate("https://article.example/", true);
            assert_eq!(current().live.new_tab_home, None);
        }
    }

    #[test]
    fn another_webkit_document_retires_a_home_with_existing_history() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let app = confirming_app();
        let home = "https://home.example/";
        let tab = app
            .dispatch_quietly(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some(home.into()),
                frame: None,
            })
            .unwrap()
            .tab
            .unwrap();
        let current = || app.store().snapshot().tabs[&tab].clone();
        let update = |update| {
            app.dispatch_quietly(Action::UpdatePage {
                tab: tab.clone(),
                update,
            });
        };
        update(PageUpdate {
            can_go_back: Some(true),
            ..Default::default()
        });
        app.dispatch_quietly(NewTabHome::opening(tab.clone()));
        app.apply_webkit_commit(&current(), home);
        assert_eq!(current().live.new_tab_home, Some(NewTabHome::Committed));
        for url in [
            "https://home.example/mail",
            "https://home.example/mail#inbox",
        ] {
            let nav = WebKitNavigation {
                url: url.into(),
                committed_url: url.into(),
                can_go_back: true,
                ..Default::default()
            };
            update(app.webkit_navigation_update(&tab, &current(), &nav).0);
            assert_eq!(current().url, url);
            assert_eq!(current().live.new_tab_home, Some(NewTabHome::Committed));
        }
        app.apply_webkit_commit(&current(), "https://article.example/");
        let listed = current();
        assert!(listed.live.can_go_back && !listed.live.can_go_forward);
        assert_eq!(listed.live.new_tab_home, None);
    }

    #[test]
    fn uncommitted_webkit_stop_crash_and_swap_release_keep_opening_home() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let home = "https://home.example/";
        let app = confirming_app();
        let tab = app
            .dispatch_quietly(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some(home.into()),
                frame: None,
            })
            .unwrap()
            .tab
            .unwrap();
        app.dispatch_quietly(NewTabHome::opening(tab.clone()));
        let current = || app.store().snapshot().tabs[&tab].clone();
        assert_eq!(current().live.navigation, None);
        assert_eq!(current().live.new_tab_home, Some(NewTabHome::Opening));

        for committed_url in ["", "about:blank"] {
            app.dispatch_quietly(Action::UpdatePage {
                tab: tab.clone(),
                update: PageUpdate {
                    loading: Some(true),
                    ..Default::default()
                },
            });
            assert!(current().live.loading);
            let nav = WebKitNavigation {
                url: home.into(),
                committed_url: committed_url.into(),
                loading: false,
                ..Default::default()
            };
            let (update, _) = app.webkit_navigation_update(&tab, &current(), &nav);
            app.dispatch_quietly(Action::UpdatePage {
                tab: tab.clone(),
                update,
            });
            assert!(!current().live.loading);
            assert_eq!(current().live.new_tab_home, Some(NewTabHome::Opening));
        }

        app.dispatch_quietly(Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                loading: Some(true),
                ..Default::default()
            },
        });
        app.apply_webkit_crash(&current());
        assert!(!current().live.loading);
        assert_eq!(current().live.new_tab_home, Some(NewTabHome::Opening));

        app.dispatch_quietly(Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                loading: Some(true),
                ..Default::default()
            },
        });
        app.release_held(
            &tab,
            crate::webkit::swap::Held {
                loading: Some(false),
                progress: None,
            },
        );
        assert!(!current().live.loading);
        assert_eq!(current().live.new_tab_home, Some(NewTabHome::Opening));

        app.apply_webkit_commit(&current(), home);
        assert_eq!(current().live.new_tab_home, Some(NewTabHome::Committed));
    }

    #[test]
    fn a_webkit_page_leaving_its_icons_host_drops_the_icon() {
        let session = SessionData::fresh(LoadOptions::default());
        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::from_session(session, 1_795_000_000_000),
            IdGen::with_launch("w7817"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.dispatch_quietly(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: Some("https://accounts.google.com/v3/signin/identifier".into()),
            frame: None,
        });
        let snap = app.store().snapshot();
        let win = snap.window_order.last().cloned().unwrap();
        let tab = snap.active_tab(win.as_str()).unwrap().id.clone();
        app.favicon_for_tab(tab.clone(), Some("data:image/png;base64,AAAA".into()));
        let listed = app.store().snapshot().tab(tab.as_str()).unwrap().clone();
        assert!(listed.favicon.is_some());
        let navigation = |url: &str| WebKitNavigation {
            url: url.to_owned(),
            committed_url: url.to_owned(),
            title: "Page".into(),
            loading: true,
            ..WebKitNavigation::default()
        };
        let (same_host, _) = app.webkit_navigation_update(
            &tab,
            &listed,
            &navigation("https://accounts.google.com/v3/signin/challenge"),
        );
        assert_eq!(
            same_host.favicon, None,
            "a move within the icon's host keeps the icon"
        );
        let (home, moved) = app.webkit_navigation_update(
            &tab,
            &listed,
            &navigation("https://calendar.google.com/calendar/u/0/r"),
        );
        assert!(moved);
        assert_eq!(
            home.favicon,
            Some(None),
            "a WebKit page that leaves its icon's host drops the icon, as a Chromium page does"
        );
    }

    #[test]
    fn private_sessions_and_engine_back_entries() {
        let session = SessionData::fresh(LoadOptions::default());
        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::from_session(session, 1_795_000_000_000),
            IdGen::with_launch("w10r"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        let open = |kind, url: Option<&str>| {
            app.dispatch_quietly(Action::OpenWindow {
                kind,
                profile: None,
                url: url.map(str::to_owned),
                frame: None,
            });
            app.store().snapshot().window_order.last().cloned().unwrap()
        };
        let win = open(WindowKind::Main, Some("https://a.example/"));
        let snap = app.store().snapshot();
        let tab = snap.active_tab(win.as_str()).unwrap().id.clone();

        let ended = || app.end_closed_private_sessions(&app.store().snapshot());
        let first = open(WindowKind::Incognito, None);
        let second = open(WindowKind::Incognito, None);
        assert_eq!(private_sessions(&app.store().snapshot()).len(), 1);
        assert!(ended().is_empty());
        app.dispatch_quietly(Action::CloseWindow { window: first });
        assert!(ended().is_empty());
        app.dispatch_quietly(Action::CloseWindow { window: second });
        assert_eq!(ended(), vec![String::new()]);

        let adjust = || {
            let mut u = PageUpdate {
                can_go_back: Some(false),
                ..Default::default()
            };
            app.adjust_page_update(&tab, &mut u);
            u.can_go_back
        };
        assert_eq!(adjust(), Some(false));
        let back = (PageEngine::Webkit, "https://b.example/".into());
        let mut bridge = app.bridge.lock();
        bridge.webkit.engine_back.insert(tab.clone(), back);
        drop(bridge);
        assert_eq!(adjust(), Some(true));
        app.dispatch_quietly(Action::UpdateSettings {
            patch: SettingsPatch::new().set("engineMode", EngineMode::Chromium),
            from_sync: false,
        });
        assert!(!app.go_back_across_engines(&tab) && app.engine_back_of(&tab).is_none());
    }

    fn asked_confirmations(app: &AppCoordinator) -> Vec<ConfirmRequest> {
        app.take_effects()
            .into_iter()
            .filter_map(|effect| match effect {
                ShellEffect::Confirm(request) => Some(request),
                _ => None,
            })
            .collect()
    }

    fn confirming_app() -> Arc<AppCoordinator> {
        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::from_session(
                SessionData::fresh(LoadOptions::default()),
                1_795_000_000_000,
            ),
            IdGen::with_launch("confirms"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.take_effects();
        app
    }

    #[test]
    fn a_destructive_question_asked_by_window_id_is_critical_so_enter_cancels() {
        let app = confirming_app();
        let _reply = app.ask_confirmation(
            Some(WindowId::new("w")),
            ardia_ui::host::Confirmation {
                title: "Delete from History?".to_owned(),
                message: String::new(),
                confirm: "Delete".to_owned(),
                destructive: true,
            },
            "Cancel",
        );
        let asked = asked_confirmations(&app);
        let [request] = asked.as_slice() else {
            panic!("expected one confirmation, got {asked:?}");
        };
        assert!(request.destructive);
        let shown = request.prompt();
        assert_eq!(shown.level, gpui::PromptLevel::Critical);
        assert_eq!(shown.detail, None);
        assert_eq!(
            shown.buttons,
            [
                gpui::PromptButton::ok("Delete"),
                gpui::PromptButton::cancel("Cancel")
            ]
        );
        assert_eq!(gpui::default_prompt_answer(shown.level, &shown.buttons), 1);
    }

    #[test]
    fn a_page_question_stays_a_warning_that_enter_confirms() {
        let app = confirming_app();
        let (title, message, confirm) = confirm_for_back(PageEngine::Webkit);
        let _reply = app.ask_confirm(Some(WindowId::new("w")), title, message.clone(), confirm);
        let asked = asked_confirmations(&app);
        let [request] = asked.as_slice() else {
            panic!("expected one confirmation, got {asked:?}");
        };
        assert!(!request.destructive);
        let shown = request.prompt();
        assert_eq!(shown.level, gpui::PromptLevel::Warning);
        assert_eq!(shown.detail, Some(message.as_str()));
        assert_eq!(
            shown.buttons,
            [
                gpui::PromptButton::ok("Go Back"),
                gpui::PromptButton::cancel("Stay on Page")
            ]
        );
        assert_eq!(gpui::default_prompt_answer(shown.level, &shown.buttons), 0);
    }

    #[test]
    fn copy_matches_the_old_app() {
        fn strs((a, b, c): &(String, String, String)) -> (&str, &str, &str) {
            (a.as_str(), b.as_str(), c.as_str())
        }
        assert_eq!(
            confirm_for_back(PageEngine::Webkit).1,
            "It opens in WebKit, so changes you made on this page may not be saved."
        );
        let msg = "Protected video won't play in Chromium\nnetflix.com plays in WebKit.";
        assert!(chromium_mode_toast("https://www.netflix.com").starts_with(msg));
        assert_eq!(
            strs(&confirm_for_switch(PageEngine::Webkit)),
            (
                "Open this page in WebKit?",
                "The page reloads in WebKit, so changes you made on it may not be saved.",
                "Open in WebKit"
            )
        );
        assert_eq!(
            confirm_for_mode(EngineMode::Automatic, 1).1,
            "A page with unsaved changes reloads, so the changes may be lost."
        );
        assert_eq!(
            strs(&confirm_for_mode(EngineMode::Chromium, 3)),
            (
                "Switch to Chromium?",
                "3 pages with unsaved changes reload, so the changes may be lost.",
                "Switch to Chromium"
            )
        );
        let widevine = r#"{"keySystem":"com.widevine.alpha","stage":"access"}"#;
        assert_eq!(
            key_system_of(widevine).as_deref(),
            Some("com.widevine.alpha")
        );
        assert_eq!(key_system_of("nope"), None);
    }
}

fn webkit_destination(listed: &ardia_state::tabs::Tab) -> &str {
    listed.live.navigation.as_deref().unwrap_or(&listed.url)
}

fn webkit_silenced(state: &BrowserState, listed: &ardia_state::tabs::Tab) -> bool {
    ardia_state::mute::silenced_at(state, listed, webkit_destination(listed))
}

fn webkit_mute_change(
    state: &BrowserState,
    listed: &ardia_state::tabs::Tab,
    applied: Option<bool>,
) -> Option<bool> {
    let wanted = ardia_state::mute::silenced(state, listed)
        || listed
            .live
            .navigation
            .as_deref()
            .is_some_and(|pending| ardia_state::mute::silenced_at(state, listed, pending));
    (applied != Some(wanted)).then_some(wanted)
}

pub(super) fn retain_open_webkit_tabs(book: &mut WebKitBook, state: &BrowserState) {
    let open = |tab: &TabId| state.tab(tab.as_str()).is_some();
    book.offers.retain(|tab, _| open(tab));
    book.switching.retain(open);
    book.moving.retain(open);
    book.kept_for_cli.retain(open);
    book.visits.retain(|tab, _| open(tab));
    book.documents.retain(|tab, _| open(tab));
    book.reported_urls.retain(|tab, _| open(tab));
    book.probing_video.retain(open);
    book.applied_muted.retain(|tab, _| open(tab));
    book.stores.retain(|tab, _| open(tab));
    book.finding.retain(|tab, _| open(tab));
    book.engine_back.retain(|tab, _| open(tab));
    book.real_can_go_back.retain(|tab, _| open(tab));
    book.webkit_sites.retain(|tab, _| open(tab));
    book.cooling.retain(open);
    book.pending_moves.retain(|tab, _| open(tab));
    book.last_moved.retain(|tab, _| open(tab));
}

#[cfg(test)]
#[path = "tabs_mute_tests.rs"]
mod mute_tests;
