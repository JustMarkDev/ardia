use ardia_engine::{
    AutofillPromptAction, DownloadCommand, PasswordPromptAction, PermissionResult, Services,
};
use ardia_state::TabId;
use ardia_state::actions::{Action, Outcome};
use ardia_state::tabs::FindState;
use ardia_ui::{HostCommand, UiHost};

use super::AppCoordinator;
use crate::prompts::RequestKind;

fn press_clock_seconds() -> f64 {
    if let Some(seconds) = super::platform::press_uptime_seconds() {
        return seconds;
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1.0, |d| d.as_secs_f64())
}

fn note_request_answer(
    kind: Option<RequestKind>,
    permissions: &[String],
    result: PermissionResult,
    remember: bool,
) {
    use ardia_telemetry::counts::count;
    if kind == Some(RequestKind::ExternalApp) {
        count(match (result, remember) {
            (PermissionResult::Accept, true) => "external_app_allows_always",
            (PermissionResult::Accept, false) => "external_app_allows",
            _ => "external_app_declines",
        });
        return;
    }
    if !permissions.iter().any(|name| name == "multipleDownloads") {
        return;
    }
    count("multiple_download_asks");
    match result {
        PermissionResult::Accept => {
            count("multiple_download_allows");
            crate::library_actions::note_multiple_downloads_allowed();
        }
        PermissionResult::Deny => count("multiple_download_blocks"),
        PermissionResult::Dismiss => {}
    }
}

