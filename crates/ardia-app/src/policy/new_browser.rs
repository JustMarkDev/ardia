use ardia_engine::{EngineProfileId, EngineTabId, EngineWindowId};

use super::AppCoordinator;

impl AppCoordinator {
    pub fn window_for_new_browser(
        &self,
        profile: Option<EngineProfileId>,
    ) -> Option<EngineWindowId> {
        let profile = profile?;
        let front = self
            .windows_for_new_tabs(Some(profile))
            .into_iter()
            .next()?;
        let window = self.engine_windows.left(&front)?;
        (!self.window_hosts_engine_profile(window, profile)).then_some(window)
    }

    pub(super) fn window_hosts_engine_profile(
        &self,
        window: EngineWindowId,
        profile: EngineProfileId,
    ) -> bool {
        let engine_tabs: Vec<EngineTabId> = {
            let state = self.store().snapshot();
            let Some(listed) = self.engine_windows.get(&window) else {
                return true;
            };
            state
                .tabs
                .values()
                .filter(|tab| tab.window_id == listed)
                .filter_map(|tab| self.engine_tabs.left(&tab.id))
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
