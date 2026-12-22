use std::sync::Arc;

use ardia_ui::plugins::disclosure::AccessToggle;
use parking_lot::Mutex;
use serde_json::json;

use super::crash_guard;
use super::fake_engine::{EngineEnv, FakeEngine, PLUGIN, WAIT, manager, plugin};
use super::manager::{Manager, ManagerConfig};
use super::safe_mode::{self, LaunchAsk, SafeModeReason};
use super::ui::{UiOp, UiSink};

#[derive(Default)]
struct Acks(Mutex<Vec<bool>>);

impl UiSink for Acks {
    fn send(&self, op: UiOp) {
        if let UiOp::SafeMode { on } = op {
            self.0.lock().push(on);
        }
    }
}

fn started(manager: &Arc<Manager>) {
    manager.discover();
    assert_eq!(
        manager.set_grant(PLUGIN, AccessToggle::Enabled, true),
        Ok(true)
    );
    manager.enable(PLUGIN).expect("it starts");
    assert!(manager.settle_extensions(WAIT));
}

#[test]
fn the_chrome_hears_each_safe_mode_change_once_and_in_order() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    let engine = FakeEngine::with_profiles(&["Default"]);
    let acks = Arc::new(Acks::default());
    let manager = Manager::new(
        ManagerConfig::isolated(data.path(), config.path(), false),
        Arc::new(EngineEnv {
            engine: Arc::clone(&engine),
        }),
        Arc::clone(&acks) as Arc<dyn UiSink>,
    );
    started(&manager);
    manager.request_safe_mode(Some(SafeModeReason::Chord));
    manager.settle_safe_mode();
    manager.request_safe_mode(None);
    manager.settle_safe_mode();
    assert!(manager.enter_safe_mode(SafeModeReason::Inspector));
    assert!(!manager.enter_safe_mode(SafeModeReason::Chord));
    assert_eq!(*acks.0.lock(), vec![true, false, true]);
    manager.shutdown();
}

const NORMAL: LaunchAsk = LaunchAsk {
    flag: false,
    shift_held: false,
};

fn launches_until_safe_mode(manager: &Arc<Manager>, data: &std::path::Path) -> Option<usize> {
    let start = 1_800_000_000_000;
    (0..4)
        .find(|at| {
            let now = start + at * 2_000;
            safe_mode::decide_with(data, NORMAL, manager.plugins_would_run(), now)
                .saved()
                .is_some()
        })
        .map(|at| at as usize)
}

#[test]
fn crashes_with_an_approved_plugin_on_trip_the_crash_guard() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    let engine = FakeEngine::with_profiles(&["Default"]);
    let first = manager(data.path(), config.path(), &engine, true);
    started(&first);
    first.shutdown();
    let next = manager(data.path(), config.path(), &engine, true);
    assert!(next.plugins_would_run());
    assert_eq!(launches_until_safe_mode(&next, data.path()), Some(2));
}

fn approved(data: &std::path::Path, config: &std::path::Path) -> Arc<Manager> {
    plugin(data, json!({}));
    let engine = FakeEngine::with_profiles(&["Default"]);
    let first = manager(data, config, &engine, true);
    started(&first);
    first.shutdown();
    manager(data, config, &engine, true)
}

fn decided_now(data: &std::path::Path) -> safe_mode::LaunchDecision {
    safe_mode::decide_with(data, NORMAL, true, ardia_shell::diagnostics::now_ms())
}

fn runs_within_the_wait(manager: &Arc<Manager>) -> bool {
    let deadline = std::time::Instant::now() + WAIT;
    while std::time::Instant::now() < deadline {
        if manager.is_running(PLUGIN) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    false
}

#[test]
fn no_plugin_starts_before_the_crash_guard_has_saved_the_launch() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let next = approved(data.path(), config.path());
    let marker = crash_guard::path(data.path());
    let decision = decided_now(data.path());
    let held = next.hold_launch_file();
    super::start_in_background(&next, decision);
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(!next.is_running(PLUGIN));
    assert!(!marker.exists());
    drop(held);
    assert!(runs_within_the_wait(&next));
    assert_eq!(crash_guard::read(&marker).launches.len(), 1);
    next.shutdown();
    assert!(!marker.exists());
}