impl AppCoordinator {
    pub(super) fn send_host_command(&self, cmd: HostCommand) {
        match cmd {
            HostCommand::SleepTabsFromMenu(tabs) => self.sleep_tabs_from_menu(tabs),
            HostCommand::Navigate(_window, tab, input) => {
                ardia_telemetry::journeys::begin_navigate(
                    tab.as_str(),
                    ardia_telemetry::ids::now_ms(),
                );
                if let Some(runtime) = self.bridge.lock().tab_runtime.get_mut(&tab) {
                    runtime.new_tab_shown = None;
                }
                self.dispatch(Action::Navigate { tab, input });
            }
            HostCommand::GoBack(tab) => self.go_back(tab),
            HostCommand::GoForward(tab) => {
                if self.hide_new_tab(&tab) || self.webkit_go_forward(&tab) {
                    return;
                }
                self.with_engine_tab(&tab, "go forward", |engine, id| engine.go_forward(id));
            }
            HostCommand::GoToOffset(tab, offset) => self.go_to_offset_in(&tab, offset),
            HostCommand::Reload(tab, ignore_cache) => self.reload(tab, ignore_cache),
            HostCommand::StopLoading(tab) => {
                self.bridge.lock().cancel_reload(&tab);
                self.cancel_late_new_tab_page(&tab);
                if self.internal_page_of(&tab).is_some() || self.webkit_stop(&tab) {
                    return;
                }
                self.with_engine_tab(&tab, "stop", |engine, id| engine.stop(id));
            }
            HostCommand::RecoverCrashedPage(tab) => self.reload(tab, false),
            HostCommand::ResolveUnresponsive(tab, exit) => self.resolve_unresponsive_in(&tab, exit),
            HostCommand::SetMuted(tab, muted) => self.dispatch(Action::SetMuted { tab, muted }),
            HostCommand::SetZoom(tab, factor) => {
                self.dispatch(Action::SetZoom { tab, zoom: factor })
            }
            HostCommand::ZoomStep(tab, direction) => {
                let direction = direction.clamp(-1, 1);
                if self.webkit_zoom_step(&tab, direction) {
                    return;
                }
                self.with_engine_tab(&tab, "zoom", |engine, id| engine.zoom_step(id, direction));
            }
            HostCommand::FindInPage {
                tab,
                query,
                forward,
            } => self.find_in_page(tab, query, forward),
            HostCommand::ReplaceInPage {
                tab,
                query,
                replacement,
                all,
            } => self.replace_in_tab(tab, query, replacement, all),
            HostCommand::StopFinding(tab) => self.stop_finding(tab),
            HostCommand::ToggleDevTools(tab) => self.toggle_devtools(tab),
            HostCommand::DevToolsTool(tab, tool) => {
                if let Err(problem) = self.run_devtools_tool(&tab, tool) {
                    log::debug!("DevTools button failed: {problem}");
                }
            }
            HostCommand::ShowDevToolsPanel(tab, panel) => {
                if let Err(problem) = self.show_devtools_for(&tab, panel) {
                    log::debug!("DevTools didn't open its panel: {problem}");
                }
            }
            HostCommand::EnterPip(tab) => self.enter_pip(tab),
            HostCommand::ToggleMediaPip(tab) => self.toggle_pip_for(tab),
            HostCommand::Media(tab, action) => self.run_media_action(tab, action),
            HostCommand::DismissPlayer(tab) => self.dismiss_media_player(&tab),
            HostCommand::ShareTab(tab) => self.share_tab(tab),
            HostCommand::CopyScreenshot(tab) => {
                if let Err(why) = self.capture_visible_page_in(&tab) {
                    log::warn!("copy screenshot refused: {why}");
                }
            }
            HostCommand::Download(id, command) => self.download_command(id, command),
            HostCommand::OpenDownload(path) => drop(self.open_download_file(&path)),
            HostCommand::ToggleOpenWhenDone(id) => self.toggle_opening_when_done(id),
            HostCommand::RevealPath(path) => {
                crate::native_ui::reveal_path(&path);
            }
            HostCommand::OpenPath(path) => {
                self.open_file_path(&path);
            }
            HostCommand::OpenFile(window) => {
                if let Err(problem) = self.choose_files_to_open(Some(window)) {
                    log::debug!("Open File didn't start: {problem}");
                }
            }
            HostCommand::ResolvePermission {
                request,
                result,
                remember,
            } => self.resolve_request(&request, result, remember),
            HostCommand::ResolvePasswordPrompt {
                tab,
                generation,
                action,
                username,
                password,
            } => self.answer_password_prompt(tab, generation, action, username, password),
            HostCommand::ResolveAutofillPrompt {
                tab,
                prompt,
                action,
            } => self.resolve_autofill_prompt(tab, prompt, action),
            HostCommand::Page(tab, command) => {
                if let Err(problem) = self.run_page_command(&tab, command) {
                    log::debug!("{command:?} didn't run: {problem}");
                }
            }
            HostCommand::JumpToSelection(tab) => self.jump_to_selection_in(&tab),
            HostCommand::ClearSiteData(tab) => self.clear_site_data_of(tab),
            HostCommand::ExitPageFullScreen(tab) => self.exit_page_full_screen(tab),
            HostCommand::RunBookmarklet(tab, url) => self.run_bookmarklet_in(&tab, &url),
            HostCommand::RefreshSitePanel(tab) => self.refresh_site_panel_for(tab),
            HostCommand::SiteAnswer(tab, answer) => self.site_answer_for(tab, answer),
            HostCommand::ToggleReader(tab) => self.toggle_reader_in(&tab),
        }
    }

    pub(super) fn cancel_ended_downloads(&self, outcome: &Outcome) {
        for ended in &outcome.ended_downloads {
            self.command_download(
                ended.id.to_string(),
                ended.profile.clone().unwrap_or_default(),
                DownloadCommand::Cancel,
            );
        }
    }

    pub(super) fn remove_engine_downloads(&self, outcome: &Outcome) {
        let engine_rows = outcome.removed_downloads.iter().filter(|d| {
            ardia_state::downloads::is_engine_download_id(d.id.as_str())
                && !crate::webkit::downloads::handles(d.id.as_str())
        });
        for removed in engine_rows {
            let profile = removed.profile.as_deref().unwrap_or_default();
            self.remove_from_engine(profile, removed.id.as_str());
        }
    }

