use crate::shell::Shell;
#[cfg(not(windows))]
use crate::shell::ShellBackend;
use crate::shell::{DownloadsQuestion, ShellMode};
#[cfg(not(windows))]
use ardia_state::{WindowId, windows::WindowKind};
#[cfg(not(windows))]
use gpui::AnyWindowHandle;
use gpui::App;
use gpui::Window;
use std::sync::Arc;
impl ShellBackend for Shell {
    fn install_controls(cx: &mut App, _: ShellMode) {
        ardia_ui::alert::install_prompt_builder(cx);
    }

    fn observe_browser(
        &self,
        window: &WindowId,
        _: WindowKind,
        handle: AnyWindowHandle,
        cx: &mut App,
    ) {
        crate::host_window::backend::observe(&self.coordinator, window, handle, cx);
    }

    fn show_downloads(
        question: &DownloadsQuestion,
        window: &mut Window,
        cx: &mut App,
    ) -> futures::channel::oneshot::Receiver<usize> {
        ardia_ui::host::confirmation_prompt(
            false,
            &question.detail,
            &question.leave,
            &question.keep,
        )
        .show(window, cx, &question.title)
    }
}

pub use crate::linux_update_kind::UpdateNotice;

impl Shell {
    pub(crate) fn show_update_notice(
        &mut self,
        notice: UpdateNotice,
        carried: crate::counted::Carried,
        cx: &mut App,
    ) {
        let state = self.coordinator.store().snapshot();
        let shown_in = self
            .coordinator
            .focused_window()
            .map(|window| window.as_str().to_owned())
            .unwrap_or_default();
        let palette = move |appearance| ardia_ui::look::Look::new(&state, &shown_in, appearance).p;
        let coordinator = Arc::downgrade(&self.coordinator);
        crate::linux_update_kind::present_notice(cx, notice, carried, palette, move |url| {
            coordinator
                .upgrade()
                .ok_or_else(|| "Ardia is quitting".to_owned())?
                .open_in_tab_of(None, url)
        });
    }
}
