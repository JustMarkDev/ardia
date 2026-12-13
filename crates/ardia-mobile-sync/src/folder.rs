use parking_lot::Mutex;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderEntry {
    pub name: String,
    pub directory: bool,
    pub size: u64,
    pub modified_ms: Option<i64>,
    pub downloaded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FolderError {
    #[error("that item isn't in the sync folder")]
    Missing,
    #[error("the sync folder didn't answer in time")]
    TimedOut,
    #[error("that sync file is larger than Ardia reads")]
    TooLarge,
    #[error("that item is already in the sync folder")]
    Exists,
    #[error("the sync folder can't be used: {0}")]
    Io(String),
}

pub trait SyncFolder: Send + Sync {
    fn list(&self, path: &str) -> Result<Vec<FolderEntry>, FolderError>;
    fn read(&self, path: &str, max_bytes: u64) -> Result<Vec<u8>, FolderError>;
    fn write(&self, path: &str, bytes: &[u8]) -> Result<(), FolderError>;
    fn create_directory(&self, path: &str) -> Result<(), FolderError>;
    fn remove(&self, path: &str) -> Result<(), FolderError>;
    fn start_download(&self, _path: &str) {}
}

fn checked(path: &str) -> Result<Vec<&str>, FolderError> {
    if path.is_empty() {
        return Ok(Vec::new());
    }
    let parts: Vec<&str> = path.split('/').collect();
    if parts
        .iter()
        .any(|p| p.is_empty() || *p == "." || *p == ".." || p.contains('\\') || p.contains('\0'))
    {
        return Err(FolderError::Io("that path leaves the sync folder".into()));
    }
    Ok(parts)
}

fn parent_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

#[derive(Debug, Clone)]
struct MemoryFile {
    bytes: Vec<u8>,
    modified_ms: i64,
    downloaded: bool,
}

#[derive(Debug, Default)]
struct MemoryTree {
    directories: BTreeSet<String>,
    files: BTreeMap<String, MemoryFile>,
    placeholders: BTreeSet<String>,
    downloads: Vec<String>,
}

#[derive(Debug, Default)]
pub struct MemoryFolder {
    tree: Mutex<MemoryTree>,
}

impl MemoryFolder {
    pub fn new() -> MemoryFolder {
        MemoryFolder::default()
    }

    pub fn put(&self, path: &str, bytes: &[u8], modified_ms: i64, downloaded: bool) {
        let mut tree = self.tree.lock();
        let mut at = parent_of(path);
        while !at.is_empty() {
            tree.directories.insert(at.to_owned());
            at = parent_of(at);
        }
        tree.files.insert(
            path.to_owned(),
            MemoryFile {
                bytes: bytes.to_vec(),
                modified_ms,
                downloaded,
            },
        );
    }

    pub fn put_placeholder(&self, path: &str) {
        self.tree.lock().placeholders.insert(path.to_owned());
    }

    pub fn file(&self, path: &str) -> Option<Vec<u8>> {
        self.tree.lock().files.get(path).map(|f| f.bytes.clone())
    }

    pub fn files(&self) -> Vec<String> {
        self.tree.lock().files.keys().cloned().collect()
    }

    pub fn downloads(&self) -> Vec<String> {
        self.tree.lock().downloads.clone()
    }
}

impl SyncFolder for MemoryFolder {
    fn list(&self, path: &str) -> Result<Vec<FolderEntry>, FolderError> {
        checked(path)?;
        let tree = self.tree.lock();
        if !path.is_empty() && !tree.directories.contains(path) {
            return Err(FolderError::Missing);
        }
        let mut out = Vec::new();
        for dir in tree.directories.iter().filter(|d| parent_of(d) == path) {
            out.push(FolderEntry {
                name: dir.rsplit('/').next().unwrap_or_default().to_owned(),
                directory: true,
                size: 0,
                modified_ms: None,
                downloaded: true,
            });
        }
        for (name, file) in tree.files.iter().filter(|(f, _)| parent_of(f) == path) {
            out.push(FolderEntry {
                name: name.rsplit('/').next().unwrap_or_default().to_owned(),
                directory: false,
                size: file.bytes.len() as u64,
                modified_ms: Some(file.modified_ms),
                downloaded: file.downloaded,
            });
        }
        for name in tree.placeholders.iter().filter(|f| parent_of(f) == path) {
            out.push(FolderEntry {
                name: name.rsplit('/').next().unwrap_or_default().to_owned(),
                directory: false,
                size: 0,
                modified_ms: None,
                downloaded: false,
            });
        }
        Ok(out)
    }

    fn read(&self, path: &str, max_bytes: u64) -> Result<Vec<u8>, FolderError> {
        checked(path)?;
        let tree = self.tree.lock();
        let file = tree.files.get(path).ok_or(FolderError::Missing)?;
        if file.bytes.len() as u64 > max_bytes {
            return Err(FolderError::TooLarge);
        }
        Ok(file.bytes.clone())
    }

    fn write(&self, path: &str, bytes: &[u8]) -> Result<(), FolderError> {
        checked(path)?;
        let mut tree = self.tree.lock();
        let parent = parent_of(path);
        if !parent.is_empty() && !tree.directories.contains(parent) {
            return Err(FolderError::Missing);
        }
        tree.files.insert(
            path.to_owned(),
            MemoryFile {
                bytes: bytes.to_vec(),
                modified_ms: 0,
                downloaded: true,
            },
        );
        Ok(())
    }

    fn create_directory(&self, path: &str) -> Result<(), FolderError> {
        checked(path)?;
        let mut tree = self.tree.lock();
        let parent = parent_of(path);
        if !parent.is_empty() && !tree.directories.contains(parent) {
            return Err(FolderError::Missing);
        }
        if !tree.directories.insert(path.to_owned()) {
            return Err(FolderError::Exists);
        }
        Ok(())
    }

    fn remove(&self, path: &str) -> Result<(), FolderError> {
        checked(path)?;
        let mut tree = self.tree.lock();
        let prefix = format!("{path}/");
        let had = tree.files.remove(path).is_some() | tree.directories.remove(path);
        tree.files.retain(|k, _| !k.starts_with(&prefix));
        tree.directories.retain(|k| !k.starts_with(&prefix));
        tree.placeholders.retain(|k| !k.starts_with(&prefix));
        if had {
            Ok(())
        } else {
            Err(FolderError::Missing)
        }
    }

    fn start_download(&self, path: &str) {
        self.tree.lock().downloads.push(path.to_owned());
    }
}

#[derive(Debug, Clone)]
pub struct FsFolder {
    root: PathBuf,
}

fn io(error: &std::io::Error) -> FolderError {
    match error.kind() {
        std::io::ErrorKind::NotFound => FolderError::Missing,
        std::io::ErrorKind::AlreadyExists => FolderError::Exists,
        std::io::ErrorKind::TimedOut => FolderError::TimedOut,
        kind => FolderError::Io(kind.to_string()),
    }
}

impl FsFolder {
    pub fn new(root: impl Into<PathBuf>) -> FsFolder {
        FsFolder { root: root.into() }
    }

    fn path(&self, path: &str) -> Result<PathBuf, FolderError> {
        let mut full = self.root.clone();
        for part in checked(path)? {
            full.push(part);
        }
        Ok(full)
    }
}

fn millis_of(time: std::time::SystemTime) -> Option<i64> {
    time.duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
}

pub(crate) fn write_atomically(destination: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = destination
        .parent()
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
    let name = destination
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let suffix =
        ardia_sync_core::new_file_id().map_err(|_| std::io::Error::other("no randomness"))?;
    let temporary = parent.join(format!(".{name}.{suffix}.tmp"));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&temporary, destination)?;
        if let Ok(directory) = std::fs::File::open(parent) {
            directory.sync_all().ok();
        }
        Ok(())
    })();
    if result.is_err() {
        std::fs::remove_file(&temporary).ok();
    }
    result
}

