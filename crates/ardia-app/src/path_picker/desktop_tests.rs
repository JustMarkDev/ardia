use crate::coordinator::{AppCoordinator, CoordinatorConfig, ShellEffect};
use crate::path_picker::PathRequest;
use ardia_engine::{BrowserEngine, MockBrowserEngine};
use ardia_state::WindowId;
use futures::executor::block_on;
use std::path::PathBuf;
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
    let mut unless = app.ask_in_window_unless_unshown(&window, question.clone(), "Cancel", true);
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
    let reply = app.ask_in_window_unless_unshown(&WindowId::new("w"), question, "Cancel", true);
    assert!(
        !app.take_effects()
            .iter()
            .any(|effect| matches!(effect, ShellEffect::Confirm(_)))
    );
    assert_eq!(block_on(reply), Ok(true));
}

#[test]
fn a_question_nobody_waits_for_any_more_is_withdrawn() {
    let app = app(false);
    let question = ardia_ui::Confirmation {
        title: "Remove?".to_owned(),
        message: String::new(),
        confirm: "Remove".to_owned(),
        destructive: true,
    };
    let reply = app.ask_in_window_seen(&WindowId::new("w"), question);
    let id = app
        .take_effects()
        .into_iter()
        .find_map(|effect| match effect {
            ShellEffect::Confirm(request) => Some(request.id),
            _ => None,
        })
        .expect("a question for the shell");
    app.poll_parked();
    assert!(app.confirm_wanted(id));
    drop(reply);
    app.poll_parked();
    assert!(!app.confirm_wanted(id));
    block_on(app.confirm_unwanted(id));
}
