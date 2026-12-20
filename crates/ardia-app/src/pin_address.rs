use ardia_engine::EngineTabId;

use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(crate) fn keeps_pin_address(&self, page: EngineTabId, url: &str) -> bool {
        if !ardia_state::tabs::is_blank_address(url) {
            return false;
        }
        let Some(tab) = self.state_tab(page) else {
            return false;
        };
        let state = self.store().snapshot();
        let pinned = state
            .tab(tab.as_str())
            .is_some_and(|t| t.blank_would_drop_pin_home(url));
        pinned
            && self
                .engine()
                .and_then(|engine| engine.tab_info(page).ok())
                .is_some_and(|info| info.committed_initial && !info.initial_document_accessed)
    }
}
