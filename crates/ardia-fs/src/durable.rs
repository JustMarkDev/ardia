pub mod plan;
mod writer;

#[cfg(any(test, kani))]
pub mod model;
#[cfg(kani)]
mod proofs;
#[cfg(test)]
mod tests;

#[cfg_attr(unix, path = "durable/unix.rs")]
#[cfg_attr(windows, path = "durable/windows.rs")]
#[cfg_attr(not(any(unix, windows)), path = "durable/other.rs")]
mod platform;

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub use plan::{Source, Step};
pub use writer::{
    Ended, end_folder_by, flush, flush_path, is_pending, restore_later, save_later, try_now,
};

pub type Validate = fn(&[u8]) -> bool;

pub const BACKUP_SUFFIX: &str = ".bak";
pub const TEMP_PREFIX: &str = ".ardia-tmp-";
const MAX_BACKUP_CHECK_BYTES: u64 = 64 << 20;

#[derive(Clone, Copy, Debug)]
pub struct Options {
    backup: Option<Validate>,
    private: bool,
}

impl Options {
    pub const PLAIN: Options = Options {
        backup: None,
        private: false,
    };

    pub const fn keeping_backup(valid: Validate) -> Options {
        Options {
            backup: Some(valid),
            private: false,
        }
    }

    pub const fn private(self) -> Options {
        Options {
            private: true,
            ..self
        }
    }

