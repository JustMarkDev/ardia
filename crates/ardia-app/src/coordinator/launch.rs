use std::sync::Arc;
use std::sync::atomic::Ordering;

use ardia_ui::UtilityWindowKind;

use super::{AppCoordinator, PLUGIN_START_MS, ShellEffect};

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

    pub fn start_plugins(self: &Arc<Self>, data_dir: &std::path::Path, scratch: bool) {
        let started = std::time::Instant::now();
        crate::plugins::after_update::take_quit_stops(
            data_dir,
            &crate::counted::token()
                .map(|c| c.epoch().to_owned())
                .unwrap_or_default(),
        );
        let home = crate::plugins::folders::home_dir();
        let config_dir =
            crate::plugins::folders::config_dir_for(data_dir, scratch, home.as_deref());
        crate::control_events::record_launch(&self.store().snapshot());
        self.start_plugins_v3(data_dir, scratch);
        crate::config_problems::start(self);
        crate::config_theme::start(self, config_dir);
        ardia_telemetry::counts::add(
            PLUGIN_START_MS,
            started.elapsed().as_millis().min(u128::from(u32::MAX)) as u64,
        );
    }

    fn start_plugins_v3(self: &Arc<Self>, data_dir: &std::path::Path, scratch: bool) {
        let manager = crate::plugins::v3::create(self, data_dir, scratch);
        let previous = self.plugins_v3.lock().replace(Arc::clone(&manager));
        if let Some(previous) = previous {
            previous.shutdown();
        }
        let safe_mode = crate::plugins::v3::launch_safe_mode(self, &manager, data_dir);
        crate::plugins::v3::start_in_background(&manager, safe_mode);
    }

    pub fn plugins_v3(&self) -> Option<Arc<crate::plugins::v3::Manager>> {
        self.plugins_v3.lock().clone()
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
        crate::system_probe::prewarm_login_item();
        let launch_consent = crate::counted::token();
        crate::system_probe::prewarm_default_browser_then(move |is_default| {
            if is_default {
                ardia_telemetry::counts::add_for(
                    launch_consent.as_ref(),
                    "launches_as_default_browser",
                    1,
                );
            }
        });
        crate::webkit::content_rules::start(self.config.data_dir.as_deref(), None);
        self.install_webkit_services();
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
        if !has_browser {
            self.open_last_window_or_new(crate::last_window::LastWindowSource::Launch);
        }
        self.effect(ShellEffect::InstallMenu);
        self.start_live();
        self.start_tab_lifecycle();
        if self.config.onboarding && !self.config.background {
            let fresh = self
                .config
                .data_dir
                .as_deref()
                .and_then(crate::onboarding_doc::read)
                .is_none_or(|record| {
                    !record.completed && record.step.as_deref().is_none_or(|step| step == "intro")
                });
            self.effect(ShellEffect::OpenUtility(if fresh {
                UtilityWindowKind::Intro
            } else {
                UtilityWindowKind::Onboarding
            }));
        }
        self.schedule_release_notes_after_update();
        self.mark_dirty();
    }
}
