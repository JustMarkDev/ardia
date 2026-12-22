use std::cell::RefCell;

use ardia_engine::{
    BrowserEngine, CastRoute, EngineBackend, EngineProfileId, EngineTabId, EngineWindowId,
    NativeView, NativeViewHandle, NativeWindow,
};
use ardia_state::actions::Action;
use ardia_state::{ProfileId, TabId, WindowId};
use ardia_ui::HostTabView;

use super::{AppCoordinator, HostedWindow, Owner, Presentation, platform};
use crate::maps::ProfileOwner;

impl AppCoordinator {
    pub fn follow_platform_focus(&self, window: Option<&WindowId>) {
        let changed = {
            let mut last = self.platform_focus.lock();
            let changed = last.as_ref() != window;
            *last = window.cloned();
            changed
        };
        if changed {
            self.focus_browser_window(window);
            self.check_occlusion_after_focus(window);
            if let (Some(_), Some(hub)) = (window, crate::live::hub()) {
                hub.note_focus();
            }
            self.sync_extension_windows_now();
            for waiter in self.platform_focus_waiters.lock().drain(..) {
                let _ = waiter.send(());
            }
        }
    }

    pub(crate) fn wait_platform_focus(&self) -> futures::channel::oneshot::Receiver<()> {
        let (tx, rx) = futures::channel::oneshot::channel();
        let mut waiters = self.platform_focus_waiters.lock();
        waiters.retain(|sender| !sender.is_canceled());
        waiters.push(tx);
        rx
    }
    pub(crate) fn platform_focus_window(&self) -> Option<WindowId> {
        self.platform_focus.lock().clone()
    }

    pub fn focus_platform_window(&self) {
        self.focus_browser_window(self.platform_window().as_ref());
    }

    pub fn command_window(&self, state: &ardia_state::BrowserState) -> Option<WindowId> {
        self.platform_window()
            .filter(|window| {
                state
                    .window(window.as_str())
                    .is_some_and(|w| w.kind.has_tabs())
            })
            .or_else(|| crate::menu_bridge::focused_window(state))
    }

    fn focus_browser_window(&self, window: Option<&WindowId>) {
        let Some(window) = window else {
            return;
        };
        let state = self.store.snapshot();
        let browser = state
            .window(window.as_str())
            .is_some_and(|w| w.kind.has_tabs());
        if browser && state.focus_order.first() != Some(window) {
            self.dispatch_quietly(Action::FocusWindow {
                window: window.clone(),
            });
        }
    }

    pub fn engine_tab(&self, tab: &TabId) -> Option<EngineTabId> {
        self.bridge.lock().tabs.by_left(tab).copied()
    }

    pub fn engine_is_quitting(&self) -> bool {
        let Some(engine) = self.engine() else {
            return true;
        };
        if !engine.is_started() {
            return true;
        }
        match engine.query(ardia_engine::EngineQuery::KeepAliveState) {
            Ok(state) => state
                .as_str()
                .is_some_and(|state| state.contains("trying_to_quit=1")),
            Err(_) => self.backend == EngineBackend::Mac,
        }
    }

    pub fn engine_window(&self, window: &WindowId) -> Option<EngineWindowId> {
        self.bridge.lock().windows.by_left(window).copied()
    }

    pub fn engine_profile(&self, profile: &ProfileId) -> Option<EngineProfileId> {
        self.bridge.lock().profiles.engine_of(profile)
    }

    pub(crate) fn profile_owner(&self, engine_profile: EngineProfileId) -> Option<Owner> {
        if let Some(owner) = self.bridge.lock().profiles.owner(engine_profile).cloned() {
            return Some(Owner {
                owner,
                certain: true,
            });
        }
        let info = self.engine()?.profile_info(engine_profile).ok()?;
        if !info.off_the_record {
            return None;
        }
        let state = self.store.snapshot();
        let Some(original) = self.private_original(&state, &info.path) else {
            log::info!("{engine_profile} is private, but its own profile isn't known yet");
            return Some(Owner {
                owner: ProfileOwner::Private(state.last_active_profile()),
                certain: false,
            });
        };
        let owner = ProfileOwner::Private(original);
        self.bridge
            .lock()
            .profiles
            .note_owner(engine_profile, owner.clone());
        Some(Owner {
            owner,
            certain: true,
        })
    }

