use std::fs;
use std::path::Path;
use std::sync::Arc;

use ardia_mobile_store::Store;
use ardia_mobile_store::legacy::{IMPORTED_RECEIPT, ImportOutcome, SETTLED_SHARES};
use rusqlite::{Connection, params};

const EXPO_MIGRATIONS: &[&[&str]] = &[
    &[
        "CREATE TABLE tabs (id TEXT PRIMARY KEY NOT NULL, url TEXT NOT NULL, title TEXT NOT NULL, created INTEGER NOT NULL, \
         lastActive INTEGER NOT NULL, archivedAt INTEGER, position REAL NOT NULL, profileSyncId TEXT, faviconUrl TEXT, \
         themeColorHex TEXT, snapshotFileName TEXT, origin TEXT NOT NULL, receivedKey TEXT, receivedFromDevice TEXT)",
        "CREATE INDEX tabs_archivedAt ON tabs(archivedAt)",
        "CREATE INDEX tabs_receivedKey ON tabs(receivedKey) WHERE receivedKey IS NOT NULL",
        "CREATE TABLE tab_state (id TEXT PRIMARY KEY NOT NULL, data BLOB NOT NULL)",
        "CREATE TABLE visits (id INTEGER PRIMARY KEY NOT NULL, url TEXT NOT NULL, title TEXT NOT NULL, visitedAt INTEGER NOT NULL, \
         profileSyncId TEXT, transition TEXT NOT NULL)",
        "CREATE INDEX visits_url ON visits(url)",
        "CREATE INDEX visits_visitedAt ON visits(visitedAt)",
        "CREATE INDEX visits_profile_visitedAt ON visits(profileSyncId, visitedAt)",
        "CREATE TABLE preferences (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL)",
    ],
    &["ALTER TABLE tabs ADD COLUMN pinnedKey TEXT"],
    &[
        "CREATE TABLE share_add_acknowledgements (key TEXT PRIMARY KEY NOT NULL)",
        "CREATE TRIGGER retain_share_add_acknowledgement AFTER DELETE ON tabs \
         WHEN OLD.origin = 'share' AND OLD.receivedKey GLOB 'share-*' BEGIN \
         INSERT OR IGNORE INTO share_add_acknowledgements (key) VALUES (OLD.receivedKey); END",
    ],
    &["ALTER TABLE share_add_acknowledgements ADD COLUMN acknowledgedAt INTEGER"],
];

const RECEIPTED: &str = "0B1C6E0A-7C55-4E4B-9C8F-1D7A1E0F3A11";
const ALREADY_A_TAB: &str = "2D3E4F50-6172-4384-95A6-B7C8D9EAFB0C";

fn expo_db(path: &Path, version: usize, wal: bool) -> Connection {
    let conn = Connection::open(path).unwrap();
    if wal {
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0;")
            .unwrap();
    }
    for step in &EXPO_MIGRATIONS[..version] {
        for statement in *step {
            conn.execute_batch(statement).unwrap();
        }
    }
    conn.execute_batch(&format!("PRAGMA user_version = {version}"))
        .unwrap();
    let pinned = version >= 2;
    let columns = "id, url, title, created, lastActive, archivedAt, position, profileSyncId, faviconUrl, \
                   themeColorHex, snapshotFileName, origin, receivedKey, receivedFromDevice";
    let insert = |id: &str,
                  url: &str,
                  archived: Option<i64>,
                  origin: &str,
                  received: Option<&str>| {
        if pinned {
            conn.execute(
                &format!("INSERT INTO tabs ({columns}, pinnedKey) VALUES (?1, ?2, 'T', 1, 2, ?3, 1.0, NULL, NULL, NULL, NULL, ?4, ?5, NULL, 'pin-1')"),
                params![id, url, archived, origin, received],
            )
        } else {
            conn.execute(
                &format!("INSERT INTO tabs ({columns}) VALUES (?1, ?2, 'T', 1, 2, ?3, 1.0, NULL, NULL, NULL, NULL, ?4, ?5, NULL)"),
                params![id, url, archived, origin, received],
            )
        }
        .unwrap();
    };
    insert("OPEN-1", "https://open.example/", None, "typed", None);
    insert(
        "ARCH-1",
        "https://archived.example/",
        Some(5),
        "typed",
        None,
    );
    if version >= 3 {
        insert(
            "SHARED-1",
            "https://shared.example/",
            None,
            "share",
            Some(&format!("share-{ALREADY_A_TAB}")),
        );
        insert(
            "SHARED-2",
            "https://closed.example/",
            None,
            "share",
            Some(&format!("share-{RECEIPTED}")),
        );
        conn.execute("DELETE FROM tabs WHERE id = 'SHARED-2'", [])
            .unwrap();
    }
    conn.execute("INSERT INTO tab_state VALUES ('OPEN-1', x'0102')", [])
        .unwrap();
    conn.execute(
        "INSERT INTO visits (url, title, visitedAt, profileSyncId, transition) VALUES ('https://open.example/', 'V', 10, NULL, 'link')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO preferences VALUES ('tabs.autoArchiveInterval', 'day')",
        [],
    )
    .unwrap();
    conn
}

