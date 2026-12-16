use std::fs::{File, TryLockError};
use std::path::Path;

#[cfg(windows)]
pub(crate) fn strip_verbatim_str(text: &str) -> String {
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{unc}");
    }
    if let Some(local) = text.strip_prefix(r"\\?\") {
        return local.to_owned();
    }
    text.to_owned()
}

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

#[cfg(all(test, unix))]
impl std::os::fd::AsFd for FileLock {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.0.as_fd()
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

pub fn is_reparse(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

pub fn modified_secs(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_secs())
}

pub fn process_live_since(pid: u32, written_secs: u64) -> bool {
    process::live_since(pid, written_secs)
}

pub fn process_start_token(pid: u32) -> Option<String> {
    process::start_token(pid)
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

pub mod pointer {
    use std::path::Path;

    pub const LIMIT: usize = 4096;

    #[cfg(unix)]
    pub fn read(folder: &Path, name: &str) -> Option<String> {
        let path = folder.join(name);
        if !std::fs::symlink_metadata(&path)
            .ok()?
            .file_type()
            .is_symlink()
        {
            return None;
        }
        std::fs::read_link(path)
            .ok()?
            .into_os_string()
            .into_string()
            .ok()
    }

    #[cfg(unix)]
    pub fn swap(folder: &Path, name: &str, target: &str) -> bool {
        let path = folder.join(name);
        if std::fs::symlink_metadata(&path).is_ok_and(|meta| !meta.file_type().is_symlink()) {
            return false;
        }
        let temporary = folder.join(format!(".{name}.{}", super::unique_tag()));
        if std::os::unix::fs::symlink(target, &temporary).is_err() {
            return false;
        }
        if std::fs::rename(&temporary, &path).is_err() {
            let _ = std::fs::remove_file(&temporary);
            return false;
        }
        true
    }

    #[cfg(unix)]
    pub fn remove(folder: &Path, name: &str) -> bool {
        read(folder, name).is_some() && std::fs::remove_file(folder.join(name)).is_ok()
    }

    #[cfg(windows)]
    pub fn read(folder: &Path, name: &str) -> Option<String> {
        let folder = crate::plugins::beneath::Folder::open(folder).ok()?;
        let bytes = folder.read_bounded(name, LIMIT).ok()??;
        let text = String::from_utf8(bytes).ok()?;
        let trimmed = text.trim();
        (!trimmed.is_empty() && !trimmed.contains(['\r', '\n', '\0'])).then(|| trimmed.to_owned())
    }

    #[cfg(windows)]
    pub fn swap(folder: &Path, name: &str, target: &str) -> bool {
        if target.is_empty() || target.len() > LIMIT || target.contains(['\r', '\n', '\0']) {
            return false;
        }
        crate::plugins::beneath::Folder::open(folder)
            .and_then(|folder| folder.replace(name, format!("{target}\r\n").as_bytes()))
            .is_ok()
    }

    #[cfg(windows)]
    pub fn remove(folder: &Path, name: &str) -> bool {
        read(folder, name).is_some()
            && crate::plugins::beneath::Folder::open(folder)
                .and_then(|folder| folder.delete_regular(name))
                .is_ok()
    }

    #[cfg(not(any(unix, windows)))]
    pub fn read(folder: &Path, name: &str) -> Option<String> {
        let _ = (folder, name);
        None
    }

    #[cfg(not(any(unix, windows)))]
    pub fn swap(folder: &Path, name: &str, target: &str) -> bool {
        let _ = (folder, name, target);
        false
    }

    #[cfg(not(any(unix, windows)))]
    pub fn remove(folder: &Path, name: &str) -> bool {
        let _ = (folder, name);
        false
    }
}

pub fn unique_tag() -> String {
    format!("{}-{}", std::process::id(), uuid::Uuid::new_v4().simple())
}

#[cfg(target_os = "macos")]
mod process {
    fn running(pid: u32) -> Option<libc::proc_bsdinfo> {
        let pid = i32::try_from(pid).ok().filter(|pid| *pid > 0)?;
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        let read = unsafe {
            libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size)
        };
        (read == size && info.pbi_status != libc::SZOMB).then_some(info)
    }

    pub fn live_since(pid: u32, written_secs: u64) -> bool {
        running(pid).is_some_and(|info| {
            info.pbi_start_tvsec <= written_secs.saturating_add(super::START_SLACK_SECS)
        })
    }

    pub fn start_token(pid: u32) -> Option<String> {
        running(pid).map(|info| format!("{}.{:06}", info.pbi_start_tvsec, info.pbi_start_tvusec))
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod process {
    const START_FIELD_AFTER_COMM: usize = 19;

    fn stat(pid: u32) -> Option<Vec<u8>> {
        i32::try_from(pid).ok().filter(|pid| *pid > 0)?;
        std::fs::read(format!("/proc/{pid}/stat")).ok()
    }

    pub fn live_since(pid: u32, _written_secs: u64) -> bool {
        stat(pid).is_some_and(|stat| live_from_stat(&stat))
    }

    pub fn start_token(pid: u32) -> Option<String> {
        start_from_stat(&stat(pid)?)
    }

    pub fn live_from_stat(stat: &[u8]) -> bool {
        super::stat_fields(stat)
            .and_then(|mut fields| fields.next())
            .is_some_and(super::is_live_state)
    }

    pub fn start_from_stat(stat: &[u8]) -> Option<String> {
        if !live_from_stat(stat) {
            return None;
        }
        let started = super::stat_fields(stat)?.nth(START_FIELD_AFTER_COMM)?;
        let started = std::str::from_utf8(started).ok()?;
        started
            .bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| started.to_owned())
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn stat_fields(stat: &[u8]) -> Option<impl Iterator<Item = &[u8]>> {
    let after_comm = stat.iter().rposition(|byte| *byte == b')')? + 1;
    Some(
        stat[after_comm..]
            .split(u8::is_ascii_whitespace)
            .filter(|field| !field.is_empty()),
    )
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn is_live_state(state: &[u8]) -> bool {
    !matches!(state, b"Z" | b"X" | b"x")
}

#[cfg(windows)]
mod process {
    use windows_sys::Win32::Foundation as win;
    use windows_sys::Win32::System::Threading as threading;

    const WINDOWS_EPOCH_DIFF_SECS: u64 = 11_644_473_600;

    pub fn live_since(pid: u32, written_secs: u64) -> bool {
        started_ticks(pid)
            .and_then(|ticks| (ticks / 10_000_000).checked_sub(WINDOWS_EPOCH_DIFF_SECS))
            .is_some_and(|started| started <= written_secs.saturating_add(super::START_SLACK_SECS))
    }

    pub fn start_token(pid: u32) -> Option<String> {
        started_ticks(pid).map(|ticks| ticks.to_string())
    }

    fn started_ticks(pid: u32) -> Option<u64> {
        if pid == 0 {
            return None;
        }
        let handle = unsafe {
            threading::OpenProcess(
                threading::PROCESS_QUERY_LIMITED_INFORMATION | threading::PROCESS_SYNCHRONIZE,
                0,
                pid,
            )
        };
        if handle.is_null() {
            return None;
        }
        let running = unsafe { threading::WaitForSingleObject(handle, 0) } == win::WAIT_TIMEOUT;
        let mut exit_code = 0u32;
        let still_active = unsafe { threading::GetExitCodeProcess(handle, &mut exit_code) } != 0
            && exit_code == win::STILL_ACTIVE as u32;
        let empty = win::FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut creation, mut exit, mut kernel, mut user) = (empty, empty, empty, empty);
        let timed = unsafe {
            threading::GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user)
        } != 0;
        unsafe { win::CloseHandle(handle) };
        if !(running && still_active && timed) {
            return None;
        }
        Some((u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime))
    }
}

#[cfg(not(any(unix, windows)))]
mod process {
    pub fn live_since(pid: u32, written_secs: u64) -> bool {
        let _ = (pid, written_secs);
        false
    }

    pub fn start_token(pid: u32) -> Option<String> {
        let _ = pid;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now_secs() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }

    #[cfg(windows)]
    #[test]
    fn win32_verbatim_and_unc_paths_strip_their_prefix() {
        assert_eq!(
            strip_verbatim_str(r"\\?\C:\Users\me\plugin"),
            r"C:\Users\me\plugin"
        );
        assert_eq!(
            strip_verbatim_str(r"\\?\UNC\server\share\plugin"),
            r"\\server\share\plugin"
        );
    }

    #[test]
    fn this_process_is_live_since_now() {
        assert!(process_live_since(std::process::id(), now_secs()));
    }

    #[test]
    fn a_holder_is_known_by_its_start_and_not_by_the_wall_clock() {
        let me = std::process::id();
        let token = process_start_token(me).expect("this process has a start token");
        assert_eq!(
            process_start_token(me),
            Some(token.clone()),
            "the token is stable"
        );
        assert!(holder_still_running(me, Some(&token)));
        assert!(
            holder_still_running(me, None),
            "a file with no token trusts a live pid"
        );
        assert!(
            !holder_still_running(me, Some("1.000000")),
            "a reused pid with another start is not the holder"
        );
        assert!(!holder_still_running(u32::MAX - 7, None));
        assert_eq!(
            parse_holder(&holder_text(me)),
            Some((me, Some(token.as_str())))
        );
        assert_eq!(parse_holder("42\n"), Some((42, None)));
        assert_eq!(parse_holder("0 1"), None);
        assert_eq!(parse_holder("42 1 2"), None);
        assert_eq!(parse_holder(""), None);
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn a_lease_written_before_this_process_started_belongs_to_a_reused_pid() {
        assert!(!process_live_since(std::process::id(), 0));
    }

    #[test]
    fn a_pid_of_zero_or_one_that_never_existed_is_not_live() {
        assert!(!process_live_since(0, now_secs()));
        assert!(!process_live_since(u32::MAX - 7, now_secs()));
    }

    #[test]
    fn an_exited_child_no_longer_counts_as_live() {
        let mut child = if cfg!(windows) {
            std::process::Command::new("cmd")
                .args(["/C", "exit 0"])
                .spawn()
        } else {
            std::process::Command::new("/bin/sh")
                .args(["-c", "exit 0"])
                .spawn()
        }
        .unwrap();
        let pid = child.id();
        child.wait().unwrap();
        assert!(!process_live_since(pid, now_secs()));
    }

    #[test]
    fn a_second_lock_on_the_same_file_waits_its_turn() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".lock");
        let open = || {
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&path)
                .unwrap()
        };
        let held = FileLock::acquire(open()).expect("first lock");
        assert!(matches!(FileLock::try_acquire(open()), TryLock::Busy(_)));
        drop(held);
        assert!(matches!(FileLock::try_acquire(open()), TryLock::Held(_)));
    }

    #[test]
    fn a_pointer_swaps_reads_back_and_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let folder = std::fs::canonicalize(dir.path()).unwrap();
        assert_eq!(pointer::read(&folder, "current"), None);
        assert!(pointer::swap(&folder, "current", "1.0.0-abc"));
        assert_eq!(
            pointer::read(&folder, "current").as_deref(),
            Some("1.0.0-abc")
        );
        assert!(pointer::swap(&folder, "current", "2.0.0-def"));
        assert_eq!(
            pointer::read(&folder, "current").as_deref(),
            Some("2.0.0-def")
        );
        assert!(pointer::remove(&folder, "current"));
        assert_eq!(pointer::read(&folder, "current"), None);
        assert!(!pointer::remove(&folder, "current"));
    }

