use std::sync::Arc;

use ardia_mobile_sync::{FolderEntry, FolderError, FsFolder, FsStore, LocalFile, StoreError};

use crate::core::checked_dir;
use crate::error::CoreResult;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum SyncFolderError {
    #[error("missing")]
    Missing,
    #[error("timed out")]
    TimedOut,
    #[error("too large")]
    TooLarge,
    #[error("exists")]
    Exists,
    #[error("unavailable")]
    Unavailable,
    #[error("unexpected")]
    Unexpected,
}

impl From<uniffi::UnexpectedUniFFICallbackError> for SyncFolderError {
    fn from(_: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Unexpected
    }
}

impl From<SyncFolderError> for FolderError {
    fn from(error: SyncFolderError) -> Self {
        match error {
            SyncFolderError::Missing => Self::Missing,
            SyncFolderError::TimedOut => Self::TimedOut,
            SyncFolderError::TooLarge => Self::TooLarge,
            SyncFolderError::Exists => Self::Exists,
            SyncFolderError::Unavailable => Self::Io("unavailable".to_owned()),
            SyncFolderError::Unexpected => Self::Io("unexpected".to_owned()),
        }
    }
}

impl From<FolderError> for SyncFolderError {
    fn from(error: FolderError) -> Self {
        match error {
            FolderError::Missing => Self::Missing,
            FolderError::TimedOut => Self::TimedOut,
            FolderError::TooLarge => Self::TooLarge,
            FolderError::Exists => Self::Exists,
            FolderError::Io(_) => Self::Unavailable,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum LocalStoreError {
    #[error("unavailable")]
    Unavailable,
    #[error("unexpected")]
    Unexpected,
}

impl From<uniffi::UnexpectedUniFFICallbackError> for LocalStoreError {
    fn from(_: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Unexpected
    }
}

impl From<LocalStoreError> for StoreError {
    fn from(error: LocalStoreError) -> Self {
        match error {
            LocalStoreError::Unavailable => Self::Io("unavailable".to_owned()),
            LocalStoreError::Unexpected => Self::Io("unexpected".to_owned()),
        }
    }
}

impl From<StoreError> for LocalStoreError {
    fn from(_: StoreError) -> Self {
        Self::Unavailable
    }
}

#[uniffi::export(rust, foreign)]
pub trait SyncFolder: Send + Sync {
    fn list(&self, path: String) -> Result<Vec<FolderEntry>, SyncFolderError>;
    fn read(&self, path: String, max_bytes: u64) -> Result<Vec<u8>, SyncFolderError>;
    fn write(&self, path: String, bytes: Vec<u8>) -> Result<(), SyncFolderError>;
    fn create_directory(&self, path: String) -> Result<(), SyncFolderError>;
    fn remove(&self, path: String) -> Result<(), SyncFolderError>;
    fn start_download(&self, path: String);
}

#[uniffi::export(rust, foreign)]
pub trait LocalStore: Send + Sync {
    fn read(&self, file: LocalFile) -> Result<Option<Vec<u8>>, LocalStoreError>;
    fn write(&self, file: LocalFile, bytes: Vec<u8>) -> Result<(), LocalStoreError>;
    fn remove(&self, file: LocalFile) -> Result<(), LocalStoreError>;
    fn set_aside(&self, file: LocalFile, reason: String) -> Result<(), LocalStoreError>;
}

pub(crate) struct FolderBridge(pub(crate) Arc<dyn SyncFolder>);

impl ardia_mobile_sync::SyncFolder for FolderBridge {
    fn list(&self, path: &str) -> Result<Vec<FolderEntry>, FolderError> {
        Ok(self.0.list(path.to_owned())?)
    }

    fn read(&self, path: &str, max_bytes: u64) -> Result<Vec<u8>, FolderError> {
        let bytes = self.0.read(path.to_owned(), max_bytes)?;
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max_bytes {
            return Err(FolderError::TooLarge);
        }
        Ok(bytes)
    }

    fn write(&self, path: &str, bytes: &[u8]) -> Result<(), FolderError> {
        Ok(self.0.write(path.to_owned(), bytes.to_vec())?)
    }

    fn create_directory(&self, path: &str) -> Result<(), FolderError> {
        Ok(self.0.create_directory(path.to_owned())?)
    }

    fn remove(&self, path: &str) -> Result<(), FolderError> {
        Ok(self.0.remove(path.to_owned())?)
    }

    fn start_download(&self, path: &str) {
        self.0.start_download(path.to_owned());
    }
}
pub(crate) struct StoreBridge(pub(crate) Arc<dyn LocalStore>);

impl ardia_mobile_sync::LocalStore for StoreBridge {
    fn read(&self, file: LocalFile) -> Result<Option<Vec<u8>>, StoreError> {
        Ok(self.0.read(file)?)
    }

    fn write(&self, file: LocalFile, bytes: &[u8]) -> Result<(), StoreError> {
        Ok(self.0.write(file, bytes.to_vec())?)
    }

    fn remove(&self, file: LocalFile) -> Result<(), StoreError> {
        Ok(self.0.remove(file)?)
    }

    fn set_aside(&self, file: LocalFile, reason: &str) -> Result<(), StoreError> {
        Ok(self.0.set_aside(file, reason.to_owned())?)
    }
}

struct PlainFolder(FsFolder);

impl SyncFolder for PlainFolder {
    fn list(&self, path: String) -> Result<Vec<FolderEntry>, SyncFolderError> {
        Ok(ardia_mobile_sync::SyncFolder::list(&self.0, &path)?)
    }

    fn read(&self, path: String, max_bytes: u64) -> Result<Vec<u8>, SyncFolderError> {
        Ok(ardia_mobile_sync::SyncFolder::read(
            &self.0, &path, max_bytes,
        )?)
    }

    fn write(&self, path: String, bytes: Vec<u8>) -> Result<(), SyncFolderError> {
        Ok(ardia_mobile_sync::SyncFolder::write(
            &self.0, &path, &bytes,
        )?)
    }

    fn create_directory(&self, path: String) -> Result<(), SyncFolderError> {
        Ok(ardia_mobile_sync::SyncFolder::create_directory(
            &self.0, &path,
        )?)
    }

    fn remove(&self, path: String) -> Result<(), SyncFolderError> {
        Ok(ardia_mobile_sync::SyncFolder::remove(&self.0, &path)?)
    }

    fn start_download(&self, path: String) {
        ardia_mobile_sync::SyncFolder::start_download(&self.0, &path);
    }
}

struct PlainStore(FsStore);

impl LocalStore for PlainStore {
    fn read(&self, file: LocalFile) -> Result<Option<Vec<u8>>, LocalStoreError> {
        Ok(ardia_mobile_sync::LocalStore::read(&self.0, file)?)
    }

    fn write(&self, file: LocalFile, bytes: Vec<u8>) -> Result<(), LocalStoreError> {
        Ok(ardia_mobile_sync::LocalStore::write(&self.0, file, &bytes)?)
    }

    fn remove(&self, file: LocalFile) -> Result<(), LocalStoreError> {
        Ok(ardia_mobile_sync::LocalStore::remove(&self.0, file)?)
    }

    fn set_aside(&self, file: LocalFile, reason: String) -> Result<(), LocalStoreError> {
        Ok(ardia_mobile_sync::LocalStore::set_aside(
            &self.0, file, &reason,
        )?)
    }
}

#[uniffi::export]
pub fn sync_folder_at(directory: String) -> CoreResult<Arc<dyn SyncFolder>> {
    let path = checked_dir(&directory, "sync folder")?;
    Ok(Arc::new(PlainFolder(FsFolder::new(path))))
}

#[uniffi::export]
pub fn sync_store_at(directory: String) -> CoreResult<Arc<dyn LocalStore>> {
    let path = checked_dir(&directory, "sync store")?;
    Ok(Arc::new(PlainStore(FsStore::new(path))))
}
