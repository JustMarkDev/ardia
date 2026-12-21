use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ardia_mobile_store::Store;
use ardia_mobile_store::legacy::{ImportOutcome, SETTLED_SHARES};
use rusqlite::{Connection, params};

const EXPO_V4: &str = "
    CREATE TABLE tabs (id TEXT PRIMARY KEY NOT NULL, url TEXT NOT NULL, title TEXT NOT NULL, created INTEGER NOT NULL,
      lastActive INTEGER NOT NULL, archivedAt INTEGER, position REAL NOT NULL, profileSyncId TEXT, faviconUrl TEXT,
      themeColorHex TEXT, snapshotFileName TEXT, origin TEXT NOT NULL, receivedKey TEXT, receivedFromDevice TEXT,
      pinnedKey TEXT);
    CREATE TABLE tab_state (id TEXT PRIMARY KEY NOT NULL, data BLOB NOT NULL);
    CREATE TABLE visits (id INTEGER PRIMARY KEY NOT NULL, url TEXT NOT NULL, title TEXT NOT NULL,
      visitedAt INTEGER NOT NULL, profileSyncId TEXT, transition TEXT NOT NULL);
    CREATE TABLE preferences (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL);
    CREATE TABLE share_add_acknowledgements (key TEXT PRIMARY KEY NOT NULL, acknowledgedAt INTEGER);
    PRAGMA user_version = 4;";

const LATER: i64 = 4_000_000_000_000;
const NEW_SHARE: &str = "4E5F6071-8293-44A5-B6C7-D8E9FA0B1C2D";
const BOOM: &str = "https://boom.example/";

fn expo_tab(
    expo: &Connection,
    id: &str,
    created: i64,
    archived: Option<i64>,
    received: Option<&str>,
) {
    let origin = if received.is_some() { "share" } else { "typed" };
    expo.execute(
        "INSERT INTO tabs (id, url, title, created, lastActive, archivedAt, position, origin, receivedKey) \
         VALUES (?1, ?2, 'Expo', ?3, ?3, ?4, 1.0, ?5, ?6)",
        params![
            id,
            format!("https://{}.example/", id.to_ascii_lowercase()),
            created,
            archived,
            origin,
            received
        ],
    )
    .unwrap();
}

fn expo_visit(expo: &Connection, url: &str, at: i64) {
    expo.execute(
        "INSERT INTO visits (url, title, visitedAt, profileSyncId, transition) VALUES (?1, 'V', ?2, NULL, 'link')",
        params![url, at],
    )
    .unwrap();
}

