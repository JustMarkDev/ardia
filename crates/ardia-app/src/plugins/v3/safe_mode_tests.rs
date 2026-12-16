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
            safe_mode::decide_with(data, NORMAL, manager.plugins_would_run(), now).is_some()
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
