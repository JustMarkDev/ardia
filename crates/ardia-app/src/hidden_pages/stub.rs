use ardia_engine::{EngineTabId, EngineWindowId};

use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(crate) fn park_hidden_page(
        &self,
        _engine_window: EngineWindowId,
        _engine_tab: EngineTabId,
        _opened_into_empty_strip: bool,
    ) {
    }

    pub(crate) fn follow_shown_pages(
        &self,
        _engine_window: EngineWindowId,
        _shown: &[EngineTabId],
    ) {
    }

    pub(crate) fn release_closed_hidden_pages(&self) {}

    pub(crate) fn forget_hidden_page_shelf(&self, _engine_window: EngineWindowId) {}
}