    fn plan(&self) -> &'static [Step] {
        if self.backup.is_some() {
            plan::KEEPING_BACKUP
        } else {
            plan::PLAIN
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Recovered {
    pub bytes: Option<Vec<u8>>,
    pub from: Source,
    pub primary_broken: bool,
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn with_suffix(path: &Path, suffix: &str) -> Option<PathBuf> {
    let mut name: OsString = path.file_name()?.to_owned();
    name.push(suffix);
    Some(path.with_file_name(name))
}

pub fn backup_path(path: &Path) -> Option<PathBuf> {
    with_suffix(path, BACKUP_SUFFIX)
}

fn temp_path(path: &Path, role: &str) -> Option<PathBuf> {
    path.file_name()?;
    Some(path.with_file_name(format!(
        "{TEMP_PREFIX}{}-{}-{role}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    )))
}

fn folder_of(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn no_name() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "the path names no file")
}

fn read_bounded(path: &Path, max_bytes: u64) -> io::Result<Option<Vec<u8>>> {
    let (file, meta) = match crate::opened_file::open(path, crate::opened_file::Links::Follow) {
        crate::opened_file::Opened::File(file, meta) => (file, meta),
        crate::opened_file::Opened::Missing => return Ok(None),
        crate::opened_file::Opened::Failed(error) => return Err(error),
    };
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "too large"));
    }
    Ok(Some(bytes))
}

fn stage_backup(target: &Path, temp: &Path, valid: Validate) -> io::Result<Option<File>> {
    let current = match read_bounded(target, MAX_BACKUP_CHECK_BYTES) {
        Ok(Some(bytes)) => bytes,
        Ok(None) | Err(_) => return Ok(None),
    };
    if !valid(&current) {
        return Ok(None);
    }
    let copied = (|| {
        let mut copy = platform::new_file(temp, true)?;
        copy.write_all(&current)?;
        copy.sync_all()?;
        Ok(copy)
    })();
    copied.map(Some).inspect_err(|_| {
        let _ = std::fs::remove_file(temp);
    })
}

#[cfg(any(test, feature = "test-hooks"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refused {
    Writes,
    FolderSync,
    ParentSync,
    SettleAfterPublishing,
}

struct Moved {
    settled: io::Result<()>,
}

impl Moved {
    fn settled() -> Moved {
        Moved { settled: Ok(()) }
    }
}

#[cfg(any(test, feature = "test-hooks"))]
static REFUSED: std::sync::Mutex<Vec<(PathBuf, Refused)>> = std::sync::Mutex::new(Vec::new());

#[cfg(test)]
static SYNCED_FOLDERS: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

#[cfg(any(test, feature = "test-hooks"))]
#[must_use = "the refusal lasts only while the guard lives"]
pub struct Refusal(PathBuf, Refused);

#[cfg(any(test, feature = "test-hooks"))]
impl Drop for Refusal {
    fn drop(&mut self) {
        let mut refused = REFUSED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(at) = refused
            .iter()
            .position(|(path, kind)| *path == self.0 && *kind == self.1)
        {
            refused.remove(at);
        }
    }
}

#[cfg(any(test, feature = "test-hooks"))]
fn refuse(target: &Path, kind: Refused) -> Refusal {
    REFUSED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push((target.to_path_buf(), kind));
    Refusal(target.to_path_buf(), kind)
}

#[cfg(any(test, feature = "test-hooks"))]
pub fn refuse_writes_to(target: &Path) -> Refusal {
    refuse(target, Refused::Writes)
}

#[cfg(any(test, feature = "test-hooks"))]
pub fn refuse_folder_sync_after_writing(target: &Path) -> Refusal {
    refuse(target, Refused::FolderSync)
}

#[cfg(test)]
fn refuse_parent_sync_for(target: &Path) -> Refusal {
    refuse(target, Refused::ParentSync)
}

#[cfg(test)]
fn refuse_settling_after_publishing(target: &Path) -> Refusal {
    refuse(target, Refused::SettleAfterPublishing)
}

#[cfg(any(test, feature = "test-hooks"))]
fn refused(target: &Path, kind: Refused) -> io::Result<()> {
    let refused = REFUSED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if refused.iter().any(|(path, k)| path == target && *k == kind) {
        Err(io::Error::new(io::ErrorKind::PermissionDenied, "refused"))
    } else {
        Ok(())
    }
}

fn sync_folder(folder: &Path) -> io::Result<()> {
    #[cfg(test)]
    SYNCED_FOLDERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(folder.to_path_buf());
    platform::sync_folder(folder)
}

fn publish(staged: File, from: &Path, to: &Path) -> io::Result<io::Result<()>> {
    let moved = platform::replace(staged, from, to).inspect_err(|_| {
        let _ = std::fs::remove_file(from);
    })?;
    #[cfg(any(test, feature = "test-hooks"))]
    let moved = Moved {
        settled: moved
            .settled
            .and_then(|()| refused(to, Refused::SettleAfterPublishing)),
    };
    Ok(moved.settled)
}

fn sync_folder_of(target: &Path, folder: &Path) -> io::Result<()> {
    #[cfg(any(test, feature = "test-hooks"))]
    refused(target, Refused::FolderSync)?;
    #[cfg(not(any(test, feature = "test-hooks")))]
    let _ = target;
    sync_folder(folder)
}

fn create_folders(target: &Path, folder: &Path) -> io::Result<()> {
    let mut missing = Vec::new();
    let mut at = folder;
    while !at.as_os_str().is_empty() && !at.is_dir() {
        missing.push(at.to_path_buf());
        match at.parent() {
            Some(parent) => at = parent,
            None => break,
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    std::fs::create_dir_all(folder)?;
    let synced = missing.iter().rev().try_for_each(|created| {
        #[cfg(any(test, feature = "test-hooks"))]
        refused(target, Refused::ParentSync)?;
        sync_folder(folder_of(created))
    });
    if synced.is_err() {
        for created in &missing {
            let _ = std::fs::remove_dir(created);
        }
    }
    #[cfg(not(any(test, feature = "test-hooks")))]
    let _ = target;
    synced
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Strictness {
    UnchangedOnError,
    Durable,
}

fn execute(
    target: &Path,
    bytes: &[u8],
    options: Options,
    steps: usize,
    strictness: Strictness,
) -> io::Result<()> {
    #[cfg(any(test, feature = "test-hooks"))]
    refused(target, Refused::Writes)?;
    let folder = folder_of(target);
    create_folders(target, folder)?;
    let new_temp = temp_path(target, "new").ok_or_else(no_name)?;
    let backup_temp = temp_path(target, "bak").ok_or_else(no_name)?;
    let backup = backup_path(target).ok_or_else(no_name)?;
    let mut staged: Option<File> = None;
    let mut backup_staged: Option<File> = None;
    let mut published = false;
    let mut outcome = Ok(());
    for step in options.plan().iter().take(steps) {
        outcome = match step {
            Step::StageNew => {
                platform::new_file(&new_temp, options.private).and_then(|mut file| {
                    file.write_all(bytes)?;
                    staged = Some(file);
                    Ok(())
                })
            }
            Step::SyncNew => staged.as_ref().map_or(Ok(()), File::sync_all),
            Step::StageBackup => match options.backup {
                Some(valid) => stage_backup(target, &backup_temp, valid).map(|kept| {
                    backup_staged = kept;
                }),
                None => Ok(()),
            },
            Step::PublishBackup => match backup_staged.take() {
                Some(copy) => publish(copy, &backup_temp, &backup).flatten(),
                None => Ok(()),
            },
            Step::PublishNew => match staged.take() {
                Some(file) => publish(file, &new_temp, target).and_then(|settled| {
                    published = true;
                    settled
                }),
                None => Err(io::ErrorKind::NotFound.into()),
            },
            Step::SyncFolder => sync_folder_of(target, folder),
        };
        if outcome.is_err() {
            break;
        }
    }
    if steps < options.plan().len() && outcome.is_ok() {
        return outcome;
    }
    drop(staged);
    if outcome.is_err() && !published {
        let _ = std::fs::remove_file(&new_temp);
    }
    match outcome {
        Err(_) if published && strictness == Strictness::UnchangedOnError => Ok(()),
        other => other,
    }
}

pub fn replace(target: &Path, bytes: &[u8], options: Options) -> io::Result<()> {
    execute(
        target,
        bytes,
        options,
        usize::MAX,
        Strictness::UnchangedOnError,
    )
}

pub fn replace_durably(target: &Path, bytes: &[u8], options: Options) -> io::Result<()> {
    execute(target, bytes, options, usize::MAX, Strictness::Durable)
}

#[cfg(any(test, feature = "test-hooks"))]
pub fn replace_then_stop_after(
    target: &Path,
    bytes: &[u8],
    options: Options,
    steps: usize,
) -> io::Result<()> {
    execute(target, bytes, options, steps, Strictness::Durable)
}

fn health(read: &io::Result<Option<Vec<u8>>>, valid: Validate) -> plan::Health {
    match read {
        Ok(None) => plan::Health::Missing,
        Ok(Some(bytes)) if valid(bytes) => plan::Health::Valid,
        _ => plan::Health::Invalid,
    }
}

pub fn read_recovering(target: &Path, max_bytes: u64, valid: Validate) -> io::Result<Recovered> {
    let primary = read_bounded(target, max_bytes);
    let primary_health = health(&primary, valid);
    let primary_broken = primary_health == plan::Health::Invalid;
    if primary_health == plan::Health::Valid {
        return Ok(Recovered {
            bytes: primary?,
            from: Source::Primary,
            primary_broken,
        });
    }
    let backup = match backup_path(target) {
        Some(path) => read_bounded(&path, max_bytes),
        None => Ok(None),
    };
    let from = plan::choose(primary_health, health(&backup, valid));
    match from {
        Source::Backup => Ok(Recovered {
            bytes: backup?,
            from,
            primary_broken,
        }),
        Source::Primary | Source::Nothing => match primary {
            Err(error) if error.kind() != io::ErrorKind::InvalidData => Err(error),
            _ => Ok(Recovered {
                bytes: None,
                from,
                primary_broken,
            }),
        },
    }
}
