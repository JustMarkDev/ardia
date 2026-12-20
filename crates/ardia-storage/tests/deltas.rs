mod common;

use ardia_storage::mailbox::{Mailbox, Sequenced};
use ardia_storage::{Delta, LooseTable, MetaKey, Record, Snapshot, Store, Table};
use common::{Shape, object, session};
use serde_json::{Map, Value, json};
use std::collections::HashSet;

fn base() -> Map<String, Value> {
    object(json!({
        "version": 12,
        "focusedWindowId": "w1",
        "windows": [
            {"id": "w1", "profileId": "p", "tabIds": ["a", "b"]},
            {"id": "w2", "profileId": "p", "tabIds": ["c"]}
        ],
        "tabs": [
            {"id": "a", "windowId": "w1", "profileId": "p", "v": 0},
            {"id": "b", "windowId": "w1", "profileId": "p", "v": 0},
            {"id": "c", "windowId": "w2", "profileId": "p", "v": 0}
        ],
        "groups": [
            {"id": "g", "windowId": "w1", "profileId": "p", "tabIds": ["a", "b"]}
        ],
        "splits": [
            {"id": "s", "windowId": "w1", "orientation": "horizontal",
             "slots": [{"size": 0.5, "tabId": "a"}, {"size": 0.5, "tabId": "b"}]}
        ]
    }))
}

fn alphabet() -> Vec<Delta> {
    let tab = |id: &str, window: &str, v: i64| {
        Delta::UpsertTab(Record::new(
            id,
            json!({"id": id, "windowId": window, "profileId": "p", "v": v}),
        ))
    };
    vec![
        tab("a", "w1", 1),
        tab("a", "w2", 2),
        tab("d", "w2", 3),
        Delta::RemoveTab { id: "a".into() },
        Delta::RemoveTab { id: "c".into() },
        Delta::MoveTab {
            id: "a".into(),
            window: "w2".into(),
            index: 0,
        },
        Delta::MoveTab {
            id: "c".into(),
            window: "w1".into(),
            index: 9,
        },
        Delta::MoveTab {
            id: "b".into(),
            window: "w3".into(),
            index: 0,
        },
        Delta::MoveGroupToWindow {
            group: "g".into(),
            window: "w2".into(),
        },
        Delta::MoveGroupToWindow {
            group: "g".into(),
            window: "w1".into(),
        },
        Delta::UpsertGroup(Record::new(
            "g",
            json!({"id": "g", "windowId": "w1", "profileId": "p", "tabIds": ["a"]}),
        )),
        Delta::RemoveGroup { id: "g".into() },
        Delta::UpdateWindow(Record::new(
            "w2",
            json!({"id": "w2", "profileId": "p", "tabIds": ["c", "a"]}),
        )),
        Delta::RemoveWindow { id: "w2".into() },
        Delta::UpdateWindow(Record::new(
            "w3",
            json!({"id": "w3", "profileId": "p", "tabIds": []}),
        )),
        Delta::RemoveWindow { id: "w3".into() },
        Delta::UpsertRow {
            table: LooseTable::Splits,
            record: Record::new("s", json!({"windowId": "w1"})),
        },
        Delta::SetMeta {
            key: meta("settings"),
            value: Some(json!({"x": 1})),
        },
        Delta::SetMeta {
            key: meta("settings"),
            value: None,
        },
        Delta::FullCheckpoint(Box::new(Snapshot::from_document(&base()))),
    ]
}

fn meta(name: &str) -> MetaKey {
    MetaKey::new(name).expect("valid meta key")
}

fn fresh_store(dir: &std::path::Path, name: &str) -> Store {
    let mut store = Store::open(&dir.join(name)).expect("open");
    store
        .import(&Snapshot::from_document(&base()))
        .expect("import");
    store
}

