use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use ardia_engine::{EngineTabId, ExtensionActionStates, ExtensionViewKind, Services, TabCommand};
use ardia_state::extension_rules::ExtensionInstallSource;
use ardia_state::{ProfileId, TabId, WindowId};
use ardia_ui::host_data::{ExtensionItem, ExtensionList, ExtensionPopupView, HostTopics};
use ardia_ui::primitives::favicon::{PreparedImage, encoded_data_uri, prepared_data_uri};
use serde_json::{Value, json};

use crate::coordinator::AppCoordinator;

mod actions;
mod changes;
mod commands;
mod icons;
mod popup_focus;

pub(crate) use icons::TabActions;
mod staging;

pub(crate) use actions::PendingExtension;
pub use staging::{
    DROPPED_CRX_FOLDER, MAX_DROPPED_CRX, StagedCrx, reclaim_dropped_crx_staging, stage_dropped_crx,
};

#[derive(Default)]
pub(crate) struct ActionRefresh {
    state: ActionRefreshState,
    generation: u64,
}

#[derive(Default)]
enum ActionRefreshState {
    #[default]
    Never,
    Idle {
        last_at: std::time::Instant,
    },
    Scheduled {
        last_at: std::time::Instant,
        generation: u64,
    },
}

pub(crate) enum ActionRefreshPlan {
    Immediate,
    Coalesced,
    Schedule {
        wait: std::time::Duration,
        generation: u64,
    },
}

impl ActionRefresh {
    pub(crate) fn mark_refreshed(&mut self, now: std::time::Instant) {
        self.generation = self.generation.wrapping_add(1);
        self.state = ActionRefreshState::Idle { last_at: now };
    }

    pub(crate) fn request(
        &mut self,
        now: std::time::Instant,
        coalesce: std::time::Duration,
    ) -> ActionRefreshPlan {
        match self.state {
            ActionRefreshState::Scheduled { last_at, .. }
                if now.saturating_duration_since(last_at) < coalesce =>
            {
                ActionRefreshPlan::Coalesced
            }
            ActionRefreshState::Idle { last_at }
                if now.saturating_duration_since(last_at) < coalesce =>
            {
                let elapsed = now.saturating_duration_since(last_at);
                self.generation = self.generation.wrapping_add(1);
                let generation = self.generation;
                self.state = ActionRefreshState::Scheduled {
                    last_at,
                    generation,
                };
                ActionRefreshPlan::Schedule {
                    wait: coalesce.saturating_sub(elapsed),
                    generation,
                }
            }
            ActionRefreshState::Never
            | ActionRefreshState::Idle { .. }
            | ActionRefreshState::Scheduled { .. } => {
                self.mark_refreshed(now);
                ActionRefreshPlan::Immediate
            }
        }
    }

    pub(crate) fn take_scheduled(&mut self, generation: u64, now: std::time::Instant) -> bool {
        if matches!(
            self.state,
            ActionRefreshState::Scheduled {
                generation: pending,
                ..
            } if pending == generation
        ) {
            self.state = ActionRefreshState::Idle { last_at: now };
            true
        } else {
            false
        }
    }

    #[cfg(test)]
    pub(crate) fn scheduled_generation(&self) -> Option<u64> {
        match self.state {
            ActionRefreshState::Scheduled { generation, .. } => Some(generation),
            ActionRefreshState::Never | ActionRefreshState::Idle { .. } => None,
        }
    }
}

pub(crate) type ExtensionInstallNotices = std::collections::HashMap<
    String,
    std::collections::VecDeque<crate::counted::Counted<ExtensionInstallNotice>>,
>;

pub(crate) struct ExtensionInstallNotice {
    id: String,
    name: String,
    lookup: Option<Arc<()>>,
}

fn install_notice_identity(service: &ardia_engine::ServiceEvent) -> Option<(&str, &str)> {
    let folder = std::path::Path::new(service.profile.as_deref()?)
        .file_name()?
        .to_str()?;
    let id = service.payload.get("id")?.as_str()?;
    (!service.off_the_record && crate::import_readers::extensions::is_extension_id(id))
        .then_some((folder, id))
}

fn install_notice_window(
    state: &ardia_state::BrowserState,
    folder: &str,
) -> Option<(WindowId, ProfileId)> {
    state.focus_order.iter().find_map(|id| {
        let window = state.window(id.as_str())?;
        (window.kind.has_tabs()
            && !window.profile_id.is_incognito()
            && crate::reconcile::canonical_profile_folder(state, &window.profile_id) == folder)
            .then(|| (id.clone(), window.profile_id.clone()))
    })
}

const MAX_CRX_INSTALLS: usize = 4;
const INSTALL_NOTICE_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(200);

struct CrxInstallSlot(Arc<AtomicUsize>);

impl CrxInstallSlot {
    fn reserve(active: Arc<AtomicUsize>) -> Option<Self> {
        active
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
                (count < MAX_CRX_INSTALLS).then_some(count + 1)
            })
            .ok()?;
        Some(Self(active))
    }
}

impl Drop for CrxInstallSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

static SIDE_PANEL_OPENS: AtomicU64 = AtomicU64::new(0);

pub const POPUP_SIZE: (f32, f32) = (25.0, 25.0);