fn store(dir: &Path) -> Store {
    Store::open(dir, true, Arc::new(|_| {})).unwrap()
}

fn tab_urls(dir: &Path) -> Vec<(String, Option<String>, Option<i64>)> {
    let conn = Connection::open(dir.join("browser.sqlite")).unwrap();
    let mut statement = conn
        .prepare("SELECT url, received_key, archived_at_ms FROM tabs ORDER BY url")
        .unwrap();
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn every_shipped_expo_schema_imports() {
    for version in 1..=4 {
        let data = tempfile::tempdir().unwrap();
        let legacy = tempfile::tempdir().unwrap();
        let source = legacy.path().join("browser.db");
        drop(expo_db(&source, version, false));
        let store = store(data.path());
        let outcome = store.import_legacy(&source, 100).unwrap();
        let ImportOutcome::Imported(report) = outcome else {
            panic!("version {version} was not imported: {outcome:?}");
        };
        let open = if version >= 3 { 2 } else { 1 };
        assert_eq!(report.tabs, open, "version {version}");
        assert_eq!(report.archived, 1, "version {version}");
        assert_eq!(report.states, 1, "version {version}");
        assert_eq!(report.visits, 1, "version {version}");
        assert_eq!(report.settings, 1, "version {version}");
        assert_eq!(
            store.import_legacy(&source, 101).unwrap(),
            ImportOutcome::AlreadyImported
        );
    }
}

#[test]
fn a_current_expo_profile_with_a_live_wal_imports_once_and_lists_its_settled_shares() {
    let data = tempfile::tempdir().unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let source = legacy.path().join("browser.db");
    let writer = expo_db(&source, 4, true);
    writer
        .execute(
            "INSERT INTO share_add_acknowledgements (key, acknowledgedAt) VALUES ('share-not-a-uuid', 1)",
            [],
        )
        .unwrap();
    assert!(legacy.path().join("browser.db-wal").exists());
    let before: Vec<_> = fs::read_dir(legacy.path())
        .unwrap()
        .map(|e| {
            let path = e.unwrap().path();
            (path.clone(), fs::read(&path).ok())
        })
        .collect();
    let store = store(data.path());
    let ImportOutcome::Imported(report) = store.import_legacy(&source, 100).unwrap() else {
        panic!("expected an import");
    };
    assert_eq!((report.tabs, report.archived), (2, 1));
    let tabs = tab_urls(data.path());
    let urls: Vec<&str> = tabs.iter().map(|t| t.0.as_str()).collect();
    assert_eq!(
        urls,
        [
            "https://archived.example/",
            "https://open.example/",
            "https://shared.example/"
        ]
    );
    let settled: Vec<String> =
        serde_json::from_slice(&fs::read(data.path().join(SETTLED_SHARES)).unwrap()).unwrap();
    assert_eq!(
        settled,
        [
            RECEIPTED.to_ascii_lowercase(),
            ALREADY_A_TAB.to_ascii_lowercase()
        ]
    );
    for (path, bytes) in before {
        assert_eq!(fs::read(&path).ok(), bytes, "{} changed", path.display());
    }
    drop(writer);
}

#[test]
fn a_newer_expo_schema_is_left_for_a_later_build_and_retried() {
    let data = tempfile::tempdir().unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let source = legacy.path().join("browser.db");
    let conn = expo_db(&source, 4, false);
    conn.execute_batch("PRAGMA user_version = 5").unwrap();
    drop(conn);
    let store = store(data.path());
    assert_eq!(
        store.import_legacy(&source, 100).unwrap(),
        ImportOutcome::Newer { found: 5 }
    );
    assert_eq!(
        store.import_legacy(&source, 101).unwrap(),
        ImportOutcome::Newer { found: 5 }
    );
    assert!(!data.path().join(IMPORTED_RECEIPT).exists());
}

#[test]
fn a_store_reset_after_the_import_does_not_bring_the_old_tabs_back() {
    let data = tempfile::tempdir().unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let source = legacy.path().join("browser.db");
    drop(expo_db(&source, 4, false));
    {
        let store = store(data.path());
        assert!(matches!(
            store.import_legacy(&source, 100).unwrap(),
            ImportOutcome::Imported(_)
        ));
        store.close().unwrap();
    }
    for suffix in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(data.path().join(format!("browser.sqlite{suffix}")));
    }
    let store = store(data.path());
    assert_eq!(
        store.import_legacy(&source, 200).unwrap(),
        ImportOutcome::AlreadyImported
    );
    assert!(store.snapshot().open.is_empty());
}

