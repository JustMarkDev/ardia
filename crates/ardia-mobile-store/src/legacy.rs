use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::db::Database;
use crate::error::{StoreError, StoreResult};
use crate::rows;
use crate::settings::{read_meta, write_meta, write_setting};

use self::digest::{row_digest, source_fingerprint, written};
use self::files::{
    Copied, Entry, clear_staging, copy_family, entry, family_stamp, read_receipt, write_receipt,
    write_settled_shares,
};
use self::read::{Batch, baseline_of, open_source, read_batch, settled_shares};

mod digest;
mod files;
mod read;
mod recovery;

pub const EXPO_SCHEMA_VERSION: i64 = 4;
pub const IMPORT_MARKER: &str = "legacy.expo";
pub const IMPORTED_RECEIPT: &str = "LegacyExpo.imported";
pub const SHARE_KEY_PREFIX: &str = "share-";
pub const SETTLED_SHARES: &str = "LegacyExpo.shares.json";
const PROGRESS_MARKER: &str = "legacy.expo.progress";
const LEDGER_PREFIX: &str = "legacy.expo.ledger.";
const LEDGER_PATTERN: &str = "legacy.expo.ledger.*";
const STAGING_PREFIX: &str = "LegacyImport-";
const BASELINE_MARKER: &str = "legacy.expo.baseline";
const SEEN_MARKER: &str = "legacy.expo.seen";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImportBatches {
    pub rows: u32,
    pub bytes: usize,
}

