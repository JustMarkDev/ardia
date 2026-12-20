mod common;

use ardia_storage::mailbox::Mailbox;
use ardia_storage::{Delta, Snapshot, Store, Table};
use common::{Shape, fixture, object, session, store_with};
use serde_json::{Map, Value, json};

fn tiers(store: &Store) -> (ardia_storage::BootSlice, Snapshot) {
    let mut hydration = store.hydrate().expect("hydrate");
    let boot = hydration.load_active_window_fast().expect("boot");
    let deferred = hydration.load_deferred_tabs().expect("deferred");
    (boot, deferred)
}

fn roundtrip(doc: &Map<String, Value>) {
    let snapshot = Snapshot::from_document(doc);
    assert_eq!(&snapshot.to_document(), doc, "snapshot round trip");
    let dir = tempfile::tempdir().expect("tempdir");
    let store = store_with(dir.path(), doc);
    let full = store.load_full().expect("full");
    assert_eq!(&full.to_document(), doc, "database round trip");
    let exported = full.to_document();
    assert!(
        exported.keys().eq(doc.keys()),
        "top-level key order survives"
    );
    let (boot, deferred) = tiers(&store);
    assert_eq!(
        Snapshot::merge(boot.snapshot, deferred),
        full,
        "tiered load equals full load"
    );
}

#[test]
fn real_session_fixtures_round_trip_byte_for_value() {
    for name in ["session-v11.json", "session-v12.json"] {
        let bytes = std::fs::read(fixture(name)).expect("fixture");
        let doc = object(serde_json::from_slice(&bytes).expect("json"));
        roundtrip(&doc);
    }
}

#[test]
fn legacy_shapes_round_trip() {
    let docs = [
        json!({}),
        json!({"version": 3, "tabs": {"t1": {"id": "t1", "windowId": "w"}, "t2": {"windowId": "w"}}}),
        json!({"tabs": [{"id": "a"}, {"id": "a"}, {"noId": true}, 7, null, {"id": "\u{1}2"}]}),
        json!({"windows": "garbage", "tabs": null, "groups": [], "zzz": [1, 2]}),
        json!({"profiles": [{"id": "p"}], "splits": {"s": {"windowId": "w", "profileId": "p"}}}),
    ];
    for doc in docs {
        roundtrip(&object(doc));
    }
}

#[test]
fn generated_sessions_round_trip() {
    for shape in [
        Shape {
            windows: 1,
            profiles: 1,
            tabs: 0,
            groups: 0,
        },
        Shape {
            windows: 3,
            profiles: 4,
            tabs: 120,
            groups: 12,
        },
        Shape {
            windows: 2,
            profiles: 5,
            tabs: 500,
            groups: 50,
        },
    ] {
        roundtrip(&session(&shape));
    }
}

const WINDOW_CHOICES: [Option<&str>; 4] = [Some("w1"), Some("w2"), Some("ghost"), None];
const PROFILE_CHOICES: [Option<&str>; 3] = [Some("p1"), Some("p2"), None];

fn tab_row(id: &str, window: Option<&str>, profile: Option<&str>) -> Value {
    let mut row = Map::new();
    row.insert("id".into(), json!(id));
    if let Some(w) = window {
        row.insert("windowId".into(), json!(w));
    }
    if let Some(p) = profile {
        row.insert("profileId".into(), json!(p));
    }
    Value::Object(row)
}

fn eager_tab(target: &ardia_storage::BootTarget<String>, row: &ardia_storage::Row) -> bool {
    target.eager_tab(
        &row.key,
        row.window_id().map(str::to_owned).as_ref(),
        row.profile_id().map(str::to_owned).as_ref(),
    )
}

