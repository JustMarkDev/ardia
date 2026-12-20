use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use ardia_engine::{
    BrowserEngine, DownloadEvent, DownloadItem, EngineEvent, EngineProfileId, EngineTabId,
    EngineWindowId, EventSubscription, NewBrowserKind, PasswordPrompt, PasswordPromptAction,
    PromptKey, SecurityLevel, TabInfo,
};
use ardia_state::actions::{Action, NewTab, PageUpdate};
use ardia_state::downloads::{Download, DownloadState};
use ardia_state::new_tab_home::NewTabHome;
use ardia_state::tabs::{FindState, SecurityState};
use ardia_state::windows::{Popover, Toast, ToastKind, WindowKind};
use ardia_state::{BrowserStore, DownloadId, ProfileId, TabId, WindowId};
use ardia_theme::RgbaColor;
use parking_lot::Mutex;

use crate::coordinator::{AppCoordinator, Owner, ShellEffect};
use crate::favicons;
use crate::maps::ProfileOwner;
use crate::new_tab_pages::stale_home_placeholder;
use crate::tab_offers::is_chromium_new_tab_page;
use ardia_ui::UiHost;
use ardia_ui::host_data::HostTopics;

mod downloads;
mod new_tab_home;
mod recovery;

use downloads::download_failure_reason;

pub const SHUTDOWN_FLUSH: Duration = Duration::from_secs(2);
const VISIT_TITLE_COALESCE: Duration = Duration::from_secs(5);

type Ready = Arc<dyn Fn() + Send + Sync>;

pub struct EngineFeed {
    subscription: EventSubscription,
    ready: Mutex<Option<Ready>>,
    control: Arc<Mutex<crate::control_ops::offscreen::ControlIdle>>,
    pub(crate) clock: crate::clock::Clock,
}

impl EngineFeed {
    pub(crate) fn is_queued(&self, event: &EngineEvent) -> bool {
        self.subscription.is_queued(event)
    }

    pub(crate) fn quit_cancellations_in_flight(&self) -> Option<(u64, u64)> {
        self.subscription.quit_cancellations_in_flight()
    }
}

impl std::fmt::Debug for EngineFeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineFeed")
            .field("waiting", &self.subscription.pending())
            .finish()
    }
}

impl EngineFeed {
    pub fn attach(
        engine: &dyn BrowserEngine,
        store: Arc<BrowserStore>,
        shutting_down: Arc<AtomicBool>,
    ) -> Arc<Self> {
        let clock = crate::clock::Clock::default();
        let control = Arc::new(Mutex::new(
            crate::control_ops::offscreen::ControlIdle::with_clock(clock.clone()),
        ));
        let feed = Arc::new(Self {
            subscription: engine.subscribe(),
            ready: Mutex::new(None),
            control: control.clone(),
            clock,
        });
        feed.subscription.set_stamp(crate::counted::stamp);
        feed.subscription.set_tap(move |event| match event {
            EngineEvent::Service(service)
                if service.topic_kind() == ardia_engine::ServiceTopic::CliControl =>
            {
                control.lock().note(&service.payload);
            }
            EngineEvent::WillShutDown => {
                shutting_down.store(true, Ordering::Release);
                if !store.flush_before_quit(SHUTDOWN_FLUSH) {
                    log::warn!("the session didn't finish saving before the engine shut down");
                }
            }
            _ => {}
        });
        let weak: Weak<EngineFeed> = Arc::downgrade(&feed);
        feed.subscription.set_wake_hook(move || {
            if let Some(feed) = weak.upgrade() {
                feed.announce();
            }
        });
        feed
    }

    pub fn on_ready(&self, ready: impl Fn() + Send + Sync + 'static) {
        *self.ready.lock() = Some(Arc::new(ready));
        if self.subscription.pending() > 0 {
            self.announce();
        }
    }

    fn announce(&self) {
        let ready = self.ready.lock().clone();
        if let Some(ready) = ready {
            ready();
        }
    }

    pub fn take(&self) -> Vec<EngineEvent> {
        self.subscription.drain()
    }

    pub(crate) fn control_idle_for(&self) -> Option<Duration> {
        self.control.lock().idle_for()
    }

    pub(crate) fn control_idle_since(&self) -> Option<std::time::Instant> {
        self.control.lock().idle_since()
    }

    pub(crate) fn take_counted(&self) -> Vec<crate::counted::Counted<EngineEvent>> {
        self.subscription
            .drain_stamped()
            .into_iter()
            .map(|(event, stamp)| {
                crate::counted::Counted::under(crate::counted::token_of(stamp.as_deref()), event)
            })
            .collect()
    }

    pub fn is_idle(&self) -> bool {
        self.subscription.pending() == 0
    }
}

pub(crate) struct LinkSpace {
    pub(crate) profile: Option<ProfileId>,
    pub(crate) container: Option<ardia_state::ContainerId>,
}

#[derive(Clone)]
pub(crate) struct PendingLink {
    pub(crate) window: WindowId,
    pub(crate) opener: TabId,
    pub(crate) opener_engine: Option<EngineTabId>,
    pub(crate) profile: Option<ProfileId>,
    pub(crate) container: Option<ardia_state::ContainerId>,
    pub(crate) disposition: String,
    pub(crate) app_link: bool,
}

impl PendingLink {
    fn current_opener<'a>(
        &self,
        state: &'a ardia_state::BrowserState,
    ) -> Option<&'a ardia_state::tabs::Tab> {
        state
            .tab(self.opener.as_str())
            .map(AsRef::as_ref)
            .filter(|tab| {
                tab.window_id == self.window
                    && self
                        .profile
                        .as_ref()
                        .is_none_or(|profile| *profile == tab.profile_id)
            })
    }

    fn opener_is_showing(&self, state: &ardia_state::BrowserState) -> bool {
        self.current_opener(state).is_some_and(|tab| {
            state
                .window(self.window.as_str())
                .is_some_and(|window| window.profile_id == tab.profile_id)
        })
    }
}

const LINK_URL_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

pub(crate) fn is_blank_link(url: &str) -> bool {
    url.is_empty() || url == "about:blank"
}

fn is_extension_page(url: &str) -> bool {
    url.get(..19)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("chrome-extension://"))
}

fn extension_of(url: &str) -> Option<&str> {
    let rest = url.get(19..).filter(|_| is_extension_page(url))?;
    let id = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    (!id.is_empty()).then_some(id)
}

fn same_extension(a: &str, b: &str) -> bool {
    extension_of(a)
        .is_some_and(|id| extension_of(b).is_some_and(|other| id.eq_ignore_ascii_case(other)))
}

fn link_opening_gated(disposition: &str) -> bool {
    !matches!(
        disposition,
        "adopted" | "current_tab" | "current" | "peek" | "off_the_record" | "incognito"
    )
}

fn opened_behind(disposition: &str) -> bool {
    matches!(disposition, "background_tab" | "background")
}

pub(crate) fn behind_if_blocked<'a>(disposition: &'a str, url: &str) -> &'a str {
    if crate::content_blocker::opens_behind(disposition, url) {
        ardia_telemetry::counts::count("content_blocker_pages_behind");
        "background_tab"
    } else {
        disposition
    }
}

pub(crate) fn security_state(level: SecurityLevel) -> SecurityState {
    match level {
        SecurityLevel::Secure => SecurityState::Secure,
        SecurityLevel::Insecure | SecurityLevel::Mixed => SecurityState::Insecure,
        SecurityLevel::CertificateError => SecurityState::Dangerous,
        SecurityLevel::Local => SecurityState::Internal,
        SecurityLevel::None | SecurityLevel::Unknown => SecurityState::Unknown,
    }
}

pub fn state_download(profile: Option<String>, item: &DownloadItem) -> Download {
    let state = DownloadState::from_key(&item.state).unwrap_or_default();
    Download {
        id: DownloadId::new(item.id.as_str()),
        url: item.url.clone(),
        filename: item.filename.clone(),
        path: item.path.clone(),
        state,
        failure_reason: download_failure_reason(state, item.error.as_deref()),
        paused: item.paused,
        dangerous: item.dangerous.then_some(true),
        received: if item.received.is_finite() {
            item.received.max(0.0)
        } else {
            0.0
        },
        total: if item.total.is_finite() {
            item.total
        } else {
            -1.0
        },
        speed: if item.speed.is_finite() {
            item.speed.max(0.0)
        } else {
            0.0
        },
        mime_type: item.mime_type.clone(),
        profile,
        off_the_record: item.off_the_record.then_some(true),
        staging: None,
        start_time: (item.start_time.is_finite() && item.start_time > 0.0)
            .then_some(item.start_time),
        file: None,
        extra: Default::default(),
    }
}

fn merge_update(into: &mut PageUpdate, from: PageUpdate) {
    let PageUpdate {
        new_tab_home,
        url,
        title,
        favicon,
        favicon_navigation,
        loading,
        progress,
        can_go_back,
        can_go_forward,
        audible,
        discarded,
        theme_color,
        icon_theme,
        security,
        unread_count,
        blocked_requests,
        engine_tab_id,
        fullscreen,
        requested,
    } = from;
    if favicon.is_some() {
        into.favicon_navigation = favicon_navigation;
    }
    macro_rules! take {
        ($($field:ident),+) => {$(
            if $field.is_some() {
                into.$field = $field;
            }
        )+};
    }
    take!(
        new_tab_home,
        url,
        title,
        favicon,
        loading,
        progress,
        can_go_back,
        can_go_forward,
        audible,
        discarded,
        theme_color,
        icon_theme,
        security,
        unread_count,
        blocked_requests,
        engine_tab_id,
        fullscreen,
        requested
    );
}

#[derive(Default)]
struct PageBatch {
    buckets: Vec<(TabId, crate::counted::Token, PageUpdate)>,
}

impl PageBatch {
    fn add(&mut self, tab: TabId, update: PageUpdate, home_history: bool) {
        let token = crate::counted::token();
        let latest = self
            .buckets
            .iter_mut()
            .rev()
            .find(|(listed, _, _)| *listed == tab);
        if let Some((_, latest_token, known)) = latest
            && *latest_token == token
            && (!home_history
                || (known.can_go_back == update.can_go_back
                    && known.can_go_forward == update.can_go_forward))
        {
            merge_update(known, update);
            return;
        }
        self.buckets.push((tab, token, update));
    }

    fn waiting_url(&self, tab: &TabId) -> Option<&str> {
        self.buckets
            .iter()
            .rev()
            .filter(|(listed, _, _)| listed == tab)
            .find_map(|(_, _, update)| update.url.as_deref())
    }

    fn waiting_title(&self, tab: &TabId) -> Option<&str> {
        self.buckets
            .iter()
            .rev()
            .filter(|(listed, _, _)| listed == tab)
            .find_map(|(_, _, update)| update.title.as_deref())
    }

    fn waiting_favicon(&self, tab: &TabId) -> Option<&str> {
        self.buckets
            .iter()
            .rev()
            .filter(|(listed, _, _)| listed == tab)
            .find_map(|(_, _, update)| update.favicon.as_ref().and_then(|icon| icon.as_deref()))
    }
}

type MediaReportFrames = HashMap<EngineTabId, HashSet<String>>;

fn release_superseded(
    pages: &mut HashMap<TabId, crate::coordinator::RecordedVisit>,
    gone: &crate::coordinator::RecordedVisit,
) {
    if gone.superseded {
        return;
    }
    if let Some(newest) = pages
        .values_mut()
        .filter(|recorded| recorded.page == gone.page)
        .max_by_key(|recorded| recorded.recorded_seq)
    {
        newest.superseded = false;
    }
}

fn drop_retired_media_reports(events: &mut Vec<crate::counted::Counted<EngineEvent>>) {
    let mut retired = HashSet::new();
    events.reverse();
    events.retain(|event| match event.get() {
        EngineEvent::DiscardedChanged { tab, .. } => {
            retired.insert(*tab);
            true
        }
        EngineEvent::PageMessage { tab, message } if message.kind == "nowPlaying" => {
            !retired.contains(tab)
        }
        EngineEvent::AudioChanged { tab, .. }
        | EngineEvent::PipChanged { tab, .. }
        | EngineEvent::MediaAccessChanged { tab, .. } => !retired.contains(tab),
        _ => true,
    });
    events.reverse();
}

pub const PASSWORD_PROMPTS_LEFT_TO_OTHER_MANAGERS: &str = "password_prompts_left_to_other_managers";

impl AppCoordinator {
    pub(crate) fn leave_password_prompt_to_other_manager(
        &self,
        tab: &TabId,
        engine_tab: EngineTabId,
        prompt: &PasswordPrompt,
    ) -> bool {
        if !prompt.asks_to_save() || self.ardia_offers_password_saving(tab) {
            return false;
        }
        if let Some(engine) = self.engine()
            && let Err(problem) = engine.resolve_shown_password_prompt(
                engine_tab,
                prompt,
                PasswordPromptAction::Dismiss,
                None,
                None,
            )
        {
            log::info!(
                "{tab}'s save password prompt wasn't dismissed for another manager: {problem}"
            );
        }
        ardia_telemetry::counts::count(PASSWORD_PROMPTS_LEFT_TO_OTHER_MANAGERS);
        true
    }

    pub(crate) fn quit_cancel_in_flight(&self) -> bool {
        self.events_ahead
            .lock()
            .iter()
            .any(|event| matches!(event, EngineEvent::QuitCancelled))
            || self
                .feed
                .quit_cancellations_in_flight()
                .is_some_and(|(_, queued)| queued > 0)
    }

    pub(crate) fn event_in_flight(&self, event: &EngineEvent) -> bool {
        self.events_ahead.lock().contains(event) || self.feed.is_queued(event)
    }

    pub(crate) fn apply_counted_events(
        &self,
        mut events: Vec<crate::counted::Counted<EngineEvent>>,
    ) {
        let media_recovery = if let Some(overflow) = events
            .first()
            .filter(|event| matches!(event.get(), EngineEvent::EventsDropped { resync: true, .. }))
        {
            let _counting = overflow.enter();
            drop_retired_media_reports(&mut events);
            let mut media_report_frames = MediaReportFrames::new();
            for event in &events {
                if let EngineEvent::PageMessage { tab, message } = event.get()
                    && message.kind == "nowPlaying"
                    && !message.main_frame
                    && !message.frame_id.is_empty()
                {
                    media_report_frames
                        .entry(*tab)
                        .or_default()
                        .insert(message.frame_id.clone());
                }
            }
            Some(crate::counted::Counted::new(media_report_frames))
        } else {
            None
        };
        let outer = {
            let mut ahead = self.events_ahead.lock();
            let outer = ahead.clone();
            let mut layered: std::collections::VecDeque<EngineEvent> = events
                .iter()
                .map(crate::counted::Counted::get)
                .filter(|event| touches_the_ledger(event))
                .cloned()
                .collect();
            layered.extend(outer.iter().cloned());
            *ahead = layered;
            outer
        };
        let _restore = RestoreAhead {
            app: self,
            outer: Some(outer),
        };
        self.begin_engine_events();
        let mut batch = PageBatch::default();
        let mut commits = Vec::new();
        for counted in events {
            let _counting = counted.enter();
            let event = counted.into_inner();
            if touches_the_ledger(&event) {
                let mut ahead = self.events_ahead.lock();
                if ahead.front() == Some(&event) {
                    ahead.pop_front();
                }
            }
            self.note_reader_event(&event);
            self.note_page_overlay(&event);
            self.note_media_event(&event);
            self.note_share_event(&event);
            self.note_translate_event(&event);
            self.note_blocker_event(&event);
            self.shelve_blocked_link_peek(&event);
            self.note_engine_event(&event);
            self.note_telemetry_event(&event);
            self.note_pip_event(&event);
            self.note_reopened_page(&event);
            self.note_control_event_after_pages(&event, &mut commits);
            self.settle_pending_link(&event);
            self.note_typed_redirect_event(&event);
            self.note_resize_ack_event(&event);
            crate::pointer_hold::forget_ended(&event);
            if self.swallowed_by_internal_page(&event) {
                continue;
            }
            if self.settled_on_engine_new_tab(&event, &mut batch) {
                continue;
            }
            if let Some((tab, update)) = self.page_update_for(&event, &batch) {
                let home_history = (update.can_go_back.is_some()
                    || update.can_go_forward.is_some())
                    && self.store.read(|state| {
                        state
                            .tab(tab.as_str())
                            .is_some_and(|t| t.live.new_tab_home.is_some())
                    });
                batch.add(tab, update, home_history);
                continue;
            }
            self.flush_pages(&mut batch);
            self.report_commits(&mut commits);
            self.apply_event(event);
        }
        self.flush_pages(&mut batch);
        self.report_commits(&mut commits);
        if let Some(recovery) = media_recovery {
            recovery.run(|frames| self.refresh_resynced_media(&frames));
        }
    }

