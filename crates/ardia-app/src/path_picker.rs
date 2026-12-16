use std::path::PathBuf;

use futures::channel::oneshot;

use crate::coordinator::AppCoordinator;

pub type Picked = Result<Option<PathBuf>, String>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathRequest {
    OpenFile { extensions: Vec<String> },
    OpenFolder,
    Save { name: String },
}

impl PathRequest {
    pub fn open_file(extensions: &[&str]) -> Self {
        Self::OpenFile {
            extensions: extensions.iter().map(|ext| (*ext).to_owned()).collect(),
        }
    }

    pub fn save(name: &str) -> Self {
        Self::Save {
            name: name.to_owned(),
        }
    }

    pub fn open_options(&self) -> Option<gpui::PathPromptOptions> {
        let directories = match self {
            Self::OpenFile { .. } => false,
            Self::OpenFolder => true,
            Self::Save { .. } => return None,
        };
        Some(gpui::PathPromptOptions {
            files: !directories,
            directories,
            multiple: false,
            prompt: None,
        })
    }

    pub fn suggested_name(&self) -> Option<&str> {
        match self {
            Self::Save { name } => Some(name),
            Self::OpenFile { .. } | Self::OpenFolder => None,
        }
    }

    pub fn picker(&self) -> &'static str {
        match self {
            Self::OpenFile { .. } => "file",
            Self::OpenFolder => "folder",
            Self::Save { .. } => "save location",
        }
    }
}

pub fn save_folder() -> PathBuf {
    if cfg!(windows) {
        PathBuf::new()
    } else {
        crate::import::user_home().unwrap_or_default()
    }
}

#[derive(Default)]
pub struct PathPickers {
    next: u64,
    waiting: std::collections::HashMap<u64, oneshot::Sender<Picked>>,
}

impl PathPickers {
    pub fn ask(&mut self) -> (u64, oneshot::Receiver<Picked>) {
        let (answer, reply) = oneshot::channel();
        self.next += 1;
        self.waiting.insert(self.next, answer);
        (self.next, reply)
    }

    pub fn is_waiting(&self, id: u64) -> bool {
        self.waiting.contains_key(&id)
    }

    pub fn take(&mut self, id: u64) -> Option<oneshot::Sender<Picked>> {
        self.waiting.remove(&id)
    }

    pub fn answer(&mut self, id: u64, picked: Picked) -> bool {
        self.take(id)
            .is_some_and(|answer| answer.send(picked).is_ok())
    }
}

