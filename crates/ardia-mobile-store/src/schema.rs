use rusqlite::{Connection, TransactionBehavior};

use crate::error::{StoreError, StoreResult};

pub const SCHEMA_VERSION: i64 = 1;

const MIGRATIONS: &[&[&str]] = &[&[
    "CREATE TABLE tabs (id TEXT PRIMARY KEY NOT NULL, url TEXT NOT NULL, title TEXT NOT NULL, \
     created_ms INTEGER NOT NULL, last_active_ms INTEGER NOT NULL, archived_at_ms INTEGER, \
     position REAL NOT NULL, space_id TEXT, favicon_url TEXT, theme_color TEXT, snapshot_file TEXT, \
     origin TEXT NOT NULL, received_key TEXT, received_from_device TEXT, pinned_key TEXT) STRICT",
    "CREATE INDEX tabs_archived_at ON tabs(archived_at_ms)",
    "CREATE INDEX tabs_received_key ON tabs(received_key) WHERE received_key IS NOT NULL",
    "CREATE TABLE tab_state (id TEXT PRIMARY KEY NOT NULL REFERENCES tabs(id) ON DELETE CASCADE, \
     data BLOB NOT NULL) STRICT",
    "CREATE TABLE visits (id INTEGER PRIMARY KEY NOT NULL, url TEXT NOT NULL, title TEXT NOT NULL, \
     visited_ms INTEGER NOT NULL, space_id TEXT, transition TEXT NOT NULL) STRICT",
    "CREATE INDEX visits_url ON visits(url)",
    "CREATE INDEX visits_visited ON visits(visited_ms, id)",
    "CREATE INDEX visits_space_visited ON visits(space_id, visited_ms)",
    "CREATE TABLE settings (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL) STRICT",
    "CREATE TABLE bookmarks (id TEXT PRIMARY KEY NOT NULL, \
     parent_id TEXT REFERENCES bookmarks(id) ON DELETE CASCADE, space_id TEXT, \
     kind TEXT NOT NULL CHECK (kind IN ('folder', 'bookmark')), title TEXT NOT NULL, url TEXT, \
     position REAL NOT NULL, updated_ms INTEGER NOT NULL) STRICT",
    "CREATE INDEX bookmarks_parent ON bookmarks(space_id, parent_id, position)",
    "CREATE TABLE downloads (id TEXT PRIMARY KEY NOT NULL, source_url TEXT NOT NULL, \
     file_name TEXT NOT NULL, mime_type TEXT, expected_bytes INTEGER, \
     received_bytes INTEGER NOT NULL DEFAULT 0, state TEXT NOT NULL, failure TEXT, \
     started_ms INTEGER NOT NULL, finished_ms INTEGER) STRICT",
    "CREATE INDEX downloads_started ON downloads(started_ms)",
    "CREATE TABLE outbox_applied (id TEXT PRIMARY KEY NOT NULL, applied_ms INTEGER NOT NULL) STRICT",
    "CREATE TABLE meta (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL) STRICT",
]];