    fn flush_pages(&self, batch: &mut PageBatch) {
        for (tab, token, mut update) in batch.buckets.drain(..) {
            ardia_telemetry::counts::counting_under(token, || {
                self.adjust_page_update(&tab, &mut update);
                self.reconcile_home_page_update(&tab, &mut update);
                let was_opening = self.store.read(|state| {
                    state
                        .tab(tab.as_str())
                        .is_some_and(|t| t.live.new_tab_home == Some(NewTabHome::Opening))
                });
                self.dispatch_quietly(Action::UpdatePage {
                    tab: tab.clone(),
                    update,
                });
                if was_opening
                    && let Some(engine_tab) = self.engine_tab(&tab)
                    && let Some(info) = self
                        .engine()
                        .and_then(|engine| engine.tab_info(engine_tab).ok())
                {
                    self.note_committed_home_document(
                        &tab,
                        engine_tab,
                        info.committed_document_count,
                    );
                }
            });
        }
    }

    pub(crate) fn state_tab(&self, tab: EngineTabId) -> Option<TabId> {
        self.bridge.lock().tabs.by_right(&tab).cloned()
    }

    pub(crate) fn note_page_press(&self, payload: &serde_json::Value) {
        let Some(tab) = payload
            .get("tab")
            .and_then(serde_json::Value::as_u64)
            .and_then(EngineTabId::from_raw)
            .and_then(|tab| self.state_tab(tab))
        else {
            return;
        };
        let Some(window) = self
            .store
            .snapshot()
            .tab(tab.as_str())
            .map(|tab| tab.window_id.clone())
        else {
            return;
        };
        self.person_pressed_page(&tab);
        self.page_pressed_in(window);
    }

    pub(crate) fn ask_to_refocus_page(&self, tab: &TabId) {
        let state = self.store.snapshot();
        let Some(window) = state
            .tab(tab.as_str())
            .map(|listed| listed.window_id.clone())
        else {
            return;
        };
        if state
            .window(window.as_str())
            .is_none_or(|listed| listed.kind == WindowKind::LittleArdia)
        {
            return;
        }
        {
            let mut bridge = self.bridge.lock();
            if !bridge
                .shown
                .get(&window)
                .is_some_and(|shown| shown.contains(tab))
            {
                return;
            }
            let asked = bridge.pages_to_refocus.entry(window).or_default();
            if asked.contains(tab) {
                return;
            }
            asked.push(tab.clone());
        }
        self.signal.emit(ardia_ui::host_data::HostTopics::PAGE);
    }

    pub(crate) fn page_pressed_in(&self, window: WindowId) {
        self.bridge.lock().page_presses.insert(window);
        self.signal.emit(HostTopics::PAGE_PRESSED);
    }

    pub(crate) fn state_window(&self, window: EngineWindowId) -> Option<WindowId> {
        self.bridge.lock().windows.by_right(&window).cloned()
    }

    fn page_update_for(
        &self,
        event: &EngineEvent,
        batch: &PageBatch,
    ) -> Option<(TabId, PageUpdate)> {
        let update = match event {
            EngineEvent::TitleChanged { title, .. } => {
                let listed = self.store.snapshot();
                let placeholder = self
                    .state_tab(event.tab()?)
                    .and_then(|tab| listed.tab(tab.as_str()))
                    .is_some_and(|tab| ardia_state::tabs::is_placeholder_title(title, &tab.url));
                if placeholder {
                    return None;
                }
                PageUpdate {
                    title: Some(title.clone()),
                    ..PageUpdate::default()
                }
            }
            EngineEvent::ShownTitleChanged { title, url, .. } => {
                if ardia_state::tabs::is_blank_address(url) {
                    return None;
                }
                let listed = self.store.snapshot();
                let same = self
                    .state_tab(event.tab()?)
                    .and_then(|tab| listed.tab(tab.as_str()).map(|t| t.title == *title))
                    .unwrap_or(true);
                if same {
                    return None;
                }
                PageUpdate {
                    title: Some(title.clone()),
                    ..PageUpdate::default()
                }
            }
            EngineEvent::UrlChanged { tab, url } if !self.keeps_pin_address(*tab, url) => {
                PageUpdate {
                    url: Some(url.clone()),
                    ..PageUpdate::default()
                }
            }
            EngineEvent::LoadingChanged { loading, .. } => PageUpdate {
                loading: Some(*loading),
                ..PageUpdate::default()
            },
            EngineEvent::ProgressChanged { progress, .. } => PageUpdate {
                progress: Some(*progress as f32),
                ..PageUpdate::default()
            },
            EngineEvent::NavigationStateChanged {
                can_go_back,
                can_go_forward,
                ..
            } => PageUpdate {
                can_go_back: Some(*can_go_back),
                can_go_forward: Some(*can_go_forward),
                ..PageUpdate::default()
            },
            EngineEvent::ThemeColorChanged { color, .. } => PageUpdate {
                theme_color: Some(color.as_deref().and_then(RgbaColor::parse)),
                ..PageUpdate::default()
            },
            EngineEvent::RequestsBlocked { count, .. } => PageUpdate {
                blocked_requests: Some((*count).max(0) as u32),
                ..PageUpdate::default()
            },
            EngineEvent::RendererGone { .. } => PageUpdate {
                loading: Some(false),
                fullscreen: Some(false),
                ..PageUpdate::default()
            },
            _ => return None,
        };
        let tab = self.state_tab(event.tab()?)?;
        if matches!(event, EngineEvent::ThemeColorChanged { .. }) {
            if self.page_script_tints(&tab, batch) {
                return None;
            }
            self.bridge.lock().take_theme_stale(&tab);
        }
        let blank = matches!(event,
            EngineEvent::UrlChanged { url, .. } | EngineEvent::TitleChanged { title: url, .. }
                if url == "about:blank");
        if blank
            && self
                .store
                .snapshot()
                .tab(tab.as_str())
                .is_some_and(|listed| listed.url.is_empty())
        {
            return None;
        }
        let mut update = update;
        if let Some(update) = self.kept_behind_new_tab(&tab, event, update.clone()) {
            return update;
        }
        if let EngineEvent::UrlChanged { url, .. } = event {
            self.forget_icon_left_behind(&tab, url, &mut update);
            let moved = self
                .bridge
                .lock()
                .recorded_visit_pages
                .get(&tab)
                .is_some_and(|recorded| recorded.url != *url);
            if moved {
                self.clear_recorded_visit(&tab);
            }
        }
        if matches!(event, EngineEvent::LoadingChanged { loading: false, .. }) {
            self.flush_deferred_visit(&tab, None);
            self.recheck_missing_page_icon(&tab, batch.waiting_url(&tab));
            if Self::USES_PAGE_SCRIPT_TINT && self.bridge.lock().take_theme_stale(&tab) {
                update.theme_color = Some(None);
            }
        }
        if let EngineEvent::TitleChanged { title, .. } = event {
            let waiting = batch.waiting_url(&tab);
            let waiting_icon = batch.waiting_favicon(&tab);
            self.record_visit(&tab, title, waiting, waiting_icon);
            let unchanged = waiting.is_none()
                && batch.waiting_title(&tab).is_none()
                && update.url.is_none()
                && update.favicon.is_none()
                && update.theme_color.is_none()
                && self
                    .store
                    .snapshot()
                    .tab(tab.as_str())
                    .is_some_and(|listed| listed.title == *title);
            if unchanged {
                return None;
            }
        }
        Some((tab, update))
    }

    pub(crate) fn clear_recorded_visit(&self, tab: &TabId) {
        let deferred = {
            let mut bridge = self.bridge.lock();
            let removed = bridge.recorded_visit_pages.remove(tab);
            if let Some(gone) = &removed {
                release_superseded(&mut bridge.recorded_visit_pages, gone);
            }
            removed.and_then(|recorded| recorded.deferred)
        };
        if let Some(update) = deferred {
            self.dispatch_deferred_visit(update);
        }
    }

    pub(crate) fn flush_all_deferred_visits(&self) {
        let updates: Vec<crate::coordinator::DeferredVisitUpdate> = {
            let mut bridge = self.bridge.lock();
            bridge
                .recorded_visit_pages
                .values_mut()
                .filter_map(|recorded| {
                    recorded.timer_gen = None;
                    recorded.deferred.take()
                })
                .collect()
        };
        for update in updates {
            self.dispatch_deferred_visit(update);
        }
    }

    pub(crate) fn flush_deferred_visit(&self, tab: &TabId, expected_gen: Option<u64>) {
        let deferred = {
            let mut bridge = self.bridge.lock();
            bridge
                .recorded_visit_pages
                .get_mut(tab)
                .and_then(|recorded| {
                    if expected_gen.is_some_and(|expected| recorded.timer_gen != Some(expected)) {
                        return None;
                    }
                    recorded.timer_gen = None;
                    let pending = recorded.deferred.take();
                    if pending.is_some() {
                        recorded.last_meta_at = Some(Instant::now());
                    }
                    pending
                })
        };
        if let Some(update) = deferred {
            self.dispatch_deferred_visit(update);
        }
    }

    pub(crate) fn record_visit(
        &self,
        tab: &TabId,
        title: &str,
        waiting_url: Option<&str>,
        waiting_icon: Option<&str>,
    ) {
        let state = self.store.snapshot();
        let Some(tab) = state.tab(tab.as_str()) else {
            return;
        };
        let url = waiting_url.unwrap_or(&tab.url);
        let web = url.starts_with("https://") || url.starts_with("http://");
        if !web || tab.is_incognito() || title.is_empty() {
            return;
        }
        let page = format!(
            "{}\n{}",
            state.engine_profile(&tab.profile_id),
            ardia_state::omnibox::suggest::page_key(url)
        );
        enum VisitDecision {
            Record {
                favicon: Option<String>,
                previous: Option<crate::coordinator::DeferredVisitUpdate>,
            },
            UpdateNow(crate::coordinator::DeferredVisitUpdate),
            ArmTimer(u64),
            Noop,
        }
        let decision = {
            let mut bridge = self.bridge.lock();
            let own_icon = bridge
                .tab_icons
                .get(&tab.id)
                .and_then(|icon| icon.page.as_deref())
                .is_some_and(|shown| shown == url);
            let favicon = waiting_icon
                .map(str::to_owned)
                .or_else(|| tab.favicon.clone())
                .filter(|_| own_icon);
            let next_gen = bridge.next_visit_timer_gen.wrapping_add(1);
            let decision = if let Some(recorded) = bridge
                .recorded_visit_pages
                .get_mut(&tab.id)
                .filter(|recorded| recorded.url == url)
            {
                let title_changed = recorded.title != title;
                let icon_changed = favicon.is_some() && recorded.favicon != favicon;
                if !title_changed && !icon_changed {
                    VisitDecision::Noop
                } else {
                    recorded.title = title.to_owned();
                    if favicon.is_some() {
                        recorded.favicon = favicon;
                    }
                    let update = crate::coordinator::DeferredVisitUpdate {
                        profile: tab.profile_id.clone(),
                        url: url.to_owned(),
                        title: title.to_owned(),
                        favicon: recorded.favicon.clone(),
                    };
                    let now = Instant::now();
                    let ready = recorded
                        .last_meta_at
                        .is_none_or(|at| now.saturating_duration_since(at) >= VISIT_TITLE_COALESCE);
                    if recorded.superseded {
                        VisitDecision::Noop
                    } else if ready {
                        recorded.last_meta_at = Some(now);
                        recorded.deferred = None;
                        recorded.timer_gen = None;
                        VisitDecision::UpdateNow(update)
                    } else {
                        recorded.deferred = Some(update);
                        if recorded.timer_gen.is_some() {
                            VisitDecision::Noop
                        } else {
                            recorded.timer_gen = Some(next_gen);
                            VisitDecision::ArmTimer(next_gen)
                        }
                    }
                }
            } else {
                let recorded_page = page.clone();
                bridge.next_visit_seq = bridge.next_visit_seq.wrapping_add(1);
                let recorded_seq = bridge.next_visit_seq;
                for (other, recorded) in bridge.recorded_visit_pages.iter_mut() {
                    if *other != tab.id && recorded.page == page {
                        recorded.superseded = true;
                        recorded.deferred = None;
                    }
                }
                let replaced = bridge.recorded_visit_pages.insert(
                    tab.id.clone(),
                    crate::coordinator::RecordedVisit {
                        url: url.to_owned(),
                        page,
                        title: title.to_owned(),
                        favicon: favicon.clone(),
                        superseded: false,
                        recorded_seq,
                        last_meta_at: None,
                        deferred: None,
                        timer_gen: None,
                    },
                );
                if let Some(gone) = replaced.as_ref().filter(|gone| gone.page != recorded_page) {
                    release_superseded(&mut bridge.recorded_visit_pages, gone);
                }
                let previous = replaced.and_then(|old| old.deferred);
                VisitDecision::Record { favicon, previous }
            };
            if matches!(decision, VisitDecision::ArmTimer(_)) {
                bridge.next_visit_timer_gen = next_gen;
            }
            decision
        };
        match decision {
            VisitDecision::Record { favicon, previous } => {
                if let Some(previous) = previous {
                    self.dispatch_deferred_visit(previous);
                }
                self.dispatch_quietly(Action::RecordVisit {
                    profile: tab.profile_id.clone(),
                    url: url.to_owned(),
                    title: title.to_owned(),
                    favicon,
                });
            }
            VisitDecision::UpdateNow(update) => self.dispatch_deferred_visit(update),
            VisitDecision::ArmTimer(timer_gen) => {
                let tab_id = tab.id.clone();
                let armed = self.later_under(
                    "ardia-visit-title",
                    crate::counted::token(),
                    VISIT_TITLE_COALESCE,
                    move |me| me.flush_deferred_visit(&tab_id, Some(timer_gen)),
                );
                if !armed {
                    self.flush_deferred_visit(&tab.id, Some(timer_gen));
                }
            }
            VisitDecision::Noop => {}
        }
    }

    fn dispatch_deferred_visit(&self, update: crate::coordinator::DeferredVisitUpdate) {
        self.dispatch_quietly(Action::UpdateVisit {
            profile: update.profile,
            url: update.url,
            title: update.title,
            favicon: update.favicon,
        });
    }

