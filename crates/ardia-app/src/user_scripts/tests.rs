use super::engine::still_bound;
use super::snapshot::{Opened, open_scripts, read_snapshot};

use super::*;
use ardia_engine::{BrowserEngine, EngineProfileId, MockBrowserEngine};
use ardia_state::BrowserState;
use ardia_state::persistence::session::{LoadOptions, SessionData};
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(unix)]
mod unix;

const FAST: Options = Options {
    first_retry: Duration::from_millis(10),
    max_retry: Duration::from_millis(20),
    watch_folder: false,
};

fn read_folder(data_dir: &Path) -> UserScriptsFolder {
    match open_scripts(data_dir) {
        Opened::Scripts(scripts) => read_snapshot(&scripts, extension_path_string(data_dir)),
        Opened::Refused(folder) => folder,
        Opened::Trouble(error) => panic!("{error}"),
    }
}

fn read_status(data_dir: &Path) -> Option<String> {
    std::fs::read_to_string(scripts_dir(data_dir).join(STATUS_FILE)).ok()
}

fn write_generation(data_dir: &Path, generation: i64, script_body: &str) {
    let dir = scripts_dir(data_dir);
    let ext = dir.join(EXTENSION_DIR);
    std::fs::create_dir_all(&ext).unwrap();
    let writer = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(LOCK_FILE))
        .unwrap();
    writer.lock().unwrap();
    std::fs::write(ext.join("script.js"), script_body).unwrap();
    let manifest = json!({
        "manifest_version": 3,
        "name": "Ardia Scripts",
        "version": format!("0.0.{generation}"),
        "content_scripts": [
            {
                "matches": ["https://example.com/*"],
                "js": ["script.js"],
                "run_at": "document_idle",
                "world": "ISOLATED"
            }
        ]
    });
    std::fs::write(ext.join(MANIFEST_FILE), manifest.to_string()).unwrap();
    std::fs::write(ext.join(GENERATION_FILE), format!("{generation}\n")).unwrap();
    std::fs::write(dir.join(GENERATION_FILE), format!("{generation}\n")).unwrap();
    writer.unlock().unwrap();
}

fn copy(path: &str, enabled: bool) -> Value {
    json!({
        "id": "scripts-ext-id",
        "name": "Ardia Scripts",
        "path": path,
        "enabled": enabled,
        "state": if enabled { "ENABLED" } else { "DISABLED" },
        "blockedByPolicy": false,
        "errors": []
    })
}

fn profile_loaded(
    mock: &Weak<MockBrowserEngine>,
    profile_dir: &str,
) -> Result<(), ardia_engine::EngineError> {
    if Path::new(profile_dir).is_absolute()
        && mock
            .upgrade()
            .is_some_and(|mock| mock.profile_loaded_at(profile_dir))
    {
        Ok(())
    } else {
        Err(ardia_engine::EngineError::failed("profile not loaded"))
    }
}

fn busy() -> ardia_engine::EngineError {
    ardia_engine::EngineError::failed("the profile is busy")
}

fn take_one(left: &AtomicUsize) -> bool {
    left.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
        .is_ok()
}

struct Rig {
    app: Arc<AppCoordinator>,
    engine: Arc<MockBrowserEngine>,
    installs: Arc<AtomicUsize>,
    uninstalls: Arc<AtomicUsize>,
    loaded: Arc<Mutex<Option<String>>>,
}

fn rig(data_dir: &Path, control: bool) -> Rig {
    let mut session = SessionData::fresh(LoadOptions::default());
    session.settings.cli_control = control;
    let store = Arc::new(ardia_state::BrowserStore::in_memory(
        BrowserState::from_session(session, 1_795_000_000_000),
        ardia_state::ids::IdGen::with_launch("user-scripts-test"),
    ));
    let engine = Arc::new(MockBrowserEngine::started());
    engine.set_profile_root(data_dir.join("Chromium").display().to_string());
    let loaded: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let installs = Arc::new(AtomicUsize::new(0));
    let uninstalls = Arc::new(AtomicUsize::new(0));
    {
        let loaded = Arc::clone(&loaded);
        let mock = Arc::downgrade(&engine);
        engine.set_service_handler("ac_extensions_list", move |profile_dir, _| {
            profile_loaded(&mock, profile_dir)?;
            let list: Vec<Value> = loaded.lock().iter().map(|path| copy(path, true)).collect();
            Ok(json!({ "extensions": list }))
        });
    }
    {
        let loaded = Arc::clone(&loaded);
        let installs = Arc::clone(&installs);
        let mock = Arc::downgrade(&engine);
        engine.set_service_handler("ac_extensions_install", move |profile_dir, args| {
            profile_loaded(&mock, profile_dir)?;
            *loaded.lock() = Some(args["path"].as_str().unwrap_or_default().to_owned());
            installs.fetch_add(1, Ordering::SeqCst);
            Ok(json!({ "id": "scripts-ext-id" }))
        });
    }
    {
        let loaded = Arc::clone(&loaded);
        let uninstalls = Arc::clone(&uninstalls);
        let mock = Arc::downgrade(&engine);
        engine.set_service_handler("ac_extensions_uninstall", move |profile_dir, _| {
            profile_loaded(&mock, profile_dir)?;
            *loaded.lock() = None;
            uninstalls.fetch_add(1, Ordering::SeqCst);
            Ok(json!({ "ok": true }))
        });
    }
    let shared_engine: Arc<dyn BrowserEngine> = engine.clone();
    let app = AppCoordinator::new(
        store.clone(),
        shared_engine,
        crate::CoordinatorConfig {
            data_dir: Some(data_dir.to_path_buf()),
            ..crate::CoordinatorConfig::default()
        },
    );
    let default_profile = store.snapshot().profile_order[0].clone();
    app.bridge
        .lock()
        .profiles
        .insert(default_profile, EngineProfileId::from_raw(1).unwrap());
    Rig {
        app,
        engine,
        installs,
        uninstalls,
        loaded,
    }
}

