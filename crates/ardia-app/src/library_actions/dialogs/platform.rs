use ardia_state::WindowId;
use ardia_ui::Confirmation;
use futures::channel::oneshot;
use futures::future::{Either, select};

use crate::coordinator::AppCoordinator;
use crate::path_picker::{PathRequest, Picked};

impl AppCoordinator {
    pub(crate) fn choose_path(&self, request: PathRequest) -> oneshot::Receiver<Picked> {
        if self.config.background || self.is_shutting_down() {
            log::info!(
                "a hidden or closing instance doesn't show the {} picker",
                request.picker()
            );
            let (answer, reply) = oneshot::channel();
            let _ = answer.send(Ok(None));
            return reply;
        }
        let (id, reply) = self.bridge.lock().path_pickers.ask();
        self.effect(crate::coordinator::ShellEffect::ChoosePath { id, request });
        reply
    }

    pub(crate) fn show_text_prompt(
        &self,
        window: &WindowId,
        prompt: ardia_ui::TextPrompt,
        shown_in: &mut gpui::Window,
        cx: &mut gpui::App,
    ) -> oneshot::Receiver<Option<String>> {
        let (answer, reply) = oneshot::channel();
        if self.a_person_can_see_questions() {
            return ardia_ui::prompt_text(shown_in, cx, &prompt);
        }
        log::info!(
            "a hidden instance doesn't show {:?} in {window:?}",
            prompt.title
        );
        let _ = answer.send(None);
        reply
    }

    pub(crate) fn prompt_attached(
        &self,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
        question: Confirmation,
    ) -> oneshot::Receiver<bool> {
        ardia_ui::prompt_confirmation(window, cx, &question)
    }

    pub(crate) fn prompt_in_window(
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

    pub(crate) fn prompt_in_window_seen(
        &self,
        window: &WindowId,
        question: Confirmation,
        mut answer: oneshot::Sender<Option<bool>>,
    ) {
        let Some(shown) = self.window_prompt(window, question, "Cancel") else {
            let _ = answer.send(None);
            return;
        };
        self.spawn_under(crate::counted::token(), async move {
            let given = match select(shown, answer.cancellation()).await {
                Either::Left((given, _)) => given,
                Either::Right(_) => return,
            };
            let _ = answer.send(given.ok());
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

pub(crate) fn ask_extension_link() -> Option<impl Future<Output = Option<String>> + Send> {
    None::<std::future::Ready<Option<String>>>
}