    fn apply_event(&self, event: EngineEvent) {
        match event {
            EngineEvent::Started => self.on_started(),
            EngineEvent::WillShutDown if !self.engine_still_shutting_down() => {
                log::info!("a shutdown the engine has since cancelled changes nothing");
            }
            EngineEvent::WillShutDown => self.engine_will_shut_down(),
            EngineEvent::QuitCancelled => self.quit_cancelled_by_engine(),
            EngineEvent::EventsDropped { count, resync } => {
                self.recover_dropped_events(count, resync);
            }
            EngineEvent::WindowCreatedByEngine {
                window,
                profile,
                kind,
            } => self.adopt_engine_window(window, profile, kind),
            EngineEvent::TabInserted {
                window,
                tab,
                opener,
                disposition,
            } => {
                self.note_page_of_waiting_window(window, tab);
                self.finish_adopting_offer(tab, true);
                self.on_tab_inserted(window, tab, opener, &disposition)
            }
            EngineEvent::TabRemoved { window, tab } => {
                self.finish_adopting_offer(tab, false);
                self.hidden_tab_removed(window, tab);
                let reparented_from_home = {
                    let mut bridge = self.bridge.lock();
                    let from_home = bridge
                        .tabs
                        .by_right(&tab)
                        .and_then(|state_tab| bridge.tab_home(state_tab))
                        .and_then(|home| bridge.windows.by_left(home))
                        .is_some_and(|home_window| *home_window == window);
                    from_home && bridge.reparenting_tabs.remove(&tab)
                };
                if reparented_from_home {
                    self.on_tab_will_close(tab);
                }
            }
            EngineEvent::RendererGone { .. } => {}
            EngineEvent::TabActivated { window, tab } => self.on_tab_activated(window, tab),
            EngineEvent::ActivationRequested {
                tab: engine_tab,
                reason,
                ..
            } => {
                {
                    let mut bridge = self.bridge.lock();
                    if bridge.leave_states.get(&engine_tab)
                        == Some(&crate::coordinator::LeaveState::Asking)
                    {
                        bridge
                            .leave_states
                            .insert(engine_tab, crate::coordinator::LeaveState::Prompting);
                    }
                }
                if let Some(tab) = self.state_tab(engine_tab) {
                    let window = self.window_of(&tab);
                    let switches = window.as_ref().is_some_and(|window| {
                        self.store.read(|state| {
                            state
                                .active_tab(window.as_str())
                                .is_none_or(|active| active.id != tab)
                        })
                    });
                    if reason == "page" && switches {
                        ardia_telemetry::counts::count("engine_page_activations");
                    }
                    self.dispatch_quietly(Action::ActivateTab { tab });
                    if let Some(window) = window {
                        if !self.store.read(|state| focused_already(state, &window)) {
                            self.dispatch_quietly(Action::FocusWindow {
                                window: window.clone(),
                            });
                        }
                        self.effect(ShellEffect::FocusWindow { window });
                    }
                }
            }
            EngineEvent::TabWillClose { tab } => {
                self.finish_adopting_offer(tab, false);
                self.hidden_tab_will_close(tab);
                self.on_tab_will_close(tab);
            }
            EngineEvent::FaviconChanged { tab, url } => self.on_favicon(tab, url),
            EngineEvent::AudioChanged {
                tab,
                audible,
                muted,
            } => self.on_audio(tab, audible, muted),
            EngineEvent::SecurityChanged { tab } => self.on_security(tab),
            EngineEvent::ZoomChanged { tab, zoom } => {
                self.note_engine_zoom(tab, zoom, crate::engine_zoom::ZoomReport::Event);
            }
            EngineEvent::FindMatches { tab, matches } => {
                if let Some(tab) = self.state_tab(tab) {
                    let state = self.store.snapshot();
                    if let Some(find) = state
                        .tab(tab.as_str())
                        .map(|t| t.live.find.clone())
                        .filter(|find| find.open)
                    {
                        self.dispatch_quietly(Action::SetFind {
                            tab,
                            find: FindState {
                                count: Some(matches.count.max(0) as u32),
                                active: matches.active.max(0) as u32,
                                ..find
                            },
                        });
                    }
                }
            }
            EngineEvent::DevToolsChanged { tab, open, .. } => {
                if let Some(state_tab) = self.state_tab(tab) {
                    let window = self.window_of(&state_tab);
                    self.devtools_changed(&state_tab, open);
                    self.forget_devtools_view(tab);
                    if let Some(window) = window {
                        self.touch(window);
                    }
                    self.signal.emit(ardia_ui::host_data::HostTopics::PAGE);
                }
            }
            EngineEvent::FullscreenChanged {
                window,
                tab,
                fullscreen,
            } => {
                if let Some(tab) = self.state_tab(tab) {
                    self.dispatch_quietly(Action::UpdatePage {
                        tab,
                        update: PageUpdate {
                            fullscreen: Some(fullscreen),
                            ..PageUpdate::default()
                        },
                    });
                }
                if let Some(engine) = self.engine() {
                    self.apply_auto_pip_for(&self.store().snapshot(), &engine);
                }
                if let Some(window) = self.state_window(window) {
                    self.touch(window);
                }
            }
            EngineEvent::PasswordPrompt {
                tab: engine_tab,
                prompt,
                ..
            } => {
                if let Some(tab) = self.state_tab(engine_tab) {
                    let changed =
                        if self.leave_password_prompt_to_other_manager(&tab, engine_tab, &prompt) {
                            self.bridge.lock().prompts.clear_password(&tab)
                        } else {
                            self.bridge.lock().prompts.password(&tab, &prompt)
                        };
                    if changed {
                        self.publish_prompts(&tab);
                    }
                }
            }
            EngineEvent::AutofillPrompt { tab, prompt, .. } => {
                if let Some(tab) = self.state_tab(tab) {
                    let changed = self.bridge.lock().prompts.autofill(&tab, &prompt);
                    if changed {
                        self.publish_prompts(&tab);
                    }
                }
            }
            EngineEvent::PermissionRequested { ref request, .. }
                if self.permission_already_asked(&request.id) =>
            {
                ardia_telemetry::counts::count("permission_asks_repeated");
            }
            EngineEvent::PermissionRequested { ref request, .. }
                if self.turned_down_unasked(request) => {}
            EngineEvent::PermissionRequested { tab, ref request } => {
                match tab.and_then(|engine_tab| Some((engine_tab, self.state_tab(engine_tab)?))) {
                    Some((asking_page, tab)) => {
                        let request = request.clone();
                        let shown_tab = tab.clone();
                        self.decide_permission_then(
                            &tab,
                            &request.id.clone(),
                            &request.origin.clone(),
                            &request.permissions.clone(),
                            move |me, verdict| {
                                if me.engine_tab(&shown_tab) != Some(asking_page) {
                                    ardia_telemetry::counts::count(
                                        "permission_asks_outlived_their_page",
                                    );
                                    return;
                                }
                                if verdict == crate::control_decide::PermissionVerdict::Deny {
                                    ardia_telemetry::counts::count("cli_decide_permissions_denied");
                                    me.send(ardia_ui::HostCommand::ResolvePermission {
                                        request: request.id,
                                        result: ardia_engine::PermissionResult::Deny,
                                        remember: false,
                                    });
                                    return;
                                }
                                let changed =
                                    me.bridge.lock().prompts.permission(&shown_tab, &request);
                                if changed {
                                    me.publish_prompts(&shown_tab);
                                }
                            },
                        );
                    }
                    None => self.bridge.lock().prompts.hold(event.clone()),
                }
            }
            EngineEvent::PermissionDismissed { request_id } => {
                crate::control_decide::forget_permission(&request_id);
                let tab = {
                    let mut bridge = self.bridge.lock();
                    bridge
                        .prompts
                        .release(&PromptKey::Permission(request_id.clone()));
                    bridge.prompts.settle_request(&request_id)
                };
                if let Some(tab) = tab {
                    self.publish_prompts(&tab);
                }
            }
            EngineEvent::ExternalAppRequest { tab, request } => {
                self.apply_app_link_ask(tab, request, "external_app_prompts");
            }
            EngineEvent::DeviceChooser { tab, ref chooser } => {
                let open = chooser.open;
                self.hold_or_release(event.clone(), open);
                self.set_tab_popover(
                    tab,
                    open.then(|| Popover::Custom(format!("deviceChooser:{}", chooser.id))),
                    |popover| matches!(popover, Popover::Custom(name) if name.starts_with("deviceChooser:")),
                );
            }
            EngineEvent::CastDialog { tab, ref dialog } => {
                self.update_cast_dialog(tab, dialog, event.clone());
                self.signal.emit(ardia_ui::host_data::HostTopics::CAST);
            }
            EngineEvent::CastRoutes { routes, .. } => {
                self.bridge.lock().cast_routes = routes;
                self.signal.emit(ardia_ui::host_data::HostTopics::CAST);
            }
            EngineEvent::MediaAccessChanged { tab, access } => {
                if let Some(tab) = self.engine_media_tab(tab) {
                    let mut bridge = self.bridge.lock();
                    let any = access.camera || access.microphone || access.screen;
                    let access = any.then_some(access);
                    let changed =
                        std::mem::replace(&mut bridge.runtime_mut(&tab).media_access, access)
                            != access;
                    if changed {
                        self.note_capture_activity(&bridge, any);
                    }
                    drop(bridge);
                    if changed {
                        self.signal.emit(ardia_ui::host_data::HostTopics::PAGE);
                    }
                }
            }
            EngineEvent::ExtensionInstallPrompt {
                profile,
                tab,
                ref prompt,
            } => {
                if let Some(source) = tab
                    && self
                        .state_tab(source)
                        .and_then(|t| self.window_of(&t))
                        .is_none()
                {
                    if let Some(engine) = self.engine()
                        && let Err(problem) =
                            engine.resolve_extension_install(&prompt.request_id, false)
                    {
                        log::debug!(
                            "the late extension install prompt was already gone: {problem}"
                        );
                    }
                    return;
                }
                ardia_telemetry::counts::count("extension_install_prompts");
                self.note_password_app_prompt(profile, tab, prompt);
                let _ = self.install_icon(&prompt.request_id, &prompt.icon);
                self.bridge.lock().prompts.hold(event);
                self.signal.emit(HostTopics::EXTENSIONS);
            }
            EngineEvent::ExtensionInstallDismissed { request_id } => {
                let key = PromptKey::ExtensionInstall(request_id);
                if self.bridge.lock().prompts.release(&key).is_some() {
                    self.signal.emit(HostTopics::EXTENSIONS);
                }
            }
            EngineEvent::ExtensionInstallFailed { message, .. } => {
                self.notify(ToastKind::Error, message);
            }
            EngineEvent::ExtensionFilesDropped { tab, paths } => {
                self.install_crx_dropped_on_page(tab, &paths);
            }
            EngineEvent::ConfirmCloseWithDownloads {
                window,
                count,
                request,
            } => self.confirm_close_with_downloads(window, count, request, event),
            EngineEvent::WindowClosed { window } => {
                self.hidden_window_closed(window);
                self.on_window_closed(window);
            }
            EngineEvent::WindowCloseCancelled { window } => self.on_close_cancelled(window),
            EngineEvent::WindowCanTakeTabs { .. } => self.mark_dirty(),
            EngineEvent::ShowRequested { window, active } => {
                let Some(window) = self.state_window(window) else {
                    return;
                };
                let awaited = self.bridge.lock().engine_made_unshown.remove(&window);
                if !awaited {
                    ardia_telemetry::counts::count("show_requests_kept_focus");
                } else if active {
                    self.effect(ShellEffect::FocusWindow { window });
                }
            }
            EngineEvent::PopupBlocked { tab, popup } => {
                if let Some(tab) = self.state_tab(tab) {
                    let window = self.window_of(&tab);
                    let origin = popup.origin.clone();
                    let first = {
                        let mut bridge = self.bridge.lock();
                        let first = !bridge.prompts.has_blocked_popups(&tab);
                        bridge.prompts.block_popup(&tab, popup);
                        first
                    };
                    if let Some(window) = window {
                        self.touch(window);
                    }
                    self.popup_was_blocked(&tab, &origin, first);
                }
            }
            EngineEvent::DiscardedChanged {
                tab,
                discarded,
                ref reason,
            } => {
                if let Some(tab) = self.state_tab(tab) {
                    if !discarded {
                        self.resume_media_after_discard(&tab);
                        return;
                    }
                    let pinned = self
                        .store()
                        .snapshot()
                        .tab(tab.as_str())
                        .is_some_and(|listed| listed.is_pinned());
                    if pinned && reason.as_deref() == Some("proactive") {
                        ardia_telemetry::counts::count("pinned_tabs_slept_by_memory_saver");
                    }
                    self.mark_slept(&tab);
                }
            }
            EngineEvent::AppUrlRequested {
                tab: engine_tab,
                url,
                user_gesture,
            } => {
                let app_page = ardia_ui::pages::is_internal(&url);
                match (app_page, self.state_tab(engine_tab)) {
                    (true, Some(tab)) => {
                        if let Err(problem) =
                            self.dispatch_action(Action::Navigate { tab, input: url })
                        {
                            log::debug!("an internal page didn't open: {problem}");
                        }
                    }
                    (_, tab) => {
                        let profile = tab.as_ref().and_then(|id| {
                            self.store
                                .snapshot()
                                .tab(id.as_str())
                                .map(|t| t.profile_id.clone())
                        });
                        let trusted_source = tab.as_ref().is_some_and(|id| {
                            self.internal_page_of(id).is_none()
                                && self
                                    .engine_page(id)
                                    .is_some_and(|page| trusted_webui_source(&page.url))
                        });
                        if !self.open_app_url(&url, profile)
                            && user_gesture
                            && trusted_source
                            && let Some(tab) = tab
                            && allowlisted_engine_app_url(&url)
                            && let Err(problem) =
                                self.dispatch_action(Action::Navigate { tab, input: url })
                        {
                            log::debug!("an engine app page didn't open: {problem}");
                        }
                    }
                }
            }
            EngineEvent::Download(DownloadEvent::Changed { profile, item }) => {
                self.engine_download_changed(profile, *item);
            }
            EngineEvent::Download(DownloadEvent::Removed { id, .. }) => {
                self.engine_download_removed(id);
            }
            EngineEvent::OpenUrls {
                urls,
                sender,
                mut activation,
            } => {
                if let Some(sender) = sender {
                    crate::link_sources::remember(
                        &urls,
                        &ardia_state::air_traffic::LinkSource {
                            bundle_id: sender.bundle_id,
                            app_name: sender.app_name,
                        },
                    );
                }
                let len = urls.len();
                let id = self.new_link_batch();
                let front_incognito = crate::links::front_incognito(&self.store.snapshot());
                for (index, url) in urls.iter().enumerate() {
                    self.open_url_seen(
                        url,
                        crate::links::Batch { index, len, id },
                        front_incognito.clone(),
                        activation.take_for_link(),
                    );
                }
            }
            EngineEvent::ContinuedActivity { url } => {
                ardia_telemetry::counts::count("handoffs_continued");
                self.open_url_at(&url, crate::links::Batch::SINGLE);
            }
            EngineEvent::DockReopen => self.effect(ShellEffect::DockReopened),
            EngineEvent::WindowRequested {
                private,
                urls,
                activation,
            } => self.open_relaunch_window(private, &urls, activation),
            EngineEvent::MenuCommand { command, arg } if command == "terminateRequested" => {
                self.terminate_requested(arg.as_deref());
            }
            EngineEvent::MenuCommand { command, arg } if command == "terminateUnanswered" => {
                self.engine_quit_unanswered(arg.as_deref());
                ardia_telemetry::counts::count("system_quits_unanswered");
            }
            EngineEvent::MenuCommand { command, .. } if command == "closedForeignWindow" => {
                ardia_telemetry::counts::count("menu_close_closed_key_window");
            }
            EngineEvent::MenuCommand { command, arg } => {
                self.focus_platform_window();
                if let Err(problem) = self.run_menu_command(&command, arg.as_deref()) {
                    log::warn!("menu command {command} didn't run: {problem}");
                }
            }
            EngineEvent::Unresponsive { tab } => {
                log::info!("{tab} stopped responding");
            }
            EngineEvent::TabOffered { offer } => self.take_tab_offer(offer),
            EngineEvent::PageMessage { tab, message } => {
                if self.peek_page_message(tab, &message) {
                } else if message.kind == "newTabLink" {
                    self.note_link_click_message(tab, &message);
                } else if message.kind == "appLinkTab" {
                    self.note_app_link_message(tab, &message);
                } else if matches!(message.kind.as_str(), "notification" | "notificationClose") {
                    self.chromium_page_notification(tab, &message);
                } else if message.kind == "linkFocus" {
                    if let Some(tab) = self.state_tab(tab) {
                        let mut bridge = self.bridge.lock();
                        let frame = &mut bridge.runtime_mut(&tab).engine.focused_link_frame;
                        if message.json == "true" {
                            *frame = Some(message.frame_id);
                        } else if frame.as_ref() == Some(&message.frame_id) {
                            *frame = None;
                        }
                    }
                } else if message.kind == "hello" && message.main_frame {
                    if let Some(tab) = self.state_tab(tab) {
                        self.bridge
                            .lock()
                            .runtime_mut(&tab)
                            .engine
                            .focused_link_frame = None;
                    }
                    self.tell_page_scroll_direction(tab);
                } else if message.kind == crate::page_scroll_direction::ASK && message.main_frame {
                    self.answer_page_scroll_direction(tab);
                } else if message.kind == "scroll" && message.main_frame {
                    self.note_page_scroll(tab, &message.json);
                } else if message.kind == "theme" && message.main_frame {
                    self.note_page_theme(tab, &message.json);
                } else if message.kind == "selection" && message.main_frame {
                    if let Some(tab) = self.state_tab(tab) {
                        self.note_page_selection(&tab, &message.json);
                    }
                } else if message.kind == "commandWheel" && message.main_frame {
                    if let (Some(tab), Some(data)) = (self.state_tab(tab), message.data()) {
                        self.command_wheel_from_page(tab, &data);
                    }
                } else {
                    log::trace!("{tab} sent {}", message.kind);
                }
            }
            EngineEvent::Service(service) => match service.topic_kind() {
                _ if service.topic == "siteSettings.changed" => self.invalidate_autoplay(),
                _ if service.is_tab_strip() => self.chromium_strip_changed(service),
                ardia_engine::ServiceTopic::ExtensionsChanged => {
                    self.password_app_extension_changed(&service);
                    self.extensions_changed(service.profile.as_deref());
                }
                ardia_engine::ServiceTopic::ExtensionInstalled => {
                    self.extension_installed(&service);
                }
                ardia_engine::ServiceTopic::ExtensionInstallInvalidated => {
                    self.extension_install_invalidated(&service);
                }
                ardia_engine::ServiceTopic::ExtensionsAction => {
                    if self.extension_action_needs_list(&service) {
                        self.extensions_changed(service.profile.as_deref());
                        self.mark_dirty();
                    } else {
                        self.extension_actions_changed();
                    }
                }
                ardia_engine::ServiceTopic::ExtensionGrants => {
                    self.extension_grants_changed(&service.payload)
                }
                ardia_engine::ServiceTopic::HistoryChanged => self.engine_history_changed(&service),
                ardia_engine::ServiceTopic::BookmarksChanged => {
                    self.refresh_engine_bookmarks(Some(&service))
                }
                ardia_engine::ServiceTopic::CliControl => self.control_server_changed(&service),
                ardia_engine::ServiceTopic::CliDevTools => {
                    let for_a_plugin = self
                        .plugins_v3()
                        .is_some_and(|plugins| plugins.route_cdp(&service.payload));
                    if !for_a_plugin {
                        crate::control_ops::devtools::route(&service.payload);
                    }
                }
                ardia_engine::ServiceTopic::EngineCounts => {
                    crate::telemetry_events::note_engine_counts(&service.payload)
                }
                ardia_engine::ServiceTopic::PagePressed => self.note_page_press(&service.payload),
                _ if service.topic == crate::peek_links::ENGINE_LINK_TOPIC => {
                    self.engine_link_opened(&service.payload)
                }
                _ => log::debug!("engine service event {}", service.topic),
            },
            EngineEvent::ExtensionActionPopup { tab, popup } => {
                let extension = popup
                    .get("extensionId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                if let Some(tab) = tab.and_then(|tab| self.state_tab(tab))
                    && let Some(window) = self.window_of(&tab)
                    && !extension.is_empty()
                {
                    self.close_popup(&window);
                    self.open_extension_popup(&window, &tab, &extension);
                }
            }
            EngineEvent::NotificationRefused { tab, frame_id, id } => {
                self.refused_page_notification(tab, frame_id, id);
            }
            EngineEvent::ContextMenuCommand {
                tab,
                item,
                text,
                modifiers,
            } => {
                self.context_menu_command(tab, &item, &text, &modifiers);
            }
            EngineEvent::ShareFromContextMenu { tab, share } => {
                self.share_from_context_menu(tab, &share);
            }
            EngineEvent::PreferredSizeChanged {
                tab,
                size,
                content_scale,
            } => {
                self.popup_resized(tab, size.width, size.height, content_scale);
            }
            EngineEvent::ResizeAcked { tab, latency_ms } => {
                self.note_resize_ack(tab, latency_ms);
            }
            EngineEvent::ExtensionSidePanel { tab, panel } => {
                self.side_panel_requested(tab, &panel);
            }
            EngineEvent::ExtensionActionShortcut { tab, shortcut } => {
                let extension = shortcut
                    .get("extensionId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if let Some(tab) = tab.and_then(|tab| self.state_tab(tab))
                    && !extension.is_empty()
                {
                    self.extension_shortcut(&tab, extension);
                }
            }
            EngineEvent::TitleChanged { .. }
            | EngineEvent::ShownTitleChanged { .. }
            | EngineEvent::UrlChanged { .. }
            | EngineEvent::LoadingChanged { .. }
            | EngineEvent::ProgressChanged { .. }
            | EngineEvent::NavigationStateChanged { .. }
            | EngineEvent::ThemeColorChanged { .. }
            | EngineEvent::RequestsBlocked { .. }
            | EngineEvent::LoadFailed { .. }
            | EngineEvent::StatusText { .. }
            | EngineEvent::FocusGained { .. }
            | EngineEvent::PipChanged { .. }
            | EngineEvent::PipActivity { .. }
            | EngineEvent::AutofillSuggestionsShown { .. }
            | EngineEvent::ContextMenuShown { .. }
            | EngineEvent::Responsive { .. } => {}
            EngineEvent::NavigationBecameDownload { tab, .. } => {
                self.close_little_page_that_became_download(tab);
            }
            EngineEvent::DocumentCommitted { tab: page } => {
                self.page_committed_in_waiting_window(page);
                self.note_document_committed_for_file_arms();
                let tab = self.state_tab(page);
                self.drop_app_link_asks_of_left_document(tab.as_ref(), Some(page));
                if let Some(tab) = tab {
                    self.bridge
                        .lock()
                        .note_first_page(&tab, crate::coordinator::FirstPage::Committed);
                    self.clear_recorded_visit(&tab);
                    self.mark_page_theme_stale(&tab);
                    self.capture_document_committed(&tab);
                    self.ask_to_refocus_page(&tab);
                }
            }
            EngineEvent::PageScroll { .. } | EngineEvent::PageOverscroll { .. } => {
                self.note_page_scroll_ack(&event);
            }
        }
    }

    fn hold_or_release(&self, event: EngineEvent, open: bool) {
        let key = match &event {
            EngineEvent::DeviceChooser { chooser, .. } => PromptKey::DeviceChooser(chooser.id),
            EngineEvent::CastDialog { dialog, .. } => PromptKey::CastDialog(dialog.id),
            _ => return,
        };
        let mut bridge = self.bridge.lock();
        if open {
            bridge.prompts.hold(event);
        } else {
            bridge.prompts.release(&key);
        }
    }

    fn set_tab_popover(
        &self,
        tab: Option<EngineTabId>,
        popover: Option<Popover>,
        ours: impl Fn(&Popover) -> bool,
    ) {
        let Some(window) = tab
            .and_then(|tab| self.state_tab(tab))
            .and_then(|tab| self.window_of(&tab))
        else {
            return;
        };
        let state = self.store.snapshot();
        let current = state
            .window(window.as_str())
            .and_then(|w| w.chrome.popover.clone());
        let keep = popover.is_none() && current.as_ref().is_some_and(|known| !ours(known));
        if !keep && current != popover {
            self.dispatch_quietly(Action::SetPopover { window, popover });
        }
    }

    fn apply_app_link_ask(
        &self,
        page: EngineTabId,
        request: serde_json::Value,
        counter: &'static str,
    ) {
        let id = request.get("id").and_then(serde_json::Value::as_str);
        if request.get("askedInPopupWindow") == Some(&serde_json::Value::Bool(true)) {
            ardia_telemetry::counts::count("external_app_prompts_in_popup_windows");
            if let Some(id) = id {
                let key = PromptKey::ExternalApp(id.to_owned());
                self.bridge.lock().prompts.release(&key);
                if let Some(engine) = self.engine() {
                    engine.events().settle_prompt(&key);
                }
            }
            return;
        }
        if crate::site::external_app_ask(&request).is_none() {
            ardia_telemetry::counts::count("external_app_requests_without_app");
            if let Some(id) = id
                && let Some(engine) = self.engine()
                && let Err(problem) = engine.resolve_external_app(id, false, false)
            {
                log::warn!("couldn't turn down {id}: {problem}");
            }
            return;
        }
        if id.is_some_and(|id| self.bridge.lock().prompts.request(id).is_some()) {
            return;
        }
        ardia_telemetry::counts::count(counter);
        if let Some(tab) = self.state_tab(page) {
            let changed = self.bridge.lock().prompts.external_app(&tab, &request);
            if changed {
                self.publish_prompts(&tab);
            }
        } else {
            self.bridge
                .lock()
                .prompts
                .hold(EngineEvent::ExternalAppRequest { tab: page, request });
        }
    }

    pub(crate) fn replay_asks_held_for(&self, engine_tab: EngineTabId) {
        let engine = self.engine();
        let held = self
            .bridge
            .lock()
            .prompts
            .take_unbound_asks(engine_tab, |key| {
                engine
                    .as_ref()
                    .is_none_or(|engine| engine.events().has_open_prompt(key))
            });
        for event in held {
            event.run(|event| match event {
                EngineEvent::ExternalAppRequest { tab, request } => {
                    self.apply_app_link_ask(tab, request, "external_app_prompts_after_listing");
                }
                event => self.apply_event(event),
            });
        }
    }

    pub(crate) fn publish_prompts(&self, tab: &TabId) {
        let (prompts, entries) = {
            let bridge = self.bridge.lock();
            (
                bridge.prompts.site_prompts(tab),
                bridge.prompts.entries(tab).to_vec(),
            )
        };
        if self.store.snapshot().tab(tab.as_str()).is_some() {
            self.dispatch_quietly(Action::SetPrompts {
                tab: tab.clone(),
                prompts,
            });
            crate::control_events::note_prompts(&self.store.snapshot(), tab, &entries);
        }
    }

    pub(crate) fn window_of(&self, tab: &TabId) -> Option<WindowId> {
        self.store
            .snapshot()
            .tab(tab.as_str())
            .map(|tab| tab.window_id.clone())
    }

    fn on_started(&self) {
        if self.started.swap(true, Ordering::AcqRel) {
            return;
        }
        self.boot_session();
    }

    fn space_sharing_engine_profile(
        &self,
        owner: ProfileId,
        engine_profile: Option<EngineProfileId>,
        opener: Option<&TabId>,
        window: &WindowId,
    ) -> ProfileId {
        let state = self.store.snapshot();
        let candidates = opener
            .and_then(|tab| state.tab(tab.as_str()))
            .map(|tab| tab.profile_id.clone())
            .into_iter()
            .chain(state.window(window.as_str()).map(|w| w.profile_id.clone()));
        let owner_folder = state
            .profiles
            .contains_key(&owner)
            .then(|| crate::reconcile::canonical_profile_folder(&state, &owner));
        let bridge = self.bridge.lock();
        let shares = |profile: &ProfileId| {
            *profile == owner
                || engine_profile.is_some_and(|id| bridge.profiles.engine_of(profile) == Some(id))
                || owner_folder.as_deref().is_some_and(|folder| {
                    !profile.is_incognito()
                        && state.profiles.contains_key(profile)
                        && crate::reconcile::canonical_profile_folder(&state, profile) == folder
                })
        };
        let chosen = candidates.into_iter().find(|profile| shares(profile));
        drop(bridge);
        match chosen {
            Some(chosen) => {
                if chosen != owner {
                    ardia_telemetry::counts::count("page_tabs_kept_in_their_space");
                }
                chosen
            }
            None => owner,
        }
    }

    fn open_window_for(
        &self,
        kind: WindowKind,
        known: Option<&Owner>,
        engine_profile: Option<EngineProfileId>,
    ) -> Option<(WindowId, Option<TabId>)> {
        let profile = known.map(|known| match &known.owner {
            ProfileOwner::Regular(owner) => {
                let state = self.store.snapshot();
                let focused = state
                    .focus_order
                    .first()
                    .and_then(|window| state.window(window.as_str()))
                    .map(|window| window.profile_id.clone());
                let owner_folder = state
                    .profiles
                    .contains_key(owner)
                    .then(|| crate::reconcile::canonical_profile_folder(&state, owner));
                let bridge = self.bridge.lock();
                let front = focused
                    .into_iter()
                    .chain(std::iter::once(state.last_active_profile()))
                    .find(|profile| {
                        profile == owner
                            || (engine_profile.is_some()
                                && bridge.profiles.engine_of(profile) == engine_profile)
                            || owner_folder.as_deref().is_some_and(|folder| {
                                !profile.is_incognito()
                                    && state.profiles.contains_key(profile)
                                    && crate::reconcile::canonical_profile_folder(&state, profile)
                                        == folder
                            })
                    });
                drop(bridge);
                match front {
                    Some(front) if front != *owner => {
                        ardia_telemetry::counts::count("page_windows_kept_in_their_space");
                        front
                    }
                    _ => owner.clone(),
                }
            }
            private @ ProfileOwner::Private(_) => private.original().clone(),
        });
        let outcome = match self.store.dispatch(Action::OpenWindow {
            kind,
            profile,
            url: None,
            frame: None,
        }) {
            Ok(outcome) => outcome,
            Err(problem) => {
                log::warn!("couldn't give the engine's page a window: {problem}");
                return None;
            }
        };
        let window = outcome.window?;
        let window_profile = self
            .store
            .snapshot()
            .window(window.as_str())
            .map(|w| w.profile_id.clone());
        let mut bridge = self.bridge.lock();
        if let Some(tab) = outcome.tab.clone() {
            bridge.placeholders.insert(window.clone(), tab);
        }
        if let (Some(engine_profile), Some(window_profile)) = (engine_profile, window_profile)
            && window_profile.is_incognito()
        {
            if known.is_some_and(|known| known.certain) {
                bridge.profiles.insert(window_profile, engine_profile);
            } else {
                bridge.profiles.alias(window_profile, engine_profile);
            }
        }
        Some((window, outcome.tab))
    }

    fn adopt_engine_window(
        &self,
        window: EngineWindowId,
        profile: Option<EngineProfileId>,
        kind: NewBrowserKind,
    ) {
        if self.state_window(window).is_some() {
            return;
        }
        let known = profile.and_then(|profile| self.profile_owner(profile));
        let kind = match (&known, kind) {
            (Some(known), _) if known.owner.is_private() => WindowKind::Incognito,
            (_, NewBrowserKind::Popup) => WindowKind::LittleArdia,
            _ => WindowKind::Main,
        };
        let Some((state_window, _)) = self.open_window_for(kind, known.as_ref(), profile) else {
            return;
        };
        {
            let mut bridge = self.bridge.lock();
            bridge.windows.insert(state_window.clone(), window);
            bridge.engine_made_unshown.insert(state_window.clone());
            bridge.engine_made.insert(state_window.clone());
            if kind == WindowKind::LittleArdia {
                bridge.engine_popups.insert(state_window.clone());
            }
        }
        self.wait_for_first_page(&state_window, kind, window);
        self.open_gpui_window(&state_window, kind, window);
        if let Some(native) = self.hosted_native_window(window) {
            crate::window_frames::watch(
                native.handle(),
                state_window,
                kind,
                None,
                self.frame_sink(),
            );
        }
    }

    fn shelter_private_tab(&self, tab: EngineTabId, known: &Owner, info: &TabInfo) {
        let Some((window, Some(placeholder))) =
            self.open_window_for(WindowKind::Incognito, Some(known), info.profile)
        else {
            log::warn!("{tab} is private but has no private window, so it closes");
            self.bridge.lock().closing_tabs.insert(tab);
            if let Some(engine) = self.engine() {
                let _ = engine.close_now(tab);
            }
            return;
        };
        log::info!("{tab} is private, so it moves to its own private window");
        self.bridge.lock().strays.insert(window, tab);
        if !info.url.is_empty() {
            self.dispatch_quietly(Action::UpdatePage {
                tab: placeholder,
                update: PageUpdate {
                    url: Some(info.url.clone()),
                    title: (!info.title.is_empty()).then(|| info.title.clone()),
                    ..PageUpdate::default()
                },
            });
        }
        self.mark_dirty();
    }

    pub(crate) fn note_shown_tab_closing(&self, tab: EngineTabId) {
        let now = self.clock_now();
        let mut bridge = self.bridge.lock();
        let windows: Vec<WindowId> = bridge
            .engine_active
            .iter()
            .filter(|(_, active)| **active == tab)
            .map(|(window, _)| window.clone())
            .collect();
        for window in windows {
            bridge.strip_follow.shown_tab_closing(&window, now);
        }
    }

    fn on_tab_activated(&self, engine_window: EngineWindowId, tab: EngineTabId) {
        let Some(window) = self.state_window(engine_window) else {
            return;
        };
        let now = self.clock_now();
        let state = self.store.snapshot();
        let chosen = self.state_tab(tab);
        let in_hidden_profile_strip = chosen.as_ref().is_some_and(|chosen| {
            state.window(window.as_str()).is_some_and(|w| {
                state.tab(chosen.as_str()).is_some_and(|t| {
                    crate::reconcile::canonical_profile_folder(&state, &t.profile_id)
                        != crate::reconcile::canonical_profile_folder(&state, &w.profile_id)
                })
            })
        });
        if in_hidden_profile_strip {
            let mut bridge = self.bridge.lock();
            let _ = bridge.strip_follow.take_inserted(tab, now);
            let _ = bridge.strip_follow.is_echo(&window, tab, now);
            return;
        }
        let (chosen, left_closed, trigger) = {
            let mut bridge = self.bridge.lock();
            let previous = bridge.engine_active.insert(window.clone(), tab);
            if previous != Some(tab) {
                self.require_reconcile();
            }
            let inserted = bridge.strip_follow.take_inserted(tab, now);
            if bridge.strip_follow.is_echo(&window, tab, now) || previous == Some(tab) {
                return;
            }
            let Some(previous) = previous else {
                return;
            };
            let left_closed = bridge.strip_follow.awaiting_echo(&window, now)
                || bridge.strip_follow.closing_shown(&window, now)
                || bridge.deferred_activate.contains_key(&window)
                || bridge.closing_tabs.contains(&previous)
                || bridge.tabs.by_right(&previous).is_none();
            let trigger = if inserted {
                crate::strip_follow::Trigger::Insert
            } else {
                crate::strip_follow::Trigger::Activate
            };
            (bridge.tabs.by_right(&tab).cloned(), left_closed, trigger)
        };
        let shown = state.active_tab(window.as_str()).map(|t| t.id.clone());
        let follows = chosen.as_ref().filter(|chosen| {
            !left_closed
                && shown.as_ref() != Some(*chosen)
                && state.window(window.as_str()).is_some_and(|w| {
                    state.tab(chosen.as_str()).is_some_and(|t| {
                        t.window_id == w.id && t.profile_id == w.profile_id && !t.live.peek
                    })
                })
        });
        let Some(chosen) = follows.cloned() else {
            if left_closed || chosen.is_none() {
                self.touch(window);
                self.mark_dirty();
            }
            return;
        };
        if let Some(from) = shown {
            let (judged, keep_click) = {
                let mut bridge = self.bridge.lock();
                let open = bridge.media.pip_kinds.contains_key(&chosen);
                let judged =
                    bridge
                        .strip_follow
                        .judge(&window, &from, &chosen, now, trigger, |_| open);
                let keep_click = !open
                    && bridge
                        .strip_follow
                        .undoes_click(&window, &from, &chosen, now);
                (judged, keep_click)
            };
            if let Some(bounce) = judged {
                bounce.count();
                let judged = bounce.judged;
                log::warn!(
                    "Chromium's tab strip selected {} right after a switch ({judged:?})",
                    if matches!(judged, crate::strip_follow::Judged::Elsewhere) {
                        "another tab"
                    } else {
                        "the tab the user had just left"
                    }
                );
            }
            if keep_click
                && !state
                    .split_of(from.as_str())
                    .is_some_and(|split| split.contains(chosen.as_str()))
            {
                self.touch(window);
                self.mark_dirty();
                return;
            }
        }
        self.dispatch_quietly(Action::ActivateTab { tab: chosen });
        self.mark_dirty();
    }

    fn on_tab_inserted(
        &self,
        window: EngineWindowId,
        tab: EngineTabId,
        opener: Option<EngineTabId>,
        disposition: &str,
    ) {
        if disposition == crate::screen_share::ENGINE_OPENED_POPUP {
            return;
        }
        self.hidden_tab_inserted(window, tab);
        let now = self.clock_now();
        self.bridge.lock().strip_follow.inserted(tab, now);
        if self.is_popup_tab(tab) {
            return;
        }
        if self.bridge.lock().pending_links.contains_key(&tab) {
            return;
        }
        let Some(state_window) = self.state_window(window) else {
            log::debug!("{tab} arrived in {window}, which has no Ardia window");
            return;
        };
        if let Some(known) = self.state_tab(tab) {
            let state = self.store.snapshot();
            let needs_slot = {
                let mut bridge = self.bridge.lock();
                if let Some(listed) = state.tab(known.as_str()) {
                    let current_profile = bridge.profiles.engine_of(&listed.profile_id);
                    let tab_profile = bridge.tab_profile(&known);
                    let is_shown = state
                        .window(listed.window_id.as_str())
                        .is_some_and(|w| crate::reconcile::shown_tabs(&state, w).contains(&known));
                    if is_shown && current_profile.is_some() && current_profile == tab_profile {
                        bridge.stale_profile_recoveries.remove(&listed.profile_id);
                    }
                }
                let wanted_slot = bridge
                    .page_slots
                    .get(&state_window)
                    .is_some_and(|slots| slots.iter().any(|(listed, _)| listed == &known));
                let visible_slot = bridge
                    .placed_slots
                    .get(&state_window)
                    .and_then(|slots| slots.get(&tab))
                    .is_some_and(crate::reconcile::SlotPlacement::is_visible);
                wanted_slot && !visible_slot
            };
            self.note_inserted_group_tab(&known, tab);
            self.flush_deferred_reload(&known, tab, false);
            self.resume_extension_action(&state_window, &known);
            let moved = state
                .tab(known.as_str())
                .is_some_and(|t| t.window_id != state_window);
            self.bridge
                .lock()
                .set_tab_home(known.clone(), state_window.clone());
            if moved {
                self.end_upload_arms_for_moved_tab(&known, &state_window);
            }
            if moved && disposition != "adopted" {
                let index = state
                    .window(state_window.as_str())
                    .map_or(0, |w| w.tab_ids.len());
                self.dispatch_quietly(Action::MoveTab {
                    tab: known,
                    window: state_window,
                    index,
                });
            } else if needs_slot {
                self.mark_dirty();
            }
            return;
        }
        let engine = match self.engine() {
            Some(engine) => engine,
            None => return,
        };
        let info = engine.tab_info(tab).unwrap_or_default();
        let known = info.profile.and_then(|profile| self.profile_owner(profile));
        let (window_private, window_engine_profile) = {
            let state = self.store.snapshot();
            let listed = state.window(state_window.as_str());
            (
                listed.is_some_and(|w| w.kind == WindowKind::Incognito),
                listed.and_then(|w| self.bridge.lock().profiles.engine_of(&w.profile_id)),
            )
        };
        let elsewhere = window_engine_profile.is_some_and(|mapped| Some(mapped) != info.profile);
        if let Some(known) = known.as_ref().filter(|known| known.owner.is_private())
            && (!window_private || elsewhere)
        {
            self.shelter_private_tab(tab, known, &info);
            return;
        }
        if disposition == "popup" && self.opens_popup_window(window, tab, opener) {
            return;
        }
        let disposition = if opener.is_some() {
            behind_if_blocked(disposition, &info.url)
        } else {
            disposition
        };
        let owner = known.map(|known| known.owner);
        let placeholder = self.bridge.lock().placeholders.remove(&state_window);
        let state_tab = match placeholder {
            Some(placeholder) if self.store.snapshot().tab(placeholder.as_str()).is_some() => {
                let opener = opener.and_then(|opener| self.state_tab(opener));
                self.give_opener_container(&placeholder, opener.as_ref());
                placeholder
            }
            _ => {
                let opener_engine = opener;
                let opener = opener.and_then(|opener| self.state_tab(opener));
                let container = opener.as_ref().and_then(|opener| {
                    self.store
                        .snapshot()
                        .tab(opener.as_str())
                        .and_then(|listed| listed.container_id.clone())
                });
                if let Some(engine) = opener_engine.filter(|_| {
                    opener.is_some() && crate::link_clicks::waits_for_click(disposition)
                }) {
                    self.note_link_tab_opening(tab, engine);
                }
                let profile = match owner {
                    Some(ProfileOwner::Regular(profile)) => {
                        Some(self.space_sharing_engine_profile(
                            profile,
                            info.profile,
                            opener.as_ref(),
                            &state_window,
                        ))
                    }
                    _ => None,
                };
                if let Some(opener) = opener.clone().filter(|_| link_opening_gated(disposition)) {
                    let app_link = crate::app_link_tabs::opens_in_another_app(&info.url);
                    let pending = PendingLink {
                        window: state_window.clone(),
                        opener,
                        opener_engine,
                        profile: profile.clone(),
                        container: container.clone(),
                        disposition: disposition.to_owned(),
                        app_link,
                    };
                    if crate::control_decide::is_gated_url(&info.url) {
                        return self.gate_link_tab_after_click(tab, pending, info, false);
                    }
                    if is_blank_link(&info.url) || app_link {
                        if let Some(engine) = opener_engine
                            .filter(|_| crate::link_clicks::waits_for_click(disposition))
                        {
                            self.note_blank_link_tab(engine, tab);
                        }
                        self.bridge
                            .lock()
                            .pending_links
                            .insert(tab, crate::counted::Counted::new(pending));
                        self.settle_pending_link_by_deadline(tab);
                        return;
                    }
                }
                let route = || {
                    self.route_page_link(
                        tab,
                        &state_window,
                        opener.as_ref().map(|id| (id, container.as_ref())),
                        disposition,
                        &info.url,
                        None,
                    )
                };
                let routed = if self.opens_in_place(
                    tab,
                    &state_window,
                    opener.as_ref(),
                    disposition,
                    &info.url,
                ) {
                    crate::control_decide::passing_gate(route)
                } else {
                    route()
                };
                if routed {
                    return;
                }
                let by_page = opener.is_some() && !is_chromium_new_tab_page(&info.url);
                match self.list_engine_tab(
                    &state_window,
                    LinkSpace { profile, container },
                    opener,
                    disposition,
                    None,
                    by_page,
                ) {
                    Some(created) => created,
                    None => {
                        log::warn!("{tab} couldn't be listed in {state_window}");
                        return;
                    }
                }
            }
        };
        let profile = info.profile;
        self.bind_listed_tab(&state_tab, tab, &state_window, info);
        self.warm_spare_renderer_after_insert(profile);
    }

    fn opens_popup_window(
        &self,
        window: EngineWindowId,
        tab: EngineTabId,
        opener: Option<EngineTabId>,
    ) -> bool {
        if self.popups_open_as_tabs() {
            ardia_telemetry::counts::count("popups_opened_as_tabs");
            return false;
        }
        let Some(engine) = self.engine() else {
            return false;
        };
        let action = ardia_engine::TabAction::OpenPopupWindow {
            home: window,
            opener,
        };
        match engine.tab_action(tab, action) {
            Ok(true) => {
                ardia_telemetry::counts::count("popup_windows_opened");
                self.note_share_popup(tab, window, opener);
                true
            }
            Ok(false) => {
                ardia_telemetry::counts::count("popup_windows_listed_as_tabs");
                false
            }
            Err(problem) => {
                log::debug!(
                    "{tab} couldn't open as a popup window, so it opens as a tab: {problem}"
                );
                ardia_telemetry::counts::count("popup_windows_listed_as_tabs");
                false
            }
        }
    }

    fn routes_link_in_place(&self, tab: EngineTabId, pending: &PendingLink, url: &str) -> bool {
        pending.opener_is_showing(&self.store.snapshot())
            && self.opens_in_place(
                tab,
                &pending.window,
                Some(&pending.opener),
                &pending.disposition,
                url,
            )
    }

    fn opens_in_place(
        &self,
        tab: EngineTabId,
        window: &WindowId,
        opener: Option<&TabId>,
        disposition: &str,
        url: &str,
    ) -> bool {
        let keys = crate::new_tab_links::click_keys(
            &crate::peek_links::last_mouse_up(),
            self.clock_now(),
            crate::peek_links::peek_test_hooks(),
        )
        .filter(|_| self.opened_by_click(tab, disposition));
        crate::new_tab_links::route(
            &self.store.snapshot(),
            window,
            opener,
            url,
            disposition,
            keys,
        ) == crate::new_tab_links::LinkRoute::InPlace
    }

    fn gate_link_tab(&self, tab: EngineTabId, pending: PendingLink, info: TabInfo) {
        if !crate::control_decide::is_gated_url(&info.url) {
            return self.list_link_tab(tab, pending, info, None);
        }
        if self.routes_link_in_place(tab, &pending, &info.url) {
            ardia_telemetry::counts::count("link_tabs_in_place_ungated");
            return crate::control_decide::passing_gate(|| {
                self.list_link_tab(tab, pending, info, None)
            });
        }
        let page_profile = pending.profile.clone().or_else(|| {
            self.store
                .snapshot()
                .tab(pending.opener.as_str())
                .map(|t| t.profile_id.clone())
        });
        let ask = crate::control_decide::OpeningAsk {
            url: info.url.clone(),
            via: "link",
            window: Some(pending.window.clone()),
            tab: Some(pending.opener.clone()),
            profile: page_profile,
        };
        let consent = crate::counted::token();
        self.decide_opening_then(ask, move |me, verdict| {
            ardia_telemetry::counts::counting_under(consent, || {
                me.list_link_tab(tab, pending, info, verdict)
            });
        });
    }

    fn settle_pending_link(&self, event: &EngineEvent) {
        let (tab, url) = match event {
            EngineEvent::UrlChanged { tab, url } if !is_blank_link(url) => {
                (*tab, Some(url.clone()))
            }
            EngineEvent::DocumentCommitted { tab } => (*tab, None),
            EngineEvent::TabRemoved { tab, window }
                if self.left_for_its_pending_home(*tab, *window) =>
            {
                return;
            }
            EngineEvent::TabWillClose { tab } | EngineEvent::TabRemoved { tab, .. } => {
                self.bridge.lock().pending_links.remove(tab);
                self.forget_link_notes(*tab);
                self.forget_stray_rewrite(*tab);
                self.forget_unbound_commits(*tab);
                return;
            }
            EngineEvent::ExternalAppRequest { tab, .. } => {
                self.list_pending_link(*tab, "link_tabs_listed_for_app_asks");
                return;
            }
            _ => return,
        };
        if !self.bridge.lock().pending_links.contains_key(&tab) {
            return;
        }
        let Some(mut info) = self.engine().and_then(|engine| engine.tab_info(tab).ok()) else {
            self.bridge.lock().pending_links.remove(&tab);
            return;
        };
        if let Some(url) = url {
            info.url = url;
        }
        if is_blank_link(&info.url) {
            ardia_telemetry::counts::count("link_tabs_blank_commits_waited");
            return;
        }
        if self.hold_app_link_tab(tab, &info.url) {
            return;
        }
        let Some(pending) = self.bridge.lock().pending_links.remove(&tab) else {
            return;
        };
        pending.run(|pending| self.gate_link_tab_after_click(tab, pending, info, true));
    }

    fn gate_link_tab_after_click(
        &self,
        tab: EngineTabId,
        pending: PendingLink,
        info: TabInfo,
        hidden: bool,
    ) {
        let opener = pending.opener_engine.filter(|_| {
            (crate::link_clicks::waits_for_click(&pending.disposition)
                || self.plain_window_click_may_open_app(&pending))
                && !self.link_click_decided(tab)
        });
        match opener {
            Some(opener) => {
                let first = info.url.clone();
                self.match_link_click(tab, opener, first, hidden, 0, move |me| {
                    if me.link_tab_waiting(tab) {
                        let info = me.refreshed_link_info(tab, info);
                        me.gate_link_tab(tab, pending, info);
                    }
                });
            }
            None => self.gate_link_tab(tab, pending, info),
        }
    }

    fn refreshed_link_info(&self, tab: EngineTabId, first: TabInfo) -> TabInfo {
        match self.engine().and_then(|engine| engine.tab_info(tab).ok()) {
            Some(fresh) if !is_blank_link(&fresh.url) => fresh,
            _ => first,
        }
    }

    pub(crate) fn link_tab_waiting(&self, tab: EngineTabId) -> bool {
        let closing = self.bridge.lock().closing_tabs.contains(&tab);
        let open = !closing
            && self.state_tab(tab).is_none()
            && self
                .engine()
                .is_some_and(|engine| engine.tab_info(tab).is_ok());
        if !open {
            self.bridge.lock().link_clicks.remove(&tab);
        }
        open
    }

    pub(crate) fn rehome_waiting_links(
        &self,
        closing: &WindowId,
        state: &ardia_state::BrowserState,
        engine: &Arc<dyn ardia_engine::BrowserEngine>,
    ) {
        let waiting: Vec<(EngineTabId, WindowId)> = {
            let bridge = self.bridge.lock();
            bridge
                .pending_links
                .iter()
                .filter(|(_, pending)| pending.get().window == *closing)
                .filter_map(|(tab, pending)| {
                    let home = state.tab(pending.get().opener.as_str())?.window_id.clone();
                    (home != *closing).then_some((*tab, home))
                })
                .collect()
        };
        for (tab, home) in waiting {
            let Some(engine_home) = self.bridge.lock().windows.by_left(&home).copied() else {
                continue;
            };
            match engine.adopt_tab(engine_home, tab) {
                Ok(ardia_engine::Adoption::Adopted) => {
                    if let Some(pending) = self.bridge.lock().pending_links.get_mut(&tab) {
                        pending.get_mut().window = home;
                    }
                    ardia_telemetry::counts::count("link_tabs_kept_from_closed_window");
                }
                Ok(refused) => {
                    log::debug!("{tab} couldn't follow its opener to {home}: {refused:?}");
                }
                Err(problem) => {
                    log::debug!("{tab} couldn't follow its opener to {home}: {problem}");
                }
            }
        }
    }

    fn left_for_its_pending_home(&self, tab: EngineTabId, from: EngineWindowId) -> bool {
        let home = self
            .bridge
            .lock()
            .pending_links
            .get(&tab)
            .map(|pending| pending.get().window.clone());
        home.is_some_and(|home| self.state_window(from).as_ref() != Some(&home))
    }

    fn settle_pending_link_by_deadline(&self, tab: EngineTabId) {
        let started = self.later_under(
            "ardia-link-wait",
            crate::counted::token(),
            LINK_URL_WAIT,
            move |me| me.settle_late_link(tab),
        );
        if !started {
            self.settle_late_link(tab);
        }
    }

    fn settle_late_link(&self, tab: EngineTabId) {
        if !self.waits_on_app_link(tab) {
            self.list_pending_link(tab, "link_tabs_listed_blank");
        }
    }

    pub(crate) fn list_pending_link(&self, tab: EngineTabId, counter: &'static str) {
        let Some(pending) = self.bridge.lock().pending_links.remove(&tab) else {
            return;
        };
        let Some(info) = self.engine().and_then(|engine| engine.tab_info(tab).ok()) else {
            return;
        };
        pending.run(|pending| {
            ardia_telemetry::counts::count(counter);
            self.gate_link_tab_after_click(tab, pending, info, true);
        });
    }

    pub(crate) fn give_opener_container(&self, tab: &TabId, opener: Option<&TabId>) {
        let container = opener
            .and_then(|opener| self.store.snapshot().tab(opener.as_str()).cloned())
            .and_then(|opener| opener.container_id.clone());
        if container.is_none() {
            return;
        }
        if let Err(problem) = self.store.dispatch(Action::MoveTabToContainer {
            tab: tab.clone(),
            container,
        }) {
            log::warn!("{tab} opened from a container page but can't carry it: {problem}");
        }
    }

    pub(crate) fn list_engine_tab(
        &self,
        window: &WindowId,
        space: LinkSpace,
        opener: Option<TabId>,
        disposition: &str,
        url: Option<String>,
        by_page: bool,
    ) -> Option<TabId> {
        let LinkSpace { profile, container } = space;
        let splits = disposition == "split_view";
        let split_from = opener.clone().filter(|_| splits);
        let opener = match opener {
            Some(tab) if splits => {
                let page = self.store.snapshot().peek_source_of(&tab).cloned();
                Some(page.unwrap_or(tab))
            }
            other => other,
        };
        let page_opener = opener.clone();
        let outcome = self.store.dispatch(Action::NewTab {
            window: window.clone(),
            tab: NewTab {
                url: url.filter(|url| !is_blank_link(url)),
                profile,
                opener,
                container: container.clone(),
                background: opened_behind(disposition) || splits,
                opens_split: splits,
                by_page,
                ..NewTab::default()
            },
        });
        let created = outcome.ok().and_then(|outcome| outcome.tab)?;
        let listed_container = self
            .store
            .snapshot()
            .tab(created.as_str())
            .and_then(|listed| listed.container_id.clone());
        if by_page
            && listed_container != container
            && let Err(problem) = self.store.dispatch(Action::MoveTabToContainer {
                tab: created.clone(),
                container,
            })
        {
            log::warn!("{created} can't be listed in its page's container: {problem}");
        }
        if by_page {
            self.note_page_made_tab(&created, ardia_state::model::PageEngine::Chromium);
            self.note_link_tab_in_front(window, &created, disposition);
        }
        if let Some(page) = split_from.as_ref() {
            self.split_link_tab_beside(&created, page);
        }
        if let Some(source) = page_opener.filter(|_| opened_behind(disposition)) {
            self.note_background_tab(window, &created, source);
        }
        Some(created)
    }

    fn split_link_tab_beside(&self, tab: &TabId, page: &TabId) {
        let joined = self.store.dispatch(Action::SplitLinkTab {
            tab: tab.clone(),
            page: page.clone(),
        });
        match joined {
            Ok(outcome) if outcome.split.is_some() => {
                ardia_telemetry::counts::count("link_tabs_opened_in_split")
            }
            Ok(_) => {
                ardia_telemetry::counts::count("link_tabs_split_refused");
                log::debug!("{tab} stays a background tab beside {page}: its split can't take it");
            }
            Err(problem) => log::debug!("{tab} couldn't be listed as {page}'s link: {problem}"),
        }
    }

    fn list_link_tab(
        &self,
        tab: EngineTabId,
        pending: PendingLink,
        mut info: TabInfo,
        verdict: Option<crate::control_decide::Opening>,
    ) {
        let state = self.store.snapshot();
        let opener_is_current = pending.current_opener(&state).is_some();
        let opener_is_showing = pending.opener_is_showing(&state);
        let PendingLink {
            ref window,
            ref opener,
            ref disposition,
            ..
        } = pending;
        let placement_opener =
            opener_is_current && (opener_is_showing || opened_behind(disposition));
        let opener = placement_opener.then(|| opener.clone());
        if self.link_tab_gone(tab, window) {
            return;
        }
        let profile_gone = pending
            .profile
            .as_ref()
            .is_some_and(|p| !state.profiles.contains_key(p));
        let disposition = if opener_is_showing {
            behind_if_blocked(disposition.as_str(), &info.url)
        } else {
            "background_tab"
        };
        let verdict = if profile_gone {
            Some(crate::control_decide::Opening::Cancel)
        } else {
            verdict
        };
        let rewrite = match verdict {
            Some(crate::control_decide::Opening::Cancel) => {
                self.bridge.lock().closing_tabs.insert(tab);
                if let Some(engine) = self.engine() {
                    let _ = engine.close_now(tab);
                }
                return;
            }
            Some(crate::control_decide::Opening::Url(target)) => Some(target),
            None => None,
        };
        let original = std::mem::take(&mut info.url);
        info.url = rewrite.clone().unwrap_or_else(|| original.clone());
        let page_route = opener_is_showing
            .then(|| self.page_link_route(tab, window, opener.as_ref(), disposition, &original));
        let profile = pending.profile.clone().or_else(|| {
            state
                .tab(pending.opener.as_str())
                .map(|t| t.profile_id.clone())
        });
        let link = crate::new_tab_links::ClickedLink {
            window: window.clone(),
            opener,
            profile,
            opener_is_current,
            disposition: disposition.to_owned(),
            page_route,
            original,
            rewrite,
            mouse_seq: crate::peek_links::last_mouse_up().seq,
            peek: state
                .window(window.as_str())
                .and_then(|w| w.chrome.peek.as_ref())
                .map(|peek| peek.tab_id.clone()),
        };
        if self.capture_link_in_installed_app(tab, &pending, &info, &link) {
            return;
        }
        self.place_link_tab(tab, pending, info, link, false);
    }

    pub(crate) fn bind_listed_tab(
        &self,
        state_tab: &TabId,
        tab: EngineTabId,
        state_window: &WindowId,
        info: TabInfo,
    ) {
        let state_tab = state_tab.clone();
        let engine_new_tab = is_chromium_new_tab_page(&info.url);
        let page = if engine_new_tab {
            PageUpdate::default()
        } else {
            PageUpdate {
                title: (!info.title.is_empty()).then(|| info.title.clone()),
                loading: Some(info.loading),
                url: (!info.url.is_empty()).then(|| info.url.clone()),
                ..PageUpdate::default()
            }
        };
        self.bind_tab_seen(&state_tab, tab, state_window, &info, page);
        self.forget_new_tab_offer(tab);
        if engine_new_tab {
            self.arrive_on_engine_new_tab(&state_tab, tab, &info, NewTabHome::Opening);
        } else {
            self.arrived_on_first_page(&state_tab, &info.url);
        }
        self.replay_unbound_commits(tab);
    }

    fn on_tab_will_close(&self, tab: EngineTabId) {
        self.note_shown_tab_closing(tab);
        self.forget_app_link_tab(tab);
        self.forget_page_notes_of(tab);
        self.drop_tab_held_prompts(tab);
        if self.is_popup_tab(tab) {
            self.popup_tab_gone(tab);
            return;
        }
        let sheltered = {
            let mut bridge = self.bridge.lock();
            let window = bridge
                .strays
                .iter()
                .find(|(_, stray)| **stray == tab)
                .map(|(window, _)| window.clone());
            window.inspect(|window| {
                bridge.strays.remove(window);
            })
        };
        if let Some(window) = sheltered {
            let placeholder = self.bridge.lock().placeholders.remove(&window);
            if let Some(placeholder) = placeholder {
                let alone = self.store.snapshot().closing_closes_window(&placeholder);
                self.dispatch_quietly(if alone {
                    Action::CloseWindow { window }
                } else {
                    Action::CloseTabs {
                        tabs: vec![placeholder],
                        last_closes_window: false,
                    }
                });
            }
            return;
        }
        let (state_tab, bound_engine_profile, ours, window_closing) = {
            let mut bridge = self.bridge.lock();
            bridge.reparenting_tabs.remove(&tab);
            let ours = bridge.closing_tabs.remove(&tab);
            let state_tab = bridge.tabs.by_right(&tab).cloned();
            let bound_engine_profile = state_tab
                .as_ref()
                .and_then(|t| bridge.tab_engine_profile(t));
            let window_closing = state_tab
                .as_ref()
                .and_then(|t| bridge.tab_home(t))
                .and_then(|w| bridge.windows.by_left(w))
                .is_some_and(|w| bridge.closing_windows.contains_key(w));
            (state_tab, bound_engine_profile, ours, window_closing)
        };
        let Some(state_tab) = state_tab else {
            return;
        };
        self.unbind_tab(&state_tab);
        if trims_after_close(ours, self.is_shutting_down()) {
            self.schedule_memory_trim();
        }
        if ours || window_closing || self.is_shutting_down() {
            return;
        }
        let state = self.store.snapshot();
        let Some(listed) = state.tab(state_tab.as_str()) else {
            return;
        };
        if let Some((bound_profile, Some(bound_epoch))) = bound_engine_profile
            && self.bridge.lock().profiles.epoch(bound_profile) != Some(bound_epoch)
        {
            self.mark_dirty();
            return;
        }
        if let Some(engine) = self.engine() {
            let current_profile = self.engine_profile(&listed.profile_id);
            let check_profile = bound_engine_profile
                .map(|(engine_profile, _)| engine_profile)
                .or(current_profile);
            if let Some(engine_profile) = check_profile {
                match crate::reconcile::engine_profile_status(engine.as_ref(), engine_profile) {
                    crate::reconcile::ProfileStatus::Live => {}
                    crate::reconcile::ProfileStatus::Gone => {
                        if current_profile == Some(engine_profile) {
                            self.recover_stale_engine_profile(engine_profile, &listed.profile_id);
                            let _ = self.resolve_profile(&listed.profile_id);
                        } else {
                            self.mark_dirty();
                        }
                        return;
                    }
                    crate::reconcile::ProfileStatus::Indeterminate => {
                        self.mark_dirty();
                        return;
                    }
                }
            }
        }
        self.dispatch_quietly(Action::CloseTabs {
            tabs: vec![state_tab],
            last_closes_window: self.engine_close_ends_window(&state, &listed.window_id),
        });
    }

    fn on_window_closed(&self, window: EngineWindowId) {
        let (state_window, closing) = {
            let mut bridge = self.bridge.lock();
            let closing = bridge.closing_windows.remove(&window);
            let state_window = bridge.windows.remove_right(&window);
            if let Some(gone) = state_window.as_ref() {
                bridge.app_windows.remove(gone);
                bridge.engine_made_unshown.remove(gone);
                bridge.engine_made.remove(gone);
                bridge.engine_popups.remove(gone);
            }
            (state_window, closing)
        };
        let requested = closing.is_some();
        self.forget_hosted(window);
        let Some(state_window) = state_window else {
            return;
        };
        let homed = self.bridge.lock().tabs_in_window(&state_window);
        for tab in &homed {
            self.unbind_tab(tab);
        }
        {
            let mut bridge = self.bridge.lock();
            bridge.engine_active.remove(&state_window);
            bridge.deferred_activate.remove(&state_window);
            bridge.tab_switches.remove(&state_window);
            bridge.strip_follow.forget(&state_window);
            bridge.shown.remove(&state_window);
            bridge.window_profiles.remove(&state_window);
            bridge.placeholders.remove(&state_window);
        }
        self.forget_closed_window(&state_window);
        if !requested && self.engine_is_quitting() {
            log::info!("the engine is quitting, so {state_window} stays in the session");
            self.hold_for_quit();
        }
        if self.is_shutting_down() {
            return;
        }
        self.schedule_memory_trim();
        let exists = self
            .store
            .snapshot()
            .window(state_window.as_str())
            .is_some();
        if exists {
            if !requested {
                log::debug!("the engine closed {state_window} by itself");
            }
            let consent = closing.unwrap_or_else(crate::counted::token);
            if let Some(outcome) = self.dispatch_quietly(Action::CloseWindow {
                window: state_window.clone(),
            }) {
                for (field, by) in outcome.counts {
                    ardia_telemetry::counts::add_for(consent.as_ref(), field, by);
                }
            }
        }
        self.effect(ShellEffect::CloseWindow {
            window: state_window,
        });
    }

    fn on_close_cancelled(&self, window: EngineWindowId) {
        let asked = self.bridge.lock().windows.by_right(&window).cloned();
        if let Some(asked) = asked {
            crate::little_handoff::close_cancelled(&asked);
        }
        let (forced, profiles) = {
            let mut bridge = self.bridge.lock();
            let requested = bridge.closing_windows.remove(&window);
            let profiles = bridge.profiles.engine_profiles();
            (
                requested.is_some() && bridge.windows.by_right(&window).is_none(),
                profiles,
            )
        };
        let Some(engine) = self.engine().filter(|_| forced) else {
            return;
        };
        for profile in profiles {
            for tab in engine.tabs_for_profile(window, profile).unwrap_or_default() {
                let _ = engine.close_now(tab);
            }
        }
        self.bridge
            .lock()
            .closing_windows
            .insert(window, crate::counted::token());
        let _ = engine.close_window(window);
    }

    pub(crate) fn forget_icon_left_behind(&self, tab: &TabId, url: &str, update: &mut PageUpdate) {
        if !self.favicon_left_behind(tab, url) {
            return;
        }
        update.favicon = Some(None);
        update.icon_theme = Some(None);
        self.bridge.lock().clear_tab_icon(tab);
    }

    fn favicon_left_behind(&self, tab: &TabId, url: &str) -> bool {
        let Some((page, has_icon)) = self
            .store
            .snapshot()
            .tab(tab.as_str())
            .map(|listed| (listed.url.clone(), listed.favicon.is_some()))
        else {
            return false;
        };
        if !has_icon {
            return false;
        }
        let page = self
            .bridge
            .lock()
            .tab_icons
            .get(tab)
            .and_then(|icon| icon.page.clone())
            .unwrap_or(page);
        favicon_site_changed(&page, url)
    }

    pub(crate) fn on_favicon(&self, tab: EngineTabId, url: Option<String>) {
        if let Some(state_tab) = self.state_tab(tab) {
            self.favicon_for_tab(state_tab, url);
        }
    }

    pub(crate) fn favicon_for_tab(&self, state_tab: TabId, url: Option<String>) {
        let url = url.filter(|url| !url.trim().is_empty());
        let Some(tab) = self.store.snapshot().tab(state_tab.as_str()).cloned() else {
            return;
        };
        let previous_theme = {
            let mut bridge = self.bridge.lock();
            let entry = bridge.tab_icons.entry(state_tab.clone()).or_default();
            entry.page = Some(tab.url.clone());
            entry.url = url.clone();
            entry.theme
        };
        self.dispatch_quietly(Action::UpdatePage {
            tab: state_tab.clone(),
            update: PageUpdate {
                favicon: Some(url.clone()),
                favicon_navigation: tab.page.navigation_seq(),
                ..PageUpdate::default()
            },
        });
        let Some(url) = url else {
            self.set_icon_theme(&state_tab, None);
            return;
        };
        self.recheck_missing_page_icon(&state_tab, None);
        if url.starts_with("data:") {
            let theme = ardia_ui::primitives::favicon::cached_data_uri(&url)
                .is_some()
                .then(|| self.data_icon_theme(&url));
            self.set_icon_theme(&state_tab, theme);
            return;
        }
        if !favicons::is_remote(&url) {
            self.set_icon_theme(&state_tab, Some(ardia_theme::IconTheme::Default));
            return;
        }
        let cached = self.cached_icon_theme(&url);
        if tab.live.icon_theme != cached || previous_theme != cached {
            self.set_icon_theme(&state_tab, cached);
        }
        let request = if tab.favicon_reported() {
            self.refresh_icon(&tab.profile_id, &url)
        } else {
            self.request_icon(&tab.profile_id, &url)
        };
        if cached.is_none() && request == favicons::IconRequest::FailedRecently {
            self.apply_settled_icon_theme(&state_tab, None);
        }
    }

    pub(crate) fn set_icon_theme(&self, tab: &TabId, theme: Option<ardia_theme::IconTheme>) {
        self.bridge.lock().set_tab_icon_theme(tab, theme);
        self.dispatch_quietly(Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                icon_theme: Some(theme),
                ..PageUpdate::default()
            },
        });
    }

