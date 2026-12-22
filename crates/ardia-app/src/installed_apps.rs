use std::path::PathBuf;
use std::time::Instant;

use ardia_state::ids::TabId;

use crate::coordinator::AppCoordinator;

mod shims;

use shims::installed_app_matching;

pub const SHIMS_SUBPATH: &str = "Applications/Chromium Apps.localized";

pub struct InstalledApp {
    pub name: String,
    pub path: PathBuf,
    pub app_id: Option<String>,
    pub profile_folder: Option<String>,
}

#[derive(Clone)]
pub(crate) struct ShimsFolder {
    pub dir: PathBuf,
    pub chromium_dir: PathBuf,
    pub profile_folder: String,
}

impl AppCoordinator {
    pub fn installed_app_for(&self, tab: &TabId) -> Option<InstalledApp> {
        let state = self.store.snapshot();
        let page = state.tab(tab.as_str())?;
        if Self::SUPPORTS_APP_SHIMS && !page.profile_id.is_incognito() {
            self.refresh_shims(&state, &page.profile_id);
        }
        self.shown_installed_app(tab)
    }

    pub fn shown_installed_app(&self, tab: &TabId) -> Option<InstalledApp> {
        let state = self.store.snapshot();
        let page = state
            .tab(tab.as_str())
            .filter(|page| !page.profile_id.is_incognito())?;
        if !Self::SUPPORTS_APP_SHIMS || self.runs_in_webkit(tab) {
            return None;
        }
        self.match_app_shim(&state, &page.profile_id, &page.url)
    }

    pub(crate) fn open_installed_app(
        &self,
        app: &InstalledApp,
        failed: impl FnOnce(&AppCoordinator) + 'static,
    ) -> bool {
        let path = app.path.to_string_lossy().to_string();
        self.open_file_path_or(&path, failed)
    }

    pub(crate) fn installed_app_for_profile(
        &self,
        profile: &ardia_state::ProfileId,
        url: &str,
    ) -> Option<InstalledApp> {
        if !Self::SUPPORTS_APP_SHIMS || self.config.background {
            return None;
        }
        let state = self.store.snapshot();
        if profile.is_incognito() {
            return None;
        }
        self.refresh_shims(&state, profile);
        self.match_app_shim(&state, profile, url)
    }

    fn shims_folder(
        &self,
        state: &ardia_state::BrowserState,
        profile: &ardia_state::ProfileId,
    ) -> Option<ShimsFolder> {
        let profile_folder =
            crate::reconcile::chromium_profile_folder(&state.engine_profile(profile));
        let data_dir = self.config.data_dir.as_ref()?;
        let home = std::env::var_os("HOME")?;
        Some(ShimsFolder {
            dir: PathBuf::from(home).join(SHIMS_SUBPATH),
            chromium_dir: data_dir.join(crate::adopt::ENGINE_DIR),
            profile_folder,
        })
    }

    fn refresh_shims(&self, state: &ardia_state::BrowserState, profile: &ardia_state::ProfileId) {
        if let Some(folder) = self.shims_folder(state, profile) {
            shims::read(&folder, Instant::now());
        }
    }

    fn match_app_shim(
        &self,
        state: &ardia_state::BrowserState,
        profile: &ardia_state::ProfileId,
        url: &str,
    ) -> Option<InstalledApp> {
        let folder = self.shims_folder(state, profile)?;
        let (app, stale) = installed_app_matching(&folder, url, Instant::now());
        if stale {
            self.read_shims_later(folder);
        }
        app
    }

    fn read_shims_later(&self, folder: ShimsFolder) {
        if !shims::claim_reading() {
            return;
        }
        let me = self.weak();
        let scope = crate::control_scope::ControlScope::current();
        let spawned =
            crate::counted::utility_under("installed-apps", crate::counted::token(), move || {
                let changed = scope.run(|| {
                    let changed = shims::read(&folder, Instant::now());
                    shims::finish_reading();
                    changed
                });
                if changed && let Some(me) = me.upgrade() {
                    me.post(|c| {
                        c.note_menu_change();
                        c.signal.emit(ardia_ui::host_data::HostTopics::PAGE);
                    });
                }
            });
        if let Err(problem) = spawned {
            log::warn!("couldn't look for installed apps: {problem}");
            shims::finish_reading();
        }
    }

    pub(crate) fn capture_external_link(
        &self,
        url: &str,
        plan: &crate::links::LinkPlan,
        batch: crate::links::Batch,
        origin: &crate::links::LinkOrigin,
        opened: &crate::links::BatchOpened,
        options: &crate::links::LinkOptions,
    ) -> bool {
        let state = self.store.snapshot();
        let profile = plan.profile().clone();
        if plan.is_incognito() || !state.settings.open_links_in_apps {
            return false;
        }
        let Some(app) = self.installed_app_for_profile(&profile, url) else {
            return false;
        };
        let fallback = {
            let options = crate::links::LinkOptions {
                skip_capture: true,
                ..options.clone()
            };
            let (url, plan) = (url.to_owned(), plan.clone());
            let (origin, opened) = (origin.clone(), opened.clone());
            move |me: &AppCoordinator| {
                me.open_planned_link(url, plan, batch, origin, &opened, options);
                me.release_link_batch(batch, true);
            }
        };
        self.hold_link_batch(batch);
        let launching = self.open_link_in_installed_app(
            url,
            &app,
            &profile,
            "external_links_opened_in_apps",
            move |me| me.release_link_batch(batch, true),
            fallback,
        );
        if !launching {
            self.release_link_batch(batch, false);
        }
        launching
    }

