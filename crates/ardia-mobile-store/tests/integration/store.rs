use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ardia_mobile_store::history::{Transition, VisitInput};
use ardia_mobile_store::legacy::ImportOutcome;
use ardia_mobile_store::navigation::NavigationCommit;
use ardia_mobile_store::outbox::{self, OutboxAction};
use ardia_mobile_store::{
    DATABASE_FILE, IncomingTab, OpenRequest, SettingKey, SettingValue, SharedTab, Store,
    StoreError, StoreEvent, TabAction, TabOrigin, TabPatch, TabSpaces,
};
use parking_lot::Mutex;
use rusqlite::Connection;

fn open_store(dir: &Path) -> Store {
    Store::open(dir, true, Arc::new(|_| {})).unwrap()
}

fn open_tab(store: &Store, url: &str, private: bool) -> String {
    let request = OpenRequest {
        is_private: private,
        ..OpenRequest::new(url, TabOrigin::Typed)
    };
    store
        .apply(TabAction::Open { request }, 1_000)
        .unwrap()
        .opened
        .unwrap()
        .id
}

fn file_contains(dir: &Path, needle: &str) -> bool {
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(Result::ok)
        .any(|entry| {
            std::fs::read(entry.path())
                .map(|bytes| bytes.windows(needle.len()).any(|w| w == needle.as_bytes()))
                .unwrap_or(false)
        })
}

#[test]
fn tabs_and_settings_survive_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let id = {
        let store = open_store(dir.path());
        let id = open_tab(&store, "https://kept.example/", false);
        store
            .set_setting(
                SettingKey::AutoArchiveInterval,
                &SettingValue::Text("week".into()),
            )
            .unwrap();
        store.close().unwrap();
        id
    };
    let store = open_store(dir.path());
    let snapshot = store.snapshot();
    assert_eq!(snapshot.open.len(), 1);
    assert_eq!(snapshot.open[0].id, id);
    assert_eq!(snapshot.selected_id.as_deref(), Some(id.as_str()));
    assert_eq!(
        store.setting(SettingKey::AutoArchiveInterval),
        SettingValue::Text("week".into())
    );
}

#[test]
fn archive_inactive_tabs_defaults_to_one_day() {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store(dir.path());
    assert_eq!(
        store.setting(SettingKey::AutoArchiveInterval),
        SettingValue::Text("day".into())
    );
}

#[test]
fn explicit_default_setting_choice_survives_reopen() {
    let dir = tempfile::tempdir().unwrap();
    {
        let store = open_store(dir.path());
        store
            .set_setting(SettingKey::AppLinks, &SettingValue::Text("app".into()))
            .unwrap();
        store.close().unwrap();
    }
    let store = open_store(dir.path());
    let entry = store
        .all_settings()
        .into_iter()
        .find(|(key, _, _)| *key == SettingKey::AppLinks)
        .unwrap();
    assert_eq!(entry.1, SettingValue::Text("app".into()));
    assert!(entry.2);
}

#[test]
fn private_tabs_and_visits_never_reach_disk() {
    let dir = tempfile::tempdir().unwrap();
    {
        let store = open_store(dir.path());
        let id = open_tab(&store, "https://secret-private.example/", true);
        store
            .save_tab_state(&id, b"secret-state-bytes".to_vec())
            .unwrap();
        store
            .record_visit(&VisitInput {
                url: "https://secret-private.example/".into(),
                title: "secret".into(),
                transition: Transition::Typed,
                space_id: None,
                visited_ms: 5,
                is_private: true,
            })
            .unwrap();
        store.flush().unwrap();
        store.checkpoint().unwrap();
        store.close().unwrap();
    }
    assert!(!file_contains(dir.path(), "secret-private"));
    assert!(!file_contains(dir.path(), "secret-state-bytes"));
    let store = open_store(dir.path());
    assert!(store.snapshot().privates.is_empty());
    assert!(store.snapshot().open.is_empty());
}