fn apply_raw(store: &mut Store, deltas: &[Delta], start: u64) {
    let mut mailbox: Mailbox<Delta> = Mailbox::new(start, 64);
    for delta in deltas {
        mailbox.push(delta.clone()).expect("push");
        let batch = mailbox.drain();
        store.apply_batch(&batch).expect("apply one");
    }
}

fn apply_coalesced(store: &mut Store, deltas: &[Delta], start: u64) -> usize {
    let mut mailbox: Mailbox<Delta> = Mailbox::new(start, 64);
    for delta in deltas {
        mailbox.push(delta.clone()).expect("push");
    }
    let batch = mailbox.drain();
    let len = batch.len();
    store.apply_batch(&batch).expect("apply batch");
    len
}

#[test]
fn every_three_delta_sequence_coalesces_to_the_same_state() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut raw = fresh_store(dir.path(), "raw.db");
    let mut batched = fresh_store(dir.path(), "batched.db");
    let reset = Snapshot::from_document(&base());
    let alphabet = alphabet();
    let n = alphabet.len();
    let mut dropped = 0usize;
    let mut cases = 0usize;
    for i in 0..n {
        for j in 0..n {
            for k in 0..n {
                let seq = [
                    alphabet[i].clone(),
                    alphabet[j].clone(),
                    alphabet[k].clone(),
                ];
                raw.import(&reset).expect("reset raw");
                batched.import(&reset).expect("reset batched");
                let start = raw.applied_seq().expect("seq");
                apply_raw(&mut raw, &seq, start);
                let start = batched.applied_seq().expect("seq");
                let kept = apply_coalesced(&mut batched, &seq, start);
                dropped += seq.len() - kept;
                assert_eq!(
                    raw.load_full().expect("raw"),
                    batched.load_full().expect("batched"),
                    "sequence {seq:?}"
                );
                cases += 1;
            }
        }
    }
    assert_eq!(cases, n * n * n);
    assert!(dropped > 0, "coalescing never dropped a superseded delta");
}

#[test]
fn newer_upserts_win_and_seqs_stay_monotonic() {
    let mut mailbox: Mailbox<Delta> = Mailbox::new(40, 64);
    for v in 0..100 {
        mailbox
            .push(Delta::UpsertTab(Record::new(
                "a",
                json!({"id": "a", "v": v}),
            )))
            .expect("push");
    }
    mailbox
        .push(Delta::MoveTab {
            id: "a".into(),
            window: "w1".into(),
            index: 0,
        })
        .expect("push");
    mailbox
        .push(Delta::UpsertTab(Record::new(
            "a",
            json!({"id": "a", "v": 1000}),
        )))
        .expect("push");
    let batch: Vec<Sequenced<Delta>> = mailbox.drain();
    assert_eq!(batch.len(), 3);
    assert!(batch.windows(2).all(|w| w[0].seq < w[1].seq));
    assert_eq!(batch[0].seq, 140);
    assert_eq!(batch[0].origin, 41);
    match &batch[0].delta {
        Delta::UpsertTab(record) => assert_eq!(record.body["v"], json!(99)),
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(batch[2].seq, 142);
}

#[test]
fn replayed_batches_are_skipped() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = fresh_store(dir.path(), "replay.db");
    let mut mailbox: Mailbox<Delta> = Mailbox::new(store.applied_seq().expect("seq"), 64);
    mailbox
        .push(Delta::RemoveTab { id: "a".into() })
        .expect("push");
    mailbox
        .push(Delta::UpsertTab(Record::new(
            "z",
            json!({"id": "z", "windowId": "w1"}),
        )))
        .expect("push");
    let batch = mailbox.drain();
    let first = store.apply_batch(&batch).expect("apply");
    assert_eq!(first.applied, 2);
    let after = store.load_full().expect("full");
    let again = store.apply_batch(&batch).expect("replay");
    assert_eq!((again.applied, again.stale), (0, 2));
    assert_eq!(store.load_full().expect("full"), after);
    let older = vec![Sequenced {
        seq: 1,
        origin: 1,
        delta: Delta::UpsertTab(Record::new("z", json!({"id": "z", "stale": true}))),
    }];
    assert_eq!(store.apply_batch(&older).expect("older").stale, 1);
    assert_eq!(store.load_full().expect("full"), after);
}

