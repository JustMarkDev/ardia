use super::{ChangeSender, StoreChange, StoreLink, scoped_changes_after};
use ardia_state::persistence::session::{LoadOptions, SessionData};
use ardia_state::windows::WindowKind;
use ardia_state::{
    Action, BrowserState, BrowserStore, ChangeSet, IdGen, Interest, TabId, Topics, Update, WindowId,
};
use futures::{FutureExt as _, Stream, StreamExt as _};
use gpui::{Context, Entity, IntoElement, Render, Styled as _, TestAppContext, Window, div};
use std::sync::Arc;

fn store() -> BrowserStore {
    BrowserStore::in_memory_with_clock(
        BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 0),
        IdGen::with_launch("store-link"),
        || 1,
    )
}

fn take(stream: &mut (impl Stream<Item = StoreChange> + Unpin)) -> StoreChange {
    stream
        .next()
        .now_or_never()
        .expect("queued wake")
        .expect("open stream")
}

fn update(state: &BrowserState, revision: u64, changes: ChangeSet) -> Update {
    Update {
        revision,
        changes: Arc::new(changes),
        state: Arc::new(state.clone()),
        stamp: None,
    }
}

#[test]
fn a_stalled_receiver_retains_only_the_latest_snapshot_and_one_wake() {
    let store = store();
    let (subscription, mut changes) =
        scoped_changes_after(&store, Interest::Topics(Topics::ALL), None);
    for _ in 0..256 {
        let old = Arc::downgrade(&store.snapshot());
        store.replace((*store.snapshot()).clone());
        assert_eq!(old.strong_count(), 0);
    }
    let batch = take(&mut changes);
    assert_eq!(batch.revision, 256);
    assert_eq!(batch.topics, Topics::ALL);
    assert!(!batch.progress_only);
    assert!(Arc::ptr_eq(&batch.state, &store.snapshot()));
    assert!(changes.next().now_or_never().is_none());
    store.replace((*store.snapshot()).clone());
    drop(subscription);
    assert_eq!(take(&mut changes).revision, 257);
    assert!(matches!(changes.next().now_or_never(), Some(None)));
}

#[test]
fn a_late_initial_snapshot_and_out_of_order_updates_preserve_first_seen_ids() {
    let state = BrowserState::default();
    let (sender, mut changes) = ChangeSender::channel();
    let latest = update(
        &state,
        4,
        ChangeSet {
            topics: Topics::LIVE,
            tabs: vec!["b".into(), "a".into()],
            windows: vec!["two".into()],
            progress_only: true,
            ..Default::default()
        },
    );
    sender.send(&latest);
    sender.send(&update(
        &state,
        3,
        ChangeSet {
            topics: Topics::ALL,
            ..Default::default()
        },
    ));
    sender.send(&update(
        &state,
        2,
        ChangeSet {
            topics: Topics::TABS,
            tabs: vec!["a".into(), "c".into(), "b".into()],
            windows: vec!["one".into(), "two".into()],
            progress_only: true,
            ..Default::default()
        },
    ));
    let batch = take(&mut changes);
    assert_eq!(batch.revision, 4);
    assert!(Arc::ptr_eq(&batch.state, &latest.state));
    assert_eq!(batch.topics, Topics::ALL);
    assert!(!batch.progress_only);
    assert_eq!(batch.tabs, ["b", "a", "c"]);
    assert_eq!(batch.windows, ["two", "one"]);
    assert!(changes.next().now_or_never().is_none());
}

#[test]
fn large_overlapping_changes_preserve_order_and_the_last_equal_revision() {
    let state = BrowserState::default();
    let (sender, mut changes) = ChangeSender::channel();
    let range = |start, end| {
        update(
            &state,
            7,
            ChangeSet {
                topics: Topics::WINDOWS,
                tabs: (start..end)
                    .map(|i| TabId::from(format!("tab-{i}")))
                    .collect(),
                windows: (start..end)
                    .map(|i| WindowId::from(format!("window-{i}")))
                    .collect(),
                ..Default::default()
            },
        )
    };
    sender.send(&range(0, 8));
    sender.send(&range(4, 100));
    let last = range(0, 128);
    sender.send(&last);
    let batch = take(&mut changes);
    assert!(Arc::ptr_eq(&batch.state, &last.state));
    assert_eq!(batch.tabs, last.changes.tabs);
    assert_eq!(batch.windows, last.changes.windows);
    assert!(changes.next().now_or_never().is_none());
}

