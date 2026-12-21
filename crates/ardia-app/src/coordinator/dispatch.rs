use std::sync::Arc;

use ardia_engine::{EngineProfileId, EngineTabId};
use ardia_state::actions::{Action, ActionError, Outcome};
use ardia_state::{ProfileId, TabId, WindowId};
use ardia_ui::host_data::HostTopics;

use super::{AppCoordinator, ContainerData, ShellEffect};

impl AppCoordinator {
    fn flush_frames_of(&self, tabs: &[TabId]) {
        if tabs.is_empty() {
            return;
        }
        let state = self.store.snapshot();
        let mut windows: Vec<&WindowId> = tabs
            .iter()
            .filter_map(|tab| state.tab(tab.as_str()).map(|t| &t.window_id))
            .collect();
        windows.sort_unstable();
        windows.dedup();
        for window in windows {
            if crate::window_frames::flush(window) {
                ardia_telemetry::counts::count("window_frames_flushed_on_tab_close");
            }
        }
    }

    pub(crate) fn dispatch_quietly(&self, action: Action) -> Option<Outcome> {
        let name = action_name(&action);
        let closing = self.pages_closed_by(&action);
        let intent = match &action {
            Action::DeleteProfile { .. }
            | Action::SwitchProfile { .. }
            | Action::OpenWindow { .. }
            | Action::OpenBackgroundWindow { .. }
            | Action::ReopenClosed { .. }
            | Action::RestoreClosed { .. }
            | Action::DeleteContainer { .. }
            | Action::OpenLastWindowOrNew
            | Action::ShareProfileData { .. } => Intent::of(&action, self),
            _ => Intent::None,
        };
        match self.store.dispatch(action) {
            Ok(outcome) => {
                self.prune_reloads();
                self.cancel_ended_downloads(&outcome);
                self.remove_engine_downloads(&outcome);
                self.retire_unloaded(&closing.unloaded);
                self.follow_through(intent, &outcome);
                Some(outcome)
            }
            Err(problem) => {
                log::debug!("{name} changed nothing: {problem}");
                None
            }
        }
    }

    pub(crate) fn conditional_dispatcher(&self) -> ardia_ui::host::ConditionalDispatch {
        let me = self.weak();
        Box::new(move |action, commits| {
            me.upgrade()
                .is_some_and(|me| me.dispatch_quietly_if(action, commits).is_some())
        })
    }

    pub(crate) fn dispatch_quietly_if(
        &self,
        action: Action,
        commits: impl FnOnce(&ardia_state::BrowserState) -> bool,
    ) -> Option<Outcome> {
        let outcome = self.store.dispatch_if(action, commits).ok().flatten()?;
        self.cancel_ended_downloads(&outcome);
        self.remove_engine_downloads(&outcome);
        Some(outcome)
    }