#[cfg(unix)]
#[test]
fn a_symlinked_expo_database_is_not_followed() {
    let data = tempfile::tempdir().unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let elsewhere = legacy.path().join("elsewhere.db");
    drop(expo_db(&elsewhere, 4, false));
    let source = legacy.path().join("browser.db");
    std::os::unix::fs::symlink(&elsewhere, &source).unwrap();
    let store = store(data.path());
    assert_eq!(
        store.import_legacy(&source, 100).unwrap(),
        ImportOutcome::Unreadable
    );
    assert!(store.snapshot().open.is_empty());
}

#[test]
fn a_fresh_install_has_nothing_to_import_and_keeps_checking() {
    let data = tempfile::tempdir().unwrap();
    let store = store(data.path());
    let missing = data.path().join("nowhere").join("browser.db");
    assert_eq!(
        store.import_legacy(&missing, 100).unwrap(),
        ImportOutcome::NothingToImport
    );
    assert!(!data.path().join(IMPORTED_RECEIPT).exists());
    assert!(fs::read_dir(data.path()).unwrap().all(|e| {
        !e.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("LegacyImport-")
    }));
}

#[test]
fn a_staging_copy_left_by_a_killed_import_is_cleared() {
    let data = tempfile::tempdir().unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let source = legacy.path().join("browser.db");
    drop(expo_db(&source, 4, false));
    let stale = data.path().join("LegacyImport-5");
    fs::create_dir_all(&stale).unwrap();
    fs::write(stale.join("browser.db-wal"), b"stale").unwrap();
    let store = store(data.path());
    assert!(matches!(
        store.import_legacy(&source, 100).unwrap(),
        ImportOutcome::Imported(_)
    ));
    assert!(!stale.exists());
}

const BOOM: &str = "https://boom.example/";

fn add_expo_visits(source: &Path, count: i64) {
    let conn = Connection::open(source).unwrap();
    for n in 0..count {
        let url = if n == count - 50 {
            BOOM.to_owned()
        } else {
            format!("https://old-{n}.example/")
        };
        conn.execute(
            "INSERT INTO visits (url, title, visitedAt, profileSyncId, transition) VALUES (?1, 'Old', ?2, NULL, 'link')",
            params![url, 100 + n],
        )
        .unwrap();
    }
}

fn native(dir: &Path) -> Connection {
    Connection::open(dir.join("browser.sqlite")).unwrap()
}

