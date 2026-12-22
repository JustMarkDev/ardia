use std::io;

use rusqlite::{ErrorCode, ffi};

#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
pub enum StoreError {
    #[error("the database is busy")]
    Busy,
    #[error("the disk is full")]
    Full,
    #[error("the database is damaged")]
    Corrupt,
    #[error("the database was written by a newer version ({found} > {supported})")]
    NewerSchema { found: i64, supported: i64 },
    #[error("protected data is unavailable while the device is locked")]
    ProtectedDataUnavailable,
    #[error("file error {0:?}")]
    Io(io::ErrorKind),
    #[error("sqlite error {0}")]
    Sqlite(i32),
    #[error("invalid {0}")]
    Invalid(&'static str),
    #[error("{field} is over {limit} bytes")]
    TooLarge { field: &'static str, limit: u64 },
    #[error("the outbox already holds {limit} items")]
    OutboxFull { limit: u64 },
    #[error("the store is closed")]
    Closed,
    #[error("a store step panicked")]
    Panicked,
}

const UNUSABLE_VALUE: i32 = -1;

impl StoreError {
    #[must_use]
    pub fn can_never_succeed(&self) -> bool {
        match self {
            Self::Invalid(_)
            | Self::TooLarge { .. }
            | Self::Panicked
            | Self::Sqlite(UNUSABLE_VALUE) => true,
            Self::Sqlite(code) => matches!(
                code & 0xff,
                ffi::SQLITE_CONSTRAINT
                    | ffi::SQLITE_MISMATCH
                    | ffi::SQLITE_TOOBIG
                    | ffi::SQLITE_RANGE
            ),
            _ => false,
        }
    }
}

pub type StoreResult<T> = Result<T, StoreError>;

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        match error {
            rusqlite::Error::SqliteFailure(failure, _) => match failure.code {
                ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked => Self::Busy,
                ErrorCode::DiskFull => Self::Full,
                ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase => Self::Corrupt,
                ErrorCode::PermissionDenied | ErrorCode::AuthorizationForStatementDenied => {
                    Self::ProtectedDataUnavailable
                }
                ErrorCode::CannotOpen => Self::Io(io::ErrorKind::NotFound),
                ErrorCode::SystemIoFailure => Self::Io(io::ErrorKind::Other),
                _ => Self::Sqlite(failure.extended_code.get()),
            },
            rusqlite::Error::QueryReturnedNoRows => Self::Invalid("row"),
            rusqlite::Error::FromSqlConversionFailure(..)
            | rusqlite::Error::InvalidColumnType(..)
            | rusqlite::Error::IntegralValueOutOfRange(..) => Self::Corrupt,
            _ => Self::Sqlite(UNUSABLE_VALUE),
        }
    }
}

impl From<ardia_browsing_core::settings::SettingError> for StoreError {
    fn from(error: ardia_browsing_core::settings::SettingError) -> Self {
        Self::Invalid(error.label())
    }
}

impl From<io::Error> for StoreError {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::PermissionDenied => Self::ProtectedDataUnavailable,
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Self::Full,
            kind => Self::Io(kind),
        }
    }
}