    pub fn dispatch_action(&self, action: Action) -> Result<Outcome, ActionError> {
        use ardia_profile::trace::flight::{ActionKind, EventKind, note};
        let kind = match &action {
            Action::NewTab { .. } => ActionKind::Open,
            Action::ActivateTab { .. } | Action::SelectTabAt { .. } | Action::CycleTab { .. } => {
                ActionKind::Select
            }
            Action::CloseTabs { .. } => ActionKind::Close,
            Action::Navigate { .. } => ActionKind::Navigate,
            Action::UpdatePage { .. } => ActionKind::Update,
            Action::SwitchProfile { .. } => ActionKind::SwitchProfile,
            Action::SetCommandBar { .. } => ActionKind::CommandBar,
            _ => ActionKind::Other,
        };
        note(EventKind::Action, kind as u16, 0);
        self.note_close_request(&action);
        match &action {
            Action::SetPopover {
                window,
                popover: Some(_),
            } => self.close_popup(window),
            Action::SetCommandBar { window, state } if state.open => self.close_popup(window),
            _ => {}
        }
        if let Action::ActivateTab { tab } = &action
            && self.hands_off_pin(tab, None)
        {
            return Ok(Outcome::default());
        }
        let navigated_directly = matches!(action, Action::Navigate { .. });
        let action = match action {
            Action::ReturnToPinnedUrl { tab } => self.return_to_pinned(tab)?,
            other => other,
        };
        let action = match self.gate_opening_action(action) {
            crate::control_decide::Gated::Proceed(action) => *action,
            crate::control_decide::Gated::Done(outcome) => return Ok(*outcome),
            crate::control_decide::Gated::Fail(err) => return Err(err),
        };
        if self.guard_shared_removal(&action) {
            return Ok(Outcome::default());
        }
        if self.side.is_owner() && self.warn_before(&action) {
            return Ok(Outcome::default());
        }
        if let Action::Navigate { tab, input } = &action {
            self.note_leaving_new_tab(tab);
            if navigated_directly {
                self.note_typed_new_tab_page(tab, input);
            }
        }
        match &action {
            Action::SetMuted { tab, .. } => self.send_mute_again(tab),
            Action::RemoveHistory { profile, url } => {
                self.forget_history_in_engine(profile, std::slice::from_ref(url))
            }
            Action::RemoveHistoryPages { profile, urls } => {
                self.forget_history_in_engine(profile, urls)
            }
            Action::UpdateSettings {
                patch,
                from_sync: false,
            } => ardia_ui::settings::panes::note_settings_picks(patch),
            Action::ClearRecentlyClosed { window } => {
                let gone = ardia_state::closed::recently_closed_to_clear(
                    &self.store.snapshot(),
                    window.as_ref(),
                )
                .len() as u64;
                if gone > 0 {
                    ardia_telemetry::counts::count("recently_closed_clears");
                    ardia_telemetry::counts::add("recently_closed_entries_cleared", gone);
                }
            }
            _ => {}
        }
        if let Action::CloseWindow { window } = &action {
            crate::window_frames::flush(window);
            if self.is_shutting_down() {
                log::debug!("{window} stays in the session while Ardia quits");
                return Ok(Outcome::default());
            }
            crate::little_handoff::close_asked(self, window);
            if self.close_through_engine(window) {
                return Ok(Outcome::default());
            }
        }
        let closing = self.pages_closed_by(&action);
        if !matches!(action, Action::CloseWindow { .. }) {
            self.flush_frames_of(&closing.all());
        }
        if self.side.is_owner() && self.ask_before_closing(&action, &closing) {
            return Ok(Outcome::default());
        }
        let intent = Intent::of(&action, self);
        let retry_hint = self.profile_retried_by(&action);
        let counted = dispatched_counts(&action);
        let promoting = match &action {
            Action::PromoteLittleArdia { window } => Some(window.clone()),
            _ => None,
        };
        let arranged = self.arrangement_before(&action);
        let blank_tab =
            matches!(&action, Action::NewTab { tab, .. } if tab.url.is_none() && !tab.background);
        let click = match &action {
            Action::ActivateTab { tab } => self.store.read(|state| {
                let target = state.tab(tab.as_str())?;
                let from = state.active_tab(target.window_id.as_str())?;
                Some((Arc::clone(from), self.clock_now()))
            }),
            _ => None,
        };
        let outcome = self.store.dispatch(action)?;
        if let Some((from, at)) = click
            && let Some(shown) = self.store.snapshot().active_tab(from.window_id.as_str())
            && shown.id != from.id
        {
            self.bridge
                .lock()
                .strip_follow
                .clicked(&from.window_id, &from.id, &shown.id, at);
        }
        if let Some(before) = arranged {
            self.remember_move(before);
        }
        if let Some(window) = promoting.as_ref() {
            crate::little_handoff::promoted(window);
        }
        self.prune_reloads();
        let retry_profile = self.resolved_retry_profile(retry_hint, &outcome);
        if let Some(profile) = retry_profile {
            self.clear_profile_failures(&profile);
        }
        self.cancel_ended_downloads(&outcome);
        self.remove_engine_downloads(&outcome);
        for (field, by) in counted.into_iter().chain(outcome.counts.iter().copied()) {
            ardia_telemetry::counts::add(field, by);
        }
        self.retire_unloaded(&closing.unloaded);
        self.follow_through(intent, &outcome);
        if self.side.is_owner() && self.is_started() {
            self.reconcile();
            if let Some(tab) = outcome.tab.as_ref().filter(|_| blank_tab) {
                self.warm_spare_renderer_for_blank_tab(tab);
            }
        } else {
            self.mark_dirty();
        }
        if promoting.is_some()
            && let Some(window) = outcome.window.clone()
        {
            self.effect(ShellEffect::FocusWindow { window });
        }
        Ok(outcome)
    }

