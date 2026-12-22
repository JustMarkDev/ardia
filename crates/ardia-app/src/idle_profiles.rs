use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use ardia_engine::{EngineProfileId, EngineTabId, TabAction};
use ardia_state::model::Millis;
use ardia_state::settings::Settings;
use ardia_state::{BrowserState, ProfileId, TabId};

use crate::coordinator::AppCoordinator;

mod deletion;
mod folders;

pub(crate) use deletion::DELETE_PROFILE_DATA;
#[cfg(test)]
use folders::dir_identity_match;
pub(crate) use folders::{ContainerWork, folder_known_missing, same_folder, same_profile_folder};

pub const CHECK_EVERY_MS: Millis = 60_000;
pub const RELEASE_EVERY_MS: Millis = 60_000;
const SETTLE: Duration = Duration::from_secs(5);
const PERSONAL: &str = "";

impl crate::coordinator::Bridge {
    fn loaded_idle_candidates(&self, state: &BrowserState) -> HashSet<String> {
        state
            .profiles
            .keys()
            .filter(|profile| self.profiles.engine_of(profile).is_some())
            .map(|profile| crate::reconcile::canonical_profile_folder(state, profile))
            .filter(|folder| unloadable(folder))
            .collect()
    }

    pub(crate) fn forget_native_profile(&mut self, profile: &ProfileId) {
        self.profiles.forget(profile);
        self.profile_keys.remove(profile);
        self.profile_paths.remove(profile);
        self.history_loaded.remove(profile);
        self.forget_extension_load(profile);
    }
}

pub fn profile_unload_delay(settings: &Settings) -> Option<Millis> {
    if !settings.memory_saver {
        return None;
    }
    settings
        .unload_profiles_after
        .minutes()
        .map(|minutes| Millis::from(minutes) * 60_000)
}

pub fn unloadable(engine_profile: &str) -> bool {
    engine_profile != PERSONAL && engine_profile != "Default" && !engine_profile.contains('@')
}

pub fn shown_engine_profiles(state: &BrowserState) -> HashSet<String> {
    state
        .windows
        .values()
        .filter_map(|window| {
            let profile = if window.profile_id.is_incognito() {
                window.profile_id.incognito_original()
            } else {
                window.profile_id.clone()
            };
            state
                .profiles
                .contains_key(&profile)
                .then(|| crate::reconcile::canonical_profile_folder(state, &profile))
        })
        .collect()
}

pub fn cli_held_engine_profiles(state: &BrowserState) -> HashSet<String> {
    crate::control_tabs::holds_left()
        .into_iter()
        .filter_map(|held| state.tab(held.tab.as_str()))
        .map(|tab| crate::reconcile::canonical_profile_folder(state, &tab.profile_id))
        .collect()
}

pub fn profiles_in_use(state: &BrowserState) -> HashSet<String> {
    let mut in_use = shown_engine_profiles(state);
    in_use.extend(cli_held_engine_profiles(state));
    in_use
}

pub fn engine_profile_count(state: &BrowserState) -> usize {
    state
        .profiles
        .keys()
        .map(|profile| crate::reconcile::canonical_profile_folder(state, profile))
        .collect::<HashSet<_>>()
        .len()
}

#[derive(Debug, Default)]
pub struct IdleProfiles {
    pub(crate) idle_since: HashMap<String, Millis>,
    shown: HashSet<String>,
}

impl IdleProfiles {
    pub fn note_shown(&mut self, in_use: &HashSet<String>, now: Millis) {
        for profile in self.shown.difference(in_use) {
            self.idle_since.insert(profile.clone(), now);
        }
        for profile in in_use {
            self.idle_since.remove(profile);
        }
        self.shown = in_use.clone();
    }

    pub fn ready(
        &mut self,
        loaded: &HashSet<String>,
        in_use: &HashSet<String>,
        now: Millis,
        delay: Option<Millis>,
    ) -> Vec<String> {
        let Some(delay) = delay else {
            self.idle_since.clear();
            self.shown.clear();
            return Vec::new();
        };
        self.note_shown(in_use, now);
        self.idle_since
            .retain(|profile, _| loaded.contains(profile));
        let mut due: Vec<String> = Vec::new();
        for profile in loaded {
            if in_use.contains(profile) {
                continue;
            }
            let since = *self.idle_since.entry(profile.clone()).or_insert(now);
            if now - since >= delay {
                due.push(profile.clone());
            }
        }
        due.sort();
        due
    }

    pub fn due(&self, profile: &str, now: Millis, delay: Option<Millis>) -> bool {
        let Some(delay) = delay else {
            return false;
        };
        !self.shown.contains(profile)
            && self
                .idle_since
                .get(profile)
                .is_some_and(|since| now - since >= delay)
    }

    pub fn is_empty(&self) -> bool {
        self.idle_since.is_empty() && self.shown.is_empty()
    }
}

#[derive(Debug, Default)]
pub struct ProfileUnloading {
    pub idle: IdleProfiles,
    pub unloaded: HashSet<String>,
    pub had_pages: HashSet<String>,
    pub orphaned: HashMap<String, EngineProfileId>,
    pub last_check_at: Option<Millis>,
    pub last_release_at: Option<Millis>,
    pub eager_loaded: bool,
    pub reopened_at: HashMap<String, Instant>,
    pub kept_for_cli: HashSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnloadOutcome {
    Unloaded,
    Busy(String),
    Settling,
}

impl AppCoordinator {
    fn engine_ids_of(
        &self,
        state: &BrowserState,
        folder: &str,
    ) -> Vec<(ProfileId, EngineProfileId)> {
        let folder = crate::reconcile::chromium_profile_folder(folder);
        state
            .profiles
            .keys()
            .filter(|profile| crate::reconcile::canonical_profile_folder(state, profile) == folder)
            .filter_map(|profile| self.engine_profile(profile).map(|id| (profile.clone(), id)))
            .collect()
    }

    pub(crate) fn note_tab_had_page(&self, tab: &TabId) {
        let state = self.store().snapshot();
        let Some(profile) = state
            .tab(tab.as_str())
            .map(|listed| listed.profile_id.clone())
        else {
            return;
        };
        if profile.is_incognito() {
            self.wake_lifecycle();
            return;
        }
        let folder = crate::reconcile::canonical_profile_folder(&state, &profile);
        let mut bridge = self.bridge.lock();
        bridge.lifecycle.profiles.had_pages.insert(folder.clone());
        bridge.lifecycle.profiles.unloaded.remove(&folder);
        drop(bridge);
        self.wake_lifecycle();
    }

    pub(crate) fn load_profiles_eagerly(&self) {
        let state = self.store().snapshot();
        if state.settings.load_profiles_when_opened {
            return;
        }
        {
            let mut bridge = self.bridge.lock();
            if bridge.lifecycle.profiles.eager_loaded {
                return;
            }
            bridge.lifecycle.profiles.eager_loaded = true;
        }
        for profile in state.profiles.keys().filter(|p| !p.is_incognito()) {
            let _ = self.resolve_profile(profile);
        }
    }

    pub(crate) fn note_profiles_in_use(&self, state: &BrowserState, now: Millis) {
        if profile_unload_delay(&state.settings).is_none() {
            let mut bridge = self.bridge.lock();
            bridge
                .lifecycle
                .profiles
                .idle
                .ready(&HashSet::new(), &HashSet::new(), now, None);
            return;
        }
        let held = cli_held_engine_profiles(state);
        let mut in_use = shown_engine_profiles(state);
        in_use.extend(held.iter().cloned());
        let mut bridge = self.bridge.lock();
        let book = &mut bridge.lifecycle.profiles;
        book.idle.note_shown(&in_use, now);
        book.kept_for_cli.retain(|folder| held.contains(folder));
    }

    pub(crate) fn tend_profiles(&self, state: &BrowserState, now: Millis) {
        let (check, release) = {
            let mut bridge = self.bridge.lock();
            let book = &mut bridge.lifecycle.profiles;
            let check = book
                .last_check_at
                .is_none_or(|at| now - at >= CHECK_EVERY_MS);
            let release = book
                .last_release_at
                .is_none_or(|at| now - at >= RELEASE_EVERY_MS);
            if check {
                book.last_check_at = Some(now);
            }
            if release {
                book.last_release_at = Some(now);
            }
            (check, release)
        };
        self.note_profiles_in_use(state, now);
        if check {
            self.check_idle_profiles(state, now);
        }
        if release {
            self.release_unused_profiles(state);
        }
    }