fn serve_list(rig: &Rig, failures: usize, user_disabled: bool) -> Arc<AtomicUsize> {
    let left = Arc::new(AtomicUsize::new(failures));
    let remaining = Arc::clone(&left);
    let loaded = Arc::clone(&rig.loaded);
    let mock = Arc::downgrade(&rig.engine);
    rig.engine
        .set_service_handler("ac_extensions_list", move |profile_dir, _| {
            profile_loaded(&mock, profile_dir)?;
            if take_one(&remaining) {
                return Err(busy());
            }
            let list: Vec<Value> = loaded
                .lock()
                .iter()
                .map(|path| copy(path, !user_disabled))
                .collect();
            Ok(json!({ "extensions": list }))
        });
    left
}

fn set_control(rig: &Rig, on: bool) {
    rig.app
        .dispatch_action(ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("cliControl", on),
            from_sync: false,
        })
        .unwrap();
}

fn pump_until(app: &Arc<AppCoordinator>, what: &str, condition: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        app.pump();
        if condition() {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("timed out waiting for {what}");
}

fn pump_for(app: &Arc<AppCoordinator>, span: Duration) {
    let deadline = Instant::now() + span;
    while Instant::now() < deadline {
        app.pump();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn status_generation(data_dir: &Path) -> Option<i64> {
    read_status(data_dir)
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v["generation"].as_i64())
}

fn status(data_dir: &Path) -> Value {
    serde_json::from_str(&read_status(data_dir).unwrap_or_default()).unwrap_or(Value::Null)
}

fn profile_status(rig: &Rig, data_dir: &Path) -> Value {
    status(data_dir)["profiles"][&profile_name(&rig.app)].clone()
}

fn profile_name(app: &Arc<AppCoordinator>) -> String {
    let state = app.store().snapshot();
    state.profiles[&state.profile_order[0]].name.clone()
}

fn passes(scripts: &UserScripts) -> u64 {
    scripts.shared.inner.lock().passes
}

fn settled(scripts: &UserScripts) -> bool {
    let inner = scripts.shared.inner.lock();
    !inner.dirty && !inner.in_pass && inner.retry_at.is_none()
}

#[test]
fn manifest_validation_rejects_extra_keys_and_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    write_generation(dir.path(), 1, "console.log(1);");
    assert!(matches!(
        read_folder(dir.path()).state,
        FolderState::Ready { generation: 1, .. }
    ));
    let ext = scripts_dir(dir.path()).join(EXTENSION_DIR);
    let bad = json!({
        "manifest_version": 3,
        "name": "Ardia Scripts",
        "version": "1",
        "permissions": ["tabs"],
        "content_scripts": []
    });
    std::fs::write(ext.join(MANIFEST_FILE), bad.to_string()).unwrap();
    assert!(matches!(
        read_folder(dir.path()).state,
        FolderState::Invalid { ref error, .. } if error.contains("permissions")
    ));
    #[cfg(unix)]
    {
        write_generation(dir.path(), 2, "console.log(2);");
        let secret = dir.path().join("outside.js");
        std::fs::write(&secret, "secret").unwrap();
        std::fs::remove_file(ext.join("script.js")).unwrap();
        std::os::unix::fs::symlink(&secret, ext.join("script.js")).unwrap();
        assert!(matches!(
            read_folder(dir.path()).state,
            FolderState::Invalid { ref error, .. } if error.contains("plain file, not a link")
        ));
    }
}

#[test]
fn names_with_drive_prefixes_streams_or_separators_are_refused() {
    for odd in [
        "",
        ".",
        "..",
        "a/b",
        "a\\b",
        "C:",
        "C:evil.js",
        "file.js:stream",
        "nul\0",
    ] {
        assert!(!plain_name(odd), "{odd:?}");
    }
    assert!(plain_name("script.js"));
    let dir = tempfile::tempdir().unwrap();
    write_generation(dir.path(), 1, "x");
    let ext = scripts_dir(dir.path()).join(EXTENSION_DIR);
    for odd in [
        "C:/Windows/win.ini",
        "C:script.js",
        "lib\\script.js",
        "a//b.js",
    ] {
        let manifest = json!({
            "manifest_version": 3,
            "name": "n",
            "version": "1",
            "content_scripts": [{ "matches": ["<all_urls>"], "js": [odd] }]
        });
        std::fs::write(ext.join(MANIFEST_FILE), manifest.to_string()).unwrap();
        assert!(
            matches!(
                read_folder(dir.path()).state,
                FolderState::Invalid { ref error, .. } if error.contains("plain relative path")
            ),
            "{odd:?}"
        );
    }
}

#[test]
fn duplicate_profile_names_get_distinct_suffixes_that_skip_taken_names() {
    let names =
        |list: &[&str]| display_names(&list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
    assert_eq!(
        names(&["Work", "Work (2)", "Work"]),
        ["Work", "Work (2)", "Work (3)"]
    );
    assert_eq!(
        names(&["Work", "Work", "Work (2)"]),
        ["Work", "Work (3)", "Work (2)"]
    );
    assert_eq!(names(&["A", "A", "A"]), ["A", "A (2)", "A (3)"]);
    let all = names(&["W", "W (2)", "W", "W (3)", "W"]);
    let unique: HashSet<_> = all.iter().collect();
    assert_eq!(unique.len(), all.len());
}

#[test]
fn watched_roots_skip_status_and_lock_writes_but_cover_extension_edits() {
    let dir = tempfile::tempdir().unwrap();
    let roots = watch_roots(dir.path());
    let scripts = scripts_dir(dir.path());
    let hit = |changed: &Path| {
        let changed = changed.to_string_lossy();
        roots
            .iter()
            .any(|root| crate::folder_watch::touches(&changed, root))
    };
    assert!(!hit(&scripts.join(STATUS_FILE)));
    assert!(!hit(&scripts.join(".status.json.1.2")));
    assert!(!hit(&scripts.join(LOCK_FILE)));
    assert!(hit(&scripts.join(GENERATION_FILE)));
    assert!(hit(&scripts.join(EXTENSION_DIR).join("script.js")));
    assert!(hit(&scripts.join(EXTENSION_DIR).join(MANIFEST_FILE)));
    assert!(hit(&scripts));
}

#[test]
fn generations_apply_and_the_worker_idles_with_no_timer() {
    let dir = tempfile::tempdir().unwrap();
    let rig = rig(dir.path(), true);
    let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
    write_generation(dir.path(), 1, "console.log('gen1');");
    scripts.notice();
    pump_until(&rig.app, "generation 1", || {
        status_generation(dir.path()) == Some(1)
    });
    assert_eq!(rig.installs.load(Ordering::SeqCst), 1);
    pump_until(&rig.app, "settled", || settled(&scripts));
    pump_for(&rig.app, Duration::from_millis(100));
    let before = passes(&scripts);
    pump_for(&rig.app, Duration::from_millis(400));
    assert_eq!(
        passes(&scripts),
        before,
        "an untouched folder is never re-read"
    );
    assert_eq!(scripts.shared.inner.lock().attempts, 0);

    std::fs::remove_dir_all(scripts_dir(dir.path()).join(EXTENSION_DIR)).unwrap();
    std::fs::write(scripts_dir(dir.path()).join(GENERATION_FILE), "2\n").unwrap();
    scripts.notice();
    pump_until(&rig.app, "removal", || {
        status_generation(dir.path()) == Some(2)
    });
    assert_eq!(rig.uninstalls.load(Ordering::SeqCst), 1);
    assert_eq!(
        status(dir.path())["profiles"][&profile_name(&rig.app)]["removed"],
        json!(true)
    );
    scripts.stop();
}
#[test]
fn a_malformed_generation_is_a_persistent_error_without_retries() {
    let dir = tempfile::tempdir().unwrap();
    let rig = rig(dir.path(), true);
    write_generation(dir.path(), 1, "one");
    std::fs::write(
        scripts_dir(dir.path())
            .join(EXTENSION_DIR)
            .join(GENERATION_FILE),
        "one\n",
    )
    .unwrap();
    let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
    pump_until(&rig.app, "error status", || {
        status(dir.path())["profiles"][&profile_name(&rig.app)]["error"]
            .as_str()
            .is_some_and(|e| e.contains("whole number"))
    });
    pump_until(&rig.app, "settled", || settled(&scripts));
    assert_eq!(scripts.shared.inner.lock().attempts, 0);
    let spent = passes(&scripts);
    assert!(spent <= 2, "{spent}");
    pump_for(&rig.app, Duration::from_millis(150));
    assert_eq!(passes(&scripts), spent);
    scripts.stop();
}
#[test]
fn a_generation_committed_before_the_status_write_is_published_instead_of_the_stale_one() {
    let dir = tempfile::tempdir().unwrap();
    let rig = rig(dir.path(), true);
    write_generation(dir.path(), 1, "one");
    let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
    let data = dir.path().to_path_buf();
    let fired = Arc::new(AtomicUsize::new(0));
    {
        let fired = Arc::clone(&fired);
        *scripts.shared.before_publish.lock() = Some(Arc::new(move || {
            if fired.fetch_add(1, Ordering::SeqCst) == 0 {
                write_generation(&data, 2, "two");
            }
        }));
    }
    pump_until(&rig.app, "generation 2", || {
        status_generation(dir.path()) == Some(2)
    });
    assert_eq!(rig.installs.load(Ordering::SeqCst), 2);
    scripts.stop();
}

#[test]
fn a_generation_committed_right_after_the_status_write_is_still_applied() {
    let dir = tempfile::tempdir().unwrap();
    let rig = rig(dir.path(), true);
    write_generation(dir.path(), 1, "one");
    let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
    let data = dir.path().to_path_buf();
    let weak = Arc::downgrade(&scripts.shared);
    let fired = Arc::new(AtomicUsize::new(0));
    {
        let fired = Arc::clone(&fired);
        *scripts.shared.after_publish.lock() = Some(Arc::new(move || {
            if fired.fetch_add(1, Ordering::SeqCst) == 0 {
                write_generation(&data, 2, "two");
                if let Some(shared) = weak.upgrade() {
                    shared.notice();
                }
            }
        }));
    }
    pump_until(&rig.app, "generation 2", || {
        status_generation(dir.path()) == Some(2)
    });
    assert_eq!(rig.installs.load(Ordering::SeqCst), 2);
    scripts.stop();
}

#[test]
fn in_place_script_and_manifest_edits_and_repairs_reload_the_extension() {
    let dir = tempfile::tempdir().unwrap();
    let rig = rig(dir.path(), true);
    write_generation(dir.path(), 1, "one");
    let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
    pump_until(&rig.app, "generation 1", || {
        rig.installs.load(Ordering::SeqCst) == 1
            && status_generation(dir.path()) == Some(1)
            && settled(&scripts)
    });
    let ext = scripts_dir(dir.path()).join(EXTENSION_DIR);
    std::fs::write(ext.join("script.js"), "edited in place, longer body").unwrap();
    scripts.notice();
    pump_until(&rig.app, "reload after a script edit", || {
        rig.installs.load(Ordering::SeqCst) == 2 && settled(&scripts)
    });
    std::fs::remove_file(ext.join("script.js")).unwrap();
    scripts.notice();
    pump_until(&rig.app, "missing script reported", || {
        status(dir.path())["profiles"][&profile_name(&rig.app)]["error"]
            .as_str()
            .is_some_and(|e| e.contains("missing"))
            && settled(&scripts)
    });
    assert_eq!(rig.uninstalls.load(Ordering::SeqCst), 1);
    std::fs::write(ext.join("script.js"), "restored").unwrap();
    scripts.notice();
    pump_until(&rig.app, "reload after a repair", || {
        rig.installs.load(Ordering::SeqCst) == 3
            && status(dir.path())["profiles"][&profile_name(&rig.app)]["ok"] == json!(true)
            && settled(&scripts)
    });
    scripts.stop();
}

#[test]
fn saved_status_is_checked_against_the_live_engine_and_its_profile_identity() {
    let dir = tempfile::tempdir().unwrap();
    let rig = rig(dir.path(), true);
    write_generation(dir.path(), 1, "one");
    let name = profile_name(&rig.app);
    std::fs::write(
        scripts_dir(dir.path()).join(STATUS_FILE),
        serde_json::to_string(&json!({
            "version": 1,
            "generation": 1,
            "profiles": { name: { "ok": true } }
        }))
        .unwrap(),
    )
    .unwrap();
    let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
    pump_until(&rig.app, "install despite a saved ok", || {
        rig.installs.load(Ordering::SeqCst) == 1
    });
    pump_until(&rig.app, "settled", || {
        settled(&scripts) && status_generation(dir.path()) == Some(1)
    });

    let default_profile = rig.app.store().snapshot().profile_order[0].clone();
    let rebuilt = futures::executor::block_on(rig.engine.load_profile("Rebuilt")).unwrap();
    let replaced = {
        let mut bridge = rig.app.bridge.lock();
        let replaced = bridge.profiles.engine_of(&default_profile).unwrap();
        bridge.forget_native_profile(&default_profile);
        bridge.profiles.insert(default_profile, rebuilt);
        replaced
    };
    rig.engine
        .profile_command(replaced, ardia_engine::ProfileCommand::Release)
        .unwrap();
    *rig.loaded.lock() = None;
    scripts.sync();
    pump_until(&rig.app, "install into the rebuilt engine profile", || {
        rig.installs.load(Ordering::SeqCst) == 2
    });
    scripts.stop();
}

#[test]
fn a_saved_status_that_matches_the_live_engine_is_adopted_without_reinstalling() {
    let dir = tempfile::tempdir().unwrap();
    let rig = rig(dir.path(), true);
    write_generation(dir.path(), 1, "one");
    *rig.loaded.lock() = Some(extension_path_string(dir.path()));
    let name = profile_name(&rig.app);
    std::fs::write(
        scripts_dir(dir.path()).join(STATUS_FILE),
        serde_json::to_string(&json!({
            "version": 1,
            "generation": 1,
            "profiles": { name: { "ok": true } }
        }))
        .unwrap(),
    )
    .unwrap();
    let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
    pump_until(&rig.app, "verified", || {
        settled(&scripts)
            && scripts
                .shared
                .inner
                .lock()
                .applied
                .values()
                .any(|a| a.token.is_some())
    });
    assert_eq!(rig.installs.load(Ordering::SeqCst), 0);
    scripts.stop();
}

#[test]
fn the_folder_watcher_notices_in_place_edits_without_polling() {
    let dir = tempfile::tempdir().unwrap();
    let rig = rig(dir.path(), true);
    write_generation(dir.path(), 1, "one");
    let scripts = UserScripts::start_with_options(
        &rig.app,
        dir.path().to_path_buf(),
        Options {
            watch_folder: true,
            ..FAST
        },
    );
    pump_until(&rig.app, "generation 1", || {
        rig.installs.load(Ordering::SeqCst) == 1 && status_generation(dir.path()) == Some(1)
    });
    assert!(scripts.shared.inner.lock().stream_live);
    let ext = scripts_dir(dir.path()).join(EXTENSION_DIR);
    crate::folder_watch::write_until_seen(
        |round| {
            std::fs::write(ext.join("script.js"), format!("edited {round}")).unwrap();
        },
        || {
            rig.app.pump();
            rig.installs.load(Ordering::SeqCst) >= 2
        },
        "the watcher to reload an in-place edit",
    );
    scripts.stop();
}

#[test]
fn manifest_versions_follow_chromium_rules() {
    for good in [
        "1",
        "0.1",
        "1.2.3.4",
        "65535.0.0.1",
        "10.0",
        "0",
        "0.0.0",
        "1.002.3",
        "65536",
        "4294967295.1",
        "1.00",
    ] {
        assert!(chromium_version(good), "{good}");
    }
    for bad in [
        "",
        "invalid",
        "1.2.3.4.5",
        "01",
        "00.1",
        "4294967296",
        "1..2",
        "-1",
        "+1",
        "1.+2",
        "1.2a",
        " 1",
        "1.",
    ] {
        assert!(!chromium_version(bad), "{bad}");
    }
    let float_dir = tempfile::tempdir().unwrap();
    write_generation(float_dir.path(), 1, "x");
    let float_manifest = json!({
        "manifest_version": 3.0,
        "name": "n",
        "version": "1",
        "content_scripts": []
    });
    std::fs::write(
        scripts_dir(float_dir.path())
            .join(EXTENSION_DIR)
            .join(MANIFEST_FILE),
        float_manifest.to_string(),
    )
    .unwrap();
    assert!(matches!(
        read_folder(float_dir.path()).state,
        FolderState::Invalid { ref error, .. } if error == "manifest_version must be 3"
    ));
    let dir = tempfile::tempdir().unwrap();
    write_generation(dir.path(), 1, "x");
    let ext = scripts_dir(dir.path()).join(EXTENSION_DIR);
    let manifest = json!({
        "manifest_version": 3,
        "name": "n",
        "version": "invalid",
        "content_scripts": []
    });
    std::fs::write(ext.join(MANIFEST_FILE), manifest.to_string()).unwrap();
    assert!(matches!(
        read_folder(dir.path()).state,
        FolderState::Invalid { ref error, .. } if error.starts_with("version must be")
    ));
}

#[test]
fn an_older_status_file_with_the_same_generation_is_rewritten() {
    let dir = tempfile::tempdir().unwrap();
    let rig = rig(dir.path(), true);
    write_generation(dir.path(), 1, "one");
    let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
    pump_until(&rig.app, "generation 1", || {
        status(dir.path())["profiles"][&profile_name(&rig.app)]["ok"] == json!(true)
    });
    pump_until(&rig.app, "settled", || settled(&scripts));
    let current = read_status(dir.path()).unwrap();
    let stale = r#"{"version":1,"generation":1,"profiles":{}}"#;
    std::fs::write(scripts_dir(dir.path()).join(STATUS_FILE), stale).unwrap();
    scripts.notice();
    pump_until(&rig.app, "the status rewritten", || {
        read_status(dir.path()).as_deref() == Some(current.as_str())
    });
    scripts.stop();
}

#[test]
fn stopping_leaves_watcher_teardown_to_the_worker() {
    let dir = tempfile::tempdir().unwrap();
    let rig = rig(dir.path(), true);
    let scripts = UserScripts::start_with_options(
        &rig.app,
        dir.path().to_path_buf(),
        Options {
            watch_folder: true,
            ..FAST
        },
    );
    pump_until(&rig.app, "the first live stream", || {
        scripts.shared.inner.lock().stream_live
    });
    let watcher = scripts.watcher.clone();
    scripts.stop();
    pump_until(&rig.app, "the worker to drop the watcher", || {
        watcher.upgrade().is_none()
    });
}

#[test]
fn dropping_the_controller_without_stop_ends_the_worker_even_while_control_is_off() {
    let dir = tempfile::tempdir().unwrap();
    let rig = rig(dir.path(), false);
    let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
    let shared = Arc::downgrade(&scripts.shared);
    drop(scripts);
    pump_until(&rig.app, "worker exit", || shared.upgrade().is_none());
}

#[test]
fn queued_engine_work_is_skipped_after_the_controller_stops() {
    let dir = tempfile::tempdir().unwrap();
    let rig = rig(dir.path(), true);
    write_generation(dir.path(), 1, "one");
    let baseline = rig.app.queued_jobs();
    let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
    let deadline = Instant::now() + Duration::from_secs(10);
    while scripts.shared.inner.lock().request == 0 || rig.app.queued_jobs() <= baseline {
        assert!(Instant::now() < deadline, "the engine job was never queued");
        std::thread::sleep(Duration::from_millis(2));
    }
    let shared = Arc::downgrade(&scripts.shared);
    drop(scripts);
    pump_until(&rig.app, "worker exit", || shared.upgrade().is_none());
    pump_for(&rig.app, Duration::from_millis(50));
    assert_eq!(rig.installs.load(Ordering::SeqCst), 0);
    assert_eq!(read_status(dir.path()), None);
}

#[test]
fn a_job_whose_profile_moved_to_another_folder_is_not_bound() {
    let dir = tempfile::tempdir().unwrap();
    let rig = rig(dir.path(), true);
    let state = rig.app.store().snapshot();
    let profile = state.profile_order[0].clone();
    let engine = rig.app.engine_profile(&profile).unwrap();
    let planned = crate::reconcile::canonical_profile_folder(&state, &profile);
    let bound = |now: Option<EngineProfileId>, folder: &str| {
        still_bound(&state, now, &profile, folder, engine)
    };
    assert!(bound(Some(engine), &planned));
    assert!(!bound(Some(engine), "Profile Elsewhere"));
    let rebuilt = futures::executor::block_on(rig.engine.load_profile("Rebuilt")).unwrap();
    assert!(!bound(Some(rebuilt), &planned));
    assert!(!bound(None, &planned));
}

#[test]
fn a_profile_rebound_between_plan_and_dispatch_is_replanned_not_credited() {
    let dir = tempfile::tempdir().unwrap();
    let rig = rig(dir.path(), true);
    write_generation(dir.path(), 1, "one");
    let baseline = rig.app.queued_jobs();
    let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
    let deadline = Instant::now() + Duration::from_secs(10);
    while scripts.shared.inner.lock().request == 0 || rig.app.queued_jobs() <= baseline {
        assert!(Instant::now() < deadline, "the engine job was never queued");
        std::thread::sleep(Duration::from_millis(2));
    }
    let default_profile = rig.app.store().snapshot().profile_order[0].clone();
    let rebuilt = futures::executor::block_on(rig.engine.load_profile("Rebuilt")).unwrap();
    let replaced = {
        let mut bridge = rig.app.bridge.lock();
        let replaced = bridge.profiles.engine_of(&default_profile).unwrap();
        bridge.forget_native_profile(&default_profile);
        bridge.profiles.insert(default_profile, rebuilt);
        replaced
    };
    rig.engine
        .profile_command(replaced, ardia_engine::ProfileCommand::Release)
        .unwrap();
    pump_until(&rig.app, "install into the rebound profile", || {
        settled(&scripts) && profile_status(&rig, dir.path())["ok"] == json!(true)
    });
    assert_eq!(rig.installs.load(Ordering::SeqCst), 1);
    let credited: Vec<Option<EngineProfileId>> = scripts
        .shared
        .inner
        .lock()
        .applied
        .values()
        .map(|applied| applied.engine)
        .collect();
    assert_eq!(credited, [Some(rebuilt)]);
    scripts.stop();
}

#[test]
fn a_profile_rebound_between_list_and_install_is_replanned_not_credited() {
    let dir = tempfile::tempdir().unwrap();
    let rig = rig(dir.path(), true);
    write_generation(dir.path(), 1, "one");
    let default_profile = rig.app.store().snapshot().profile_order[0].clone();
    let rebuilt = futures::executor::block_on(rig.engine.load_profile("Rebuilt")).unwrap();
    let rebind_once = Arc::new(AtomicUsize::new(1));
    {
        let mock = Arc::downgrade(&rig.engine);
        let app = Arc::downgrade(&rig.app);
        let loaded = Arc::clone(&rig.loaded);
        let rebind_once = Arc::clone(&rebind_once);
        let profile = default_profile;
        rig.engine
            .set_service_handler("ac_extensions_list", move |profile_dir, _| {
                profile_loaded(&mock, profile_dir)?;
                if take_one(&rebind_once)
                    && let (Some(app), Some(mock)) = (app.upgrade(), mock.upgrade())
                {
                    let replaced = {
                        let mut bridge = app.bridge.lock();
                        let replaced = bridge.profiles.engine_of(&profile).unwrap();
                        bridge.forget_native_profile(&profile);
                        bridge.profiles.insert(profile.clone(), rebuilt);
                        replaced
                    };
                    mock.profile_command(replaced, ardia_engine::ProfileCommand::Release)
                        .unwrap();
                }
                let list: Vec<Value> = loaded.lock().iter().map(|path| copy(path, true)).collect();
                Ok(json!({ "extensions": list }))
            });
    }
    let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
    pump_until(&rig.app, "install into the rebound profile", || {
        settled(&scripts) && profile_status(&rig, dir.path())["ok"] == json!(true)
    });
    assert_eq!(rebind_once.load(Ordering::SeqCst), 0);
    assert_eq!(rig.installs.load(Ordering::SeqCst), 1);
    let install_requests: Vec<String> = rig
        .engine
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            ardia_engine::mock::MockCall::Service {
                name, profile_dir, ..
            } if name == "ac_extensions_install" => Some(profile_dir),
            _ => None,
        })
        .collect();
    assert_eq!(
        install_requests,
        [rig.engine.profile_info(rebuilt).unwrap().path]
    );
    let credited: Vec<Option<EngineProfileId>> = scripts
        .shared
        .inner
        .lock()
        .applied
        .values()
        .map(|applied| applied.engine)
        .collect();
    assert_eq!(credited, [Some(rebuilt)]);
    scripts.stop();
}

