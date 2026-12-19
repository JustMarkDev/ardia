#[cfg(not(windows))]
use crate::shell::{AnyWindowHandle, ShellBackend, WindowId, WindowKind};
use crate::shell::{App, Shell};

#[derive(Clone, Debug, PartialEq)]
pub enum UpdateNotice {}

impl Shell {
    pub(super) fn show_update_notice(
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