    fn on_audio(&self, tab: EngineTabId, audible: bool, muted: bool) {
        self.note_engine_mute(tab, muted);
        let Some(state_tab) = self.engine_media_tab(tab) else {
            return;
        };
        self.dispatch_quietly(Action::UpdatePage {
            tab: state_tab,
            update: PageUpdate {
                audible: Some(audible),
                ..PageUpdate::default()
            },
        });
        self.wake_lifecycle();
        self.mark_dirty();
    }

    fn kept_behind_new_tab(
        &self,
        tab: &TabId,
        event: &EngineEvent,
        update: PageUpdate,
    ) -> Option<Option<(TabId, PageUpdate)>> {
        let mut bridge = self.bridge.lock();
        if let Some(kept) = bridge
            .tab_runtime
            .get_mut(tab)
            .and_then(|runtime| runtime.new_tab_shown.as_mut())
        {
            match event {
                EngineEvent::UrlChanged { url, .. } => kept.0 = url.clone(),
                EngineEvent::TitleChanged { title, .. }
                | EngineEvent::ShownTitleChanged { title, .. } => kept.1 = title.clone(),
                _ => return None,
            }
            return Some(None);
        }
        if let EngineEvent::UrlChanged { url, .. } = event
            && !url.is_empty()
            && url != "about:blank"
            && self
                .store
                .snapshot()
                .tab(tab.as_str())
                .is_some_and(|listed| listed.url.is_empty() && !listed.live.peek)
        {
            bridge.runtime_mut(tab).back_to_new_tab = true;
        }
        let _ = update;
        None
    }