#[test]
fn unsafe_urls_are_refused_before_they_are_stored() {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store(dir.path());
    let request = OpenRequest::new("https://bad.example/\u{0}x", TabOrigin::Typed);
    assert_eq!(
        store.apply(TabAction::Open { request }, 1).unwrap_err(),
        StoreError::Invalid("url")
    );
    let recorded = store
        .record_visit(&VisitInput {
            url: "javascript:alert(1)".into(),
            title: String::new(),
            transition: Transition::Typed,
            space_id: None,
            visited_ms: 1,
            is_private: false,
        })
        .unwrap();
    assert!(recorded.is_none());
}

#[test]
fn history_pages_newest_first_and_summarises_by_url() {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store(dir.path());
    for (i, url) in [
        "https://a.example/",
        "https://b.example/",
        "https://a.example/",
    ]
    .iter()
    .enumerate()
    {
        store
            .record_visit(&VisitInput {
                url: (*url).into(),
                title: format!("t{i}"),
                transition: Transition::Link,
                space_id: None,
                visited_ms: i64::try_from(i).unwrap() * 10,
                is_private: false,
            })
            .unwrap();
    }
    let page = store.history_page(None, "", 10).unwrap();
    assert_eq!(page.len(), 3);
    assert_eq!(page[0].visited_ms, 20);
    let summary = store.history_summary(10).unwrap();
    assert_eq!(summary.len(), 2);
    assert_eq!(summary[0].url, "https://a.example/");
    assert_eq!(summary[0].visits, 2);
    let found = store.history_page(None, "b.example", 10).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(store.prune_history(15 + 90 * 24 * 3_600_000).unwrap(), 2);
}

#[test]
fn events_reach_the_listener() {
    let dir = tempfile::tempdir().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let store = Store::open(
        dir.path(),
        false,
        Arc::new(move |event| sink.lock().push(event)),
    )
    .unwrap();
    open_tab(&store, "https://e.example/", false);
    assert!(
        seen.lock()
            .iter()
            .any(|e| matches!(e, StoreEvent::TabsChanged { .. }))
    );
}

#[test]
fn a_damaged_database_is_reported_not_silently_replaced() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(DATABASE_FILE), vec![0x5au8; 8192]).unwrap();
    let error = Store::open(dir.path(), true, Arc::new(|_| {}))
        .err()
        .unwrap();
    assert_eq!(error, StoreError::Corrupt);
    let moved = ardia_mobile_store::set_aside_damaged(&dir.path().join(DATABASE_FILE), 7).unwrap();
    assert!(!moved.is_empty());
    let store = open_store(dir.path());
    assert!(store.snapshot().open.is_empty());
}

fn expo_db(path: &Path) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "CREATE TABLE tabs (id TEXT PRIMARY KEY, url TEXT, title TEXT, created INTEGER, lastActive INTEGER,
           archivedAt INTEGER, position REAL, profileSyncId TEXT, faviconUrl TEXT, themeColorHex TEXT,
           snapshotFileName TEXT, origin TEXT, receivedKey TEXT, receivedFromDevice TEXT, pinnedKey TEXT);
         CREATE TABLE tab_state (id TEXT PRIMARY KEY, data TEXT);
         CREATE TABLE visits (id INTEGER PRIMARY KEY, url TEXT, title TEXT, visitedAt INTEGER, profileSyncId TEXT, transition TEXT);
         CREATE TABLE preferences (key TEXT PRIMARY KEY, value TEXT);
         INSERT INTO tabs VALUES ('A1', 'https://one.example/', 'One', 1, 50, NULL, 0, NULL, NULL, '#fff', NULL, 'typed', NULL, NULL, NULL);
         INSERT INTO tabs VALUES ('A2', 'https://two.example/', 'Two', 2, 20, 30, 1024, NULL, NULL, NULL, NULL, 'link', NULL, NULL, NULL);
         INSERT INTO tabs VALUES ('bad' || char(1) || 'id', 'https://x.example/', 'x', 1, 1, NULL, 0, NULL, NULL, NULL, NULL, 'typed', NULL, NULL, NULL);
         INSERT INTO tabs VALUES ('A3', NULL, 'missing url', 1, 1, NULL, 0, NULL, NULL, NULL, NULL, 'typed', NULL, NULL, NULL);
         INSERT INTO tab_state VALUES ('A1', 'aGVsbG8=');
         INSERT INTO tab_state VALUES ('A2', '!!!not base64');
         INSERT INTO visits VALUES (1, 'https://one.example/', 'One', 40, NULL, 'typed');
         INSERT INTO visits VALUES (2, 'file:///etc/passwd', 'nope', 41, NULL, 'typed');
         INSERT INTO preferences VALUES ('browsing.swipeNavigation', 'edges');
         INSERT INTO preferences VALUES ('tabs.autoArchiveInterval', 'day');
         INSERT INTO preferences VALUES ('settings.materialYou', 'true');
         INSERT INTO preferences VALUES ('unknown.key', 'x');
         PRAGMA user_version = 2;",
    )
    .unwrap();
    for preference in EXPO_LOOK {
        conn.execute("INSERT INTO preferences VALUES (?1, ?2)", preference)
            .unwrap();
    }
}

