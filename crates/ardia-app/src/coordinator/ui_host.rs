use std::sync::Arc;
use std::sync::atomic::Ordering;

use ardia_engine::{EngineBackend, Rect};
use ardia_state::actions::Action;
use ardia_state::{BrowserStore, ProfileId, TabId, WindowId};
use ardia_theme::IconTheme;
use ardia_ui::host_data::{
    CastPanel, ExtensionList, ExtensionPopupView, HostSignal, HostTopics, ImportProgress,
    SyncStatus,
};
use ardia_ui::{HostCommand, HostTabView, UiHost, UtilityWindowKind};
use gpui::AnyWindowHandle;

use super::{AppCoordinator, PAGE_DRAW_STATE_SCRIPT, ShellEffect, action_name, platform, top_app};

fn plugin_route(
    v3: Option<&Arc<crate::plugins::v3::Manager>>,
) -> crate::plugins::v3::settings_route::Route<'_> {
    crate::plugins::v3::settings_route::Route { v3 }
}

impl UiHost for AppCoordinator {
    fn store(&self) -> &Arc<BrowserStore> {
        &self.store
    }

    fn opens_as_child_popup(&self, window: &WindowId) -> bool {
        self.bridge.lock().engine_popups.contains(window)
    }

    fn dispatch(&self, action: Action) {
        if let Action::SetPopover {
            window,
            popover: Some(_),
        } = &action
        {
            self.close_popup(window);
        }
        if let Action::ActivateTab { tab } = &action {
            crate::launch_journey::note_switch_asked(&self.store.snapshot(), tab);
        }
        let asked_at = ardia_telemetry::ids::now_ms();
        let blank_tab = matches!(&action, Action::NewTab { tab, .. } if tab.url.is_none());
        let name = action_name(&action);
        match self.dispatch_action(action) {
            Ok(outcome) if blank_tab => {
                if let Some(tab) = outcome.tab {
                    ardia_telemetry::journeys::begin_new_tab(
                        tab.as_str(),
                        asked_at,
                        ardia_telemetry::ids::now_ms(),
                    );
                }
            }
            Ok(_) => {}
            Err(problem) => log::debug!("{name} changed nothing: {problem}"),
        }
    }

    fn pop_out_top_app(&self, source: Arc<ardia_state::tabs::Tab>) {
        top_app::pop_out(self, source);
    }

    fn send(&self, cmd: HostCommand) {
        self.send_host_command(cmd);
    }

    fn note_typed_navigation(&self, tab: &TabId, url: &str) {
        self.note_typed_intent(tab, url);
    }

    fn note_bar_load(&self, tab: &TabId) {
        self.note_load_focus(tab, crate::load_focus::LoadFrom::Bar);
    }

    fn is_launch_card(&self, tab: &TabId) -> bool {
        self.bridge.lock().runtime(tab).launch_card
    }

    fn page_holds_pointer(&self, tab_id: &TabId) -> bool {
        self.engine_tab(tab_id).is_some_and(|tab| {
            crate::pointer_hold::HOLDS
                .lock()
                .is_ok_and(|holds| holds.holds(tab))
        })
    }

    fn back_to_new_tab(&self, tab_id: &TabId) -> bool {
        self.bridge.lock().runtime(tab_id).back_to_new_tab
    }

    fn page_full_screen_takes_window(&self, tab_id: &TabId) -> bool {
        !crate::webkit::page::has(tab_id)
    }

    fn window_transitions(&self, window_id: &WindowId) -> u64 {
        self.engine_window(window_id)
            .and_then(|engine_window| self.hosted_native_window(engine_window))
            .map_or(0, |native| {
                crate::acted_full_screen::transitions(native.handle())
            })
    }

    fn cover_page(
        &self,
        tab_id: TabId,
        keep_shape: bool,
    ) -> futures::channel::oneshot::Receiver<Option<u64>> {
        let (tx, rx) = futures::channel::oneshot::channel();
        let (Some(engine_tab), Some(engine)) = (self.engine_tab(&tab_id), self.engine()) else {
            let _ = tx.send(None);
            return rx;
        };
        let reply = engine.cover_page(engine_tab, keep_shape);
        self.spawn(async move {
            let _ = tx.send(reply.await.ok().flatten());
        });
        rx
    }

    fn uncover_page(&self, tab_id: TabId, cover: u64, fade: bool) {
        if let (Some(engine_tab), Some(engine)) = (self.engine_tab(&tab_id), self.engine()) {
            let _ = engine.uncover_page(engine_tab, cover, fade);
        }
    }

    fn page_draw_state(
        &self,
        tab_id: TabId,
    ) -> futures::channel::oneshot::Receiver<Option<ardia_ui::host::PageDrawState>> {
        let (tx, rx) = futures::channel::oneshot::channel();
        let reply = self.evaluate_page(&tab_id, PAGE_DRAW_STATE_SCRIPT);
        self.spawn(async move {
            let drawn = reply.await.and_then(|value| {
                let list = value.as_array()?;
                Some(ardia_ui::host::PageDrawState {
                    width: list.first()?.as_f64()?,
                    height: list.get(1)?.as_f64()?,
                    full_screen: list.get(2)?.as_bool()?,
                })
            });
            let _ = tx.send(drawn);
        });
        rx
    }

    fn move_window_to_display(&self, window_id: WindowId, display: String) {
        if !self.config.hosts_native_windows {
            return;
        }
        let (Some(engine_window), Some(engine)) = (self.engine_window(&window_id), self.engine())
        else {
            return;
        };
        if let Ok(native) = engine.native_window_handle(engine_window) {
            crate::acted_full_screen::move_to_display(native.handle(), display);
        }
    }

    fn act_window_full_screen(&self, window_id: WindowId, on: bool) {
        let (Some(engine_window), Some(engine)) = (self.engine_window(&window_id), self.engine())
        else {
            return;
        };
        if let Err(problem) = engine.set_acted_fullscreen(engine_window, on) {
            log::debug!("{window_id} couldn't act out full screen: {problem}");
        }
        if self.config.hosts_native_windows
            && let Ok(native) = engine.native_window_handle(engine_window)
        {
            crate::acted_full_screen::act(native.handle(), on);
        }
    }

    fn new_tab_shown(&self, tab_id: &TabId) -> bool {
        self.bridge.lock().runtime(tab_id).new_tab_shown.is_some()
    }

    fn replace_note(&self, tab: &TabId) -> Option<ardia_ui::host::ReplaceNote> {
        self.replace_note_of(tab)
    }

    fn run_app_command(&self, window: WindowId, command: &str) {
        let target = Some(window).filter(|w| w.as_str() != ardia_ui::little_search::WINDOW_ID);
        if let Err(problem) = self.run_command_at(command, None, target, None) {
            log::debug!("{command} didn't run: {problem}");
        }
    }

    fn open_in_little_ardia(&self, url: String) {
        self.open_little_ardia_from_search(url);
    }

    fn page_engine_command(&self, command: ardia_ui::host::PageEngineCommand) {
        use ardia_ui::host::PageEngineCommand;
        match command {
            PageEngineCommand::OpenIn { tab, engine } => {
                self.open_page_in_engine(&tab, engine, Some(Some(engine)), true);
            }
            PageEngineCommand::Toggle(tab) => self.toggle_engine_of(&tab),
            PageEngineCommand::Reset(tab) => {
                let state = self.store.snapshot();
                let url = state
                    .tab(tab.as_str())
                    .map(|tab| ardia_state::engines::current_url(tab).to_owned())
                    .unwrap_or_default();
                let engine = ardia_state::engines::recommended_engine_for(&state.settings, &url);
                self.open_page_in_engine(&tab, engine, Some(None), true);
            }
            PageEngineCommand::SetMode(mode) => self.change_engine_mode(mode),
        }
    }

    fn retiring_page(&self, tab_id: TabId) -> Option<ardia_ui::host::RetiringPage> {
        self.retiring_page_of(&tab_id)
    }

    fn resize_ack_latency(&self, tab_id: &TabId) -> Option<std::time::Duration> {
        let bridge = self.bridge.lock();
        bridge.resize_acks.latest(*bridge.tabs.by_left(tab_id)?)
    }

