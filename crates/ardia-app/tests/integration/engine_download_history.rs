use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ardia_app::CoordinatorConfig;
use ardia_engine::mock::MockCall;
use ardia_engine::{BrowserEngine, EngineEvent, EngineTabId, EventBus, MockBrowserEngine};
use ardia_state::BrowserStore;
use ardia_state::DataDir;
use ardia_state::actions::Action;
use ardia_state::persistence::session::LoadOptions;
use parking_lot::Mutex;
use serde_json::{Value, json};

use crate::common::Harness;

const STATES: [&str; 3] = ["finished", "cancelled", "failed"];

fn guid(n: u32) -> String {
    format!("3f2504e0-4f89-41d3-9a0c-{n:012x}")
}

fn row(n: u32) -> Value {
    json!({
        "id": guid(n), "url": format!("https://files.example/{n}.bin"), "filename": format!("{n}.bin"),
        "path": format!("/home/me/Downloads/{n}.bin"), "state": STATES[n as usize % 3],
        "received": 1024.0, "total": 1024.0, "startTime": 1_795_614_276_481.391 + f64::from(n),
    })
}

fn launch(dir: &std::path::Path, history: &Arc<Mutex<Vec<Value>>>) -> Harness {
    launch_loading(dir, history, &Arc::new(AtomicBool::new(true)))
}

fn launch_loading(
    dir: &std::path::Path,
    history: &Arc<Mutex<Vec<Value>>>,
    loaded: &Arc<AtomicBool>,
) -> Harness {
    let engine = MockBrowserEngine::with_bus(EventBus::with_capacity(32));
    engine.run_with_args(&[]).expect("the mock starts");
    let listed = history.clone();
    let ready = loaded.clone();
    engine.set_service_handler("ac_downloads_list", move |_, _| {
        let history_loaded = ready.load(Ordering::SeqCst);
        Ok(json!({ "downloads": *listed.lock(), "historyLoaded": history_loaded }))
    });
    let kept = history.clone();
    engine.set_service_handler("ac_downloads_command", move |_, args| {
        kept.lock()
            .retain(|row| args["command"] != "remove" || row["id"] != args["id"]);
        Ok(json!({}))
    });
    let store = BrowserStore::open(DataDir::new(dir), LoadOptions::default())
        .expect("the store opens")
        .0;
    let config = CoordinatorConfig {
        data_dir: Some(dir.to_path_buf()),
        ..CoordinatorConfig::default()
    };
    Harness::started(store, engine, config)
}

fn settle(h: &Harness, done: impl Fn(&Harness) -> bool, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(h) {
        h.pump();
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(2));
    }
    for _ in 0..4 {
        h.pump();
    }
}

fn lists(h: &Harness) -> usize {
    let listing = |call: &MockCall| matches!(call, MockCall::Service { name, .. } if name == "ac_downloads_list");
    h.engine.calls().iter().filter(|call| listing(call)).count()
}

fn listed(h: &Harness) -> Vec<String> {
    h.state()
        .downloads
        .items()
        .iter()
        .map(|d| d.id.to_string())
        .collect()
}

fn relist_after_lost_events(h: &Harness) {
    let before = lists(h);
    let tab = EngineTabId::from_raw(9_990).expect("an id");
    for _ in 0..160 {
        h.engine.emit(EngineEvent::Unresponsive { tab });
    }
    settle(
        h,
        |h| lists(h) > before,
        "the loss never relisted the engine",
    );
}