#[test]
fn a_moved_result_keeps_its_owed_disable_for_the_old_folder() {
    let dir = tempfile::tempdir().unwrap();
    let rig = rig(dir.path(), true);
    let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
    let targets = scripts_targets(&rig.app, &rig.app.store().snapshot());
    let folder = targets.keys().next().unwrap().clone();
    let default_profile = rig.app.store().snapshot().profile_order[0].clone();
    let rebuilt = futures::executor::block_on(rig.engine.load_profile("Rebuilt")).unwrap();
    {
        let mut bridge = rig.app.bridge.lock();
        bridge.forget_native_profile(&default_profile);
        bridge.profiles.insert(default_profile, rebuilt);
    }
    let app = Arc::downgrade(&rig.app);
    let settled_only = vec![(folder.clone(), Finished::settled(ScriptsOutcome::Disabled))];
    assert!(
        scripts
            .shared
            .still_bound_results(&app, &targets, settled_only)
            .is_empty()
    );
    assert!(!scripts.shared.inner.lock().owed.contains(&folder));
    let owing = vec![(
        folder.clone(),
        Finished::engine_failed(PROFILE_MOVED_MESSAGE).owing_disable(true),
    )];
    assert!(
        scripts
            .shared
            .still_bound_results(&app, &targets, owing)
            .is_empty()
    );
    assert!(scripts.shared.inner.lock().owed.contains(&folder));
    scripts.stop();
}

