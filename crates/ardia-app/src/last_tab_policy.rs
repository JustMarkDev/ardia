use ardia_state::actions::Action;

use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(crate) fn load_last_tab_policy(&self) {
        let Some(engine) = self.engine() else {
            return;
        };
        let policy = engine.call_service("ac_tabs_last_tab_policy", "", "{}");
        let weak = self.weak();
        self.spawn(async move {
            let Ok(policy) = policy.await else {
                return;
            };
            let Some(coordinator) = weak.upgrade() else {
                return;
            };
            if let Some(closes) = policy.get("closesWindow").and_then(|v| v.as_bool()) {
                let _ =
                    coordinator.dispatch_quietly(Action::SetLastTabKeepsWindow { keeps: !closes });
            }
        });
    }
}