    fn page_script_tints(&self, tab: &TabId, batch: &PageBatch) -> bool {
        if !Self::USES_PAGE_SCRIPT_TINT {
            return false;
        }
        if let Some(url) = batch.waiting_url(tab) {
            return crate::scroll_zoom::runs_page_script(url);
        }
        self.store
            .snapshot()
            .tab(tab.as_str())
            .is_some_and(|listed| crate::scroll_zoom::runs_page_script(&listed.url))
    }

    fn mark_page_theme_stale(&self, tab: &TabId) {
        if !Self::USES_PAGE_SCRIPT_TINT {
            return;
        }
        let had_theme = self
            .store
            .snapshot()
            .tab(tab.as_str())
            .is_some_and(|listed| listed.live.theme_color.is_some());
        if had_theme {
            self.bridge.lock().runtime_mut(tab).engine.theme_stale = true;
        }
    }

    fn note_page_theme(&self, tab: EngineTabId, json: &str) {
        let Some(state_tab) = self.state_tab(tab) else {
            return;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
            return;
        };
        self.bridge.lock().take_theme_stale(&state_tab);
        let color = value
            .get("color")
            .and_then(serde_json::Value::as_str)
            .and_then(RgbaColor::parse);
        self.dispatch_quietly(Action::UpdatePage {
            tab: state_tab,
            update: PageUpdate {
                theme_color: Some(color),
                ..PageUpdate::default()
            },
        });
    }

