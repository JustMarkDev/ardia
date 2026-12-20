use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(crate) fn follow_window_pages(
        &self,
        state: &ardia_state::BrowserState,
        window: &ardia_state::windows::BrowserWindow,
        engine_window: ardia_engine::EngineWindowId,
    ) {
        let peek = state
            .shown_peek(window.id.as_str())
            .map(|peek| peek.tab_id.clone());
        let shown: Vec<ardia_engine::EngineTabId> = crate::reconcile::shown_tabs(state, window)
            .iter()
            .filter(|tab| Some(*tab) != peek.as_ref())
            .filter_map(|tab| self.engine_tab(tab))
            .collect();
        self.follow_shown_pages(engine_window, &shown);
    }

    pub(crate) fn strip_is_empty(
        &self,
        state: &ardia_state::BrowserState,
        window: &ardia_state::WindowId,
        profile: &ardia_state::ProfileId,
    ) -> bool {
        let bridge = self.bridge.lock();
        !bridge.tabs.iter().any(|(tab, _)| {
            bridge.tab_home(tab) == Some(window)
                && state
                    .tab(tab.as_str())
                    .is_some_and(|listed| &listed.profile_id == profile)
        })
    }
}