fn assert_group_home(store: &Store, group: &str, window: &str) {
    let full = store.load_full().expect("full");
    let row = full
        .table(Table::Groups)
        .iter()
        .find(|g| g.key == group)
        .expect("group survives");
    assert_eq!(row.window_id(), Some(window));
    let members = row.tab_ids();
    for member in &members {
        if let Some(tab) = full.table(Table::Tabs).iter().find(|t| &t.key == member) {
            assert_eq!(tab.window_id(), Some(window), "member {member} left behind");
        }
        let homes: Vec<&str> = full
            .table(Table::Windows)
            .iter()
            .filter(|w| w.tab_ids().contains(member))
            .map(|w| w.key.as_str())
            .collect();
        assert_eq!(
            homes,
            vec![window],
            "member {member} listed once, in the destination"
        );
    }
}

#[test]
fn moving_a_group_never_orphans_or_drops_a_tab() {
    let doc = session(&Shape {
        windows: 3,
        profiles: 2,
        tabs: 90,
        groups: 9,
    });
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = common::store_with(dir.path(), &doc);
    let before: HashSet<String> = store
        .load_full()
        .expect("full")
        .table(Table::Windows)
        .iter()
        .flat_map(|w| w.tab_ids())
        .collect();
    let mut mailbox: Mailbox<Delta> = Mailbox::new(0, 64);
    for (g, w) in [(0, 1), (1, 2), (2, 0), (0, 2), (3, 1), (8, 0)] {
        mailbox
            .push(Delta::MoveGroupToWindow {
                group: format!("g-{g}"),
                window: format!("w-{w}"),
            })
            .expect("push");
        let report = store.apply_batch(&mailbox.drain()).expect("apply");
        assert_eq!(report.refused, 0);
        assert_group_home(&store, &format!("g-{g}"), &format!("w-{w}"));
        let after: HashSet<String> = store
            .load_full()
            .expect("full")
            .table(Table::Windows)
            .iter()
            .flat_map(|w| w.tab_ids())
            .collect();
        assert_eq!(after, before, "no tab id disappeared from the windows");
        assert_eq!(store.load_full().expect("full").tab_count(), 90);
    }
    mailbox
        .push(Delta::MoveGroupToWindow {
            group: "g-1".into(),
            window: "missing".into(),
        })
        .expect("push");
    let full = store.load_full().expect("full");
    let report = store.apply_batch(&mailbox.drain()).expect("apply");
    assert_eq!(report.refused, 1);
    assert_eq!(
        store.load_full().expect("full"),
        full,
        "refused moves change nothing"
    );
}

#[test]
fn clearing_meta_removes_its_value_and_slot() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = fresh_store(dir.path(), "meta.db");
    let mut mailbox: Mailbox<Delta> = Mailbox::new(store.applied_seq().expect("seq"), 8);
    mailbox
        .push(Delta::SetMeta {
            key: meta("closedTabs"),
            value: Some(json!([{"id": "x"}])),
        })
        .expect("push");
    store.apply_batch(&mailbox.drain()).expect("set");
    let full = store.load_full().expect("full");
    assert_eq!(full.meta.get("closedTabs"), Some(&json!([{"id": "x"}])));
    assert!(full.slots.iter().any(|slot| slot.name == "closedTabs"));
    mailbox
        .push(Delta::SetMeta {
            key: meta("closedTabs"),
            value: None,
        })
        .expect("push");
    store.apply_batch(&mailbox.drain()).expect("clear");
    let full = store.load_full().expect("full");
    assert!(!full.meta.contains_key("closedTabs"));
    assert!(!full.slots.iter().any(|slot| slot.name == "closedTabs"));
    assert_eq!(full, store.load_full().expect("stable"));
}

