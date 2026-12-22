use super::*;
use crate::actions::NewTab;
use crate::persistence::session::{LoadOptions, SessionData};
use crate::windows::WindowKind;
use std::sync::mpsc;

const GIVE_UP: Duration = Duration::from_secs(30);

fn open_window(store: &BrowserStore) -> WindowId {
    store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: None,
            frame: None,
        })
        .unwrap()
        .window
        .unwrap()
}

fn new_tab(window: WindowId) -> Action {
    Action::NewTab {
        window,
        tab: NewTab::default(),
    }
}

#[test]
fn a_save_finishes_while_a_commit_holds_the_store() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
    store.hold_saves();
    open_window(&store);
    let committing = store.shared.committing.lock();
    store.release_saves();
    let saved = store.flush(GIVE_UP);
    drop(committing);
    assert!(saved, "the save thread waited for the commit to end");
}

#[test]
fn readers_answer_with_the_last_whole_commit_while_the_next_one_is_stuck() {
    let store = Arc::new(BrowserStore::in_memory(
        BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 1),
        IdGen::with_launch("readers"),
    ));
    let window = open_window(&store);
    let (revision, state) = store.current();
    let (entered, commit_entered) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    store.on_commit({
        let base = Arc::clone(&state);
        move |next| {
            if next.tabs.len() > base.tabs.len() {
                let _ = entered.send(());
                let _ = released.lock().recv();
            }
        }
    });
    let committer = Arc::clone(&store);
    let commit = std::thread::spawn(move || committer.dispatch(new_tab(window)).map(|_| ()));
    commit_entered.recv_timeout(GIVE_UP).unwrap();
    let reader = Arc::clone(&store);
    let (answer, answered) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = answer.send((reader.current(), reader.snapshot(), reader.revision()));
    });
    let read = answered.recv_timeout(GIVE_UP);
    drop(release);
    commit.join().unwrap().unwrap();
    let ((seen_revision, seen), snapshot, alone) = read.expect("a reader waited for the commit");
    assert_eq!((seen_revision, alone), (revision, revision));
    assert!(Arc::ptr_eq(&seen, &state) && Arc::ptr_eq(&snapshot, &state));
    let (after, next) = store.current();
    assert_eq!(after, revision + 1);
    assert_eq!(next.tabs.len(), state.tabs.len() + 1);
}

fn started() -> (Arc<BrowserStore>, WindowId) {
    let store = Arc::new(BrowserStore::in_memory_with_clock(
        BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 1),
        IdGen::with_launch("orders"),
        || 1,
    ));
    let window = open_window(&store);
    store.dispatch(tick(0.0)).unwrap();
    (store, window)
}

fn tick(received: f64) -> Action {
    let download = serde_json::from_value(serde_json::json!({
        "id": "live",
        "url": "https://dl.example/live.zip",
        "path": "/tmp/live.zip",
        "state": "downloading",
        "received": received,
        "total": 100.0,
    }))
    .unwrap();
    Action::UpsertDownload {
        download: Box::new(download),
    }
}

fn commits(window: WindowId) -> [Action; 3] {
    [new_tab(window.clone()), tick(1.0), new_tab(window)]
}

fn received(state: &BrowserState) -> f64 {
    state
        .downloads
        .items()
        .iter()
        .find(|download| download.id.as_str() == "live")
        .map(|download| download.received)
        .unwrap()
}

type Seen = (u64, usize, String, u64, u64);

fn seen(published: &Published) -> Seen {
    (
        published.revision,
        published.state.tabs.len(),
        received(&published.state).to_string(),
        published.pin_revision,
        published.download_progress,
    )
}

#[test]
fn in_every_order_of_commits_and_reads_a_state_comes_with_its_own_revisions() {
    let (alone, window) = started();
    let mut whole = vec![seen(&alone.shared.published.latest())];
    for action in commits(window) {
        alone.dispatch(action).unwrap();
        whole.push(seen(&alone.shared.published.latest()));
    }
    assert!(whole.windows(2).all(|pair| pair[0].0 + 1 == pair[1].0));
    assert!(whole.windows(2).any(|pair| pair[0].3 != pair[1].3));
    assert!(whole.windows(2).any(|pair| pair[0].4 != pair[1].4));
    let whole = Arc::new(whole);
    let orders = published::turns::every_order(|| {
        let (store, window) = started();
        let reader = Arc::clone(&store);
        let whole = Arc::clone(&whole);
        vec![
            Box::new(move || {
                for action in commits(window) {
                    store.dispatch(action).unwrap();
                }
            }),
            Box::new(move || {
                let (first, state) = reader.current();
                let found = whole.iter().find(|commit| commit.0 == first).unwrap();
                assert_eq!(
                    (state.tabs.len(), received(&state).to_string()),
                    (found.1, found.2.clone())
                );
                let saved = seen(&reader.shared.published.latest());
                assert!(whole.contains(&saved), "{saved:?} is a mix of two commits");
                assert!(saved.0 >= first && reader.revision() >= saved.0);
            }),
        ]
    });
    assert!(orders > 100, "only {orders} orders ran");
}
