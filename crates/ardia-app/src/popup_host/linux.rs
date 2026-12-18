use ardia_platform::HostWindowHandle;
use ardia_state::shortcuts::Modifiers;

use super::{NativePopupHostBridge, PopupHostBridge};

impl PopupHostBridge for NativePopupHostBridge {
    fn page_surface(&self, window: &gpui::Window) -> Option<HostWindowHandle> {
        crate::host_window::backend::page_surface(window)
    }

    fn switcher_keys_held(&self, _: Modifiers) -> bool {
        true
    }
}