#[test]
fn concurrent_updates_share_one_wake_and_keep_the_highest_revision() {
    let state = BrowserState::default();
    let (sender, mut changes) = ChangeSender::channel();
    let start = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        for revision in 1..=8 {
            let update = update(
                &state,
                revision,
                ChangeSet {
                    topics: if revision == 1 {
                        Topics::LIVE
                    } else {
                        Topics::TABS
                    },
                    tabs: vec![TabId::from(format!("tab-{revision}")), "shared".into()],
                    progress_only: true,
                    ..Default::default()
                },
            );
            let (sender, start) = (&sender, &start);
            scope.spawn(move || {
                start.wait();
                sender.send(&update);
            });
        }
    });
    let batch = take(&mut changes);
    assert_eq!(batch.revision, 8);
    assert_eq!(batch.topics, Topics::LIVE | Topics::TABS);
    assert!(batch.progress_only && batch.only_tab_details());
    assert_eq!(batch.tabs.len(), 9);
    assert!(batch.tabs.contains(&TabId::from("shared")));
    for revision in 1..=8 {
        assert!(batch.tabs.contains(&TabId::from(format!("tab-{revision}"))));
    }
    assert!(changes.next().now_or_never().is_none());
}

#[test]
fn reentrant_dispatch_starts_a_new_batch_and_unmatched_commits_do_not_replace_it() {
    let store = store();
    let window = store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: None,
            frame: None,
        })
        .unwrap()
        .window
        .unwrap();
    let (subscription, changes) =
        scoped_changes_after(&store, Interest::Window(window.clone()), None);
    let mut changes = changes.inspect(|batch| {
        if batch.revision == 1 {
            store
                .dispatch(Action::ToggleSidebar {
                    window: window.clone(),
                })
                .unwrap();
        }
    });
    let first = take(&mut changes);
    assert_eq!(first.revision, 1);
    assert_eq!(first.topics, Topics::ALL);
    let matched = store.snapshot();
    assert_eq!(store.revision(), 2);
    store.replace((*matched).clone());
    let next = take(&mut changes);
    assert_eq!(next.revision, 2);
    assert!(Arc::ptr_eq(&next.state, &matched));
    assert_eq!(store.revision(), 3);
    drop(subscription);
    assert!(matches!(changes.next().now_or_never(), Some(None)));
}

#[test]
fn dropping_the_receiver_releases_pending_and_future_snapshots() {
    let state = BrowserState::default();
    let (sender, changes) = ChangeSender::channel();
    let update = update(&state, 1, ChangeSet::default());
    sender.send(&update);
    assert_eq!(Arc::strong_count(&update.state), 2);
    drop(changes);
    assert_eq!(Arc::strong_count(&update.state), 1);
    sender.send(&update);
    assert_eq!(Arc::strong_count(&update.state), 1);
}

#[test]
fn a_view_that_already_applied_the_current_revision_gets_no_synthetic_full_push() {
    let store = store();
    let (applied, _) = store.current();
    let (_subscription, mut changes) =
        scoped_changes_after(&store, Interest::Topics(Topics::ALL), Some(applied));
    assert!(
        changes.next().now_or_never().is_none(),
        "an up-to-date view is not told to redraw everything"
    );
    store.replace((*store.snapshot()).clone());
    let next = take(&mut changes);
    assert_eq!(next.revision, applied + 1);
    assert!(Arc::ptr_eq(&next.state, &store.snapshot()));
}

#[test]
fn a_view_built_from_an_older_revision_still_gets_the_full_push() {
    let store = store();
    let (applied, _) = store.current();
    store.replace((*store.snapshot()).clone());
    let (_subscription, mut changes) =
        scoped_changes_after(&store, Interest::Topics(Topics::ALL), Some(applied));
    let caught_up = take(&mut changes);
    assert_eq!(caught_up.revision, applied + 1);
    assert_eq!(caught_up.topics, Topics::ALL);
    assert!(changes.next().now_or_never().is_none());
    let (_legacy, mut legacy) = scoped_changes_after(&store, Interest::Topics(Topics::ALL), None);
    assert_eq!(take(&mut legacy).topics, Topics::ALL);
}

struct Listening {
    heard: Vec<u64>,
    _link: StoreLink,
}

impl Render for Listening {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

struct Beside(Entity<Listening>);

impl Render for Beside {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().w(gpui::px(self.0.read(cx).heard.len() as f32))
    }
}

#[gpui::test]
fn a_window_keeps_hearing_changes_after_another_window_that_drew_its_view_closes(
    cx: &mut TestAppContext,
) {
    let store = store();
    let listening = cx.add_window(|window, cx| Listening {
        heard: Vec::new(),
        _link: StoreLink::scoped(
            &store,
            Interest::Topics(Topics::ALL),
            window,
            cx,
            |view: &mut Listening, change, _, _| view.heard.push(change.revision),
        ),
    });
    cx.run_until_parked();
    let view = listening.root(cx).expect("the window is open");
    let beside = cx.add_window(|_, _| Beside(view.clone()));
    cx.run_until_parked();
    beside
        .update(cx, |_, window, _| window.remove_window())
        .expect("the other window is open");
    cx.run_until_parked();

    for _ in 0..2 {
        store.replace((*store.snapshot()).clone());
        cx.run_until_parked();
        let last = view.read_with(cx, |view, _| view.heard.last().copied());
        assert_eq!(last, Some(store.revision()));
    }
}
