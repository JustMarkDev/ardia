use ardia_state::WindowId;
use ardia_ui::Confirmation;
use futures::channel::oneshot;

use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(super) fn prompt_attached(
        &self,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
        question: Confirmation,
    ) -> oneshot::Receiver<bool> {
        ardia_ui::prompt_confirmation(window, cx, &question)
    }

    pub(super) fn prompt_in_window(
        &self,
        window: &WindowId,
        question: Confirmation,
        cancel: &str,
        unshown: bool,
        answer: oneshot::Sender<bool>,
    ) {
        let Some(shown) = self.window_prompt(window, question, cancel) else {
            let _ = answer.send(unshown);
            return;
        };
        self.spawn_under(crate::counted::token(), async move {
            let _ = answer.send(shown.await.unwrap_or(unshown));
        });
    }

    pub(super) fn prompt_in_window_seen(
        &self,
        window: &WindowId,
        question: Confirmation,
        answer: oneshot::Sender<Option<bool>>,
    ) {
        let Some(shown) = self.window_prompt(window, question, "Cancel") else {
            let _ = answer.send(None);
            return;
        };
        self.spawn_under(crate::counted::token(), async move {
            let _ = answer.send(shown.await.ok());
        });
    }

    fn window_prompt(
        &self,
        window: &WindowId,
        question: Confirmation,
        cancel: &str,
    ) -> Option<oneshot::Receiver<bool>> {
        if !self.a_person_can_see_questions() {
            log::info!("a hidden instance doesn't show {:?}", question.title);
            return None;
        }
        Some(self.ask_confirmation(Some(window.clone()), question, cancel))
    }
}
