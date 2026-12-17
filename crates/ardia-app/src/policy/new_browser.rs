use ardia_engine::{EngineProfileId, EngineTabId, EngineWindowId};

use super::AppCoordinator;

impl AppCoordinator {
    pub fn window_for_new_browser(
        &self,
        profile: Option<EngineProfileId>,
    ) -> Option<EngineWindowId> {
        let profile = profile?;
        let window = self.window_for_new_tabs(Some(profile))?;
        (!self.window_hosts_engine_profile(window, profile)).then_some(window)
    }

    pub(super) fn window_hosts_engine_profile(
        &self,
        window: EngineWindowId,
        profile: EngineProfileId,
    ) -> bool {
        let engine_tabs: Vec<EngineTabId> = {
            let state = self.store().snapshot();
            let Some(bridge) = self.bridge.try_lock() else {
                return true;
            };
            let Some(listed) = bridge.windows.by_right(&window).cloned() else {
                return true;
            };
            state
                .tabs
                .values()
                .filter(|tab| tab.window_id == listed)
                .filter_map(|tab| bridge.tabs.by_left(&tab.id).copied())
                .collect()
        };
        let Some(engine) = self.engine() else {
            return true;
        };
        engine_tabs
            .into_iter()
            .any(|tab| engine.tab_info(tab).ok().and_then(|info| info.profile) == Some(profile))
    }
}
