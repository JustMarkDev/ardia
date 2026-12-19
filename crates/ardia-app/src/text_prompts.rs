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
        let test = std::env::var(crate::control_peer::TEST_ENV).ok();
        if let Some(file) = crate::menu_test::dialog_test_file(
            self.config.scratch,
            self.config.data_dir.as_deref(),
            test.as_deref(),
        ) {
            let (answer, reply) = oneshot::channel();
            let _ = answer.send(crate::menu_test::prompt_answer(&prompt, &file));
            return reply;
        }
        self.show_text_prompt(window, prompt, shown_in, cx)
    }
}
