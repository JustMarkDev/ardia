use ardia_engine::EngineTabId;
use ardia_state::{TabId, WindowId};

use crate::coordinator::AppCoordinator;
use crate::new_tab_pages::shows_bare_new_tab;

#[derive(Debug, PartialEq)]
pub(crate) enum PendingExtension {
    Action(String),
    SidePanel(String),
}

impl AppCoordinator {
    pub(super) fn extension_action_tab(
        &self,
        tab: &TabId,
        pending: impl FnOnce() -> PendingExtension,
    ) -> Option<EngineTabId> {
        let state = self.store.snapshot();
        let listed = state.tab(tab.as_str())?;
        if !listed.shows_new_tab() || !shows_bare_new_tab(listed) {
            return self.engine_tab(tab);
        }
        let window = &listed.window_id;
        if state.window(window.as_str())?.active_tab() != Some(tab) {
            return None;
        }
        let engine = self.engine()?;
        let page = self.engine_tab(tab).or_else(|| {
            self.materialize(&state, tab, window, self.engine_window(window)?, &engine)
        })?;
        if engine.tab_info(page).ok()?.tab_id <= 0 {
            self.bridge.lock().runtime_mut(tab).engine.pending_extension =
                Some(Box::new(pending()));
            return None;
        }
        Some(page)
    }

    pub(crate) fn resume_extension_action(&self, window: &WindowId, tab: &TabId) {
        let pending = self
            .bridge
            .lock()
            .runtime_mut(tab)
            .engine
            .pending_extension
            .take();
        let Some(pending) = pending else {
            return;
        };
        let state = self.store.snapshot();
        if !state.active_tab(window.as_str()).is_some_and(|listed| {
            listed.id == *tab && listed.shows_new_tab() && shows_bare_new_tab(listed)
        }) {
            return;
        }
        match *pending {
            PendingExtension::Action(id) => self.run_extension_action(tab, &id),
            PendingExtension::SidePanel(id) => {
                self.flip_side_panel_on(window, Some(tab.clone()), &id)
            }
        }
    }

    pub(crate) fn extension_shortcut(&self, source: &TabId, extension_id: &str) {
        let state = self.store.snapshot();
        let Some(origin) = state.tab(source.as_str()) else {
            return;
        };
        if let Some(active) = state.active_tab(origin.window_id.as_str())
            && active.shows_new_tab()
            && state.shown_peek(origin.window_id.as_str()).is_none()
        {
            if active.profile_id == origin.profile_id {
                self.run_extension_action(&active.id, extension_id);
            }
            return;
        }
        self.run_extension_action(source, extension_id);
    }

    pub(crate) fn flip_side_panel(&self, window: &WindowId, extension_id: &str) {
        let page = self.panel_page(window);
        if let Some(tab) = &page
            && self
                .extension_action_tab(tab, || PendingExtension::SidePanel(extension_id.to_owned()))
                .is_none()
        {
            return;
        }
        self.flip_side_panel_on(window, page, extension_id);
    }
}
