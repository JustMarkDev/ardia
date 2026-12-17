use ardia_state::WindowId;
use ardia_ui::Confirmation;
use futures::channel::oneshot;

use crate::coordinator::AppCoordinator;

pub(crate) fn sheet_parent(window: &gpui::Window) -> Option<ardia_engine::NativeWindow> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return None;
    };
    let view = appkit.ns_view.as_ptr().cast::<objc2::runtime::AnyObject>();
    let ns_window: *mut objc2::runtime::AnyObject = unsafe { objc2::msg_send![view, window] };
    if ns_window.is_null() {
        return None;
    }
    unsafe { ardia_engine::macos::retain_window(ns_window.cast()) }
}

impl AppCoordinator {
    pub(super) fn prompt_attached(
        &self,
        window: &mut gpui::Window,
        _: &mut gpui::App,
        question: Confirmation,
    ) -> oneshot::Receiver<bool> {
        self.ask_with_parent(sheet_parent(window), question)
    }

    pub(super) fn prompt_in_window(
        &self,
        window: &WindowId,
        question: Confirmation,
        cancel: &str,
        unshown: bool,
        answer: oneshot::Sender<bool>,
    ) {
        let shown = self.confirm_alert(window, &question, cancel);
        self.spawn_under(crate::counted::token(), async move {
            let _ = answer.send(shown.await.map_or(unshown, |choice| choice.chose(0)));
        });
    }

    pub(super) fn prompt_in_window_seen(
        &self,
        window: &WindowId,
        question: Confirmation,
        answer: oneshot::Sender<Option<bool>>,
    ) {
        let shown = self.confirm_alert(window, &question, "Cancel");
        self.spawn_under(crate::counted::token(), async move {
            let _ = answer.send(
                shown
                    .await
                    .ok()
                    .filter(|choice| choice.shown)
                    .map(|choice| choice.chose(0)),
            );
        });
    }

    fn ask_with_parent(
        &self,
        parent: Option<ardia_engine::NativeWindow>,
        question: Confirmation,
    ) -> oneshot::Receiver<bool> {
        use ardia_engine::macos::dialogs::Alert;
        let (answer, reply) = oneshot::channel();
        let mut alert = Alert::confirm(
            &question.title,
            &question.message,
            &question.confirm,
            "Cancel",
        );
        if question.destructive {
            alert = alert.destructive();
        }
        let shown = alert.show(parent.as_ref());
        self.spawn_under(crate::counted::token(), async move {
            let _ = answer.send(shown.await.is_ok_and(|choice| choice.chose(0)));
        });
        reply
    }

    fn confirm_alert(
        &self,
        window: &WindowId,
        question: &Confirmation,
        cancel: &str,
    ) -> ardia_engine::Reply<ardia_engine::macos::dialogs::AlertResponse> {
        use ardia_engine::macos::dialogs::Alert;
        let mut alert = Alert::confirm(
            &question.title,
            &question.message,
            &question.confirm,
            cancel,
        );
        if question.destructive {
            alert = alert.destructive();
        }
        let parent = self
            .config
            .hosts_native_windows
            .then(|| self.engine_window(window))
            .flatten()
            .and_then(|engine_window| {
                self.engine()
                    .and_then(|engine| engine.native_window_handle(engine_window).ok())
            });
        alert.show(parent.as_ref())
    }
}
