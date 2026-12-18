use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_app::coordinator::{AppCoordinator, CoordinatorConfig};
use ardia_engine::{BrowserEngine, MockBrowserEngine};
use ardia_state::actions::{Action, NewTab};
use ardia_state::persistence::session::LoadOptions;
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserStore, DataDir};

#[test]
fn a_save_stuck_past_the_deadline_fails_the_drain_on_time_and_never_lands() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
    let window = store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: None,
            frame: None,
        })
        .unwrap()
        .window
        .unwrap();
    assert!(store.flush(Duration::from_secs(5)));
    let session = dir.path().join("session.json");
    let saved = std::fs::read(&session).unwrap();
    let (reached, resume) = ardia_state::persistence::pause_next_rename_in(dir.path());
    store
        .dispatch(Action::NewTab {
            window,
            tab: NewTab {
                url: Some("https://written-too-late.example/".into()),
                ..NewTab::default()
            },
        })
        .unwrap();
    let store = Arc::new(store);
    let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
    let app = AppCoordinator::new(store.clone(), engine, CoordinatorConfig::default());
    std::thread::spawn(move || store.flush(Duration::from_secs(1)));
    reached
        .recv_timeout(Duration::from_secs(5))
        .expect("the save reached its rename");
    let started = Instant::now();
    let drained = ardia_app::boot::drain_profile_writers(&app);
    let took = started.elapsed();
    assert!(!drained, "the stuck save can't finish");
    assert!(
        took < ardia_app::boot::QUIT_DRAIN.total + Duration::from_millis(500),
        "the drain kept to its deadline: {took:?}"
    );
    let closing = Instant::now() + Duration::from_secs(2);
    while !store_fenced(&app) && Instant::now() < closing {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        store_fenced(&app),
        "the drain closes the store's folder even when it misses"
    );
    resume.send(()).unwrap();
    assert!(
        app.store()
            .save_and_close_by(Instant::now() + Duration::from_secs(5))
            .finished,
        "the resumed writer never stopped"
    );
    assert_eq!(
        std::fs::read(&session).unwrap(),
        saved,
        "the stuck save landed after the drain"
    );
}

fn store_fenced(app: &AppCoordinator) -> bool {
    app.store().files_fenced()
}
