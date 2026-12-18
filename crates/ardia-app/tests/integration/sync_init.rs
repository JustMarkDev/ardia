use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_app::sync_engine::ui_bridge;
use ardia_app::{AppCoordinator, CoordinatorConfig};
use ardia_engine::{BrowserEngine, MockBrowserEngine};
use ardia_ui::UiHost;
use ardia_ui::sync_api::{SyncAction, SyncAnswer};
use serde_json::json;

use crate::common::{fresh_store, pump_until};

const HELD: Duration = Duration::from_millis(1500);

pub(super) fn blocked_sync_doc(dir: &Path) -> (PathBuf, std::sync::mpsc::Sender<()>) {
    blocked_doc(dir, json!({"v": 1, "enabled": false, "deviceId": "dev"}))
}

fn blocked_doc(dir: &Path, text: serde_json::Value) -> (PathBuf, std::sync::mpsc::Sender<()>) {
    let doc = dir.join("sync.json");
    let made = std::process::Command::new("mkfifo")
        .arg(&doc)
        .status()
        .expect("mkfifo runs");
    assert!(made.success());
    let (release, released) = std::sync::mpsc::channel::<()>();
    let path = doc.clone();
    std::thread::spawn(move || {
        let _ = released.recv_timeout(HELD);
        serve_every_reader(&path, text.to_string().as_bytes());
    });
    (doc, release)
}

fn serve_every_reader(fifo: &Path, text: &[u8]) {
    use std::io::Write;
    use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        let still_fifo = std::fs::symlink_metadata(fifo).is_ok_and(|m| m.file_type().is_fifo());
        if !still_fifo {
            return;
        }
        let opened = std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(fifo);
        if let Ok(mut reader_end) = opened
            && reader_end.metadata().is_ok_and(|m| m.file_type().is_fifo())
        {
            let _ = reader_end.write_all(text);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub(super) fn coordinator(dir: &Path) -> Arc<AppCoordinator> {
    let store = Arc::new(fresh_store("syncinit"));
    let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
    let app = AppCoordinator::new(
        store,
        engine,
        CoordinatorConfig {
            data_dir: Some(dir.to_path_buf()),
            scratch: true,
            ..CoordinatorConfig::default()
        },
    );
    app.start();
    app.pump();
    app
}

#[test]
fn a_cold_sync_start_never_reads_the_sync_document_on_the_pumping_thread() {
    let dir = tempfile::tempdir().unwrap();
    let (_, release) = blocked_sync_doc(dir.path());
    let started = Instant::now();
    let app = coordinator(dir.path());
    for _ in 0..5 {
        app.sync_command(ardia_ui::host::SyncCommand::Refresh);
        app.pump();
    }
    let blocked_for = started.elapsed();
    assert!(
        blocked_for < HELD / 2,
        "the pump waited {blocked_for:?} on the sync document"
    );
    assert!(ui_bridge::running(&app).is_none());
    drop(release);
    pump_until(&app, |app| ui_bridge::running(app).is_some());
    let first = ui_bridge::running(&app).unwrap();
    assert!(
        ui_bridge::shared_folders(&app).is_some(),
        "shared folders are set up with the engine"
    );
    for _ in 0..5 {
        app.sync_command(ardia_ui::host::SyncCommand::Refresh);
        app.pump();
    }
    assert!(Arc::ptr_eq(&first, &ui_bridge::running(&app).unwrap()));
    app.begin_shutdown();
}

#[test]
fn sync_actions_asked_before_sync_is_ready_wait_for_it() {
    let dir = tempfile::tempdir().unwrap();
    let (_, release) = blocked_sync_doc(dir.path());
    let app = coordinator(dir.path());
    let mut first = app.sync_action(SyncAction::SyncNow);
    let mut second = app.sync_action(SyncAction::SyncNow);
    assert!(matches!(first.try_recv(), Ok(None)));
    assert!(matches!(second.try_recv(), Ok(None)));
    drop(release);
    pump_until(&app, |app| ui_bridge::running(app).is_some());
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut answers = Vec::new();
    for reply in [&mut first, &mut second] {
        loop {
            match reply.try_recv() {
                Ok(Some(answer)) => {
                    answers.push(answer);
                    break;
                }
                Ok(None) => {
                    assert!(Instant::now() < deadline, "timed out waiting");
                    app.pump();
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => panic!("the action was dropped"),
            }
        }
    }
    assert!(
        answers.iter().all(
            |answer| !matches!(answer, SyncAnswer::Failed(why) if why.contains("isn’t available"))
        ),
        "{answers:?}"
    );
    app.begin_shutdown();
}

#[test]
fn sync_that_gets_ready_after_quit_began_is_never_started() {
    let dir = tempfile::tempdir().unwrap();
    let (_, release) = blocked_sync_doc(dir.path());
    let app = coordinator(dir.path());
    let mut waiting = app.sync_action(SyncAction::SyncNow);
    app.begin_shutdown();
    drop(release);
    let deadline = Instant::now() + Duration::from_secs(10);
    let answer = loop {
        match waiting.try_recv() {
            Ok(Some(answer)) => break answer,
            Ok(None) => {
                assert!(Instant::now() < deadline, "timed out waiting");
                app.pump();
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => panic!("the action was dropped"),
        }
    };
    assert!(matches!(answer, SyncAnswer::Failed(_)), "{answer:?}");
    assert!(ui_bridge::running(&app).is_none());
    assert!(ui_bridge::shared_folders(&app).is_none());
    let late = futures::executor::block_on(app.sync_action(SyncAction::SyncNow));
    assert!(matches!(late, Ok(SyncAnswer::Failed(_))));
}

#[test]
fn quitting_while_sync_still_gets_ready_waits_for_it_before_the_fence() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("sync.json"),
        enabled_doc(dir.path()).to_string(),
    )
    .unwrap();
    let release = held_key(dir.path(), "dev");
    let app = coordinator(dir.path());
    app.sync_command(ardia_ui::host::SyncCommand::SetType {
        data_type: "history".into(),
        on: false,
    });
    app.hold_for_quit();
    let held = ui_bridge::shutdown_by(&app, Instant::now() + Duration::from_millis(200));
    assert!(
        !held.finished,
        "a cold start still reading sync.json is unfinished work for the drain"
    );
    drop(release);
    let done = ui_bridge::shutdown_by(&app, Instant::now() + Duration::from_secs(10));
    assert!(
        done.finished,
        "once the cold start is built the drain finishes, so nothing it builds writes after the fence"
    );
    app.begin_shutdown();
}

#[test]
fn a_cold_start_that_ends_after_held_choices_are_saved_still_finishes_the_drain() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("sync.json"),
        enabled_doc(dir.path()).to_string(),
    )
    .unwrap();
    let release = held_key_for(dir.path(), "dev", Duration::from_secs(60));
    let app = coordinator(dir.path());
    app.sync_command(ardia_ui::host::SyncCommand::SetType {
        data_type: "history".into(),
        on: false,
    });
    app.hold_for_quit();
    let watched = dir.path().to_path_buf();
    let drained = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let watcher = std::thread::spawn({
        let drained = Arc::clone(&drained);
        move || {
            let saved_first = loop {
                if saved_doc(&watched)
                    .is_some_and(|saved| saved["types"]["history"] == json!(false))
                {
                    break true;
                }
                if drained.load(std::sync::atomic::Ordering::Acquire) {
                    break false;
                }
                std::thread::sleep(Duration::from_millis(5));
            };
            drop(release);
            saved_first
        }
    });
    let done = ui_bridge::shutdown_saving_choices_by(
        &app,
        Instant::now(),
        Instant::now() + Duration::from_secs(10),
    );
    drained.store(true, std::sync::atomic::Ordering::Release);
    assert!(
        watcher.join().unwrap(),
        "the held choice was saved while the cold start still waited on its key"
    );
    assert!(
        done.finished,
        "a cold start that ends inside the drain's deadline, after the held choices are saved, doesn't fail the drain"
    );
    assert_eq!(
        saved_doc(dir.path()).map(|saved| saved["types"]["history"].clone()),
        Some(json!(false)),
        "the held choice is still saved after the cold start"
    );
    app.begin_shutdown();
}