#[test]
fn a_saved_list_never_doubles_its_downloads_or_brings_back_removed_ones_from_the_engine() {
    let dir = tempfile::tempdir().expect("dir");
    let history = Arc::new(Mutex::new((0..6).map(row).collect::<Vec<_>>()));
    let kept: Vec<Value> = history.lock()[3..5].iter().rev().cloned().collect();
    std::fs::write(
        dir.path().join("downloads.json"),
        json!({ "version": 3, "downloads": kept }).to_string(),
    )
    .unwrap();
    let h = launch(dir.path(), &history);
    settle(
        &h,
        |h| !h.state().downloads.engine_listed().is_empty(),
        "the listing was never marked",
    );
    assert_eq!(
        listed(&h),
        [guid(4), guid(3)],
        "the saved list, once, without the rows removed before"
    );
    relist_after_lost_events(&h);
    assert_eq!(
        listed(&h),
        [guid(4), guid(3)],
        "a relist doesn't change that either"
    );
    history.lock().push(row(7));
    relist_after_lost_events(&h);
    settle(
        &h,
        |h| listed(h).len() == 3,
        "a download newer than the last listing never came",
    );
    assert_eq!(
        listed(&h),
        [guid(7), guid(4), guid(3)],
        "a download newer than the last listing comes"
    );
}

#[test]
fn removed_and_cleared_downloads_leave_the_engine_too_so_the_next_launch_matches() {
    let dir = tempfile::tempdir().expect("dir");
    let history = Arc::new(Mutex::new((0..6).map(row).collect::<Vec<_>>()));
    {
        let h = launch(dir.path(), &history);
        settle(
            &h,
            |h| listed(h).len() == 6,
            "the engine's history never reached the list",
        );
        h.app
            .dispatch_action(Action::RemoveDownload { id: guid(0) })
            .expect("removed");
        h.app
            .dispatch_action(Action::ClearDownloads { window: None })
            .expect("cleared");
        settle(
            &h,
            |_| history.lock().is_empty(),
            "the engine kept downloads the list let go of",
        );
        assert!(h.app.store().flush(Duration::from_secs(5)));
    }
    history.lock().push(row(9));
    let h = launch(dir.path(), &history);
    settle(&h, |h| !listed(h).is_empty(), "the new download never came");
    assert_eq!(
        listed(&h),
        [guid(9)],
        "only what was downloaded after the clear"
    );
}

#[test]
fn a_listing_before_the_engine_history_loads_never_hides_the_older_history() {
    let dir = tempfile::tempdir().expect("dir");
    let history = Arc::new(Mutex::new(vec![row(5)]));
    let loaded = Arc::new(AtomicBool::new(false));
    let h = launch_loading(dir.path(), &history, &loaded);
    relist_after_lost_events(&h);
    settle(
        &h,
        |h| listed(h) == [guid(5)],
        "this session's download never came",
    );
    assert!(
        h.state().downloads.engine_listed().is_empty(),
        "a listing before the history loads marks nothing"
    );
    history.lock().push(row(1));
    loaded.store(true, Ordering::SeqCst);
    relist_after_lost_events(&h);
    settle(
        &h,
        |h| listed(h).len() == 2,
        "the history older than this session's download was hidden",
    );
    assert_eq!(listed(&h), [guid(5), guid(1)]);
    assert!(!h.state().downloads.engine_listed().is_empty());
}

#[test]
fn a_download_moved_to_the_trash_leaves_the_engine_unless_its_row_changed_first() {
    let dir = tempfile::tempdir().expect("dir");
    let history = Arc::new(Mutex::new((0..3).map(row).collect::<Vec<_>>()));
    let h = launch(dir.path(), &history);
    settle(
        &h,
        |h| listed(h).len() == 3,
        "the engine's history never reached the list",
    );
    let changed = ardia_ui::UiHost::conditional_dispatch(h.app.as_ref());
    assert!(!changed(
        Action::RemoveDownload { id: guid(1) },
        Box::new(|_| false)
    ));
    for _ in 0..8 {
        h.pump();
    }
    assert_eq!(
        history.lock().len(),
        3,
        "a row that changed stays in the engine"
    );
    let trashed = ardia_ui::UiHost::conditional_dispatch(h.app.as_ref());
    assert!(trashed(
        Action::RemoveDownload { id: guid(1) },
        Box::new(|state| state.downloads.get(&guid(1)).is_some())
    ));
    settle(
        &h,
        |_| history.lock().iter().all(|row| row["id"] != guid(1)),
        "the engine kept a download moved to the Trash",
    );
    assert_eq!(listed(&h), [guid(2), guid(0)]);
}