    fn note_page_scroll(&self, tab: EngineTabId, json: &str) {
        let Some(state_tab) = self.state_tab(tab) else {
            return;
        };
        let down = serde_json::from_str::<serde_json::Value>(json)
            .ok()
            .and_then(|value| {
                value
                    .get("state")
                    .and_then(|s| s.as_str())
                    .map(|s| s == "down")
            });
        let Some(down) = down else {
            return;
        };
        let hides = self.store.snapshot().settings.hide_toolbar_while_scrolling;
        let hidden = down && hides;
        let was_hidden = std::mem::replace(
            &mut self.bridge.lock().runtime_mut(&state_tab).scrolled_down,
            hidden,
        );
        if hidden != was_hidden {
            if hidden {
                crate::telemetry_events::note_toolbar_hidden(state_tab.as_str());
            } else {
                crate::telemetry_events::note_toolbar_shown(state_tab.as_str());
            }
            self.signal.emit(ardia_ui::host_data::HostTopics::PAGE);
        }
    }

    fn on_security(&self, tab: EngineTabId) {
        let (Some(state_tab), Some(engine)) = (self.state_tab(tab), self.engine()) else {
            return;
        };
        if let Ok(info) = engine.security_info(tab) {
            self.dispatch_quietly(Action::UpdatePage {
                tab: state_tab,
                update: PageUpdate {
                    security: Some(security_state(info.level)),
                    ..PageUpdate::default()
                },
            });
        }
    }