const EXPO_THEME: &str = r#"{"stops":[{"color":{"r":0.8,"g":0.2,"b":0.3,"a":1},"x":0.2,"y":0.4},{"color":{"r":0.1,"g":0.3,"b":0.8,"a":1},"x":0.7,"y":0.6}],"intensity":0.6,"grain":0,"texture":"grain","translucency":1,"mode":"auto"}"#;

const EXPO_LOOK: [[&str; 2]; 4] = [
    ["settings.interfaceStyle", "classic"],
    ["settings.color", "custom"],
    ["settings.customTheme", EXPO_THEME],
    ["settings.presetThemes", "{}"],
];

#[test]
fn the_expo_database_imports_once_and_is_never_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let source = legacy.path().join("browser.db");
    expo_db(&source);
    let store = open_store(dir.path());
    let ImportOutcome::Imported(report) = store.import_legacy(&source, 100).unwrap() else {
        panic!("expected an import");
    };
    assert_eq!(
        (report.tabs, report.archived, report.states, report.visits),
        (1, 1, 1, 1)
    );
    assert!(report.skipped >= 4);
    assert!(source.exists());
    let snapshot = store.snapshot();
    assert_eq!(snapshot.open.len(), 1);
    assert_eq!(snapshot.archived_count, 1);
    assert_eq!(store.load_tab_state("A1").unwrap(), Some(b"hello".to_vec()));
    assert_eq!(
        store.setting(SettingKey::SwipeNavigation),
        SettingValue::Text("screenEdges".into())
    );
    assert_eq!(
        store.setting(SettingKey::AutoArchiveInterval),
        SettingValue::Text("day".into())
    );
    assert_eq!(
        store.setting(SettingKey::MaterialYou),
        SettingValue::Bool(true)
    );
    assert_eq!(
        store.setting(SettingKey::InterfaceStyle),
        SettingValue::Text("classic".into())
    );
    assert_eq!(
        store.setting(SettingKey::Color),
        SettingValue::Text("custom".into())
    );
    let SettingValue::Text(theme) = store.setting(SettingKey::CustomTheme) else {
        panic!("expected the Expo theme");
    };
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&theme).unwrap(),
        serde_json::from_str::<serde_json::Value>(EXPO_THEME).unwrap()
    );
    assert_eq!(
        store.import_legacy(&source, 200).unwrap(),
        ImportOutcome::AlreadyImported
    );
    assert_eq!(store.snapshot().open.len(), 1);
}

#[test]
fn a_partial_expo_database_imports_what_it_has() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let source = legacy.path().join("browser.db");
    Connection::open(&source)
        .unwrap()
        .execute_batch(
            "CREATE TABLE preferences (key TEXT, value TEXT);
             INSERT INTO preferences VALUES ('browsing.swipeNavigation', 'off');
             PRAGMA user_version = 1;",
        )
        .unwrap();
    let store = open_store(dir.path());
    assert!(matches!(
        store.import_legacy(&source, 1).unwrap(),
        ImportOutcome::Imported(_)
    ));
    assert_eq!(
        store.setting(SettingKey::SwipeNavigation),
        SettingValue::Text("disabled".into())
    );
}