#[test]
fn an_unfinished_install_is_reported_without_loading_and_finishing_it_applies() {
    let dir = tempfile::tempdir().unwrap();
    let rig = rig(dir.path(), true);
    write_generation(dir.path(), 1, "one");
    std::fs::write(scripts_dir(dir.path()).join(GENERATION_FILE), "2\n").unwrap();
    let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
    pump_until(&rig.app, "unfinished install reported", || {
        status_generation(dir.path()) == Some(2)
            && profile_status(&rig, dir.path())["error"]
                .as_str()
                .is_some_and(|e| e.contains("didn't finish"))
    });
    pump_until(&rig.app, "settled", || settled(&scripts));
    assert_eq!(rig.installs.load(Ordering::SeqCst), 0);
    write_generation(dir.path(), 2, "two");
    scripts.notice();
    pump_until(&rig.app, "the finished install applied", || {
        profile_status(&rig, dir.path())["ok"] == json!(true)
    });
    assert_eq!(rig.installs.load(Ordering::SeqCst), 1);
    scripts.stop();
}

#[test]
fn a_transient_engine_failure_is_retried_without_another_folder_change() {
    let dir = tempfile::tempdir().unwrap();
    let rig = rig(dir.path(), true);
    write_generation(dir.path(), 1, "one");
    serve_list(&rig, 1, false);
    let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
    pump_until(&rig.app, "the retried install", || {
        profile_status(&rig, dir.path())["ok"] == json!(true)
    });
    assert_eq!(rig.installs.load(Ordering::SeqCst), 1);
    pump_until(&rig.app, "settled", || settled(&scripts));
    assert_eq!(scripts.shared.inner.lock().attempts, 0);
    scripts.stop();
}