    fn confirm_close_with_downloads(
        &self,
        window: EngineWindowId,
        count: i32,
        request: u64,
        event: EngineEvent,
    ) {
        if self.bridge.lock().prompts.downloads_answered(request) {
            log::info!("the engine already took an answer to that downloads question");
            return;
        }
        if self.config.background {
            log::info!("closing with {count} downloads in progress cancels them in the background");
            self.answer_downloads_question(request, true, false);
            return;
        }
        let quitting = self.is_shutting_down() || self.engine_is_quitting();
        if quitting && self.quit_downloads_confirmed() {
            ardia_telemetry::counts::count("quit_download_questions_merged");
            self.answer_downloads_question(request, true, false);
            return;
        }
        self.ask_close_with_downloads(window, count, request, event);
    }

    fn ask_close_with_downloads(
        &self,
        window: EngineWindowId,
        count: i32,
        request: u64,
        event: EngineEvent,
    ) {
        if self.has_download_quit_hold(request) {
            return;
        }
        let asking = {
            let mut bridge = self.bridge.lock();
            let asking = bridge
                .prompts
                .holds(&PromptKey::CloseWithDownloads(request));
            bridge.prompts.hold(event);
            asking
        };
        if asking {
            return;
        }
        let quitting = self.is_shutting_down() || self.engine_is_quitting();
        self.bridge
            .lock()
            .prompts
            .note_downloads_quitting(request, quitting);
        let count = if quitting {
            count
                .max(0)
                .saturating_add_unsigned(self.webkit_downloads_in_progress())
        } else {
            count
        };
        let shown = self
            .state_window(window)
            .or_else(|| crate::menu_bridge::focused_window(&self.store.snapshot()));
        self.effect(ShellEffect::ConfirmCloseWithDownloads {
            window: shown,
            request,
            count: count.max(1) as u32,
            quitting,
        });
    }

    pub fn answer_close_with_downloads(&self, request: u64, close: bool) {
        self.answer_downloads_question(request, close, true);
    }

    pub fn answer_downloads_question(&self, request: u64, close: bool, chosen: bool) {
        let key = PromptKey::CloseWithDownloads(request);
        let (asked, was_quitting) = {
            let mut bridge = self.bridge.lock();
            (
                bridge.prompts.release(&key),
                bridge.prompts.take_downloads_quitting(request),
            )
        };
        let quitting = if asked.is_some() {
            was_quitting
        } else {
            was_quitting || self.is_shutting_down() || self.engine_is_quitting()
        };
        if !close {
            self.cancel_download_quit_hold(request);
            self.resolve_downloads_question_now(request, false, chosen, asked);
            return;
        }
        if quitting
            && !self.config.background
            && crate::updater::rejected_update_outstanding()
            && self.hold_download_quit_for_update(request, chosen, asked.clone())
        {
            return;
        }
        self.resolve_downloads_question_now(request, true, chosen, asked);
    }

    pub(crate) fn resolve_downloads_question_now(
        &self,
        request: u64,
        close: bool,
        chosen: bool,
        asked: Option<EngineEvent>,
    ) {
        let key = PromptKey::CloseWithDownloads(request);
        let Some(engine) = self.engine() else {
            return;
        };
        let Err(problem) = engine.resolve_close_with_downloads(request, close) else {
            self.bridge.lock().prompts.note_downloads_answered(request);
            return;
        };
        log::warn!("the downloads question didn't reach the engine: {problem}");
        if let Some(event @ EngineEvent::ConfirmCloseWithDownloads { window, count, .. }) = asked
            && chosen
            && engine.events().has_open_prompt(&key)
        {
            ardia_telemetry::counts::count("download_questions_asked_again");
            self.ask_close_with_downloads(window, count, request, event);
        }
    }

    pub(crate) fn notify(&self, kind: ToastKind, message: String) {
        let state = self.store.snapshot();
        let Some(window) = state
            .focus_order
            .iter()
            .find(|w| state.window(w.as_str()).is_some_and(|w| w.kind.has_tabs()))
            .cloned()
        else {
            return;
        };
        self.notify_window(window, kind, message);
    }

    pub(crate) fn notify_window(&self, window: WindowId, kind: ToastKind, message: String) {
        let now = ardia_state::store::now_ms();
        self.dispatch_quietly(Action::PushToast {
            window,
            toast: Toast {
                id: ardia_ui::popovers::toast::next_toast_id(),
                kind,
                message,
                action: None,
                icon: None,
                created_at: now,
                expires_at: Some(now + 6_000),
            },
        });
    }

    fn open_app_url(&self, url: &str, profile: Option<ardia_state::ProfileId>) -> bool {
        if let Some(destination) =
            ardia_ui::settings::SettingsDestination::from_app_url(url, profile)
        {
            self.effect(ShellEffect::open_settings(destination));
            return true;
        }
        let Some(kind) = ardia_ui::UtilityWindowKind::from_app_url(url) else {
            return false;
        };
        self.effect(ShellEffect::OpenUtility(kind));
        true
    }

    fn permission_already_asked(&self, request_id: &str) -> bool {
        !request_id.is_empty()
            && (self.bridge.lock().prompts.request(request_id).is_some()
                || crate::control_decide::permission_being_decided(request_id))
    }

    pub(crate) fn decline_held_app_links(&self, dropped: Vec<String>) {
        if dropped.is_empty() {
            return;
        }
        if let Some(engine) = self.engine() {
            for id in dropped {
                if let Err(problem) = engine.resolve_external_app(&id, false, false) {
                    log::debug!("the held app link ask was already gone: {problem}");
                    engine.events().settle_prompt(&PromptKey::ExternalApp(id));
                }
            }
        }
    }