    fn engine_mode_switching(&self) -> bool {
        self.engine_mode_pending().is_some()
    }

    fn offers_engine_choice(&self) -> bool {
        self.offers_webkit()
    }

    fn offers_calendar(&self) -> bool {
        crate::calendar::has_system_source()
    }

    fn offers_global_shortcut(&self) -> bool {
        crate::global_hotkey::WORKS_FROM_OTHER_APPS
    }

    fn webkit_passkey_access(&self) -> ardia_ui::settings::engines::PasskeyAccess {
        self.webkit_passkey_access_now()
    }

    fn request_webkit_passkey_access(&self) {
        self.request_passkey_access();
    }

    fn webkit_passkey_requesting(&self) -> bool {
        self.passkey_request_pending()
    }

    fn tab_native_views(&self, tab_id: TabId) -> Option<HostTabView> {
        self.tab_views(&tab_id)
    }

    fn tracks_page_slots(&self) -> bool {
        self.engine()
            .is_some_and(|engine| engine.app_owns_windows())
    }

    fn page_slots(
        &self,
        window: WindowId,
        frames: Vec<(TabId, Rect)>,
        holes: Vec<(TabId, ardia_engine::PageHole)>,
    ) {
        self.page_slots_with_radius(window, frames, holes, 0.0, 0.0);
    }

    fn page_slots_with_radius(
        &self,
        window: WindowId,
        frames: Vec<(TabId, Rect)>,
        holes: Vec<(TabId, ardia_engine::PageHole)>,
        radius: f64,
        top_radius: f64,
    ) {
        if self.is_shutting_down() || self.store.snapshot().window(window.as_str()).is_none() {
            return;
        }
        let clean = |value: f64| {
            if value.is_finite() && value > 0.0 {
                value
            } else {
                0.0
            }
        };
        let radius = clean(radius);
        let top_radius = clean(top_radius);
        let holes = if crate::popup_host::needs_page_holes(self.backend()) {
            holes
        } else {
            Vec::new()
        };
        let mut bridge = self.bridge.lock();
        let same_holes = bridge
            .page_holes
            .get(&window)
            .map_or(holes.is_empty(), |known| known == &holes);
        let same_radius = bridge
            .page_radii
            .get(&window)
            .copied()
            .unwrap_or((0.0, 0.0))
            == (radius, top_radius);
        if bridge.page_slots.get(&window) == Some(&frames) && same_holes && same_radius {
            return;
        }
        bridge.page_slots.insert(window.clone(), frames);
        if radius > 0.0 || top_radius > 0.0 {
            bridge
                .page_radii
                .insert(window.clone(), (radius, top_radius));
        } else {
            bridge.page_radii.remove(&window);
        }
        if holes.is_empty() {
            bridge.page_holes.remove(&window);
        } else {
            bridge.page_holes.insert(window, holes);
        }
        drop(bridge);
        self.mark_dirty();
    }

    fn set_mounted_viewports(&self, window: WindowId, mut tabs: Vec<TabId>) {
        if self.is_shutting_down() {
            return;
        }
        let mut seen = std::collections::HashSet::new();
        tabs.retain(|tab| seen.insert(tab.clone()));
        tabs.truncate(ardia_ui::window::viewports::MAX_VIEWPORTS_PER_WINDOW);
        let mut bridge = self.bridge.lock();
        let known = bridge.mounted_viewports.get(&window);
        if known.map_or(tabs.is_empty(), |known| *known == tabs) {
            return;
        }
        if tabs.is_empty() {
            bridge.mounted_viewports.remove(&window);
        } else {
            bridge.mounted_viewports.insert(window, tabs);
        }
        drop(bridge);
        self.mark_dirty();
    }

    fn set_chrome_recoverable(&self, window: WindowId, recoverable: bool) {
        if self.is_shutting_down() {
            return;
        }
        let mut bridge = self.bridge.lock();
        if recoverable {
            bridge.chrome_recoverable.insert(window);
        } else {
            bridge.chrome_recoverable.remove(&window);
        }
    }

    fn devtools_layout(
        &self,
        tab_id: TabId,
        size: [f32; 2],
    ) -> Option<ardia_engine::DevToolsLayout> {
        if !self.devtools_open(&tab_id) {
            return None;
        }
        let engine_tab = self.engine_tab(&tab_id)?;
        let engine = self.engine()?;
        engine
            .devtools_layout(
                engine_tab,
                ardia_engine::Size {
                    width: f64::from(size[0]),
                    height: f64::from(size[1]),
                },
            )
            .ok()
    }

    fn page_frame(&self, tab_id: &TabId) -> Option<ardia_engine::PageFrame> {
        if let Some(frame) = crate::webkit::page::page_frame(tab_id) {
            return Some(frame);
        }
        if self.backend != EngineBackend::Mac {
            return None;
        }
        let engine_tab = self.engine_tab(tab_id)?;
        let side = self.side.get()?;
        let engine = self.engine()?;
        let side = side.borrow();
        let view = side.views.get(&engine_tab)?;
        engine.page_frame(view).ok()
    }

    fn icon_theme_for(&self, tab_id: TabId) -> Option<IconTheme> {
        let state = self.store.snapshot();
        let tab = state.tab(tab_id.as_str())?;
        let face = ardia_ui::primitives::favicon::pinned_tile_face(tab);
        if let Some(theme) = self.resting_icon_theme(tab, face.as_ref()) {
            return Some(theme);
        }
        if face.is_some() {
            return Some(IconTheme::Default);
        }
        let cached = self.bridge.lock().tab_icon_theme(&tab_id);
        cached.or(tab.live.icon_theme)
    }

    fn toast_command(&self, command: &str) -> bool {
        if command == ardia_ui::popovers::toast::ENGINE_VIDEO_SETTINGS_ACTION {
            crate::webkit::telemetry::note_engine_mode_video_notice(true);
            self.effect(ShellEffect::OpenSettings(Some(
                ardia_ui::settings::SettingsDestination::pane(
                    ardia_ui::settings::rows::Pane::General,
                ),
            )));
            return true;
        }
        crate::config_problems::toast_command(command)
            || crate::gpu_access::toast_command(self, command)
            || self.password_app_toast_command(command)
            || self.busy_toast_command(command)
            || self.quote_link_command(command)
            || self.capture_toast_command(command)
    }

    fn toast_copied_url(&self, tab: TabId, message: String) -> bool {
        self.toast_copied_url_of(tab, message)
    }

    fn awaits_first_page(&self, tab: &TabId) -> bool {
        let shown = self
            .store
            .snapshot()
            .tab(tab.as_str())
            .is_some_and(|t| !t.url.is_empty() && t.url != "about:blank");
        shown
            && self
                .engine_tab(tab)
                .zip(self.engine())
                .and_then(|(engine_tab, engine)| engine.tab_info(engine_tab).ok())
                .is_some_and(|info| info.loading && info.committed_initial)
    }

    fn extension_command(&self, command: ardia_ui::host::ExtensionCommand) {
        use ardia_ui::host::ExtensionCommand;
        match command {
            ExtensionCommand::ExecuteAction { tab, extension_id } => {
                self.run_extension_action(&tab, &extension_id);
            }
            ExtensionCommand::SetPinned {
                window,
                extension_id,
                pinned,
            } => self.pin_extension(&window, &extension_id, pinned),
            ExtensionCommand::ClosePopup(window) => self.close_popup(&window),
            ExtensionCommand::Remove {
                window,
                extension_id,
            } => self.uninstall_extension(&window, &extension_id),
            ExtensionCommand::Move {
                window,
                extension_id,
                to,
            } => self.reorder_extension(&window, &extension_id, to),
            ExtensionCommand::ToggleSidePanel {
                window,
                extension_id,
            } => self.flip_side_panel(&window, &extension_id),
            ExtensionCommand::CloseSidePanel(window) => self.close_side_panel_on_tab(&window),
            ExtensionCommand::ResolveInstall {
                request_id,
                accepted,
            } => self.answer_install(&request_id, accepted),
            ExtensionCommand::SetPinDialog { window, open } => {
                let changed = {
                    let mut bridge = self.bridge.lock();
                    if open {
                        bridge.pin_dialogs.insert(window)
                    } else {
                        bridge.pin_dialogs.remove(&window)
                    }
                };
                if changed {
                    self.signal.emit(HostTopics::EXTENSIONS);
                }
            }
            ExtensionCommand::InstallCrx { window, path } => {
                self.install_dropped_crx(&window, &path);
            }
        }
    }