#[test]
fn a_second_drain_caller_waits_for_the_same_running_cold_start() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("sync.json"),
        enabled_doc(dir.path()).to_string(),
    )
    .unwrap();
    let release = held_key_for(dir.path(), "dev", Duration::from_secs(60));
    let app = coordinator(dir.path());
    app.sync_command(ardia_ui::host::SyncCommand::SetType {
        data_type: "history".into(),
        on: false,
    });
    app.hold_for_quit();
    let first = {
        let app = app.clone();
        std::thread::spawn(move || {
            ui_bridge::shutdown_saving_choices_by(
                &app,
                Instant::now(),
                Instant::now() + Duration::from_secs(5),
            )
        })
    };
    assert!(
        crate::common::poll_until(
            || saved_doc(dir.path()).is_some_and(|saved| saved["types"]["history"] == json!(false))
        ),
        "the first drain never saved the held choice"
    );
    assert!(!first.is_finished());
    let second = ui_bridge::shutdown_by(&app, Instant::now() + Duration::from_millis(120));
    assert!(
        !second.finished,
        "a concurrent drain caller still sees the running cold start as unfinished"
    );
    drop(release);
    assert!(first.join().unwrap().finished);
    assert!(ui_bridge::shutdown_by(&app, Instant::now() + Duration::from_secs(10)).finished);
    app.begin_shutdown();
}

