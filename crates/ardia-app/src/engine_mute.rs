use ardia_engine::EngineTabId;
use ardia_state::TabId;

use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(crate) fn note_engine_mute(&self, engine_tab: EngineTabId, engine_muted: bool) {
        let drifted = {
            let mut bridge = self.bridge.lock();
            let Some(tab) = bridge.tabs.by_right(&engine_tab).cloned() else {
                return;
            };
            bridge
                .tab_runtime
                .get_mut(&tab)
                .and_then(|runtime| runtime.engine.applied.as_mut())
                .is_some_and(|applied| applied.muted.reported(engine_muted))
        };
        if drifted {
            self.mark_dirty();
        }
    }

    pub(crate) fn send_mute_again(&self, tab: &TabId) {
        let mut bridge = self.bridge.lock();
        if bridge.tabs.by_left(tab).is_some() {
            bridge.runtime_mut(tab).applied_mut().muted.forget();
        }
        bridge.webkit.applied_muted.remove(tab);
    }
}