    fn check_idle_profiles(&self, state: &BrowserState, now: Millis) {
        let delay = profile_unload_delay(&state.settings);
        if delay.is_none() {
            let mut bridge = self.bridge.lock();
            bridge
                .lifecycle
                .profiles
                .idle
                .ready(&HashSet::new(), &HashSet::new(), now, None);
            return;
        }
        if engine_profile_count(state) < 2 {
            return;
        }
        let shown = shown_engine_profiles(state);
        let held = cli_held_engine_profiles(state);
        let mut in_use = shown.clone();
        in_use.extend(held.iter().cloned());
        let due = {
            let mut bridge = self.bridge.lock();
            let loaded = bridge.loaded_idle_candidates(state);
            let book = &mut bridge.lifecycle.profiles;
            book.kept_for_cli.retain(|folder| held.contains(folder));
            for folder in &held {
                if loaded.contains(folder)
                    && !shown.contains(folder)
                    && book.kept_for_cli.insert(folder.clone())
                {
                    ardia_telemetry::counts::count("profiles_kept_for_cli");
                }
            }
            book.idle.ready(&loaded, &in_use, now, delay)
        };
        for folder in due {
            self.unload_idle_profile(&folder, now, false);
        }
    }

    fn kept_from_unloading_by(
        &self,
        state: &BrowserState,
        tab: &TabId,
        shown: &HashSet<TabId>,
    ) -> Option<&'static str> {
        let Some(listed) = state.tab(tab.as_str()) else {
            return Some("tab");
        };
        if shown.contains(tab) {
            return Some("visible");
        }
        if listed.live.peek {
            return Some("ownWindow");
        }
        let bridge = self.bridge.lock();
        let runtime = bridge.runtime(tab);
        if runtime.engine.pending_restore.is_some() || runtime.closing {
            return Some("moving");
        }
        if runtime.capturing() {
            return Some("capture");
        }
        if bridge.media.book.pip_open.contains(tab) {
            return Some("pictureInPicture");
        }
        if runtime.engine.devtools_open {
            return Some("devTools");
        }
        None
    }

    pub(crate) fn unload_idle_profile(
        &self,
        folder: &str,
        now: Millis,
        settled: bool,
    ) -> UnloadOutcome {
        let folder = crate::reconcile::chromium_profile_folder(folder);
        let state = self.store().snapshot();
        let delay = profile_unload_delay(&state.settings);
        let in_use = profiles_in_use(&state);
        if !unloadable(&folder) || in_use.contains(&folder) {
            return UnloadOutcome::Busy("notDue".into());
        }
        {
            let bridge = self.bridge.lock();
            let lifecycle = &bridge.lifecycle;
            if !lifecycle.profiles.idle.due(&folder, now, delay)
                || lifecycle.profile_visited_since_wake(&folder)
            {
                return UnloadOutcome::Busy("notDue".into());
            }
        }
        let Some(engine) = self.engine().filter(|engine| engine.is_started()) else {
            return UnloadOutcome::Busy("profile".into());
        };
        let ids = self.engine_ids_of(&state, &folder);
        let Some(&(_, engine_profile)) = ids.first() else {
            return UnloadOutcome::Unloaded;
        };
        if self.hidden_profile_busy(engine_profile) {
            self.release_hidden_of_profile(engine_profile);
            return UnloadOutcome::Busy("hidden".into());
        }
        let profiles: HashSet<ProfileId> = state
            .profiles
            .keys()
            .filter(|profile| crate::reconcile::canonical_profile_folder(&state, profile) == folder)
            .cloned()
            .collect();
        {
            let bridge = self.bridge.lock();
            if bridge
                .profile_waits
                .keys()
                .any(|waiting| profiles.contains(waiting))
            {
                return UnloadOutcome::Busy("loading".into());
            }
            if bridge.blocker.is_busy(engine_profile) {
                return UnloadOutcome::Busy("blocker".into());
            }
        }
        let shown: HashSet<TabId> = self.shown_or_mounted_everywhere(&state);
        let hosted: Vec<(TabId, EngineTabId)> = self
            .bridge
            .lock()
            .tabs
            .iter()
            .filter(|(tab, _)| {
                state
                    .tab(tab.as_str())
                    .is_some_and(|listed| profiles.contains(&listed.profile_id))
            })
            .map(|(tab, engine_tab)| (tab.clone(), *engine_tab))
            .collect();
        for (tab, _) in &hosted {
            if let Some(held_by) = self.kept_from_unloading_by(&state, tab, &shown) {
                return UnloadOutcome::Busy(held_by.into());
            }
        }
        let engine_tabs: Vec<EngineTabId> = hosted.iter().map(|(_, tab)| *tab).collect();
        match engine.sleep_idle_profile(engine_profile, &engine_tabs) {
            Ok(Some(held_by)) if held_by == "sleeping" && !settled => {
                self.later_under(
                    "ardia-profile-unload",
                    crate::counted::token(),
                    SETTLE,
                    move |coordinator| {
                        if !coordinator.is_shutting_down() {
                            let _ = coordinator.unload_idle_profile(
                                &folder,
                                ardia_state::store::now_ms(),
                                true,
                            );
                        }
                    },
                );
                return UnloadOutcome::Settling;
            }
            Ok(Some(held_by)) => return UnloadOutcome::Busy(held_by),
            Ok(None) => {}
            Err(problem) => return UnloadOutcome::Busy(problem.to_string()),
        }
        let mut unloaded_tabs: Vec<TabId> = Vec::new();
        let slice_started = Instant::now();
        let slice_budget =
            Duration::from_millis(crate::tab_lifecycle::pressure_budget::PRESSURE_SLICE_BUDGET_MS);
        for (index, (tab, engine_tab)) in hosted.iter().enumerate() {
            if index > 0 && slice_started.elapsed() >= slice_budget {
                self.apply_profile_unload(&unloaded_tabs);
                let remaining = folder;
                self.later_under(
                    "ardia-profile-unload-slice",
                    crate::counted::token(),
                    Duration::from_millis(
                        crate::tab_lifecycle::pressure_budget::SLICE_YIELD_DELAY_MS,
                    ),
                    move |coordinator| {
                        if !coordinator.is_shutting_down() {
                            let _ = coordinator.unload_idle_profile(
                                &remaining,
                                ardia_state::store::now_ms(),
                                true,
                            );
                        }
                    },
                );
                return UnloadOutcome::Settling;
            }
            self.bridge.lock().closing_tabs.insert(*engine_tab);
            let done = engine
                .tab_action(*engine_tab, TabAction::UnloadKeepingHistory)
                .unwrap_or(false);
            if !done {
                self.bridge.lock().closing_tabs.remove(engine_tab);
                self.apply_profile_unload(&unloaded_tabs);
                return UnloadOutcome::Busy("history".into());
            }
            self.unbind_tab(tab);
            self.bridge.lock().lifecycle.history_bound.remove(tab);
            unloaded_tabs.push(tab.clone());
        }
        self.close_blocker_for_profile(engine_profile);
        let status = engine
            .unload_idle_profile(engine_profile)
            .unwrap_or_else(|_| "busy".into());
        self.apply_profile_unload(&unloaded_tabs);
        if status == "busy" {
            return UnloadOutcome::Busy("engine".into());
        }
        self.forget_engine_profile(engine_profile);
        for (profile, other_id) in &ids {
            if *other_id != engine_profile {
                self.forget_profile_binding(profile);
            }
        }
        self.bridge
            .lock()
            .lifecycle
            .profiles
            .unloaded
            .insert(folder);
        ardia_telemetry::counts::count("profiles_unloaded");
        self.schedule_memory_trim();
        log::info!("an idle profile was unloaded to save memory");
        UnloadOutcome::Unloaded
    }

    pub(crate) fn note_profile_reopening(&self, folder: &str) {
        let folder = crate::reconcile::chromium_profile_folder(folder);
        let reopened = {
            let mut bridge = self.bridge.lock();
            let book = &mut bridge.lifecycle.profiles;
            let reopened = book.unloaded.remove(&folder);
            if reopened {
                book.reopened_at.insert(folder, Instant::now());
            }
            reopened
        };
        if reopened {
            ardia_telemetry::counts::count("unloaded_profiles_reopened");
        }
    }

