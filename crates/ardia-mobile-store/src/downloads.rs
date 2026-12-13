use rusqlite::{Connection, Row, Transaction, params};

use ardia_omnibox::safety::{LONGEST_URL, clean_file_name, is_clean_id};

use crate::error::{StoreError, StoreResult};

pub const KEPT_FAILED_DOWNLOADS: u32 = 20;
const LONGEST_MIME: usize = 255;
const LONGEST_FAILURE: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DownloadState {
    Running,
    Finished,
    Failed,
    Cancelled,
}

impl DownloadState {
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Finished => "finished",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    #[must_use]
    pub fn from_key(key: &str) -> Self {
        match key {
            "running" => Self::Running,
            "finished" => Self::Finished,
            "cancelled" => Self::Cancelled,
            _ => Self::Failed,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadRecord {
    pub id: String,
    pub source_url: String,
    pub file_name: String,
    pub mime_type: Option<String>,
    pub expected_bytes: Option<i64>,
    pub received_bytes: i64,
    pub state: DownloadState,
    pub failure: Option<String>,
    pub started_ms: i64,
    pub finished_ms: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadCursor {
    pub started_ms: i64,
    pub id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadsChange {
    Put { record: DownloadRecord },
    Removed { ids: Vec<String> },
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<DownloadRecord> {
    Ok(DownloadRecord {
        id: row.get(0)?,
        source_url: row.get(1)?,
        file_name: row.get(2)?,
        mime_type: row.get(3)?,
        expected_bytes: row.get(4)?,
        received_bytes: row.get(5)?,
        state: DownloadState::from_key(&row.get::<_, String>(6)?),
        failure: row.get(7)?,
        started_ms: row.get(8)?,
        finished_ms: row.get(9)?,
    })
}

const COLUMNS: &str = "id, source_url, file_name, mime_type, expected_bytes, received_bytes, state, failure, started_ms, finished_ms";

fn short_code(text: Option<&str>, longest: usize) -> Option<String> {
    text.filter(|t| t.len() <= longest && t.chars().all(|c| c.is_ascii_graphic()))
        .map(str::to_owned)
}

pub fn put(tx: &Transaction<'_>, record: &DownloadRecord) -> StoreResult<DownloadRecord> {
    if !is_clean_id(&record.id) {
        return Err(StoreError::Invalid("download id"));
    }
    if record.source_url.len() > LONGEST_URL || record.source_url.chars().any(char::is_control) {
        return Err(StoreError::Invalid("download url"));
    }
    let clean = DownloadRecord {
        file_name: clean_file_name(&record.file_name),
        mime_type: short_code(record.mime_type.as_deref(), LONGEST_MIME),
        expected_bytes: record.expected_bytes.filter(|b| *b >= 0),
        received_bytes: record.received_bytes.max(0),
        failure: short_code(record.failure.as_deref(), LONGEST_FAILURE),
        ..record.clone()
    };
    tx.prepare_cached(&format!(
        "INSERT OR REPLACE INTO downloads ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)"
    ))?
    .execute(params![
        clean.id,
        clean.source_url,
        clean.file_name,
        clean.mime_type,
        clean.expected_bytes,
        clean.received_bytes,
        clean.state.key(),
        clean.failure,
        clean.started_ms,
        clean.finished_ms,
    ])?;
    tx.execute(
        "DELETE FROM downloads WHERE state = 'failed' AND id NOT IN \
         (SELECT id FROM downloads WHERE state = 'failed' ORDER BY started_ms DESC LIMIT ?1)",
        params![KEPT_FAILED_DOWNLOADS],
    )?;
    Ok(clean)
}

pub fn list(conn: &Connection, limit: u32) -> StoreResult<Vec<DownloadRecord>> {
    let mut statement = conn.prepare_cached(&format!(
        "SELECT {COLUMNS} FROM downloads ORDER BY started_ms DESC, id DESC LIMIT ?1"
    ))?;
    let rows = statement.query_map(params![limit.min(1000)], from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn page(
    conn: &Connection,
    before: Option<&DownloadCursor>,
    limit: u32,
) -> StoreResult<Vec<DownloadRecord>> {
    let limit = limit.min(1000);
    let Some(cursor) = before else {
        return list(conn, limit);
    };
    let mut statement = conn.prepare_cached(&format!(
        "SELECT {COLUMNS} FROM downloads WHERE started_ms < ?1 OR (started_ms = ?1 AND id < ?2) \
         ORDER BY started_ms DESC, id DESC LIMIT ?3"
    ))?;
    let rows = statement.query_map(params![cursor.started_ms, cursor.id, limit], from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn remove(tx: &Transaction<'_>, ids: &[String]) -> StoreResult<u64> {
    let mut removed = 0u64;
    for id in ids {
        let changed = tx
            .prepare_cached("DELETE FROM downloads WHERE id = ?1")?
            .execute(params![id])?;
        removed = removed.saturating_add(u64::try_from(changed).unwrap_or(0));
    }
    Ok(removed)
}

pub fn interrupt_running(tx: &Transaction<'_>, now_ms: i64) -> StoreResult<u64> {
    let changed = tx.execute(
        "UPDATE downloads SET state = 'failed', failure = 'interrupted', finished_ms = ?1 WHERE state = 'running'",
        params![now_ms],
    )?;
    Ok(u64::try_from(changed).unwrap_or(0))
}