    fn follow_through(&self, intent: Intent, outcome: &Outcome) {
        for tab in &outcome.replacement_tabs {
            self.open_new_tab_home_in(tab);
        }
        match intent {
            Intent::None => {}
            Intent::ShowsProfile => self.password_app_profile_shown(),
            Intent::MayRevealProfile(before) => {
                let after = self.store.read(crate::password_app_pairing::shown_profiles);
                if after.iter().any(|profile| !before.contains(profile)) {
                    self.password_app_profile_shown();
                }
            }
            Intent::Navigate(tab) => self.load_navigation(&tab),
            Intent::NavigateIfMoved => {
                if let Some(tab) = &outcome.tab {
                    self.load_navigation(tab);
                }
            }
            Intent::Duplicate(source) => {
                if let Some(copy) = outcome.tab.clone() {
                    self.duplicate_in_engine(&source, &copy);
                }
            }
            Intent::DeleteProfile {
                profile,
                webkit_store,
                folder,
                engine_profile,
                shared_engine,
                shared_containers,
            } => {
                for container in shared_containers {
                    self.delete_container_data(container);
                }
                self.advance_webkit_profile_binding_epoch(&profile);
                self.forget_webkit_cookie_profile(&webkit_store);
                self.forget_profile_binding(&profile);
                if let Some(engine_profile) = engine_profile {
                    self.bridge
                        .lock()
                        .lifecycle
                        .profiles
                        .orphaned
                        .retain(|_, current| *current != engine_profile);
                    self.delete_engine_profile(engine_profile);
                    self.release_hidden_of_profile(engine_profile);
                } else if let Some(shared_engine) = shared_engine {
                    self.leave_to_idle_sweep(folder, shared_engine);
                }
            }
            Intent::DeleteContainer(container) => self.delete_container_data(container),
            Intent::ShareProfileData {
                profile,
                previous_key,
                previous_folder,
                previous_engine,
            } => {
                let state = self.store.snapshot();
                if state.engine_profile(&profile) != previous_key {
                    self.advance_webkit_profile_binding_epoch(&profile);
                    self.forget_webkit_cookie_profile(&previous_key);
                }
                if crate::reconcile::canonical_profile_folder(&state, &profile) != previous_folder {
                    self.forget_profile_binding(&profile);
                    self.signal.emit(HostTopics::EXTENSIONS);
                    self.signal.emit(ardia_ui::host_data::HostTopics::SYNC);
                    let moved_tabs: Vec<(TabId, EngineTabId)> = {
                        let bridge = self.bridge.lock();
                        bridge
                            .tabs
                            .iter()
                            .filter(|(tab, _)| {
                                state.tab(tab.as_str()).is_some_and(|listed| {
                                    listed.profile_id == profile
                                        || (listed.profile_id.is_incognito()
                                            && listed.profile_id.incognito_original() == profile)
                                })
                            })
                            .map(|(tab, engine_tab)| (tab.clone(), *engine_tab))
                            .collect()
                    };
                    let engine = self.engine().filter(|engine| engine.is_started());
                    if let Some(engine) = &engine {
                        for (tab, engine_tab) in moved_tabs {
                            self.retire_engine_tab(&tab, engine_tab, engine);
                        }
                    }
                    let still_used = state.profiles.keys().any(|other| {
                        crate::idle_profiles::same_profile_folder(
                            &state,
                            other,
                            &previous_folder,
                            engine.as_deref(),
                        )
                    });
                    if let Some(old_engine) = previous_engine {
                        let bound_elsewhere = self
                            .bridge
                            .lock()
                            .profiles
                            .iter()
                            .any(|(_, id)| id == old_engine);
                        if !still_used && !bound_elsewhere {
                            self.release_abandoned_engine_profile(
                                &previous_folder,
                                old_engine,
                                engine.as_deref(),
                            );
                        } else if !bound_elsewhere
                            && crate::idle_profiles::unloadable(&previous_folder)
                        {
                            {
                                let mut bridge = self.bridge.lock();
                                bridge
                                    .lifecycle
                                    .profiles
                                    .orphaned
                                    .insert(previous_folder.clone(), old_engine);
                                bridge.lifecycle.profiles.had_pages.insert(previous_folder);
                            }
                            self.wake_lifecycle();
                        }
                    }
                } else {
                    let current_key = state.engine_profile(&profile);
                    if previous_key != current_key {
                        {
                            let mut bridge = self.bridge.lock();
                            if bridge.profile_keys.contains_key(&profile) {
                                bridge.profile_keys.insert(profile.clone(), current_key);
                            }
                            bridge.history_loaded.remove(&profile);
                        }
                        if let Some(previous) = state.history.get(&previous_key)
                            && !previous.is_empty()
                        {
                            self.carry_alias_history(&state, &profile, previous.clone());
                        }
                        self.signal.emit(ardia_ui::host_data::HostTopics::SYNC);
                    }
                }
            }
        }
    }