#[derive(Clone, Copy)]
struct Faults {
    loads: bool,
    refused_disables: usize,
    failing_lists_after_install: usize,
}

struct DisabledEngine {
    installs: Arc<AtomicUsize>,
    disables: Arc<AtomicUsize>,
    enabled: Arc<Mutex<bool>>,
}

fn disabled_engine(rig: &Rig, path: String, faults: Faults) -> DisabledEngine {
    let engine = DisabledEngine {
        installs: Arc::new(AtomicUsize::new(0)),
        disables: Arc::new(AtomicUsize::new(0)),
        enabled: Arc::new(Mutex::new(false)),
    };
    {
        let enabled = Arc::clone(&engine.enabled);
        let installs = Arc::clone(&engine.installs);
        let failures = AtomicUsize::new(faults.failing_lists_after_install);
        let mock = Arc::downgrade(&rig.engine);
        rig.engine
            .set_service_handler("ac_extensions_list", move |profile_dir, _| {
                profile_loaded(&mock, profile_dir)?;
                if installs.load(Ordering::SeqCst) > 0 && take_one(&failures) {
                    return Err(busy());
                }
                Ok(json!({ "extensions": [copy(&path, *enabled.lock())] }))
            });
    }
    {
        let enabled = Arc::clone(&engine.enabled);
        let installs = Arc::clone(&engine.installs);
        let mock = Arc::downgrade(&rig.engine);
        rig.engine
            .set_service_handler("ac_extensions_install", move |profile_dir, _| {
                profile_loaded(&mock, profile_dir)?;
                installs.fetch_add(1, Ordering::SeqCst);
                if !faults.loads {
                    return Err(ardia_engine::EngineError::failed(
                        "Invalid value for 'content_scripts[0].matches[0]'.",
                    ));
                }
                *enabled.lock() = true;
                Ok(json!({ "id": "scripts-ext-id" }))
            });
    }
    {
        let enabled = Arc::clone(&engine.enabled);
        let disables = Arc::clone(&engine.disables);
        let refusals = AtomicUsize::new(faults.refused_disables);
        let mock = Arc::downgrade(&rig.engine);
        rig.engine
            .set_service_handler("ac_extensions_set_enabled", move |profile_dir, args| {
                profile_loaded(&mock, profile_dir)?;
                if args["enabled"] != json!(false) {
                    return Ok(json!({}));
                }
                if take_one(&refusals) {
                    return Err(busy());
                }
                disables.fetch_add(1, Ordering::SeqCst);
                *enabled.lock() = false;
                Ok(json!({}))
            });
    }
    engine
}

