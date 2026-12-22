use ardia_mobile_store::StoreError;
use ardia_omnibox::safety::UrlRefusal;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum InvalidReason {
    Empty,
    TooLong,
    ControlCharacters,
    BlockedScheme,
    UnsupportedScheme,
    MissingHost,
    Malformed,
    InternalPageFromOutside,
    NotAllowed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum StorageCode {
    Busy,
    Full,
    Corrupt,
    NewerSchema,
    ProtectedDataUnavailable,
    Io,
    ChangeDropped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SyncCode {
    CouldNotSave,
    Refused,
    Retired,
    AlreadyRunning,
    StateUnavailable,
    StateUnreadable,
    WrongPhrase,
    BadKeys,
    NoRandom,
    Damaged,
    FolderMissing,
    FolderTimedOut,
    FolderTooLarge,
    FolderUnavailable,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum CoreError {
    #[error("invalid {field}")]
    InvalidInput {
        field: String,
        reason: InvalidReason,
    },
    #[error("{field} is over {limit} bytes")]
    TooLarge { field: String, limit: u64 },
    #[error("the outbox already holds {limit} items")]
    OutboxFull { limit: u64 },
    #[error("storage {code:?}")]
    Storage { code: StorageCode },
    #[error("sync {code:?}")]
    Sync { code: SyncCode },
    #[error("cancelled")]
    Cancelled,
    #[error("the core is closed")]
    Closed,
    #[error("internal error {code}")]
    Internal { code: String },
}

impl CoreError {
    pub(crate) fn invalid(field: &str, reason: InvalidReason) -> Self {
        Self::InvalidInput {
            field: field.to_owned(),
            reason,
        }
    }

    pub(crate) fn internal(code: &str) -> Self {
        Self::Internal {
            code: code.to_owned(),
        }
    }

    pub(crate) fn storage_code(&self) -> Option<StorageCode> {
        match self {
            Self::Storage { code } => Some(*code),
            _ => None,
        }
    }
}

impl From<StoreError> for CoreError {
    fn from(error: StoreError) -> Self {
        let storage = |code| Self::Storage { code };
        match error {
            StoreError::Busy => storage(StorageCode::Busy),
            StoreError::Full => storage(StorageCode::Full),
            StoreError::Corrupt => storage(StorageCode::Corrupt),
            StoreError::NewerSchema { .. } => storage(StorageCode::NewerSchema),
            StoreError::ProtectedDataUnavailable => storage(StorageCode::ProtectedDataUnavailable),
            StoreError::Io(_) | StoreError::Sqlite(_) => storage(StorageCode::Io),
            StoreError::Invalid(field) => Self::invalid(field, InvalidReason::NotAllowed),
            StoreError::TooLarge { field, limit } => Self::TooLarge {
                field: field.to_owned(),
                limit,
            },
            StoreError::OutboxFull { limit } => Self::OutboxFull { limit },
            StoreError::Closed => Self::Closed,
            StoreError::Panicked => Self::internal("store-panic"),
        }
    }
}

impl From<UrlRefusal> for CoreError {
    fn from(refusal: UrlRefusal) -> Self {
        let reason = match refusal {
            UrlRefusal::Empty => InvalidReason::Empty,
            UrlRefusal::TooLong { limit } => {
                return Self::TooLarge {
                    field: "url".to_owned(),
                    limit: u64::try_from(limit).unwrap_or(u64::MAX),
                };
            }
            UrlRefusal::ControlCharacters => InvalidReason::ControlCharacters,
            UrlRefusal::BlockedScheme { .. } => InvalidReason::BlockedScheme,
            UrlRefusal::UnsupportedScheme => InvalidReason::UnsupportedScheme,
            UrlRefusal::MissingHost => InvalidReason::MissingHost,
            UrlRefusal::Malformed => InvalidReason::Malformed,
            UrlRefusal::InternalPageFromOutside => InvalidReason::InternalPageFromOutside,
        };
        Self::invalid("url", reason)
    }
}

pub type CoreResult<T> = Result<T, CoreError>;