    fn profile_retried_by(&self, action: &Action) -> Option<ProfileId> {
        match action {
            Action::SwitchProfile { profile, .. }
            | Action::ShareProfileData { profile, .. }
            | Action::OpenBackgroundWindow { profile, .. }
            | Action::OpenWindow {
                profile: Some(profile),
                ..
            } => Some(profile.clone()),
            Action::ActivateTab { tab } | Action::Navigate { tab, .. } => self
                .store
                .snapshot()
                .tab(tab.as_str())
                .map(|listed| listed.profile_id.clone()),
            _ => None,
        }
    }

    fn resolved_retry_profile(
        &self,
        hint: Option<ProfileId>,
        outcome: &Outcome,
    ) -> Option<ProfileId> {
        let state = self.store.snapshot();
        if let Some(tab) = outcome.tab.as_ref().and_then(|id| state.tab(id.as_str())) {
            return Some(tab.profile_id.clone());
        }
        if let Some(window) = outcome
            .window
            .as_ref()
            .and_then(|id| state.window(id.as_str()))
        {
            return Some(window.profile_id.clone());
        }
        hint
    }

    fn close_through_engine(&self, window: &WindowId) -> bool {
        if self.is_shutting_down() || !self.side.is_owner() {
            return false;
        }
        let Some(engine_window) = self.bridge.lock().windows.by_left(window).copied() else {
            return false;
        };
        let Some(engine) = self.engine().filter(|engine| engine.is_started()) else {
            return false;
        };
        self.announce_extension_window_closing(window, engine_window, engine.as_ref());
        self.bridge
            .lock()
            .closing_windows
            .insert(engine_window, crate::counted::token());
        match engine.close_window(engine_window) {
            Ok(()) => true,
            Err(problem) => {
                log::warn!("the engine couldn't close {window}: {problem}");
                self.bridge.lock().closing_windows.remove(&engine_window);
                self.bridge.lock().windows.remove_left(window);
                false
            }
        }
    }
}

enum Intent {
    None,
    Navigate(TabId),
    NavigateIfMoved,
    Duplicate(TabId),
    DeleteProfile {
        profile: ProfileId,
        webkit_store: String,
        folder: String,
        engine_profile: Option<EngineProfileId>,
        shared_engine: Option<EngineProfileId>,
        shared_containers: Vec<ContainerData>,
    },
    DeleteContainer(ContainerData),
    ShareProfileData {
        profile: ProfileId,
        previous_key: String,
        previous_folder: String,
        previous_engine: Option<EngineProfileId>,
    },
    ShowsProfile,
    MayRevealProfile(Vec<ProfileId>),
}