#[test]
fn an_empty_loaded_history_still_lets_a_later_download_through_a_saved_list() {
    let dir = tempfile::tempdir().expect("dir");
    std::fs::write(
        dir.path().join("downloads.json"),
        json!({ "version": 3, "downloads": [] }).to_string(),
    )
    .unwrap();
    let history = Arc::new(Mutex::new(Vec::new()));
    let h = launch(dir.path(), &history);
    settle(
        &h,
        |h| !h.state().downloads.engine_listed().is_empty(),
        "an empty loaded history was never marked",
    );
    history.lock().push(row(7));
    relist_after_lost_events(&h);
    settle(
        &h,
        |h| listed(h) == [guid(7)],
        "a download after the empty listing was hidden as old history",
    );
}

#[test]
fn a_saved_download_moved_elsewhere_keeps_its_destination_when_the_engine_lists_it() {
    let dir = tempfile::tempdir().expect("dir");
    let mut moved = row(3);
    moved["path"] = json!("/home/me/Moved/3.bin");
    std::fs::write(
        dir.path().join("downloads.json"),
        json!({ "version": 3, "downloads": [moved] }).to_string(),
    )
    .unwrap();
    let history = Arc::new(Mutex::new(vec![row(3)]));
    let h = launch(dir.path(), &history);
    settle(
        &h,
        |h| !h.state().downloads.engine_listed().is_empty(),
        "the listing was never marked",
    );
    let shown = h
        .state()
        .downloads
        .get(&guid(3))
        .cloned()
        .expect("the saved row");
    assert_eq!(shown.path, "/home/me/Moved/3.bin");
}

#[test]
fn a_removal_the_engine_refuses_stays_removed_across_a_restart_and_is_sent_again() {
    let dir = tempfile::tempdir().expect("dir");
    let history = Arc::new(Mutex::new(vec![row(0), row(1)]));
    let loaded = Arc::new(AtomicBool::new(false));
    let refusing = Arc::new(AtomicBool::new(true));
    let refuse_removals = |h: &Harness| {
        let (kept, refused) = (history.clone(), refusing.clone());
        h.engine
            .set_service_handler("ac_downloads_command", move |_, args| {
                if refused.load(Ordering::SeqCst) {
                    return Err(ardia_engine::EngineError::failed("profile not loaded"));
                }
                kept.lock().retain(|row| row["id"] != args["id"]);
                Ok(json!({}))
            });
    };
    {
        let h = launch_loading(dir.path(), &history, &loaded);
        refuse_removals(&h);
        settle(
            &h,
            |h| listed(h).len() == 2,
            "the engine's downloads never came",
        );
        h.app
            .dispatch_action(Action::RemoveDownload { id: guid(1) })
            .expect("removed");
        for _ in 0..8 {
            h.pump();
        }
        assert_eq!(history.lock().len(), 2, "the engine refused the removal");
        assert!(h.app.store().flush(Duration::from_secs(5)));
    }
    let h = launch_loading(dir.path(), &history, &loaded);
    refuse_removals(&h);
    settle(
        &h,
        |h| lists(h) > 0 && listed(h) == [guid(0)],
        "the refused removal came back",
    );
    refusing.store(false, Ordering::SeqCst);
    loaded.store(true, Ordering::SeqCst);
    relist_after_lost_events(&h);
    settle(
        &h,
        |h| {
            history.lock().iter().all(|row| row["id"] != guid(1))
                && h.state().downloads.engine_removals().is_empty()
        },
        "the removal was never sent again once the engine could take it",
    );
    assert_eq!(listed(&h), [guid(0)]);
}