    pub(crate) fn remove_from_engine(&self, profile: &str, id: &str) {
        let Some(engine) = self.engine() else { return };
        let reply = Services::new(engine.as_ref(), profile)
            .downloads()
            .command(id, DownloadCommand::Remove);
        let (me, id) = (self.weak(), id.to_owned());
        self.spawn(async move {
            match reply.await {
                Ok(_) => {
                    ardia_telemetry::counts::count("downloads_removed_from_engine_history");
                    if let Some(me) = me.upgrade() {
                        me.dispatch_quietly(Action::ForgetEngineRemovals { ids: vec![id] });
                    }
                }
                Err(problem) => {
                    log::debug!("the engine kept a download the list let go of: {problem}")
                }
            }
        });
    }

    fn command_download(&self, download_id: String, profile_dir: String, command: DownloadCommand) {
        if crate::webkit::downloads::handles(&download_id) {
            crate::webkit::downloads::command(command.as_str(), &download_id);
            return;
        }
        let Some(engine) = self.engine() else {
            return;
        };
        let reply = Services::new(engine.as_ref(), &profile_dir)
            .downloads()
            .command(&download_id, command);
        self.spawn(async move {
            if let Err(problem) = reply.await {
                log::warn!("the download command didn't run: {problem}");
            }
        });
    }

    fn resolve_request(&self, request_id: &str, result: PermissionResult, remember: bool) {
        if result == PermissionResult::Accept {
            self.ensure_system_access_for(request_id);
        }
        if self.webkit_resolve_notification_permission(request_id, result, remember)
            || self.webkit_resolve_capture_permission(request_id, result, remember)
        {
            let tab = self.bridge.lock().prompts.settle_request(request_id);
            if let Some(tab) = tab {
                self.publish_prompts(&tab);
            }
            return;
        }
        let Some(engine) = self.engine() else {
            return;
        };
        let request = self.bridge.lock().prompts.request(request_id);
        note_request_answer(
            request.as_ref().map(|(_, kind)| *kind),
            &self.bridge.lock().prompts.permissions_of(request_id),
            result,
            remember,
        );
        let outcome = match request.map(|(_, kind)| kind) {
            Some(RequestKind::ExternalApp) => engine.resolve_external_app(
                request_id,
                result == PermissionResult::Accept,
                remember,
            ),
            _ => engine.resolve_permission(request_id, result, remember),
        };
        if let Err(problem) = outcome {
            log::warn!("couldn't answer {request_id}: {problem}");
        }
        let tab = self.bridge.lock().prompts.settle_request(request_id);
        if let Some(tab) = tab {
            self.publish_prompts(&tab);
        }
    }

    fn ensure_system_access_for(&self, request_id: &str) {
        let (permissions, tab) = {
            let bridge = self.bridge.lock();
            (
                bridge.prompts.permissions_of(request_id),
                bridge.prompts.request(request_id).map(|(tab, _)| tab),
            )
        };
        let window = tab.and_then(|tab| {
            self.store
                .snapshot()
                .tab(tab.as_str())
                .map(|t| t.window_id.clone())
        });
        if permissions.iter().any(|kind| kind == "notifications") {
            self.ensure_notification_permission(window.clone());
        }
        if permissions
            .iter()
            .any(|kind| kind == "location" || kind == "geolocation")
        {
            self.ensure_location_permission(window);
        }
    }

