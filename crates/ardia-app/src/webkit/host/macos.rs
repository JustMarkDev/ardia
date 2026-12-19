use std::sync::Weak;

use ardia_state::TabId;
use ardia_webkit::host::{Host, PageHost};
use ardia_webkit::plugin_bridge::WebKitPlan;
use serde_json::Value;

use crate::coordinator::AppCoordinator;
use crate::webkit::host::{Adapter, capture};
use crate::webkit::{context_menu::OpenMode, media, notifications, telemetry};

impl Host for Adapter {
    fn coordinator(&self) -> Option<std::sync::Arc<dyn PageHost>> {
        Some(notifications::coordinator()?)
    }

    fn native(&self) -> &dyn ardia_webkit::host::NativeHost {
        self
    }
}

impl PageHost for AppCoordinator {
    fn capture(&self, profile: String, origin: String, id: u64) {
        capture(self, profile, origin, id);
    }

    fn can_go_back(&self, tab: &TabId) -> bool {
        self.store()
            .snapshot()
            .tab(tab.as_str())
            .is_some_and(|t| t.live.can_go_back)
    }

    fn search_engine(&self) -> (String, String) {
        let engine = self.store().snapshot().default_search_engine();
        (engine.name, engine.id)
    }

    fn load_answers(&self, profile: String, origin: String, done: Box<dyn FnOnce() + Send>) {
        self.post(move |c| c.load_webkit_answers(&profile, &origin, move |_| done()));
    }

    fn load_policy(&self, profile: String, origin: String, done: Box<dyn FnOnce() + Send>) {
        self.post(move |c| c.load_webkit_policy(&profile, &origin, done));
    }

    fn display(&self, tab: TabId, origin: String, frame_origin: String) {
        self.post(move |c| c.webkit_display_request(&tab, origin, frame_origin));
    }

    fn drop_capture(&self, tab: TabId, ids: Vec<String>) {
        self.post(move |c| c.webkit_capture_dropped(&tab, ids));
    }
}

impl ardia_webkit::host::NativeHost for Adapter {
    fn selection_open_mode(&self, platform: bool, shift: bool, alt: bool) -> OpenMode {
        use ardia_ui::pages::bookmarks::open::OpenMode as Mode;
        match ardia_ui::site::selection_open_mode(platform, shift, alt) {
            Mode::Current => OpenMode::Current,
            Mode::Background => OpenMode::Background,
            Mode::Foreground => OpenMode::Foreground,
            Mode::Window => OpenMode::Window,
            Mode::Incognito => OpenMode::Incognito,
            Mode::Split => OpenMode::Split,
        }
    }

    fn page_gone(&self, tab: &TabId) -> bool {
        media::page_gone(tab)
    }

    fn held(&self, handle: ardia_engine::NativeViewHandle, held: bool) {
        use ardia_ui::window::native_views;
        if let native_views::HeldRelease::Deferred(moved) =
            native_views::set_held_elsewhere(handle, held)
        {
            telemetry::note_webkit_count_for(moved.as_ref(), "fullscreenMovedWithTab");
        }
    }

    fn retired(&self, handle: ardia_engine::NativeViewHandle) {
        use ardia_ui::window::native_views;
        native_views::set_held_elsewhere(handle, false);
        native_views::page_retired(handle);
    }

    fn navigated(&self, tab: &TabId) {
        crate::control_ops::challenge::navigated(tab);
    }

    fn pip_return(&self, needs_activation: bool) {
        crate::pip_activation::claim_webkit_return(needs_activation);
    }

    fn external_opened(&self, url: &str, from: Option<TabId>) {
        if crate::little_handoff::is_app_link(url) {
            crate::little_handoff::app_link_opened_from(from);
        }
    }

    fn forget_asks(&self, tab: &TabId) -> Vec<String> {
        notifications::forget_asks(tab)
    }

    fn prime(&self, profile: &str) {
        notifications::prime(profile);
    }

    fn worker_notification(
        &self,
        note: notifications::WorkerNote,
        register: ardia_webkit::host::RegisterWorker,
    ) {
        notifications::worker_notification(note, register);
    }

    fn open_worker_window(
        &self,
        profile: &str,
        origin: Option<&str>,
        held: &str,
        url: &str,
    ) -> bool {
        notifications::open_worker_window(profile, origin, held, url)
    }
}

pub(crate) fn post_plugin_scripts(
    coordinator: &Weak<AppCoordinator>,
    owner: &str,
    plan: WebKitPlan,
) {
    let owner = owner.to_owned();
    if let Some(c) = coordinator.upgrade() {
        c.post(move |_| crate::webkit::plugin_scripts::set(&owner, plan));
    }
}

pub(crate) fn post_plugin_frame(coordinator: &Weak<AppCoordinator>, owner: &str, frame: Value) {
    let owner = owner.to_owned();
    if let Some(c) = coordinator.upgrade() {
        c.post(move |_| crate::webkit::plugin_scripts::bridge_frame(&owner, &frame));
    }
}

pub(crate) fn install_notification_responder(
    make: impl FnOnce() -> crate::notifications::Responder,
) {
    crate::notifications::install_responder(make());
}

pub(crate) fn activate_on_click(action: &str) {
    ardia_webkit::notification_hub::activate_on_click(action);
}

impl AppCoordinator {
    pub(crate) fn load_webkit_policy(
        &self,
        profile: &str,
        origin: &str,
        then: impl FnOnce() + 'static,
    ) {
        let (Some(engine), Some(dir)) = (self.engine(), self.webkit_engine_profile_dir(profile))
        else {
            return then();
        };
        let reply = ardia_engine::Services::new(engine.as_ref(), &dir)
            .sites()
            .settings(origin);
        let profile = profile.to_owned();
        let origin = origin.to_owned();
        self.spawn(async move {
            match reply.await {
                Ok(rules) => {
                    crate::webkit::site_settings::remember_policy(&profile, &origin, &rules)
                }
                Err(problem) => log::debug!("WebKit site settings didn't load: {problem}"),
            }
            then();
        });
    }
}

impl ardia_webkit::site_sync::CookieObserver for AppCoordinator {
    fn cookies_changed_in(&self, profile: String) {
        if self.carries_site_data_in_background() {
            self.queue_cookie_observation(profile, true);
        }
    }
}

pub(crate) fn carry_host_zoom(
    state: &ardia_state::BrowserState,
    tab: &ardia_state::tabs::Tab,
    host: &str,
) {
    crate::webkit::page::set_host_zoom(&state.engine_profile(&tab.profile_id), host, tab.zoom);
}

#[cfg(test)]
pub fn page_url(tab: &TabId) -> Option<String> {
    crate::race_lab::WEBKIT_PAGES
        .with(|pages| pages.borrow().get(tab).cloned())
        .or_else(|| ardia_webkit::services::page_url(tab))
}

#[cfg(test)]
#[path = "site_tests.rs"]
mod site_tests;