    pub(crate) fn resync(&self) {
        self.resync_system_quit();
        let Some(engine) = self.engine() else {
            return;
        };
        let open = engine.open_prompts_stamped();
        let still_asked: HashSet<String> = open
            .iter()
            .filter_map(|(event, _)| open_request_id(event))
            .collect();
        let (cleared, republished) = {
            let mut bridge = self.bridge.lock();
            let cleared = bridge.prompts.clear_requests(&still_asked, |id| {
                id.starts_with("wk-") || still_asked.contains(id)
            });
            let mut tabs: HashSet<TabId> = bridge.prompts.tabs().into_iter().collect();
            tabs.extend(cleared.closed.iter().map(|(tab, _, _)| tab.clone()));
            (cleared, tabs)
        };
        let mut external_apps = Vec::new();
        for (_, id, kind) in cleared.closed {
            match kind {
                crate::prompts::RequestKind::Permission => {
                    crate::control_decide::forget_permission(&id);
                }
                crate::prompts::RequestKind::ExternalApp => external_apps.push(id),
            }
        }
        self.decline_held_app_links(external_apps);
        let held: Vec<crate::counted::Counted<EngineEvent>> = open
            .into_iter()
            .filter(|(event, _)| {
                let already_held = event.prompt().is_some_and(|key| {
                    matches!(&key, PromptKey::Permission(_) | PromptKey::ExternalApp(_))
                        && self.bridge.lock().prompts.holds(&key)
                });
                !already_held
                    && !self.event_in_flight(event)
                    && !(is_quit_request(event) && self.quit_cancel_in_flight())
            })
            .map(|(event, stamp)| {
                crate::counted::Counted::under(crate::counted::token_of(stamp.as_deref()), event)
            })
            .collect();
        for tab in republished {
            self.publish_prompts(&tab);
        }
        let mapped: Vec<(TabId, EngineTabId)> = self
            .bridge
            .lock()
            .tabs
            .iter()
            .map(|(tab, engine_tab)| (tab.clone(), *engine_tab))
            .collect();
        for (tab, engine_tab) in mapped {
            let Ok(info) = engine.tab_info(engine_tab) else {
                self.unbind_tab(&tab);
                continue;
            };
            let TabInfo {
                url,
                title,
                loading,
                progress,
                can_go_back,
                can_go_forward,
                audible,
                muted,
                discarded,
                closed,
                committed_document_count,
                theme_color,
                zoom_factor,
                tab_id: _,
                browser_id: _,
                profile: _,
                discard_reason: _,
                frozen: _,
                temporary: _,
                favicon_url: _,
                committed_url: _,
                committed_origin: _,
                document_origin: _,
                committed_http_status: _,
                initial_document_accessed: _,
                committed_initial,
                asks_before_leaving: _,
                pinch_scale: _,
                preferred_size: _,
                media_capture_source_id: _,
                has_dev_tools: _,
            } = &info;
            self.bridge.lock().note_first_page(
                &tab,
                if *committed_initial {
                    crate::coordinator::FirstPage::Pending
                } else {
                    crate::coordinator::FirstPage::Committed
                },
            );
            self.note_engine_mute(engine_tab, *muted);
            if *discarded {
                self.mark_slept(&tab);
            } else if !*closed {
                self.note_engine_zoom(
                    engine_tab,
                    *zoom_factor,
                    crate::engine_zoom::ZoomReport::Resync,
                );
            }
            let retired_by_document = self.store.read(|s| {
                s.tab(tab.as_str())
                    .is_some_and(|t| t.live.new_tab_home == Some(NewTabHome::Committed))
            }) && (self
                .home_document_advanced(&tab, *committed_document_count)
                || self.home_history_moved(&tab, engine_tab));
            if retired_by_document {
                self.clear_new_tab_home(&tab);
            }
            let engine_new_tab = is_chromium_new_tab_page(url);
            let held_blank = is_blank_link(url)
                && self.store.read(|state| {
                    state.tab(tab.as_str()).is_some_and(|t| {
                        url.is_empty()
                            || t.live.navigation.as_deref().unwrap_or(&t.url)
                                != ardia_state::tabs::BLANK_ADDRESS
                    })
                })
                && {
                    let bridge = self.bridge.lock();
                    bridge.pending_openings.contains_key(&tab)
                        || bridge.runtime(&tab).consumed_auto_home
                };
            let left_new_tab =
                !engine_new_tab && !held_blank && self.bridge.lock().leave_engine_new_tab(&tab);
            let app_page = !left_new_tab && self.internal_page_of(&tab).is_some();
            if engine_new_tab {
                self.arrive_on_engine_new_tab(&tab, engine_tab, &info, NewTabHome::Committed);
            } else if !app_page
                && !held_blank
                && !self.store.read(|s| {
                    s.tab(tab.as_str())
                        .is_some_and(|t| stale_home_placeholder(t, url))
                })
            {
                let was_opening = self.store.read(|s| {
                    s.tab(tab.as_str())
                        .is_some_and(|t| t.live.new_tab_home == Some(NewTabHome::Opening))
                });
                let engine_tints = !*discarded
                    && !url.is_empty()
                    && !(Self::USES_PAGE_SCRIPT_TINT && crate::scroll_zoom::runs_page_script(url));
                if engine_tints {
                    self.bridge.lock().take_theme_stale(&tab);
                }
                let mut update = PageUpdate {
                    url: (!*discarded && !url.is_empty()).then(|| url.clone()),
                    title: Some(title.clone()),
                    loading: Some(*loading),
                    progress: Some(*progress as f32),
                    can_go_back: Some(*can_go_back),
                    can_go_forward: Some(*can_go_forward),
                    audible: Some(!*discarded && *audible),
                    theme_color: engine_tints
                        .then(|| theme_color.as_deref().and_then(RgbaColor::parse)),
                    ..PageUpdate::default()
                };
                self.reconcile_home_page_update(&tab, &mut update);
                self.dispatch_quietly(Action::UpdatePage {
                    tab: tab.clone(),
                    update,
                });
                if was_opening {
                    self.note_committed_home_document(&tab, engine_tab, *committed_document_count);
                }
            }
            let password = match engine.password_prompt(engine_tab) {
                Ok(Some(prompt))
                    if self.leave_password_prompt_to_other_manager(&tab, engine_tab, &prompt) =>
                {
                    Ok(None)
                }
                other => other,
            };
            let autofill = engine.autofill_prompt(engine_tab);
            let changed = {
                let mut bridge = self.bridge.lock();
                let prompts = &mut bridge.prompts;
                let password = match password {
                    Ok(Some(prompt)) => prompts.password(&tab, &prompt),
                    Ok(None) => prompts.clear_password(&tab),
                    Err(_) => false,
                };
                let autofill = match autofill {
                    Ok(Some(prompt)) => prompts.autofill(&tab, &prompt),
                    Ok(None) => prompts.clear_autofill(&tab, None),
                    Err(_) => false,
                };
                password || autofill
            };
            if changed {
                self.publish_prompts(&tab);
            }
        }
        self.apply_counted_events(held);
        if cleared.dropped_installs && !self.bridge.lock().prompts.has_extension_installs() {
            self.signal.emit(HostTopics::EXTENSIONS);
        }
        self.mark_dirty();
    }

    fn refresh_resynced_media(&self, report_frames: &MediaReportFrames) {
        let Some(engine) = self.engine() else {
            return;
        };
        let waking: Vec<_> = {
            let bridge = self.bridge.lock();
            bridge
                .media
                .waiting_for_wake
                .iter()
                .filter_map(|tab| Some((tab.clone(), *bridge.tabs.by_left(tab)?)))
                .collect()
        };
        for (tab, live) in waking {
            if self.engine_tab(&tab) != Some(live) {
                continue;
            }
            let Ok(info) = engine.tab_info(live) else {
                continue;
            };
            if info.closed || info.discarded || !self.resume_media_after_discard(&tab) {
                continue;
            }
            if self.engine_media_tab(live).is_none() {
                continue;
            }
            self.on_audio(live, info.audible, info.muted);
            let report = r#"{"action":"report"}"#;
            let _ = engine.call_page(live, "media", report);
            for frame in report_frames.get(&live).into_iter().flatten() {
                let _ = engine.call_frame(live, frame, "media", report);
            }
        }
    }
}

pub fn favicon_site_changed(icon_page: &str, url: &str) -> bool {
    let web = |u: &str| u.starts_with("https://") || u.starts_with("http://");
    if !web(url) || !web(icon_page) {
        return false;
    }
    ardia_state::omnibox::url::host_of(icon_page) != ardia_state::omnibox::url::host_of(url)
}

struct RestoreAhead<'a> {
    app: &'a AppCoordinator,
    outer: Option<std::collections::VecDeque<EngineEvent>>,
}

impl Drop for RestoreAhead<'_> {
    fn drop(&mut self) {
        if let Some(outer) = self.outer.take() {
            *self.app.events_ahead.lock() = outer;
        }
    }
}

fn trims_after_close(ours: bool, shutting_down: bool) -> bool {
    !ours && !shutting_down
}

fn focused_already(state: &ardia_state::BrowserState, window: &WindowId) -> bool {
    state.focus_order.first() == Some(window)
        && state.window(window.as_str()).is_some_and(|listed| {
            listed.kind != WindowKind::Main
                || listed.profile_id.is_incognito()
                || state.last_profile_id.as_ref() == Some(&listed.profile_id)
        })
}

fn touches_the_ledger(event: &EngineEvent) -> bool {
    event.prompt().is_some()
        || matches!(
            event,
            EngineEvent::QuitCancelled | EngineEvent::WillShutDown
        )
        || matches!(event, EngineEvent::MenuCommand { command, .. } if command == "terminateUnanswered")
}

fn is_quit_request(event: &EngineEvent) -> bool {
    matches!(event, EngineEvent::MenuCommand { command, .. } if command == "terminateRequested")
}

const ALLOWED_APP_WEBUI_HOSTS: &[&str] = &[
    "settings",
    "extensions",
    "management",
    "flags",
    "policy",
    "components",
    "version",
    "credits",
    "terms",
    "gpu",
    "accessibility",
    "certificate-manager",
    "password-manager",
];

fn trusted_webui_source(url: &str) -> bool {
    let trimmed = url.trim();
    let Some(scheme) = ardia_state::omnibox::url::scheme_of(trimmed) else {
        return false;
    };
    let trusted_scheme = scheme.eq_ignore_ascii_case("chrome")
        || scheme.eq_ignore_ascii_case(ardia_state::omnibox::url::APP_SCHEME)
        || scheme.eq_ignore_ascii_case("devtools");
    if !trusted_scheme {
        return false;
    }
    let Some(after) = trimmed[scheme.len() + 1..].strip_prefix("//") else {
        return false;
    };
    let host_end = after.find(['/', '?', '#']).unwrap_or(after.len());
    let host = &after[..host_end];
    !host.is_empty() && !host.contains('@')
}

fn allowlisted_engine_app_url(url: &str) -> bool {
    match ardia_state::omnibox::url::app_url_route(url) {
        Some(ardia_state::omnibox::url::AppRoute::Settings(Some(_))) => true,
        Some(ardia_state::omnibox::url::AppRoute::Engine(_)) => {
            let Some(rest) = url.strip_prefix("ardia://") else {
                return false;
            };
            let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
            let host = rest[..host_end].to_ascii_lowercase();
            ALLOWED_APP_WEBUI_HOSTS.contains(&host.as_str())
        }
        _ => false,
    }
}

fn open_request_id(event: &EngineEvent) -> Option<String> {
    match event {
        EngineEvent::PermissionRequested { request, .. } => Some(request.id.clone()),
        EngineEvent::ExternalAppRequest { request, .. } => request
            .get("id")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
        _ => None,
    }
}

#[cfg(test)]
mod batch_tests {
    use super::{PageBatch, PageUpdate, TabId};

    #[test]
    fn page_updates_batch_per_tab_and_per_consent_they_arrived_under() {
        let tab = TabId::new("batch-tab");
        let before = ardia_telemetry::Consent::from_epoch("batch-before");
        let after = ardia_telemetry::Consent::from_epoch("batch-after");
        let mut batch = PageBatch::default();
        let title = |title: &str| PageUpdate {
            title: Some(title.to_owned()),
            ..PageUpdate::default()
        };
        for (consent, text) in [
            (&before, "a"),
            (&before, "b"),
            (&after, "c"),
            (&before, "d"),
        ] {
            ardia_telemetry::counts::counting_under(consent.clone(), || {
                batch.add(tab.clone(), title(text), false)
            });
        }
        let buckets: Vec<(Option<ardia_telemetry::Consent>, Option<String>)> = batch
            .buckets
            .iter()
            .map(|(_, token, update)| (token.clone(), update.title.clone()))
            .collect();
        assert_eq!(
            buckets,
            vec![
                (before.clone(), Some("b".to_owned())),
                (after, Some("c".to_owned())),
                (before, Some("d".to_owned())),
            ],
            "updates from different periods merged, or a later one was applied before an earlier one"
        );
        assert_eq!(batch.waiting_url(&tab), None);
    }

    #[test]
    fn only_home_tabs_keep_intermediate_history_changes() {
        let tab = TabId::new("history");
        for home in [false, true] {
            let mut batch = PageBatch::default();
            for (back, forward) in [(false, false), (true, false), (true, false), (true, true)] {
                batch.add(
                    tab.clone(),
                    PageUpdate {
                        url: Some(format!("https://example.com/#{back}-{forward}")),
                        can_go_back: Some(back),
                        can_go_forward: Some(forward),
                        ..Default::default()
                    },
                    home,
                );
            }
            assert_eq!(batch.buckets.len(), if home { 3 } else { 1 });
        }
    }

    #[test]
    fn a_coalesced_batch_keeps_a_full_screen_exit_and_a_requested_address() {
        let tab = TabId::new("batch-full-screen");
        let mut batch = PageBatch::default();
        batch.add(
            tab.clone(),
            PageUpdate {
                title: Some("crashed".to_owned()),
                loading: Some(false),
                ..PageUpdate::default()
            },
            false,
        );
        batch.add(
            tab,
            PageUpdate {
                fullscreen: Some(false),
                requested: Some("https://a.example/".to_owned()),
                ..PageUpdate::default()
            },
            false,
        );
        assert_eq!(batch.buckets.len(), 1);
        let merged = &batch.buckets[0].2;
        assert_eq!(
            merged.fullscreen,
            Some(false),
            "a renderer crash during full screen must still leave full screen"
        );
        assert_eq!(merged.requested.as_deref(), Some("https://a.example/"));
        assert_eq!(merged.title.as_deref(), Some("crashed"));
    }
}

#[cfg(test)]
mod favicon_site_tests {
    use super::favicon_site_changed;

    #[test]
    fn a_tab_that_leaves_its_site_drops_the_old_icon() {
        assert!(favicon_site_changed(
            "https://x.com/home",
            "https://example.com/"
        ));
        assert!(!favicon_site_changed(
            "https://x.com/home",
            "https://x.com/explore"
        ));
        assert!(!favicon_site_changed(
            "https://www.x.com/",
            "https://x.com/"
        ));
        assert!(!favicon_site_changed("https://x.com/", "ardia://history"));
    }
}

#[cfg(test)]
mod feed_tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use ardia_engine::{EngineEvent, EngineTabId, MockBrowserEngine, PageMessage};
    use ardia_state::ids::IdGen;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use ardia_state::{BrowserState, BrowserStore};

    use super::EngineFeed;

    fn store() -> Arc<BrowserStore> {
        Arc::new(BrowserStore::in_memory(
            BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 1),
            IdGen::with_launch("feed"),
        ))
    }

    #[test]
    fn waiting_events_stay_bounded_until_the_pump_takes_them() {
        let engine = MockBrowserEngine::started();
        let shutting_down = Arc::new(AtomicBool::new(false));
        let feed = EngineFeed::attach(&engine, store(), shutting_down.clone());
        let wakes = Arc::new(AtomicUsize::new(0));
        let counter = wakes.clone();
        feed.on_ready(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        let tab = EngineTabId::from_raw(3).expect("tab");
        let mib = "x".repeat(1024 * 1024);
        for _ in 0..40 {
            engine.emit(EngineEvent::PageMessage {
                tab,
                message: PageMessage {
                    kind: "nowPlaying".into(),
                    json: mib.clone(),
                    frame_id: String::new(),
                    main_frame: true,
                    origin: None,
                },
            });
        }
        engine.emit(EngineEvent::WillShutDown);
        assert!(shutting_down.load(Ordering::Acquire));
        let taken = feed.take();
        assert!(matches!(
            taken[0],
            EngineEvent::EventsDropped { resync: false, .. }
        ));
        let kept = taken
            .iter()
            .filter(|event| matches!(event, EngineEvent::PageMessage { .. }))
            .count();
        assert!(kept < 20, "{kept} large page messages were held");
        assert_eq!(taken.last(), Some(&EngineEvent::WillShutDown));
        assert!(feed.is_idle());
        assert!(wakes.load(Ordering::SeqCst) >= 1);
    }
}

#[cfg(test)]
mod close_trim_tests {
    use super::trims_after_close;

    #[test]
    fn a_page_the_engine_closed_trims_memory_and_one_ardia_closed_leaves_it_to_its_own_close() {
        assert!(trims_after_close(false, false));
        assert!(
            !trims_after_close(true, false),
            "Ardia's own close already scheduled the trim"
        );
        assert!(
            !trims_after_close(false, true),
            "nothing trims while quitting"
        );
    }
}