    pub(crate) fn note_profile_reloaded(&self, profile: &ProfileId) {
        let folder = crate::reconcile::canonical_profile_folder(&self.store().snapshot(), profile);
        let reopened = self
            .bridge
            .lock()
            .lifecycle
            .profiles
            .reopened_at
            .remove(&folder);
        if let Some(at) = reopened {
            let ms = u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX);
            ardia_telemetry::counts::add("unloaded_profile_reload_ms", ms);
        }
    }

    fn apply_profile_unload(&self, tabs: &[TabId]) {
        if !tabs.is_empty() {
            self.dispatch_quietly(ardia_state::actions::Action::ForgetPages {
                tabs: tabs.to_vec(),
            });
        }
        self.mark_dirty();
    }

    pub(crate) fn container_data(
        &self,
        state: &BrowserState,
        profile: &ProfileId,
        container: &ardia_state::ContainerId,
    ) -> crate::coordinator::ContainerData {
        crate::coordinator::ContainerData {
            folder: crate::reconcile::canonical_profile_folder(state, profile),
            engine_profile: self.engine_profile(profile),
            container: container.clone(),
            tabs: state
                .tabs
                .values()
                .filter(|tab| {
                    tab.profile_id == *profile && tab.container_id.as_ref() == Some(container)
                })
                .map(|tab| tab.id.clone())
                .collect(),
        }
    }

    pub(crate) fn delete_container_data(&self, container: crate::coordinator::ContainerData) {
        let crate::coordinator::ContainerData {
            container,
            folder,
            engine_profile,
            tabs,
        } = container;
        if let (Some(engine), true) = (self.engine(), !tabs.is_empty()) {
            for tab in tabs {
                if let Some(engine_tab) = self.engine_tab(&tab) {
                    self.retire_engine_tab(&tab, engine_tab, &engine);
                }
            }
        }
        drop(self.container_work(ContainerWork::Delete, folder, engine_profile, container));
    }

    pub(crate) fn container_work(
        &self,
        work: ContainerWork,
        folder: String,
        engine_profile: Option<EngineProfileId>,
        container: ardia_state::ContainerId,
    ) -> futures::channel::oneshot::Receiver<bool> {
        let (answer, reply) = futures::channel::oneshot::channel();
        let Some(engine) = self.engine() else {
            let _ = answer.send(false);
            return reply;
        };
        if engine_profile.is_none() && folder_known_missing(engine.as_ref(), &folder) {
            let _ = answer.send(true);
            return reply;
        }
        let me = self.weak();
        let change = self.begin_site_change();
        self.spawn(async move {
            let _change = change;
            let cleanup_only = engine_profile.is_none();
            let loaded = match engine_profile {
                Some(profile) => Ok(profile),
                None => engine.load_profile(&folder).await,
            };
            let engine_profile = match loaded {
                Ok(engine_profile) => engine_profile,
                Err(problem) => {
                    log::warn!("a container's profile couldn't be opened: {problem}");
                    let _ = answer.send(false);
                    return;
                }
            };
            let done = match work {
                ContainerWork::Clear => {
                    engine
                        .clear_container(
                            engine_profile,
                            container.as_str(),
                            &[
                                ardia_engine::BrowsingDataKind::SiteData,
                                ardia_engine::BrowsingDataKind::Cache,
                            ],
                            None,
                            None,
                        )
                        .await
                }
                ContainerWork::Delete => {
                    engine
                        .delete_container(engine_profile, container.as_str())
                        .await
                }
            };
            if let Err(problem) = &done {
                log::warn!("container {work:?} failed: {problem}");
            }
            if cleanup_only && let Some(me) = me.upgrade() {
                me.leave_to_idle_sweep(folder, engine_profile);
            }
            let _ = answer.send(done.is_ok());
        });
        reply
    }

    pub(crate) fn leave_to_idle_sweep(&self, folder: String, engine_profile: EngineProfileId) {
        if !unloadable(&folder) {
            return;
        }
        let orphaned = {
            let mut bridge = self.bridge.lock();
            if bridge.profiles.iter().any(|(_, id)| id == engine_profile) {
                false
            } else {
                bridge
                    .lifecycle
                    .profiles
                    .orphaned
                    .insert(folder.clone(), engine_profile);
                bridge.lifecycle.profiles.had_pages.insert(folder);
                true
            }
        };
        if orphaned {
            self.wake_lifecycle();
        }
    }

    pub(crate) fn release_unused_profiles(&self, state: &BrowserState) {
        let Some(engine) = self.engine().filter(|engine| engine.is_started()) else {
            return;
        };
        let mut in_use: HashSet<String> = shown_engine_profiles(state);
        in_use.extend(cli_held_engine_profiles(state));
        {
            let bridge = self.bridge.lock();
            for (tab, _) in bridge.tabs.iter() {
                if let Some(listed) = state.tab(tab.as_str()) {
                    in_use.insert(crate::reconcile::canonical_profile_folder(
                        state,
                        &listed.profile_id,
                    ));
                }
            }
            for waiting in bridge.profile_waits.keys() {
                if state.profiles.contains_key(waiting) {
                    in_use.insert(crate::reconcile::canonical_profile_folder(state, waiting));
                }
            }
        }
        let hidden_busy: HashSet<String> = state
            .profiles
            .keys()
            .filter(|profile| {
                self.engine_profile(profile)
                    .is_some_and(|engine_profile| self.hidden_profile_busy(engine_profile))
            })
            .map(|profile| crate::reconcile::canonical_profile_folder(state, profile))
            .collect();
        in_use.extend(hidden_busy);
        let in_use_engines: HashSet<EngineProfileId> = {
            let bridge = self.bridge.lock();
            bridge
                .profiles
                .iter()
                .filter(|(profile, _)| {
                    !profile.is_incognito()
                        && state.profiles.contains_key(*profile)
                        && in_use
                            .contains(&crate::reconcile::canonical_profile_folder(state, profile))
                })
                .map(|(_, id)| id)
                .collect()
        };
        let releasing: Vec<String> = {
            let bridge = self.bridge.lock();
            bridge
                .lifecycle
                .profiles
                .had_pages
                .iter()
                .filter(|folder| unloadable(folder) && !in_use.contains(*folder))
                .cloned()
                .collect()
        };
        for folder in releasing {
            let mut unique: Vec<EngineProfileId> = Vec::new();
            for (_, engine_profile) in self.engine_ids_of(state, &folder) {
                if !unique.contains(&engine_profile) {
                    unique.push(engine_profile);
                }
            }
            if let Some(orphaned) = self
                .bridge
                .lock()
                .lifecycle
                .profiles
                .orphaned
                .get(&folder)
                .copied()
                && !unique.contains(&orphaned)
            {
                unique.push(orphaned);
            }
            let pending_links: Vec<EngineTabId> =
                self.bridge.lock().pending_links.keys().copied().collect();
            let mut all_released = true;
            for engine_profile in unique {
                let has_pending_link = pending_links.iter().any(|tab| {
                    engine.tab_info(*tab).ok().and_then(|info| info.profile) == Some(engine_profile)
                });
                if in_use_engines.contains(&engine_profile)
                    || self.bridge.lock().blocker.is_busy(engine_profile)
                    || has_pending_link
                    || self.hidden_profile_busy(engine_profile)
                {
                    all_released = false;
                    continue;
                }
                self.close_blocker_for_profile(engine_profile);
                match engine.release_profile(engine_profile) {
                    Ok(()) => {
                        self.forget_engine_profile(engine_profile);
                    }
                    Err(problem) if problem.is_gone() => {
                        self.forget_engine_profile(engine_profile);
                    }
                    Err(problem) => {
                        all_released = false;
                        log::debug!("{engine_profile} stayed loaded: {problem}");
                    }
                }
            }
            if all_released {
                self.bridge
                    .lock()
                    .lifecycle
                    .profiles
                    .had_pages
                    .remove(&folder);
            }
        }
    }

    pub(crate) fn release_abandoned_engine_profile(
        &self,
        folder: &str,
        engine_profile: EngineProfileId,
        engine: Option<&dyn ardia_engine::BrowserEngine>,
    ) {
        if !unloadable(folder) {
            return;
        }
        let Some(engine) = engine else {
            let mut bridge = self.bridge.lock();
            bridge
                .lifecycle
                .profiles
                .orphaned
                .insert(folder.to_owned(), engine_profile);
            bridge
                .lifecycle
                .profiles
                .had_pages
                .insert(folder.to_owned());
            drop(bridge);
            self.wake_lifecycle();
            return;
        };
        let pending_links: Vec<EngineTabId> =
            self.bridge.lock().pending_links.keys().copied().collect();
        let has_pending_link = pending_links.iter().any(|tab| {
            engine.tab_info(*tab).ok().and_then(|info| info.profile) == Some(engine_profile)
        });
        let hidden_busy = self.hidden_profile_busy(engine_profile);
        if self.bridge.lock().blocker.is_busy(engine_profile) || has_pending_link || hidden_busy {
            if hidden_busy {
                self.release_hidden_of_profile(engine_profile);
            }
            let mut bridge = self.bridge.lock();
            bridge
                .lifecycle
                .profiles
                .orphaned
                .insert(folder.to_owned(), engine_profile);
            bridge
                .lifecycle
                .profiles
                .had_pages
                .insert(folder.to_owned());
            drop(bridge);
            self.wake_lifecycle();
            return;
        }
        self.close_blocker_for_profile(engine_profile);
        match engine.release_profile(engine_profile) {
            Ok(()) => {
                self.forget_engine_profile(engine_profile);
                self.bridge
                    .lock()
                    .lifecycle
                    .profiles
                    .had_pages
                    .remove(folder);
            }
            Err(problem) if problem.is_gone() => {
                self.forget_engine_profile(engine_profile);
                self.bridge
                    .lock()
                    .lifecycle
                    .profiles
                    .had_pages
                    .remove(folder);
            }
            Err(problem) => {
                log::debug!("{engine_profile} stayed loaded: {problem}");
                let mut bridge = self.bridge.lock();
                bridge
                    .lifecycle
                    .profiles
                    .orphaned
                    .insert(folder.to_owned(), engine_profile);
                bridge
                    .lifecycle
                    .profiles
                    .had_pages
                    .insert(folder.to_owned());
                drop(bridge);
                self.wake_lifecycle();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use ardia_engine::{BrowserEngine, EngineWindowId, MockBrowserEngine, Rect, ServiceEvent};
    use ardia_state::actions::{Action, NewTab};
    use ardia_state::ids::IdGen;
    use ardia_state::model::TabPin;
    use ardia_state::new_tab_extensions::NewTabCandidate;
    use ardia_state::persistence::session::SessionData;
    use ardia_state::profiles::Profile;
    use ardia_state::settings::{SettingsPatch, UnloadProfilesAfter};
    use ardia_state::store::now_ms;
    use ardia_state::windows::WindowKind;
    use ardia_state::{BrowserStore, WindowId};
    use ardia_theme::ProfileColor;
    use ardia_ui::settings::data::SettingsQuery;
    use serde_json::{Map, Value, json};

    use super::*;
    use crate::control_scope::ControlScope;
    use crate::coordinator::CoordinatorConfig;
    use crate::hidden_windows::{HiddenReservation, LONGEST_RETRY, Purpose, State as HiddenState};
    use crate::reconcile::{ExpectedProfile, canonical_profile_folder};
    use crate::tab_lifecycle::tests::World;

    const FIVE_MIN: Millis = 5 * 60_000;

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    fn count_field(counts: &Map<String, Value>, name: &str) -> u64 {
        counts.get(name).and_then(Value::as_u64).unwrap_or(0)
    }

    fn pump_app(app: &AppCoordinator) {
        for _ in 0..8 {
            if app.pump().rounds == 0 {
                break;
            }
        }
    }

    fn pump_parked(app: &AppCoordinator) {
        for _ in 0..12 {
            app.poll_parked();
            if app.pump().rounds == 0 && app.poll_parked() == 0 {
                break;
            }
        }
    }

    fn delete_profiles(app: &AppCoordinator, profiles: Vec<ProfileId>) {
        for profile in profiles {
            app.dispatch_action(Action::DeleteProfile { profile })
                .unwrap();
        }
        pump_app(app);
    }

    struct Harness {
        world: World,
        window: WindowId,
    }

    impl Harness {
        fn new(hidden: usize) -> Self {
            let world = World::new(hidden);
            let window = world.app.store().snapshot().window_order[0].clone();
            Self { world, window }
        }

        fn app(&self) -> &Arc<AppCoordinator> {
            &self.world.app
        }

        fn snap(&self) -> Arc<BrowserState> {
            self.app().store().snapshot()
        }

        fn pump(&self) {
            self.world.pump();
        }

        fn ep(&self, p: &ProfileId) -> Option<EngineProfileId> {
            self.app().engine_profile(p)
        }

        fn et(&self, t: &TabId) -> Option<EngineTabId> {
            self.app().engine_tab(t)
        }

        fn alive(&self, ep: EngineProfileId) -> bool {
            self.world.engine.profile_info(ep).is_ok()
        }

        fn create_profile(&self, name: &str) -> ProfileId {
            let act = Action::CreateProfile {
                name: name.into(),
                color: None,
                icon: None,
            };
            self.app().dispatch_action(act).unwrap().profile.unwrap()
        }

        fn share(&self, profile: &ProfileId, with: &ProfileId) {
            let act = Action::ShareProfileData {
                profile: profile.clone(),
                with: with.clone(),
            };
            self.app().dispatch_action(act).unwrap();
        }

        fn switch(&self, profile: &ProfileId) {
            let act = Action::SwitchProfile {
                window: self.window.clone(),
                profile: profile.clone(),
            };
            self.app().dispatch_action(act).unwrap();
        }

        fn new_tab(&self, profile: &ProfileId, url: &str, pin: Option<TabPin>) -> TabId {
            let tab = NewTab {
                url: Some(url.into()),
                profile: Some(profile.clone()),
                pin,
                ..NewTab::default()
            };
            let act = Action::NewTab {
                window: self.window.clone(),
                tab,
            };
            self.app().dispatch_action(act).unwrap().tab.unwrap()
        }

        fn open_incognito(&self, profile: &ProfileId, url: Option<&str>) -> WindowId {
            let act = Action::OpenWindow {
                kind: WindowKind::Incognito,
                profile: Some(profile.clone()),
                url: url.map(str::to_owned),
                frame: None,
            };
            self.app().dispatch_action(act).unwrap().window.unwrap()
        }

        fn move_tab(&self, tab: &TabId, profile: &ProfileId) {
            let act = Action::MoveTabsToProfile {
                tabs: vec![tab.clone()],
                profile: profile.clone(),
                before: None,
                background: true,
            };
            self.app().dispatch_quietly(act);
            self.pump();
        }

        fn share_quietly(&self, profile: &ProfileId, with: &ProfileId) {
            let act = Action::ShareProfileData {
                profile: profile.clone(),
                with: with.clone(),
            };
            self.app().dispatch_quietly(act);
            self.pump();
        }

        fn close_tabs(&self, tabs: Vec<TabId>) {
            self.app()
                .dispatch_action(Action::CloseTabs {
                    tabs,
                    last_closes_window: false,
                })
                .unwrap();
            self.pump();
        }

        fn enable_unload(&self) {
            let patch = SettingsPatch::new()
                .set("memorySaver", true)
                .set("unloadProfilesAfter", "5m");
            self.app()
                .dispatch_action(Action::UpdateSettings {
                    patch,
                    from_sync: false,
                })
                .unwrap();
        }

        fn canonical(&self, profile: &ProfileId) -> String {
            canonical_profile_folder(&self.snap(), profile)
        }

        fn unload_idle(&self, folder: &str, at: Millis, force: bool) -> UnloadOutcome {
            self.app().unload_idle_profile(folder, at, force)
        }

        fn release_unused(&self) {
            self.app().release_unused_profiles(&self.snap());
        }

        fn next_wait(&self, insert_for: Option<&ProfileId>) -> u64 {
            let mut b = self.app().bridge.lock();
            b.next_profile_wait = b.next_profile_wait.wrapping_add(1).max(1);
            let id = b.next_profile_wait;
            if let Some(p) = insert_for {
                b.profile_waits.insert(p.clone(), id);
            }
            id
        }

        fn ready(
            &self,
            p: &ProfileId,
            wait: u64,
            raw: String,
            res: Result<EngineProfileId, ardia_engine::EngineError>,
        ) {
            self.app()
                .profile_ready(p, wait, ExpectedProfile::Regular(raw), res);
        }

        fn load_profile(&self, folder: &str) -> EngineProfileId {
            futures::executor::block_on(self.world.engine.load_profile(folder)).unwrap()
        }

        fn count_service(&self, name: &str, reply: Value) -> Arc<AtomicUsize> {
            let calls = Arc::new(AtomicUsize::new(0));
            let cnt = calls.clone();
            self.world.engine.set_service_handler(name, move |_, _| {
                cnt.fetch_add(1, Ordering::SeqCst);
                Ok(reply.clone())
            });
            calls
        }

        fn dl_folder(&self, p: &ProfileId) -> Option<String> {
            self.app().cached_download_settings(p).map(|s| s.folder)
        }

        fn reserve(&self, ep: EngineProfileId) -> HiddenReservation {
            futures::executor::block_on(self.app().reserve_hidden(
                ep,
                Purpose::Offscreen,
                Rect::default(),
                self.app().clock_now() + LONGEST_RETRY,
                || Ok(()),
            ))
            .unwrap()
        }

        fn tick_hidden(&self) {
            self.app()
                .tick_hidden_windows_at(Instant::now() + LONGEST_RETRY);
            self.pump();
        }

        fn finish_close(&self, hidden: EngineWindowId) {
            self.app().close_hidden(hidden);
            self.tick_hidden();
        }

        fn with_hidden() -> (Self, ProfileId, EngineProfileId, EngineWindowId) {
            let h = Self::new(1);
            h.app().set_hidden_timers(false);
            let work = h.create_profile("Work");
            h.enable_unload();
            h.pump();
            assert!(h.app().resolve_profile(&work).is_some());
            let ep = h.ep(&work).unwrap();
            let eng = h.world.engine.clone();
            let create = || eng.create_window(Rect::new(0.0, 0.0, 640.0, 400.0)).ok();
            let hidden = h
                .app()
                .hidden_window(ep, Purpose::Offscreen, create, |_| true)
                .unwrap();
            (h, work, ep, hidden)
        }
    }

    fn app_with_profiles(
        launch: &str,
        profiles: &[(&str, ProfileColor)],
        open_profile: &ProfileId,
        configure: impl FnOnce(&MockBrowserEngine),
    ) -> (Arc<AppCoordinator>, Arc<MockBrowserEngine>, WindowId) {
        let mut state = BrowserState::from_session(SessionData::fresh(Default::default()), 0);
        for &(name, color) in profiles {
            let id = ProfileId::new(name);
            let prof = Arc::new(Profile::new(id.clone(), name, color, 0));
            Arc::make_mut(&mut state.profiles).insert(id.clone(), prof);
            Arc::make_mut(&mut state.profile_order).push(id);
        }
        let store = Arc::new(BrowserStore::in_memory(state, IdGen::with_launch(launch)));
        let engine = Arc::new(MockBrowserEngine::started());
        configure(&engine);
        let shared: Arc<dyn BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(store, shared, CoordinatorConfig::default());
        app.start();
        let act = Action::OpenWindow {
            kind: WindowKind::Main,
            profile: Some(open_profile.clone()),
            url: Some("https://work.example/".into()),
            frame: None,
        };
        let window = app.dispatch_action(act).unwrap().window.unwrap();
        (app, engine, window)
    }

    #[test]
    fn unload_delay_eligibility_and_idle_tracking() {
        let mut settings = Settings::default();
        assert_eq!(profile_unload_delay(&settings), Some(15 * 60_000));
        settings.unload_profiles_after = UnloadProfilesAfter::Never;
        assert_eq!(profile_unload_delay(&settings), None);
        settings.unload_profiles_after = UnloadProfilesAfter::FifteenMinutes;
        assert_eq!(profile_unload_delay(&settings), Some(15 * 60_000));
        settings.memory_saver = false;
        assert_eq!(profile_unload_delay(&settings), None);

        assert!(!unloadable("") && !unloadable("private-1@work") && unloadable("work"));

        let mut idle = IdleProfiles::default();
        let (delay, loaded) = (Some(FIVE_MIN), set(&["work", "play"]));
        assert!(idle.ready(&loaded, &set(&["work"]), 0, delay).is_empty());
        assert!(
            idle.ready(&loaded, &set(&["work"]), 4 * 60_000, delay)
                .is_empty()
        );
        assert_eq!(
            idle.ready(&loaded, &set(&["work"]), FIVE_MIN, delay),
            ["play"]
        );
        assert!(idle.due("play", FIVE_MIN, delay) && !idle.due("work", FIVE_MIN, delay));
        idle.note_shown(&set(&["play"]), 6 * 60_000);
        assert!(!idle.due("play", 20 * 60_000, delay));
        assert!(
            idle.ready(&loaded, &set(&["play"]), 10 * 60_000, delay)
                .is_empty()
        );
        assert_eq!(
            idle.ready(&loaded, &set(&["play"]), 11 * 60_000, delay),
            ["work"]
        );
        assert!(idle.ready(&loaded, &set(&[]), 11 * 60_000, None).is_empty());
        assert!(!idle.due("work", 11 * 60_000, delay));
    }

    #[test]
    fn the_last_profile_stays_warm_until_the_default_idle_timeout_even_at_normal_pressure() {
        let _scope = ControlScope::isolated();
        let h = Harness::new(0);
        let work = h.create_profile("Work");
        h.pump();
        let app = h.app();
        let engine = app.resolve_profile(&work).unwrap();
        let state = h.snap();
        let folder = h.canonical(&work);
        let in_use = profiles_in_use(&state);
        let left = 1_000_000;
        {
            let mut bridge = app.bridge.lock();
            bridge.lifecycle.system = Some(crate::system_state::SystemState::default());
            let idle = &mut bridge.lifecycle.profiles.idle;
            idle.note_shown(&HashSet::from([folder]), left - 1);
            idle.note_shown(&in_use, left);
        }
        let due = left + 15 * 60_000;
        app.check_idle_profiles(&state, due - 1);
        assert_eq!(h.ep(&work), Some(engine));
        app.check_idle_profiles(&state, due);
        assert!(h.ep(&work).is_none() && !h.alive(engine));
    }

    #[test]
    fn a_pending_unload_respects_a_return_visit_and_the_new_idle_deadline() {
        let _scope = ControlScope::isolated();
        let h = Harness::new(0);
        let work = h.create_profile("Work");
        h.enable_unload();
        h.pump();
        let app = h.app();
        assert!(app.resolve_profile(&work).is_some());
        let folder = h.canonical(&work);
        let work_only = HashSet::from([folder.clone()]);
        let in_use = profiles_in_use(&h.snap());
        {
            let mut bridge = app.bridge.lock();
            let idle = &mut bridge.lifecycle.profiles.idle;
            idle.note_shown(&work_only, 0);
            idle.note_shown(&in_use, 1);
            idle.note_shown(&work_only, 1 + FIVE_MIN);
            idle.note_shown(&in_use, 2 + FIVE_MIN);
        }
        assert_eq!(
            h.unload_idle(&folder, 3 + FIVE_MIN, true),
            UnloadOutcome::Busy("notDue".into())
        );
        assert!(h.ep(&work).is_some());
        assert_eq!(
            h.unload_idle(&folder, 2 + 2 * FIVE_MIN, true),
            UnloadOutcome::Unloaded
        );
    }

    #[test]
    fn idle_profile_unload_reload_time_and_cli_hold_telemetry() {
        let _serial = crate::control_tabs::HOLD_TESTS.lock();
        let _scope = ControlScope::isolated();
        crate::control_tabs::release_all_holds();
        let _started = crate::telemetry::test_client::start(true);
        let consent = ardia_telemetry::consent_now();
        let taken = || ardia_telemetry::counts::take(consent.as_ref());

        let h = Harness::new(0);
        let app = h.app();
        let work = h.create_profile("Work");
        h.enable_unload();
        h.pump();
        let folder = h.snap().engine_profile(&work);
        let unload_at = |at: Millis| {
            assert!(app.resolve_profile(&work).is_some());
            app.bridge.lock().extension_watched.insert(work.clone());
            app.check_idle_profiles(&h.snap(), at);
            app.check_idle_profiles(&h.snap(), at + FIVE_MIN);
            assert!(h.ep(&work).is_none() && !app.bridge.lock().extension_watched.contains(&work));
        };
        taken();
        unload_at(1_000_000);
        assert_eq!(count_field(&taken(), "profiles_unloaded"), 1);
        assert!(app.resolve_profile(&work).is_some());
        h.pump();
        assert_eq!(count_field(&taken(), "unloaded_profiles_reopened"), 1);
        assert!(app.bridge.lock().lifecycle.profiles.reopened_at.is_empty());
        assert!(app.resolve_profile(&work).is_some());
        assert_eq!(count_field(&taken(), "unloaded_profiles_reopened"), 0);

        unload_at(2_000_000);
        app.note_profile_reopening(&folder);
        std::thread::sleep(Duration::from_millis(20));
        assert!(h.ep(&work).is_none() && app.resolve_profile(&work).is_some());
        h.pump();
        let counts = taken();
        assert_eq!(count_field(&counts, "profiles_unloaded"), 1);
        assert_eq!(count_field(&counts, "unloaded_profiles_reopened"), 1);
        assert!(count_field(&counts, "unloaded_profile_reload_ms") >= 20);

        let h = Harness::new(1);
        let app = h.app();
        let work = h.create_profile("Work");
        h.enable_unload();
        let tab = h.world.hidden[0].clone();
        h.move_tab(&tab, &work);
        let state = h.snap();
        assert_eq!(state.tab(tab.as_str()).map(|t| &t.profile_id), Some(&work));
        let folder = canonical_profile_folder(&state, &work);
        assert!(
            !shown_engine_profiles(&state).contains(&folder)
                && app.resolve_profile(&work).is_some()
        );
        crate::control_tabs::hold_tabs_for_tests("agent", vec![tab.clone()]);
        assert!(cli_held_engine_profiles(&state).contains(&folder));
        let kept = || count_field(&taken(), "profiles_kept_for_cli");
        let due = |at: Millis| {
            app.bridge
                .lock()
                .lifecycle
                .profiles
                .idle
                .due(&folder, at, Some(FIVE_MIN))
        };
        kept();
        app.check_idle_profiles(&state, 1_000_000);
        app.check_idle_profiles(&state, 1_000_000 + FIVE_MIN);
        assert!(!due(1_000_000 + FIVE_MIN) && h.ep(&work).is_some());
        assert_eq!(
            h.unload_idle(&folder, 1_000_000 + FIVE_MIN, false),
            UnloadOutcome::Busy("notDue".into())
        );
        assert_eq!(kept(), 1);
        app.check_idle_profiles(&state, 1_000_000 + 2 * FIVE_MIN);
        assert_eq!(kept(), 0);
        crate::control_tabs::release_all_holds();
        app.tend_profiles(&state, 1_000_000 + 3 * FIVE_MIN);
        assert!(app.bridge.lock().lifecycle.profiles.kept_for_cli.is_empty());
        assert!(due(1_000_000 + 4 * FIVE_MIN));
        crate::control_tabs::hold_tabs_for_tests("agent", vec![tab]);
        app.check_idle_profiles(&state, 1_000_000 + 4 * FIVE_MIN);
        assert_eq!(kept(), 1);
        crate::control_tabs::release_all_holds();
    }

    #[test]
    fn hidden_windows_guard_idle_unload_periodic_release_and_orphaned_spaces() {
        let _scope = ControlScope::isolated();
        let busy_hidden = UnloadOutcome::Busy("hidden".into());
        let personal = ProfileId::default_profile();

        let (h, work, ep, hidden) = Harness::with_hidden();
        h.world.engine.hold_window_closes(hidden, true);
        let state = h.snap();
        let folder = state.engine_profile(&work);
        h.app().check_idle_profiles(&state, 1_000_000);
        assert_eq!(
            h.unload_idle(&folder, 1_000_000 + FIVE_MIN, true),
            busy_hidden
        );
        assert_eq!(h.app().hidden_state(hidden), Some(HiddenState::Closing));
        assert_eq!(
            h.unload_idle(&folder, 1_000_000 + FIVE_MIN, true),
            busy_hidden
        );
        h.world.engine.hold_window_closes(hidden, false);
        h.tick_hidden();
        assert_eq!(h.app().hidden_state(hidden), None);
        assert_eq!(
            h.unload_idle(&folder, 1_000_000 + FIVE_MIN, true),
            UnloadOutcome::Unloaded
        );
        assert!(!h.alive(ep));

        let (h, work, ep, hidden) = Harness::with_hidden();
        let tab = h.world.hidden[0].clone();
        h.move_tab(&tab, &work);
        assert!(h.et(&tab).is_some());
        let held = h.reserve(ep);
        assert_eq!(held.window, hidden);
        let state = h.snap();
        let folder = state.engine_profile(&work);
        h.app().check_idle_profiles(&state, 1_000_000);
        assert_eq!(
            h.unload_idle(&folder, 1_000_000 + FIVE_MIN, true),
            busy_hidden
        );
        assert_eq!(h.app().hidden_state(hidden), Some(HiddenState::Reserved(1)));
        assert!(h.et(&tab).is_some());
        drop(held);

        let (h, work, ep, hidden) = Harness::with_hidden();
        let tab = h.world.hidden[0].clone();
        h.move_tab(&tab, &work);
        assert!(h.et(&tab).is_some());
        h.close_tabs(vec![tab]);
        let held = h.reserve(ep);
        assert_eq!(held.window, hidden);
        h.release_unused();
        assert!(h.ep(&work) == Some(ep) && h.alive(ep));
        h.world.engine.hold_window_closes(hidden, true);
        drop(held);
        h.app().close_hidden(hidden);
        assert_eq!(h.app().hidden_state(hidden), Some(HiddenState::Closing));
        h.release_unused();
        assert!(h.ep(&work) == Some(ep) && h.alive(ep));
        h.world.engine.hold_window_closes(hidden, false);
        h.tick_hidden();
        assert!(h.app().hidden_state(hidden).is_none() && h.ep(&work).is_none() && !h.alive(ep));

        let (h, work, old_ep, hidden) = Harness::with_hidden();
        let held = h.reserve(old_ep);
        assert_eq!(held.window, hidden);
        h.share_quietly(&work, &personal);
        assert!(h.alive(old_ep));
        h.release_unused();
        assert!(h.alive(old_ep));
        drop(held);
        h.finish_close(hidden);
        assert!(h.app().hidden_state(hidden).is_none() && !h.alive(old_ep));

        let (h, work, old_ep, hidden) = Harness::with_hidden();
        let side = h.create_profile("Side");
        h.share_quietly(&side, &work);
        let held = h.reserve(old_ep);
        assert_eq!(held.window, hidden);
        h.share_quietly(&work, &personal);
        h.app()
            .dispatch_quietly(Action::DeleteProfile { profile: side });
        h.pump();
        assert!(!h.alive(old_ep));
        drop(held);
        h.finish_close(hidden);
        assert_eq!(h.app().hidden_state(hidden), None);
    }

    #[test]
    fn shared_profile_release_unload_and_failed_load_recovery_keep_pins_and_search_working() {
        let h = Harness::new(0);
        let app = h.app();
        let personal = ProfileId::default_profile();
        let (work, side) = (h.create_profile("Work"), h.create_profile("Side"));
        h.share(&side, &work);
        h.pump();

        h.switch(&work);
        let work_tab = h.new_tab(&work, "https://work.example/", None);
        h.pump();
        assert!(h.et(&work_tab).is_some());

        h.switch(&side);
        let pinned = h.new_tab(&side, "https://pinned.example/", Some(TabPin::Row));
        h.pump();
        assert!(h.et(&pinned).is_some());

        h.switch(&personal);
        let snap = h.snap();
        let shared = snap
            .tabs
            .values()
            .filter(|t| t.profile_id == work || t.profile_id == side);
        h.close_tabs(shared.map(|t| t.id.clone()).collect());
        assert!(h.snap().tab(pinned.as_str()).is_some() && h.et(&pinned).is_none());

        app.tend_profiles(&h.snap(), now_ms() + RELEASE_EVERY_MS + 1);
        h.pump();
        assert!(h.ep(&work).is_none() && h.ep(&side).is_none());

        h.switch(&side);
        h.pump();
        app.dispatch_action(Action::ActivateTab {
            tab: pinned.clone(),
        })
        .unwrap();
        h.pump();
        assert!(h.et(&pinned).is_some() && app.service_profile_dir(&side).is_some());
        let search = h.new_tab(&side, "https://www.google.com/search?q=ardia", None);
        h.pump();
        assert!(h.et(&search).is_some());

        let h = Harness::new(0);
        let app = h.app();
        let (work, side) = (h.create_profile("Work"), h.create_profile("Side"));
        h.share(&side, &work);
        h.enable_unload();
        h.pump();
        let folder = h.canonical(&work);
        assert!(app.resolve_profile(&work).is_some());
        h.pump();
        h.next_wait(Some(&side));
        app.check_idle_profiles(&h.snap(), 1_000_000);
        assert_eq!(
            h.unload_idle(&folder, 1_000_000 + FIVE_MIN, false),
            UnloadOutcome::Busy("loading".into())
        );
        app.bridge.lock().profile_waits.remove(&side);
        assert!(app.resolve_profile(&side).is_some());
        h.pump();
        app.check_idle_profiles(&h.snap(), 2_000_000);
        app.check_idle_profiles(&h.snap(), 2_000_000 + FIVE_MIN);
        assert!(h.ep(&work).is_none() && h.ep(&side).is_none());
        h.switch(&side);
        let pinned = h.new_tab(&side, "https://pinned.example/", Some(TabPin::Row));
        h.pump();
        assert!(h.et(&pinned).is_some());

        let h = Harness::new(0);
        let app = h.app();
        let side = h.create_profile("Side");
        h.share(&side, &personal);
        h.pump();
        let folder = h.snap().engine_profile(&side);
        for _ in 0..4 {
            let wait = h.next_wait(Some(&side));
            let err = Err(ardia_engine::EngineError::failed("transient"));
            h.ready(&side, wait, folder.clone(), err);
        }
        let (stale_wait, newer_wait) = (h.next_wait(None), h.next_wait(Some(&side)));
        let err = Err(ardia_engine::EngineError::failed("obsolete"));
        h.ready(&side, stale_wait, "Profile stale".into(), err);
        assert_eq!(
            app.bridge.lock().profile_waits.get(&side),
            Some(&newer_wait)
        );
        app.bridge.lock().profile_waits.remove(&side);
        h.switch(&side);
        let pinned = h.new_tab(&side, "https://pinned.example/", Some(TabPin::Row));
        h.pump();
        assert!(h.et(&pinned).is_some());
        let search = h.new_tab(&side, "https://www.google.com/search?q=ardia", None);
        h.pump();
        assert!(h.et(&search).is_some());
    }

    #[test]
    fn reloading_and_rebinding_profiles_unwedge_settings_downloads_extensions_and_private_windows()
    {
        let h = Harness::new(0);
        let (app, eng) = (h.app(), &h.world.engine);
        let gate = eng.gate();
        eng.set_service_handler("ac_downloads_settings", |p, _| {
            if p.ends_with("Default") || p.is_empty() {
                Ok(json!({ "folder": "/tmp/personal-dl", "askWhereToSave": false }))
            } else {
                Ok(json!({ "folder": "/tmp/work-dl", "askWhereToSave": true }))
            }
        });
        let work = h.create_profile("Work");
        h.switch(&work);
        let _ = h.new_tab(&work, "https://work.example/", None);
        h.pump();
        let work_ep = h.ep(&work).unwrap();

        let _ = h.dl_folder(&work);
        h.pump();
        assert_eq!(h.dl_folder(&work), Some("/tmp/work-dl".into()));

        let pw_calls = h.count_service("ac_passwords_list", json!({ "credentials": [] }));
        let query = SettingsQuery::Passwords(work.clone());
        gate.hold_services(&["ac_passwords_list"]);
        {
            let mut b = app.bridge.lock();
            let _ = b.begin_extension_load(&work, false);
            assert!(b.extension_loads.contains_key(&work));
        }
        let _ = app.settings_value_of(&query);
        let held_pw = gate.held().pop().unwrap();
        app.forget_engine_profile(work_ep);
        assert!(!app.bridge.lock().extension_loads.contains_key(&work));
        gate.stop_holding();
        gate.release(held_pw.id);
        h.pump();
        let _ = app.resolve_profile(&work);
        h.pump();
        let before = pw_calls.load(Ordering::SeqCst);
        let _ = app.settings_value_of(&query);
        h.pump();
        assert!(pw_calls.load(Ordering::SeqCst) > before);

        gate.hold_services(&["ac_downloads_settings"]);
        app.bridge.lock().settings_data.forget_profile(&work);
        let _ = h.dl_folder(&work);
        let held_dl = gate.held().pop().unwrap();
        h.share(&work, &ProfileId::default_profile());
        gate.stop_holding();
        gate.release(held_dl.id);
        h.pump();
        let _ = h.dl_folder(&work);
        h.pump();
        assert_eq!(h.dl_folder(&work), Some("/tmp/personal-dl".into()));

        app.bridge.lock().profile_failures.insert(work.clone(), 4);
        let _private = h.open_incognito(&work, None);
        assert!(!app.bridge.lock().profile_failures.contains_key(&work));
    }

    #[test]
    fn stale_recovery_late_loads_new_tab_cache_and_private_rebind_stay_clean() {
        let h = Harness::new(0);
        let app = h.app();
        let personal = ProfileId::default_profile();
        let patch = SettingsPatch::new().set("newTabOpens", "page");
        app.dispatch_action(Action::UpdateSettings {
            patch,
            from_sync: false,
        })
        .unwrap();
        let work = h.create_profile("Work");
        h.switch(&work);
        h.pump();

        let ext_url = "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/index.html";
        let cand = NewTabCandidate {
            id: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
            enabled: true,
            new_tab_page: Some("index.html".into()),
            new_tab_rank: Some(1.0),
        };
        app.bridge
            .lock()
            .new_tab_pages
            .set_list(work.clone(), vec![cand]);
        assert_eq!(
            app.new_tab_page_choice(&h.window).url.as_deref(),
            Some(ext_url)
        );

        let (old_raw, old_folder) = (h.snap().engine_profile(&work), h.canonical(&work));
        let stale_wait = h.next_wait(None);
        h.share(&work, &personal);
        h.pump();
        assert_ne!(
            app.new_tab_page_choice(&h.window).url.as_deref(),
            Some(ext_url)
        );

        let late_loaded = h.load_profile(&old_folder);
        assert!(h.alive(late_loaded));
        h.ready(&work, stale_wait, old_raw, Ok(late_loaded));
        assert!(!h.alive(late_loaded));

        let side = h.create_profile("Side");
        h.switch(&side);
        h.pump();
        let side_folder = h.canonical(&side);
        for _ in 0..5 {
            let current = h.ep(&side).unwrap_or_else(|| {
                let loaded = h.load_profile(&side_folder);
                app.bridge.lock().profiles.insert(side.clone(), loaded);
                loaded
            });
            app.recover_stale_engine_profile(current, &side);
        }
        assert!(app.resolve_profile(&side).is_none());
        h.switch(&side);
        h.pump();
        assert!(h.ep(&side).is_some());

        let h = Harness::new(0);
        let app = h.app();
        let (work, side) = (h.create_profile("Work"), h.create_profile("Side"));
        h.share(&side, &work);
        h.switch(&work);
        h.pump();
        let pwin = h.open_incognito(&work, Some("https://private.example/"));
        h.pump();
        let pprof = h.snap().window(pwin.as_str()).unwrap().profile_id.clone();
        let (old_priv, old_work) = (h.ep(&pprof).unwrap(), h.ep(&work).unwrap());
        assert!(h.ep(&side).is_none());
        let snap = h.snap();
        let ptab = snap
            .tabs
            .values()
            .find(|t| t.profile_id == pprof)
            .unwrap()
            .id
            .clone();
        let share = Action::ShareProfileData {
            profile: work.clone(),
            with: personal.clone(),
        };
        assert!(app.pages_closed_by(&share).unloaded.contains(&ptab));
        h.share(&work, &personal);
        h.pump();
        assert_ne!(h.ep(&pprof), Some(old_priv));
        h.share(&side, &personal);
        h.pump();
        assert!(!h.alive(old_work));

        let (late_a, late_b) = (h.create_profile("Late A"), h.create_profile("Late B"));
        h.share(&late_b, &late_a);
        let (late_raw, late_folder) = (h.snap().engine_profile(&late_a), h.canonical(&late_a));
        let late_wait = h.next_wait(None);
        h.share(&late_a, &personal);
        let late_handle = h.load_profile(&late_folder);
        h.ready(&late_a, late_wait, late_raw, Ok(late_handle));
        h.share(&late_b, &personal);
        h.pump();
        assert!(!h.alive(late_handle));

        let ext_calls = h.count_service("ac_extensions_list", json!({ "extensions": [] }));
        let third = h.create_profile("Third");
        h.switch(&third);
        h.pump();
        let third_ep = h.ep(&third).unwrap();
        let pending = h.new_tab(&third, "about:blank", None);
        h.world.engine.gate().hold_services(&["ac_extensions_list"]);
        let _ = app.bridge.lock().new_tab_pages.forget_profile(&third);
        app.settle_new_tab_page(&h.window, &pending);
        assert!(app.bridge.lock().new_tab_pages.has_waiter(&third));
        app.forget_engine_profile(third_ep);
        assert!(app.bridge.lock().new_tab_pages.has_waiter(&third));
        h.world.engine.gate().stop_holding();
        let before = ext_calls.load(Ordering::SeqCst);
        let _ = app.resolve_profile(&third);
        h.pump();
        assert!(ext_calls.load(Ordering::SeqCst) > before);
    }

    #[test]
    fn a_waiting_new_tab_opens_its_extension_override_after_engine_profile_recovery() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let h = Harness::new(0);
        let app = h.app();
        app.dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set("newTabOpens", "page"),
            from_sync: false,
        })
        .unwrap();
        let folders = tempfile::tempdir().expect("folders");
        let dial = folders.path().join("dial");
        std::fs::create_dir_all(&dial).expect("dir");
        std::fs::write(
            dial.join("manifest.json"),
            json!({
                "name": "Speed Dial",
                "version": "1",
                "chrome_url_overrides": { "newtab": "dial.html" }
            })
            .to_string(),
        )
        .expect("manifest");
        let ext_id = "imfeikbeimbfpmgfkkmjekabdehiiajc";
        let expected_url = format!("chrome-extension://{ext_id}/dial.html");
        h.count_service(
            "ac_extensions_list",
            json!({
                "extensions": [{
                    "id": ext_id,
                    "name": "Speed Dial",
                    "enabled": true,
                    "path": dial.to_string_lossy(),
                }]
            }),
        );
        let third = h.create_profile("Third");
        h.switch(&third);
        h.pump();
        let third_ep = h.ep(&third).unwrap();
        let pending = h.new_tab(&third, "", None);
        h.world.engine.gate().hold_services(&["ac_extensions_list"]);
        let _ = app.bridge.lock().new_tab_pages.forget_profile(&third);
        app.settle_new_tab_page(&h.window, &pending);
        assert!(app.bridge.lock().new_tab_pages.has_waiter(&third));
        app.forget_engine_profile(third_ep);
        assert!(app.bridge.lock().new_tab_pages.has_waiter(&third));
        h.world.engine.gate().stop_holding();
        let _ = app.resolve_profile(&third);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while h.snap().tabs[&pending].url != expected_url {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for extension override after profile recovery"
            );
            h.pump();
            app.poll_parked();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(h.snap().tabs[&pending].live.new_tab_home.is_some());
    }

    #[test]
    fn deleting_an_unopened_profile_asks_for_its_own_folder_and_says_what_stays() {
        let _scope = ControlScope::isolated();
        let later = "Some data of “cold” will be deleted when you restart Ardia";
        let refused = "Ardia couldn't delete the data of “cold”. It's still on this computer";
        for (answer, told) in [
            (Ok(json!({ "deleted": true })), None),
            (Ok(json!({ "deleted": false })), Some(later)),
            (
                Err(ardia_engine::EngineError::bad_argument("refused")),
                Some(refused),
            ),
        ] {
            let mut state = BrowserState::from_session(SessionData::fresh(Default::default()), 0);
            Arc::make_mut(&mut state.settings).load_profiles_when_opened = true;
            let (cold, alias) = (ProfileId::new("cold"), ProfileId::new("alias"));
            for id in [&cold, &alias] {
                let mut profile = Profile::new(id.clone(), id.as_str(), ProfileColor::Blue, 0);
                profile.data_id = Some("separate".into());
                Arc::make_mut(&mut state.profiles).insert(id.clone(), Arc::new(profile));
                Arc::make_mut(&mut state.profile_order).push(id.clone());
            }
            let store = Arc::new(BrowserStore::in_memory(
                state,
                IdGen::with_launch("cold-delete"),
            ));
            let engine = Arc::new(MockBrowserEngine::started());
            let asked = Arc::new(parking_lot::Mutex::new(Vec::new()));
            let seen = asked.clone();
            engine.set_service_handler("ac_profile_data_delete", move |_, args| {
                seen.lock().push(args.clone());
                answer.clone()
            });
            let app = AppCoordinator::new(store, engine, CoordinatorConfig::default());
            app.start();
            app.dispatch_action(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://personal.example/".into()),
                frame: None,
            })
            .unwrap();
            let toasts = || -> Vec<String> {
                let snap = app.store().snapshot();
                snap.windows
                    .values()
                    .flat_map(|window| window.chrome.toasts.iter())
                    .map(|toast| toast.message.clone())
                    .filter(|message| message.contains("“cold”"))
                    .collect()
            };
            assert!(app.engine_profile(&cold).is_none());
            let stays =
                |profile: &ProfileId| app.profile_folder(&app.store().snapshot(), profile).stays;
            assert!(stays(&ProfileId::default_profile()) && stays(&cold) && stays(&alias));

            delete_profiles(&app, vec![alias]);
            pump_parked(&app);
            assert!(asked.lock().is_empty() && !stays(&cold));

            delete_profiles(&app, vec![cold]);
            pump_parked(&app);
            assert_eq!(*asked.lock(), [json!({ "folder": "Profile separate" })]);
            assert_eq!(toasts(), Vec::from_iter(told));
        }
    }

    #[test]
    fn deleting_the_profile_in_the_default_folder_keeps_its_data_without_an_error() {
        let _scope = ControlScope::isolated();
        let work = ProfileId::new("work");
        let (app, engine, window) = app_with_profiles(
            "default-folder",
            &[("work", ProfileColor::Blue)],
            &work,
            |_| {},
        );
        pump_app(&app);
        let default = ProfileId::default_profile();
        assert!(app.profile_folder(&app.store().snapshot(), &default).stays);
        let kept = app.resolve_profile(&default).unwrap();
        let hidden =
            [(9_001, Purpose::Blocker), (9_002, Purpose::Offscreen)].map(|(raw, purpose)| {
                let hidden = EngineWindowId::from_raw(raw).unwrap();
                app.hidden(|book| book.add(hidden, kept, purpose));
                hidden
            });
        app.hidden(|book| book.tab_in(hidden[0], EngineTabId::from_raw(9_003).unwrap()));
        pump_parked(&app);
        assert!(
            hidden
                .iter()
                .all(|id| app.hidden_state(*id) == Some(HiddenState::Idle))
        );
        engine.take_calls();
        delete_profiles(&app, vec![default.clone()]);
        pump_parked(&app);
        let snap = app.store().snapshot();
        assert!(!snap.profiles.contains_key(&default));
        assert!(
            hidden
                .iter()
                .all(|id| app.hidden_state(*id) != Some(HiddenState::Idle))
        );
        assert!(
            snap.window(window.as_str())
                .unwrap()
                .chrome
                .toasts
                .is_empty()
        );
        assert!(!engine.calls().iter().any(|call| matches!(
            call,
            ardia_engine::mock::MockCall::Service { name, .. } if name == DELETE_PROFILE_DATA
        )));
    }

    #[test]
    fn case_alias_symlink_and_history_sharing_respect_canonical_folder_identity() {
        let _scope = ControlScope::isolated();
        let pid = ProfileId::new;
        let (lower, upper, prefixed) = (pid("work"), pid("Work"), pid("Profile work"));
        let profiles = [
            ("work", ProfileColor::Blue),
            ("Work", ProfileColor::Green),
            ("Profile work", ProfileColor::Purple),
        ];
        let (app, engine, _win) = app_with_profiles("case-and-alias", &profiles, &lower, |_| {});
        pump_app(&app);
        let snap = app.store().snapshot();
        let tab = snap
            .tabs
            .values()
            .find(|t| t.profile_id == lower && t.url == "https://work.example/")
            .unwrap()
            .id
            .clone();
        let (live_tab, work_ep) = (
            app.engine_tab(&tab).unwrap(),
            app.engine_profile(&lower).unwrap(),
        );
        let share = Action::ShareProfileData {
            profile: lower.clone(),
            with: prefixed.clone(),
        };
        app.dispatch_action(share).unwrap();
        pump_app(&app);
        assert_eq!(
            (app.engine_tab(&tab), app.engine_profile(&lower)),
            (Some(live_tab), Some(work_ep))
        );
        delete_profiles(&app, vec![prefixed.clone(), lower.clone()]);
        assert!(engine.profile_info(work_ep).is_ok());
        delete_profiles(&app, vec![upper]);
        assert!(engine.profile_info(work_ep).is_err());

        let dir = std::env::temp_dir().join(format!(
            "ardia-dir-identity-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let (work_dir, other_dir) = (dir.join("Profile work"), dir.join("Profile other"));
        std::fs::create_dir_all(&work_dir).unwrap();
        std::fs::create_dir_all(&other_dir).unwrap();
        assert_eq!(dir_identity_match(&work_dir, &other_dir), Some(false));
        assert_eq!(
            dir_identity_match(&work_dir, &dir.join("Profile missing")),
            Some(false)
        );
        #[cfg(unix)]
        {
            let office = dir.join("Profile Office");
            std::os::unix::fs::symlink(&work_dir, &office).unwrap();
            assert_eq!(dir_identity_match(&work_dir, &office), Some(true));
            assert_eq!(dir_identity_match(&other_dir, &office), Some(false));
        }
        let upper_dir = dir.join("Profile Work");
        if std::fs::metadata(&upper_dir).is_err() {
            std::fs::create_dir_all(&upper_dir).unwrap();
            assert_eq!(dir_identity_match(&work_dir, &upper_dir), Some(false));
        }
        #[cfg(unix)]
        {
            let (p_work, p_upper, p_office) = (pid("work"), pid("Work"), pid("Office"));
            let sym = [
                ("work", ProfileColor::Blue),
                ("Work", ProfileColor::Green),
                ("Office", ProfileColor::Purple),
            ];
            let root = dir.display().to_string();
            let (app, engine, _win) =
                app_with_profiles("symlink-delete-guard", &sym, &p_work, |e| {
                    e.set_profile_root(root);
                });
            pump_app(&app);
            let work_ep = app.engine_profile(&p_work).unwrap();
            delete_profiles(&app, vec![p_work, p_upper]);
            assert!(engine.profile_info(work_ep).is_ok());
            delete_profiles(&app, vec![p_office]);
            assert!(engine.profile_info(work_ep).is_err());
        }
        let _ = std::fs::remove_dir_all(&dir);

        let hist = [
            ("work", ProfileColor::Blue),
            ("Profile work", ProfileColor::Purple),
        ];
        let (app, _eng, _win) = app_with_profiles("share-alias-history", &hist, &lower, |e| {
            e.set_service_handler("ac_history_query", |_, _| {
                Ok(json!({ "entries": [{ "u": "https://work.example/page", "t": "Work Page", "n": 1, "v": [1_795_000_000_000_i64] }] }))
            });
        });
        let has = |url: &str| {
            let snap = app.store().snapshot();
            snap.history_of(&lower)
                .is_some_and(|h| h.entries().any(|e| e.url == url))
        };
        pump_parked(&app);
        assert!(has("https://work.example/page"));
        let visit = Action::RecordVisit {
            profile: lower.clone(),
            url: "https://webkit-only.example/".into(),
            title: "WebKit Only".into(),
            favicon: None,
        };
        app.dispatch_quietly(visit);
        assert!(has("https://webkit-only.example/"));
        let share = Action::ShareProfileData {
            profile: lower.clone(),
            with: prefixed,
        };
        app.dispatch_action(share).unwrap();
        pump_parked(&app);
        assert!(has("https://work.example/page") && has("https://webkit-only.example/"));
        let payload = json!({
            "profile": "/mock/Profile work",
            "changes": [{ "kind": "deleted", "urls": ["https://work.example/page"] }],
        });
        let ev = ServiceEvent {
            topic: "history.changed".into(),
            profile: Some("/mock/Profile work".into()),
            off_the_record: false,
            payload,
        };
        app.engine_history_changed(&ev);
        assert!(!has("https://work.example/page"));
    }
}
