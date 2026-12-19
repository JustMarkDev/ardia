use serde_json::{Value, json};

#[test]
fn config_settings_apply_at_start_win_when_the_file_changes_and_report_problems() {
    use crate::coordinator::{AppCoordinator, CoordinatorConfig};
    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_state::Action;
    use ardia_state::ids::IdGen;
    use ardia_state::settings::SettingsPatch;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn pump(app: &AppCoordinator) {
        for _ in 0..12 {
            if app.pump().rounds == 0 && app.poll_parked() == 0 {
                break;
            }
        }
    }

    fn until(app: &AppCoordinator, what: &str, done: impl Fn(&AppCoordinator) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !done(app) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            pump(app);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    let _scope = crate::control_scope::ControlScope::isolated();
    let dir = tempfile::tempdir().unwrap();
    let data = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::create_dir_all(data.join("config")).unwrap();
    let write =
        |doc: Value| std::fs::write(data.join("config/config.json"), doc.to_string()).unwrap();
    write(json!({ "settings": { "warnBeforeQuitting": true, "nope": 1 } }));
    let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
        "config-settings",
    )));
    let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
    let app = AppCoordinator::new(
        store,
        engine,
        CoordinatorConfig {
            data_dir: Some(data.clone()),
            scratch: true,
            ..CoordinatorConfig::default()
        },
    );
    app.set_waker(|| {});
    app.start();
    assert!(!app.store().snapshot().settings.warn_before_quitting);
    let theme = crate::config_theme::wired(&app, data.join("config"));
    theme.reconcile();
    until(&app, "the file's setting", |a| {
        a.store().snapshot().settings.warn_before_quitting
    });
    assert!(
        theme
            .problems()
            .contains(&"config.json: nope isn't a setting".to_owned()),
        "{:?}",
        theme.problems()
    );
    theme.watch();
    std::thread::sleep(Duration::from_millis(300));
    app.dispatch_action(Action::UpdateSettings {
        patch: SettingsPatch::new().set("warnBeforeQuitting", false),
        from_sync: false,
    })
    .unwrap();
    pump(&app);
    std::fs::write(data.join("config/hooks.json"), "{}").unwrap();
    theme.reconcile();
    pump(&app);
    std::thread::sleep(Duration::from_millis(500));
    pump(&app);
    assert!(
        !app.store().snapshot().settings.warn_before_quitting,
        "your own change holds until the file changes"
    );
    write(json!({ "settings": { "warnBeforeQuitting": true, "tabLayout": "top" } }));
    theme.reconcile();
    until(&app, "the edited file to apply", |a| {
        let s = a.store().snapshot();
        s.settings.warn_before_quitting && s.settings.get("tabLayout") == Some(json!("top"))
    });
    assert!(theme.problems().is_empty(), "{:?}", theme.problems());
    app.dispatch_action(Action::UpdateSettings {
        patch: SettingsPatch::new().set("warnBeforeQuitting", false),
        from_sync: false,
    })
    .unwrap();
    pump(&app);
    write(json!({ "settings": { "warnBeforeQuitting": true } }));
    theme.reconcile();
    write(json!({ "settings": { "warnBeforeQuitting": false } }));
    theme.reconcile();
    pump(&app);
    assert!(
        !app.store().snapshot().settings.warn_before_quitting,
        "the file's newest settings win over an older apply still waiting to run"
    );
    theme.stop();
}
