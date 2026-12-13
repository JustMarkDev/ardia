use std::sync::Arc;

use ardia_mobile_sync::companion::View;
use ardia_mobile_sync::engine::CachedSnapshot;
use ardia_mobile_sync::{
    ChainStatus, CycleOutcome, FolderError, HistoryRemoval, ReceivedTab, Snapshot, SyncError,
};

use crate::error::{CoreError, SyncCode};
use crate::omnibox::CustomEngine;
use crate::sync::SyncSession;

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SyncSearch {
    pub engine_id: String,
    pub custom_url: Option<String>,
    pub custom_engines: Vec<CustomEngine>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SyncView {
    pub devices: Vec<ardia_mobile_sync::companion::view::ViewDevice>,
    pub profiles: Vec<ardia_mobile_sync::companion::view::ViewProfile>,
    pub logins: Vec<ardia_mobile_sync::companion::logins::ViewLoginOwner>,
    pub logins_truncated: bool,
    pub search: Option<SyncSearch>,
    pub look: Option<ardia_mobile_sync::companion::view::ViewLook>,
}

impl From<View> for SyncView {
    fn from(view: View) -> Self {
        Self {
            devices: view.devices,
            profiles: view.profiles,
            logins: view.logins,
            logins_truncated: view.logins_truncated,
            search: view.search.map(|search| SyncSearch {
                engine_id: search.engine_id,
                custom_url: search.custom_url,
                custom_engines: search
                    .custom_engines
                    .into_iter()
                    .map(|engine| CustomEngine {
                        id: engine.id,
                        name: engine.name,
                        keyword: engine.keyword,
                        url: engine.url,
                    })
                    .collect(),
            }),
            look: view.look,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SyncSnapshot {
    pub view: SyncView,
    pub synced_at_ms: Option<i64>,
}

impl From<Snapshot> for SyncSnapshot {
    fn from(snapshot: Snapshot) -> Self {
        Self {
            view: snapshot.view.into(),
            synced_at_ms: snapshot.synced_at_ms,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
#[expect(clippy::large_enum_variant)]
pub enum CachedSyncView {
    Missing,
    Read { snapshot: SyncSnapshot },
    Unreadable,
}

impl From<CachedSnapshot> for CachedSyncView {
    fn from(cached: CachedSnapshot) -> Self {
        match cached {
            CachedSnapshot::Missing => Self::Missing,
            CachedSnapshot::Read(snapshot) => Self::Read {
                snapshot: (*snapshot).into(),
            },
            CachedSnapshot::Unreadable => Self::Unreadable,
        }
    }
}

#[derive(uniffi::Record)]
pub struct SyncStarted {
    pub session: Arc<SyncSession>,
    pub cached: CachedSyncView,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SyncCycle {
    pub status: ChainStatus,
    pub snapshot: Option<SyncSnapshot>,
    pub received: Vec<ReceivedTab>,
    pub history_removed: Vec<HistoryRemoval>,
    pub visits_due: Vec<String>,
    pub pending: u64,
    pub published: u64,
    pub changed: u64,
    pub chain_seen: bool,
}

impl From<CycleOutcome> for SyncCycle {
    fn from(outcome: CycleOutcome) -> Self {
        Self {
            status: outcome.status,
            snapshot: outcome.snapshot.map(SyncSnapshot::from),
            received: outcome.received,
            history_removed: outcome.history_removed,
            visits_due: outcome.visits_due,
            pending: outcome.pending,
            published: outcome.published,
            changed: outcome.changed,
            chain_seen: outcome.chain_seen,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SyncAttention {
    StateUnreadable,
    ChainMissing,
}

#[derive(Clone, uniffi::Record)]
pub struct SyncStart {
    pub device_id: String,
    pub entropy: Vec<u8>,
    pub folder_identity: String,
    pub chain_seen: bool,
}

impl std::fmt::Debug for SyncStart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyncStart")
            .field("device_id", &self.device_id)
            .field("entropy", &"<redacted>")
            .field("folder_identity", &self.folder_identity)
            .field("chain_seen", &self.chain_seen)
            .finish()
    }
}

impl From<SyncError> for CoreError {
    fn from(error: SyncError) -> Self {
        let code = match error {
            SyncError::Cancelled => return Self::Cancelled,
            SyncError::CouldNotSave | SyncError::Store(_) => SyncCode::CouldNotSave,
            SyncError::Refused => SyncCode::Refused,
            SyncError::Retired => SyncCode::Retired,
            SyncError::EngineAlreadyRunning => SyncCode::AlreadyRunning,
            SyncError::StateUnavailable => SyncCode::StateUnavailable,
            SyncError::StateUnreadable => SyncCode::StateUnreadable,
            SyncError::Phrase(_) => SyncCode::WrongPhrase,
            SyncError::Keys => SyncCode::BadKeys,
            SyncError::Random => SyncCode::NoRandom,
            SyncError::Sealed => SyncCode::Damaged,
            SyncError::Folder(FolderError::Missing) => SyncCode::FolderMissing,
            SyncError::Folder(FolderError::TimedOut) => SyncCode::FolderTimedOut,
            SyncError::Folder(FolderError::TooLarge) => SyncCode::FolderTooLarge,
            SyncError::Folder(FolderError::Exists | FolderError::Io(_)) => {
                SyncCode::FolderUnavailable
            }
            SyncError::Sync(_) => SyncCode::Failed,
        };
        Self::Sync { code }
    }
}