#[test]
fn meta_keys_never_shadow_row_tables() {
    for name in ["tabs", "windows", "groups", "splits", "profiles"] {
        assert!(MetaKey::new(name).is_none());
    }
    assert!(MetaKey::new("closedTabs").is_some());
}

#[test]
fn backpressure_asks_for_a_checkpoint_and_the_checkpoint_clears_it() {
    let mut mailbox: Mailbox<Delta> = Mailbox::new(0, 4);
    for n in 0..4 {
        mailbox
            .push(Delta::RemoveTab {
                id: format!("t{n}"),
            })
            .expect("push");
    }
    assert!(mailbox.push(Delta::RemoveTab { id: "t9".into() }).is_err());
    assert!(mailbox.starved());
    mailbox
        .push(Delta::UpsertTab(Record::new("t0", json!({"id": "t0"}))))
        .expect_err("full");
    mailbox
        .push(Delta::FullCheckpoint(Box::new(Snapshot::empty())))
        .expect("checkpoint always fits");
    assert!(!mailbox.starved());
    assert_eq!(mailbox.drain().len(), 1);
}

#[test]
fn superseded_entries_never_grow_the_mailbox_past_its_bound() {
    for capacity in [1usize, 4, 64] {
        let mut mailbox: Mailbox<Delta> = Mailbox::new(0, capacity);
        for n in 0..10_000 {
            let id = format!("t{}", n % capacity);
            mailbox
                .push(Delta::UpsertTab(Record::new(
                    &id,
                    json!({"id": id, "n": n}),
                )))
                .expect("a superseding upsert always fits");
            assert!(
                mailbox.slots() <= 2 * capacity + 17,
                "capacity {capacity}: {} slots after {n} sends",
                mailbox.slots()
            );
        }
        let batch = mailbox.drain();
        assert_eq!(batch.len(), capacity);
        assert!(batch.windows(2).all(|w| w[0].seq < w[1].seq));
        for entry in &batch {
            match &entry.delta {
                Delta::UpsertTab(record) => {
                    let index = record.id[1..].parse::<usize>().expect("index");
                    let last = (9_999 - index) / capacity * capacity + index;
                    assert_eq!(record.body["n"], json!(last));
                }
                other => panic!("unexpected {other:?}"),
            }
        }
    }
}

fn fixture_store(dir: &std::path::Path) -> Store {
    let bytes = std::fs::read(common::fixture("session-v12.json")).expect("fixture");
    let doc = object(serde_json::from_slice(&bytes).expect("json"));
    let mut store = common::store_with(dir, &doc);
    let mut mailbox: Mailbox<Delta> = Mailbox::new(store.applied_seq().expect("seq"), 8);
    mailbox
        .push(Delta::UpdateWindow(Record::new(
            "w-second",
            json!({"id": "w-second", "kind": "main", "profileId": "default", "tabIds": []}),
        )))
        .expect("push");
    store.apply_batch(&mailbox.drain()).expect("second window");
    store
}

fn move_group(store: &mut Store, group: &str, window: &str) {
    let mut mailbox: Mailbox<Delta> = Mailbox::new(store.applied_seq().expect("seq"), 8);
    mailbox
        .push(Delta::MoveGroupToWindow {
            group: group.into(),
            window: window.into(),
        })
        .expect("push");
    assert_eq!(
        store.apply_batch(&mailbox.drain()).expect("move").refused,
        0
    );
}

fn group<'a>(snapshot: &'a Snapshot, id: &str) -> &'a ardia_storage::Row {
    snapshot
        .table(Table::Groups)
        .iter()
        .find(|g| g.key == id)
        .expect("group")
}