#[test]
fn a_copy_the_user_disabled_stays_disabled_when_the_engine_fails_around_the_disable() {
    let clean = Faults {
        loads: true,
        refused_disables: 0,
        failing_lists_after_install: 0,
    };
    for (case, faults, installs, disables, expected) in [
        ("clean", clean, 1, 1, "disabled"),
        (
            "disable refused once",
            Faults {
                refused_disables: 1,
                ..clean
            },
            2,
            1,
            "disabled",
        ),
        (
            "list after the disable fails once",
            Faults {
                failing_lists_after_install: 1,
                ..clean
            },
            2,
            2,
            "disabled",
        ),
        (
            "the new copy fails to load",
            Faults {
                loads: false,
                ..clean
            },
            1,
            0,
            "error",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), true);
        write_generation(dir.path(), 1, "one");
        let engine = disabled_engine(&rig, extension_path_string(dir.path()), faults);
        let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
        pump_until(&rig.app, case, || {
            !profile_status(&rig, dir.path())[expected].is_null() && settled(&scripts)
        });
        if expected == "error" {
            assert!(
                profile_status(&rig, dir.path())["error"]
                    .as_str()
                    .is_some_and(|e| e.contains("matches")),
                "{case}"
            );
        }
        assert_eq!(engine.installs.load(Ordering::SeqCst), installs, "{case}");
        assert_eq!(engine.disables.load(Ordering::SeqCst), disables, "{case}");
        assert!(!*engine.enabled.lock(), "{case}: the copy ends disabled");
        scripts.stop();
    }
}