#[test]
fn a_corrupt_or_newer_or_missing_expo_database_is_left_alone() {
    let legacy = tempfile::tempdir().unwrap();
    let corrupt = legacy.path().join("corrupt.db");
    std::fs::write(&corrupt, b"this is not sqlite at all, not even close......").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let store = open_store(dir.path());
    assert_eq!(
        store.import_legacy(&corrupt, 1).unwrap(),
        ImportOutcome::Unreadable
    );
    assert!(corrupt.exists());
    std::fs::write(&corrupt, []).unwrap();
    Connection::open(&corrupt)
        .unwrap()
        .execute_batch("PRAGMA user_version = 4; CREATE TABLE preferences(key TEXT, value TEXT);")
        .unwrap();
    assert!(matches!(
        store.import_legacy(&corrupt, 2).unwrap(),
        ImportOutcome::Imported(_)
    ));

    let newer = legacy.path().join("newer.db");
    Connection::open(&newer)
        .unwrap()
        .execute_batch("PRAGMA user_version = 9;")
        .unwrap();
    let other = tempfile::tempdir().unwrap();
    let store = open_store(other.path());
    assert_eq!(
        store.import_legacy(&newer, 1).unwrap(),
        ImportOutcome::Newer { found: 9 }
    );
    assert!(newer.exists());

    let third = tempfile::tempdir().unwrap();
    let store = open_store(third.path());
    assert_eq!(
        store
            .import_legacy(&legacy.path().join("absent.db"), 1)
            .unwrap(),
        ImportOutcome::NothingToImport
    );
}

#[test]
fn the_outbox_round_trips_and_drains_idempotently() {
    let group = tempfile::tempdir().unwrap();
    let id = outbox::enqueue(
        group.path(),
        OutboxAction::AddTab {
            url: "https://shared.example/".into(),
            title: "Shared\u{202e}txt".into(),
            space_id: None,
        },
        1_700_000_000_000,
    )
    .unwrap();
    let drained = outbox::read_pending(group.path(), 1_700_000_000_500).unwrap();
    assert_eq!(drained.items.len(), 1);
    assert_eq!(drained.items[0].id, id);
    let OutboxAction::AddTab { title, .. } = &drained.items[0].action else {
        panic!("wrong action");
    };
    assert!(!title.contains('\u{202e}'));
    outbox::finish(group.path(), &id).unwrap();
    outbox::finish(group.path(), &id).unwrap();
    assert!(
        outbox::read_pending(group.path(), 1_700_000_000_600)
            .unwrap()
            .items
            .is_empty()
    );
}

#[test]
fn the_outbox_refuses_and_sets_aside_hostile_items() {
    let group = tempfile::tempdir().unwrap();
    for url in [
        "javascript:alert(1)",
        "data:text/html,x",
        "file:///etc/passwd",
        "blob:https://a/b",
    ] {
        assert!(outbox::enqueue(group.path(), OutboxAction::Open { url: url.into() }, 1).is_err());
    }
    let dir = outbox::outbox_dir(group.path());
    std::fs::create_dir_all(&dir).unwrap();
    let forged = "1700000000000-0b6f6f4e-8a3b-4e0e-9c55-6f1f7c1f0b2a";
    std::fs::write(
        dir.join(format!("{forged}.json")),
        format!(r#"{{"v":1,"id":"{forged}","createdMs":1700000000000,"kind":"open","url":"javascript:alert(1)"}}"#),
    )
    .unwrap();
    std::fs::write(dir.join("whatever.json"), b"{}").unwrap();
    std::fs::write(
        dir.join("1700000000000-0b6f6f4e-8a3b-4e0e-9c55-6f1f7c1f0b2b.json"),
        vec![b' '; 70 * 1024],
    )
    .unwrap();
    let drained = outbox::read_pending(group.path(), 1_700_000_000_100).unwrap();
    assert_eq!(drained.items.len(), 0);
    assert_eq!(drained.set_aside, 3);
    let expired = outbox::enqueue(
        group.path(),
        OutboxAction::Open {
            url: "https://old.example/".into(),
        },
        1_000,
    )
    .unwrap();
    let drained = outbox::read_pending(group.path(), 1_000 + outbox::ITEM_LIFETIME_MS + 1).unwrap();
    assert_eq!(drained.expired, 1);
    assert!(!dir.join(format!("{expired}.json")).exists());
}

#[test]
fn outbox_items_apply_once_across_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store(dir.path());
    let id = "1700000000000-0b6f6f4e-8a3b-4e0e-9c55-6f1f7c1f0b2a";
    assert!(!store.outbox_was_applied(id).unwrap());
    store.outbox_mark_applied(id, 1_700_000_000_000).unwrap();
    store.close().unwrap();
    let store = open_store(dir.path());
    assert!(store.outbox_was_applied(id).unwrap());
}