#[test]
fn a_sync_choice_made_while_sync_gets_ready_reaches_the_engine() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("sync.json"),
        enabled_doc(dir.path()).to_string(),
    )
    .unwrap();
    let release = held_key(dir.path(), "dev");
    let app = coordinator(dir.path());
    assert!(ui_bridge::running(&app).is_none());
    app.sync_command(ardia_ui::host::SyncCommand::SetType {
        data_type: "history".into(),
        on: false,
    });
    drop(release);
    pump_until(&app, |app| ui_bridge::running(app).is_some());
    pump_until(&app, |app| {
        app.sync_status().data_types.get("history") == Some(&false)
    });
    app.begin_shutdown();
}

fn held_key(dir: &Path, device: &str) -> std::sync::mpsc::Sender<()> {
    held_key_for(dir, device, HELD)
}

fn held_key_for(dir: &Path, device: &str, hold: Duration) -> std::sync::mpsc::Sender<()> {
    let key = dir.join(format!("sync-key-{device}"));
    let made = std::process::Command::new("mkfifo")
        .arg(&key)
        .status()
        .expect("mkfifo runs");
    assert!(made.success());
    let (release, released) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        let _ = released.recv_timeout(hold);
        serve_every_reader(&key, &[7u8; 32]);
    });
    release
}

fn enabled_doc(dir: &Path) -> serde_json::Value {
    json!({"v": 1, "enabled": true, "folder": dir.join("not-mounted"), "deviceId": "dev",
           "profiles": {"default": {"syncId": "s1", "enabled": true}}})
}

fn saved_doc(dir: &Path) -> Option<serde_json::Value> {
    use ardia_app::sync_engine::store::{RealFs, migrate};
    use std::os::unix::fs::FileTypeExt;
    let fifo =
        std::fs::symlink_metadata(dir.join("sync.json")).is_ok_and(|m| m.file_type().is_fifo());
    if fifo {
        return None;
    }
    let doc = migrate::current_doc(&RealFs, dir).ok()??;
    Some(doc.to_value())
}

#[test]
fn an_enabled_cold_start_unlocks_and_loads_off_the_pumping_thread() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("sync.json"),
        enabled_doc(dir.path()).to_string(),
    )
    .unwrap();
    let release = held_key(dir.path(), "dev");
    let app = coordinator(dir.path());
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut longest = Duration::ZERO;
    let mut released = Some(release);
    let started = Instant::now();
    while ui_bridge::running(&app).is_none() {
        assert!(Instant::now() < deadline, "sync never got ready");
        if started.elapsed() > HELD / 3 {
            released.take();
        }
        let pumped = Instant::now();
        app.sync_command(ardia_ui::host::SyncCommand::Refresh);
        app.pump();
        longest = longest.max(pumped.elapsed());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        longest < HELD / 4,
        "the pump waited {longest:?} on the sync key"
    );
    let engine = ui_bridge::running(&app).unwrap();
    assert_ne!(
        engine.status().state,
        ardia_ui::sync_api::SyncState::Locked,
        "the key read in the background unlocks sync"
    );
    app.begin_shutdown();
}

#[test]
fn a_sync_choice_made_while_sync_gets_ready_is_saved_when_ardia_quits() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("sync.json"),
        enabled_doc(dir.path()).to_string(),
    )
    .unwrap();
    let release = held_key(dir.path(), "dev");
    let app = coordinator(dir.path());
    app.sync_command(ardia_ui::host::SyncCommand::SetType {
        data_type: "history".into(),
        on: false,
    });
    assert_eq!(
        app.sync_status().data_types.get("history"),
        Some(&false),
        "the choice shows while sync gets ready"
    );
    app.begin_shutdown();
    drop(release);
    let deadline = Instant::now() + Duration::from_secs(5);
    let saved = loop {
        if let Some(saved) = saved_doc(dir.path())
            && saved["types"]["history"] == json!(false)
        {
            break saved;
        }
        assert!(Instant::now() < deadline, "the choice was never saved");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(saved["enabled"], json!(true), "{saved}");
}

#[test]
fn turning_off_all_open_tabs_while_sync_gets_ready_marks_the_tabs_for_retirement() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("sync.json"),
        enabled_doc(dir.path()).to_string(),
    )
    .unwrap();
    let release = held_key(dir.path(), "dev");
    let app = coordinator(dir.path());
    app.sync_command(ardia_ui::host::SyncCommand::Refresh);
    pump_until(&app, |app| !app.sync_status().profiles.is_empty());
    assert!(ui_bridge::running(&app).is_none());
    app.sync_command(ardia_ui::host::SyncCommand::SetOpenTabs(false));
    drop(release);
    pump_until(&app, |app| ui_bridge::running(app).is_some());
    pump_until(&app, |_| {
        saved_doc(dir.path())
            .is_some_and(|doc| doc["profiles"]["default"]["tabsRetire"] == json!(true))
    });
    app.begin_shutdown();
}