#[test]
fn a_disable_owed_when_control_turns_off_mid_install_is_finished_when_it_returns() {
    let dir = tempfile::tempdir().unwrap();
    let rig = rig(dir.path(), false);
    write_generation(dir.path(), 1, "one");
    let engine = disabled_engine(
        &rig,
        extension_path_string(dir.path()),
        Faults {
            loads: true,
            refused_disables: 1,
            failing_lists_after_install: 0,
        },
    );
    let halt: Arc<Mutex<Option<Weak<Shared>>>> = Arc::new(Mutex::new(None));
    {
        let halt = Arc::clone(&halt);
        let installs = Arc::clone(&engine.installs);
        let enabled = Arc::clone(&engine.enabled);
        let mock = Arc::downgrade(&rig.engine);
        rig.engine
            .set_service_handler("ac_extensions_install", move |profile_dir, _| {
                profile_loaded(&mock, profile_dir)?;
                if installs.fetch_add(1, Ordering::SeqCst) == 0
                    && let Some(shared) = halt.lock().as_ref().and_then(Weak::upgrade)
                {
                    shared.inner.lock().watching = false;
                }
                *enabled.lock() = true;
                Ok(json!({ "id": "scripts-ext-id" }))
            });
    }
    let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
    *halt.lock() = Some(Arc::downgrade(&scripts.shared));
    set_control(&rig, true);
    scripts.sync();
    pump_until(&rig.app, "the install that halts the pass", || {
        let inner = scripts.shared.inner.lock();
        engine.installs.load(Ordering::SeqCst) == 1 && !inner.in_pass && !inner.armed
    });
    assert!(
        *engine.enabled.lock(),
        "the refused disable left the copy on"
    );
    assert_eq!(read_status(dir.path()), None);
    scripts.sync();
    pump_until(&rig.app, "the owed disable finished", || {
        profile_status(&rig, dir.path())["disabled"] == json!(true)
    });
    assert!(!*engine.enabled.lock());
    assert!(scripts.shared.inner.lock().owed.is_empty());
    scripts.stop();
}

#[test]
fn a_copy_the_user_disabled_is_reported_without_reinstalling_after_a_wake_or_control_toggle() {
    for (trigger, list_failures) in [("wake", 0), ("wake", 1), ("control", 0)] {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), true);
        write_generation(dir.path(), 1, "one");
        let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
        pump_until(&rig.app, "generation 1", || {
            profile_status(&rig, dir.path())["ok"] == json!(true) && settled(&scripts)
        });
        serve_list(&rig, list_failures, true);
        if trigger == "wake" {
            scripts.wake();
        } else {
            set_control(&rig, false);
            scripts.sync();
            set_control(&rig, true);
            scripts.sync();
        }
        pump_until(&rig.app, "the disabled copy reported", || {
            profile_status(&rig, dir.path())["disabled"] == json!(true)
        });
        assert_eq!(
            rig.installs.load(Ordering::SeqCst),
            1,
            "{trigger} with {list_failures} failed lists"
        );
        scripts.stop();
    }
}

fn worker_state(scripts: &UserScripts) -> String {
    let shared = &scripts.shared;
    let inner = shared.inner.lock();
    let now = shared.now();
    let retry_in = inner.retry_at.map(|at| at.saturating_duration_since(now));
    format!(
        "watching {} armed {} stream_live {} rearm {} dirty {} in_pass {} verify_live {} \
         attempts {} retry_in {retry_in:?} passes {} request {} reply {:?} scripted_starts {}",
        inner.watching,
        inner.armed,
        inner.stream_live,
        inner.rearm,
        inner.dirty,
        inner.in_pass,
        inner.verify_live,
        inner.attempts,
        inner.passes,
        inner.request,
        inner.reply.as_ref().map(|(id, _)| *id),
        shared.scripted_starts.lock().len(),
    )
}