#[test]
fn every_small_topology_hydrates_to_the_full_load() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = Store::open(&dir.path().join("topology.db")).expect("open");
    let mut cases = 0usize;
    for t0 in 0..12 {
        for t1 in 0..12 {
            for focused in [Some("w1"), Some("w2"), Some("ghost"), None] {
                for w1_profile in PROFILE_CHOICES {
                    for second_window in [false, true] {
                        for active in [Some("t0"), Some("t1"), None] {
                            for order_second_first in [false, true] {
                                let tabs: Vec<Value> = [(0, t0), (1, t1)]
                                    .iter()
                                    .map(|(n, c)| {
                                        tab_row(
                                            &format!("t{n}"),
                                            WINDOW_CHOICES[c / 3],
                                            PROFILE_CHOICES[c % 3],
                                        )
                                    })
                                    .collect();
                                let mut w1 = Map::new();
                                w1.insert("id".into(), json!("w1"));
                                if let Some(p) = w1_profile {
                                    w1.insert("profileId".into(), json!(p));
                                    if let Some(a) = active {
                                        w1.insert("activeTabIds".into(), json!({ p: a }));
                                    }
                                }
                                let mut windows = vec![Value::Object(w1)];
                                if second_window {
                                    windows.push(json!({"id": "w2", "profileId": "p2", "activeTabIds": {"p2": "t1"}}));
                                }
                                let order = if order_second_first {
                                    json!(["w2", "w1"])
                                } else {
                                    json!(["w1", "w2"])
                                };
                                let groups: Vec<Value> = tabs
                                    .iter()
                                    .enumerate()
                                    .map(|(i, t)| {
                                        let mut g = t.as_object().cloned().unwrap_or_default();
                                        g.insert("id".into(), json!(format!("g{i}")));
                                        g.insert("tabIds".into(), json!([format!("t{i}")]));
                                        Value::Object(g)
                                    })
                                    .collect();
                                let mut doc = Map::new();
                                doc.insert("version".into(), json!(12));
                                if let Some(f) = focused {
                                    doc.insert("focusedWindowId".into(), json!(f));
                                }
                                doc.insert("windowOrder".into(), order);
                                doc.insert(
                                    "profiles".into(),
                                    json!({"p1": {"n": 1}, "p2": {"n": 2}}),
                                );
                                doc.insert("windows".into(), Value::Array(windows));
                                doc.insert("tabs".into(), Value::Array(tabs));
                                doc.insert("groups".into(), Value::Array(groups.clone()));
                                doc.insert("splits".into(), Value::Array(groups));
                                doc.insert("closedTabs".into(), json!([{"id": "old"}]));
                                store
                                    .import(&Snapshot::from_document(&doc))
                                    .expect("import");
                                let full = store.load_full().expect("full");
                                assert_eq!(full.to_document(), doc);
                                let (boot, deferred) = tiers(&store);
                                for row in boot.snapshot.table(Table::Windows) {
                                    assert!(boot.target.eager_window(&row.key), "{doc:?}");
                                }
                                for row in deferred.table(Table::Windows) {
                                    assert!(!boot.target.eager_window(&row.key), "{doc:?}");
                                }
                                for row in boot.snapshot.table(Table::Profiles) {
                                    assert!(boot.target.eager_profile(&row.key), "{doc:?}");
                                }
                                for row in deferred.table(Table::Profiles) {
                                    assert!(!boot.target.eager_profile(&row.key), "{doc:?}");
                                }
                                for row in boot.snapshot.table(Table::Splits) {
                                    let window = row.window_id().map(str::to_owned);
                                    assert!(boot.target.eager_split(window.as_ref()), "{doc:?}");
                                }
                                for row in deferred.table(Table::Splits) {
                                    let window = row.window_id().map(str::to_owned);
                                    assert!(!boot.target.eager_split(window.as_ref()), "{doc:?}");
                                }
                                for row in boot.snapshot.table(Table::Tabs) {
                                    assert!(
                                        eager_tab(&boot.target, row),
                                        "eager tab outside the boot space: {doc:?}"
                                    );
                                }
                                for row in deferred.table(Table::Tabs) {
                                    assert!(
                                        !eager_tab(&boot.target, row),
                                        "deferred tab belongs to the boot space: {doc:?}"
                                    );
                                }
                                let boot_window = boot.target.window.clone();
                                let expected_window =
                                    match (focused, second_window, order_second_first) {
                                        (Some("w1"), _, _) => Some("w1"),
                                        (Some("w2"), true, _) => Some("w2"),
                                        (_, true, true) => Some("w2"),
                                        _ => Some("w1"),
                                    };
                                assert_eq!(boot_window.as_deref(), expected_window, "{doc:?}");
                                assert_eq!(
                                    Snapshot::merge(boot.snapshot, deferred),
                                    full,
                                    "{doc:?}"
                                );
                                cases += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(cases, 12 * 12 * 4 * 3 * 2 * 3 * 2);
}

#[test]
fn boot_slice_holds_only_the_active_space() {
    let doc = session(&Shape {
        windows: 2,
        profiles: 5,
        tabs: 1000,
        groups: 50,
    });
    let dir = tempfile::tempdir().expect("tempdir");
    let store = store_with(dir.path(), &doc);
    let (boot, _) = tiers(&store);
    assert_eq!(boot.target.window.as_deref(), Some("w-0"));
    assert_eq!(boot.target.profile.as_deref(), Some("p-0"));
    let eager = boot.snapshot.table(Table::Tabs);
    assert_eq!(eager.len(), 100);
    assert!(
        eager
            .iter()
            .all(|t| t.window_id() == Some("w-0") && t.profile_id() == Some("p-0"))
    );
    assert!(boot.snapshot.meta.contains_key("settings"));
    assert!(!boot.snapshot.meta.contains_key("closedTabs"));
    assert_eq!(boot.snapshot.table(Table::Windows).len(), 1);
    assert_eq!(boot.snapshot.table(Table::Profiles).len(), 1);
}

fn move_tab(store: &mut Store, id: &str, window: &str) {
    let mut mailbox: Mailbox<Delta> = Mailbox::new(store.applied_seq().expect("seq"), 4);
    mailbox
        .push(Delta::MoveTab {
            id: id.into(),
            window: window.into(),
            index: 0,
        })
        .expect("push");
    let report = store.apply_batch(&mailbox.drain()).expect("apply");
    assert_eq!(report.applied, 1);
}

#[test]
fn a_write_between_the_tiers_never_loses_or_duplicates_a_tab() {
    let doc = session(&Shape {
        windows: 2,
        profiles: 1,
        tabs: 8,
        groups: 0,
    });
    for (tab, into) in [("tab-1", "w-0"), ("tab-0", "w-1")] {
        let dir = tempfile::tempdir().expect("tempdir");
        let reader = store_with(dir.path(), &doc);
        let before = reader.load_full().expect("full");
        let mut writer = Store::open(&dir.path().join("session.db")).expect("writer");
        let mut hydration = reader.hydrate().expect("hydrate");
        let boot = hydration.load_active_window_fast().expect("boot");
        assert_eq!(boot.target.window.as_deref(), Some("w-0"));
        move_tab(&mut writer, tab, into);
        let deferred = hydration.load_deferred_tabs().expect("deferred");
        let merged = Snapshot::merge(boot.snapshot, deferred);
        assert_eq!(merged, before, "moving {tab} into {into} mid-hydration");
        let keys: Vec<&str> = merged
            .table(Table::Tabs)
            .iter()
            .map(|t| t.key.as_str())
            .collect();
        assert_eq!(keys.len(), 8);
        assert_eq!(keys.iter().filter(|k| **k == tab).count(), 1);
        let after = reader.load_full().expect("after");
        assert_ne!(after, before, "the write landed once hydration ended");
    }
}

#[test]
fn the_active_windows_splits_load_with_the_boot_slice() {
    let mut doc = session(&Shape {
        windows: 2,
        profiles: 2,
        tabs: 12,
        groups: 0,
    });
    doc.insert(
        "splits".into(),
        json!([
            {"id": "s-boot", "windowId": "w-0", "orientation": "horizontal",
             "slots": [{"size": 0.5, "tabId": "tab-0"}, {"size": 0.5, "tabId": "tab-2"}]},
            {"id": "s-other", "windowId": "w-1", "orientation": "vertical",
             "slots": [{"size": 0.5, "tabId": "tab-1"}, {"size": 0.5, "tabId": "tab-3"}]}
        ]),
    );
    let dir = tempfile::tempdir().expect("tempdir");
    let store = store_with(dir.path(), &doc);
    let (boot, deferred) = tiers(&store);
    assert_eq!(boot.target.window.as_deref(), Some("w-0"));
    let eager: Vec<&str> = boot
        .snapshot
        .table(Table::Splits)
        .iter()
        .map(|s| s.key.as_str())
        .collect();
    let rest: Vec<&str> = deferred
        .table(Table::Splits)
        .iter()
        .map(|s| s.key.as_str())
        .collect();
    assert_eq!(eager, ["s-boot"]);
    assert_eq!(rest, ["s-other"]);
    assert_eq!(
        Snapshot::merge(boot.snapshot, deferred),
        store.load_full().expect("full")
    );
}