#[test]
fn a_plugin_that_changes_right_after_launch_waits_for_the_crash_guard() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let next = approved(data.path(), config.path());
    let manifest = data.path().join("Plugins").join(PLUGIN).join("plugin.json");
    let good = std::fs::read(&manifest).unwrap();
    next.hold_until_launch_is_saved();
    let held = next.hold_launch_file();
    super::start_in_background(&next, decided_now(data.path()));
    std::fs::write(&manifest, "{").unwrap();
    next.rediscover();
    std::fs::write(&manifest, good).unwrap();
    next.rediscover();
    assert!(!next.is_running(PLUGIN));
    assert_eq!(next.enable(PLUGIN), Ok(()));
    assert!(!next.is_running(PLUGIN));
    assert!(!crash_guard::path(data.path()).exists());
    drop(held);
    assert!(runs_within_the_wait(&next));
    next.shutdown();
}

#[test]
fn a_quit_before_the_launch_is_saved_leaves_nothing_to_count() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let next = approved(data.path(), config.path());
    let decision = decided_now(data.path());
    next.shutdown();
    assert!(!next.save_launch(&decision.launch));
    assert!(!crash_guard::path(data.path()).exists());
}

#[test]
fn a_quit_gives_up_on_a_stuck_crash_guard_save_within_its_budget() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let next = approved(data.path(), config.path());
    let stuck_save = next.hold_launch_file();
    let (closed, waiting) = std::sync::mpsc::channel();
    let quitting = Arc::clone(&next);
    let closing = std::thread::spawn(move || {
        quitting.shutdown();
        let _ = closed.send(());
    });
    let quit = waiting.recv_timeout(super::manager::SHUTDOWN_BUDGET + WAIT);
    drop(stuck_save);
    closing.join().unwrap();
    assert!(quit.is_ok(), "quitting waited for the stuck save");
}

#[test]
fn plugins_still_start_when_the_crash_guard_cannot_be_saved() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let next = approved(data.path(), config.path());
    std::fs::create_dir_all(crash_guard::path(data.path())).unwrap();
    super::start_in_background(&next, decided_now(data.path()));
    assert!(runs_within_the_wait(&next));
    next.shutdown();
}

#[test]
fn a_deleted_plugin_folder_never_counts_as_plugins_on_for_the_crash_guard() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    let engine = FakeEngine::with_profiles(&["Default"]);
    let first = manager(data.path(), config.path(), &engine, true);
    started(&first);
    first.shutdown();
    std::fs::remove_dir_all(data.path().join("Plugins").join(PLUGIN)).unwrap();
    let next = manager(data.path(), config.path(), &engine, true);
    assert!(
        !next.plugins_would_run(),
        "its saved grant is all that's left"
    );
    assert_eq!(launches_until_safe_mode(&next, data.path()), None);
    let marker = crash_guard::read(&crash_guard::path(data.path()));
    assert!(marker.launches.iter().all(|launch| !launch.plugins));
}

#[test]
fn a_broken_plugin_manifest_never_counts_as_plugins_on_for_the_crash_guard() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    let engine = FakeEngine::with_profiles(&["Default"]);
    let first = manager(data.path(), config.path(), &engine, true);
    started(&first);
    first.shutdown();
    std::fs::write(
        data.path().join("Plugins").join(PLUGIN).join("plugin.json"),
        json!({ "manifest": 3, "id": PLUGIN, "name": "", "main": "main.ts" }).to_string(),
    )
    .unwrap();
    let next = manager(data.path(), config.path(), &engine, true);
    assert!(
        !next.plugins_would_run(),
        "a manifest that does not parse never runs"
    );
    assert_eq!(launches_until_safe_mode(&next, data.path()), None);
}