    fn private_original(&self, state: &ardia_state::BrowserState, path: &str) -> Option<ProfileId> {
        if path.is_empty() {
            return None;
        }
        let private = std::path::Path::new(path);
        let by_path = state
            .profile_order
            .iter()
            .filter(|profile| !profile.is_incognito() && self.engine_profile(profile).is_some())
            .filter_map(|profile| {
                let own = self.service_profile_dir(profile)?;
                (!own.is_empty() && private.starts_with(&own)).then(|| (own.len(), profile.clone()))
            })
            .max_by_key(|(length, _)| *length)
            .map(|(_, profile)| profile);
        by_path.or_else(|| {
            let names: Vec<&std::ffi::OsStr> = [
                private.file_name(),
                private.parent().and_then(std::path::Path::file_name),
            ]
            .into_iter()
            .flatten()
            .collect();
            state
                .profile_order
                .iter()
                .filter(|profile| !profile.is_incognito())
                .find(|profile| {
                    let folder = state.engine_profile(profile);
                    let chromium = crate::reconcile::chromium_profile_folder(&folder);
                    names.iter().any(|name| {
                        *name == std::ffi::OsStr::new(&folder)
                            || *name == std::ffi::OsStr::new(&chromium)
                    })
                })
                .cloned()
        })
    }

    pub(crate) fn engine_profile_of(&self, tab: &TabId) -> Option<EngineProfileId> {
        let profile = self
            .store
            .snapshot()
            .tab(tab.as_str())
            .map(|t| t.profile_id.clone())?;
        self.engine_profile(&profile)
    }

    pub fn cast_routes(&self) -> Vec<CastRoute> {
        self.bridge.lock().cast_routes.clone()
    }

    pub fn held_prompts(&self) -> Vec<ardia_engine::EngineEvent> {
        self.bridge.lock().prompts.held().cloned().collect()
    }

    pub fn blocked_popups(&self, tab: &TabId) -> Vec<ardia_engine::BlockedPopup> {
        self.bridge.lock().prompts.blocked_popups(tab)
    }

    pub fn open_blocked_popup(&self, tab: &TabId, popup_id: &str, always: bool) -> bool {
        if crate::webkit::page::has(tab) {
            return self.open_webkit_blocked_popup(tab, popup_id, always);
        }
        let popup = self.bridge.lock().prompts.take_popup(tab, popup_id);
        match (popup, self.engine_tab(tab), self.engine()) {
            (Some(popup), Some(engine_tab), Some(engine)) => engine
                .open_blocked_popup(engine_tab, &popup.id, always)
                .is_ok(),
            _ => false,
        }
    }

    pub(crate) fn with_engine_tab(
        &self,
        tab: &TabId,
        what: &str,
        run: impl FnOnce(&dyn BrowserEngine, EngineTabId) -> ardia_engine::EngineResult<()>,
    ) {
        self.engine_tab_refuses(tab, what, run);
    }

    pub(super) fn engine_tab_refuses(
        &self,
        tab: &TabId,
        what: &str,
        run: impl FnOnce(&dyn BrowserEngine, EngineTabId) -> ardia_engine::EngineResult<()>,
    ) -> bool {
        let (Some(engine_tab), Some(engine)) = (self.engine_tab(tab), self.engine()) else {
            log::debug!("{tab} has no page yet to {what}");
            return false;
        };
        match run(engine.as_ref(), engine_tab) {
            Ok(()) => false,
            Err(problem) => {
                log::warn!("{tab} couldn't {what}: {problem}");
                true
            }
        }
    }

    pub(crate) fn forget_devtools_view(&self, tab: EngineTabId) {
        if let Some(side) = self.side.get() {
            let view = side.borrow_mut().devtools.remove(&tab);
            drop(view);
        }
    }

    pub(crate) fn forget_hosted(&self, window: EngineWindowId) {
        self.forget_hidden_page_shelf(window);
        if let Some(side) = self.side.get() {
            let hosted = side.borrow_mut().hosted.remove(&window);
            drop(hosted);
        }
    }

    #[doc(hidden)]
    pub fn host_engine_window(
        &self,
        window: EngineWindowId,
        native: NativeWindow,
        view: NativeView,
    ) {
        if let Some(side) = self.side.get() {
            let new_ptr = view.handle().as_ptr();
            let replaced = side.borrow_mut().hosted.insert(window, (native, view));
            platform::forget_replaced_host(new_ptr, replaced);
        }
    }

