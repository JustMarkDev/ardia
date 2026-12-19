use ardia_platform::HostWindowHandle;
use ardia_state::WindowId;

use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(crate) fn registered_app_window(&self, window: &WindowId) -> Option<HostWindowHandle> {
        self.bridge.lock().app_windows.get(window).copied()
    }
}
