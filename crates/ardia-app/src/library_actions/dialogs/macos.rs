use ardia_state::WindowId;
use ardia_ui::Confirmation;
use futures::channel::oneshot;
use futures::future::{Either, select};

use crate::coordinator::AppCoordinator;
use crate::path_picker::{PathRequest, Picked};

impl AppCoordinator {
    pub(crate) fn choose_path(&self, request: PathRequest) -> oneshot::Receiver<Picked> {
        use ardia_engine::macos::dialogs::FilePanel;
        let panel = match &request {
            PathRequest::OpenFile { extensions } => FilePanel {
                extensions: extensions.clone(),
                ..FilePanel::default()
            },
            PathRequest::OpenFolder => FilePanel::open_folder(None, None),
            PathRequest::Save { name } => {
                let extension = std::path::Path::new(name)
                    .extension()
                    .map(|ext| ext.to_string_lossy().into_owned());
                let extensions: Vec<&str> = extension.iter().map(String::as_str).collect();
                FilePanel::save(name, &extensions)
            }
        };
        let shown = panel.show(None);
        let (answer, reply) = oneshot::channel();
        self.spawn(async move {
            let picked = shown
                .await
                .map(|paths| paths.into_iter().next())
                .map_err(|error| match error {
                    ardia_engine::EngineError::Service { message, .. } => message,
                    other => other.to_string(),
                });
            let _ = answer.send(picked);
        });
        reply
    }

    pub(crate) fn show_text_prompt(
        &self,
        window: &WindowId,
        prompt: ardia_ui::TextPrompt,
        _: &mut gpui::Window,
        _: &mut gpui::App,
    ) -> oneshot::Receiver<Option<String>> {
        let (answer, reply) = oneshot::channel();
        use ardia_engine::macos::dialogs::Alert;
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
        reply
    }

    pub(crate) fn prompt_attached(
        &self,
        window: &mut gpui::Window,
        _: &mut gpui::App,
        question: Confirmation,
    ) -> oneshot::Receiver<bool> {
        self.ask_with_parent(crate::host_window::backend::sheet_parent(window), question)
    }

    pub(crate) fn prompt_in_window(
        &self,
        window: &WindowId,
        question: Confirmation,
        cancel: &str,
        unshown: bool,
        answer: oneshot::Sender<bool>,
    ) {
        let shown = self.confirm_alert(window, &question, cancel, None);
        self.spawn_under(crate::counted::token(), async move {
            let _ = answer.send(shown.await.map_or(unshown, |choice| choice.chose(0)));
        });
    }

    pub(crate) fn prompt_in_window_seen(
        &self,
        window: &WindowId,
        question: Confirmation,
        mut answer: oneshot::Sender<Option<bool>>,
    ) {
        use ardia_engine::macos::dialogs::Alert;
        let tag = {
            let mut bridge = self.bridge.lock();
            bridge.webkit.next_confirm += 1;
            format!("withdrawable-question-{}", bridge.webkit.next_confirm)
        };
        let shown = self.confirm_alert(window, &question, "Cancel", Some(&tag));
        let request = shown.request();
        self.spawn_under(crate::counted::token(), async move {
            let given = match select(shown, answer.cancellation()).await {
                Either::Left((given, _)) => given,
                Either::Right(((), shown)) => {
                    if let Some(request) = request
                        && let Err(problem) = Alert::take_away(request)
                    {
                        log::debug!("the question had closed by itself: {problem}");
                    }
                    drop(shown.await);
                    return;
                }
            };
            let _ = answer.send(
                given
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
        withdrawable_as: Option<&str>,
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
        if let Some(tag) = withdrawable_as {
            alert = alert.dismissable_as(tag);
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

pub(crate) fn ask_extension_link() -> Option<impl Future<Output = Option<String>> + Send> {
    use ardia_engine::macos::dialogs::Alert;
    let asked = Alert::prompt(
        "Add Extension from a Link",
        "Paste a Chrome Web Store link or extension ID.",
        "",
        "chromewebstore.google.com/detail/…",
        "Add",
    )
    .show(None);
    Some(async move {
        asked
            .await
            .ok()
            .filter(|response| response.chose(0))
            .and_then(|response| response.entered_text().map(str::to_owned))
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty())
    })
}