impl Intent {
    fn of(action: &Action, coordinator: &AppCoordinator) -> Self {
        match action {
            Action::Navigate { tab, .. } => Intent::Navigate(tab.clone()),
            Action::SetPinnedUrl { url: Some(_), .. } => Intent::NavigateIfMoved,
            Action::DuplicateTab { tab, .. } => Intent::Duplicate(tab.clone()),
            Action::SwitchProfile { .. }
            | Action::OpenWindow { .. }
            | Action::OpenBackgroundWindow { .. } => Intent::ShowsProfile,
            Action::ReopenClosed { .. }
            | Action::RestoreClosed { .. }
            | Action::OpenLastWindowOrNew => Intent::MayRevealProfile(
                coordinator
                    .store
                    .read(crate::password_app_pairing::shown_profiles),
            ),
            Action::DeleteProfile { profile } => {
                let state = coordinator.store.snapshot();
                let folder = crate::reconcile::canonical_profile_folder(&state, profile);
                let engine = coordinator.engine();
                let current_engine = coordinator
                    .engine_profile(profile)
                    .map(|id| (folder.clone(), id))
                    .or_else(|| {
                        coordinator
                            .bridge
                            .lock()
                            .lifecycle
                            .profiles
                            .orphaned
                            .iter()
                            .find(|(other, _)| {
                                crate::idle_profiles::same_folder(other, &folder, engine.as_deref())
                            })
                            .map(|(other, id)| (other.clone(), *id))
                    });
                let shared = state.profiles.keys().any(|other| {
                    other != profile
                        && (crate::idle_profiles::same_profile_folder(
                            &state,
                            other,
                            &folder,
                            engine.as_deref(),
                        ) || current_engine.as_ref().is_some_and(|(owner_folder, id)| {
                            coordinator.engine_profile(other) == Some(*id)
                                || crate::idle_profiles::same_profile_folder(
                                    &state,
                                    other,
                                    owner_folder,
                                    engine.as_deref(),
                                )
                        }))
                });
                let current_engine = current_engine.map(|(_, id)| id);
                let shared_containers = state
                    .profiles
                    .get(profile)
                    .filter(|_| shared)
                    .map(|owner| {
                        owner
                            .containers
                            .iter()
                            .map(|c| coordinator.container_data(&state, profile, &c.id))
                            .collect()
                    })
                    .unwrap_or_default();
                Intent::DeleteProfile {
                    shared_containers,
                    profile: profile.clone(),
                    webkit_store: state.engine_profile(profile),
                    folder,
                    engine_profile: (!shared).then_some(current_engine).flatten(),
                    shared_engine: shared.then_some(current_engine).flatten(),
                }
            }
            Action::DeleteContainer { profile, container } => {
                let state = coordinator.store.snapshot();
                Intent::DeleteContainer(coordinator.container_data(&state, profile, container))
            }
            Action::ShareProfileData { profile, .. } => {
                let state = coordinator.store.snapshot();
                let previous_key = state.engine_profile(profile);
                let previous_folder = crate::reconcile::canonical_profile_folder(&state, profile);
                let engine = coordinator.engine();
                let previous_engine = coordinator.engine_profile(profile).or_else(|| {
                    coordinator
                        .bridge
                        .lock()
                        .lifecycle
                        .profiles
                        .orphaned
                        .iter()
                        .find(|(other, _)| {
                            crate::idle_profiles::same_folder(
                                other,
                                &previous_folder,
                                engine.as_deref(),
                            )
                        })
                        .map(|(_, id)| *id)
                });
                Intent::ShareProfileData {
                    profile: profile.clone(),
                    previous_key,
                    previous_folder,
                    previous_engine,
                }
            }
            _ => Intent::None,
        }
    }
}

fn dispatched_counts(action: &Action) -> Vec<(&'static str, u64)> {
    match action {
        Action::ToggleSidebar { .. } => vec![("auto_hide_tabs_toggles", 1)],
        Action::NewTab { tab, .. } if tab.url.as_deref() == Some("chrome://settings") => {
            vec![("chrome_settings_opens", 1)]
        }
        Action::MoveBookmarks { ids, .. } if !ids.is_empty() => {
            vec![("bookmark_moves", 1), ("bookmarks_moved", ids.len() as u64)]
        }
        Action::UpdateSettings {
            patch,
            from_sync: false,
        } => match patch
            .get("busyTabWarnings")
            .and_then(serde_json::Value::as_bool)
        {
            Some(true) => vec![("busy_tab_warnings_turned_on", 1)],
            Some(false) => vec![("busy_tab_warnings_turned_off", 1)],
            None => Vec::new(),
        },
        _ => Vec::new(),
    }
}

pub fn action_name(action: &Action) -> String {
    let shown = format!("{action:?}");
    let end = shown.find([' ', '{', '(']).unwrap_or(shown.len());
    shown[..end].to_owned()
}
