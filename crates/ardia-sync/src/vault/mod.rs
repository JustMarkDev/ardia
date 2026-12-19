#[cfg(target_os = "macos")]
mod macos;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
pub use macos::ICloudFolders;

use super::drive::{Credentials, Drive, MEDIA_LIMIT};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use ardia_fs::{beneath::Folder, file_coordination};
use ardia_state::sync_engine::scope::FileMeta;
use ardia_state::sync_engine::sync_core::{SyncKeys, is_tag, vault};
use ardia_state::sync_engine::{IndexMap, Listing, Transport, TransportError};

pub const ICLOUD_SUFFIX: &str = ".icloud";
pub const LEGACY_FOLDER_NAME: &str = "Netnyahoo Sync";
pub const FOLDER_NAME: &str = "Ardia Sync";
pub const MAX_SEALED_FILE_BYTES: usize = (1 << 30) + 4096;

pub fn icloud_drive(home: &Path) -> PathBuf {
    home.join("Library/Mobile Documents/com~apple~CloudDocs")
}

pub fn icloud_default_folder(home: &Path) -> Option<PathBuf> {
    icloud_default_folder_for(home, crate::SyncPlatformPolicy::current().icloud_supported)
}

pub fn icloud_default_folder_for(home: &Path, icloud_supported: bool) -> Option<PathBuf> {
    if !icloud_supported || home.as_os_str().is_empty() {
        return None;
    }
    let drive = icloud_drive(home);
    let folder = drive.join(FOLDER_NAME);
    let legacy = drive.join(LEGACY_FOLDER_NAME);
    if !folder.exists() && has_sync_data(&legacy) {
        return Some(legacy);
    }
    Some(folder)
}

pub fn has_sync_data(folder: &Path) -> bool {
    std::fs::read_dir(folder).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|entry| is_tag(&entry.file_name().to_string_lossy()))
    })
}

pub fn is_dir(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_dir())
}

fn now_ms() -> i64 {
    ardia_state::store::now_ms()
}