#[test]
fn moving_a_parent_group_carries_its_nested_groups() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = fixture_store(dir.path());
    let before = store.load_full().expect("before");
    let root = "g-mwb3icp3gkxs-2l";
    let children: Vec<String> = before
        .table(Table::Groups)
        .iter()
        .filter(|g| g.parent_id() == Some(root))
        .map(|g| g.key.clone())
        .collect();
    assert_eq!(children.len(), 6);
    move_group(&mut store, root, "w-second");
    let after = store.load_full().expect("after");
    assert_eq!(group(&after, root).window_id(), Some("w-second"));
    for child in &children {
        let was = group(&before, child);
        let now = group(&after, child);
        assert_eq!(now.window_id(), Some("w-second"), "{child}");
        assert_eq!(now.parent_id(), Some(root), "{child}");
        assert_eq!(now.tab_ids(), was.tab_ids(), "{child} kept its tabs");
    }
    let second = after
        .table(Table::Windows)
        .iter()
        .find(|w| w.key == "w-second")
        .expect("window");
    assert_eq!(second.tab_ids(), group(&before, root).tab_ids());
}

#[test]
fn moving_a_nested_group_alone_detaches_it_from_its_parent() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = fixture_store(dir.path());
    let before = store.load_full().expect("before");
    let root = "g-mwb3icp3gkxs-2l";
    let child = "g-mwb3icp3gkxs-3b";
    let moved = group(&before, child).tab_ids();
    move_group(&mut store, child, "w-second");
    let after = store.load_full().expect("after");
    let now = group(&after, child);
    assert_eq!(now.window_id(), Some("w-second"));
    assert_eq!(now.parent_id(), None);
    assert!(now.body.get("parentId").is_none());
    assert_eq!(now.tab_ids(), moved);
    let parent = group(&after, root);
    assert_eq!(parent.window_id(), group(&before, root).window_id());
    assert!(moved.iter().all(|t| !parent.tab_ids().contains(t)));
}

#[test]
fn failed_batches_count_against_the_mailbox_bound() {
    let capacity = 4;
    let mut mailbox: Mailbox<Delta> = Mailbox::new(0, capacity);
    let mut accepted = 0usize;
    for round in 0..50 {
        let batch = mailbox.drain();
        for n in 0..capacity * 3 {
            if mailbox
                .push(Delta::RemoveTab {
                    id: format!("t{round}-{n}"),
                })
                .is_ok()
            {
                accepted += 1;
            }
            assert!(
                mailbox.held() <= capacity,
                "round {round}: {} queued plus in flight",
                mailbox.held()
            );
        }
        mailbox.restore(batch);
        assert!(
            mailbox.len() <= capacity,
            "round {round}: {} queued after a failed write",
            mailbox.len()
        );
        assert_eq!(mailbox.in_flight(), 0);
    }
    assert_eq!(accepted, capacity);
    let batch = mailbox.drain();
    assert_eq!(batch.len(), capacity);
    mailbox.settle();
    assert_eq!(mailbox.held(), 0);
}

#[test]
fn a_checkpoint_sent_during_a_failed_write_supersedes_it() {
    let mut mailbox: Mailbox<Delta> = Mailbox::new(0, 2);
    mailbox
        .push(Delta::RemoveTab { id: "a".into() })
        .expect("push");
    mailbox
        .push(Delta::RemoveTab { id: "b".into() })
        .expect("push");
    let batch = mailbox.drain();
    assert!(mailbox.push(Delta::RemoveTab { id: "c".into() }).is_err());
    mailbox
        .push(Delta::FullCheckpoint(Box::new(Snapshot::empty())))
        .expect("a checkpoint always fits");
    mailbox.restore(batch);
    let retry = mailbox.drain();
    assert_eq!(retry.len(), 1);
    assert!(matches!(retry[0].delta, Delta::FullCheckpoint(_)));
    assert_eq!(retry[0].seq, 3);
}

