use crate::shell::Shell;
#[cfg(not(windows))]
use crate::shell::ShellBackend;
#[cfg(not(windows))]
use ardia_state::{WindowId, windows::WindowKind};
#[cfg(not(windows))]
use gpui::AnyWindowHandle;
use gpui::App;
#[derive(Clone, Debug, PartialEq)]
pub enum UpdateNotice {}

impl Shell {
    pub(crate) fn show_update_notice(
        &mut self,
        notice: UpdateNotice,
        _: crate::counted::Carried,
        _: &mut App,
    ) {
        match notice {}
    }
}

#[cfg(not(windows))]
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
