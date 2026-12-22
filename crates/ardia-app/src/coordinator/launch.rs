use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::{AppCoordinator, PLUGIN_START_MS, ShellEffect, platform};
use crate::launch_open::LaunchWindow;
use crate::plugins::v3::Launch;

impl AppCoordinator {
    pub fn start_user_scripts(self: &Arc<Self>, data_dir: &std::path::Path) {
        let scripts = crate::user_scripts::UserScripts::start(self, data_dir.to_path_buf());
        let previous = self.user_scripts.lock().replace(scripts);
        if let Some(previous) = previous {
            previous.stop();
        }
    }

    pub(crate) fn sync_user_scripts(&self) {
        let scripts = self.user_scripts.lock().clone();
        if let Some(scripts) = scripts {
            scripts.sync();
        }
    }

    pub(crate) fn wake_user_scripts(&self) {
        let scripts = self.user_scripts.lock().clone();
        if let Some(scripts) = scripts {
            scripts.wake();
        }
    }

    pub(crate) fn start_plugins(
        self: &Arc<Self>,
        data_dir: &std::path::Path,
        scratch: bool,
        loading: Option<std::thread::JoinHandle<Launch>>,
    ) {
        let started = std::time::Instant::now();
        crate::plugins::after_update::take_quit_stops(
            data_dir,
            &crate::counted::token()
                .map(|c| c.epoch().to_owned())
                .unwrap_or_default(),
        );
        let config_dir = crate::plugins::folders::config_dir_for(data_dir, scratch);
        crate::control_events::record_launch(&self.store().snapshot());
        let launch = loading
            .map(|task| {
                task.join()
                    .unwrap_or_else(|error| std::panic::resume_unwind(error))
            })
            .unwrap_or_else(|| Launch::loader(self, data_dir, scratch)());
        self.start_plugins_v3(data_dir, launch);
        crate::config_problems::start(self);
        crate::config_theme::start(self, config_dir);
        ardia_telemetry::counts::add(
            PLUGIN_START_MS,
            started.elapsed().as_millis().min(u128::from(u32::MAX)) as u64,
        );
    }

    fn start_plugins_v3(
        self: &Arc<Self>,
        data_dir: &std::path::Path,
        Launch { manager, active }: Launch,
    ) {
        manager.start_journal_watch();
        manager.hold_until_launch_is_saved();
        let previous = self.plugins_v3.lock().replace(Arc::clone(&manager));
        if let Some(previous) = previous {
            previous.shutdown();
        }
        let safe_mode = crate::plugins::v3::launch_safe_mode(self, active, data_dir);
        crate::plugins::v3::start_in_background(&manager, safe_mode);
    }

    pub fn plugins_v3(&self) -> Option<Arc<crate::plugins::v3::Manager>> {
        self.plugins_v3.lock().clone()
    }

    pub(super) fn note_settings_pane(&self, pane: Option<&'static str>) {
        crate::webui_pages::settings_shown(pane);
        platform::settings_pane_shown(pane);
        if pane.is_some()
            && let Some(manager) = self.plugins_v3()
        {
            manager.recheck_officials();
        }
    }

    pub(crate) fn retire_plugins_v3(&self) {
        let programmable = self.plugins_v3.lock().take();
        if let Some(programmable) = programmable {
            programmable.shutdown();
        }
        self.theme_stale();
    }

    pub(crate) fn theme_bell(&self) -> &Arc<crate::plugins::v3::ThemeBell> {
        &self.theme_bell
    }

    pub(crate) fn theme_stale(&self) {
        self.theme_bell.ring();
        self.sync_app_icon_on_stale(self.side.is_owner());
    }

    pub fn start(&self) {
        if let Some(engine) = self.engine()
            && engine.is_started()
            && !self.started.swap(true, Ordering::AcqRel)
        {
            if let Err(problem) = engine.ask_before_terminating() {
                ardia_telemetry::counts::count("quit_asks_not_installed");
                log::error!("a quit from the system won't ask first: {problem}");
            }
            self.boot_session();
        }
        self.pump();
    }

    pub(crate) fn boot_session(&self) {
        self.sync_control_server();
        self.load_last_tab_policy();
        self.report_cli_active_tab();
        self.prewarm_automation_rules();
        self.recover_download_moves_at_launch();
        self.reclaim_dropped_crx_at_launch();
        crate::app_icon_choice::note_instance(self.config.scratch);
        crate::system_probe::note_instance(self.config.scratch);
        self.load_app_icon();
        self.after_first_windows(AppCoordinator::restore_app_icon);
        self.after_first_windows(|_| crate::system_probe::prewarm_login_item());
        let launch_consent = crate::counted::token();
        self.after_first_windows(move |_| {
            crate::system_probe::prewarm_default_browser_then(move |is_default| {
                if is_default {
                    ardia_telemetry::counts::add_for(
                        launch_consent.as_ref(),
                        "launches_as_default_browser",
                        1,
                    );
                }
            })
        });
        crate::held_keys::install();
        crate::mouse_shortcuts::install(self.weak());
        crate::mouse_gestures::install(self.weak());
        crate::scroll_phase::install();
        crate::layout_write_counts::install();
        crate::scroll_zoom::install(self.weak());
        crate::page_window_drag::install(self.weak());
        crate::peek_links::watch_mouse();
        crate::content_blocker::menu_pick::watch_menu_picks(self.weak());
        self.install_page_swipes();
        let state = self.store.snapshot();
        let has_browser = state.windows.values().any(|w| w.kind.has_tabs());
        let private_launch = self.config.launch_window == Some(LaunchWindow::Private);
        if !has_browser && !private_launch {
            self.open_last_window_or_new(crate::last_window::LastWindowSource::Launch);
        }
        self.effect(ShellEffect::InstallMenu);
        self.start_live();
        self.start_tab_lifecycle();
        let saved = self
            .config
            .data_dir
            .as_deref()
            .and_then(crate::onboarding_doc::read)
            .map(|record| crate::onboarding_launch::SavedOnboarding::of_record(&record));
        if let Some(kind) = crate::onboarding_launch::launch_window(
            self.config.onboarding,
            self.config.background,
            saved,
        ) {
            crate::app_icon_choice::warm_previews();
            self.effect(ShellEffect::OpenUtility(kind));
        }
        self.schedule_release_notes_after_update();
        self.mark_dirty();
    }
}