fn active_store(dir: &std::path::Path) -> Store {
    let doc = object(json!({
        "windows": [
            {"id": "w1", "profileId": "p", "tabIds": ["a", "b"], "activeTabIds": {"p": "a", "q": "b"}},
            {"id": "w2", "profileId": "p", "tabIds": ["c"], "activeTabIds": {"p": "c"}}
        ],
        "tabs": [
            {"id": "a", "windowId": "w1", "profileId": "p"},
            {"id": "b", "windowId": "w1", "profileId": "q"},
            {"id": "c", "windowId": "w2", "profileId": "p"}
        ]
    }));
    common::store_with(dir, &doc)
}

fn apply(store: &mut Store, delta: Delta) {
    let mut mailbox: Mailbox<Delta> = Mailbox::new(store.applied_seq().expect("seq"), 4);
    mailbox.push(delta).expect("push");
    store.apply_batch(&mailbox.drain()).expect("apply");
}

fn active_of(store: &Store, window: &str) -> Value {
    store
        .load_full()
        .expect("full")
        .table(Table::Windows)
        .iter()
        .find(|w| w.key == window)
        .map(|w| w.body["activeTabIds"].clone())
        .expect("window")
}

#[test]
fn removing_or_moving_an_active_tab_clears_the_stale_reference() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = active_store(dir.path());
    apply(&mut store, Delta::RemoveTab { id: "a".into() });
    assert_eq!(active_of(&store, "w1"), json!({"q": "b"}));
    assert_eq!(active_of(&store, "w2"), json!({"p": "c"}));
    let mut hydration = store.hydrate().expect("hydrate");
    let boot = hydration.load_active_window_fast().expect("boot");
    assert_eq!(boot.target.active_tab, None);
    drop(hydration);
    apply(
        &mut store,
        Delta::MoveTab {
            id: "b".into(),
            window: "w2".into(),
            index: 0,
        },
    );
    assert_eq!(active_of(&store, "w1"), json!({}));
    assert_eq!(active_of(&store, "w2"), json!({"p": "c"}));
}

#[test]
fn moving_a_group_to_its_own_window_changes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = fixture_store(dir.path());
    let before = store.load_full().expect("before");
    let child = "g-mwb3icp3gkxs-3b";
    let home = group(&before, child).window_id().expect("home").to_owned();
    move_group(&mut store, child, &home);
    move_group(&mut store, "g-mwb3icp3gkxs-2l", &home);
    assert_eq!(store.load_full().expect("after"), before);
}

fn split_store(dir: &std::path::Path, slots: Value) -> Store {
    let doc = object(json!({
        "windows": [{"id": "w1", "profileId": "p", "tabIds": ["a", "b", "c"]}],
        "tabs": [
            {"id": "a", "windowId": "w1", "profileId": "p"},
            {"id": "b", "windowId": "w1", "profileId": "p"},
            {"id": "c", "windowId": "w1", "profileId": "p"}
        ],
        "splits": [{"id": "s", "windowId": "w1", "orientation": "horizontal", "slots": slots,
                    "origins": {"a": {"index": 0}, "b": {"index": 1}}}]
    }));
    common::store_with(dir, &doc)
}

fn split_body(store: &Store) -> Option<Value> {
    store
        .load_full()
        .expect("full")
        .table(Table::Splits)
        .first()
        .map(|s| s.body.clone())
}

#[test]
fn removing_a_tab_prunes_its_split_pane() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = split_store(
        dir.path(),
        json!([{"size": 0.5, "tabId": "a"}, {"size": 0.25, "tabId": "b"}, {"size": 0.25, "tabId": "c"}]),
    );
    apply(&mut store, Delta::RemoveTab { id: "a".into() });
    let body = split_body(&store).expect("split survives with two panes");
    assert_eq!(
        body["slots"],
        json!([{"size": 0.5, "tabId": "b"}, {"size": 0.5, "tabId": "c"}])
    );
    assert_eq!(body["origins"], json!({"b": {"index": 1}}));
    apply(&mut store, Delta::RemoveTab { id: "b".into() });
    assert_eq!(
        split_body(&store),
        None,
        "a split left with one pane dissolves"
    );
}

