use crate::error::{Result, StorageError};
use rusqlite::{Connection, ErrorCode, OptionalExtension, TransactionBehavior};

pub const SCHEMA_VERSION: i64 = 1;

const MIGRATIONS: [&str; 1] = [r#"
CREATE TABLE slots (
    name TEXT PRIMARY KEY,
    position INTEGER NOT NULL,
    kind TEXT NOT NULL,
    explicit INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE meta (
    key TEXT PRIMARY KEY REFERENCES slots(name) ON DELETE CASCADE,
    body TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE profiles (
    key TEXT PRIMARY KEY,
    position INTEGER NOT NULL,
    body TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE windows (
    key TEXT PRIMARY KEY,
    position INTEGER NOT NULL,
    profile_id TEXT,
    body TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE tabs (
    key TEXT PRIMARY KEY,
    position INTEGER NOT NULL,
    window_id TEXT,
    profile_id TEXT,
    body TEXT NOT NULL
) WITHOUT ROWID;
CREATE INDEX tabs_by_space ON tabs(window_id, profile_id, position);
CREATE TABLE groups (
    key TEXT PRIMARY KEY,
    position INTEGER NOT NULL,
    window_id TEXT,
    profile_id TEXT,
    body TEXT NOT NULL
) WITHOUT ROWID;
CREATE INDEX groups_by_space ON groups(window_id, profile_id, position);
CREATE TABLE splits (
    key TEXT PRIMARY KEY,
    position INTEGER NOT NULL,
    window_id TEXT,
    profile_id TEXT,
    body TEXT NOT NULL
) WITHOUT ROWID;
CREATE INDEX splits_by_space ON splits(window_id, profile_id, position);
CREATE TABLE writer (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    applied_seq INTEGER NOT NULL
);
INSERT INTO writer (id, applied_seq) VALUES (1, 0);
"#];

pub fn configure(conn: &Connection) -> Result<()> {
    let mode: String =
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(StorageError::Integrity(format!(
            "journal_mode stayed {mode}"
        )));
    }
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(())
}

pub fn migrate(conn: &mut Connection) -> Result<i64> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS schema_version (version INTEGER NOT NULL)")?;
    let found: i64 = conn
        .query_row("SELECT MAX(version) FROM schema_version", [], |row| {
            row.get::<_, Option<i64>>(0)
        })
        .optional()?
        .flatten()
        .unwrap_or(0);
    if found > SCHEMA_VERSION {
        return Err(StorageError::NewerSchema {
            found,
            supported: SCHEMA_VERSION,
        });
    }
    let start = usize::try_from(found).unwrap_or(0);
    if start >= MIGRATIONS.len() {
        return Ok(found);
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(start) {
        tx.execute_batch(sql)?;
        let version = i64::try_from(index + 1).unwrap_or(SCHEMA_VERSION);
        tx.execute("DELETE FROM schema_version", [])?;
        tx.execute(
            "INSERT INTO schema_version (version) VALUES (?1)",
            [version],
        )?;
    }
    tx.commit()?;
    Ok(SCHEMA_VERSION)
}

const REQUIRED_TABLES: [&str; 9] = [
    "schema_version",
    "slots",
    "meta",
    "profiles",
    "windows",
    "tabs",
    "groups",
    "splits",
    "writer",
];

pub fn initialized(conn: &Connection) -> Result<()> {
    let names: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'table'")?
        .query_map([], |row| row.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    let missing: Vec<&str> = REQUIRED_TABLES
        .iter()
        .copied()
        .filter(|table| !names.iter().any(|name| name == table))
        .collect();
    if !missing.is_empty() {
        return Err(StorageError::Integrity(format!(
            "existing database is missing {}",
            missing.join(", ")
        )));
    }
    let writer: i64 = conn.query_row("SELECT COUNT(*) FROM writer WHERE id = 1", [], |row| {
        row.get(0)
    })?;
    if writer != 1 {
        return Err(StorageError::Integrity(
            "existing database has no writer row".to_owned(),
        ));
    }
    Ok(())
}

pub fn verify(conn: &Connection) -> Result<()> {
    let mut stmt = conn.prepare("PRAGMA quick_check")?;
    let problems: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<std::result::Result<_, _>>()?;
    match problems.as_slice() {
        [only] if only == "ok" => Ok(()),
        _ => Err(StorageError::Integrity(problems.join("; "))),
    }
}

pub fn corrupt(error: &StorageError) -> bool {
    match error {
        StorageError::Integrity(_) => true,
        StorageError::Sqlite(rusqlite::Error::SqliteFailure(failure, _)) => matches!(
            failure.code,
            ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase
        ),
        StorageError::Body { .. } => true,
        _ => false,
    }
}