    pub(crate) fn capture_link_in_installed_app(
        &self,
        tab: ardia_engine::EngineTabId,
        pending: &crate::events_pump::PendingLink,
        info: &ardia_engine::TabInfo,
        link: &crate::new_tab_links::ClickedLink,
    ) -> bool {
        let state = self.store.snapshot();
        let opens_new_page = matches!(link.disposition.as_str(), "foreground_tab" | "window");
        if !state.settings.open_links_in_apps
            || !opens_new_page
            || !self.opened_by_plain_mouse_click(tab)
        {
            return false;
        }
        let Some(listed) = state.tab(pending.opener.as_str()) else {
            return false;
        };
        if state
            .window(pending.window.as_str())
            .is_none_or(|window| window.kind != ardia_state::windows::WindowKind::Main)
        {
            return false;
        }
        let Some(profile) = captured_profile(pending, &listed.profile_id) else {
            return false;
        };
        let webkit = self.runs_in_webkit(&pending.opener);
        let app = self.installed_app_for_profile(&profile, &info.url);
        if !captures_link_for_app(
            state.settings.open_links_in_apps,
            profile.is_incognito(),
            false,
            webkit,
            app.as_ref(),
        ) {
            return false;
        }
        let Some(app) = app else {
            return false;
        };
        let fallback = {
            let (pending, info, link) = (pending.clone(), info.clone(), link.clone());
            move |me: &AppCoordinator| me.place_link_tab_late(tab, pending, info, link)
        };
        let succeeded = move |me: &AppCoordinator| {
            me.bridge.lock().closing_tabs.insert(tab);
            if let Some(engine) = me.engine() {
                let _ = engine.close_now(tab);
            }
        };
        self.open_link_in_installed_app(
            &info.url,
            &app,
            &profile,
            "links_opened_in_apps",
            succeeded,
            fallback,
        )
    }

    pub(crate) fn open_link_in_installed_app(
        &self,
        url: &str,
        app: &InstalledApp,
        profile: &ardia_state::ProfileId,
        counted_as: &'static str,
        succeeded: impl FnOnce(&AppCoordinator) + Send + 'static,
        fallback: impl FnOnce(&AppCoordinator) + Send + 'static,
    ) -> bool {
        let Some(app_id) = app.app_id.clone() else {
            return false;
        };
        if self.engine().is_none() || !self.store.snapshot().profiles.contains_key(profile) {
            return false;
        }
        let launch = AppLaunch {
            app_id,
            url: url.to_owned(),
            counted_as,
            succeeded: Box::new(succeeded),
            fallback: Box::new(fallback),
        };
        let wanted = profile.clone();
        self.when_profile_loaded(
            profile,
            Box::new(move |me: &AppCoordinator| me.launch_in_installed_app(&wanted, launch)),
        );
        true
    }

    fn launch_in_installed_app(&self, profile: &ardia_state::ProfileId, launch: AppLaunch) {
        let (Some(dir), Some(engine)) = (self.service_profile_dir(profile), self.engine()) else {
            log::debug!("{profile} isn't loaded, so a link stays out of its installed app");
            return (launch.fallback)(self);
        };
        let me = self.weak();
        self.spawn(async move {
            let AppLaunch {
                app_id,
                url,
                counted_as,
                succeeded,
                fallback,
            } = launch;
            let launched = ardia_engine::Services::new(engine.as_ref(), &dir)
                .web_apps()
                .launch(&app_id, &url)
                .await;
            let Some(me) = me.upgrade() else {
                return;
            };
            match launched {
                Ok(_) => {
                    ardia_telemetry::counts::count(counted_as);
                    succeeded(&me);
                }
                Err(problem) => {
                    log::debug!("{url} didn't open in an installed app: {problem}");
                    fallback(&me);
                }
            }
        });
    }

    pub(crate) fn when_profile_loaded(&self, profile: &ardia_state::ProfileId, loaded: Deferred) {
        if self.resolve_profile(profile).is_none() {
            let mut bridge = self.bridge.lock();
            if bridge.profile_waits.contains_key(profile) {
                let token = crate::counted::token();
                bridge
                    .profile_load_waiters
                    .entry(profile.clone())
                    .or_default()
                    .push(Box::new(move |me: &AppCoordinator| {
                        ardia_telemetry::counts::counting_under(token, || loaded(me))
                    }));
                return;
            }
        }
        loaded(self);
    }

    pub(crate) fn wake_profile_load_waiters(&self, profile: &ardia_state::ProfileId) {
        let waiters = {
            let mut bridge = self.bridge.lock();
            if bridge.profile_waits.contains_key(profile) {
                return;
            }
            bridge.profile_load_waiters.remove(profile)
        };
        for loaded in waiters.into_iter().flatten() {
            loaded(self);
        }
    }
}

pub(crate) type Deferred = Box<dyn FnOnce(&AppCoordinator) + Send>;

struct AppLaunch {
    app_id: String,
    url: String,
    counted_as: &'static str,
    succeeded: Deferred,
    fallback: Deferred,
}

pub(crate) fn captures_link_for_app(
    setting_on: bool,
    is_incognito: bool,
    opener_moved_profile: bool,
    webkit: bool,
    app: Option<&InstalledApp>,
) -> bool {
    setting_on && !is_incognito && !opener_moved_profile && !webkit && app.is_some()
}

pub(crate) fn captured_profile(
    pending: &crate::events_pump::PendingLink,
    opener_profile: &ardia_state::ProfileId,
) -> Option<ardia_state::ProfileId> {
    match pending.profile.as_ref() {
        Some(profile) if profile == opener_profile => Some(profile.clone()),
        Some(_) => None,
        None => Some(opener_profile.clone()),
    }
}