    fn open_little_ardia_in_main(&self, window_id: WindowId) {
        self.dispatch(Action::PromoteLittleArdia { window: window_id });
    }

    fn open_onboarding_picker(&self) {
        self.effect(ShellEffect::OpenOnboardingPicker);
    }

    fn open_utility_window(&self, kind: UtilityWindowKind) {
        self.effect(ShellEffect::OpenUtility(kind));
    }

    fn request_window_close(&self, window_id: WindowId) {
        self.dispatch(Action::CloseWindow { window: window_id });
    }

    fn favicon_image(&self, profile: &ProfileId, url: &str) -> Option<Arc<gpui::RenderImage>> {
        AppCoordinator::favicon_image(self, profile, url)
    }

    fn pinned_backdrop(
        &self,
        icon: &ardia_ui::primitives::favicon::Favicon,
        look: ardia_ui::host::PinnedBackdrop,
    ) -> Option<Arc<gpui::RenderImage>> {
        AppCoordinator::pinned_backdrop(self, icon, look)
    }

    fn warm_pinned_backdrop(&self, icon: &ardia_ui::primitives::favicon::Favicon, dark: bool) {
        AppCoordinator::warm_pinned_backdrop(self, icon, dark)
    }

    fn has_retired_backdrops(&self) -> bool {
        AppCoordinator::has_retired_backdrops(self)
    }

    fn take_retired_backdrops(&self) -> Vec<Arc<gpui::RenderImage>> {
        AppCoordinator::take_retired_backdrops(self)
    }

    fn favicon_inker(&self, url: &str) -> Option<ardia_ui::primitives::favicon::FaviconInker> {
        AppCoordinator::favicon_inker(self, url)
    }

    fn live(&self) -> Option<Arc<ardia_state::live::LiveState>> {
        crate::live::hub().map(|hub| hub.snapshot())
    }

    fn live_command(&self, command: ardia_state::live::LiveCommand) {
        if let Some(hub) = crate::live::hub() {
            hub.command(command);
        }
    }

    fn report(&self) -> Option<Arc<ardia_ui::report::state::ReportView>> {
        crate::report::hub().map(|hub| hub.view())
    }

    fn report_command(&self, command: ardia_ui::report::state::ReportCommand) {
        self.start_report().command(command);
    }

    fn report_record(&self, window: &mut gpui::Window, cx: &mut gpui::App) {
        let hub = std::sync::Arc::clone(self.start_report());
        let Some(me) = self.weak().upgrade() else {
            return;
        };
        let host: std::sync::Arc<dyn ardia_ui::host::UiHost> = me;
        platform::report_record(&hub, host, window, cx);
    }

    fn report_player(&self, path: Option<&str>) -> Option<ardia_engine::NativeViewHandle> {
        platform::report_player(path)
    }

    fn calendar(&self) -> Option<Arc<ardia_ui::live::CalendarView>> {
        crate::calendar::hub().map(|hub| hub.view())
    }

    fn calendar_command(&self, command: ardia_ui::live::CalendarCommand) {
        if let Some(hub) = crate::calendar::hub() {
            hub.command(command);
        }
    }

    fn live_status_text(&self, folder: &str) -> String {
        crate::live::hub().map_or_else(String::new, |hub| hub.status_text(folder))
    }

    fn symbol_image(
        &self,
        request: ardia_ui::icon_picker::symbols::SymbolRequest<'_>,
    ) -> Option<Arc<gpui::Image>> {
        crate::symbols::symbol_image(request)
    }

    fn start_dictation(&self) {
        crate::ntp_extras::start_dictation();
    }

    fn power_up_frame(
        &self,
        request: &ardia_ui::ntp::power_up::PowerUpRequest,
    ) -> Option<ardia_ui::ntp::power_up::PowerUpFrame> {
        crate::power_up::frame(request)
    }

    fn search_suggestions(
        &self,
        profile_id: ProfileId,
        url: String,
    ) -> futures::channel::oneshot::Receiver<Option<String>> {
        self.fetch_search_suggestions(&profile_id, url)
    }

    fn ntp_extras(&self) -> ardia_state::ntp_extras::NtpExtras {
        self.config
            .data_dir
            .as_deref()
            .map(crate::ntp_extras::extras)
            .unwrap_or_default()
    }

    fn sharing(&self) -> bool {
        self.config
            .data_dir
            .as_deref()
            .is_some_and(crate::ntp_extras::sharing)
    }

    fn set_sharing(
        &self,
        on: bool,
        source: ardia_telemetry::SharingSource,
        placement: Option<ardia_telemetry::AskPlacement>,
    ) {
        crate::webkit::telemetry::set_allowed(on);
        if let Some(dir) = self.config.data_dir.as_deref() {
            crate::ntp_extras::set_sharing(dir, on, source, placement);
        }
    }

    fn default_browser(&self) -> Option<bool> {
        let coordinator = self.weak();
        crate::system_probe::cached_default_browser(move || {
            if let Some(coordinator) = coordinator.upgrade() {
                coordinator.post(|coordinator| {
                    coordinator
                        .signal
                        .emit(ardia_ui::host_data::HostTopics::SYNC);
                });
            }
        })
    }

    fn make_default_browser(&self) {
        let consent = ardia_telemetry::counts::consent_in_scope();
        ardia_telemetry::counts::add_for(consent.as_ref(), "default_browser_prompts_opened", 1);
        if !self.config.background {
            let coordinator = self.weak();
            crate::system_probe::make_default_browser(move || {
                if crate::system_probe::reprobe_default_browser() {
                    ardia_telemetry::counts::add_for(
                        consent.as_ref(),
                        "default_browser_prompts_accepted",
                        1,
                    );
                }
                if let Some(coordinator) = coordinator.upgrade() {
                    coordinator.post(|coordinator| {
                        coordinator
                            .signal
                            .emit(ardia_ui::host_data::HostTopics::SYNC);
                    });
                }
            });
        }
        self.signal.emit(ardia_ui::host_data::HostTopics::SYNC);
    }

    fn open_at_login(&self) -> Option<ardia_ui::LoginItemState> {
        let coordinator = self.weak();
        let item = crate::system_probe::cached_login_item(move || {
            if let Some(coordinator) = coordinator.upgrade() {
                coordinator.post(|coordinator| {
                    coordinator
                        .signal
                        .emit(ardia_ui::host_data::HostTopics::SYNC);
                });
            }
        })?;
        Some(ardia_ui::LoginItemState {
            on: item.shown_on(),
            needs_approval: item == crate::system_probe::LoginItem::RequiresApproval,
        })
    }

    fn settings_value(
        &self,
        query: &ardia_ui::settings::data::SettingsQuery,
    ) -> Option<serde_json::Value> {
        self.settings_value_of(query)
    }

    fn settings_revision(&self, query: &ardia_ui::settings::data::SettingsQuery) -> Option<u64> {
        self.settings_revision_of(query)
    }

    fn settings_call(
        &self,
        call: ardia_ui::settings::data::SettingsCall,
    ) -> ardia_ui::settings::data::CallReply {
        self.run_settings_call(call)
    }

    fn app_icon_count(&self) -> usize {
        crate::app_icon_choice::VARIANTS.len()
    }

    fn app_icons(&self) -> Vec<ardia_ui::AppIconChoice> {
        crate::app_icon_choice::VARIANTS
            .iter()
            .map(|variant| ardia_ui::AppIconChoice {
                id: variant.id.to_owned(),
                name: variant.name.to_owned(),
                flat: variant.flat,
                preview: crate::app_icon_choice::preview(variant.id),
            })
            .collect()
    }