fn import_interrupted_after_the_first_history_batch(data: &Path, source: &Path) {
    store(data).close().unwrap();
    native(data)
        .execute_batch(&format!(
            "CREATE TRIGGER interrupt_import BEFORE INSERT ON visits WHEN NEW.url = '{BOOM}' \
             BEGIN SELECT RAISE(ABORT, 'killed'); END"
        ))
        .unwrap();
    {
        let store = store(data);
        assert!(store.import_legacy(source, 100).is_err());
        store.close().unwrap();
    }
    let conn = native(data);
    conn.execute_batch("DROP TRIGGER interrupt_import").unwrap();
    let committed: i64 = conn
        .query_row("SELECT count(*) FROM visits", [], |row| row.get(0))
        .unwrap();
    assert_eq!(committed, 500);
    conn.execute(
        "INSERT INTO visits (url, title, visited_ms, space_id, transition) VALUES ('https://native-only.example/', 'Mine', 50000, NULL, 'typed')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO tabs (id, url, title, created_ms, last_active_ms, archived_at_ms, position, origin) \
         VALUES ('NATIVE-1', 'https://native-tab.example/', 'Mine', 1, 1, NULL, 9.0, 'typed')",
        [],
    )
    .unwrap();
}

fn native_visit_urls(dir: &Path) -> Vec<String> {
    let conn = native(dir);
    let mut statement = conn.prepare("SELECT url FROM visits ORDER BY url").unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn family(dir: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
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

#[test]
fn an_interrupted_import_resumes_against_an_unchanged_expo_profile_without_duplicates() {
    let data = tempfile::tempdir().unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let source = legacy.path().join("browser.db");
    drop(expo_db(&source, 4, false));
    add_expo_visits(&source, 600);
    import_interrupted_after_the_first_history_batch(data.path(), &source);
    let before = family(legacy.path());
    let store = store(data.path());
    let saved = legacy.path().join("saved.db");
    std::fs::rename(&source, &saved).unwrap();
    assert!(store.import_legacy(&source, 150).is_err());
    std::fs::write(&source, b"temporarily unreadable").unwrap();
    assert!(store.import_legacy(&source, 160).is_err());
    std::fs::rename(&saved, &source).unwrap();
    let ImportOutcome::Imported(report) = store.import_legacy(&source, 200).unwrap() else {
        panic!("expected the import to finish");
    };
    assert_eq!(report.visits, 601);
    let urls = native_visit_urls(data.path());
    assert_eq!(urls.len(), 602);
    let mut unique = urls.clone();
    unique.dedup();
    assert_eq!(unique.len(), 602);
    assert!(urls.iter().any(|u| u == "https://native-only.example/"));
    assert_eq!(family(legacy.path()), before);
}

#[test]
fn an_interrupted_import_restarts_cleanly_when_the_expo_profile_changed_after_a_rollback() {
    let data = tempfile::tempdir().unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let source = legacy.path().join("browser.db");
    drop(expo_db(&source, 4, false));
    add_expo_visits(&source, 600);
    import_interrupted_after_the_first_history_batch(data.path(), &source);
    {
        let expo = Connection::open(&source).unwrap();
        expo.execute_batch(
            "DELETE FROM visits;
             INSERT INTO visits (url, title, visitedAt, profileSyncId, transition) VALUES ('https://after-rollback.example/', 'New', 90000, NULL, 'typed');
             DELETE FROM tabs WHERE id = 'ARCH-1';",
        )
        .unwrap();
        let reused: i64 = expo
            .query_row("SELECT id FROM visits", [], |row| row.get(0))
            .unwrap();
        assert_eq!(reused, 1);
    }
    native(data.path())
        .execute_batch(
            "UPDATE visits SET url = 'https://reused-id.example/' WHERE id = 1;
             UPDATE tabs SET title = 'Renamed here' WHERE id = 'SHARED-1';",
        )
        .unwrap();
    let before = family(legacy.path());
    let store = store(data.path());
    let ImportOutcome::Imported(report) = store.import_legacy(&source, 200).unwrap() else {
        panic!("expected the import to finish");
    };
    assert_eq!(report.visits, 1);
    assert_eq!((report.tabs, report.archived), (1, 0));
    assert_eq!(
        native_visit_urls(data.path()),
        [
            "https://after-rollback.example/",
            "https://native-only.example/",
            "https://reused-id.example/"
        ]
    );
    let urls: Vec<String> = tab_urls(data.path()).into_iter().map(|t| t.0).collect();
    assert_eq!(
        urls,
        [
            "https://native-tab.example/",
            "https://open.example/",
            "https://shared.example/"
        ]
    );
    assert_eq!(
        store.import_legacy(&source, 300).unwrap(),
        ImportOutcome::AlreadyImported
    );
    assert_eq!(family(legacy.path()), before);
}