#[derive(Clone, Debug, PartialEq)]
pub struct SidePanelCard {
    pub url: String,
    pub engine_tab: EngineTabId,
    pub owners: std::collections::HashSet<TabId>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SidePanelEntry {
    pub extension_id: String,
    pub engine_tab: Option<EngineTabId>,
    pub tab: Option<TabId>,
    pub hidden: bool,
    pub shown_tabs: std::collections::HashSet<TabId>,
    pub closed_tabs: std::collections::HashSet<TabId>,
    pub cards: Vec<SidePanelCard>,
    pub synced_for: Option<TabId>,
    pub sync_queued: bool,
    pub opened: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PopupEntry {
    pub extension_id: String,
    pub name: String,
    pub engine_tab: EngineTabId,
    pub opened_on: TabId,
    pub size: (f32, f32),
    pub content_scale: Option<f32>,
    pub sized: bool,
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn image_of(url: &str) -> Option<Arc<gpui::Image>> {
    url.starts_with("data:")
        .then(|| encoded_data_uri(url))
        .flatten()
}

pub fn parse_list(reply: &Value, private: bool) -> Vec<ExtensionItem> {
    parse_rows(reply, private, |row| {
        image_of(&text(row, "actionIcon")).or_else(|| image_of(&text(row, "icon")))
    })
}

fn parse_rows(
    reply: &Value,
    private: bool,
    icon: impl Fn(&Value) -> Option<Arc<gpui::Image>>,
) -> Vec<ExtensionItem> {
    icons::rows(reply)
        .iter()
        .filter_map(|row| {
            let id = text(row, "id");
            if id.is_empty() || (private && !flag(row, "incognito")) {
                return None;
            }
            let icon = icon(row);
            Some(ExtensionItem {
                name: Some(text(row, "name"))
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| id.clone()),
                id,
                icon,
                enabled: flag(row, "enabled"),
                pinned: flag(row, "pinned"),
                pinned_index: row
                    .get("pinnedIndex")
                    .and_then(Value::as_u64)
                    .and_then(|index| u32::try_from(index).ok()),
                has_action: row
                    .get("hasAction")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                action_title: text(row, "actionTitle"),
                badge: String::new(),
                badge_color: None,
                badge_text_color: None,
                action_enabled: true,
                may_modify: flag(row, "mayModify"),
                options_url: Some(text(row, "optionsUrl")).filter(|url| !url.is_empty()),
                from_web_store: ExtensionInstallSource::from_engine_row(row)
                    == ExtensionInstallSource::WebStore,
                side_panel: !text(row, "sidePanel").is_empty(),
            })
        })
        .collect()
}

pub fn with_action_states(
    items: &[ExtensionItem],
    states: &ExtensionActionStates,
) -> Vec<ExtensionItem> {
    merge_actions(items, states, |_, uri| image_of(uri))
}

fn merge_actions(
    items: &[ExtensionItem],
    states: &ExtensionActionStates,
    icon: impl Fn(&str, &str) -> Option<Arc<gpui::Image>>,
) -> Vec<ExtensionItem> {
    items
        .iter()
        .map(|item| {
            let mut item = item.clone();
            if let Some(state) = states.get(&item.id) {
                if !state.title.is_empty() {
                    item.action_title = state.title.clone();
                }
                item.badge = ardia_state::extension_rules::badge_text(&state.badge_text);
                item.badge_color = state.badge_color.clone();
                item.badge_text_color = state.badge_text_color.clone();
                item.action_enabled = state.enabled;
                if let Some(icon) = state.icon.as_deref().and_then(|uri| icon(&item.id, uri)) {
                    item.icon = Some(icon);
                }
            }
            item
        })
        .collect()
}

fn popup_url(states: &ExtensionActionStates, extension_id: &str) -> Option<String> {
    let popup = states.get(extension_id)?.popup.as_ref()?;
    let url = popup
        .as_str()
        .map(str::to_owned)
        .or_else(|| popup.get("url").and_then(Value::as_str).map(str::to_owned))?;
    url.starts_with("chrome-extension://").then_some(url)
}

pub(crate) struct ExtensionLoad {
    request: Arc<()>,
    stage: ExtensionLoadStage,
}

#[derive(Clone, Copy)]
enum ExtensionLoadStage {
    Listing { refresh: bool },
    ReadingManifests,
}

impl crate::coordinator::Bridge {
    fn clear_profile_action_states(
        &mut self,
        state: &ardia_state::BrowserState,
        profile: &ProfileId,
    ) {
        for (id, runtime) in &mut self.tab_runtime {
            if let Some(tab) = state.tab(id.as_str())
                && (tab.profile_id == *profile
                    || (tab.profile_id.is_incognito()
                        && tab.profile_id.incognito_original() == *profile))
            {
                runtime.action_states = None;
            }
        }
    }

    fn clear_action_states(&mut self) {
        for runtime in self.tab_runtime.values_mut() {
            runtime.action_states = None;
        }
    }

    fn discard_install_notice(&mut self, folder: &str, id: &str) {
        if let Some(notices) = self.extension_install_notices.get_mut(folder) {
            notices.retain(|notice| notice.get().id != id);
            if notices.is_empty() {
                self.extension_install_notices.remove(folder);
            }
        }
    }

    pub(crate) fn begin_extension_load(
        &mut self,
        profile: &ProfileId,
        refresh: bool,
    ) -> Option<Arc<()>> {
        if let Some(load) = self.extension_loads.get_mut(profile) {
            match &mut load.stage {
                ExtensionLoadStage::Listing { refresh: again } => {
                    *again |= refresh;
                    return None;
                }
                ExtensionLoadStage::ReadingManifests if !refresh => return None,
                ExtensionLoadStage::ReadingManifests => {}
            }
        }
        let request = Arc::new(());
        self.extension_loads.insert(
            profile.clone(),
            ExtensionLoad {
                request: request.clone(),
                stage: ExtensionLoadStage::Listing { refresh: false },
            },
        );
        Some(request)
    }

    fn advance_extension_load(&mut self, profile: &ProfileId, request: &Arc<()>) -> Option<bool> {
        let load = self.extension_loads.get_mut(profile)?;
        let ExtensionLoadStage::Listing { refresh } = load.stage else {
            return None;
        };
        if !Arc::ptr_eq(&load.request, request) {
            return None;
        }
        if refresh {
            self.extension_loads.remove(profile);
        } else {
            load.stage = ExtensionLoadStage::ReadingManifests;
        }
        Some(refresh)
    }

    pub(crate) fn finish_extension_load(&mut self, profile: &ProfileId, request: &Arc<()>) -> bool {
        let matches = self.extension_loads.get(profile).is_some_and(|load| {
            Arc::ptr_eq(&load.request, request)
                && matches!(load.stage, ExtensionLoadStage::ReadingManifests)
        });
        if matches {
            self.extension_loads.remove(profile);
        }
        matches
    }

    fn is_latest_extension_load(&self, profile: &ProfileId, request: &Arc<()>) -> bool {
        self.extension_loads
            .get(profile)
            .is_some_and(|load| Arc::ptr_eq(&load.request, request))
    }

    pub(crate) fn forget_extension_load(&mut self, profile: &ProfileId) {
        self.extension_watched.remove(profile);
        self.extension_loads.remove(profile);
        if self.extension_lists.remove(profile).is_some() {
            self.extension_lists_revision = self.extension_lists_revision.wrapping_add(1);
        }
        self.new_tab_pages.forget_extension_list(profile);
    }
}

impl AppCoordinator {
    pub(crate) fn extension_profile(&self, window: &WindowId) -> Option<(ProfileId, bool)> {
        let state = self.store.snapshot();
        let profile = state.window(window.as_str())?.profile_id.clone();
        if profile.is_incognito() {
            Some((profile.incognito_original(), true))
        } else {
            Some((profile, false))
        }
    }

    fn shown_tab(&self, window: &WindowId) -> Option<TabId> {
        self.store
            .snapshot()
            .active_tab(window.as_str())
            .map(|tab| tab.id.clone())
    }

    pub(crate) fn extension_list(&self, window: &WindowId) -> ExtensionList {
        let shown = self.shown_tab(window);
        let profile = self.extension_profile(window).map(|(profile, _)| profile);
        let cached = self.bridge.lock().toolbar_snapshots.get(window).cloned();
        match cached {
            Some((tab, list)) if tab == shown && list.loaded && list.profile == profile => list,
            Some((_, list)) => {
                self.schedule_snapshot(window);
                list
            }
            None => {
                self.schedule_snapshot(window);
                ExtensionList {
                    profile,
                    loaded: false,
                    items: Arc::default(),
                }
            }
        }
    }

    fn schedule_snapshot(&self, window: &WindowId) {
        if !self.bridge.lock().snapshots_pending.insert(window.clone()) {
            return;
        }
        let window = window.clone();
        self.post(move |coordinator| coordinator.rebuild_snapshot(&window));
    }

    fn refresh_snapshots(&self) {
        let windows: Vec<WindowId> = self
            .bridge
            .lock()
            .toolbar_snapshots
            .keys()
            .cloned()
            .collect();
        for window in windows {
            self.schedule_snapshot(&window);
        }
    }

    fn rebuild_snapshot(&self, window: &WindowId) {
        self.bridge.lock().snapshots_pending.remove(window);
        if self.store.snapshot().window(window.as_str()).is_none() {
            self.bridge.lock().toolbar_snapshots.remove(window);
            return;
        }
        let shown = self.shown_tab(window);
        let list = self.build_extension_list(window, shown.as_ref());
        let changed = {
            let mut bridge = self.bridge.lock();
            let changed = bridge
                .toolbar_snapshots
                .get(window)
                .is_none_or(|(tab, known)| *tab != shown || *known != list);
            if list.loaded || !bridge.toolbar_snapshots.contains_key(window) {
                bridge
                    .toolbar_snapshots
                    .insert(window.clone(), (shown, list));
            }
            changed
        };
        if changed {
            self.signal.emit(HostTopics::EXTENSIONS);
        }
    }

    fn build_extension_list(&self, window: &WindowId, shown: Option<&TabId>) -> ExtensionList {
        let Some((profile, private)) = self.extension_profile(window) else {
            return ExtensionList::default();
        };
        let cached = self.bridge.lock().extension_lists.get(&profile).cloned();
        let Some(items) = cached else {
            self.fetch_extensions(&profile);
            return ExtensionList {
                profile: Some(profile),
                loaded: false,
                items: Arc::default(),
            };
        };
        let visible: Vec<ExtensionItem> = items
            .iter()
            .filter(|(_, incognito)| !private || *incognito)
            .map(|(item, _)| item.clone())
            .collect();
        let states = shown
            .map(|tab| self.tab_action_states(tab, &visible))
            .unwrap_or_default();
        ExtensionList {
            profile: Some(profile),
            loaded: true,
            items: Arc::new(states.merge(&visible)),
        }
    }

    pub(crate) fn fetch_extensions(&self, profile: &ProfileId) {
        self.load_extensions(profile, false);
    }

    fn reload_extensions(&self, profile: &ProfileId) {
        self.load_extensions(profile, true);
    }

    fn load_extensions(&self, profile: &ProfileId, refresh: bool) {
        let (Some(engine), Some(dir)) = (self.engine(), self.service_profile_dir(profile)) else {
            return;
        };
        let (request, watch) = {
            let mut bridge = self.bridge.lock();
            let Some(request) = bridge.begin_extension_load(profile, refresh) else {
                return;
            };
            (request, bridge.extension_watched.insert(profile.clone()))
        };
        let services = Services::new(engine.as_ref(), &dir);
        if watch {
            let watching = services.extensions().watch_actions();
            self.spawn(async move {
                if let Err(problem) = watching.await {
                    log::debug!("extension actions aren't watched: {problem}");
                }
            });
        }
        let expected_folder =
            crate::reconcile::canonical_profile_folder(&self.store().snapshot(), profile);
        let expected_gen = self.bridge.lock().profile_generation(profile);
        let reply = services.extensions().list_summary();
        if !profile.is_incognito()
            && EXTENSIONS_LOAD_REPORTED
                .lock()
                .insert(profile.as_str().to_owned())
        {
            let default_profile =
                self.store().snapshot().settings.default_profile_id == profile.as_str();
            let data_dir = self.config.data_dir.clone();
            let profile = profile.clone();
            self.report_in_background(services.extensions().load_health(), move |health| {
                let consent = crate::counted::token();
                let change = data_dir.as_deref().map(|dir| {
                    with_load_health(dir, |book| {
                        let valid = ardia_telemetry::consent::still_valid(consent.as_ref());
                        book.exchange(profile.as_str(), &health, consent.as_ref(), valid)
                    })
                });
                note_extensions_loaded(
                    &health,
                    default_profile,
                    change.unwrap_or_default(),
                    consent.as_ref(),
                );
            });
        }
        let me = self.weak();
        let profile = profile.clone();
        let profile_dir = dir;
        let executor = self.background_executor.get().cloned();
        self.spawn(async move {
            let listed = reply.await;
            let parsed = match &listed {
                Ok(value) => icons::parse(executor.as_ref(), value).await,
                Err(_) => Vec::new(),
            };
            let Some(me) = me.upgrade() else {
                return;
            };
            let current_state = me.store().snapshot();
            if !current_state.profiles.contains_key(&profile)
                || crate::reconcile::canonical_profile_folder(&current_state, &profile)
                    != expected_folder
                || me.bridge.lock().profile_generation(&profile) != expected_gen
                || !me
                    .bridge
                    .lock()
                    .is_latest_extension_load(&profile, &request)
            {
                return;
            }
            let items = match &listed {
                Ok(value) => {
                    note_extensions_installed(&profile, &parsed);
                    let private = icons::ids_with_flag(value, "incognito");
                    parsed
                        .into_iter()
                        .map(|item| {
                            let incognito = private.contains(&item.id);
                            (item, incognito)
                        })
                        .collect()
                }
                Err(problem) => {
                    log::warn!("the extensions of {profile} didn't load: {problem}");
                    Vec::new()
                }
            };
            {
                let mut bridge = me.bridge.lock();
                let Some(refresh) = bridge.advance_extension_load(&profile, &request) else {
                    return;
                };
                if refresh {
                    drop(bridge);
                    me.reload_extensions(&profile);
                    return;
                }
                bridge.extension_lists.insert(profile.clone(), items);
                bridge.extension_lists_revision = bridge.extension_lists_revision.wrapping_add(1);
                bridge.clear_profile_action_states(&current_state, &profile);
            }
            me.read_new_tab_list(&profile, listed.ok(), profile_dir, request);
            me.password_app_lists_changed();
            me.refresh_snapshots();
            if Self::PRELOAD_MENU_EXTENSIONS {
                me.wake();
            }
        });
    }

    pub(crate) fn extension_installed(&self, service: &ardia_engine::ServiceEvent) {
        let Some((profile, id)) = install_notice_identity(service) else {
            return;
        };
        let Some(name) = service.payload.get("name").and_then(Value::as_str) else {
            return;
        };
        let name: String = name
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(128)
            .collect();
        if name.is_empty() {
            return;
        }
        let state = self.store.snapshot();
        if !state.profiles.keys().any(|id| {
            !id.is_incognito() && crate::reconcile::canonical_profile_folder(&state, id) == profile
        }) {
            return;
        }
        self.extensions_changed(Some(profile));
        let mut bridge = self.bridge.lock();
        bridge.discard_install_notice(profile, id);
        if let Some((window, _)) = install_notice_window(&state, profile) {
            drop(bridge);
            self.show_extension_install_notice(window, &name);
            return;
        }
        let notices = bridge
            .extension_install_notices
            .entry(profile.to_owned())
            .or_default();
        if notices.len() == ardia_state::windows::MAX_TOASTS {
            notices.pop_front();
        }
        notices.push_back(crate::counted::Counted::new(ExtensionInstallNotice {
            id: id.to_owned(),
            name,
            lookup: None,
        }));
    }

    pub(crate) fn extension_install_invalidated(&self, service: &ardia_engine::ServiceEvent) {
        let Some((folder, id)) = install_notice_identity(service) else {
            return;
        };
        let mut bridge = self.bridge.lock();
        if service.payload.get("reason").and_then(Value::as_str) == Some("update") {
            if let Some(notice) = bridge
                .extension_install_notices
                .get_mut(folder)
                .and_then(|notices| notices.iter_mut().find(|notice| notice.get().id == id))
            {
                notice.get_mut().lookup = None;
            }
        } else {
            bridge.discard_install_notice(folder, id);
        }
    }

    fn show_extension_install_notice(&self, window: WindowId, name: &str) {
        self.notify_window(
            window,
            ardia_state::windows::ToastKind::Info,
            format!("{name} installed"),
        );
        ardia_telemetry::counts::count("extension_install_toasts");
    }

    pub(crate) fn show_extension_install_notices(&self, state: &ardia_state::BrowserState) {
        let folders: Vec<_> = self
            .bridge
            .lock()
            .extension_install_notices
            .keys()
            .cloned()
            .collect();
        for folder in folders {
            let Some((_, profile)) = install_notice_window(state, &folder) else {
                continue;
            };
            let (Some(engine), Some(dir)) = (self.engine(), self.service_profile_dir(&profile))
            else {
                continue;
            };
            let lookup = Arc::new(());
            {
                let mut bridge = self.bridge.lock();
                let Some(notices) = bridge.extension_install_notices.get_mut(&folder) else {
                    continue;
                };
                let mut fresh = false;
                for notice in notices
                    .iter_mut()
                    .filter(|notice| notice.get().lookup.is_none())
                {
                    notice.get_mut().lookup = Some(lookup.clone());
                    fresh = true;
                }
                if !fresh {
                    continue;
                }
            }
            let watching = Services::new(engine.as_ref(), &dir)
                .extensions()
                .watch_actions();
            let me = self.weak();
            self.spawn(async move {
                let _ = watching.await;
                let mut result = Services::new(engine.as_ref(), &dir)
                    .extensions()
                    .list_summary()
                    .await;
                if result.is_err() {
                    let _ = crate::counted::sleep_under(
                        "extension-install-notice",
                        INSTALL_NOTICE_RETRY_DELAY,
                    )
                    .await;
                    if me.strong_count() == 0 {
                        return;
                    }
                    result = Services::new(engine.as_ref(), &dir)
                        .extensions()
                        .list_summary()
                        .await;
                }
                let Some(me) = me.upgrade() else {
                    return;
                };
                if let Ok(value) = result {
                    let enabled = icons::ids_with_flag(&value, "enabled");
                    me.post(move |me| {
                        me.finish_extension_install_notices(&folder, &lookup, Some(enabled));
                    });
                } else {
                    me.finish_extension_install_notices(&folder, &lookup, None);
                }
            });
        }
    }

    fn finish_extension_install_notices(
        &self,
        folder: &str,
        lookup: &Arc<()>,
        enabled: Option<std::collections::HashSet<String>>,
    ) {
        let window = install_notice_window(&self.store.snapshot(), folder).map(|(id, _)| id);
        let mut ready = Vec::new();
        {
            let mut bridge = self.bridge.lock();
            let Some(pending) = bridge.extension_install_notices.get_mut(folder) else {
                return;
            };
            for mut notice in std::mem::take(pending) {
                if notice
                    .get()
                    .lookup
                    .as_ref()
                    .is_some_and(|ticket| Arc::ptr_eq(ticket, lookup))
                {
                    notice.get_mut().lookup = None;
                    if let Some(enabled) = &enabled {
                        if !enabled.contains(&notice.get().id) {
                            continue;
                        }
                        if window.is_some() {
                            ready.push(notice);
                            continue;
                        }
                    }
                }
                pending.push_back(notice);
            }
            if pending.is_empty() {
                bridge.extension_install_notices.remove(folder);
            }
        }
        if let Some(window) = window {
            for notice in ready {
                notice
                    .run(|notice| self.show_extension_install_notice(window.clone(), &notice.name));
            }
        }
    }

    pub(crate) fn extension_actions_changed(&self) {
        self.extension_actions_changed_at(std::time::Instant::now());
    }

    fn extension_actions_changed_at(&self, now: std::time::Instant) {
        let coalesce = std::time::Duration::from_millis(150);
        let plan = {
            let mut bridge = self.bridge.lock();
            bridge.clear_action_states();
            if bridge.toolbar_snapshots.is_empty() {
                return;
            }
            bridge.action_refresh.request(now, coalesce)
        };
        match plan {
            ActionRefreshPlan::Coalesced => {}
            ActionRefreshPlan::Schedule { wait, generation } => {
                if !self.later_under(
                    "ardia-extension-actions",
                    crate::counted::token(),
                    wait,
                    move |me| me.flush_extension_actions_changed(generation),
                ) {
                    self.flush_extension_actions_changed(generation);
                }
            }
            ActionRefreshPlan::Immediate => {
                ardia_telemetry::counts::count("extension_action_refreshes");
                self.refresh_snapshots();
            }
        }
    }

    fn flush_extension_actions_changed(&self, generation: u64) {
        let should_refresh = {
            let mut bridge = self.bridge.lock();
            if !bridge
                .action_refresh
                .take_scheduled(generation, std::time::Instant::now())
            {
                return;
            }
            bridge.clear_action_states();
            !bridge.toolbar_snapshots.is_empty()
        };
        if should_refresh {
            ardia_telemetry::counts::count("extension_action_refreshes");
            self.refresh_snapshots();
        }
    }

    pub(crate) fn pin_extension(&self, window: &WindowId, extension_id: &str, pinned: bool) {
        let Some((profile, _)) = self.extension_profile(window) else {
            return;
        };
        let (Some(engine), Some(dir)) = (self.engine(), self.service_profile_dir(&profile)) else {
            return;
        };
        if let Some(items) = self.bridge.lock().extension_lists.get_mut(&profile) {
            let next = items
                .iter()
                .filter_map(|(item, _)| item.pinned_index)
                .max()
                .map_or(0, |last| last + 1);
            if let Some((item, _)) = items.iter_mut().find(|(item, _)| item.id == extension_id) {
                item.pinned = pinned;
                item.pinned_index = pinned.then_some(next);
            }
        }
        self.refresh_snapshots();
        let reply = Services::new(engine.as_ref(), &dir)
            .extensions()
            .configure(extension_id, json!({ "pinned": pinned }));
        let me = self.weak();
        let id = extension_id.to_owned();
        self.spawn(async move {
            let configured = reply.await;
            let Some(me) = me.upgrade() else {
                return;
            };
            if let Err(problem) = configured {
                log::warn!(
                    "{id} couldn't be {}: {problem}",
                    if pinned { "pinned" } else { "unpinned" }
                );
            }
            {
                let mut bridge = me.bridge.lock();
                if bridge.extension_lists.remove(&profile).is_some() {
                    bridge.extension_lists_revision =
                        bridge.extension_lists_revision.wrapping_add(1);
                }
            }
            me.reload_extensions(&profile);
        });
    }

    pub(crate) fn run_extension_action(&self, tab: &TabId, extension_id: &str) {
        let Some(window) = self.window_of(tab) else {
            return;
        };
        let same = self
            .bridge
            .lock()
            .popups
            .get(&window)
            .is_some_and(|popup| popup.extension_id == extension_id);
        self.close_popup(&window);
        if same {
            return;
        }
        let Some(engine_tab) =
            self.extension_action_tab(tab, || PendingExtension::Action(extension_id.to_owned()))
        else {
            return;
        };
        let Some(engine) = self.engine() else {
            return;
        };
        match engine.execute_extension_action(engine_tab, extension_id) {
            Ok(result) if result == "popup" => {
                self.open_extension_popup(&window, tab, extension_id)
            }
            Ok(result) if result == "sidePanel" => {
                self.flip_side_panel_on(&window, Some(tab.clone()), extension_id)
            }
            Ok(result) if result == "none" => {}
            Ok(result) => log::debug!("{extension_id} answered its click with {result}"),
            Err(problem) => log::warn!("{tab} couldn't run {extension_id}: {problem}"),
        }
    }

    pub(crate) fn open_extension_popup(&self, window: &WindowId, tab: &TabId, extension_id: &str) {
        let (Some(engine_tab), Some(engine), Some(engine_window), Some(profile)) = (
            self.engine_tab(tab),
            self.engine(),
            self.engine_window(window),
            self.engine_profile_of(tab),
        ) else {
            return;
        };
        let ids = [extension_id.to_owned()];
        let states = engine
            .extension_action_states(engine_tab, &ids)
            .unwrap_or_default();
        if self
            .store
            .snapshot()
            .window(window.as_str())
            .is_some_and(|w| w.profile_id.is_incognito())
        {
            ardia_telemetry::counts::count("private_window_extension_opens");
        }
        let Some(url) = popup_url(&states, extension_id) else {
            log::debug!("{extension_id} has no popup on {tab}");
            return;
        };
        if self.shown_tab(window).as_ref() != Some(tab) {
            return;
        }
        let opened = match engine.open_extension_view(
            engine_window,
            engine_tab,
            &url,
            profile,
            ExtensionViewKind::Popup,
        ) {
            Ok(Some(opened)) => opened,
            Ok(None) => return,
            Err(problem) => {
                log::warn!("the popup of {extension_id} didn't open: {problem}");
                return;
            }
        };
        let name = self
            .extension_profile(window)
            .and_then(|(profile, _)| {
                self.bridge
                    .lock()
                    .extension_lists
                    .get(&profile)
                    .and_then(|items| items.iter().find(|(item, _)| item.id == extension_id))
                    .map(|(item, _)| item.name.clone())
            })
            .unwrap_or_else(|| extension_id.to_owned());
        if let Some(chrome) = self
            .store
            .snapshot()
            .window(window.as_str())
            .map(|w| w.chrome.clone())
        {
            if chrome.command_bar.open {
                self.dispatch_quietly(ardia_state::Action::SetCommandBar {
                    window: window.clone(),
                    state: ardia_state::windows::CommandBarState::default(),
                });
            }
            if chrome.popover.is_some() {
                self.dispatch_quietly(ardia_state::Action::SetPopover {
                    window: window.clone(),
                    popover: None,
                });
            }
        }
        {
            let mut bridge = self.bridge.lock();
            bridge.popup_tabs.insert(opened, window.clone());
            bridge.popups.insert(
                window.clone(),
                PopupEntry {
                    extension_id: extension_id.to_owned(),
                    name,
                    engine_tab: opened,
                    opened_on: tab.clone(),
                    size: POPUP_SIZE,
                    content_scale: None,
                    sized: false,
                },
            );
            bridge.mirror_escape_facts(window);
        }
        if self.hands_out_page_views()
            && let (Some(side), Ok(view)) = (self.side(), engine.native_view_handle(opened))
        {
            side.borrow_mut().views.insert(opened, view);
        }
        self.signal.emit(HostTopics::EXTENSIONS);
    }

    pub(crate) fn popup_view(&self, window: &WindowId) -> Option<ExtensionPopupView> {
        let entry = self.bridge.lock().popups.get(window).cloned()?;
        if self.shown_tab(window).as_ref() != Some(&entry.opened_on) {
            self.defer_popup_close(window, entry.engine_tab);
            return None;
        }
        let view = self.side().and_then(|side| {
            side.borrow()
                .views
                .get(&entry.engine_tab)
                .map(ardia_engine::NativeView::handle)
        });
        Some(ExtensionPopupView {
            extension_id: entry.extension_id,
            name: entry.name,
            view,
            size: entry.size,
            content_scale: entry.content_scale,
            sized: entry.sized,
        })
    }

    pub(crate) fn close_popup(&self, window: &WindowId) {
        let Some(entry) = ({
            let mut bridge = self.bridge.lock();
            let entry = bridge.popups.remove(window);
            bridge.mirror_escape_facts(window);
            entry
        }) else {
            return;
        };
        self.bridge.lock().popup_tabs.remove(&entry.engine_tab);
        if let Some(side) = self.side() {
            let view = side.borrow_mut().views.remove(&entry.engine_tab);
            drop(view);
        }
        if let Some(engine) = self.engine()
            && let Err(problem) = engine.tab_command(entry.engine_tab, TabCommand::CloseNow)
        {
            log::debug!(
                "the popup of {} was already gone: {problem}",
                entry.extension_id
            );
        }
        self.signal.emit(HostTopics::EXTENSIONS);
    }

    pub(crate) fn uninstall_extension(&self, window: &WindowId, extension_id: &str) {
        let Some((profile, _)) = self.extension_profile(window) else {
            return;
        };
        let (Some(engine), Some(dir)) = (self.engine(), self.service_profile_dir(&profile)) else {
            return;
        };
        let open = self
            .bridge
            .lock()
            .popups
            .iter()
            .filter(|(_, popup)| popup.extension_id == extension_id)
            .map(|(window, _)| window.clone())
            .collect::<Vec<_>>();
        for window in open {
            self.close_popup(&window);
        }
        let panels: Vec<WindowId> = self
            .bridge
            .lock()
            .side_panels
            .iter()
            .filter(|(_, panel)| panel.extension_id == extension_id)
            .map(|(window, _)| window.clone())
            .collect();
        for window in panels {
            self.shut_side_panel(&window);
        }
        let reply = Services::new(engine.as_ref(), &dir)
            .extensions()
            .uninstall(extension_id);
        let me = self.weak();
        let id = extension_id.to_owned();
        self.spawn(async move {
            let removed = reply.await;
            let Some(me) = me.upgrade() else {
                return;
            };
            if let Err(problem) = removed {
                log::warn!("{id} couldn't be removed: {problem}");
            }
            {
                let mut bridge = me.bridge.lock();
                if bridge.extension_lists.remove(&profile).is_some() {
                    bridge.extension_lists_revision =
                        bridge.extension_lists_revision.wrapping_add(1);
                }
            }
            me.reload_extensions(&profile);
        });
    }

    pub(crate) fn reorder_extension(&self, window: &WindowId, extension_id: &str, to: usize) {
        if self
            .store
            .snapshot()
            .window(window.as_str())
            .is_none_or(|w| w.profile_id.is_incognito())
        {
            return;
        }
        let Some((profile, _)) = self.extension_profile(window) else {
            return;
        };
        let (Some(engine), Some(dir)) = (self.engine(), self.service_profile_dir(&profile)) else {
            return;
        };
        let moved = {
            let mut bridge = self.bridge.lock();
            let Some(items) = bridge.extension_lists.get_mut(&profile) else {
                return;
            };
            let mut shown: Vec<(String, Option<u32>)> = items
                .iter()
                .filter(|(item, _)| item.enabled && item.pinned)
                .map(|(item, _)| (item.id.clone(), item.pinned_index))
                .collect();
            shown.sort_by_key(|(_, index)| index.unwrap_or(u32::MAX));
            let Some((slots, pinned_index)) =
                ardia_ui::host_data::moved_toolbar_order(&shown, extension_id, to)
            else {
                return;
            };
            for (item, _) in items.iter_mut() {
                if let Some((_, slot)) = slots.iter().find(|(id, _)| *id == item.id) {
                    item.pinned_index = Some(*slot);
                }
            }
            pinned_index
        };
        self.refresh_snapshots();
        let reply = Services::new(engine.as_ref(), &dir)
            .extensions()
            .configure(extension_id, json!({ "pinnedIndex": moved }));
        let me = self.weak();
        let id = extension_id.to_owned();
        self.spawn(async move {
            let configured = reply.await;
            let Some(me) = me.upgrade() else {
                return;
            };
            if let Err(problem) = configured {
                log::warn!("{id} couldn't move: {problem}");
                let mut bridge = me.bridge.lock();
                if bridge.extension_lists.remove(&profile).is_some() {
                    bridge.extension_lists_revision =
                        bridge.extension_lists_revision.wrapping_add(1);
                }
                drop(bridge);
                me.reload_extensions(&profile);
            }
        });
    }

    fn flip_side_panel_on(&self, window: &WindowId, page: Option<TabId>, extension_id: &str) {
        let stale = self
            .bridge
            .lock()
            .side_panels
            .get(window)
            .is_some_and(|panel| panel.extension_id == extension_id && panel.synced_for != page);
        if stale {
            self.sync_side_panel_on(window, page.clone());
        }
        let showing = self
            .bridge
            .lock()
            .side_panels
            .get(window)
            .is_some_and(|panel| panel.extension_id == extension_id && !panel.hidden);
        let shown_page = self
            .panel_page(window)
            .filter(|shown| page.as_ref() != Some(shown));
        if showing {
            self.close_side_panel_on(window, page);
            if shown_page.is_some() {
                self.close_side_panel_on(window, shown_page);
            }
        } else {
            self.open_side_panel(window, page, extension_id);
            if let Some(shown) = shown_page
                && let Some(entry) = self.bridge.lock().side_panels.get_mut(window)
            {
                entry.closed_tabs.remove(&shown);
            }
        }
    }

    pub(crate) fn side_panel_requested(&self, tab: Option<EngineTabId>, panel: &Value) {
        let Some(window) = tab
            .and_then(|tab| self.state_tab(tab))
            .and_then(|tab| self.window_of(&tab))
        else {
            return;
        };
        let extension_id = text(panel, "extensionId");
        if extension_id.is_empty() {
            return;
        }
        if flag(panel, "open") {
            self.open_side_panel(&window, self.panel_page(&window), &extension_id);
        } else if self
            .bridge
            .lock()
            .side_panels
            .get(&window)
            .is_some_and(|entry| entry.extension_id == extension_id)
        {
            self.shut_side_panel(&window);
        }
    }

    fn panel_page(&self, window: &WindowId) -> Option<TabId> {
        let state = self.store.snapshot();
        state
            .shown_peek(window.as_str())
            .map(|peek| peek.tab_id.clone())
            .or_else(|| state.active_tab(window.as_str()).map(|tab| tab.id.clone()))
    }

    fn open_side_panel(&self, window: &WindowId, page: Option<TabId>, extension_id: &str) {
        let reopening = self
            .bridge
            .lock()
            .side_panels
            .get(window)
            .is_none_or(|panel| panel.extension_id != extension_id);
        if reopening {
            self.shut_side_panel(window);
            self.bridge.lock().side_panels.insert(
                window.clone(),
                SidePanelEntry {
                    extension_id: extension_id.to_owned(),
                    hidden: true,
                    ..SidePanelEntry::default()
                },
            );
        }
        if let Some(entry) = self.bridge.lock().side_panels.get_mut(window) {
            if let Some(tab) = &page {
                entry.closed_tabs.remove(tab);
            }
            entry.opened = SIDE_PANEL_OPENS.fetch_add(1, Ordering::Relaxed) + 1;
        }
        self.sync_side_panel_on(window, page);
    }

    pub(crate) fn close_side_panel_on_tab(&self, window: &WindowId) {
        self.close_side_panel_on(window, self.panel_page(window));
    }

    fn close_side_panel_on(&self, window: &WindowId, tab: Option<TabId>) {
        let others = {
            let state = self.store.snapshot();
            let mut bridge = self.bridge.lock();
            let Some(entry) = bridge.side_panels.get_mut(window) else {
                return;
            };
            let Some(tab) = tab.or_else(|| entry.tab.clone()) else {
                drop(bridge);
                self.shut_side_panel(window);
                return;
            };
            entry.shown_tabs.remove(&tab);
            entry.closed_tabs.insert(tab);
            entry.shown_tabs.iter().any(|id| {
                state
                    .tab(id.as_str())
                    .is_some_and(|t| &t.window_id == window)
            })
        };
        if others {
            self.hide_side_panel(window);
        } else {
            self.shut_side_panel(window);
        }
    }

    fn hide_side_panel(&self, window: &WindowId) {
        let changed = self
            .bridge
            .lock()
            .side_panels
            .get_mut(window)
            .is_some_and(|entry| !std::mem::replace(&mut entry.hidden, true));
        if changed {
            self.signal.emit(HostTopics::EXTENSIONS);
        }
    }

    fn sync_side_panel(&self, window: &WindowId) {
        self.sync_side_panel_on(window, self.panel_page(window));
    }

    fn sync_side_panel_on(&self, window: &WindowId, page: Option<TabId>) {
        let Some((extension_id, closed)) = ({
            let mut bridge = self.bridge.lock();
            bridge.side_panels.get_mut(window).map(|entry| {
                entry.synced_for = page.clone();
                (
                    entry.extension_id.clone(),
                    page.as_ref().is_some_and(|t| entry.closed_tabs.contains(t)),
                )
            })
        }) else {
            return;
        };
        if closed {
            self.hide_side_panel(window);
            return;
        }
        let Some(tab) = page else {
            return;
        };
        let (Some(engine_tab), Some(engine), Some(engine_window), Some(profile)) = (
            self.engine_tab(&tab),
            self.engine(),
            self.engine_window(window),
            self.engine_profile_of(&tab),
        ) else {
            return;
        };
        let url = match engine.side_panel_url(engine_tab, &extension_id) {
            Ok(Some(url)) if url.starts_with("chrome-extension://") => Some(url),
            Ok(_) => None,
            Err(problem) => {
                log::warn!("the side panel of {extension_id} isn't available: {problem}");
                None
            }
        };
        let Some(url) = url else {
            log::debug!("{extension_id} has no side panel on {tab}");
            let none_left = {
                let mut bridge = self.bridge.lock();
                bridge.side_panels.get_mut(window).is_some_and(|entry| {
                    entry.shown_tabs.remove(&tab);
                    entry.cards.is_empty()
                })
            };
            if none_left {
                self.shut_side_panel(window);
            } else {
                self.hide_side_panel(window);
            }
            return;
        };
        let (warm, kept_for_tab) = self
            .bridge
            .lock()
            .side_panels
            .get(window)
            .and_then(|entry| {
                let card = entry.cards.iter().find(|card| card.url == url)?;
                let switched_back = entry.tab.as_ref() != Some(&tab) && card.owners.contains(&tab);
                Some((Some(card.engine_tab), switched_back))
            })
            .unwrap_or((None, false));
        if kept_for_tab {
            ardia_telemetry::counts::count("side_panels_kept_on_switch");
        }
        let opened = match warm {
            Some(opened) => opened,
            None => match engine.open_extension_view(
                engine_window,
                engine_tab,
                &url,
                profile,
                ExtensionViewKind::SidePanel,
            ) {
                Ok(Some(opened)) => {
                    if self.hands_out_page_views()
                        && let (Some(side), Ok(view)) =
                            (self.side(), engine.native_view_handle(opened))
                    {
                        side.borrow_mut().views.insert(opened, view);
                    }
                    self.bridge.lock().popup_tabs.insert(opened, window.clone());
                    opened
                }
                Ok(None) => return,
                Err(problem) => {
                    log::warn!("the side panel of {extension_id} didn't open: {problem}");
                    return;
                }
            },
        };
        let dropped = {
            let state = self.store.snapshot();
            let mut bridge = self.bridge.lock();
            let Some(entry) = bridge.side_panels.get_mut(window) else {
                return;
            };
            entry.shown_tabs.insert(tab.clone());
            if !entry.cards.iter().any(|card| card.engine_tab == opened) {
                entry.cards.push(SidePanelCard {
                    url,
                    engine_tab: opened,
                    owners: Default::default(),
                });
            }
            for card in &mut entry.cards {
                card.owners.remove(&tab);
                if card.engine_tab == opened {
                    card.owners.insert(tab.clone());
                }
            }
            let live = |id: &TabId| {
                state
                    .tab(id.as_str())
                    .is_some_and(|t| &t.window_id == window)
            };
            let closed = entry.closed_tabs.clone();
            let mut dropped = Vec::new();
            entry.cards.retain(|card| {
                let kept = card.engine_tab == opened
                    || card
                        .owners
                        .iter()
                        .any(|id| live(id) && !closed.contains(id));
                if !kept {
                    dropped.push(card.engine_tab);
                }
                kept
            });
            entry.engine_tab = Some(opened);
            entry.tab = Some(tab);
            entry.hidden = false;
            for gone in &dropped {
                bridge.popup_tabs.remove(gone);
            }
            dropped
        };
        for gone in dropped {
            self.close_panel_view(gone);
        }
        self.signal.emit(HostTopics::EXTENSIONS);
    }

    fn close_panel_view(&self, engine_tab: EngineTabId) {
        if let Some(side) = self.side() {
            let view = side.borrow_mut().views.remove(&engine_tab);
            drop(view);
        }
        if let Some(engine) = self.engine()
            && let Err(problem) = engine.tab_command(engine_tab, TabCommand::CloseNow)
        {
            log::debug!("the side panel was already gone: {problem}");
        }
    }

    pub(crate) fn shut_side_panel(&self, window: &WindowId) {
        let Some(entry) = self.bridge.lock().side_panels.remove(window) else {
            return;
        };
        for card in &entry.cards {
            self.bridge.lock().popup_tabs.remove(&card.engine_tab);
            self.close_panel_view(card.engine_tab);
        }
        self.signal.emit(HostTopics::EXTENSIONS);
    }

    pub(crate) fn side_panel_wanted(&self, window: &WindowId) -> bool {
        self.bridge.lock().side_panels.contains_key(window)
    }

    pub(crate) fn side_panel_view(
        &self,
        window: &WindowId,
    ) -> Option<ardia_ui::host_data::SidePanelView> {
        let page = self.panel_page(window);
        let stale = self
            .bridge
            .lock()
            .side_panels
            .get(window)
            .is_some_and(|entry| entry.synced_for != page && !entry.sync_queued);
        if stale {
            if let Some(entry) = self.bridge.lock().side_panels.get_mut(window) {
                entry.sync_queued = true;
            }
            let window = window.clone();
            self.post(move |me| {
                if let Some(entry) = me.bridge.lock().side_panels.get_mut(&window) {
                    entry.sync_queued = false;
                }
                me.sync_side_panel(&window);
            });
        }
        let entry = self
            .bridge
            .lock()
            .side_panels
            .get(window)
            .filter(|entry| !entry.hidden && entry.engine_tab.is_some())
            .cloned()?;
        let raw = self.extension_profile(window).and_then(|(profile, _)| {
            self.bridge
                .lock()
                .extension_lists
                .get(&profile)
                .and_then(|items| {
                    items
                        .iter()
                        .find(|(item, _)| item.id == entry.extension_id)
                        .map(|(item, _)| item.clone())
                })
        });
        let item = raw.as_ref();
        let title = item
            .map(|item| {
                if item.action_title.is_empty() {
                    item.name.clone()
                } else {
                    item.action_title.clone()
                }
            })
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| "Extension".to_owned());
        let view = entry.engine_tab.and_then(|engine_tab| {
            self.side().and_then(|side| {
                side.borrow()
                    .views
                    .get(&engine_tab)
                    .map(ardia_engine::NativeView::handle)
            })
        });
        Some(ardia_ui::host_data::SidePanelView {
            extension_id: entry.extension_id,
            title,
            icon: item.and_then(|item| item.icon.clone()),
            view,
            opened: entry.opened,
        })
    }

    pub(crate) fn install_prompt_for(
        &self,
        window: &WindowId,
    ) -> Option<ardia_ui::host_data::ExtensionInstallView> {
        let state = self.store.snapshot();
        let prompt = {
            let bridge = self.bridge.lock();
            bridge.prompts.held().find_map(|event| {
                let ardia_engine::EngineEvent::ExtensionInstallPrompt { tab, prompt, .. } = event
                else {
                    return None;
                };
                let owner = match tab {
                    Some(tab) => bridge
                        .tabs
                        .by_right(tab)
                        .and_then(|id| state.tab(id.as_str()))
                        .map(|tab| &tab.window_id),
                    None => state.focus_order.first(),
                };
                (owner == Some(window)).then(|| prompt.clone())
            })?
        };
        let icon = self.install_icon(&prompt.request_id, &prompt.icon);
        Some(ardia_ui::host_data::ExtensionInstallView {
            request_id: prompt.request_id,
            name: prompt.name,
            kind: prompt.kind,
            icon,
            permissions: prompt.permissions,
        })
    }

    pub(crate) fn install_icon(&self, request_id: &str, uri: &str) -> Option<Arc<gpui::Image>> {
        if !uri.starts_with("data:") {
            return None;
        }
        match prepared_data_uri(uri) {
            PreparedImage::Ready(image) => return Some(image),
            PreparedImage::Unreadable => return None,
            PreparedImage::Pending => {}
        }
        if !self
            .bridge
            .lock()
            .install_icons
            .insert(request_id.to_owned())
        {
            return None;
        }
        let owned = uri.to_owned();
        let prepared = crate::counted::prepare_in_background(
            self.background_executor.get(),
            "extension-install-icon",
            move || encoded_data_uri(&owned).is_some(),
        );
        let me = self.weak();
        let request = request_id.to_owned();
        self.spawn(async move {
            let _ = prepared.await;
            let Some(me) = me.upgrade() else {
                return;
            };
            let held = {
                let mut bridge = me.bridge.lock();
                bridge.install_icons.remove(&request);
                bridge
                    .prompts
                    .holds(&ardia_engine::PromptKey::ExtensionInstall(request))
            };
            if held {
                me.signal.emit(HostTopics::EXTENSIONS);
            }
        });
        None
    }

    pub(crate) fn drop_tab_held_prompts(&self, tab: EngineTabId) {
        let dropped = self.bridge.lock().prompts.forget_engine_tab(tab);
        self.decline_held_app_links(dropped.external_apps);
        if !dropped.installs.is_empty() {
            if let Some(engine) = self.engine() {
                for request_id in &dropped.installs {
                    if let Err(problem) = engine.resolve_extension_install(request_id, false) {
                        log::debug!(
                            "the cancelled extension install prompt was already gone: {problem}"
                        );
                    }
                }
            }
            self.signal.emit(HostTopics::EXTENSIONS);
        }
        if dropped.cast {
            self.signal.emit(HostTopics::CAST);
        }
        if dropped.page {
            self.signal.emit(HostTopics::PAGE);
        }
    }

    pub(crate) fn install_dropped_crx(&self, window: &WindowId, path: &str) {
        let Some((profile, false)) = self.extension_profile(window) else {
            return;
        };
        self.stage_crx_install(&profile, None, path);
    }

    fn stage_crx_install(&self, profile: &ProfileId, tab: Option<EngineTabId>, path: &str) {
        let (Some(_), Some(dir), Some(data)) = (
            self.engine(),
            self.service_profile_dir(profile),
            self.config.data_dir.clone(),
        ) else {
            return;
        };
        let active = self.bridge.lock().crx_installs.clone();
        let Some(slot) = CrxInstallSlot::reserve(active) else {
            ardia_telemetry::counts::count("dropped_crx_refused");
            self.notify(
                ardia_state::windows::ToastKind::Error,
                "Too many extension installs. Finish one and try again.".to_owned(),
            );
            return;
        };
        let source = std::path::PathBuf::from(path);
        let profile = profile.clone();
        let me = self.weak();
        let token = crate::counted::token();
        let posted = token.clone();
        let started = crate::counted::thread_under("crx-staging", token, move || {
            let staged =
                stage_dropped_crx(&source, &data.join(DROPPED_CRX_FOLDER), MAX_DROPPED_CRX)
                    .map(|file| (file, slot));
            if staged.is_err() {
                ardia_telemetry::counts::count("dropped_crx_refused");
            }
            if let Some(me) = me.upgrade() {
                me.post_under(posted, move |me| {
                    me.install_staged_crx(staged, &profile, &dir, tab)
                });
            }
        });
        if let Err(problem) = started {
            self.notify(
                ardia_state::windows::ToastKind::Error,
                format!("Couldn't add the extension: {problem}"),
            );
        }
    }

    pub(crate) fn reclaim_dropped_crx_at_launch(&self) {
        let Some(data) = self.config.data_dir.clone() else {
            return;
        };
        let started =
            crate::counted::thread_under("crx-reclaim", crate::counted::token(), move || {
                match reclaim_dropped_crx_staging(&data.join(DROPPED_CRX_FOLDER)) {
                    Ok(reclaimed) => ardia_telemetry::counts::add(
                        "dropped_crx_staging_reclaimed",
                        reclaimed as u64,
                    ),
                    Err(problem) => {
                        log::warn!("abandoned staged extensions weren't reclaimed: {problem}")
                    }
                }
            });
        if let Err(problem) = started {
            log::warn!("abandoned staged extensions weren't reclaimed: {problem}");
        }
    }

    fn page_drop_target(&self, tab: EngineTabId) -> Option<(ProfileId, i32)> {
        let info = self.engine()?.tab_info(tab).ok()?;
        if info.closed || info.tab_id <= 0 {
            return None;
        }
        match self.profile_owner(info.profile?)?.owner {
            crate::maps::ProfileOwner::Regular(profile) => Some((profile, info.tab_id)),
            crate::maps::ProfileOwner::Private(_) => None,
        }
    }

    pub(crate) fn install_crx_dropped_on_page(&self, tab: Option<EngineTabId>, paths: &[String]) {
        let Some(tab) = tab else {
            return;
        };
        let Some((profile, _)) = self.page_drop_target(tab) else {
            return;
        };
        if paths.len() > 16 || paths.iter().map(String::len).sum::<usize>() > 128 * 1024 {
            ardia_telemetry::counts::count("dropped_crx_refused");
            return;
        }
        let paths = ardia_ui::host_data::looks_like_crx_paths(paths);
        if paths.is_empty() {
            return;
        }
        let me = self.weak();
        let carried = crate::counted::carried();
        let _ = std::thread::Builder::new()
            .name("ardia-crx-drop-check".into())
            .spawn(move || {
                let _counting = carried.enter();
                let verified = ardia_ui::host_data::crx_paths(&paths);
                if verified.is_empty() {
                    return;
                }
                if let Some(me) = me.upgrade() {
                    me.post(move |app| {
                        for path in verified {
                            ardia_telemetry::counts::count("dropped_crx_from_pages");
                            app.stage_crx_install(&profile, Some(tab), &path);
                        }
                    });
                }
            });
    }

    fn install_staged_crx(
        &self,
        staged: std::io::Result<(StagedCrx, CrxInstallSlot)>,
        profile: &ProfileId,
        dir: &str,
        tab: Option<EngineTabId>,
    ) {
        let staged = match staged {
            Ok(staged) => staged,
            Err(problem) => {
                self.notify(
                    ardia_state::windows::ToastKind::Error,
                    format!("Couldn't add the extension: {problem}"),
                );
                return;
            }
        };
        let Some(engine) = self.engine() else {
            return;
        };
        let tab_id = if let Some(tab) = tab {
            let Some((owner, tab_id)) = self.page_drop_target(tab) else {
                return;
            };
            if &owner != profile {
                return;
            }
            Some(tab_id)
        } else {
            None
        };
        let (staged, slot) = staged;
        let folder = dir.to_owned();
        let reply = Services::new(engine.as_ref(), dir)
            .extensions()
            .install_crx(&staged.file.to_string_lossy(), tab_id);
        let me = self.weak();
        self.spawn(async move {
            let installed = reply.await;
            drop((staged, slot));
            let Some(me) = me.upgrade() else {
                return;
            };
            match installed {
                Ok(result) if result["canceled"].as_bool() == Some(true) => {}
                Ok(_) => me.extensions_changed(Some(&folder)),
                Err(problem) => me.notify(
                    ardia_state::windows::ToastKind::Error,
                    format!("Couldn't add the extension: {problem}"),
                ),
            }
        });
    }

    pub(crate) fn answer_install(&self, request_id: &str, accepted: bool) {
        if let Some(engine) = self.engine()
            && let Err(problem) = engine.resolve_extension_install(request_id, accepted)
        {
            log::warn!("the extension install answer didn't reach the engine: {problem}");
        }
        self.bridge
            .lock()
            .prompts
            .release(&ardia_engine::PromptKey::ExtensionInstall(
                request_id.to_owned(),
            ));
        self.signal.emit(HostTopics::EXTENSIONS);
        if accepted {
            self.extensions_changed(None);
        }
    }

    pub(crate) fn is_popup_tab(&self, tab: EngineTabId) -> bool {
        self.bridge.lock().popup_tabs.contains_key(&tab)
    }

    pub(crate) fn popup_tab_gone(&self, tab: EngineTabId) {
        let window = self.bridge.lock().popup_tabs.remove(&tab);
        let Some(window) = window else {
            return;
        };
        let removed = {
            let mut bridge = self.bridge.lock();
            let popup = match bridge.popups.get(&window) {
                Some(entry) if entry.engine_tab == tab => bridge.popups.remove(&window).is_some(),
                _ => false,
            };
            bridge.mirror_escape_facts(&window);
            let panel = match bridge.side_panels.get_mut(&window) {
                Some(entry) if entry.cards.iter().any(|card| card.engine_tab == tab) => {
                    entry.cards.retain(|card| card.engine_tab != tab);
                    if entry.engine_tab == Some(tab) {
                        entry.engine_tab = None;
                        entry.hidden = true;
                    }
                    if entry.cards.is_empty() {
                        bridge.side_panels.remove(&window);
                    }
                    true
                }
                _ => false,
            };
            popup || panel
        };
        if let Some(side) = self.side() {
            let view = side.borrow_mut().views.remove(&tab);
            drop(view);
        }
        if removed {
            self.signal.emit(HostTopics::EXTENSIONS);
        }
    }

    pub(crate) fn popup_resized(
        &self,
        tab: EngineTabId,
        width: f64,
        height: f64,
        content_scale: Option<f64>,
    ) {
        let changed = {
            let mut bridge = self.bridge.lock();
            let Some(window) = bridge.popup_tabs.get(&tab).cloned() else {
                return;
            };
            match bridge.popups.get_mut(&window) {
                Some(entry) if width.is_finite() && height.is_finite() => {
                    entry.size = (width as f32, height as f32);
                    entry.content_scale = content_scale.map(|scale| scale as f32);
                    entry.sized = true;
                    true
                }
                _ => false,
            }
        };
        if changed {
            self.signal.emit(HostTopics::EXTENSIONS);
        }
    }
}

static EXTENSIONS_LOAD_REPORTED: parking_lot::Mutex<std::collections::BTreeSet<String>> =
    parking_lot::Mutex::new(std::collections::BTreeSet::new());

static EXTENSIONS_KNOWN: parking_lot::Mutex<
    std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
> = parking_lot::Mutex::new(std::collections::BTreeMap::new());

const EXTENSION_DISABLE_REASONS: [(&str, &str); 9] = [
    ("user", "disabled_user"),
    ("permissions", "disabled_permissions"),
    ("corrupted", "disabled_corrupted"),
    ("developer", "disabled_developer"),
    ("unsupported", "disabled_unsupported"),
    ("policy", "disabled_policy"),
    ("external", "disabled_external"),
    ("reload", "disabled_reload"),
    ("other", "disabled_other"),
];

const ICLOUD_PASSWORDS_IDS: [&str; 2] = [
    "pejdijmoenmkgeppbflobdenhhabjlaj",
    "mfbcdcnpokpoajjciilocoachedjkima",
];

pub const LOAD_HEALTH_DOC: &str = "extensions-load-health.json";
const LOAD_HEALTH_VERSION: u64 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LastLoad {
    pub dropped: u64,
    pub enabled: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadChange {
    pub dropped_new: u64,
    pub enabled_last_launch: i64,
}

impl Default for LoadChange {
    fn default() -> Self {
        load_change(None, 0)
    }
}

pub fn load_change(last: Option<LastLoad>, dropped: u64) -> LoadChange {
    match last {
        Some(last) => LoadChange {
            dropped_new: dropped.saturating_sub(last.dropped),
            enabled_last_launch: i64::try_from(last.enabled).unwrap_or(i64::MAX),
        },
        None => LoadChange {
            dropped_new: 0,
            enabled_last_launch: -1,
        },
    }
}

fn saved_count(value: Option<&Value>) -> Option<u64> {
    let number = value?.as_f64()?;
    (number >= 0.0 && number.fract() == 0.0 && number <= 9_007_199_254_740_991.0)
        .then_some(number as u64)
}

fn health_count(value: Option<&Value>) -> u64 {
    value.and_then(Value::as_u64).unwrap_or(0)
}

#[derive(Debug, Default, PartialEq)]
pub struct LastLoads {
    pub consent: Option<String>,
    pub loads: std::collections::BTreeMap<String, LastLoad>,
}

pub fn parse_last_loads(json: Option<&str>) -> LastLoads {
    let mut out = LastLoads::default();
    let Some(doc) = json.and_then(|json| serde_json::from_str::<Value>(json).ok()) else {
        return out;
    };
    let Some(fields) = doc.as_object() else {
        return out;
    };
    let version = match fields.get("version") {
        None => 0,
        Some(stamp) => match saved_count(Some(stamp)) {
            Some(version) => version,
            None => return out,
        },
    };
    if version > LOAD_HEALTH_VERSION {
        return out;
    }
    let consent = if version == 1 {
        None
    } else {
        fields.get("consent")
    };
    let Some(consent) = consent
        .and_then(Value::as_str)
        .filter(|consent| !consent.is_empty())
    else {
        return out;
    };
    out.consent = Some(consent.to_owned());
    if let Some(profiles) = fields.get("profiles").and_then(Value::as_object) {
        for (profile, value) in profiles {
            let (Some(dropped), Some(enabled)) = (
                saved_count(value.get("dropped")),
                saved_count(value.get("enabled")),
            ) else {
                continue;
            };
            out.loads
                .insert(profile.clone(), LastLoad { dropped, enabled });
        }
    }
    out
}

pub struct LoadHealthBook {
    path: std::path::PathBuf,
    saved: Option<LastLoads>,
}

impl LoadHealthBook {
    pub fn at(dir: &std::path::Path) -> LoadHealthBook {
        LoadHealthBook {
            path: dir.join(LOAD_HEALTH_DOC),
            saved: None,
        }
    }

    fn saved(&mut self) -> &mut LastLoads {
        let path = &self.path;
        self.saved
            .get_or_insert_with(|| parse_last_loads(std::fs::read_to_string(path).ok().as_deref()))
    }

    pub fn last_load(
        &mut self,
        profile: &str,
        consent: Option<&ardia_telemetry::Consent>,
        valid: bool,
    ) -> Option<LastLoad> {
        let consent = consent.filter(|_| valid)?;
        let saved = self.saved();
        (saved.consent.as_deref() == Some(consent.epoch()))
            .then(|| saved.loads.get(profile).copied())
            .flatten()
    }

    pub fn remember(
        &mut self,
        profile: &str,
        load: LastLoad,
        consent: Option<&ardia_telemetry::Consent>,
        valid: bool,
    ) {
        let Some(consent) = consent.filter(|_| valid) else {
            return;
        };
        let saved = self.saved();
        if saved.consent.as_deref() != Some(consent.epoch()) {
            saved.consent = Some(consent.epoch().to_owned());
            saved.loads.clear();
        }
        saved.loads.insert(profile.to_owned(), load);
        let profiles: serde_json::Map<String, Value> = saved
            .loads
            .iter()
            .map(|(profile, load)| {
                (
                    profile.clone(),
                    json!({"dropped": load.dropped, "enabled": load.enabled}),
                )
            })
            .collect();
        let doc = json!({"consent": consent.epoch(), "profiles": profiles, "version": LOAD_HEALTH_VERSION});
        let result = self.save(&doc, consent);
        if !matches!(result, Ok(true)) {
            self.saved = None;
        }
        if let Err(problem) = result {
            log::debug!("the extensions load health baseline wasn't saved: {problem}");
        }
    }

    fn save(&self, doc: &Value, consent: &ardia_telemetry::Consent) -> std::io::Result<bool> {
        use std::io::Write as _;

        let staged = self
            .path
            .with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
        let mut file = std::fs::File::create_new(&staged)?;
        let written = file.write_all(doc.to_string().as_bytes());
        drop(file);
        let result = written.and_then(|()| {
            let mut committed = Ok(false);
            ardia_telemetry::consent::counted(Some(consent), || {
                committed = std::fs::rename(&staged, &self.path).map(|()| true);
            });
            committed
        });
        if !matches!(result, Ok(true)) {
            let _ = std::fs::remove_file(staged);
        }
        result
    }

    pub fn exchange(
        &mut self,
        profile: &str,
        health: &Value,
        consent: Option<&ardia_telemetry::Consent>,
        valid: bool,
    ) -> LoadChange {
        let dropped = health_count(health.get("dropped"));
        let enabled = health_count(health.get("enabled"));
        let change = load_change(self.last_load(profile, consent, valid), dropped);
        self.remember(profile, LastLoad { dropped, enabled }, consent, valid);
        change
    }
}

fn with_load_health<R>(dir: &std::path::Path, run: impl FnOnce(&mut LoadHealthBook) -> R) -> R {
    static BOOKS: parking_lot::Mutex<
        std::collections::BTreeMap<std::path::PathBuf, LoadHealthBook>,
    > = parking_lot::Mutex::new(std::collections::BTreeMap::new());
    let mut books = BOOKS.lock();
    let book = books
        .entry(dir.to_path_buf())
        .or_insert_with(|| LoadHealthBook::at(dir));
    run(book)
}

fn note_extensions_loaded(
    health: &Value,
    default_profile: bool,
    change: LoadChange,
    consent: Option<&ardia_telemetry::Consent>,
) {
    let count = |value: Option<&Value>| health_count(value);
    let mut props = serde_json::Map::new();
    props.insert(
        "profile_kind".into(),
        json!(if default_profile { "default" } else { "other" }),
    );
    props.insert("dropped".into(), json!(count(health.get("dropped"))));
    props.insert("enabled".into(), json!(count(health.get("enabled"))));
    props.insert("dropped_new".into(), json!(change.dropped_new));
    props.insert(
        "enabled_last_launch".into(),
        json!(change.enabled_last_launch),
    );
    for (reason, field) in EXTENSION_DISABLE_REASONS {
        props.insert(
            field.into(),
            json!(count(health.pointer(&format!("/disabled/{reason}")))),
        );
    }
    ardia_telemetry::capture_for("extensions_loaded", props, consent);
}

fn note_extensions_installed(profile: &ProfileId, listed: &[ExtensionItem]) {
    let ids: std::collections::BTreeSet<String> =
        listed.iter().map(|item| item.id.clone()).collect();
    let before = EXTENSIONS_KNOWN
        .lock()
        .insert(profile.as_str().to_owned(), ids.clone());
    let Some(before) = before else {
        return;
    };
    for id in ids.difference(&before) {
        let mut props = serde_json::Map::new();
        if ICLOUD_PASSWORDS_IDS.contains(&id.as_str()) {
            props.insert("icloud_passwords".into(), json!(true));
            props.insert(
                "apple_helper_allowed".into(),
                json!(crate::webkit::passkeys::entitled()),
            );
        }
        ardia_telemetry::capture("extension_installed", props);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_listing_finishes_while_profile_health_is_pending() {
        let _scope = ardia_telemetry::scope::isolated();
        let world = crate::tab_lifecycle::tests::World::new(0);
        let profile = ProfileId::new("held-extension-health");
        world
            .app
            .store()
            .dispatch(ardia_state::Action::CreateProfileAs {
                id: profile.clone(),
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .unwrap();
        world
            .engine
            .set_service_handler("ac_extensions_load_health", |_, _| {
                Ok(json!({"enabled": 1, "dropped": 0}))
            });
        world
            .engine
            .set_service_handler("ac_extensions_list", |_, _| {
                Ok(json!({"extensions": [{"id": "a".repeat(32), "name": "Sample"}]}))
            });
        let gate = world.engine.gate();
        gate.hold_services(&["ac_extensions_load_health"]);
        assert!(world.app.resolve_profile(&profile).is_some());
        world.app.fetch_extensions(&profile);
        world.app.poll_parked();
        assert_eq!(gate.held().len(), 1);
        assert_eq!(
            world.app.bridge.lock().extension_lists[&profile][0].0.name,
            "Sample"
        );
        assert_eq!(gate.release_all(), 1);
        world.app.poll_parked();
    }

    fn queued_extension_confirmation(enabled: Option<bool>, retry_succeeds: Option<bool>) {
        use ardia_state::actions::Action;
        use ardia_state::windows::WindowKind;

        let world = crate::tab_lifecycle::tests::World::new(0);
        let profile = world
            .app
            .store()
            .dispatch(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .unwrap();
        let state = world.app.store().snapshot();
        let folder = crate::reconcile::canonical_profile_folder(&state, &profile);
        let event = ardia_engine::ServiceEvent {
            topic: "extensionInstalled".into(),
            profile: Some(format!("/chromium/{folder}")),
            off_the_record: false,
            payload: json!({"id": "b".repeat(32), "name": "Work extension"}),
        };
        world.app.extension_installed(&event);
        world.app.extension_installed(&event);
        let pending = world.app.bridge.lock().extension_install_notices[&folder].len();
        assert_eq!(pending, 1);
        let lookup_fails = Arc::new(std::sync::atomic::AtomicBool::new(retry_succeeds.is_some()));
        let lookup_fails_in_handler = lookup_fails.clone();
        world
            .engine
            .set_service_handler("ac_extensions_list", move |_, _| {
                if lookup_fails_in_handler.load(Ordering::Relaxed) {
                    return Err(ardia_engine::EngineError::Cancelled);
                }
                let extensions = enabled
                    .into_iter()
                    .map(|enabled| {
                        json!({
                            "id": "b".repeat(32),
                            "name": "Work extension",
                            "enabled": enabled,
                        })
                    })
                    .collect::<Vec<_>>();
                Ok(json!({"extensions": extensions}))
            });
        let window = world
            .app
            .store()
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: Some(profile),
                url: None,
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        world.pump();
        if let Some(retry_succeeds) = retry_succeeds {
            let state = world.app.store().snapshot();
            assert!(
                state
                    .window(window.as_str())
                    .unwrap()
                    .chrome
                    .toasts
                    .is_empty()
            );
            lookup_fails.store(!retry_succeeds, Ordering::Relaxed);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                world.app.poll_parked();
                if retry_succeeds {
                    world.pump();
                }
                let state = world.app.store().snapshot();
                let pending = world
                    .app
                    .bridge
                    .lock()
                    .extension_install_notices
                    .get(&folder)
                    .is_some_and(|notices| {
                        notices.iter().all(|notice| notice.get().lookup.is_none())
                    });
                let has_toast = !state
                    .window(window.as_str())
                    .unwrap()
                    .chrome
                    .toasts
                    .is_empty();
                if pending || has_toast {
                    assert_eq!(has_toast, retry_succeeds);
                    break;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "extension lookup retry did not finish"
                );
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            if !retry_succeeds {
                assert_eq!(
                    world.app.bridge.lock().extension_install_notices[&folder].len(),
                    1
                );
                lookup_fails.store(false, Ordering::Relaxed);
                world
                    .app
                    .show_extension_install_notices(&world.app.store().snapshot());
                world.pump();
            }
        }
        let state = world.app.store().snapshot();
        let toasts = &state.window(window.as_str()).unwrap().chrome.toasts;
        if enabled == Some(true) {
            assert_eq!(toasts.len(), 1);
            assert_eq!(toasts[0].message, "Work extension installed");
        } else {
            assert!(toasts.is_empty());
        }
        assert!(world.app.bridge.lock().extension_install_notices.is_empty());
    }

    #[test]
    fn extension_confirmation_waits_for_the_installing_profiles_window() {
        queued_extension_confirmation(Some(true), None);
    }

    #[test]
    fn queued_extension_confirmation_is_discarded_if_disabled_or_removed() {
        queued_extension_confirmation(Some(false), None);
        queued_extension_confirmation(None, None);
    }

    #[test]
    fn queued_extension_confirmation_survives_a_failed_lookup() {
        queued_extension_confirmation(Some(true), Some(false));
    }

    #[test]
    fn queued_extension_confirmation_retries_without_a_window_change() {
        queued_extension_confirmation(Some(true), Some(true));
    }

    fn extension_confirmation_with_held_list() -> (
        crate::tab_lifecycle::tests::World,
        WindowId,
        ardia_engine::ServiceEvent,
    ) {
        let world = crate::tab_lifecycle::tests::World::new(0);
        let profile = world
            .app
            .store()
            .dispatch(ardia_state::actions::Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .unwrap();
        let folder =
            crate::reconcile::canonical_profile_folder(&world.app.store().snapshot(), &profile);
        let id = "b".repeat(32);
        let installed = ardia_engine::ServiceEvent {
            topic: "extensionInstalled".into(),
            profile: Some(format!("/chromium/{folder}")),
            off_the_record: false,
            payload: json!({"id": id, "name": "Original extension"}),
        };
        world.app.extension_installed(&installed);
        world.engine.set_service_handler("ac_extensions_list", move |_, _| {
            Ok(json!({"extensions": [{"id": id, "name": "Original extension", "enabled": true}]}))
        });
        world.engine.gate().hold_services(&["ac_extensions_list"]);
        let window = world
            .app
            .store()
            .dispatch(ardia_state::actions::Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: Some(profile),
                url: None,
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        (world, window, installed)
    }

    #[test]
    fn queued_extension_confirmation_ignores_an_enabled_snapshot_after_invalidation() {
        let (world, window, installed) = extension_confirmation_with_held_list();
        world.pump();
        assert!(!world.engine.gate().held().is_empty());
        world.engine.emit(ardia_engine::EngineEvent::Service(
            ardia_engine::ServiceEvent {
                topic: "extensionInstallInvalidated".into(),
                profile: installed.profile,
                off_the_record: false,
                payload: json!({"id": installed.payload["id"]}),
            },
        ));
        world.engine.gate().stop_holding();
        assert_ne!(world.engine.gate().release_all(), 0);
        world.app.poll_parked();
        world.pump();
        assert!(
            world
                .app
                .store()
                .snapshot()
                .window(window.as_str())
                .unwrap()
                .chrome
                .toasts
                .is_empty()
        );
    }

    #[test]
    fn extension_update_preserves_queued_confirmation() {
        let (world, window, installed) = extension_confirmation_with_held_list();
        world.engine.emit(ardia_engine::EngineEvent::Service(
            ardia_engine::ServiceEvent {
                topic: "extensionInstallInvalidated".into(),
                profile: installed.profile,
                off_the_record: false,
                payload: json!({"id": installed.payload["id"], "reason": "update"}),
            },
        ));
        world.pump();
        world.engine.gate().stop_holding();
        world.engine.gate().release_all();
        world.app.poll_parked();
        world.pump();
        let state = world.app.store().snapshot();
        let toasts = &state.window(window.as_str()).unwrap().chrome.toasts;
        assert_eq!(toasts.len(), 1);
        assert_eq!(toasts[0].message, "Original extension installed");
    }

    #[test]
    fn extension_update_rechecks_an_in_flight_confirmation() {
        let (world, window, installed) = extension_confirmation_with_held_list();
        world.pump();
        assert!(!world.engine.gate().held().is_empty());
        let id = installed.payload["id"].clone();
        world.engine.set_service_handler("ac_extensions_list", move |_, _| {
            Ok(json!({"extensions": [{"id": installed.payload["id"], "name": "Original extension", "enabled": false}]}))
        });
        world.engine.emit(ardia_engine::EngineEvent::Service(
            ardia_engine::ServiceEvent {
                topic: "extensionInstallInvalidated".into(),
                profile: installed.profile,
                off_the_record: false,
                payload: json!({"id": id, "reason": "update"}),
            },
        ));
        assert_ne!(world.engine.gate().release_all(), 0);
        world.app.poll_parked();
        world.pump();
        let state = world.app.store().snapshot();
        assert!(
            state
                .window(window.as_str())
                .unwrap()
                .chrome
                .toasts
                .is_empty()
        );
        assert!(!world.engine.gate().held().is_empty());

        world.engine.gate().stop_holding();
        assert_ne!(world.engine.gate().release_all(), 0);
        world.app.poll_parked();
        world.pump();
        let state = world.app.store().snapshot();
        assert!(
            state
                .window(window.as_str())
                .unwrap()
                .chrome
                .toasts
                .is_empty()
        );
        assert!(world.app.bridge.lock().extension_install_notices.is_empty());
    }

    #[test]
    fn a_reinstall_supersedes_a_queued_or_in_flight_confirmation() {
        for in_flight in [false, true] {
            let (world, window, mut installed) = extension_confirmation_with_held_list();
            if in_flight {
                world.pump();
                assert!(!world.engine.gate().held().is_empty());
            }
            installed.payload["name"] = json!("Reinstalled extension");
            world.app.extension_installed(&installed);
            world.engine.gate().stop_holding();
            world.engine.gate().release_all();
            world.app.poll_parked();
            world.pump();
            let state = world.app.store().snapshot();
            let toasts = &state.window(window.as_str()).unwrap().chrome.toasts;
            assert_eq!(toasts.len(), 1);
            assert_eq!(toasts[0].message, "Reinstalled extension installed");
        }
    }

    #[test]
    fn extension_install_event_shows_a_toast_only_for_its_regular_profile() {
        let world = crate::tab_lifecycle::tests::World::new(0);
        let window = world.app.window_of(&world.front).unwrap();
        let state = world.app.store().snapshot();
        let profile = &state.window(window.as_str()).unwrap().profile_id;
        let folder = crate::reconcile::canonical_profile_folder(&state, profile);
        let profile_path = format!("/chromium/{folder}");
        let id = "a".repeat(32);
        let send = |profile: &str, id: &str, name: &str, private: bool| {
            let payload = json!({
                "profile": profile,
                "id": id,
                "name": name,
                "offTheRecord": private,
            });
            let event =
                ardia_engine::abi::decode_service_event("extensionInstalled", &payload.to_string());
            world
                .app
                .apply_counted_events(vec![crate::counted::Counted::new(event)]);
        };
        let toasts = || {
            world
                .app
                .store()
                .snapshot()
                .window(window.as_str())
                .unwrap()
                .chrome
                .toasts
                .clone()
        };
        assert!(toasts().is_empty());
        send("/chromium/Profile other", &id, "Other extension", false);
        send(&profile_path, &id, "Private extension", true);
        send(&profile_path, "../bad", "Malformed extension", false);
        send(&profile_path, &id, "\n\t", false);
        assert!(toasts().is_empty());

        send(&profile_path, &id, "  Sample\n Extension ", false);
        let toasts = toasts();
        assert_eq!(toasts.len(), 1);
        let toast = &toasts[0];
        assert_eq!(toast.message, "Sample Extension installed");
        assert_eq!(toast.kind, ardia_state::windows::ToastKind::Info);
        assert!(toast.expires_at.is_some());
    }

    #[test]
    fn a_late_extension_reply_leaves_the_reopened_profiles_request_pending() {
        let mut bridge = crate::coordinator::Bridge::default();
        let profile = ProfileId::new("work");
        let old = bridge.begin_extension_load(&profile, false).unwrap();
        assert_eq!(bridge.advance_extension_load(&profile, &old), Some(false));

        bridge.forget_extension_load(&profile);
        let current = bridge.begin_extension_load(&profile, false).unwrap();
        assert_eq!(bridge.advance_extension_load(&profile, &old), None);
        assert!(!bridge.finish_extension_load(&profile, &old));
        assert_eq!(
            bridge.advance_extension_load(&profile, &current),
            Some(false)
        );
        assert!(!bridge.finish_extension_load(&profile, &old));
        assert!(bridge.finish_extension_load(&profile, &current));
    }

    #[test]
    fn new_tab_demand_coalesces_through_manifest_read_and_refresh_can_replace_it() {
        let mut bridge = crate::coordinator::Bridge::default();
        let profile = ProfileId::new("work");
        let first = bridge.begin_extension_load(&profile, false).unwrap();
        assert!(bridge.begin_extension_load(&profile, false).is_none());
        assert_eq!(bridge.advance_extension_load(&profile, &first), Some(false));
        assert!(bridge.begin_extension_load(&profile, false).is_none());

        let refresh = bridge.begin_extension_load(&profile, true).unwrap();
        assert!(!bridge.finish_extension_load(&profile, &first));
        assert!(bridge.begin_extension_load(&profile, false).is_none());
        assert_eq!(
            bridge.advance_extension_load(&profile, &refresh),
            Some(false)
        );
        assert!(bridge.finish_extension_load(&profile, &refresh));
        assert!(bridge.begin_extension_load(&profile, false).is_some());
    }

    #[test]
    fn registry_changes_during_the_list_request_skip_stale_manifest_reads() {
        let mut bridge = crate::coordinator::Bridge::default();
        let profile = ProfileId::new("work");
        let listed = bridge.begin_extension_load(&profile, false).unwrap();
        assert!(bridge.begin_extension_load(&profile, true).is_none());
        assert_eq!(bridge.advance_extension_load(&profile, &listed), Some(true));
        assert!(!bridge.finish_extension_load(&profile, &listed));
        assert!(bridge.begin_extension_load(&profile, true).is_some());
    }

    #[test]
    fn a_launch_reports_drops_since_the_last_one_in_its_consent_period_and_what_was_on_then() {
        let dir = tempfile::tempdir().expect("dir");
        let _started = crate::telemetry::test_client::start_isolated(true);
        let period = ardia_telemetry::consent_now();
        let first = json!({"dropped": 3, "enabled": 0});
        let mut book = LoadHealthBook::at(dir.path());
        assert_eq!(
            book.exchange("", &first, period.as_ref(), true),
            LoadChange {
                dropped_new: 0,
                enabled_last_launch: -1
            }
        );
        let mut next_launch = LoadHealthBook::at(dir.path());
        assert_eq!(
            next_launch.exchange(
                "",
                &json!({"dropped": 3, "enabled": 2}),
                period.as_ref(),
                true
            ),
            LoadChange {
                dropped_new: 0,
                enabled_last_launch: 0
            }
        );
        let mut moved = LoadHealthBook::at(dir.path());
        assert_eq!(
            moved.exchange(
                "",
                &json!({"dropped": 7, "enabled": 0}),
                period.as_ref(),
                true
            ),
            LoadChange {
                dropped_new: 4,
                enabled_last_launch: 2
            }
        );
        assert_eq!(
            moved.exchange(
                "other",
                &json!({"dropped": 1, "enabled": 1}),
                period.as_ref(),
                true
            ),
            LoadChange::default()
        );
        let saved: Value = serde_json::from_str(
            &std::fs::read_to_string(dir.path().join(LOAD_HEALTH_DOC)).expect("saved"),
        )
        .expect("json");
        assert_eq!(saved["version"], 2);
        assert_eq!(saved["consent"], period.as_ref().unwrap().epoch());
        assert_eq!(saved["profiles"][""], json!({"dropped": 7, "enabled": 0}));
    }

    #[test]
    fn the_baseline_never_crosses_a_consent_period() {
        let dir = tempfile::tempdir().expect("dir");
        let started = crate::telemetry::test_client::start_isolated(true);
        let shared = ardia_telemetry::consent_now();
        let mut book = LoadHealthBook::at(dir.path());
        book.exchange(
            "",
            &json!({"dropped": 2, "enabled": 5}),
            shared.as_ref(),
            true,
        );
        let saved = std::fs::read(&book.path).unwrap();
        let valid = ardia_telemetry::consent::still_valid(shared.as_ref());
        assert!(valid);
        started
            .client
            .set_sharing(false, ardia_telemetry::SharingSource::Settings, None);
        book.exchange(
            "",
            &json!({"dropped": 9, "enabled": 0}),
            shared.as_ref(),
            valid,
        );
        assert_eq!(std::fs::read(&book.path).unwrap(), saved);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        assert_eq!(
            book.last_load("", shared.as_ref(), true).unwrap().enabled,
            5
        );
        assert_eq!(
            LoadHealthBook::at(dir.path()).exchange(
                "",
                &json!({"dropped": 9, "enabled": 0}),
                None,
                false
            ),
            LoadChange::default()
        );
        assert_eq!(
            LoadHealthBook::at(dir.path()).last_load("", shared.as_ref(), true),
            Some(LastLoad {
                dropped: 2,
                enabled: 5
            }),
            "a launch with sharing off leaves the shared baseline alone"
        );
        assert_eq!(
            LoadHealthBook::at(dir.path()).last_load("", shared.as_ref(), false),
            None,
            "a load whose period ended before it answered reads no baseline"
        );
        started
            .client
            .set_sharing(true, ardia_telemetry::SharingSource::Settings, None);
        let later = ardia_telemetry::consent_now();
        assert_ne!(later, shared);
        assert_eq!(
            LoadHealthBook::at(dir.path()).exchange(
                "",
                &json!({"dropped": 9, "enabled": 0}),
                later.as_ref(),
                true
            ),
            LoadChange::default()
        );
        assert_eq!(
            LoadHealthBook::at(dir.path()).last_load("", shared.as_ref(), true),
            None
        );
    }

    #[test]
    fn saved_baselines_parse_only_in_their_own_versions_and_shapes() {
        assert_eq!(parse_last_loads(None), LastLoads::default());
        assert_eq!(parse_last_loads(Some("not json")), LastLoads::default());
        let v1 =
            r#"{"version": 1, "profiles": {"": {"dropped": 1, "enabled": 1}}, "consent": "x"}"#;
        assert_eq!(parse_last_loads(Some(v1)), LastLoads::default());
        let newer = r#"{"version": 3, "consent": "x", "profiles": {}}"#;
        assert_eq!(parse_last_loads(Some(newer)), LastLoads::default());
        let v2 = r#"{"version": 2, "consent": "x", "profiles": {"": {"dropped": 1, "enabled": 4}, "bad": {"dropped": -1, "enabled": 1}, "half": {"dropped": 1.5, "enabled": 1}}}"#;
        let parsed = parse_last_loads(Some(v2));
        assert_eq!(parsed.consent.as_deref(), Some("x"));
        assert_eq!(
            parsed.loads.into_iter().collect::<Vec<_>>(),
            vec![(
                "".to_owned(),
                LastLoad {
                    dropped: 1,
                    enabled: 4
                }
            )]
        );
    }

    #[test]
    fn lists_parse_leniently_and_keep_private_windows_to_allowed_extensions() {
        let reply = json!({"extensions": [
            {"id": "a", "name": "Alpha", "enabled": true, "pinned": true, "pinnedIndex": 2, "incognito": true,
             "icon": "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="},
            {"id": "b", "enabled": false, "pinned": "yes"},
            {"name": "no id"},
            "garbage"
        ]});
        let all = parse_list(&reply, false);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].name, "Alpha");
        assert_eq!(all[0].pinned_index, Some(2));
        assert!(all[0].icon.is_some());
        assert_eq!(all[1].name, "b");
        assert!(!all[1].pinned);
        assert_eq!(parse_list(&reply, true).len(), 1);
        assert!(parse_list(&json!("nonsense"), false).is_empty());
    }

    #[test]
    fn action_states_add_badges_titles_and_popups() {
        let items = vec![ExtensionItem {
            id: "a".into(),
            name: "Alpha".into(),
            ..ExtensionItem::default()
        }];
        let mut states = ExtensionActionStates::new();
        states.insert(
            "a".into(),
            ardia_engine::ExtensionActionState {
                title: "Alpha on this page".into(),
                badge_text: "123.8k".into(),
                popup: Some(json!("chrome-extension://a/popup.html")),
                ..Default::default()
            },
        );
        let merged = with_action_states(&items, &states);
        assert_eq!(merged[0].badge, "124k");
        assert_eq!(merged[0].tooltip(), "Alpha on this page");
        assert_eq!(
            popup_url(&states, "a").as_deref(),
            Some("chrome-extension://a/popup.html")
        );
        states.get_mut("a").unwrap().popup = Some(json!("javascript:alert(1)"));
        assert_eq!(popup_url(&states, "a"), None);
    }

    #[test]
    fn rapid_extension_action_bursts_coalesce_instead_of_refreshing_each_event() {
        let started = crate::telemetry::test_client::start_isolated(true);
        let consent = ardia_telemetry::consent_now();
        let store = Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("ext-coalesce"),
        ));
        let shared: Arc<dyn ardia_engine::BrowserEngine> =
            Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = AppCoordinator::new(store, shared, crate::CoordinatorConfig::default());
        app.start();
        app.pump();
        let window = app.focused_window().expect("a window");
        app.bridge
            .lock()
            .toolbar_snapshots
            .insert(window, (None, ExtensionList::default()));
        ardia_telemetry::counts::take(consent.as_ref());
        let t0 = std::time::Instant::now();
        for offset in 0..20 {
            app.extension_actions_changed_at(t0 + std::time::Duration::from_millis(offset));
        }
        let immediate = ardia_telemetry::counts::take(consent.as_ref())
            .get("extension_action_refreshes")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        assert_eq!(immediate, 1);
        let current_gen = app
            .bridge
            .lock()
            .action_refresh
            .scheduled_generation()
            .expect("coalesced burst should schedule a trailing refresh");
        app.flush_extension_actions_changed(current_gen.wrapping_sub(1));
        assert_eq!(
            app.bridge.lock().action_refresh.scheduled_generation(),
            Some(current_gen),
            "a stale timer callback must not consume a newer burst"
        );
        app.flush_extension_actions_changed(current_gen);
        let trailing = ardia_telemetry::counts::take(consent.as_ref())
            .get("extension_action_refreshes")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        assert_eq!(trailing, 1);
        drop(started);
    }

    fn hold_install_prompt(app: &AppCoordinator, request_id: &str, icon: &str) {
        app.bridge
            .lock()
            .prompts
            .hold(ardia_engine::EngineEvent::ExtensionInstallPrompt {
                profile: None,
                tab: None,
                prompt: ardia_engine::ExtensionInstallPrompt {
                    request_id: request_id.into(),
                    icon: icon.into(),
                    ..Default::default()
                },
            });
    }

    fn drive_until(app: &AppCoordinator, mut done: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !done() {
            assert!(
                std::time::Instant::now() < deadline,
                "the icon worker stalled"
            );
            app.poll_parked();
            std::thread::yield_now();
        }
        app.poll_parked();
    }

    #[test]
    fn an_install_prompt_icon_is_prepared_on_a_worker_and_only_announced_while_held() {
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let (announce, announced) = std::sync::mpsc::channel();
        let _listening = app.signal.subscribe(HostTopics::EXTENSIONS, move |_| {
            let _ = announce.send(());
        });
        let fresh = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'><rect width='8' height='8' fill='%23a1b2c3'/></svg>";
        hold_install_prompt(app, "fresh", fresh);
        assert!(app.install_icon("fresh", fresh).is_none());
        drive_until(app, || announced.try_recv().is_ok());
        assert!(app.install_icon("fresh", fresh).is_some());

        let cancelled = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'><rect width='8' height='8' fill='%23c3b2a1'/></svg>";
        assert!(app.install_icon("cancelled", cancelled).is_none());
        drive_until(app, || app.bridge.lock().install_icons.is_empty());
        assert!(matches!(
            prepared_data_uri(cancelled),
            PreparedImage::Ready(_)
        ));
        assert!(announced.try_recv().is_err());

        let broken = "data:image/png;base64,@@@";
        hold_install_prompt(app, "broken", broken);
        assert!(app.install_icon("broken", broken).is_none());
        drive_until(app, || announced.try_recv().is_ok());
        assert!(app.install_icon("broken", broken).is_none());
        assert!(matches!(
            prepared_data_uri(broken),
            PreparedImage::Unreadable
        ));
    }
}
