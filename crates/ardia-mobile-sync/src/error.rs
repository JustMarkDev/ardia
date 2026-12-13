use crate::folder::FolderError;
use crate::store::StoreError;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PhraseProblem {
    #[error("the phrase needs 24 words but has {0}")]
    WordCount(usize),
    #[error("word {0} of the phrase isn't on the list")]
    UnknownWord(usize),
    #[error("the phrase has a typo somewhere")]
    Checksum,
}

impl From<ardia_sync_core::PhraseError> for PhraseProblem {
    fn from(error: ardia_sync_core::PhraseError) -> Self {
        match error {
            ardia_sync_core::PhraseError::WordCount(n) => PhraseProblem::WordCount(n),
            ardia_sync_core::PhraseError::UnknownWord(at) => PhraseProblem::UnknownWord(at),
            ardia_sync_core::PhraseError::Checksum => PhraseProblem::Checksum,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SyncError {
    #[error("couldn't save sync data on this device")]
    CouldNotSave,
    #[error("that change was refused")]
    Refused,
    #[error("this sync session has ended")]
    Retired,
    #[error("sync is already running for this device")]
    EngineAlreadyRunning,
    #[error("sync data on this device can't be read right now")]
    StateUnavailable,
    #[error("sync data on this device can't be opened")]
    StateUnreadable,
    #[error("sync was cancelled")]
    Cancelled,
    #[error(transparent)]
    Phrase(#[from] PhraseProblem),
    #[error("the sync key material is invalid")]
    Keys,
    #[error("the device couldn't make random numbers")]
    Random,
    #[error("the sealed data didn't open")]
    Sealed,
    #[error(transparent)]
    Folder(#[from] FolderError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("sync failed: {0}")]
    Sync(String),
}

impl From<ardia_sync_core::Error> for SyncError {
    fn from(error: ardia_sync_core::Error) -> Self {
        match error {
            ardia_sync_core::Error::Random => SyncError::Random,
            ardia_sync_core::Error::Format | ardia_sync_core::Error::Authentication => {
                SyncError::Sealed
            }
        }
    }
}
