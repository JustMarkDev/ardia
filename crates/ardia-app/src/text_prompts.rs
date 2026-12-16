use ardia_state::WindowId;
use futures::channel::oneshot;

use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub fn prompt_in(
        &self,
        window: &WindowId,
        prompt: ardia_ui::TextPrompt,
        shown_in: &mut gpui::Window,
        cx: &mut gpui::App,
    ) -> oneshot::Receiver<Option<String>> {
        let (answer, reply) = oneshot::channel();
        let test = std::env::var(crate::control_peer::TEST_ENV).ok();
        if let Some(file) = crate::menu_test::dialog_test_file(
            self.config.scratch,
            self.config.data_dir.as_deref(),
            test.as_deref(),
        ) {
            let _ = answer.send(crate::menu_test::prompt_answer(&prompt, &file));
            return reply;
        }
        #[cfg(target_os = "macos")]
        {
            use ardia_engine::macos::dialogs::Alert;
            let _ = (shown_in, cx);
            let alert = Alert::prompt(
                &prompt.title,
                &prompt.message,
                &prompt.value,
                &prompt.placeholder,
                &prompt.confirm,
            );
            let parent = self
                .config
                .hosts_native_windows
                .then(|| self.engine_window(window))
                .flatten()
                .and_then(|engine_window| {
                    self.engine()
                        .and_then(|engine| engine.native_window_handle(engine_window).ok())
                });
            let shown = alert.show(parent.as_ref());
            self.spawn_under(crate::counted::token(), async move {
                let typed = shown
                    .await
                    .ok()
                    .filter(|response| response.chose(0))
                    .and_then(|response| response.entered_text().map(str::to_owned));
                let _ = answer.send(typed);
            });
        }
        #[cfg(not(target_os = "macos"))]
        {
            if self.a_person_can_see_questions() {
                return ardia_ui::prompt_text(shown_in, cx, &prompt);
            }
            log::info!(
                "a hidden instance doesn't show {:?} in {window:?}",
                prompt.title
            );
            let _ = answer.send(None);
        }
        reply
    }
}
