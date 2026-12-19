use super::*;

#[test]
fn the_desktop_quit_command_waits_for_confirmation_and_can_be_retried() {
    let h = Harness::new();
    let window = h.window();
    h.patch_settings(SettingsPatch::new().set("warnBeforeQuitting", true));
    h.effects();

    for confirmed in [false, true] {
        h.app.run_app_command(window.clone(), "std:quit:");
        h.app.run_app_command(window.clone(), "std:quit:");
        let confirmations: Vec<_> = h
            .effects()
            .into_iter()
            .filter_map(|effect| match effect {
                ShellEffect::Confirm(request) => Some(request),
                _ => None,
            })
            .collect();
        let [request] = confirmations.as_slice() else {
            panic!("expected one quit confirmation, got {confirmations:?}");
        };
        assert_eq!(request.confirm, "Quit");
        assert!(!h.app.is_shutting_down());
        h.app.answer_confirm(request.id, confirmed);
        h.app.poll_parked();
        h.pump();
        assert_eq!(h.app.is_shutting_down(), confirmed);
        assert_eq!(h.effects().contains(&ShellEffect::Quit), confirmed);
    }
}

#[test]
fn an_app_icon_picked_just_before_quitting_holds_the_drain_until_it_is_on_disk() {
    use ardia_ui::UiHost;
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
    let store = Arc::new(store);
    let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
    let config = CoordinatorConfig {
        data_dir: Some(dir.path().to_owned()),
        ..CoordinatorConfig::default()
    };
    let app = AppCoordinator::new(store.clone(), engine, config);
    app.start();
    assert!(store.flush(Duration::from_secs(5)));
    let (reached, resume) = ardia_state::persistence::pause_next_rename_in(dir.path());
    app.set_app_icon("plum".into());
    reached
        .recv_timeout(Duration::from_secs(10))
        .expect("the icon save reached its rename");
    let held = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(Result::ok)
        .any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".app-icon.json.")
        });
    assert!(held, "the held write is the icon's");

    let started = Instant::now();
    let drained = ardia_app::boot::drain_profile_writers_by(
        &app,
        ardia_app::boot::QUIT_DRAIN,
        started + Duration::from_secs(2),
    );
    assert!(!drained, "the drain waits for the held icon save");
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "the drain kept to its deadline"
    );

    resume.send(()).unwrap();
    assert_eq!(
        ardia_app::app_icon_choice::saved_by(Instant::now() + Duration::from_secs(10)),
        ardia_state::settled::Settled::DONE
    );
    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("app-icon.json")).unwrap()).unwrap();
    assert_eq!(saved, serde_json::json!({ "icon": "plum" }));
}
