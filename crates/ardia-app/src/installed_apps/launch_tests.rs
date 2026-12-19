use crate::coordinator::AppCoordinator;
use crate::installed_apps::InstalledApp;
use std::path::PathBuf;
use std::time::{Duration, Instant};
#[test]
fn a_failed_app_launch_runs_the_fallback_instead_of_losing_the_link() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let store = std::sync::Arc::new(ardia_state::BrowserStore::in_memory(
        ardia_ui::mock::fresh_state(),
        ardia_state::ids::IdGen::with_launch("installed-apps-launch"),
    ));
    let mock = std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
    mock.set_service_handler("ac_web_apps_launch", |_, _| {
        Err(ardia_engine::EngineError::failed("the app refused"))
    });
    let app = AppCoordinator::new(
        store,
        mock,
        crate::coordinator::CoordinatorConfig::default(),
    );
    app.start();
    app.pump();
    let profile = app.store().snapshot().profile_order[0].clone();
    let app_entry = InstalledApp {
        name: "YouTube".into(),
        path: PathBuf::from("/Applications/YouTube.app"),
        app_id: Some("ytapp".into()),
        profile_folder: Some("Default".into()),
    };
    let fell_back = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let marked = fell_back.clone();
    let opened = app.open_link_in_installed_app(
        "https://www.youtube.com/watch?v=1",
        &app_entry,
        &profile,
        "links_opened_in_apps",
        |_| panic!("a failed launch must not count as opened"),
        move |_| {
            marked.store(true, std::sync::atomic::Ordering::SeqCst);
        },
    );
    assert!(opened, "the launch starts");
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        app.pump();
        app.poll_parked();
        if fell_back.load(std::sync::atomic::Ordering::SeqCst) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        fell_back.load(std::sync::atomic::Ordering::SeqCst),
        "a failed launch must run the fallback"
    );
}