fn commit(tab_id: &str, navigation_id: u64, url: &str, title: &str) -> NavigationCommit {
    NavigationCommit {
        tab_id: tab_id.to_owned(),
        navigation_id,
        url: url.to_owned(),
        title: title.to_owned(),
        favicon_url: None,
        transition: Transition::Link,
        can_go_back: navigation_id > 1,
        can_go_forward: false,
        committed_ms: 2_000 + i64::try_from(navigation_id).unwrap(),
    }
}

fn visits(store: &Store) -> Vec<(String, String)> {
    store
        .history_page(None, "", 100)
        .unwrap()
        .into_iter()
        .map(|v| (v.url, v.title))
        .collect()
}

#[test]
fn a_commit_updates_the_tab_and_records_one_visit_however_often_it_repeats() {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store(dir.path());
    let tab = open_tab(&store, "https://start.example/", false);
    let mut first = commit(&tab, 1, "https://a.example/", "");
    first.favicon_url = Some("https://a.example/icon.png".into());
    let made = store.commit_navigation(first.clone()).unwrap();
    assert!(made.tab_changed);
    let visit = made.visit_id.unwrap();
    let again = store.commit_navigation(first.clone()).unwrap();
    assert!(!again.tab_changed);
    assert_eq!(again.revision, made.revision);
    assert_eq!(again.visit_id, Some(visit));
    let titled = store
        .commit_navigation(NavigationCommit {
            title: "  A page ".into(),
            ..first
        })
        .unwrap();
    assert!(titled.tab_changed);
    assert_eq!(titled.visit_id, Some(visit));
    assert_eq!(
        visits(&store),
        vec![("https://a.example/".into(), "A page".into())]
    );
    let shown = store
        .snapshot()
        .open
        .into_iter()
        .find(|t| t.id == tab)
        .unwrap();
    assert_eq!(shown.url, "https://a.example/");
    assert_eq!(shown.title, "A page");
    assert_eq!(
        shown.favicon_url.as_deref(),
        Some("https://a.example/icon.png")
    );

    let reload = store
        .commit_navigation(commit(&tab, 2, "https://a.example/", ""))
        .unwrap();
    assert_eq!(reload.visit_id, Some(visit));
    assert_eq!(visits(&store).len(), 1);
    let next = store
        .commit_navigation(commit(&tab, 3, "https://b.example/", "B"))
        .unwrap();
    assert_ne!(next.visit_id, Some(visit));
    assert!(next.navigation.can_go_back);
    assert_eq!(store.navigation_of(&tab), Some(next.navigation));
    assert_eq!(visits(&store).len(), 2);
}