    #[test]
    fn a_pointer_never_replaces_a_real_folder() {
        let dir = tempfile::tempdir().unwrap();
        let folder = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir(folder.join("current")).unwrap();
        assert!(!pointer::swap(&folder, "current", "1.0.0"));
        assert!(folder.join("current").is_dir());
        assert!(!pointer::remove(&folder, "current"));
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn a_linux_lease_holds_for_any_live_process_whatever_the_clock_did() {
        assert!(process_live_since(std::process::id(), 0));
        let live = "42 (my (app) 1) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 25000 0";
        assert!(process::live_from_stat(live.as_bytes()));
        let zombie = "42 (my (app) 1) Z 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 25000 0";
        assert!(!process::live_from_stat(zombie.as_bytes()));
        let dead = "42 (app) X 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 25000 0";
        assert!(!process::live_from_stat(dead.as_bytes()));
        assert_eq!(
            process::start_from_stat(live.as_bytes()),
            Some("25000".to_owned())
        );
        assert_eq!(process::start_from_stat(zombie.as_bytes()), None);
        assert_eq!(process::start_from_stat(b"42 (app) S 1 2"), None);
        assert!(!process::live_from_stat(b"42 (app"));
        assert!(process::live_from_stat(
            b"42 (\xff\xfe) caf\xc3) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 25000 0"
        ));
        assert!(!process::live_from_stat(
            b"42 (\xff) Z\xfe) Z 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 25000 0"
        ));
    }
}