    pub fn should_focus_browser_window(&self, window: &WindowId) -> bool {
        self.window_presentation(window) == Presentation::Activate
    }

    pub fn present_window(&self, window: &WindowId) -> Presentation {
        let presentation = self.window_presentation(window);
        if presentation == Presentation::ShowInactive {
            self.show_window_inactive(window);
        }
        presentation
    }

    pub fn host_alive(&self, window: &WindowId, host: HostedWindow) -> bool {
        let (Some(engine_window), Some(side)) = (self.engine_window(window), self.side.get())
        else {
            return false;
        };
        side.borrow()
            .hosted
            .get(&engine_window)
            .is_some_and(|(native, view)| {
                native.handle().as_ptr() as usize == host.window
                    && view.handle().as_ptr() as usize == host.view
            })
    }

    pub(crate) fn forget_gone_view(&self, gone: NativeViewHandle) {
        let Some(gone_views) = self.gone_views.get() else {
            return;
        };
        gone_views.borrow_mut().push(gone);
        ardia_ui::window::native_views::page_retired(gone);
        self.forget_gone_views();
        if !gone_views.borrow().is_empty() {
            self.mark_dirty();
        }
    }

    pub(crate) fn forget_gone_views(&self) {
        let Some(mut side) = self.side().and_then(|side| side.try_borrow_mut().ok()) else {
            return;
        };
        let gone = self.gone_views.get().map(RefCell::take).unwrap_or_default();
        if gone.is_empty() {
            return;
        }
        let views = &mut *side;
        let held: Vec<NativeView> = [&mut views.views, &mut views.devtools]
            .into_iter()
            .flat_map(|views| views.extract_if(|_, view| gone.contains(&view.handle())))
            .map(|(_, view)| view)
            .collect();
        drop(side);
        if !held.is_empty() {
            ardia_telemetry::counts::count("page_views_forgotten_when_gone");
            self.mark_dirty();
        }
    }

    pub(crate) fn keep_page_view(&self, tab: EngineTabId, view: NativeView) {
        self.forget_gone_views();
        if let Some(side) = self.side() {
            side.borrow_mut().views.insert(tab, view);
        }
    }

    pub(crate) fn held_page_view(&self, tab: EngineTabId) -> Option<NativeViewHandle> {
        gpui_platform::settle_native_view_notices();
        self.forget_gone_views();
        let held = self
            .side()?
            .borrow()
            .views
            .get(&tab)
            .map(NativeView::handle)?;
        let gone = self.gone_views.get()?.borrow().contains(&held);
        (!gone).then_some(held)
    }

    pub fn tab_views(&self, tab: &TabId) -> Option<HostTabView> {
        let state = self.store.snapshot();
        state.tab(tab.as_str())?;
        if let Some(views) = self.webkit_views(tab) {
            return Some(views);
        }
        let empty = HostTabView {
            tab_id: tab.clone(),
            page_view: None,
            devtools_view: None,
        };
        if !self.hands_out_page_views() {
            return Some(empty);
        }
        let engine_tab = self.engine_tab(tab)?;
        let side = self.side.get()?;
        let engine = self.engine()?;
        let page_view = match self.held_page_view(engine_tab) {
            Some(handle) => Some(handle),
            None => match engine.native_view_handle(engine_tab) {
                Ok(view) => {
                    let handle = view.handle();
                    self.keep_page_view(engine_tab, view);
                    log::debug!("{tab} shows its page");
                    Some(handle)
                }
                Err(problem) => {
                    log::debug!("{tab} has no page view yet: {problem}");
                    None
                }
            },
        };
        let devtools_view = if self.devtools_open(tab) {
            let cached = side
                .borrow()
                .devtools
                .get(&engine_tab)
                .map(NativeView::handle);
            match cached {
                Some(handle) => Some(handle),
                None => match engine.devtools_view_handle(engine_tab) {
                    Ok(Some(view)) => {
                        let handle = view.handle();
                        side.borrow_mut().devtools.insert(engine_tab, view);
                        Some(handle)
                    }
                    _ => None,
                },
            }
        } else {
            None
        };
        Some(HostTabView {
            page_view,
            devtools_view,
            ..empty
        })
    }
}