#[test]
fn every_way_in_cleans_a_tab_title_and_group_name() {
    const HOSTILE: &str = " Pay\u{202E}\u{2028}now\u{2067} (3)\u{200F}\n";
    const CLEAN: &str = "Pay now (3)\u{200F}";
    let dir = tempfile::tempdir().unwrap();
    let store = open_store(dir.path());
    let request = OpenRequest {
        title: Some(HOSTILE.into()),
        ..OpenRequest::new("https://open.example/", TabOrigin::Sent)
    };
    store.apply(TabAction::Open { request }, 1).unwrap();
    let patched = open_tab(&store, "https://patch.example/", false);
    let patch = TabPatch {
        title: Some(HOSTILE.into()),
        ..TabPatch::default()
    };
    let update = TabAction::Update { id: patched, patch };
    assert!(!store.apply(update.clone(), 2).unwrap().delta.put.is_empty());
    assert!(store.apply(update, 3).unwrap().delta.put.is_empty());
    let visited = open_tab(&store, "https://start.example/", false);
    let visit = commit(&visited, 1, "https://commit.example/", HOSTILE);
    assert!(store.commit_navigation(visit.clone()).unwrap().tab_changed);
    assert!(!store.commit_navigation(visit).unwrap().tab_changed);
    let incoming = IncomingTab {
        key: "from-mac".into(),
        url: "https://received.example/".into(),
        title: HOSTILE.into(),
        from_device: None,
        sent_ms: 4,
        space_id: None,
    };
    store.receive_tabs(&[incoming], 4).unwrap();
    let shared = SharedTab {
        key: "shared".into(),
        url: "https://shared.example/".into(),
        title: HOSTILE.into(),
        space_id: None,
        selecting: false,
    };
    store.add_shared_tab(&shared, 5).unwrap();
    let group = store.create_tab_group(HOSTILE, &[visited], 6).unwrap();
    assert_eq!(group.name, CLEAN);
    assert!(!store.rename_tab_group(&group.id, HOSTILE).unwrap());
    assert_eq!(
        visits(&store),
        [("https://commit.example/".into(), CLEAN.into())]
    );
    store.flush().unwrap();
    store.close().unwrap();
    let titles: Vec<String> = open_store(dir.path())
        .snapshot()
        .open
        .into_iter()
        .map(|tab| tab.title)
        .collect();
    assert_eq!(titles, [CLEAN; 5]);
}

#[test]
fn private_restored_and_hostile_commits_leave_history_alone() {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store(dir.path());
    let private = open_tab(&store, "https://start.example/", true);
    let hidden = store
        .commit_navigation(commit(&private, 1, "https://secret.example/", "Secret"))
        .unwrap();
    assert!(hidden.tab_changed);
    assert_eq!(hidden.visit_id, None);
    assert!(
        store
            .snapshot()
            .privates
            .iter()
            .any(|t| t.url == "https://secret.example/")
    );

    let tab = open_tab(&store, "https://start.example/", false);
    let restored = store
        .commit_navigation(NavigationCommit {
            transition: Transition::Restored,
            ..commit(&tab, 1, "https://restored.example/", "R")
        })
        .unwrap();
    assert_eq!(restored.visit_id, None);
    let odd_icon = store
        .commit_navigation(NavigationCommit {
            favicon_url: Some("javascript:alert(1)".into()),
            ..commit(&tab, 2, "https://c.example/", "C")
        })
        .unwrap();
    assert!(odd_icon.visit_id.is_some());
    assert!(
        store
            .snapshot()
            .open
            .iter()
            .all(|t| t.favicon_url.as_deref() != Some("javascript:alert(1)"))
    );
    assert!(
        visits(&store)
            .iter()
            .all(|(url, _)| url != "https://secret.example/")
    );
    assert!(
        store
            .commit_navigation(commit("missingtab", 1, "https://x.example/", ""))
            .is_err()
    );
    assert!(store.commit_navigation(commit(&tab, 3, "", "")).is_err());
    assert!(
        store
            .commit_navigation(commit(&tab, 3, "https://x.example/\u{0}", ""))
            .is_err()
    );
    for n in 0..80u64 {
        let id = open_tab(&store, "https://many.example/", false);
        store
            .commit_navigation(commit(&id, n, "https://many.example/n", ""))
            .unwrap();
        store.apply(TabAction::Close { id }, 3_000).unwrap();
    }
    assert!(store.navigation_of(&tab).is_some());
}

#[test]
fn redelivery_after_close_and_archive_clear_does_not_reopen_a_received_tab() {
    let dir = tempfile::tempdir().unwrap();
    let action = || TabAction::Open {
        request: OpenRequest {
            received: Some(ardia_mobile_store::tabs::Received {
                key: "receipt-one".into(),
                from_device: None,
            }),
            ..OpenRequest::new("https://received.example/", TabOrigin::Sent)
        },
    };
    let store = open_store(dir.path());
    let id = store.apply(action(), 1000).unwrap().opened.unwrap().id;
    store.apply(TabAction::Close { id }, 2000).unwrap();
    store.apply(TabAction::ClearArchive, 3000).unwrap();
    store.checkpoint().unwrap();
    store.close().unwrap();
    let again = open_store(dir.path());
    assert!(again.apply(action(), 4000).unwrap().opened.is_none());
    again.close().unwrap();
}