fn expo_preference(expo: &Connection, key: &str, value: &str) {
    expo.execute(
        "INSERT INTO preferences (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )
    .unwrap();
}

fn expo_profile(source: &Path) {
    let expo = Connection::open(source).unwrap();
    expo.execute_batch(EXPO_V4).unwrap();
    expo_tab(&expo, "OLD-1", 1, None, None);
    expo_tab(&expo, "OLD-2", 2, None, None);
    expo_tab(&expo, "ARCH-1", 3, Some(5), None);
    expo.execute("INSERT INTO tab_state VALUES ('OLD-1', x'0102')", [])
        .unwrap();
    expo_visit(&expo, "https://old-visit.example/", 10);
    expo_preference(&expo, "tabs.autoArchiveInterval", "day");
    expo_preference(&expo, "browsing.swipeNavigation", "edges");
}

fn open_store(dir: &Path) -> Store {
    Store::open(dir, true, Arc::new(|_| {})).unwrap()
}

fn native(dir: &Path) -> Connection {
    Connection::open(dir.join("browser.sqlite")).unwrap()
}

fn native_tabs(dir: &Path) -> Vec<(String, String)> {
    let conn = native(dir);
    let mut statement = conn
        .prepare("SELECT id, title FROM tabs ORDER BY id")
        .unwrap();
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn tab_ids(dir: &Path) -> Vec<String> {
    native_tabs(dir).into_iter().map(|(id, _)| id).collect()
}

fn native_visits(dir: &Path) -> Vec<String> {
    let conn = native(dir);
    let mut statement = conn.prepare("SELECT url FROM visits ORDER BY url").unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn native_setting(dir: &Path, key: &str) -> Option<String> {
    native(dir)
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )
        .ok()
}

fn family(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let path = e.unwrap().path();
            let bytes = fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect();
    files.sort();
    files
}

fn imported_then_closed(data: &Path, source: &Path) {
    let store = open_store(data);
    assert!(matches!(
        store.import_legacy(source, 100).unwrap(),
        ImportOutcome::Imported(_)
    ));
    store.close().unwrap();
}

fn forget_baseline_like_an_older_build(data: &Path) {
    native(data)
        .execute(
            "DELETE FROM meta WHERE key IN ('legacy.expo.baseline', 'legacy.expo.seen')",
            [],
        )
        .unwrap();
}

#[test]
fn expo_records_made_after_a_rollback_come_back_once_and_native_edits_win() {
    let data = tempfile::tempdir().unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let source = legacy.path().join("browser.db");
    expo_profile(&source);
    imported_then_closed(data.path(), &source);
    native(data.path())
        .execute_batch(
            "DELETE FROM tabs WHERE id = 'OLD-2';
             UPDATE tabs SET title = 'Mine' WHERE id = 'OLD-1';
             UPDATE settings SET value = 'disabled' WHERE key = 'browsing.swipeNavigation';
             INSERT INTO tabs (id, url, title, created_ms, last_active_ms, archived_at_ms, position, origin)
               VALUES ('NATIVE-1', 'https://native-tab.example/', 'Mine', 7, 7, NULL, 9.0, 'typed');
             INSERT INTO visits (url, title, visited_ms, space_id, transition)
               VALUES ('https://native-visit.example/', 'Mine', 20, NULL, 'typed');",
        )
        .unwrap();
    {
        let expo = Connection::open(&source).unwrap();
        expo.execute_batch(
            "UPDATE tabs SET title = 'Renamed in Expo' WHERE id = 'OLD-1';
             DELETE FROM tabs WHERE id = 'ARCH-1';",
        )
        .unwrap();
        expo_tab(&expo, "NEW-1", LATER, None, None);
        expo_tab(&expo, "NEW-2", LATER + 1, Some(LATER + 2), None);
        expo_tab(
            &expo,
            "SHARE-NEW",
            LATER + 3,
            None,
            Some(&format!("share-{NEW_SHARE}")),
        );
        expo.execute("INSERT INTO tab_state VALUES ('NEW-1', x'0303')", [])
            .unwrap();
        expo.execute(
            "INSERT OR REPLACE INTO tab_state VALUES ('OLD-1', x'0909')",
            [],
        )
        .unwrap();
        expo_visit(&expo, "https://after-rollback.example/", LATER);
        expo_preference(&expo, "tabs.autoArchiveInterval", "week");
        expo_preference(&expo, "browsing.swipeNavigation", "off");
    }
    let before = family(legacy.path());
    let store = open_store(data.path());
    let ImportOutcome::Imported(report) = store.import_legacy(&source, 200).unwrap() else {
        panic!("the records Expo made after the rollback were hidden");
    };
    assert_eq!(
        (
            report.tabs,
            report.archived,
            report.states,
            report.visits,
            report.settings
        ),
        (2, 1, 1, 1, 1)
    );
    assert_eq!(
        native_tabs(data.path()),
        [
            ("ARCH-1", "Expo"),
            ("NATIVE-1", "Mine"),
            ("NEW-1", "Expo"),
            ("NEW-2", "Expo"),
            ("OLD-1", "Mine"),
            ("SHARE-NEW", "Expo"),
        ]
        .map(|(id, title)| (id.to_owned(), title.to_owned()))
    );
    assert_eq!(store.load_tab_state("NEW-1").unwrap(), Some(vec![3, 3]));
    assert_eq!(store.load_tab_state("OLD-1").unwrap(), Some(vec![1, 2]));
    assert!(store.snapshot().open.iter().any(|tab| tab.id == "NEW-1"));
    assert_eq!(
        native_visits(data.path()),
        [
            "https://after-rollback.example/",
            "https://native-visit.example/",
            "https://old-visit.example/"
        ]
    );
    assert_eq!(
        native_setting(data.path(), "tabs.autoArchiveInterval").as_deref(),
        Some("week")
    );
    assert_eq!(
        native_setting(data.path(), "browsing.swipeNavigation").as_deref(),
        Some("disabled")
    );
    let settled: Vec<String> =
        serde_json::from_slice(&fs::read(data.path().join(SETTLED_SHARES)).unwrap()).unwrap();
    assert!(settled.contains(&NEW_SHARE.to_ascii_lowercase()));
    assert_eq!(
        store.import_legacy(&source, 300).unwrap(),
        ImportOutcome::AlreadyImported
    );
    assert_eq!(tab_ids(data.path()).len(), 6);
    assert_eq!(native_visits(data.path()).len(), 3);
    assert_eq!(family(legacy.path()), before);
    store.close().unwrap();

    native(data.path())
        .execute("DELETE FROM tabs WHERE id = 'NEW-1'", [])
        .unwrap();
    {
        let expo = Connection::open(&source).unwrap();
        expo_tab(&expo, "NEW-3", LATER + 10, None, None);
    }
    let store = open_store(data.path());
    let ImportOutcome::Imported(report) = store.import_legacy(&source, 400).unwrap() else {
        panic!("the second rollback was hidden");
    };
    assert_eq!(
        (report.tabs, report.archived, report.visits, report.settings),
        (1, 0, 0, 0)
    );
    assert_eq!(
        tab_ids(data.path()),
        ["ARCH-1", "NATIVE-1", "NEW-2", "NEW-3", "OLD-1", "SHARE-NEW"]
    );
    assert_eq!(native_visits(data.path()).len(), 3);
}

#[test]
fn an_import_from_before_baselines_recovers_only_what_followed_the_last_native_use() {
    let data = tempfile::tempdir().unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let source = legacy.path().join("browser.db");
    expo_profile(&source);
    imported_then_closed(data.path(), &source);
    forget_baseline_like_an_older_build(data.path());
    native(data.path())
        .execute_batch(&format!(
            "DELETE FROM tabs WHERE id = 'OLD-2';
             INSERT INTO visits (url, title, visited_ms, space_id, transition)
               VALUES ('https://native-visit.example/', 'Mine', {LATER}, NULL, 'typed');"
        ))
        .unwrap();
    {
        let expo = Connection::open(&source).unwrap();
        expo_tab(&expo, "BEFORE-NATIVE", LATER - 5, None, None);
        expo_tab(&expo, "NEW-1", LATER + 5, None, None);
        expo_visit(&expo, "https://before-native.example/", LATER - 5);
        expo_visit(&expo, "https://after-rollback.example/", LATER + 5);
        expo_preference(&expo, "tabs.autoArchiveInterval", "week");
    }
    let store = open_store(data.path());
    let ImportOutcome::Imported(report) = store.import_legacy(&source, 200).unwrap() else {
        panic!("the records Expo made after the rollback were hidden");
    };
    assert_eq!((report.tabs, report.visits, report.settings), (1, 1, 0));
    assert_eq!(tab_ids(data.path()), ["ARCH-1", "NEW-1", "OLD-1"]);
    assert_eq!(
        native_visits(data.path()),
        [
            "https://after-rollback.example/",
            "https://native-visit.example/",
            "https://old-visit.example/"
        ]
    );
    assert_eq!(
        native_setting(data.path(), "tabs.autoArchiveInterval").as_deref(),
        Some("day")
    );
    assert_eq!(
        store.import_legacy(&source, 300).unwrap(),
        ImportOutcome::AlreadyImported
    );
}

#[test]
fn an_interrupted_recovery_resumes_from_its_checkpoint_with_the_same_floor() {
    let data = tempfile::tempdir().unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let source = legacy.path().join("browser.db");
    expo_profile(&source);
    imported_then_closed(data.path(), &source);
    forget_baseline_like_an_older_build(data.path());
    native(data.path())
        .execute_batch(&format!(
            "INSERT INTO visits (url, title, visited_ms, space_id, transition)
               VALUES ('https://native-visit.example/', 'Mine', {LATER}, NULL, 'typed');
             CREATE TRIGGER interrupt_recovery BEFORE INSERT ON visits WHEN NEW.url = '{BOOM}'
               BEGIN SELECT RAISE(ABORT, 'killed'); END;"
        ))
        .unwrap();
    {
        let mut expo = Connection::open(&source).unwrap();
        let tx = expo.transaction().unwrap();
        for n in 0..600_i64 {
            let url = if n == 549 {
                BOOM.to_owned()
            } else {
                format!("https://expo-{n}.example/")
            };
            expo_visit(&tx, &url, LATER + 600 - n);
        }
        tx.commit().unwrap();
    }
    let before = family(legacy.path());
    {
        let store = open_store(data.path());
        assert!(store.import_legacy(&source, 200).is_err());
        store.close().unwrap();
    }
    let conn = native(data.path());
    conn.execute_batch("DROP TRIGGER interrupt_recovery")
        .unwrap();
    let committed: i64 = conn
        .query_row("SELECT count(*) FROM visits", [], |row| row.get(0))
        .unwrap();
    assert_eq!(committed, 2 + 500);
    drop(conn);
    {
        let store = open_store(data.path());
        assert!(
            store
                .import_legacy(&legacy.path().join("missing.db"), 250)
                .is_err()
        );
        store.close().unwrap();
    }
    let store = open_store(data.path());
    let ImportOutcome::Imported(report) = store.import_legacy(&source, 300).unwrap() else {
        panic!("the interrupted recovery did not finish");
    };
    assert_eq!(report.visits, 600);
    let urls = native_visits(data.path());
    let mut unique = urls.clone();
    unique.dedup();
    assert_eq!(urls.len(), 602);
    assert_eq!(unique.len(), 602);
    assert!(urls.iter().any(|url| url == "https://expo-599.example/"));
    assert_eq!(
        store.import_legacy(&source, 400).unwrap(),
        ImportOutcome::AlreadyImported
    );
    assert_eq!(native_visits(data.path()).len(), 602);
    assert_eq!(family(legacy.path()), before);
}

#[test]
fn a_rollback_to_a_newer_expo_schema_keeps_the_native_browser_running() {
    let data = tempfile::tempdir().unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let source = legacy.path().join("browser.db");
    expo_profile(&source);
    imported_then_closed(data.path(), &source);
    {
        let expo = Connection::open(&source).unwrap();
        expo_tab(&expo, "NEW-1", LATER, None, None);
        expo.execute_batch("PRAGMA user_version = 5").unwrap();
    }
    let store = open_store(data.path());
    for now in [200, 300] {
        assert_eq!(
            store.import_legacy(&source, now).unwrap(),
            ImportOutcome::AlreadyImported
        );
    }
    assert_eq!(tab_ids(data.path()), ["ARCH-1", "OLD-1", "OLD-2"]);
}

#[test]
fn an_expo_database_removed_after_the_import_changes_nothing() {
    let data = tempfile::tempdir().unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let source = legacy.path().join("browser.db");
    expo_profile(&source);
    imported_then_closed(data.path(), &source);
    fs::remove_file(&source).unwrap();
    let store = open_store(data.path());
    assert_eq!(
        store.import_legacy(&source, 200).unwrap(),
        ImportOutcome::AlreadyImported
    );
    assert_eq!(tab_ids(data.path()), ["ARCH-1", "OLD-1", "OLD-2"]);
}

#[test]
fn a_reset_after_recovery_does_not_restore_deleted_tabs_or_visits() {
    let data = tempfile::tempdir().unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let source = legacy.path().join("browser.db");
    expo_profile(&source);
    imported_then_closed(data.path(), &source);
    {
        let expo = Connection::open(&source).unwrap();
        expo_tab(&expo, "NEW-1", LATER, None, None);
        expo_visit(&expo, "https://recovered.example/", LATER);
    }
    imported_then_closed(data.path(), &source);
    for suffix in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(data.path().join(format!("browser.sqlite{suffix}")));
    }
    let store = open_store(data.path());
    assert_eq!(
        store.import_legacy(&source, 300).unwrap(),
        ImportOutcome::AlreadyImported
    );
    assert!(tab_ids(data.path()).is_empty());
    assert!(native_visits(data.path()).is_empty());
}

#[test]
fn a_closed_received_tab_is_not_reopened_by_expo() {
    let data = tempfile::tempdir().unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let source = legacy.path().join("browser.db");
    expo_profile(&source);
    imported_then_closed(data.path(), &source);
    native(data.path())
        .execute(
            "INSERT INTO received_tabs(receipt) VALUES ('closed-send')",
            [],
        )
        .unwrap();
    let expo = Connection::open(&source).unwrap();
    expo_tab(&expo, "REPLAY", LATER, None, Some("closed-send"));
    expo.execute("UPDATE tabs SET origin = 'sent' WHERE id = 'REPLAY'", [])
        .unwrap();
    drop(expo);
    let store = open_store(data.path());
    store.import_legacy(&source, 200).unwrap();
    assert!(!tab_ids(data.path()).iter().any(|id| id == "REPLAY"));
}

#[test]
fn an_expo_tab_created_no_later_than_the_newest_seen_one_still_comes_back() {
    let data = tempfile::tempdir().unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let source = legacy.path().join("browser.db");
    expo_profile(&source);
    imported_then_closed(data.path(), &source);
    native(data.path())
        .execute("DELETE FROM tabs WHERE id = 'OLD-2'", [])
        .unwrap();
    {
        let expo = Connection::open(&source).unwrap();
        expo_tab(&expo, "SAME-TIME", 3, None, None);
        expo_tab(&expo, "SKEWED", 0, None, None);
        expo.execute("INSERT INTO tab_state VALUES ('SKEWED', x'0404')", [])
            .unwrap();
    }
    let store = open_store(data.path());
    let ImportOutcome::Imported(report) = store.import_legacy(&source, 200).unwrap() else {
        panic!("tabs Expo made at or before the newest seen time were hidden");
    };
    assert_eq!((report.tabs, report.states), (2, 1));
    assert_eq!(
        tab_ids(data.path()),
        ["ARCH-1", "OLD-1", "SAME-TIME", "SKEWED"]
    );
    assert_eq!(store.load_tab_state("SKEWED").unwrap(), Some(vec![4, 4]));
    store.close().unwrap();
    native(data.path())
        .execute("DELETE FROM tabs WHERE id = 'SKEWED'", [])
        .unwrap();
    expo_tab(&Connection::open(&source).unwrap(), "THIRD", 1, None, None);
    let store = open_store(data.path());
    let ImportOutcome::Imported(report) = store.import_legacy(&source, 300).unwrap() else {
        panic!("the third Expo tab was hidden");
    };
    assert_eq!(report.tabs, 1);
    assert_eq!(
        tab_ids(data.path()),
        ["ARCH-1", "OLD-1", "SAME-TIME", "THIRD"]
    );
}

#[test]
fn same_tick_expo_write_with_unchanged_mtime_and_size_is_still_recovered() {
    let data = tempfile::tempdir().unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let source = legacy.path().join("browser.db");
    expo_profile(&source);
    let initial_meta = fs::symlink_metadata(&source).unwrap();
    let initial_mtime = initial_meta.modified().unwrap();
    let initial_len = initial_meta.len();
    imported_then_closed(data.path(), &source);
    {
        let expo = Connection::open(&source).unwrap();
        expo_tab(&expo, "SAME-TICK", LATER, None, None);
    }
    fs::File::options()
        .write(true)
        .open(&source)
        .unwrap()
        .set_modified(initial_mtime)
        .unwrap();
    assert_eq!(fs::symlink_metadata(&source).unwrap().len(), initial_len);
    let store = open_store(data.path());
    let ImportOutcome::Imported(report) = store.import_legacy(&source, 200).unwrap() else {
        panic!("same-tick Expo write was skipped as already imported");
    };
    assert_eq!(report.tabs, 1);
    assert!(tab_ids(data.path()).iter().any(|id| id == "SAME-TICK"));
}

#[test]
fn a_same_tick_commit_in_a_reused_wal_is_recovered() {
    let data = tempfile::tempdir().unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let source = legacy.path().join("browser.db");
    let wal = legacy.path().join("browser.db-wal");
    expo_profile(&source);
    let expo = Connection::open(&source).unwrap();
    expo.execute_batch("PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0;")
        .unwrap();
    for n in 0..8 {
        expo_visit(&expo, "https://first.example/", 20 + n);
    }
    expo.execute_batch("PRAGMA wal_checkpoint(RESTART)")
        .unwrap();
    expo_visit(&expo, "https://second.example/", 40);
    let before = fs::read(&wal).unwrap();
    let mtime = fs::metadata(&wal).unwrap().modified().unwrap();
    imported_then_closed(data.path(), &source);
    expo_tab(&expo, "WAL-TAB", LATER, None, None);
    fs::File::options()
        .write(true)
        .open(&wal)
        .unwrap()
        .set_modified(mtime)
        .unwrap();
    let after = fs::read(&wal).unwrap();
    assert_eq!(before.len(), after.len());
    assert_eq!(before.get(..32), after.get(..32));
    assert_ne!(before, after);
    let store = open_store(data.path());
    let result = store.import_legacy(&source, 200).unwrap();
    assert!(
        tab_ids(data.path()).iter().any(|id| id == "WAL-TAB"),
        "{result:?}"
    );
    assert_eq!(
        store.import_legacy(&source, 300).unwrap(),
        ImportOutcome::AlreadyImported
    );
}
