use std::sync::Arc;
use std::sync::mpsc;

use ardia_state::actions::Action;
use ardia_state::ids::IdGen;
use ardia_state::persistence::session::{LoadOptions, SessionData};
use ardia_state::settings::SettingsPatch;
use ardia_state::{BrowserState, BrowserStore, Interest, Topics};
use parking_lot::Mutex;

fn store() -> Arc<BrowserStore> {
    let mut session = SessionData::fresh(LoadOptions::default());
    session.settings.cli_control = false;
    Arc::new(BrowserStore::in_memory(
        BrowserState::from_session(session, 1_795_000_000_000),
        IdGen::with_launch("commit"),
    ))
}

fn set_control(store: &BrowserStore, on: bool) {
    store
        .dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new().set("cliControl", on),
            from_sync: false,
        })
        .expect("settings");
}

#[test]
fn commit_hooks_see_each_commit_in_order_on_its_own_thread_while_delivery_is_held() {
    let store = store();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    store.on_commit(move |state| {
        log.lock()
            .push((state.settings.cli_control, std::thread::current().id()));
    });
    assert_eq!(
        seen.lock().len(),
        1,
        "a hook first sees the state it was added to"
    );
    let (holding_tx, holding) = mpsc::channel::<()>();
    let (go, go_rx) = mpsc::channel::<()>();
    let parked = Mutex::new(Some((holding_tx, go_rx)));
    let worker_id = Arc::new(Mutex::new(None));
    let held_by = worker_id.clone();
    let delivered = Arc::new(Mutex::new(Vec::new()));
    let deliveries = delivered.clone();
    let _listener = store.subscribe(Interest::Topics(Topics::ALL), move |update| {
        deliveries.lock().push(update.state.settings.cli_control);
        if *held_by.lock() != Some(std::thread::current().id()) {
            return;
        }
        if let Some((holding, go)) = parked.lock().take() {
            let _ = holding.send(());
            let _ = go.recv();
        }
    });
    let worker_store = store.clone();
    let worker = std::thread::spawn(move || {
        *worker_id.lock() = Some(std::thread::current().id());
        worker_store
            .dispatch(Action::UpdateSettings {
                patch: SettingsPatch::new().set("appearance", "dark"),
                from_sync: false,
            })
            .expect("the worker's write");
    });
    holding.recv().expect("the worker holds delivery");
    set_control(&store, true);
    set_control(&store, false);
    let main = std::thread::current().id();
    let commits: Vec<(bool, std::thread::ThreadId)> = seen.lock()[2..].to_vec();
    assert_eq!(
        commits,
        vec![(true, main), (false, main)],
        "each write is seen at its commit, on the thread that wrote it"
    );
    assert_eq!(
        delivered.lock().len(),
        1,
        "delivery of the two writes is still held"
    );
    go.send(()).expect("release the worker");
    worker.join().expect("the worker");
    assert_eq!(*delivered.lock(), vec![false, true, false]);
}

#[test]
fn a_conditional_write_commits_only_when_its_check_holds_under_the_write_lock() {
    let store = store();
    let commits = Arc::new(Mutex::new(0));
    let seen = commits.clone();
    store.on_commit(move |_| *seen.lock() += 1);
    let turn_on = || Action::UpdateSettings {
        patch: SettingsPatch::new().set("cliControl", true),
        from_sync: false,
    };
    let refused = store.dispatch_if(turn_on(), |_| false).expect("refused");
    assert!(refused.is_none());
    assert!(!store.snapshot().settings.cli_control);
    assert_eq!(*commits.lock(), 1, "a refused write never commits");
    let done = store
        .dispatch_if(turn_on(), |state| !state.settings.cli_control)
        .expect("committed");
    assert!(done.is_some_and(|outcome| !outcome.changes.is_empty()));
    assert!(store.snapshot().settings.cli_control);
    assert_eq!(*commits.lock(), 2);
}

thread_local! {
    static SCOPE: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

#[test]
fn every_update_is_delivered_under_the_stamp_of_the_dispatch_that_made_it() {
    let store = store();
    store.carry_with_each_update(
        || Some(Arc::from(SCOPE.with(std::cell::Cell::get).to_string())),
        |stamp, run| {
            let outer = SCOPE.with(std::cell::Cell::get);
            let wanted = stamp.as_deref().and_then(|s| s.parse().ok()).unwrap_or(0);
            SCOPE.with(|s| s.set(wanted));
            run();
            SCOPE.with(|s| s.set(outer));
        },
    );
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (holding_tx, holding) = mpsc::channel::<()>();
    let (go, go_rx) = mpsc::channel::<()>();
    let parked = Mutex::new(Some((holding_tx, go_rx)));
    let log = seen.clone();
    let _subscription = store.subscribe(Interest::Topics(Topics::SETTINGS), move |update| {
        if let Some((holding_tx, go_rx)) = parked.lock().take() {
            let _ = holding_tx.send(());
            let _ = go_rx.recv();
        }
        log.lock().push((
            update.state.settings.cli_control,
            SCOPE.with(std::cell::Cell::get),
        ));
    });
    let first = {
        let store = store.clone();
        std::thread::spawn(move || {
            SCOPE.with(|s| s.set(1));
            set_control(&store, true);
        })
    };
    holding.recv().expect("the first delivery is held");
    SCOPE.with(|s| s.set(2));
    set_control(&store, false);
    let _ = go.send(());
    first.join().expect("the first dispatch finished");
    assert_eq!(
        *seen.lock(),
        vec![(true, 1), (false, 2)],
        "the second update was delivered by the first thread under its stamp"
    );
}

#[test]
fn a_render_snapshot_can_read_the_last_publication_while_a_commit_hook_runs() {
    let store = store();
    let before = store.snapshot();
    let (writing, entered) = mpsc::sync_channel(0);
    let (release, resume) = mpsc::channel();
    let resume = Mutex::new(resume);
    store.on_commit(move |state| {
        if state.settings.cli_control {
            writing.send(()).unwrap();
            resume
                .lock()
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("the reader waited for commit");
        }
    });
    let writer = Arc::clone(&store);
    let worker = std::thread::spawn(move || set_control(&writer, true));
    entered.recv().unwrap();
    let during = store.snapshot();
    release.send(()).unwrap();
    worker.join().unwrap();
    assert!(Arc::ptr_eq(&before, &during));
    assert!(store.snapshot().settings.cli_control);
}