#[test]
fn write_behind_commits_persist_after_flush_without_id_collisions() {
    let dir = tempfile::tempdir().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let capture = Arc::clone(&seen);
    let store = Store::open(
        dir.path(),
        true,
        Arc::new(move |event| capture.lock().push(event)),
    )
    .unwrap();
    let tab = open_tab(&store, "https://start.example/", false);
    let first = store
        .commit_navigation(commit(&tab, 1, "https://one.example/", ""))
        .unwrap();
    let id1 = first.visit_id.unwrap();
    let amended = store
        .commit_navigation(commit(&tab, 1, "https://one.example/final", "Final One"))
        .unwrap();
    assert_eq!(amended.visit_id, Some(id1));
    let direct = store
        .record_visit(&VisitInput {
            url: "https://direct.example/".into(),
            title: "Direct".into(),
            transition: Transition::Typed,
            space_id: None,
            visited_ms: 2500,
            is_private: false,
        })
        .unwrap()
        .unwrap();
    let second = store
        .commit_navigation(commit(&tab, 2, "https://two.example/", "Two"))
        .unwrap();
    let id2 = second.visit_id.unwrap();
    assert!(id1 < direct.id && direct.id < id2);
    assert!(seen.lock().iter().any(|e| matches!(
        e,
        StoreEvent::HistoryChanged {
            change: ardia_mobile_store::history::HistoryChange::Amended {
                visit,
                previous_url,
            }
        } if visit.id == id1 && visit.url == "https://one.example/final" && previous_url == "https://one.example/"
    )));
    store.flush().unwrap();
    store.close().unwrap();
    let reopened = open_store(dir.path());
    let persisted = visits(&reopened);
    assert_eq!(persisted.len(), 3);
    assert!(persisted.contains(&("https://one.example/final".into(), "Final One".into())));
    assert!(persisted.contains(&("https://direct.example/".into(), "Direct".into())));
    assert!(persisted.contains(&("https://two.example/".into(), "Two".into())));
    let third = reopened
        .commit_navigation(commit(&tab, 3, "https://three.example/", "Three"))
        .unwrap();
    assert!(third.visit_id.unwrap() > id2);
    reopened.close().unwrap();
}

#[test]
fn a_snapshot_never_pairs_new_spaces_with_the_revision_before_them() {
    struct StopReaders<'a>(&'a AtomicBool);

    impl Drop for StopReaders<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let store = open_store(dir.path());
    let spaces = |current: &str| TabSpaces {
        current: Some(current.to_owned()),
        default_id: Some("space-a".to_owned()),
        known: vec!["space-a".to_owned(), "space-b".to_owned()],
    };
    let start = store.revision();
    let done = AtomicBool::new(false);
    let check_snapshot = || {
        let snapshot = store.snapshot();
        let calls = snapshot.revision - start;
        let expected = if calls.is_multiple_of(2) {
            "space-b"
        } else {
            "space-a"
        };
        assert_eq!(
            snapshot.spaces.current.as_deref(),
            Some(expected),
            "after {calls} writes"
        );
        calls
    };
    store.set_spaces(spaces("space-a")).unwrap();
    std::thread::scope(|scope| {
        let done = &done;
        let _stop = StopReaders(done);
        for _ in 0..3 {
            let (ready, observed) = std::sync::mpsc::channel();
            scope.spawn(move || {
                assert_eq!(check_snapshot(), 1);
                ready.send(()).unwrap();
                while !done.load(Ordering::Acquire) {
                    check_snapshot();
                }
            });
            observed.recv().unwrap();
        }
        for call in 1..20_000_u32 {
            let current = if call.is_multiple_of(2) {
                "space-a"
            } else {
                "space-b"
            };
            store.set_spaces(spaces(current)).unwrap();
        }
    });
    assert_eq!(store.revision(), start + 20_000);
}