fn missing(problem: &std::io::Error) -> bool {
    problem.kind() == std::io::ErrorKind::NotFound
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChainStatus {
    Ok,
    Missing,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewFolderError {
    Exists,
    Failed(String),
}

#[cfg(test)]
pub type BeforePlace = Box<dyn Fn(&Path)>;

#[cfg(test)]
pub type InPlaceStep = Box<dyn Fn(&str) -> Result<(), NewFolderError>>;

#[cfg(test)]
thread_local! {
    pub static IN_PLACE_STEP: std::cell::RefCell<Option<InPlaceStep>> =
        const { std::cell::RefCell::new(None) };
    pub static RENAME_UNSUPPORTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub static BEFORE_PLACE: std::cell::RefCell<Option<BeforePlace>> =
        const { std::cell::RefCell::new(None) };
    pub static FAIL_WRITES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub trait Ubiquity: Send + Sync {
    fn downloading(&self, path: &Path) -> bool;
    fn start_download(&self, path: &Path);
}

pub struct PlainFolders;

impl Ubiquity for PlainFolders {
    fn downloading(&self, _path: &Path) -> bool {
        false
    }

    fn start_download(&self, _path: &Path) {}
}

enum DriveRead {
    Opened(String),
    Deferred,
    Damaged,
}

pub struct Vault {
    folder: PathBuf,
    keys: Arc<SyncKeys>,
    ubiquity: Arc<dyn Ubiquity>,
    sealed_limit: usize,
    drive: Option<Drive>,
}

impl Vault {
    pub fn new(folder: &Path, keys: Arc<SyncKeys>, ubiquity: Arc<dyn Ubiquity>) -> Self {
        Vault {
            folder: folder.to_path_buf(),
            keys,
            ubiquity,
            sealed_limit: MAX_SEALED_FILE_BYTES,
            drive: None,
        }
    }

    pub(super) fn google_drive(keys: Arc<SyncKeys>, credentials: Arc<Credentials>) -> Self {
        Self {
            folder: PathBuf::new(),
            keys,
            ubiquity: Arc::new(PlainFolders),
            sealed_limit: MEDIA_LIMIT,
            drive: Some(Drive::new(credentials)),
        }
    }

    pub(super) fn drive_chain_exists(&self) -> Option<Result<bool, super::drive::Problem>> {
        self.drive
            .as_ref()
            .map(|drive| drive.state(self.keys.chain_tag()))
    }

    #[cfg(test)]
    pub fn with_sealed_limit(mut self, limit: usize) -> Self {
        self.sealed_limit = limit;
        self
    }

    pub fn chain_path(&self) -> PathBuf {
        self.folder.join(self.keys.chain_tag())
    }

    pub fn chain_exists(&self) -> bool {
        if let Some(exists) = self.drive_chain_exists() {
            return exists.unwrap_or(false);
        }
        match self.local_chain_state() {
            Ok(exists) => exists,
            Err(problem) => !missing(&problem),
        }
    }

    pub fn create_chain(&self) -> std::io::Result<()> {
        if let Some(drive) = &self.drive {
            return drive
                .create_chain(self.keys.chain_tag())
                .map_err(Into::into);
        }
        self.create_local_chain()
    }

    pub fn status(&self) -> ChainStatus {
        if let Some(exists) = self.drive_chain_exists() {
            return match exists {
                Ok(true) => ChainStatus::Ok,
                Ok(false) => ChainStatus::Missing,
                Err(_) => ChainStatus::Unavailable,
            };
        }
        if !is_dir(&self.folder) {
            return ChainStatus::Unavailable;
        }
        match self.local_chain_state() {
            Ok(true) => ChainStatus::Ok,
            Ok(false) => ChainStatus::Missing,
            Err(_) => ChainStatus::Unavailable,
        }
    }

    pub fn delete_chain(&self) -> std::io::Result<()> {
        if let Some(drive) = &self.drive {
            return drive
                .delete_chain(self.keys.chain_tag())
                .map_err(Into::into);
        }
        self.delete_local_chain()
    }

    pub fn write_with_id(
        &self,
        scope: &str,
        payload: &[u8],
        id: &str,
    ) -> Result<(), TransportError> {
        #[cfg(windows)]
        if !is_tag(id) {
            return Err(TransportError::Failed("invalid vault record id".into()));
        }
        let tag = self.keys.scope_tag(scope);
        let sealed = self
            .keys
            .seal(payload, &tag, id)
            .map_err(|e| TransportError::Failed(e.code().into()))?;
        if let Some(drive) = &self.drive {
            return self.write_to_drive(drive, &tag, id, &sealed);
        }
        self.write_local(&tag, id, &sealed)
    }

    pub fn read_scope(
        &self,
        scope: &str,
        known: &HashSet<String>,
    ) -> Result<Listing, TransportError> {
        self.read_scope_with(scope, |id| known.contains(id))
    }

    pub fn read_scope_with<F>(&self, scope: &str, is_known: F) -> Result<Listing, TransportError>
    where
        F: Fn(&str) -> bool,
    {
        if let Some(drive) = &self.drive {
            return self.read_drive_with(drive, scope, &is_known);
        }
        let mut listing = Listing::default();
        let scope_tag = self.keys.scope_tag(scope);
        let directory = self.chain_path().join(&scope_tag);
        let opened = self.open_scope(&scope_tag).and_then(|folder| {
            let names = folder.names()?;
            Ok((folder, names))
        });
        let (folder, mut names) = match opened {
            Ok(found) => found,
            Err(problem) if missing(&problem) => return self.chain_checked(listing),
            Err(_) if !self.chain_exists() => return Err(TransportError::ChainMissing),
            Err(problem) => return Err(TransportError::Unreadable(problem.to_string())),
        };
        names.sort();
        let suffix = format!(".{}", vault::FILE_EXTENSION);
        let mut present = HashSet::with_capacity(names.len());
        let mut to_read: Vec<(String, String)> = Vec::new();
        for name in names {
            if let Some(stub) = name
                .strip_prefix('.')
                .and_then(|n| n.strip_suffix(ICLOUD_SUFFIX))
                .and_then(|n| n.strip_suffix(suffix.as_str()))
            {
                if !is_tag(stub) || present.contains(stub) {
                    continue;
                }
                present.insert(stub.to_owned());
                listing.present.push(stub.to_owned());
                if !is_known(stub) {
                    listing.pending.push(stub.to_owned());
                    self.ubiquity
                        .start_download(&directory.join(format!("{stub}{suffix}")));
                }
                continue;
            }
            let Some(id) = name.strip_suffix(suffix.as_str()) else {
                continue;
            };
            if !is_tag(id) {
                continue;
            }
            if present.insert(id.to_owned()) {
                listing.present.push(id.to_owned());
            }
            if is_known(id) {
                continue;
            }
            let path = directory.join(&name);
            if self.ubiquity.downloading(&path) {
                listing.pending.push(id.to_owned());
                self.ubiquity.start_download(&path);
                continue;
            }
            to_read.push((id.to_owned(), name));
        }

        let read_one = |id: &str, name: &str| -> FileReadOutcome {
            #[cfg(test)]
            if TIMED_OUT_READS.lock().contains(id) {
                return FileReadOutcome::TimedOut;
            }
            let path = directory.join(name);
            let modified = folder.regular_modified(name).ok().flatten();
            let data = if modified.is_none() {
                None
            } else {
                match file_coordination::read(&path, || {
                    folder.read_bounded(name, self.sealed_limit)
                }) {
                    Err(file_coordination::CoordinationError::TimedOut) => {
                        return FileReadOutcome::TimedOut;
                    }
                    Err(_) => None,
                    Ok(read) => read.ok().flatten(),
                }
            };
            let opened = data.and_then(|data| self.keys.open(&data, &scope_tag, id).ok());
            match opened.and_then(|plain| hide_legacy_passwords(plain.as_slice(), &self.keys)) {
                Some(payload) => FileReadOutcome::Opened(id.to_owned(), payload),
                None => {
                    let modified = folder
                        .regular_modified(name)
                        .ok()
                        .flatten()
                        .or(modified)
                        .unwrap_or_else(SystemTime::now);
                    let age = SystemTime::now()
                        .duration_since(modified)
                        .map_or(0, |d| d.as_millis() as i64);
                    FileReadOutcome::Damaged(id.to_owned(), age.max(0))
                }
            }
        };

        let outcomes: Vec<FileReadOutcome> = super::vault_parallel::map_parallel_until(
            &to_read,
            PARALLEL_DECRYPT_THRESHOLD,
            MAX_DECRYPT_WORKERS,
            |(id, name)| read_one(id, name),
            |outcome| matches!(outcome, FileReadOutcome::TimedOut),
        );

        settle_read_outcomes(&mut listing, &to_read, outcomes);
        self.chain_checked(listing)
    }

    fn read_drive_with<F>(
        &self,
        drive: &Drive,
        scope: &str,
        is_known: &F,
    ) -> Result<Listing, TransportError>
    where
        F: Fn(&str) -> bool,
    {
        let chain = self.keys.chain_tag();
        if !drive.state(chain)? {
            return Err(TransportError::ChainMissing);
        }
        let scope = self.keys.scope_tag(scope);
        let mut listing = Listing::default();
        let scope_key = format!("{chain}.{scope}");
        drive.begin_read();
        for (id, candidates) in drive.prioritize(&scope_key, drive.scope(chain, &scope)?) {
            listing.present.push(id.clone());
            if is_known(&id) {
                continue;
            }
            let age = candidates.iter().map(|row| row.age()).min().unwrap_or(0);
            let result = if candidates.iter().all(|row| drive.rejected(row)) {
                DriveRead::Damaged
            } else {
                match self.open_drive_copies(drive, &scope_key, candidates, &scope, &id)? {
                    DriveRead::Damaged if drive.has_read_time() => self.open_drive_copies(
                        drive,
                        &scope_key,
                        drive.candidates(chain, &scope, &id)?,
                        &scope,
                        &id,
                    )?,
                    result => result,
                }
            };
            match result {
                DriveRead::Opened(payload) => listing.files.push((id, payload)),
                DriveRead::Deferred => listing.pending.push(id),
                DriveRead::Damaged => listing.damaged.push((id, age)),
            }
        }
        drive.finish_read(&scope_key);
        Ok(listing)
    }

    fn open_drive_copies(
        &self,
        drive: &Drive,
        scope_key: &str,
        candidates: Vec<super::drive::Entry>,
        scope: &str,
        id: &str,
    ) -> Result<DriveRead, TransportError> {
        for row in candidates {
            if drive.rejected(&row) {
                continue;
            }
            if !drive.admit_read(scope_key, id, row.size) {
                return Ok(DriveRead::Deferred);
            }
            if let Some(sealed) = drive.download(&row)?
                && let Ok(payload) = self.keys.open(&sealed, scope, id)
                && let Some(payload) = hide_legacy_passwords(&payload, &self.keys)
            {
                return Ok(DriveRead::Opened(payload));
            }
            drive.reject_copy(row);
        }
        Ok(DriveRead::Damaged)
    }

    fn open_scope(&self, scope_tag: &str) -> std::io::Result<Folder> {
        self.open_chain()?.folder_at(scope_tag)
    }

    fn chain_checked(&self, listing: Listing) -> Result<Listing, TransportError> {
        if self.chain_exists() {
            Ok(listing)
        } else {
            Err(TransportError::ChainMissing)
        }
    }

    fn write_to_drive(
        &self,
        drive: &Drive,
        scope_tag: &str,
        id: &str,
        sealed: &[u8],
    ) -> Result<(), TransportError> {
        let chain = self.keys.chain_tag();
        if !drive.state(chain)? {
            return Err(TransportError::ChainMissing);
        }
        drive
            .write(chain, scope_tag, id, sealed)
            .map_err(Into::into)
    }

    fn remove_from_drive(
        &self,
        drive: &Drive,
        scope: &str,
        ids: &[String],
    ) -> Result<(), TransportError> {
        let chain = self.keys.chain_tag();
        let scope = self.keys.scope_tag(scope);
        let covered: HashSet<_> = ids.iter().map(String::as_str).collect();
        for (id, copies) in drive.scope(chain, &scope)? {
            if covered.contains(id.as_str()) {
                for row in copies {
                    drive.delete(&row)?;
                }
            }
        }
        Ok(())
    }

    pub fn remove_files(&self, scope: &str, ids: &[String]) -> Result<(), TransportError> {
        if let Some(drive) = &self.drive {
            return self.remove_from_drive(drive, scope, ids);
        }
        self.remove_local_files(&self.keys.scope_tag(scope), ids)
    }
}

impl Transport for Vault {
    fn max_payload_bytes(&self) -> Option<usize> {
        self.drive.as_ref().map(|_| MEDIA_LIMIT - 4096)
    }

    fn count_oversized(&self, count: u64) {
        ardia_telemetry::counts::add("sync_drive_oversized_records", count);
    }

    fn write(&self, scope: &str, payload: &str) -> Result<String, TransportError> {
        let id = ardia_state::sync_engine::sync_core::new_file_id()
            .map_err(|e| TransportError::Failed(e.code().to_owned()))?;
        let restored = restore_legacy_passwords(payload.as_bytes(), &self.keys)
            .map_err(TransportError::Failed)?;
        self.write_with_id(scope, &restored, &id)?;
        Ok(id)
    }

    fn read(&self, scope: &str, known: &[String]) -> Result<Listing, TransportError> {
        let known: HashSet<&str> = known.iter().map(String::as_str).collect();
        self.read_scope_with(scope, |id| known.contains(id))
    }

    fn read_known(
        &self,
        scope: &str,
        known: &IndexMap<String, FileMeta>,
    ) -> Result<Listing, TransportError> {
        self.read_scope_with(scope, |id| known.contains_key(id))
    }

    fn remove(&self, scope: &str, ids: &[String]) -> Result<(), TransportError> {
        self.remove_files(scope, ids)
    }
}

const PARALLEL_DECRYPT_THRESHOLD: usize = 4;
const MAX_DECRYPT_WORKERS: usize = 4;

enum FileReadOutcome {
    Opened(String, String),
    Damaged(String, i64),
    TimedOut,
}

#[cfg(test)]
pub(crate) static TIMED_OUT_READS: parking_lot::Mutex<std::collections::BTreeSet<String>> =
    parking_lot::Mutex::new(std::collections::BTreeSet::new());

fn settle_read_outcomes(
    listing: &mut Listing,
    to_read: &[(String, String)],
    outcomes: Vec<FileReadOutcome>,
) {
    let mut classified = HashSet::with_capacity(outcomes.len());
    for outcome in outcomes {
        match outcome {
            FileReadOutcome::Opened(id, payload) => {
                classified.insert(id.clone());
                listing.files.push((id, payload));
            }
            FileReadOutcome::Damaged(id, age) => {
                classified.insert(id.clone());
                listing.damaged.push((id, age));
            }
            FileReadOutcome::TimedOut => {}
        }
    }
    listing.pending.extend(
        to_read
            .iter()
            .filter(|(id, _)| !classified.contains(id))
            .map(|(id, _)| id.clone()),
    );
}

pub use super::vault_parallel::{hide_legacy_passwords, restore_legacy_passwords};

pub use crate::vault_cloud::ubiquity;

pub fn clock_now() -> i64 {
    now_ms()
}

#[test]
fn every_read_is_opened_damaged_or_pending_exactly_once() {
    let files = ["a", "b", "c"].map(|id| (id.to_owned(), String::new()));
    for code in 0..64 {
        let mut listing = Listing::default();
        let mut outcomes = Vec::new();
        let mut expected = Listing::default();
        for (index, (id, _)) in files.iter().enumerate() {
            match (code >> (2 * index)) & 3 {
                0 => {
                    outcomes.push(FileReadOutcome::Opened(id.clone(), id.clone()));
                    expected.files.push((id.clone(), id.clone()));
                }
                1 => {
                    outcomes.push(FileReadOutcome::Damaged(id.clone(), 1));
                    expected.damaged.push((id.clone(), 1));
                }
                other => {
                    if other == 2 {
                        outcomes.push(FileReadOutcome::TimedOut);
                    }
                    expected.pending.push(id.clone());
                }
            }
        }
        outcomes.reverse();
        settle_read_outcomes(&mut listing, &files, outcomes);
        listing.files.sort();
        listing.damaged.sort();
        assert_eq!(listing, expected);
    }
}
