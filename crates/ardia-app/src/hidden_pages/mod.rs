use crate::coordinator::AppCoordinator;

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
pub mod mac;
#[cfg(not(target_os = "macos"))]
mod stub;

impl AppCoordinator {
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