impl SyncFolder for FsFolder {
    fn list(&self, path: &str) -> Result<Vec<FolderEntry>, FolderError> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(self.path(path)?).map_err(|e| io(&e))? {
            let entry = entry.map_err(|e| io(&e))?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let Ok(meta) = entry.metadata() else { continue };
            out.push(FolderEntry {
                name,
                directory: meta.is_dir(),
                size: meta.len(),
                modified_ms: meta.modified().ok().and_then(millis_of),
                downloaded: true,
            });
        }
        Ok(out)
    }

    fn read(&self, path: &str, max_bytes: u64) -> Result<Vec<u8>, FolderError> {
        let file = std::fs::File::open(self.path(path)?).map_err(|e| io(&e))?;
        let mut bytes = Vec::new();
        file.take(max_bytes.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|e| io(&e))?;
        if bytes.len() as u64 > max_bytes {
            return Err(FolderError::TooLarge);
        }
        Ok(bytes)
    }

    fn write(&self, path: &str, bytes: &[u8]) -> Result<(), FolderError> {
        write_atomically(&self.path(path)?, bytes).map_err(|e| io(&e))
    }

    fn create_directory(&self, path: &str) -> Result<(), FolderError> {
        std::fs::create_dir(self.path(path)?).map_err(|e| io(&e))
    }

    fn remove(&self, path: &str) -> Result<(), FolderError> {
        let full = self.path(path)?;
        if full.is_dir() {
            std::fs::remove_dir_all(&full)
        } else {
            std::fs::remove_file(&full)
        }
        .map_err(|e| io(&e))
    }
}
