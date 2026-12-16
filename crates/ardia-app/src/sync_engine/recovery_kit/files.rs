use std::path::{Path, PathBuf};

#[cfg(windows)]
pub(super) fn still_running(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, GetLastError, STILL_ACTIVE,
    };
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    if pid == 0 {
        return false;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(handle, &mut code) != 0;
        CloseHandle(handle);
        ok && code == STILL_ACTIVE as u32
    }
}

#[cfg(not(any(unix, windows)))]
pub(super) fn still_running(pid: u32) -> bool {
    let _ = pid;
    true
}

#[cfg(unix)]
pub(super) fn still_running(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    let answered = unsafe { libc::kill(pid, 0) };
    answered == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

pub struct TempKit(Option<PathBuf>);

impl TempKit {
    pub fn new(path: PathBuf) -> Self {
        Self(Some(path))
    }

    #[cfg(any(target_os = "macos", windows))]
    pub fn path(&self) -> Option<&Path> {
        self.0.as_deref()
    }

    pub fn keep(&mut self) {
        self.0 = None;
    }
}

impl Drop for TempKit {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub(super) fn write_private_atomic(
    dir: &Path,
    target: &Path,
    suffix: &str,
    bytes: &[u8],
) -> std::io::Result<()> {
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;

    let staging = dir.join(format!(".{}{suffix}", uuid::Uuid::new_v4()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(&staging)?;
    let mut guard = TempKit::new(staging.clone());
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&staging, target)?;
    guard.keep();
    Ok(())
}
