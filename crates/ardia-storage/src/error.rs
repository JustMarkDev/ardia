use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io on {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("stored row in {table} is not valid JSON: {source}")]
    Body {
        table: &'static str,
        source: serde_json::Error,
    },
    #[error("legacy session is not a JSON object")]
    LegacyShape,
    #[error("legacy session is not valid JSON: {0}")]
    LegacyJson(serde_json::Error),
    #[error("session database failed its integrity check: {0}")]
    Integrity(String),
    #[error(
        "session database schema version {found} is newer than this build supports ({supported})"
    )]
    NewerSchema { found: i64, supported: i64 },
    #[error("backup {0} did not read back byte for byte")]
    BackupMismatch(PathBuf),
    #[error("imported database does not reproduce the legacy session")]
    ImportMismatch,
    #[error("checkpoint blocked by a reader after copying {moved} of {log} WAL frames")]
    CheckpointBusy { log: i64, moved: i64 },
    #[error("checkpoint left a write-ahead log behind at {0}")]
    WalLeftBehind(PathBuf),
    #[error("migration interrupted before {0}")]
    Interrupted(&'static str),
    #[error("session.json and its backup are both unreadable")]
    Unrecoverable,
    #[error("the storage writer stopped: {0}")]
    WriterStopped(String),
    #[error("timed out waiting for the storage writer")]
    FlushTimeout,
}

impl StorageError {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        StorageError::Io {
            path: path.into(),
            source,
        }
    }
}

pub type Result<T> = std::result::Result<T, StorageError>;