#[test]
fn a_listing_asked_for_before_a_removal_never_forgets_that_removal() {
    let dir = tempfile::tempdir().expect("dir");
    let history = Arc::new(Mutex::new(vec![row(0)]));
    let h = launch(dir.path(), &history);
    h.engine
        .set_service_handler("ac_downloads_command", |_, _| {
            Err(ardia_engine::EngineError::failed("profile not loaded"))
        });
    settle(
        &h,
        |h| listed(h) == [guid(0)] && !h.state().downloads.engine_listed().is_empty(),
        "the engine's history never reached the list",
    );
    let profile = h
        .state()
        .downloads
        .get(&guid(0))
        .and_then(|d| d.profile.clone());
    h.engine.gate().hold(|kind| {
        matches!(kind, ardia_engine::mock_gate::HeldKind::Service { name, .. } if name == "ac_downloads_list")
    });
    let tab = EngineTabId::from_raw(9_990).expect("an id");
    for _ in 0..160 {
        h.engine.emit(EngineEvent::Unresponsive { tab });
    }
    settle(
        &h,
        |h| !h.engine.gate().held().is_empty(),
        "the listing was never asked for",
    );
    let mut later = row(5);
    later["profile"] = json!(profile);
    h.app
        .dispatch_action(Action::UpsertDownload {
            download: Box::new(serde_json::from_value(later).expect("a download")),
        })
        .expect("finished");
    h.app
        .dispatch_action(Action::RemoveDownload { id: guid(5) })
        .expect("removed");
    for _ in 0..8 {
        h.pump();
    }
    assert!(h.state().downloads.engine_removals().contains_key(&guid(5)));
    h.engine.gate().stop_holding();
    h.engine.gate().release_all();
    settle(
        &h,
        |h| h.engine.gate().held().is_empty(),
        "the listing never answered",
    );
    for _ in 0..40 {
        h.pump();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        h.state().downloads.engine_removals().contains_key(&guid(5)),
        "a listing asked for before the removal can't say the engine let it go"
    );
}

fn show_downloads(h: &Harness, shown: bool) {
    let popover = shown.then_some(ardia_state::windows::Popover::Downloads);
    h.app
        .dispatch_action(Action::SetPopover {
            window: h.window(),
            popover,
        })
        .expect("the panel toggles");
    h.pump();
}

#[test]
fn opening_downloads_asks_the_engine_again_for_downloads_the_app_missed() {
    let dir = tempfile::tempdir().expect("dir");
    let history = Arc::new(Mutex::new(Vec::new()));
    let loaded = Arc::new(AtomicBool::new(false));
    let h = launch_loading(dir.path(), &history, &loaded);
    settle(&h, |h| lists(h) > 0, "never listed");
    assert!(
        listed(&h).is_empty(),
        "the launch answer came before the history loaded"
    );
    *history.lock() = (0..6).map(row).collect();
    loaded.store(true, Ordering::SeqCst);
    let asked = lists(&h);
    show_downloads(&h, true);
    settle(
        &h,
        |h| listed(h).len() == 6,
        "opening Downloads never asked again",
    );
    assert_eq!(lists(&h), asked + 1);
    h.pump();
    assert_eq!(lists(&h), asked + 1, "an open panel asks once");
    show_downloads(&h, false);
    history.lock().push(row(6));
    show_downloads(&h, true);
    settle(&h, |h| listed(h).len() == 7, "reopening never asked again");
}

#[test]
fn opening_the_downloads_page_asks_the_engine_again() {
    let dir = tempfile::tempdir().expect("dir");
    let history = Arc::new(Mutex::new(Vec::new()));
    let h = launch(dir.path(), &history);
    settle(&h, |h| lists(h) > 0, "never listed");
    *history.lock() = (0..3).map(row).collect();
    h.app
        .dispatch_action(Action::NewTab {
            window: h.window(),
            tab: ardia_state::actions::NewTab {
                url: Some("ardia://downloads".into()),
                ..ardia_state::actions::NewTab::default()
            },
        })
        .expect("the page opens");
    settle(
        &h,
        |h| listed(h).len() == 3,
        "the downloads page never asked again",
    );
    history.lock().push(row(3));
    show_downloads(&h, true);
    settle(
        &h,
        |h| listed(h).len() == 4,
        "the panel opened beside the page never asked again",
    );
}