impl AppCoordinator {
    pub(crate) fn choose_path(&self, request: PathRequest) -> oneshot::Receiver<Picked> {
        #[cfg(target_os = "macos")]
        {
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
        #[cfg(not(target_os = "macos"))]
        {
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
    }

    pub(crate) fn pending_path_picker(&self, id: u64) -> bool {
        self.bridge.lock().path_pickers.is_waiting(id)
    }

    pub(crate) fn answer_path_picker(&self, id: u64, picked: Picked) {
        let waiting = self.bridge.lock().path_pickers.take(id);
        if !waiting.is_some_and(|answer| answer.send(picked).is_ok()) {
            log::debug!("a path picker answered after its asker stopped waiting");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::executor::block_on;

    #[test]
    fn each_request_asks_the_platform_for_one_path_of_its_kind() {
        let file = PathRequest::open_file(&["csv"]).open_options().unwrap();
        assert!(file.files && !file.directories && !file.multiple);
        let folder = PathRequest::OpenFolder.open_options().unwrap();
        assert!(!folder.files && folder.directories && !folder.multiple);
        assert!(PathRequest::save("Bookmarks.html").open_options().is_none());
        assert_eq!(
            PathRequest::save("Bookmarks.html").suggested_name(),
            Some("Bookmarks.html")
        );
        assert_eq!(PathRequest::OpenFolder.suggested_name(), None);
    }

    #[test]
    fn a_picker_answer_reaches_only_the_asker_it_belongs_to() {
        let mut pickers = PathPickers::default();
        let (first, first_reply) = pickers.ask();
        let (second, second_reply) = pickers.ask();
        assert_ne!(first, second);
        assert!(pickers.is_waiting(first) && pickers.is_waiting(second));
        assert!(pickers.answer(second, Ok(Some(PathBuf::from("b.html")))));
        assert!(!pickers.is_waiting(second));
        assert!(!pickers.answer(second, Ok(None)));
        assert!(pickers.answer(first, Ok(None)));
        assert_eq!(block_on(first_reply), Ok(Ok(None)));
        assert_eq!(
            block_on(second_reply),
            Ok(Ok(Some(PathBuf::from("b.html"))))
        );
    }

    #[test]
    fn an_asker_that_stopped_waiting_is_forgotten() {
        let mut pickers = PathPickers::default();
        let (id, reply) = pickers.ask();
        drop(reply);
        assert!(!pickers.answer(id, Ok(None)));
        assert!(!pickers.is_waiting(id));
    }

    #[cfg(not(target_os = "macos"))]
    mod off_macos {
        use super::*;
        use crate::coordinator::{CoordinatorConfig, ShellEffect};
        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::WindowId;
        use std::sync::Arc;

        fn app(background: bool) -> Arc<AppCoordinator> {
            let store = Arc::new(crate::test_fixtures::fresh_store(
                ardia_state::ids::IdGen::with_launch("pickers"),
            ));
            let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
            let config = CoordinatorConfig {
                background,
                ..CoordinatorConfig::default()
            };
            let app = AppCoordinator::new(store, engine, config);
            app.start();
            app.poll_parked();
            app.take_effects();
            app
        }

        fn asked_paths(app: &AppCoordinator) -> Vec<(u64, PathRequest)> {
            app.take_effects()
                .into_iter()
                .filter_map(|effect| match effect {
                    ShellEffect::ChoosePath { id, request } => Some((id, request)),
                    _ => None,
                })
                .collect()
        }

        #[test]
        fn a_picker_asks_the_shell_and_hands_back_what_was_chosen() {
            let app = app(false);
            let mut reply = app.choose_path(PathRequest::save("Ardia Bookmarks.html"));
            let asked = asked_paths(&app);
            assert_eq!(asked.len(), 1, "{asked:?}");
            let (id, request) = asked[0].clone();
            assert_eq!(request, PathRequest::save("Ardia Bookmarks.html"));
            assert!(app.pending_path_picker(id));
            assert_eq!(reply.try_recv(), Ok(None));
            app.answer_path_picker(id, Ok(Some(PathBuf::from("Ardia Bookmarks.html"))));
            assert!(!app.pending_path_picker(id));
            assert_eq!(
                block_on(reply),
                Ok(Ok(Some(PathBuf::from("Ardia Bookmarks.html"))))
            );
        }

        #[test]
        fn a_hidden_instance_cancels_its_pickers_instead_of_showing_them() {
            let app = app(true);
            let reply = app.choose_path(PathRequest::OpenFolder);
            assert!(asked_paths(&app).is_empty());
            assert_eq!(block_on(reply), Ok(Ok(None)));
        }

        #[test]
        fn a_confirmation_asked_by_window_id_shows_a_prompt_and_waits_for_it() {
            let app = app(false);
            let window = WindowId::new("w");
            let question = ardia_ui::Confirmation {
                title: "Delete from History?".to_owned(),
                message: "This can't be undone.".to_owned(),
                confirm: "Delete".to_owned(),
                destructive: true,
            };
            for chose in [true, false] {
                let mut reply = app.ask_in_window(&window, question.clone());
                let confirms: Vec<_> = app
                    .take_effects()
                    .into_iter()
                    .filter_map(|effect| match effect {
                        ShellEffect::Confirm(request) => Some(request),
                        _ => None,
                    })
                    .collect();
                assert_eq!(confirms.len(), 1, "{confirms:?}");
                assert_eq!(confirms[0].window, Some(window.clone()));
                assert_eq!(confirms[0].title, question.title);
                assert_eq!(confirms[0].confirm, question.confirm);
                assert_eq!(confirms[0].cancel, "Cancel");
                assert!(confirms[0].destructive);
                let shown = confirms[0].prompt();
                assert_eq!(shown.level, gpui::PromptLevel::Critical);
                assert_eq!(shown.detail, Some("This can't be undone."));
                assert_eq!(
                    shown.buttons,
                    [
                        gpui::PromptButton::ok("Delete"),
                        gpui::PromptButton::cancel("Cancel")
                    ]
                );
                assert_eq!(gpui::default_prompt_answer(shown.level, &shown.buttons), 1);
                app.poll_parked();
                assert_eq!(reply.try_recv(), Ok(None));
                app.answer_confirm(confirms[0].id, chose);
                app.poll_parked();
                assert_eq!(reply.try_recv(), Ok(Some(chose)));
            }
        }

        #[test]
        fn a_confirmation_with_no_window_to_ask_in_keeps_its_unshown_answer() {
            let app = app(false);
            let question = ardia_ui::Confirmation {
                title: "Remove?".to_owned(),
                message: String::new(),
                confirm: "Remove".to_owned(),
                destructive: false,
            };
            let window = WindowId::new("gone");
            let mut unless =
                app.ask_in_window_unless_unshown(&window, question.clone(), "Cancel", true);
            let mut seen = app.ask_in_window_seen(&window, question);
            let asked: Vec<_> = app
                .take_effects()
                .into_iter()
                .filter_map(|effect| match effect {
                    ShellEffect::Confirm(request) => Some(request),
                    _ => None,
                })
                .collect();
            for request in &asked {
                let shown = request.prompt();
                assert_eq!(shown.level, gpui::PromptLevel::Warning);
                assert_eq!(shown.detail, None);
            }
            let ids: Vec<u64> = asked.iter().map(|request| request.id).collect();
            assert_eq!(ids.len(), 2, "{ids:?}");
            for id in ids {
                app.unanswered_confirm(id);
            }
            app.poll_parked();
            assert_eq!(unless.try_recv(), Ok(Some(true)));
            assert_eq!(seen.try_recv(), Ok(Some(None)));
        }

        #[test]
        fn a_hidden_instance_answers_window_confirmations_without_a_prompt() {
            let app = app(true);
            let question = ardia_ui::Confirmation {
                title: "Remove?".to_owned(),
                message: String::new(),
                confirm: "Remove".to_owned(),
                destructive: false,
            };
            let reply =
                app.ask_in_window_unless_unshown(&WindowId::new("w"), question, "Cancel", true);
            assert!(
                !app.take_effects()
                    .iter()
                    .any(|effect| matches!(effect, ShellEffect::Confirm(_)))
            );
            assert_eq!(block_on(reply), Ok(true));
        }
    }
}
