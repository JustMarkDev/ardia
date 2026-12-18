use crate::shell::{AnyWindowHandle, App, Shell, ShellBackend, WindowId, WindowKind};

impl ShellBackend for Shell {
    fn observe_browser(
        &self,
        window: &WindowId,
        _: WindowKind,
        handle: AnyWindowHandle,
        cx: &mut App,
    ) {
        crate::host_window::backend::observe(&self.coordinator, window, handle, cx);
    }
}
