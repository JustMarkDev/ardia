#![forbid(unsafe_code)]

pub mod cancel;
pub mod clock;
pub mod collate;
pub mod companion;
pub mod engine;
pub mod error;
pub mod folder;
pub mod host;
pub mod js;
pub mod keys;
pub mod store;
pub mod vault;

pub use cancel::{CancelToken, CycleTicket};
pub use engine::{
    AsyncSyncEngine, CachedSnapshot, CycleOutcome, EngineOptions, FolderCheck, HistoryRemoval,
    LocalBrowsing, LocalTabRecord, LocalVisitRecord, ReceivedTab, Snapshot, SyncEngine,
};
pub use error::{PhraseProblem, SyncError};
pub use folder::{FolderEntry, FolderError, FsFolder, MemoryFolder, SyncFolder};
pub use host::ChainStatus;
pub use keys::SyncKeys;
pub use store::{FsStore, LocalFile, LocalStore, MemoryStore, StoreError};
pub use vault::Limits;
