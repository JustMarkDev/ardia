use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_engine::mock::MockCall;
use ardia_engine::{EngineEvent, GlobalCommand, MockBrowserEngine};
use ardia_state::persistence::session::LoadOptions;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, BrowserStore, DataDir};

use crate::coordinator::{AppCoordinator, CoordinatorConfig};

const GIVE_UP: Duration = Duration::from_secs(30);

fn answers(mock: &MockBrowserEngine) -> usize {
    mock.calls()
        .iter()
        .filter(|call| {
            matches!(
                call,
                MockCall::Global(GlobalCommand::AnswerTerminate { quit: true, .. })
            )
        })
        .count()
}

fn open_window(app: &AppCoordinator) {
    app.dispatch_action(Action::OpenWindow {
        kind: WindowKind::Main,
        profile: None,
        url: None,
        frame: None,
    })
    .unwrap();
}

struct StuckSave {
    app: Arc<AppCoordinator>,
    mock: Arc<MockBrowserEngine>,
    resume: std::sync::mpsc::Sender<()>,
    _dir: tempfile::TempDir,
}

fn terminate_requested(attempt: Option<&str>) -> EngineEvent {
    EngineEvent::MenuCommand {
        command: "terminateRequested".into(),
        arg: attempt.map(str::to_owned),
    }
}

fn system_quit_behind_a_stuck_save(attempt: Option<&str>) -> StuckSave {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
    let store = Arc::new(store);
    let mock = Arc::new(MockBrowserEngine::started());
    let app = AppCoordinator::new(store.clone(), mock.clone(), CoordinatorConfig::default());
    app.start();
    app.pump();
    assert!(store.flush(GIVE_UP));
    let (reached, resume) = ardia_state::persistence::pause_next_admitted_rename_in(dir.path());
    open_window(&app);
    store.flush_soon();
    reached.recv_timeout(GIVE_UP).unwrap();
    mock.emit(terminate_requested(attempt));
    app.pump();
    assert!(app.is_shutting_down());
    assert_eq!(answers(&mock), 0, "the main thread waited for the save");
    StuckSave {
        app,
        mock,
        resume,
        _dir: dir,
    }
}

impl StuckSave {
    fn finish_until(&self, what: &str, done: impl Fn(&Self) -> bool) {
        self.resume.send(()).unwrap();
        let limit = Instant::now() + GIVE_UP;
        while !done(self) {
            assert!(Instant::now() < limit, "{what}");
            self.app.pump();
            std::thread::yield_now();
        }
        self.app.pump();
    }

    fn answered(&self) -> Vec<(bool, Option<String>)> {
        self.mock
            .calls()
            .iter()
            .filter_map(|call| match call {
                MockCall::Global(GlobalCommand::AnswerTerminate { quit, attempt }) => {
                    Some((*quit, attempt.clone()))
                }
                _ => None,
            })
            .collect()
    }
}

#[test]
fn a_system_quit_behind_a_stuck_save_leaves_the_main_thread_free_and_answers_once_saved() {
    let quit = system_quit_behind_a_stuck_save(None);
    let windows = quit.app.store.snapshot().windows.len();
    open_window(&quit.app);
    assert_eq!(quit.app.store.snapshot().windows.len(), windows + 1);
    assert_eq!(answers(&quit.mock), 0);
    quit.finish_until("the quit was never answered", |quit| {
        answers(&quit.mock) > 0
    });
    assert_eq!(answers(&quit.mock), 1);
}

#[test]
fn a_system_quit_stays_held_while_it_saves_and_a_second_request_waits_for_the_same_save() {
    let quit = system_quit_behind_a_stuck_save(Some("1"));
    assert!(
        quit.app.holds_system_quit(),
        "the engine ends a quit nobody holds"
    );
    let attempt = quit.app.quit_attempt.lock().unwrap().id;
    quit.app.quit_with_downloads_confirmed(attempt);
    assert!(quit.app.holds_system_quit() && quit.app.is_shutting_down());
    quit.mock.emit(terminate_requested(Some("2")));
    quit.app.pump();
    assert!(
        quit.answered().is_empty(),
        "a second request got its yes before the save was done"
    );
    assert!(quit.app.holds_system_quit());
    quit.finish_until("the quit was never answered", |quit| {
        !quit.answered().is_empty()
    });
    assert_eq!(quit.answered(), [(true, Some("2".into()))]);
    assert!(!quit.app.holds_system_quit());
}

#[test]
fn a_system_quit_cancelled_while_it_saves_leaves_the_shutdown_and_is_never_answered() {
    let quit = system_quit_behind_a_stuck_save(Some("1"));
    let attempt = quit.app.quit_attempt.lock().unwrap().id;
    quit.mock.emit(EngineEvent::QuitCancelled);
    quit.app.pump();
    assert!(!quit.app.is_shutting_down() && !quit.app.holds_system_quit());
    quit.app.answer_saved_quit(attempt);
    assert!(quit.answered().is_empty());
    assert!(!quit.app.is_shutting_down());
    quit.resume.send(()).unwrap();
}

#[test]
fn a_late_save_after_the_engine_committed_keeps_the_committed_quit() {
    let quit = system_quit_behind_a_stuck_save(Some("1"));
    let attempt = quit.app.quit_attempt.lock().unwrap().id;
    quit.app.engine_will_shut_down();
    quit.app.answer_saved_quit(attempt);
    assert!(quit.answered().is_empty());
    assert!(quit.app.is_shutting_down());
    assert_eq!(
        quit.app.quit_attempt.lock().map(|open| open.id),
        Some(attempt)
    );
    quit.resume.send(()).unwrap();
}