#[test]
fn removing_a_stacked_tab_collapses_its_stack() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = split_store(
        dir.path(),
        json!([{"size": 0.5, "tabId": "a"}, {"size": 0.5, "stack": ["b", "c"], "stackSizes": [0.5, 0.5]}]),
    );
    apply(&mut store, Delta::RemoveTab { id: "b".into() });
    let body = split_body(&store).expect("split keeps a and c");
    assert_eq!(
        body["slots"],
        json!([{"size": 0.5, "tabId": "a"}, {"size": 0.5, "tabId": "c"}])
    );
    apply(&mut store, Delta::RemoveTab { id: "z".into() });
    assert_eq!(
        split_body(&store).expect("untouched")["slots"],
        body["slots"]
    );
}

fn two_window_split_store(dir: &std::path::Path) -> Store {
    let doc = object(json!({
        "windows": [
            {"id": "w1", "profileId": "p", "tabIds": ["a", "b", "c"]},
            {"id": "w2", "profileId": "p", "tabIds": []}
        ],
        "tabs": [
            {"id": "a", "windowId": "w1", "profileId": "p"},
            {"id": "b", "windowId": "w1", "profileId": "p"},
            {"id": "c", "windowId": "w1", "profileId": "p"}
        ],
        "groups": [{"id": "g", "windowId": "w1", "profileId": "p", "tabIds": ["b", "c"]}],
        "splits": [{"id": "s", "windowId": "w1", "orientation": "horizontal",
                    "slots": [{"size": 0.25, "tabId": "a"}, {"size": 0.25, "tabId": "b"}, {"size": 0.5, "tabId": "c"}]}]
    }));
    common::store_with(dir, &doc)
}

#[test]
fn moving_a_tab_to_another_window_leaves_its_split() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = two_window_split_store(dir.path());
    apply(
        &mut store,
        Delta::MoveTab {
            id: "b".into(),
            window: "w1".into(),
            index: 0,
        },
    );
    let same = split_body(&store).expect("split");
    assert_eq!(
        same["slots"].as_array().map(Vec::len),
        Some(3),
        "a move inside the split's window keeps the pane"
    );
    apply(
        &mut store,
        Delta::MoveTab {
            id: "a".into(),
            window: "w2".into(),
            index: 0,
        },
    );
    let body = split_body(&store).expect("split keeps b and c");
    assert_eq!(
        body["slots"],
        json!([{"size": 0.333_333_333_333_333_3, "tabId": "b"}, {"size": 0.666_666_666_666_666_6, "tabId": "c"}])
    );
}

#[test]
fn moving_a_group_to_another_window_takes_its_tabs_out_of_the_split() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = two_window_split_store(dir.path());
    move_group(&mut store, "g", "w1");
    assert!(
        split_body(&store).is_some(),
        "a same-window move changes nothing"
    );
    move_group(&mut store, "g", "w2");
    assert_eq!(
        split_body(&store),
        None,
        "only a is left, so the split dissolves"
    );
}

#[test]
fn moving_a_removed_tab_is_refused_and_changes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = fresh_store(dir.path(), "missing.db");
    apply(&mut store, Delta::RemoveTab { id: "a".into() });
    let before = store.load_full().expect("before");
    let mut mailbox: Mailbox<Delta> = Mailbox::new(store.applied_seq().expect("seq"), 4);
    mailbox
        .push(Delta::MoveTab {
            id: "a".into(),
            window: "w2".into(),
            index: 0,
        })
        .expect("push");
    let report = store.apply_batch(&mailbox.drain()).expect("apply");
    assert_eq!((report.applied, report.refused), (0, 1));
    let after = store.load_full().expect("after");
    assert!(
        after
            .table(Table::Windows)
            .iter()
            .all(|w| !w.tab_ids().contains(&"a".to_owned()))
    );
    assert_eq!(after.table(Table::Windows), before.table(Table::Windows));
}
