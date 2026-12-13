use crate::folder::write_atomically;
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LocalFile {
    State,
    Journal,
    Snapshot,
    Fresh,
}

impl LocalFile {
    pub fn name(self) -> &'static str {
        match self {
            LocalFile::State => "sync-state.nns",
            LocalFile::Journal => "sync-journal.nns",
            LocalFile::Snapshot => "sync-snapshot.nns",
            LocalFile::Fresh => "sync-fresh.json",
        }
    }

    pub fn seal_id(self) -> &'static str {
        match self {
            LocalFile::State => "state",
            LocalFile::Journal => "journal",
            LocalFile::Snapshot => "snapshot",
            LocalFile::Fresh => "fresh",
        }
    }

    pub fn aside_name(self, reason: &str) -> String {
        let name = self.name();
        let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        format!("{stem}.{reason}.nns")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StoreError {
    #[error("this device's sync files can't be read or written: {0}")]
    Io(String),
}

pub trait LocalStore: Send + Sync {
    fn read(&self, file: LocalFile) -> Result<Option<Vec<u8>>, StoreError>;
    fn write(&self, file: LocalFile, bytes: &[u8]) -> Result<(), StoreError>;
    fn remove(&self, file: LocalFile) -> Result<(), StoreError>;
    fn set_aside(&self, file: LocalFile, reason: &str) -> Result<(), StoreError>;
}

#[derive(Debug, Clone)]
pub struct FsStore {
    directory: PathBuf,
}

fn io(error: &std::io::Error) -> StoreError {
    StoreError::Io(error.kind().to_string())
}

impl FsStore {
    pub fn new(directory: impl Into<PathBuf>) -> FsStore {
        FsStore {
            directory: directory.into(),
        }
    }
}

impl LocalStore for FsStore {
    fn read(&self, file: LocalFile) -> Result<Option<Vec<u8>>, StoreError> {
        match std::fs::read(self.directory.join(file.name())) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io(&e)),
        }
    }

    fn write(&self, file: LocalFile, bytes: &[u8]) -> Result<(), StoreError> {
        std::fs::create_dir_all(&self.directory).map_err(|e| io(&e))?;
        write_atomically(&self.directory.join(file.name()), bytes).map_err(|e| io(&e))
    }

    fn remove(&self, file: LocalFile) -> Result<(), StoreError> {
        match std::fs::remove_file(self.directory.join(file.name())) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(io(&e)),
            _ => Ok(()),
        }
    }

    fn set_aside(&self, file: LocalFile, reason: &str) -> Result<(), StoreError> {
        if reason.is_empty()
            || !reason
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(StoreError::Io("that name can't be used".into()));
        }
        let from = self.directory.join(file.name());
        if !from.exists() {
            return Ok(());
        }
        let to = self.directory.join(file.aside_name(reason));
        std::fs::remove_file(&to).ok();
        std::fs::rename(from, to).map_err(|e| io(&e))
    }
}

#[derive(Debug, Default)]
pub struct MemoryStore {
    files: Mutex<BTreeMap<String, Vec<u8>>>,
    failing: Mutex<Vec<LocalFile>>,
    unreadable: Mutex<Vec<LocalFile>>,
}

impl MemoryStore {
    pub fn new() -> MemoryStore {
        MemoryStore::default()
    }

    pub fn fail_writes(&self, files: &[LocalFile]) {
        *self.failing.lock() = files.to_vec();
    }

    pub fn fail_reads(&self, files: &[LocalFile]) {
        *self.unreadable.lock() = files.to_vec();
    }

    pub fn raw(&self, name: &str) -> Option<Vec<u8>> {
        self.files.lock().get(name).cloned()
    }

    pub fn put_raw(&self, name: &str, bytes: &[u8]) {
        self.files.lock().insert(name.to_owned(), bytes.to_vec());
    }

    pub fn names(&self) -> Vec<String> {
        self.files.lock().keys().cloned().collect()
    }
}

impl LocalStore for MemoryStore {
    fn read(&self, file: LocalFile) -> Result<Option<Vec<u8>>, StoreError> {
        if self.unreadable.lock().contains(&file) {
            return Err(StoreError::Io("unreadable".into()));
        }
        Ok(self.files.lock().get(file.name()).cloned())
    }

    fn write(&self, file: LocalFile, bytes: &[u8]) -> Result<(), StoreError> {
        if self.failing.lock().contains(&file) {
            return Err(StoreError::Io("disk full".into()));
        }
        self.files
            .lock()
            .insert(file.name().to_owned(), bytes.to_vec());
        Ok(())
    }

    fn remove(&self, file: LocalFile) -> Result<(), StoreError> {
        self.files.lock().remove(file.name());
        Ok(())
    }

    fn set_aside(&self, file: LocalFile, reason: &str) -> Result<(), StoreError> {
        let mut files = self.files.lock();
        if let Some(bytes) = files.remove(file.name()) {
            files.insert(file.aside_name(reason), bytes);
        }
        Ok(())
    }
}
