#[cfg(target_os = "macos")]
use std::sync::Arc;
#[cfg(target_os = "macos")]
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
use ardia_engine::{BrowserEngine, MockBrowserEngine};
#[cfg(target_os = "macos")]
use ardia_state::Action;
#[cfg(target_os = "macos")]
use ardia_state::ids::IdGen;
#[cfg(target_os = "macos")]
use ardia_state::settings::SettingsPatch;
use serde_json::json;

use super::*;
#[cfg(target_os = "macos")]
use crate::coordinator::{AppCoordinator, CoordinatorConfig};

fn read_doc(doc: Value) -> ConfigSettings {
    let settings = Settings::default();
    read(doc.as_object().unwrap(), &settings, &[])
}

#[test]
fn each_setting_is_checked_with_the_old_apps_words() {
    let read = read_doc(json!({ "settings": {
        "cliControl": true,
        "nope": 1,
        "restoreSession": "yes",
        "tabLayout": "diagonal",
        "searchEngine": "altavista",
        "profileSwitcherIcons": true,
        "keepTopAppsRunning": true,
        "compactCliPill": true,
        "warnBeforeQuitting": true
    }}));
    assert_eq!(read.problems.len(), 5, "{:?}", read.problems);
    assert!(
        read.values
            .iter()
            .all(|(key, _)| key != "keepTopAppsRunning" && key != "compactCliPill"),
        "a retired setting is skipped quietly"
    );
    for expected in [
        "config.json: cliControl can't be set from a file".to_owned(),
        "config.json: nope isn't a setting".to_owned(),
        "config.json: restoreSession must be true or false".to_owned(),
        format!("config.json: tabLayout {}", described("tabLayout")),
    ] {
        assert!(
            read.problems.contains(&expected),
            "{expected} in {:?}",
            read.problems
        );
    }
    assert!(
        read.problems.iter().any(
            |p| p.starts_with("config.json: searchEngine must name an existing engine (google")
        ),
        "{:?}",
        read.problems
    );
    assert_eq!(
        read.values,
        vec![("warnBeforeQuitting".into(), json!(true))]
    );
    assert_eq!(
        read_doc(json!({ "settings": [] })).problems,
        vec!["config.json: settings must be an object".to_owned()]
    );
    assert_eq!(read_doc(json!({})), ConfigSettings::default());
}

#[test]
fn the_link_keys_stay_apart_shortcuts_parse_and_launch_actions_must_run() {
    let read = read_doc(json!({ "settings": {
        "peekModifier": "alt",
        "splitLinkModifier": "alt"
    }}));
    assert_eq!(
        read.problems,
        vec!["config.json: peekModifier and splitLinkModifier can't both be alt; Peek keeps alt and split view uses altShift".to_owned()]
    );
    assert!(
        read.values
            .contains(&("splitLinkModifier".into(), json!("altShift")))
    );
    let shortcuts = read_doc(json!({ "settings": { "shortcuts": {
        "newTab": "cmd+shift+y",
        "nothing": "cmd+k",
        "system:quit": "cmd+q",
        "closeTab": 5,
        "reload": "cmd+shift+F99",
        "findInPage": ""
    }}}));
    let mut problems = shortcuts.problems.clone();
    problems.sort();
    assert_eq!(
        problems,
        vec![
            "config.json: shortcuts.closeTab must be a string like \"cmd+shift+t\", \"⇧⌘T\" or \"\"".to_owned(),
            "config.json: shortcuts.nothing isn't a command".to_owned(),
            "config.json: shortcuts.reload \"cmd+shift+F99\" isn't a shortcut (try \"cmd+shift+t\" or \"⇧⌘T\")".to_owned(),
            "config.json: shortcuts.system:quit can't be rebound".to_owned(),
        ]
    );
    let overrides = &shortcuts.values[0].1;
    assert_eq!(overrides["newTab"], json!(["y", "shift", "command"]));
    assert_eq!(overrides["findInPage"], json!([""]));
    let launch =
        read_doc(json!({ "settings": { "launchActions": ["noSuchCommand", "togglePageEngine"] }}));
    assert_eq!(launch.problems.len(), 1, "{:?}", launch.problems);
    assert!(
        launch.problems[0].starts_with("config.json: launchActions: noSuchCommand isn't a command; togglePageEngine can't run from launchActions"),
        "{:?}",
        launch.problems
    );
    assert!(launch.values.is_empty());
}

#[test]
fn omnibox_providers_keep_their_good_entries_and_name_the_bad_ones() {
    let read = read_doc(json!({ "settings": { "omniboxProviders": [
        { "keyword": "gh", "url": "https://github.com/search?q={query}" },
        { "keyword": "gh", "url": "https://github.com/{query}" },
        { "url": "https://x.test/?q={query}" },
        { "rows": [{ "title": "A", "url": "https://a.test/" }, { "title": "" , "url": "https://b.test/" }] },
        "nope"
    ]}}));
    assert_eq!(
        read.problems,
        vec![
            "config.json: omniboxProviders[1].keyword “gh” is already used by another provider".to_owned(),
            "config.json: omniboxProviders[2].url needs a keyword: it turns what you type after the keyword into a link".to_owned(),
            "config.json: omniboxProviders[3].rows[1].title must be a string".to_owned(),
            "config.json: omniboxProviders[4] must be an object".to_owned(),
        ]
    );
    let entries = read.values[0].1.as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1]["rows"].as_array().unwrap().len(), 1);
}

#[cfg(target_os = "macos")]
fn pump(app: &AppCoordinator) {
    for _ in 0..12 {
        if app.pump().rounds == 0 && app.poll_parked() == 0 {
            break;
        }
    }
}

#[cfg(target_os = "macos")]
fn until(app: &AppCoordinator, what: &str, done: impl Fn(&AppCoordinator) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !done(app) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        pump(app);
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
#[cfg(target_os = "macos")]
fn config_settings_apply_at_start_win_when_the_file_changes_and_report_problems() {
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

#[test]
fn launch_restore_choices_are_read_from_the_file_at_launch() {
    let dir = tempfile::tempdir().unwrap();
    let read = |text: &str| {
        std::fs::write(dir.path().join("config.json"), text).unwrap();
        let options = launch_load_options(dir.path());
        (options.restore_session, options.restore_tabs_unloaded)
    };
    let none = launch_load_options(dir.path());
    assert_eq!(
        (none.restore_session, none.restore_tabs_unloaded),
        (None, None)
    );
    assert_eq!(
        read(r#"{"settings":{"restoreSession":false}}"#),
        (Some(false), None)
    );
    assert_eq!(
        read(r#"{"settings":{"restoreSession":true}}"#),
        (Some(true), None)
    );
    assert_eq!(
        read(r#"{"settings":{"restoreSession":true,"restoreTabsUnloaded":true}}"#),
        (Some(true), Some(true))
    );
    assert_eq!(
        read(r#"{"settings":{"restoreTabsUnloaded":false}}"#),
        (None, Some(false))
    );
    assert_eq!(
        read(r#"{"settings":{"restoreSession":"no","restoreTabsUnloaded":"yes"}}"#),
        (None, None)
    );
    assert_eq!(read(r#"{"settings":[]}"#), (None, None));
    assert_eq!(read("not json"), (None, None));
}