    fn clear_site_data_of(&self, tab: TabId) {
        let state = self.store.snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return;
        };
        let Some(origin) = ardia_ui::content::toolbar_menus::site_origin(&listed.url) else {
            return;
        };
        let host = origin.split("://").nth(1).unwrap_or(&origin).to_owned();
        let answer = self.ask_in_window(
            &listed.window_id,
            ardia_ui::Confirmation {
                title: format!("Clear cookies and site data for {host}?"),
                message: "You'll be signed out of this site, and its offline data will be deleted."
                    .to_owned(),
                confirm: "Clear".to_owned(),
                destructive: true,
            },
        );
        let profile = listed.profile_id.clone();
        let container = listed.container_id.as_ref().map(ToString::to_string);
        let me = self.me.clone();
        self.spawn(async move {
            if !answer.await.unwrap_or(false) {
                return;
            }
            let Some(me) = me.upgrade() else {
                return;
            };
            let Some(engine) = me.engine() else {
                return;
            };
            let carry_profile = me.store.snapshot().engine_profile(&profile);
            let outcome = match me.service_profile_dir(&profile) {
                Some(dir) => {
                    me.clear_site_of(
                        engine,
                        &profile,
                        container.as_deref(),
                        dir,
                        carry_profile,
                        &origin,
                    )
                    .await
                }
                None => None,
            };
            let (note, complete) = crate::site::site_clear_note(outcome.as_ref());
            if !complete {
                log::warn!("site data for {origin} was only partially cleared");
            }
            let now = me.store.snapshot();
            let same = now.tab(tab.as_str()).is_some_and(|t| {
                let current_container = t.container_id.as_ref().map(ToString::to_string);
                t.profile_id == profile
                    && current_container.as_deref() == container.as_deref()
                    && ardia_ui::content::toolbar_menus::site_origin(&t.url)
                        .is_some_and(|current_origin| current_origin == origin)
            });
            if same {
                if outcome.is_some() {
                    me.send(HostCommand::Reload(tab.clone(), false));
                }
                me.note_site_cleared(&tab, note);
            }
        });
    }

    fn answer_password_prompt(
        &self,
        tab: TabId,
        generation: Option<u64>,
        action: PasswordPromptAction,
        username: Option<String>,
        password: Option<String>,
    ) {
        if self.webkit_resolve_password(&tab, action, username.as_deref(), password.as_deref()) {
            if self.bridge.lock().prompts.clear_password(&tab) {
                self.publish_prompts(&tab);
            }
            return;
        }
        let Some(shown) = self.bridge.lock().prompts.shown_password(&tab) else {
            log::info!("{tab} shows no password prompt to answer");
            return;
        };
        if generation.is_some_and(|clicked| clicked != shown.generation()) {
            ardia_telemetry::counts::count("prompt_answers_refused");
            log::info!("{tab}'s password prompt changed before the answer arrived");
            return;
        }
        if self.engine_tab_refuses(&tab, "answer the password prompt", |engine, id| {
            engine.resolve_shown_password_prompt(
                id,
                &shown,
                action,
                username.as_deref(),
                password.as_deref(),
            )
        }) {
            ardia_telemetry::counts::count("prompt_answers_refused");
            return;
        }
        if self.bridge.lock().prompts.clear_password(&tab) {
            self.publish_prompts(&tab);
        }
    }

    fn sleep_tabs_from_menu(&self, tabs: Vec<TabId>) {
        self.bridge.lock().lifecycle.note_menu_sleeps(
            &tabs,
            ardia_state::store::now_ms(),
            crate::counted::token(),
        );
        self.dispatch(Action::SleepTabs { tabs });
    }

    fn go_back(&self, tab: TabId) {
        if self.back_from_internal_page(&tab) || self.go_back_across_engines(&tab) {
            return;
        }
        if self.show_new_tab_behind(&tab) {
            return;
        }
        if self.webkit_go_back(&tab) {
            return;
        }
        self.with_engine_tab(&tab, "go back", |engine, id| engine.go_back(id));
    }

    pub(crate) fn reload_accepted(&self, tab: &TabId) {
        {
            let mut bridge = self.bridge.lock();
            bridge.cancel_reload(tab);
            bridge.pending_openings.remove(tab);
            bridge.new_tab_pages.cancel_waiter(tab);
        }
        self.clear_new_tab_home(tab);
    }

    fn reload(&self, tab: TabId, ignore_cache: bool) {
        if self.reload_internal_page(&tab) {
            return;
        }
        self.note_reload(&tab);
        if self.webkit_reload(&tab, ignore_cache) {
            self.reload_accepted(&tab);
            return;
        }
        let Some(engine_tab) = self.engine_tab(&tab) else {
            self.retry_unmaterialized_tab(&tab, ignore_cache);
            return;
        };
        let Some(engine) = self.engine() else {
            log::debug!("{tab} has no page yet to reload");
            return;
        };
        let result = if ignore_cache {
            engine.reload_ignoring_cache(engine_tab)
        } else {
            engine.reload(engine_tab)
        };
        match result {
            Ok(()) => self.reload_accepted(&tab),
            Err(ardia_engine::EngineError::Failed(message))
                if message.contains("still opening") =>
            {
                self.bridge.lock().defer_reload(&tab, ignore_cache);
            }
            Err(problem) if problem.is_gone() => {
                let eligible = self.store.read(|state| {
                    state.tab(tab.as_str()).is_some_and(|listed| {
                        !listed.page.is_asleep()
                            && !matches!(
                                listed.page.kind,
                                ardia_state::model::PageKind::Frozen { .. }
                            )
                    })
                });
                if eligible {
                    self.bridge.lock().defer_reload(&tab, ignore_cache);
                } else {
                    self.bridge.lock().cancel_reload(&tab);
                }
            }
            Err(problem) => {
                log::warn!("{tab} couldn't reload: {problem}");
            }
        }
    }

    fn find_in_page(&self, tab: TabId, query: String, forward: bool) {
        let state = self.store.snapshot();
        let current = state
            .tab(tab.as_str())
            .map(|t| t.live.find.clone())
            .unwrap_or_default();
        let fresh = current.query != query;
        self.dispatch(Action::SetFind {
            tab: tab.clone(),
            find: FindState {
                open: true,
                query: query.clone(),
                count: if fresh { None } else { current.count },
                ..current
            },
        });
        if self.webkit_find(&tab, &query, forward) {
        } else if query.is_empty() {
            self.with_engine_tab(&tab, "stop finding", |engine, id| engine.stop_finding(id));
        } else {
            self.find_after_keeping_the_field(tab, query, forward);
        }
    }

    fn stop_finding(&self, tab: TabId) {
        if !self.webkit_stop_finding(&tab) {
            self.with_engine_tab(&tab, "stop finding", |engine, id| engine.stop_finding(id));
        }
        let stopped = Action::SetFind {
            tab,
            find: FindState::default(),
        };
        super::new_tab::dispatch(self, stopped);
    }

    fn enter_pip(&self, tab: TabId) {
        if self.webkit_set_pip(&tab, true, false) {
            return;
        }
        let (Some(engine_tab), Some(engine)) = (self.engine_tab(&tab), self.engine()) else {
            return;
        };
        let reply = engine.enter_pip(engine_tab, press_clock_seconds());
        self.spawn(async move {
            if let Err(problem) = reply.await {
                log::debug!("picture in picture didn't start: {problem}");
            }
        });
    }

    fn share_tab(&self, tab: TabId) {
        let state = self.store.snapshot();
        let Some(url) = state
            .tab(tab.as_str())
            .map(|t| t.url.clone())
            .filter(|url| !url.is_empty())
        else {
            return;
        };
        self.share_url(&tab, &url);
    }

    fn download_command(&self, download_id: String, command: DownloadCommand) {
        let profile_dir = self
            .store
            .snapshot()
            .downloads
            .get(&download_id)
            .and_then(|d| d.profile.clone())
            .unwrap_or_default();
        self.command_download(download_id, profile_dir, command);
    }

    fn resolve_autofill_prompt(&self, tab: TabId, prompt_id: i64, action: AutofillPromptAction) {
        if self.webkit_resolve_autofill(&tab, prompt_id, action) {
            return;
        }
        if self.engine_tab_refuses(&tab, "answer autofill", |engine, id| {
            engine.resolve_autofill_prompt(id, prompt_id, action)
        }) {
            ardia_telemetry::counts::count("prompt_answers_refused");
            return;
        }
        if self
            .bridge
            .lock()
            .prompts
            .clear_autofill(&tab, Some(prompt_id))
        {
            self.publish_prompts(&tab);
        }
    }

    fn exit_page_full_screen(&self, tab_id: TabId) {
        if crate::webkit::page::has(&tab_id) {
            crate::webkit::page::exit_fullscreen(&tab_id);
            return;
        }
        self.with_engine_tab(&tab_id, "leave full screen", |engine, tab| {
            engine.tab_command(tab, ardia_engine::TabCommand::ExitFullscreen)
        });
    }
}