const COMPATIBLE: &[&str] = &[
    "CREATE INDEX IF NOT EXISTS visits_url_visited ON visits(url, visited_ms)",
    "DROP INDEX IF EXISTS visits_url",
    "CREATE TABLE IF NOT EXISTS received_tabs (id INTEGER PRIMARY KEY, receipt TEXT NOT NULL UNIQUE) STRICT",
    "CREATE TRIGGER IF NOT EXISTS received_tab_insert AFTER INSERT ON tabs \
     WHEN NEW.origin = 'sent' AND NEW.received_key IS NOT NULL BEGIN \
     INSERT OR IGNORE INTO received_tabs(receipt) VALUES (NEW.received_key); \
     DELETE FROM received_tabs WHERE id <= (SELECT MAX(id) FROM received_tabs) - 8192; END",
    "CREATE TABLE IF NOT EXISTS reading_list (url TEXT PRIMARY KEY NOT NULL, title TEXT NOT NULL, \
     added_ms INTEGER NOT NULL, read_ms INTEGER) STRICT",
    "CREATE INDEX IF NOT EXISTS reading_list_added ON reading_list(added_ms)",
    "CREATE TABLE IF NOT EXISTS hidden_elements (host TEXT NOT NULL, selector TEXT NOT NULL, \
     added_ms INTEGER NOT NULL, PRIMARY KEY (host, selector)) STRICT",
    "CREATE TABLE IF NOT EXISTS tab_groups (id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, \
     collapsed INTEGER NOT NULL, site TEXT, created_ms INTEGER NOT NULL) STRICT",
    "CREATE TABLE IF NOT EXISTS tab_group_members (tab_id TEXT PRIMARY KEY NOT NULL \
     REFERENCES tabs(id) ON DELETE CASCADE, group_id TEXT NOT NULL \
     REFERENCES tab_groups(id) ON DELETE CASCADE) STRICT",
    "CREATE INDEX IF NOT EXISTS tab_group_members_group ON tab_group_members(group_id)",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Migrated {
    pub from: i64,
    pub to: i64,
}

pub fn user_version(conn: &Connection) -> StoreResult<i64> {
    Ok(conn.query_row("PRAGMA user_version", [], |row| row.get(0))?)
}

pub fn migrate(conn: &mut Connection) -> StoreResult<Migrated> {
    let from = user_version(conn)?;
    if from > SCHEMA_VERSION {
        return Err(StoreError::NewerSchema {
            found: from,
            supported: SCHEMA_VERSION,
        });
    }
    if from == SCHEMA_VERSION {
        compatible(conn)?;
        return Ok(Migrated { from, to: from });
    }
    if from < 0 {
        return Err(StoreError::Corrupt);
    }
    if from == 0 {
        let pages: i64 = conn.query_row("PRAGMA page_count", [], |row| row.get(0))?;
        if pages == 0 {
            conn.execute_batch("PRAGMA auto_vacuum = INCREMENTAL")?;
        }
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let start = usize::try_from(from).map_err(|_| StoreError::Corrupt)?;
    for steps in MIGRATIONS.iter().skip(start) {
        for statement in *steps {
            tx.execute_batch(statement)?;
        }
    }
    tx.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION}"))?;
    tx.commit()?;
    compatible(conn)?;
    Ok(Migrated {
        from,
        to: SCHEMA_VERSION,
    })
}

fn compatible(conn: &mut Connection) -> StoreResult<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for statement in COMPATIBLE {
        tx.execute_batch(statement)?;
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_a_fresh_database_and_is_idempotent() {
        let mut conn = Connection::open_in_memory().unwrap();
        assert_eq!(
            migrate(&mut conn).unwrap(),
            Migrated {
                from: 0,
                to: SCHEMA_VERSION
            }
        );
        assert_eq!(
            migrate(&mut conn).unwrap(),
            Migrated {
                from: SCHEMA_VERSION,
                to: SCHEMA_VERSION
            }
        );
    }

    #[test]
    fn refuses_a_newer_schema_without_touching_it() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA user_version = 99").unwrap();
        assert_eq!(
            migrate(&mut conn),
            Err(StoreError::NewerSchema {
                found: 99,
                supported: SCHEMA_VERSION
            })
        );
        assert_eq!(user_version(&conn).unwrap(), 99);
    }

    fn visit_indexes(conn: &Connection) -> Vec<String> {
        let mut statement = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'index' AND tbl_name = 'visits' ORDER BY name")
            .unwrap();
        statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn write_as_an_older_build(conn: &mut Connection) {
        let tx = conn.transaction().unwrap();
        for statement in MIGRATIONS[0] {
            tx.execute_batch(statement).unwrap();
        }
        tx.execute_batch("PRAGMA user_version = 1").unwrap();
        tx.execute(
            "INSERT INTO visits (url, title, visited_ms, space_id, transition) VALUES (?1, 'A', 5, NULL, 'link')",
            ["https://a.example/"],
        )
        .unwrap();
        tx.commit().unwrap();
    }

    #[test]
    fn upgrades_a_store_an_older_build_wrote_without_a_version_bump() {
        let mut conn = Connection::open_in_memory().unwrap();
        write_as_an_older_build(&mut conn);
        assert!(visit_indexes(&conn).contains(&"visits_url".to_owned()));
        assert_eq!(migrate(&mut conn).unwrap(), Migrated { from: 1, to: 1 });
        let indexes = visit_indexes(&conn);
        assert!(indexes.contains(&"visits_url_visited".to_owned()));
        assert!(!indexes.contains(&"visits_url".to_owned()));
        assert_eq!(user_version(&conn).unwrap(), 1);
        let count: i64 = conn
            .query_row(
                "SELECT count(*) FROM visits WHERE url = 'https://a.example/'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn an_older_build_accepts_a_store_the_new_code_wrote() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        let shipped_version = 1;
        assert!(user_version(&conn).unwrap() <= shipped_version);
        conn.execute(
            "INSERT INTO visits (url, title, visited_ms, space_id, transition) VALUES (?1, 'B', 7, NULL, 'link')",
            ["https://b.example/"],
        )
        .unwrap();
        conn.execute("DELETE FROM visits WHERE url = ?1", ["https://b.example/"])
            .unwrap();
        let verdict: String = conn
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))
            .unwrap();
        assert_eq!(verdict, "ok");
        assert_eq!(migrate(&mut conn).unwrap(), Migrated { from: 1, to: 1 });
    }

    #[test]
    fn migration_count_matches_the_version() {
        assert_eq!(i64::try_from(MIGRATIONS.len()).unwrap(), SCHEMA_VERSION);
    }
}