pub const IMPORT_BATCHES: ImportBatches = ImportBatches {
    rows: 500,
    bytes: 16 * 1024 * 1024,
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportReport {
    pub tabs: u32,
    pub archived: u32,
    pub states: u32,
    pub visits: u32,
    pub settings: u32,
    pub skipped: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportOutcome {
    Imported(ImportReport),
    AlreadyImported,
    NothingToImport,
    Unreadable,
    Newer { found: i64 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Phase {
    #[default]
    Tabs,
    States,
    Visits,
    Preferences,
    Done,
}

impl Phase {
    fn next(self) -> Self {
        match self {
            Self::Tabs => Self::States,
            Self::States => Self::Visits,
            Self::Visits => Self::Preferences,
            Self::Preferences | Self::Done => Self::Done,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Baseline {
    created: i64,
    visit_id: i64,
    visited: i64,
    #[serde(default)]
    preferences: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tab_ids: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Progress {
    phase: Phase,
    after: Option<String>,
    report: ImportReport,
    source: Option<String>,
    batches: u32,
    since: Option<Baseline>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Kind {
    Tab,
    State,
    Visit,
    Setting,
}

impl Kind {
    fn table(self) -> (&'static str, &'static str) {
        match self {
            Self::Tab => ("tabs", "id"),
            Self::State => ("tab_state", "id"),
            Self::Visit => ("visits", "id"),
            Self::Setting => ("settings", "key"),
        }
    }

    fn bind(self, key: &str) -> Option<Value> {
        match self {
            Self::Visit => key.parse().ok().map(Value::Integer),
            Self::Tab | Self::State | Self::Setting => Some(Value::Text(key.to_owned())),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Written {
    kind: Kind,
    key: String,
    digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    prior: Option<String>,
}

fn write_batch(
    tx: &Transaction<'_>,
    batch: &Batch,
    report: &mut ImportReport,
    recovering: bool,
) -> StoreResult<Vec<Written>> {
    let mut ledger = Vec::new();
    match batch {
        Batch::Tabs(tabs) => {
            for tab in tabs {
                let shared = tab.received_key.as_deref().filter(|_| recovering);
                let exists: bool = tx
                    .prepare_cached(
                        "SELECT EXISTS (SELECT 1 FROM tabs WHERE id = ?1) \
                         OR EXISTS (SELECT 1 FROM tabs WHERE ?2 IS NOT NULL AND received_key = ?2) \
                         OR EXISTS (SELECT 1 FROM received_tabs WHERE receipt = ?2)",
                    )?
                    .query_row(params![tab.id, shared], |row| row.get(0))?;
                if exists {
                    report.skipped = report.skipped.saturating_add(1);
                    continue;
                }
                rows::put_tab(tx, tab)?;
                ledger.extend(written(tx, Kind::Tab, tab.id.clone())?);
                if tab.archived_at_ms.is_some() {
                    report.archived = report.archived.saturating_add(1);
                } else {
                    report.tabs = report.tabs.saturating_add(1);
                }
            }
        }
        Batch::States(states) => {
            for (id, data) in states {
                let wanted: bool = tx
                    .prepare_cached(
                        "SELECT EXISTS (SELECT 1 FROM tabs WHERE id = ?1) \
                         AND NOT EXISTS (SELECT 1 FROM tab_state WHERE id = ?1)",
                    )?
                    .query_row(params![id], |row| row.get(0))?;
                if wanted {
                    rows::save_state(tx, id, Some(data))?;
                    ledger.extend(written(tx, Kind::State, id.clone())?);
                    report.states = report.states.saturating_add(1);
                }
            }
        }
        Batch::Visits(visits) => {
            for (url, title, at, space, transition) in visits {
                tx.prepare_cached(
                    "INSERT INTO visits (url, title, visited_ms, space_id, transition) VALUES (?1, ?2, ?3, ?4, ?5)",
                )?
                .execute(params![url, title, at, space, transition.key()])?;
                ledger.extend(written(
                    tx,
                    Kind::Visit,
                    tx.last_insert_rowid().to_string(),
                )?);
                report.visits = report.visits.saturating_add(1);
            }
        }
        Batch::Preferences(preferences) => {
            for preference in preferences {
                let current: Option<String> = tx
                    .prepare_cached("SELECT value FROM settings WHERE key = ?1")?
                    .query_row(params![preference.key.key()], |row| row.get(0))
                    .optional()?;
                if current == preference.replaces {
                    write_setting(tx, preference.key, Some(&preference.value))?;
                    if let Some(mut entry) =
                        written(tx, Kind::Setting, preference.key.key().to_owned())?
                    {
                        entry.prior = current;
                        ledger.push(entry);
                    }
                    report.settings = report.settings.saturating_add(1);
                }
            }
        }
    }
    Ok(ledger)
}

fn progress_json(progress: &Progress) -> StoreResult<String> {
    serde_json::to_string(progress).map_err(|_| StoreError::Invalid("import progress"))
}

fn forget_progress(tx: &Transaction<'_>) -> StoreResult<()> {
    remove_meta(tx, PROGRESS_MARKER)?;
    tx.execute(
        "DELETE FROM meta WHERE key GLOB ?1",
        params![LEDGER_PATTERN],
    )?;
    Ok(())
}

fn ledger(tx: &Transaction<'_>) -> StoreResult<Vec<Written>> {
    let mut statement = tx.prepare("SELECT value FROM meta WHERE key GLOB ?1")?;
    let values = statement.query_map(params![LEDGER_PATTERN], |row| row.get::<_, String>(0))?;
    let mut entries = Vec::new();
    for value in values {
        if let Ok(batch) = serde_json::from_str::<Vec<Written>>(&value?) {
            entries.extend(batch);
        }
    }
    Ok(entries)
}

fn unchanged(tx: &Transaction<'_>, entry: &Written) -> StoreResult<bool> {
    Ok(row_digest(tx, entry.kind, &entry.key)?.as_deref() == Some(entry.digest.as_str()))
}

fn has_state(tx: &Transaction<'_>, id: &str) -> StoreResult<bool> {
    Ok(tx
        .prepare_cached("SELECT EXISTS (SELECT 1 FROM tab_state WHERE id = ?1)")?
        .query_row(params![id], |row| row.get(0))?)
}

fn undo_written(tx: &Transaction<'_>) -> StoreResult<()> {
    let entries = ledger(tx)?;
    for kind in [Kind::State, Kind::Visit, Kind::Setting, Kind::Tab] {
        for entry in entries.iter().filter(|entry| entry.kind == kind) {
            if !unchanged(tx, entry)? || (kind == Kind::Tab && has_state(tx, &entry.key)?) {
                continue;
            }
            if let (Kind::Setting, Some(prior)) = (kind, entry.prior.as_ref()) {
                tx.prepare_cached("UPDATE settings SET value = ?2 WHERE key = ?1")?
                    .execute(params![entry.key, prior])?;
                continue;
            }
            let (table, column) = kind.table();
            if let Some(bound) = kind.bind(&entry.key) {
                tx.prepare_cached(&format!("DELETE FROM {table} WHERE {column} = ?1"))?
                    .execute(params![bound])?;
            }
        }
    }
    forget_progress(tx)
}

fn resume_or_restart(
    db: &Database,
    source: String,
    since: Option<Baseline>,
) -> StoreResult<Progress> {
    let saved = db
        .read(|conn| read_meta(conn, PROGRESS_MARKER))?
        .map(|json| serde_json::from_str::<Progress>(&json).ok());
    if let Some(Some(saved)) = saved
        && saved.since == since
        && saved.source.as_ref().is_none_or(|seen| *seen == source)
    {
        return Ok(Progress {
            source: Some(source),
            ..saved
        });
    }
    db.write(move |tx| {
        undo_written(tx)?;
        let fresh = Progress {
            source: Some(source),
            since,
            ..Progress::default()
        };
        write_meta(tx, PROGRESS_MARKER, &progress_json(&fresh)?)?;
        Ok(fresh)
    })
}

fn stream(
    db: &Database,
    conn: &Connection,
    limits: ImportBatches,
    since: Option<Baseline>,
) -> StoreResult<ImportReport> {
    let mut progress = resume_or_restart(db, source_fingerprint(conn), since)?;
    while progress.phase != Phase::Done {
        let recovering = progress.since.is_some();
        let read = read_batch(
            conn,
            progress.phase,
            progress.after.as_deref(),
            limits,
            progress.since.as_ref(),
        );
        let mut next = progress.clone();
        let batch = if let Some(read) = read {
            next.report.skipped = next.report.skipped.saturating_add(read.skipped);
            if read.exhausted {
                next.phase = next.phase.next();
                next.after = None;
            } else {
                next.after = read.last;
            }
            Some(read.batch)
        } else {
            next.phase = next.phase.next();
            next.after = None;
            None
        };
        progress = db.write(move |tx| {
            if let Some(batch) = &batch {
                let ledger = write_batch(tx, batch, &mut next.report, recovering)?;
                if !ledger.is_empty() {
                    let json = serde_json::to_string(&ledger)
                        .map_err(|_| StoreError::Invalid("import ledger"))?;
                    write_meta(tx, &format!("{LEDGER_PREFIX}{}", next.batches), &json)?;
                    next.batches = next.batches.saturating_add(1);
                }
            }
            write_meta(tx, PROGRESS_MARKER, &progress_json(&next)?)?;
            Ok(next)
        })?;
    }
    Ok(progress.report)
}

fn remove_meta(tx: &Transaction<'_>, key: &str) -> StoreResult<()> {
    tx.execute("DELETE FROM meta WHERE key = ?1", params![key])?;
    Ok(())
}

fn report_json(report: &ImportReport) -> StoreResult<String> {
    serde_json::to_string(report).map_err(|_| StoreError::Invalid("import report"))
}

fn baseline_json(baseline: &Baseline) -> StoreResult<String> {
    serde_json::to_string(baseline).map_err(|_| StoreError::Invalid("import baseline"))
}

fn remember_in(
    tx: &Transaction<'_>,
    baseline: Option<&str>,
    stamp: Option<&str>,
) -> StoreResult<()> {
    if let Some(baseline) = baseline {
        write_meta(tx, BASELINE_MARKER, baseline)?;
    }
    if let Some(stamp) = stamp {
        write_meta(tx, SEEN_MARKER, stamp)?;
    }
    forget_progress(tx)
}

fn conclude(
    db: &Database,
    receipt: &Path,
    marker: &str,
    baseline: &Baseline,
    stamp: Option<String>,
) -> StoreResult<()> {
    let written = marker.to_owned();
    let baseline = baseline_json(baseline)?;
    db.write(move |tx| {
        write_meta(tx, IMPORT_MARKER, &written)?;
        remember_in(tx, Some(baseline.as_str()), stamp.as_deref())
    })?;
    write_receipt(receipt, marker);
    Ok(())
}

fn require_fresh_import(db: &Database) -> StoreResult<()> {
    if db.read(|conn| read_meta(conn, PROGRESS_MARKER))?.is_some() {
        return Err(StoreError::Invalid("interrupted Expo import"));
    }
    Ok(())
}

fn import_copy(
    db: &Database,
    source: &Path,
    staging: &Path,
    scratch: &Path,
    stamp: Option<String>,
) -> StoreResult<ImportOutcome> {
    let receipt = scratch.join(IMPORTED_RECEIPT);
    let opened = match copy_family(source, staging)? {
        Copied::Copy(copy) => open_source(&copy).map_err(StoreError::from),
        Copied::NotAFile => Err(StoreError::Corrupt),
    };
    let conn = match opened {
        Ok((_, found, _)) if found > EXPO_SCHEMA_VERSION => {
            return Ok(ImportOutcome::Newer { found });
        }
        Ok((_, ..=-1, _)) | Err(StoreError::Corrupt) => {
            require_fresh_import(db)?;
            return Ok(ImportOutcome::Unreadable);
        }
        Ok((conn, _, true)) => {
            require_fresh_import(db)?;
            conclude(db, &receipt, "empty", &baseline_of(&conn), stamp)?;
            return Ok(ImportOutcome::NothingToImport);
        }
        Ok((conn, _, false)) => conn,
        Err(error) => return Err(error),
    };
    let report = stream(db, &conn, IMPORT_BATCHES, None)?;
    write_settled_shares(scratch, &settled_shares(&conn))?;
    let baseline = baseline_of(&conn);
    drop(conn);
    conclude(db, &receipt, &report_json(&report)?, &baseline, stamp)?;
    Ok(ImportOutcome::Imported(report))
}

pub fn import(
    db: &Database,
    source: &Path,
    scratch: &Path,
    now_ms: i64,
) -> StoreResult<ImportOutcome> {
    let receipt = scratch.join(IMPORTED_RECEIPT);
    if let Some(marker) = db.read(|conn| read_meta(conn, IMPORT_MARKER))? {
        if !matches!(entry(&receipt), Ok(Entry::File)) {
            write_receipt(&receipt, &marker);
        }
        return recovery::revisit(db, source, scratch, now_ms);
    }
    if let Entry::File = entry(&receipt)? {
        let carried = read_receipt(&receipt);
        let reset = baseline_json(&Baseline {
            created: i64::MAX,
            visited: i64::MAX,
            visit_id: i64::MAX,
            preferences: None,
            tab_ids: None,
        })?;
        db.write(move |tx| {
            write_meta(tx, IMPORT_MARKER, &carried)?;
            write_meta(tx, BASELINE_MARKER, &reset)?;
            forget_progress(tx)
        })?;
        return recovery::revisit(db, source, scratch, now_ms);
    }
    if let Entry::Missing = entry(source)? {
        require_fresh_import(db)?;
        return Ok(ImportOutcome::NothingToImport);
    }
    let stamp = family_stamp(source);
    clear_staging(scratch);
    let staging = scratch.join(format!("{STAGING_PREFIX}{now_ms}"));
    let outcome = import_copy(db, source, &staging, scratch, stamp);
    let _ = fs::remove_dir_all(&staging);
    match outcome {
        Err(StoreError::Io(_)) if matches!(entry(source), Ok(Entry::Missing)) => {
            require_fresh_import(db)?;
            Ok(ImportOutcome::NothingToImport)
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use super::*;

    fn source_with_visits(path: &Path, count: i64) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE visits (id INTEGER PRIMARY KEY, url TEXT, title TEXT, visitedAt INTEGER, profileSyncId TEXT, transition TEXT);
             PRAGMA user_version = 2;",
        )
        .unwrap();
        for n in 1..=count {
            conn.execute(
                "INSERT INTO visits VALUES (?1, ?2, 'V', ?3, NULL, 'link')",
                params![n, format!("https://v{n}.example/"), n],
            )
            .unwrap();
        }
    }

    fn visit_count(db: &Database) -> i64 {
        db.read(|conn| Ok(conn.query_row("SELECT count(*) FROM visits", [], |row| row.get(0))?))
            .unwrap()
    }

    #[cfg(unix)]
    fn file_identity(meta: &fs::Metadata) -> u64 {
        use std::os::unix::fs::MetadataExt;
        meta.ino()
    }

    #[cfg(not(unix))]
    fn file_identity(_meta: &fs::Metadata) -> u64 {
        0
    }

    fn family_state(source: &Path) -> Vec<(String, Vec<u8>, u64, std::time::SystemTime)> {
        ["", "-wal", "-shm"]
            .iter()
            .map(|suffix| {
                let mut name = source.as_os_str().to_owned();
                name.push(suffix);
                let path = PathBuf::from(name);
                let meta = fs::metadata(&path).unwrap();
                (
                    (*suffix).to_owned(),
                    fs::read(&path).unwrap(),
                    file_identity(&meta),
                    meta.modified().unwrap(),
                )
            })
            .collect()
    }

    #[test]
    fn the_expo_database_and_its_wal_and_shm_are_never_changed() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("browser.db");
        let writer = Connection::open(&source).unwrap();
        writer
            .execute_batch("PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0;")
            .unwrap();
        writer
            .execute_batch(
                "CREATE TABLE visits (id INTEGER PRIMARY KEY, url TEXT, title TEXT, visitedAt INTEGER, profileSyncId TEXT, transition TEXT);
                 PRAGMA user_version = 2;
                 INSERT INTO visits VALUES (1, 'https://example.com/', 'In the WAL', 10, NULL, 'link');",
            )
            .unwrap();
        let before = family_state(&source);
        assert!(before.iter().all(|(_, bytes, _, _)| !bytes.is_empty()));
        let db = Database::open(&dir.path().join("store.sqlite"), false, Arc::new(|_| {})).unwrap();
        let scratch = dir.path().join("scratch");
        let ImportOutcome::Imported(report) = import(&db, &source, &scratch, 5).unwrap() else {
            panic!("expected the import to finish");
        };
        assert_eq!(report.visits, 1);
        assert_eq!(family_state(&source), before);
        assert_eq!(
            import(&db, &source, &scratch, 6).unwrap(),
            ImportOutcome::AlreadyImported
        );
        assert_eq!(family_state(&source), before);
        let mut names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("browser.db"))
            .collect();
        names.sort();
        assert_eq!(names, ["browser.db", "browser.db-shm", "browser.db-wal"]);
        drop(writer);
    }

    #[test]
    fn an_interrupted_import_resumes_from_its_checkpoint_without_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("browser.db");
        source_with_visits(&source, 7);
        let db = Database::open(&dir.path().join("store.sqlite"), false, Arc::new(|_| {})).unwrap();
        let (conn, _, _) = open_source(&source).unwrap();
        let small = ImportBatches { rows: 3, bytes: 1 };
        let first = read_batch(&conn, Phase::Visits, None, small, None).unwrap();
        assert!(!first.exhausted);
        let mut done = Progress {
            phase: Phase::Visits,
            after: first.last.clone(),
            report: ImportReport::default(),
            ..Progress::default()
        };
        db.write(move |tx| {
            write_batch(tx, &first.batch, &mut done.report, false)?;
            write_meta(tx, PROGRESS_MARKER, &progress_json(&done)?)
        })
        .unwrap();
        assert_eq!(visit_count(&db), 3);
        drop(conn);
        let scratch = dir.path().join("scratch");
        let ImportOutcome::Imported(report) = import(&db, &source, &scratch, 5).unwrap() else {
            panic!("expected the import to finish");
        };
        assert_eq!(report.visits, 7);
        assert_eq!(visit_count(&db), 7);
        assert!(
            db.read(|conn| crate::settings::read_meta(conn, PROGRESS_MARKER))
                .unwrap()
                .is_none()
        );
    }
}