    fn current_app_icon(&self) -> Option<String> {
        Some(crate::app_icon_choice::current().to_owned())
    }

    fn set_app_icon(&self, id: String) {
        crate::app_icon_choice::set(&id, true);
        self.apply_app_icon();
        self.signal.emit(ardia_ui::host_data::HostTopics::SYNC);
    }

    fn app_icon_note(&self) -> Option<&'static str> {
        crate::app_icon_choice::note()
    }

    fn about(&self) -> Option<ardia_ui::AboutInfo> {
        Some(ardia_ui::AboutInfo {
            app_version: crate::cli::current_app_version(),
            chromium_version: self
                .engine()
                .and_then(|engine| engine.chromium_version().ok()),
        })
    }

    fn profile_flags(&self, profile: &ProfileId) -> Option<ardia_ui::ProfileFlags> {
        self.engine_profile_flags(profile)
    }

    fn set_profile_flag(&self, profile: ProfileId, flag: ardia_ui::ProfileFlagKind, on: bool) {
        self.write_profile_flag(&profile, flag, on);
    }

    fn plugin_folder(&self) -> Option<String> {
        let manager = self.plugins_v3()?;
        let [_, (config_root, _)] = manager.roots();
        Some(config_root.to_string_lossy().into_owned())
    }

    fn access_disclosures(&self) -> Vec<ardia_ui::plugins::disclosure::AccessDisclosure> {
        self.plugins_v3()
            .map(|manager| manager.disclosures())
            .unwrap_or_default()
    }

    fn set_access_toggle(&self, change: ardia_ui::plugins::disclosure::AccessChange) {
        if let Some(manager) = self.plugins_v3() {
            manager.set_toggle(&change.plugin, change.toggle, change.on, &change.reviewed);
        }
    }

    fn plugin_rows(&self) -> Vec<ardia_ui::host::PluginRow> {
        let v3 = self.plugins_v3();
        let route = plugin_route(v3.as_ref());
        route
            .user_plugins()
            .into_iter()
            .filter_map(|name| route.detail(&name))
            .map(|detail| ardia_ui::host::PluginRow {
                name: detail.name,
                active: detail.active,
                problems: detail.problems,
            })
            .collect()
    }

    fn turn_plugin_off(&self, name: String) {
        let controls = self.is_control_plugin(&name);
        let v3 = self.plugins_v3();
        plugin_route(v3.as_ref()).turn_off(&name);
        if controls {
            self.stop_program_control_now();
        }
        self.signal.emit(ardia_ui::host_data::HostTopics::PLUGINS);
    }

    fn turn_plugin_on(&self, name: String, reviewed: String) {
        let v3 = self.plugins_v3();
        if self.is_control_plugin(&name) {
            if v3.is_some_and(|manager| manager.turn_on_installed_official(&name, Some(&reviewed)))
            {
                self.set_control_by_user(true);
                self.sync_control_server();
            }
        } else {
            plugin_route(v3.as_ref()).turn_on(&name, &reviewed);
        }
        self.signal.emit(ardia_ui::host_data::HostTopics::PLUGINS);
    }

    fn plugin_programs(&self) -> Vec<ardia_ui::plugins::model::PluginPrograms> {
        let v3 = self.plugins_v3();
        plugin_route(v3.as_ref()).plugin_programs()
    }

    fn relink_programs(&self, plugin: &str) -> Result<(), String> {
        let v3 = self.plugins_v3();
        let outcome = plugin_route(v3.as_ref()).relink_programs(plugin);
        self.signal.emit(ardia_ui::host_data::HostTopics::PLUGINS);
        outcome
    }

    fn download_settings(&self, profile: &ProfileId) -> Option<ardia_ui::DownloadSettings> {
        self.cached_download_settings(profile)
    }

    fn set_download_settings(
        &self,
        profiles: Vec<ProfileId>,
        folder: Option<String>,
        ask_where_to_save: Option<bool>,
    ) {
        self.write_download_settings(profiles, folder, ask_where_to_save);
    }

    fn app_links(
        &self,
        profile: &ProfileId,
    ) -> Option<Vec<ardia_ui::settings::automations::AppLink>> {
        self.app_links_for(profile)
    }

    fn remove_app_link(&self, profile: ProfileId, origin: String, scheme: String) {
        self.drop_app_link(profile, origin, scheme);
    }

    fn recent_source_apps(&self) -> Vec<ardia_state::air_traffic::SourceApp> {
        self.recent_link_apps()
    }

    fn live_connect(
        &self,
        request: ardia_ui::settings::automations::LiveConnect,
    ) -> futures::channel::mpsc::UnboundedReceiver<ardia_ui::settings::automations::ConnectProgress>
    {
        self.start_live_connect(request)
    }

    fn cancel_live_connect(&self) {
        self.stop_live_connect();
    }

    fn automation_rules(&self) -> ardia_ui::settings::automations::AutomationRulesView {
        self.automation_rules_view()
    }

    fn approve_automation_rule(&self, key: String) {
        self.approve_rule(&key);
    }

    fn revoke_automation_rule(&self, key: String) {
        self.revoke_approved_rule(&key);
    }

    fn automation_approved(&self, key: &str) -> bool {
        self.is_automation_approved(key)
    }

    fn hook_omnibox_providers(&self) -> Vec<ardia_state::omnibox::providers::PluginProvider> {
        self.hook_providers()
    }

    fn query_hook_omnibox_provider(
        &self,
        id: &str,
        text: &str,
    ) -> futures::channel::oneshot::Receiver<Vec<ardia_state::omnibox::providers::ProviderRow>>
    {
        self.query_hook_provider(id, text)
    }

    fn set_open_at_login(&self, on: bool) {
        if !self.config.background && !self.config.scratch {
            crate::system_probe::set_open_at_login(on);
        } else {
            log::info!("open-at-login: refused in a background or scratch instance");
        }
        crate::system_probe::reprobe_login_item();
        self.signal.emit(ardia_ui::host_data::HostTopics::SYNC);
    }

    fn change_ntp_extras(&self, change: ardia_state::ntp_extras::NtpExtrasChange) {
        if let Some(dir) = self.config.data_dir.as_deref() {
            crate::ntp_extras::change(dir, change);
        }
    }

    fn export_bookmarks(&self, window_id: WindowId, profile_id: ProfileId) {
        self.export_bookmarks_of(&window_id, &profile_id);
    }

    fn confirm_in_window(
        &self,
        window_id: WindowId,
        question: ardia_ui::Confirmation,
    ) -> futures::channel::oneshot::Receiver<bool> {
        self.ask_in_window(&window_id, question)
    }

    fn confirm_attached(
        &self,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
        question: ardia_ui::Confirmation,
    ) -> futures::channel::oneshot::Receiver<bool> {
        self.ask_attached(window, cx, question)
    }

    fn clear_browsing_data(
        &self,
        profile_id: ProfileId,
        request: ardia_ui::ClearBrowsingData,
    ) -> futures::channel::oneshot::Receiver<bool> {
        self.clear_browsing_data_for(profile_id, request)
    }

    fn clear_container_data(
        &self,
        profile_id: ProfileId,
        container: ardia_state::ContainerId,
    ) -> futures::channel::oneshot::Receiver<bool> {
        self.clear_container_data_for(profile_id, container)
    }

    fn show_menu(
        &self,
        items: Vec<ardia_ui::NativeMenuItem>,
    ) -> Option<futures::channel::oneshot::Receiver<Option<String>>> {
        self.native_menus().then(|| self.native_menu(items))
    }

    fn show_popup_menu(
        &self,
        items: Vec<ardia_ui::NativeMenuItem>,
        bounds: gpui::Bounds<gpui::Pixels>,
    ) -> Option<futures::channel::oneshot::Receiver<Option<String>>> {
        self.native_menus()
            .then(|| self.native_menu_at(items, Some(bounds)))
    }

    fn native_menus(&self) -> bool {
        crate::popup_host::native_menus()
    }

    fn native_popovers(&self) -> bool {
        crate::popup_host::native_popovers(self.config.background)
    }

    fn show_popover(
        &self,
        json: String,
    ) -> Option<futures::channel::mpsc::UnboundedReceiver<ardia_ui::native_popover::PopoverEvent>>
    {
        self.native_popovers()
            .then(|| crate::popup_host::with_bridge(|host| host.show_popover(&json)))
            .flatten()
    }

    fn update_popover(&self, json: String) {
        crate::popup_host::with_bridge(|host| host.update_popover(&json));
    }

    fn close_popover(&self) {
        crate::popup_host::with_bridge(|host| host.close_popover());
    }

    fn prompt_in_window(
        &self,
        window_id: WindowId,
        prompt: ardia_ui::TextPrompt,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) -> Option<futures::channel::oneshot::Receiver<Option<String>>> {
        Some(self.prompt_in(&window_id, prompt, window, cx))
    }

    fn arc_themes(&self) -> futures::channel::oneshot::Receiver<Vec<ardia_ui::ArcThemeChoice>> {
        crate::arc_themes::choices()
    }

    fn page_favicon(&self, profile: &ProfileId, url: &str) -> Option<Arc<gpui::RenderImage>> {
        AppCoordinator::page_favicon(self, profile, url)
    }

    fn page_favicon_inker(
        &self,
        profile: &ProfileId,
        url: &str,
    ) -> Option<ardia_ui::primitives::favicon::FaviconInker> {
        AppCoordinator::page_favicon_inker(self, profile, url)
    }

    fn file_icon(&self, path: &str, points: f32) -> Option<Arc<gpui::Image>> {
        self.cached_file_icon(path, points)
    }

    fn move_to_trash(
        &self,
        request: ardia_state::downloads::TrashRequest,
    ) -> futures::channel::oneshot::Receiver<bool> {
        self.trash_download(request)
    }

    fn opens_when_done(&self, download_id: &str) -> bool {
        self.opening_when_done(download_id)
    }

    fn scrolled_down(&self, tab_id: &TabId) -> bool {
        self.bridge.lock().runtime(tab_id).scrolled_down
    }

    fn reveal_toolbar(&self, tab_id: &TabId) {
        if self
            .bridge
            .lock()
            .tab_runtime
            .get_mut(tab_id)
            .is_some_and(|runtime| std::mem::take(&mut runtime.scrolled_down))
        {
            crate::telemetry_events::note_toolbar_shown(tab_id.as_str());
            self.signal.emit(ardia_ui::host_data::HostTopics::PAGE);
        }
    }

    fn media_session(&self, tab_id: &TabId) -> Option<ardia_ui::media::session::Session> {
        self.media_session_of(tab_id)
    }

    fn menu_bar_shown_over(&self, window: &gpui::Window) -> bool {
        let me = self.weak();
        crate::full_screen_menu_bar::shown_over(window, move || {
            if let Some(me) = me.upgrade() {
                me.signal.emit(ardia_ui::host_data::HostTopics::MENU_BAR);
            }
        })
    }

    fn window_corner(&self, window: &gpui::Window) -> Option<ardia_ui::WindowCorner> {
        crate::window_corner::corner(window)
    }

    fn shows_mini_player(&self, tab_id: &TabId) -> bool {
        self.shows_mini_player_for(tab_id)
    }

    fn hover_player_waits_for_playback(&self, tab_id: &TabId) -> bool {
        self.hover_player_waits_for_playback_for(tab_id)
    }

    fn page_editing_text(&self, tab_id: &TabId) -> Option<bool> {
        let engine_tab = self.engine_tab(tab_id)?;
        let engine = self.engine()?;
        let side = self.side()?.borrow();
        let view = side.views.get(&engine_tab)?;
        engine
            .page_view(view, ardia_engine::PageViewQuery::IsEditingText)
            .ok()
    }

    fn sidebar_player_tab(&self, window_id: &WindowId, profile_id: &ProfileId) -> Option<TabId> {
        self.sidebar_player_for(window_id, profile_id)
    }

    fn sidebar_player_tabs(&self, window_id: &WindowId, profile_id: &ProfileId) -> Vec<TabId> {
        self.sidebar_players_for(window_id, profile_id)
    }

    fn choose_sidebar_player(&self, window_id: &WindowId, profile_id: &ProfileId, tab: TabId) {
        self.choose_sidebar_player_for(window_id, profile_id, &tab);
    }

    fn media_artwork(&self, profile: &ProfileId, url: &str) -> Option<Arc<gpui::Image>> {
        AppCoordinator::media_artwork(self, profile, url)
    }

    fn media_pip_open(&self, tab_id: &TabId) -> bool {
        self.media_pip_open_for(tab_id)
    }

    fn pip_window_is_key(&self) -> bool {
        platform::pip_window_is_key()
    }

    fn display_request(&self, tab_id: &TabId) -> Option<ardia_ui::media::share::DisplayRequest> {
        self.display_request_for(tab_id)
    }

    fn screen_share_command(&self, command: ardia_ui::host::ScreenShareCommand) {
        self.run_screen_share_command(command);
    }

    fn display_sources(&self) -> Vec<ardia_ui::media::share::DisplaySource> {
        let me = self.weak();
        crate::screen_capture::sources_with(std::sync::Arc::new(move || {
            if let Some(me) = me.upgrade() {
                me.signal.emit(ardia_ui::host_data::HostTopics::PAGE);
            }
        }))
    }

    fn screen_recording_allowed(&self) -> bool {
        crate::screen_capture::screen_recording_allowed()
    }

    fn native_display_picker(&self, tab_id: &TabId) -> bool {
        AppCoordinator::native_display_picker(self, tab_id)
    }

    fn display_thumbnails(
        &self,
        ids: &[String],
        width: f64,
        picker: &str,
    ) -> std::collections::HashMap<String, std::sync::Arc<gpui::Image>> {
        let me = self.weak();
        crate::screen_capture::thumbnails(
            ids,
            width,
            picker,
            std::sync::Arc::new(move || {
                if let Some(me) = me.upgrade() {
                    me.signal.emit(ardia_ui::host_data::HostTopics::PAGE);
                }
            }),
        )
    }

    fn share_bar(&self, tab_id: &TabId) -> Option<(TabId, ardia_ui::media::share::TabShare)> {
        self.share_bar_for(tab_id)
    }

    fn media_access(&self, tab_id: &TabId) -> ardia_ui::host_data::MediaCapture {
        let access = self
            .bridge
            .lock()
            .runtime(tab_id)
            .media_access
            .unwrap_or_default();
        ardia_ui::host_data::MediaCapture {
            camera: access.camera,
            microphone: access.microphone,
            screen: access.screen || self.shows_popup_screen_capture(tab_id),
        }
    }

    fn content_blocker(&self) -> Option<ardia_ui::site::model::ContentBlockerView> {
        self.content_blocker_view()
    }

    fn content_blocker_command(&self, command: ardia_ui::site::model::ContentBlockerCommand) {
        drop(AppCoordinator::content_blocker_command(self, command));
    }

    fn site_page(&self, tab_id: &TabId) -> Option<ardia_ui::site::SitePage> {
        self.site_page_for(tab_id)
    }

    fn site_panel(&self, tab_id: &TabId) -> ardia_ui::site::SitePanel {
        self.site_panel_for(tab_id)
    }

    fn page_selection(&self, tab_id: &TabId) -> Option<ardia_ui::site::model::PageSelection> {
        self.page_selection_for(tab_id)
    }

    fn selection_for_find(
        &self,
        tab_id: TabId,
    ) -> futures::channel::oneshot::Receiver<Option<String>> {
        self.selection_for_find_of(tab_id)
    }

    fn translate_view(&self, tab_id: &TabId) -> ardia_ui::site::model::TranslateView {
        self.translate_view_for(tab_id)
    }

    fn translate_languages(&self, tab_id: &TabId) -> Vec<ardia_ui::site::model::TranslateLanguage> {
        self.translate_languages_for(tab_id)
    }

    fn reader_status(&self, tab_id: &TabId) -> ardia_ui::ReaderStatus {
        self.reader_status_of(tab_id)
    }

    fn installed_app(&self, tab_id: &TabId) -> Option<String> {
        self.installed_app_for(tab_id).map(|app| app.name)
    }

    fn note_system_dark(&self, dark: bool) {
        self.note_reader_system_dark(dark);
        self.theme_stale();
    }

    fn onboarding_record(&self) -> Option<ardia_ui::OnboardingRecord> {
        crate::onboarding_doc::read(self.config.data_dir.as_deref()?)
    }

    fn save_onboarding(&self, record: ardia_ui::OnboardingRecord) {
        if let Some(dir) = self.config.data_dir.clone() {
            std::thread::spawn(move || crate::onboarding_doc::write(&dir, &record));
        }
    }

    fn open_meadow(&self, night: bool, creeper: bool) -> Option<ardia_engine::NativeViewHandle> {
        self.open_meadow_view(night, creeper)
    }

    fn meadow_events(&self) -> Vec<String> {
        crate::meadow::drain()
    }

    fn set_meadow_alpha(&self, alpha: f64) {
        platform::set_meadow_alpha(alpha);
    }

    fn close_meadow(&self) {
        platform::close_meadow();
    }

    fn cover_screen(&self, window: &gpui::Window) {
        platform::cover_screen(window);
    }

    fn watch_sidebar_edge(
        &self,
        window: &gpui::Window,
        window_id: WindowId,
        watch: Option<(
            ardia_ui::sidebar::edge_peek::SidebarEdgeWatch,
            ardia_ui::sidebar::edge_peek::SidebarEdgeSink,
        )>,
    ) {
        crate::sidebar_edge::watch(window, window_id, watch, self.config.background);
    }

    fn app_active(&self) -> bool {
        platform::app_active()
    }

    fn intro_music(&self, command: ardia_ui::host::IntroMusicCommand) {
        use ardia_ui::host::IntroMusicCommand;
        match command {
            IntroMusicCommand::Play { muted } => {
                crate::intro_music::play(muted, self.config.background);
            }
            IntroMusicCommand::SetMuted(muted) => crate::intro_music::set_muted(muted),
            IntroMusicCommand::Stop { fade } => crate::intro_music::stop(fade),
            IntroMusicCommand::SaveMuted(muted) => {
                if let Some(dir) = self.config.data_dir.clone() {
                    std::thread::spawn(move || {
                        crate::onboarding_doc::save_intro_music_muted(&dir, muted)
                    });
                }
            }
        }
    }

    fn intro_music_muted(&self) -> bool {
        self.config
            .data_dir
            .as_deref()
            .is_some_and(crate::onboarding_doc::intro_music_muted)
    }

    fn install_id(&self) -> String {
        let dir = self.config.data_dir.as_deref();
        dir.and_then(crate::telemetry::shown)
            .and_then(|shown| shown.install_id)
            .or_else(|| dir.and_then(crate::sharing_doc::install_id))
            .unwrap_or_else(crate::sharing_doc::upcoming_install_id)
    }

    fn icon_theme_of(&self, bytes: &[u8]) -> ardia_theme::IconTheme {
        crate::favicons::theme_for_bytes(bytes)
    }

    fn onboarding_system(&self) -> ardia_ui::OnboardingSystem {
        platform::onboarding_system()
    }

    fn apply_onboarding_system(&self, choice: ardia_ui::OnboardingSystemChoice) {
        let allowed = !self.config.background && !self.config.scratch;
        let dir = self.config.data_dir.clone();
        platform::apply_onboarding_system(choice, allowed, dir);
    }

    fn page_overlay(&self, tab_id: &TabId) -> ardia_ui::window::page_overlays::PageOverlay {
        self.page_overlay_of(tab_id)
    }

    fn frozen_picture(&self, window_id: &WindowId) -> Option<Arc<gpui::Image>> {
        self.frozen_picture_in(window_id)
    }

    fn frozen_picture_for_tab(
        &self,
        _window_id: &WindowId,
        tab_id: &TabId,
    ) -> Option<Arc<gpui::Image>> {
        self.frozen_picture_of_tab(tab_id)
    }

    fn tab_picture(&self, tab_id: &TabId) -> Option<Arc<gpui::RenderImage>> {
        self.picture_of(tab_id)
    }

    fn remember_tab_picture(&self, tab_id: &TabId) {
        self.remember_picture(tab_id);
    }

    fn settle_tab_picture(&self, tab_id: &TabId) {
        self.settle_picture(tab_id);
    }

    fn has_retired_tab_pictures(&self) -> bool {
        self.has_retired_pictures()
    }

    fn take_page_press(&self, window: &WindowId) -> bool {
        self.bridge.lock().page_presses.remove(window)
    }

    fn take_pages_to_refocus(&self, window: &WindowId) -> Vec<TabId> {
        self.bridge
            .lock()
            .pages_to_refocus
            .remove(window)
            .unwrap_or_default()
    }

    fn native_menu_open(&self) -> bool {
        crate::popup_host::menu_open()
    }

    fn set_page_inert(&self, window: WindowId, inert: bool) {
        crate::popup_host::set_page_inert(self, window, inert);
    }

    fn take_retired_tab_pictures(&self) -> Vec<Arc<gpui::RenderImage>> {
        self.take_retired_pictures()
    }

    fn tab_switch_ticket(&self, window_id: &WindowId, tab_id: &TabId) -> u64 {
        self.tab_switch_ticket_for(window_id, tab_id)
    }

    fn finish_tab_switch(&self, window_id: &WindowId, tab_id: &TabId, ticket: u64) {
        let window_id = window_id.clone();
        let tab_id = tab_id.clone();
        self.post(move |coordinator| {
            coordinator.release_tab_switch(&window_id, &tab_id, ticket);
        });
    }

    fn capture_shown(
        &self,
        window_id: &WindowId,
    ) -> Option<ardia_ui::window::capture::CaptureShown> {
        self.capture_shown_in(window_id)
    }

    fn start_capture(&self, window_id: &WindowId, tab_id: &TabId) -> bool {
        self.start_capture_in(window_id, tab_id)
    }

    fn capture_command(&self, command: ardia_ui::host::CaptureCommand) {
        use ardia_ui::host::CaptureCommand;
        match command {
            CaptureCommand::End(window) => self.end_capture_in(&window),
            CaptureCommand::Scrolled(window) => self.capture_scrolled_in(&window),
            CaptureCommand::Refresh(window) => self.refresh_capture_in(&window),
            CaptureCommand::Lookup { window, ask, point } => {
                self.capture_lookup_in(&window, ask, point);
            }
        }
    }

    fn capture_area(
        &self,
        window_id: &WindowId,
        frame: u64,
        area: ardia_ui::window::capture::CaptureRect,
    ) -> bool {
        self.copy_shown_capture_in(window_id, frame, area, crate::capture::OF_AREAS)
    }

    fn capture_block(
        &self,
        window_id: &WindowId,
        frame: u64,
        block: ardia_ui::window::capture::CaptureRect,
    ) -> bool {
        self.copy_shown_capture_in(window_id, frame, block, crate::capture::OF_BLOCKS)
    }

    fn switcher_keys_held(&self, binding: ardia_state::shortcuts::Modifiers) -> bool {
        crate::popup_host::switcher_keys_held(self, binding)
    }

    fn video_tour(&self) -> bool {
        crate::app_commands::video_tour_url().is_some()
    }

    fn navigation_steps(
        &self,
        tab_id: &TabId,
    ) -> Vec<ardia_ui::window::page_overlays::NavigationStep> {
        self.navigation_steps_of(tab_id)
    }

    fn program_control(&self) -> ardia_ui::window::page_overlays::ProgramControl {
        self.program_control_view()
    }

    fn stop_program_control(&self) {
        self.stop_program_control_now();
    }

    fn program_control_note(&self) -> Option<String> {
        AppCoordinator::program_control_note(self)
    }

    fn dismiss_control_pill(&self) {
        self.dismiss_control_pill_now();
    }

    fn answer_handoff(&self, tab: TabId, id: String, done: bool) {
        self.answer_handoff_now(&tab, &id, done);
    }

    fn take_over_handoff(&self, tab: TabId, id: String) {
        self.take_over_handoff_now(&tab, &id);
    }

    fn agent_holds(&self, tab_id: &TabId) -> bool {
        self.agent_marks(tab_id)
    }

    fn focus_page(&self, tab_id: TabId) -> Option<bool> {
        log::debug!("focusing the page of {tab_id}");
        if crate::webkit::page::has(&tab_id) {
            return crate::webkit::page::focus(&tab_id);
        }
        self.with_engine_tab(&tab_id, "focus", |engine, id| engine.focus(id));
        None
    }

    fn note_usable_window(&self) {
        crate::telemetry_events::launch_mark_arrived();
    }

    fn register_gpui_window(&self, window_id: WindowId, handle: AnyWindowHandle) {
        crate::telemetry_events::mark_first_window();
        self.post(|c| c.release_approval_notices());
        {
            let mut bridge = self.bridge.lock();
            bridge.gpui_requested.remove(&window_id);
            bridge.gpui.insert(window_id.clone(), handle);
        }
        let kind = self
            .store
            .snapshot()
            .window(window_id.as_str())
            .map(|w| w.kind);
        if kind.is_some_and(|k| k.has_tabs()) && !self.launch_actions_ran.load(Ordering::Acquire) {
            self.post(AppCoordinator::note_launch_window);
        }
        let little = kind == Some(ardia_state::windows::WindowKind::LittleArdia);
        if little
            && let Some(native) = self
                .engine_window(&window_id)
                .and_then(|engine_window| self.hosted_native_window(engine_window))
        {
            crate::acted_full_screen::join_full_screen_spaces(native.handle());
        }
    }

    fn host_signal(&self) -> Option<&HostSignal> {
        Some(&self.signal)
    }

    fn updater(&self) -> Option<ardia_ui::host::UpdaterState> {
        let (scratch, background) = (self.config.scratch, self.config.background);
        Some(crate::updater::with(scratch, background, |updater| {
            updater.state()
        }))
    }

    fn update_command(&self, command: ardia_ui::host::UpdateCommand) {
        use ardia_ui::host::UpdateCommand;
        let (scratch, background) = (self.config.scratch, self.config.background);
        crate::updater::with(scratch, background, |updater| match command {
            UpdateCommand::SetAutomatic(on) => updater.set_automatic(on),
            UpdateCommand::SetChannel(channel) => updater.set_channel(channel),
            UpdateCommand::Check => updater.check_now(),
            UpdateCommand::Install => updater.install_now(),
        });
    }

    fn pending_update(&self) -> Option<ardia_ui::host::PendingUpdate> {
        crate::updater::pending_update()
    }

    fn plugin_detail(&self, name: &str) -> Option<ardia_ui::host::PluginDetail> {
        let v3 = self.plugins_v3();
        let mut detail = plugin_route(v3.as_ref()).detail(name)?;
        if name == crate::plugins::v3::CONTROL_PLUGIN && detail.official {
            let control_on = self.program_control_on();
            if control_on && !detail.enabled && !detail.active && detail.problems.is_empty() {
                detail.problems.push(
                    "Control is on, but the plugin is disabled. Turn Command Line off and on to restart it."
                        .to_owned(),
                );
            }
            detail.enabled = control_on;
        }
        Some(detail)
    }

    fn plugin_removal_identity(
        &self,
        name: &str,
    ) -> Option<ardia_ui::plugins::model::RemovalIdentity> {
        let v3 = self.plugins_v3();
        plugin_route(v3.as_ref()).removal_identity(name)
    }

    fn remove_confirmed_plugin(
        &self,
        name: &str,
        confirmed: &ardia_ui::plugins::model::RemovalIdentity,
    ) -> ardia_ui::plugins::model::PluginRemoval {
        let controls = self.is_control_plugin(name);
        let v3 = self.plugins_v3();
        let removal = plugin_route(v3.as_ref()).remove(name, confirmed);
        if removal.removed && controls {
            self.stop_program_control_now();
        }
        self.signal.emit(ardia_ui::host_data::HostTopics::PLUGINS);
        removal
    }

    fn plugin_command(&self, name: &str, command: ardia_ui::host::PluginCommand) {
        match command {
            ardia_ui::host::PluginCommand::Remove => {
                let removed = self
                    .plugin_removal_identity(name)
                    .is_some_and(|identity| self.remove_confirmed_plugin(name, &identity).removed);
                if removed {
                    ardia_telemetry::counts::count("plugin_removals");
                }
            }
            ardia_ui::host::PluginCommand::Restart | ardia_ui::host::PluginCommand::ShowLog => {}
        }
    }

    fn official_plugins(&self) -> Option<Vec<ardia_ui::host::OfficialPlugin>> {
        self.plugins_v3().map(|manager| manager.official_plugins())
    }

    fn install_official_plugin(
        &self,
        name: String,
    ) -> Option<futures::channel::oneshot::Receiver<Result<(), String>>> {
        let manager = self
            .plugins_v3()
            .filter(|manager| manager.serves_official(&name))?;
        let fresh = !manager.owns_official(&name) && !manager.awaiting_v3_upgrade(&name);
        let control_request = if fresh && name == crate::plugins::v3::CONTROL_PLUGIN {
            self.control_install_request()
        } else {
            None
        };
        let delivered = crate::plugins::v3::deliver_official_in_background(&manager, &name, fresh);
        let (answer, reply) = futures::channel::oneshot::channel();
        let weak = self.weak();
        self.spawn(async move {
            let outcome = delivered
                .await
                .unwrap_or_else(|_| Err("The plugin installer stopped. Try again.".into()));
            if let Err(problem) = &outcome {
                log::warn!("Couldn't install {name}: {problem}");
            }
            if let Ok(activated) = &outcome
                && name == crate::plugins::v3::CONTROL_PLUGIN
                && let Some(coordinator) = weak.upgrade()
            {
                if *activated && let Some(request) = control_request {
                    coordinator.enable_control_after_install(request);
                } else if coordinator.program_control_on() {
                    coordinator.sync_control_server();
                }
            }
            let _ = answer.send(outcome.map(|_| ()));
        });
        Some(reply)
    }

    fn cancel_official_install(&self, name: String) {
        if let Some(manager) = self.plugins_v3() {
            manager.cancel_official_install(&name);
        }
    }

    fn official_install_progress(
        &self,
        name: String,
    ) -> Option<ardia_ui::host::OfficialInstallPhase> {
        self.plugins_v3()
            .filter(|manager| manager.installing_official(&name))
            .map(|_| ardia_ui::host::OfficialInstallPhase::Installing)
    }

    fn linked_programs(&self, plugin: String) -> Vec<ardia_ui::host::LinkedProgram> {
        let v3 = self.plugins_v3();
        plugin_route(v3.as_ref()).linked_programs(&plugin)
    }

    fn extensions(&self, window_id: &WindowId) -> ExtensionList {
        self.extension_list(window_id)
    }

    fn new_tab_home(&self, window_id: &WindowId) -> ardia_state::new_tab_extensions::NewTabChoice {
        self.new_tab_page_choice(window_id)
    }

    fn extension_new_tab_page(&self, window_id: &WindowId, tab_id: &TabId) -> Option<String> {
        self.extension_new_tab_page_in(window_id, tab_id)
    }

    fn opened_new_tab_home(
        &self,
        tab_id: &TabId,
        home: &ardia_state::new_tab_extensions::NewTabChoice,
    ) {
        self.note_new_tab_page_opened(tab_id, home);
    }

    fn settle_new_tab_home(&self, window_id: &WindowId, tab_id: &TabId) {
        self.settle_new_tab_page(window_id, tab_id);
    }

    fn cancel_late_new_tab_home(&self, tab_id: &TabId) {
        self.cancel_late_new_tab_page(tab_id);
    }

    fn open_home_window(&self, profile: Option<ProfileId>) {
        self.open_home_window_now(profile);
    }

    fn extension_popup(&self, window_id: &WindowId) -> Option<ExtensionPopupView> {
        self.popup_view(window_id)
    }

    fn cast_panel(&self, tab_id: &TabId) -> Option<CastPanel> {
        self.cast_panel_for(tab_id)
    }

    fn cast_command(&self, command: ardia_ui::host::CastCommand) {
        use ardia_ui::host::CastCommand;
        match command {
            CastCommand::Show(tab) => {
                self.with_engine_tab(&tab, "cast", |engine, id| {
                    engine.show_cast_dialog(id).map(|_| ())
                });
            }
            CastCommand::Start { tab, device } => self.cast_to(&tab, &device),
            CastCommand::Stop { tab, device } => self.stop_cast(&tab, &device),
            CastCommand::Source { tab, screen } => self.choose_cast_source(&tab, screen),
            CastCommand::StopRoute(route_id) => {
                let Some(engine) = self.engine() else {
                    return;
                };
                if let Err(problem) =
                    engine.global(ardia_engine::GlobalCommand::TerminateCastRoute {
                        route_id: route_id.clone(),
                    })
                {
                    log::warn!("casting to {route_id} didn't stop: {problem}");
                }
            }
        }
    }

    fn cast_routes(&self, _window_id: &WindowId) -> Vec<ardia_ui::host_data::CastRouteInfo> {
        self.bridge
            .lock()
            .cast_routes
            .iter()
            .map(|route| ardia_ui::host_data::CastRouteInfo {
                id: route.id.clone(),
                sink: route.sink.clone(),
                description: route.description.clone(),
            })
            .collect()
    }

    fn side_panel(&self, window_id: &WindowId) -> Option<ardia_ui::host_data::SidePanelView> {
        self.side_panel_view(window_id)
    }

    fn side_panel_wanted(&self, window_id: &WindowId) -> bool {
        AppCoordinator::side_panel_wanted(self, window_id)
    }

    fn extension_install(
        &self,
        window_id: &WindowId,
    ) -> Option<ardia_ui::host_data::ExtensionInstallView> {
        self.install_prompt_for(window_id)
    }

    fn tab_capture(&self, tab_id: &TabId) -> Option<ardia_ui::host_data::CaptureBadge> {
        if self.shared_tab(tab_id) {
            return Some(ardia_ui::host_data::CaptureBadge::Screen);
        }
        let access = self
            .bridge
            .lock()
            .runtime(tab_id)
            .media_access
            .unwrap_or_default();
        let screen = access.screen || self.shows_popup_screen_capture(tab_id);
        ardia_ui::host_data::capture_badge(access.camera, access.microphone, screen)
    }

    fn pin_dialog_open(&self, window_id: &WindowId) -> bool {
        self.bridge.lock().pin_dialogs.contains(window_id)
    }

    fn import_progress(&self) -> Option<ImportProgress> {
        AppCoordinator::import_progress(self)
    }

    fn import_browsers(&self) -> Option<Vec<ardia_ui::host_data::ImportBrowser>> {
        self.bridge.lock().import_browsers.clone()
    }

    fn import_command(&self, command: ardia_ui::host::ImportCommand) {
        use ardia_ui::host::ImportCommand;
        match command {
            ImportCommand::Start { source, profile } => crate::import::start(self, source, profile),
            ImportCommand::RefreshBrowsers => crate::import::refresh_browsers(self),
            ImportCommand::Run(plan) => crate::import::run_plan(self, *plan),
            ImportCommand::Cancel => self.abort_import(),
            ImportCommand::ForgetKeys => self.forget_unlocked_keys(),
            ImportCommand::OpenFullDiskAccess => {
                crate::import_readers::open_full_disk_access_settings();
            }
            ImportCommand::OpenExtensionStorePages { profile, urls } => {
                self.open_store_pages(&profile, &urls);
            }
            ImportCommand::NoteStorePagesOpened => self.mark_store_pages_opened(),
        }
    }

    fn unlock_import(
        &self,
        browser_id: String,
        browser_name: String,
    ) -> futures::channel::oneshot::Receiver<Result<(), String>> {
        self.unlock_browser(browser_id, browser_name)
    }

    fn browser_icon(&self, browser_id: &str, points: f32) -> Option<Arc<gpui::Image>> {
        let path = crate::app_icons::browser_app_path(browser_id)?;
        self.file_icon(&path, points)
    }

    fn app_icon_for_pid(&self, pid: i32, points: f32) -> Option<Arc<gpui::Image>> {
        crate::app_icons::running_app_icon(pid, points)
    }

    fn tab_preview(&self, tab_id: &TabId, priority: bool) -> Option<Arc<gpui::Image>> {
        self.tab_preview_for(tab_id, priority)
    }

    fn safari_access(&self) -> bool {
        platform::safari_access()
    }

    fn note_theme_preset(&self, event: ardia_ui::ThemePresetEvent) {
        crate::theme_preset_counts::note(event);
    }

    fn sync_status(&self) -> SyncStatus {
        crate::sync_engine::ui_bridge::status(self)
    }

    fn sync_command(&self, command: ardia_ui::host::SyncCommand) {
        use ardia_ui::host::SyncCommand;
        match command {
            SyncCommand::Refresh => {
                if crate::sync_engine::ui_bridge::running(self).is_none() {
                    self.post(|coordinator| {
                        crate::sync_engine::ui_bridge::engine(coordinator);
                    });
                }
                self.bridge.lock().sync_folder_probe.mark_stale();
                self.refresh_sync();
            }
            SyncCommand::SetType { data_type, on } => self.write_sync_type(&data_type, on),
            SyncCommand::SetOpenTabs(on) => self.write_open_tabs_synced(on),
            SyncCommand::SetProfile { profile, on } => self.write_profile_synced(profile, on),
            SyncCommand::SetProfileTabs { profile, on } => {
                self.write_profile_tabs_synced(profile, on);
            }
        }
    }

    fn sync_action(&self, action: ardia_ui::sync_api::SyncAction) -> ardia_ui::sync_api::SyncReply {
        crate::sync_engine::ui_bridge::action(self, action)
    }

    fn haptic_alignment(&self) {
        crate::profile_sync::haptic_alignment();
    }

    fn take_page_swipes(
        &self,
        window_id: &WindowId,
    ) -> Vec<ardia_ui::window::swipe_overlay::PageSwipe> {
        self.take_page_swipes_of(window_id)
    }

    fn note_swipe_list(&self, window_id: &WindowId, open: bool) {
        self.note_swipe_list_of(window_id, open);
    }

    fn take_user_zooms(&self, window_id: &WindowId) -> Vec<TabId> {
        crate::scroll_zoom::take_user_zooms(&self.store.snapshot(), window_id)
    }

    fn swipe_haptic(&self, haptic: ardia_ui::window::swipe_overlay::SwipeHaptic) {
        crate::page_swipe::haptic(haptic);
    }

    fn page_scroll(
        &self,
        window_id: &WindowId,
        tab_id: Option<&TabId>,
        input: ardia_ui::window::swipe_tracker::ScrollInput,
    ) -> bool {
        self.page_scroll_from_gpui(window_id, tab_id, input)
    }

    fn raise_window(&self, window_id: WindowId) {
        self.effect(ShellEffect::FocusWindow { window: window_id });
    }

    fn settings_pane_shown(&self, pane: Option<&'static str>) {
        crate::webui_pages::settings_shown(pane);
    }

    fn unregister_gpui_window(&self, window_id: WindowId) {
        crate::popup_host::forget_window(self, &window_id);
        self.end_capture_in(&window_id);
        let removed = self.unregister_gpui_bridge(&window_id);
        if !removed || self.config.hosts_native_windows || self.is_shutting_down() {
            return;
        }
        if self.store.snapshot().window(window_id.as_str()).is_none() {
            return;
        }
        self.post(move |coordinator| {
            let open = coordinator
                .store
                .snapshot()
                .window(window_id.as_str())
                .is_some();
            if open
                && !coordinator.is_shutting_down()
                && coordinator.gpui_window(&window_id).is_none()
            {
                coordinator.dispatch(Action::CloseWindow { window: window_id });
            }
        });
    }
}
