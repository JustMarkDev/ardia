use std::fs::{File, TryLockError};
use std::path::Path;

#[cfg(unix)]
mod unix;

#[cfg(target_os = "macos")]
#[path = "os_fs/macos.rs"]
mod platform;
#[cfg(all(unix, not(target_os = "macos")))]
#[path = "os_fs/procfs.rs"]
mod platform;
#[cfg(windows)]
#[path = "os_fs/windows.rs"]
mod platform;
#[cfg(not(any(unix, windows)))]
#[path = "os_fs/unsupported.rs"]
mod platform;

#[cfg(windows)]
pub(crate) use platform::strip_verbatim_str;
#[cfg(all(unix, not(target_os = "macos")))]
pub use platform::{is_live_state, stat_fields};
pub use platform::{
    is_reparse, live_since as process_live_since, start_token as process_start_token,
};

pub const START_SLACK_SECS: u64 = 1;

#[derive(Debug)]
pub struct FileLock(File);

pub enum TryLock {
    Held(FileLock),
    Busy(File),
    Failed(File),
}

impl FileLock {
    pub fn acquire(file: File) -> Option<FileLock> {
        file.lock().ok()?;
        Some(FileLock(file))
    }

    pub fn try_acquire(file: File) -> TryLock {
        match file.try_lock() {
            Ok(()) => TryLock::Held(FileLock(file)),
            Err(TryLockError::WouldBlock) => TryLock::Busy(file),
            Err(TryLockError::Error(_)) => TryLock::Failed(file),
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

pub use ardia_fs::fs_modes::{EntryKind, EntryStamp};
pub fn is_real_folder(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir() && !is_reparse(&meta))
}

pub fn modified_secs(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_secs())
}

pub fn holder_still_running(pid: u32, token: Option<&str>) -> bool {
    match (token, process_start_token(pid)) {
        (Some(token), Some(started)) => token == started,
        (None, started) => started.is_some(),
        (Some(_), None) => false,
    }
}

pub fn holder_text(pid: u32) -> String {
    match process_start_token(pid) {
        Some(token) => format!("{pid} {token}\n"),
        None => format!("{pid}\n"),
    }
}

pub fn holder_in(path: &Path, pid: u32) -> Option<Option<String>> {
    let crate::opened_file::Opened::File(file, meta) =
        crate::opened_file::open(path, crate::opened_file::Links::Refuse)
    else {
        return None;
    };
    if !meta.is_file() {
        return None;
    }
    let text = String::from_utf8(crate::opened_file::read_limited(file, 128)?).ok()?;
    if text.trim().is_empty() {
        return Some(None);
    }
    let (named, token) = parse_holder(&text)?;
    (named == pid).then(|| token.map(str::to_owned))
}

pub fn parse_holder(text: &str) -> Option<(u32, Option<&str>)> {
    let mut fields = text.split_ascii_whitespace();
    let pid = fields.next()?.parse::<u32>().ok().filter(|pid| *pid > 0)?;
    let token = fields.next();
    fields.next().is_none().then_some((pid, token))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Swapped {
    Done,
    Changed,
    Failed,
}

pub mod pointer {
    pub use super::platform::pointer::{read, remove, swap};
    #[cfg(unix)]
    pub use super::unix::pointer::replace_at;

    pub const LIMIT: usize = 4096;
}

pub fn unique_tag() -> String {
    format!("{}-{}", std::process::id(), uuid::Uuid::new_v4().simple())
}

#[cfg(test)]
mod tests;