fn pump_scripts_until(
    rig: &Rig,
    scripts: &UserScripts,
    what: &str,
    follow_retries: bool,
    condition: impl Fn() -> bool,
) {
    let shared = &scripts.shared;
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        rig.app.pump();
        if condition() {
            return;
        }
        if follow_retries {
            let wait = {
                let inner = shared.inner.lock();
                inner
                    .retry_at
                    .map(|at| at.saturating_duration_since(shared.now()))
            };
            if let Some(wait) = wait {
                shared.advance_clock(wait);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("timed out waiting for {what}: {}", worker_state(scripts));
}

fn step_scripted_starts(rig: &Rig, scripts: &UserScripts) {
    let shared = &scripts.shared;
    loop {
        let parked_ahead_of_the_clock = std::cell::Cell::new(None);
        pump_scripts_until(
            rig,
            scripts,
            "a refused start to wait on its retry",
            false,
            || {
                let inner = shared.inner.lock();
                if shared.scripted_starts.lock().is_empty() {
                    return true;
                }
                let parked = !inner.armed && inner.retry_at.is_some();
                if parked {
                    parked_ahead_of_the_clock.set(Some(
                        !inner.stream_live && inner.retry_at > Some(shared.now()),
                    ));
                }
                parked
            },
        );
        let left = shared.scripted_starts.lock().len();
        if left == 0 {
            return;
        }
        assert_eq!(parked_ahead_of_the_clock.get(), Some(true));
        shared.advance_clock(shared.options.max_retry);
        pump_scripts_until(
            rig,
            scripts,
            "the retry to start the stream again",
            false,
            || shared.scripted_starts.lock().len() < left,
        );
    }
}

#[test]
fn a_watcher_that_fails_to_start_is_retried_then_reconciles_without_it() {
    let refused_for_good: Vec<bool> = std::iter::repeat_n(false, RETRIES as usize + 1).collect();
    for (starts, live, spent) in [
        (vec![false, false, true], true, false),
        (refused_for_good, false, false),
        (vec![false, false, true], true, true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), false);
        write_generation(dir.path(), 1, "one");
        let scripts = UserScripts::start_with_options(
            &rig.app,
            dir.path().to_path_buf(),
            Options {
                watch_folder: true,
                ..FAST
            },
        );
        scripts.shared.advance_clock(Duration::ZERO);
        scripts.shared.scripted_starts.lock().push_back(true);
        set_control(&rig, true);
        scripts.sync();
        pump_scripts_until(&rig, &scripts, "the first live pass", true, || {
            scripts.shared.inner.lock().stream_live && status_generation(dir.path()) == Some(1)
        });
        pump_scripts_until(&rig, &scripts, "settled", true, || settled(&scripts));
        assert!(scripts.shared.scripted_starts.lock().is_empty());
        {
            let mut inner = scripts.shared.inner.lock();
            if spent {
                inner.attempts = RETRIES;
            } else {
                inner.stream_live = false;
            }
        }
        *scripts.shared.scripted_starts.lock() = starts.into();
        scripts
            .shared
            .refused_publishes
            .store(1, std::sync::atomic::Ordering::Release);
        scripts.wake();
        step_scripted_starts(&rig, &scripts);
        pump_scripts_until(&rig, &scripts, "armed again", true, || {
            let armed = {
                let inner = scripts.shared.inner.lock();
                inner.armed && inner.stream_live == live
            };
            armed && settled(&scripts)
        });
        assert_eq!(
            scripts
                .shared
                .refused_publishes
                .load(std::sync::atomic::Ordering::Acquire),
            0
        );
        assert_eq!(scripts.shared.inner.lock().attempts, 0);
        write_generation(dir.path(), 2, "two");
        scripts.notice();
        pump_scripts_until(&rig, &scripts, "generation 2", true, || {
            status_generation(dir.path()) == Some(2)
        });
        scripts.stop();
    }
}

#[test]
fn retries_back_off_on_the_injected_clock_up_to_one_bound() {
    let shared = Shared::new(PathBuf::new(), FAST);
    shared.inner.lock().watching = true;
    shared.advance_clock(Duration::ZERO);
    let start = shared.now();
    let mut waits = Vec::new();
    for _ in 0..RETRIES {
        assert!(shared.arm_retry());
        waits.push(shared.inner.lock().retry_at.unwrap() - start);
    }
    let mut expected = vec![FAST.max_retry; RETRIES as usize];
    expected[0] = FAST.first_retry;
    assert_eq!(waits, expected);
    assert!(!shared.arm_retry());
    assert_eq!(shared.inner.lock().retry_at, None);

    shared.clear_retry();
    assert!(shared.arm_retry());
    shared.advance_clock(FAST.first_retry);
    assert!(matches!(shared.next_step(), Step::Watch(true)));
    assert_eq!(shared.inner.lock().retry_at, None);
}

#[test]
fn turning_control_off_mid_install_publishes_no_partial_status() {
    let dir = tempfile::tempdir().unwrap();
    let rig = rig(dir.path(), true);
    write_generation(dir.path(), 1, "one");
    {
        let app = Arc::downgrade(&rig.app);
        let installs = Arc::clone(&rig.installs);
        let mock = Arc::downgrade(&rig.engine);
        rig.engine
            .set_service_handler("ac_extensions_install", move |profile_dir, _| {
                profile_loaded(&mock, profile_dir)?;
                installs.fetch_add(1, Ordering::SeqCst);
                if let Some(app) = app.upgrade() {
                    app.dispatch_action(ardia_state::Action::UpdateSettings {
                        patch: ardia_state::settings::SettingsPatch::new().set("cliControl", false),
                        from_sync: false,
                    })
                    .unwrap();
                }
                Ok(json!({ "id": "scripts-ext-id" }))
            });
    }
    let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
    pump_until(&rig.app, "the install that turns control off", || {
        rig.installs.load(Ordering::SeqCst) == 1 && settled(&scripts)
    });
    pump_for(&rig.app, Duration::from_millis(100));
    assert_eq!(read_status(dir.path()), None);
    scripts.stop();
}
