use std::path::PathBuf;

const KEPT_IN_URIS: &[u8] = b"-_.~/";

pub(crate) fn percent_encoded(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for byte in bytes {
        if byte.is_ascii_alphanumeric() || KEPT_IN_URIS.contains(byte) {
            out.push(char::from(*byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub(crate) fn file_uri(path_bytes: &[u8]) -> String {
    format!("file://{}", percent_encoded(path_bytes))
}

pub(crate) fn trash_info(path_bytes: &[u8], deleted: &str) -> String {
    format!(
        "[Trash Info]\nPath={}\nDeletionDate={deleted}\n",
        percent_encoded(path_bytes)
    )
}

pub(crate) fn deletion_date(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
) -> String {
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}")
}

pub(crate) fn trash_name(name: &str, attempt: u32) -> String {
    if attempt == 0 {
        return name.to_owned();
    }
    let number = attempt + 1;
    match name.rfind('.').filter(|dot| *dot > 0) {
        Some(dot) => format!("{}.{number}{}", &name[..dot], &name[dot..]),
        None => format!("{name}.{number}"),
    }
}

pub(crate) fn home_trash(
    xdg_data_home: Option<std::ffi::OsString>,
    home: Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    let data = xdg_data_home
        .map(PathBuf::from)
        .filter(|data| data.is_absolute())
        .or_else(|| {
            home.map(PathBuf::from)
                .filter(|home| home.is_absolute())
                .map(|home| home.join(".local/share"))
        })?;
    Some(data.join("Trash"))
}

#[cfg(unix)]
pub(crate) use on_unix::{NotTrashed, find_landed, local_deletion_date, trash_into};

#[cfg(unix)]
mod on_unix {
    use std::io::Write;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    use std::path::{Path, PathBuf};

    const NAME_ATTEMPTS: u32 = 1000;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum NotTrashed {
        Unsafe,
        Elsewhere,
    }

    pub(crate) fn local_deletion_date() -> String {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs() as libc::time_t);
        let mut parts: libc::tm = unsafe { std::mem::zeroed() };
        if unsafe { libc::localtime_r(&now, &mut parts) }.is_null() {
            return super::deletion_date(1970, 1, 1, 0, 0, 0);
        }
        super::deletion_date(
            parts.tm_year + 1900,
            (parts.tm_mon + 1) as u32,
            parts.tm_mday as u32,
            parts.tm_hour as u32,
            parts.tm_min as u32,
            parts.tm_sec as u32,
        )
    }

    fn open_private_root(path: &Path) -> Result<std::fs::File, NotTrashed> {
        use std::os::fd::{AsRawFd, FromRawFd};
        let check = |meta: std::fs::Metadata| {
            if meta.is_dir() && meta.uid() == unsafe { libc::geteuid() } && meta.mode() & 0o077 == 0
            {
                Ok(())
            } else {
                Err(NotTrashed::Unsafe)
            }
        };
        match std::fs::symlink_metadata(path) {
            Ok(meta) => check(meta)?,
            Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => {
                let _ = std::fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(path);
                match std::fs::symlink_metadata(path) {
                    Ok(meta) => check(meta)?,
                    Err(_) => return Err(NotTrashed::Elsewhere),
                }
            }
            Err(_) => return Err(NotTrashed::Elsewhere),
        }
        let c_path = std::ffi::CString::new(path.as_os_str().as_bytes())
            .map_err(|_| NotTrashed::Elsewhere)?;
        let raw = unsafe {
            libc::open(
                c_path.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if raw < 0 {
            return match std::io::Error::last_os_error().raw_os_error() {
                Some(libc::ELOOP | libc::ENOTDIR) => Err(NotTrashed::Unsafe),
                _ => Err(NotTrashed::Elsewhere),
            };
        }
        let dir = unsafe { std::fs::File::from_raw_fd(raw) };
        verify_private_fd(dir.as_raw_fd())?;
        Ok(dir)
    }

    fn open_private_child(
        parent: std::os::fd::RawFd,
        name: &str,
    ) -> Result<std::os::fd::OwnedFd, NotTrashed> {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        let c_name = std::ffi::CString::new(name).map_err(|_| NotTrashed::Elsewhere)?;
        let open_it = || unsafe {
            libc::openat(
                parent,
                c_name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        let mut raw = open_it();
        if raw < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT) {
            if unsafe { libc::mkdirat(parent, c_name.as_ptr(), 0o700) } == 0
                || std::io::Error::last_os_error().raw_os_error() == Some(libc::EEXIST)
            {
                raw = open_it();
            } else {
                return Err(NotTrashed::Elsewhere);
            }
        }
        if raw < 0 {
            return match std::io::Error::last_os_error().raw_os_error() {
                Some(libc::ELOOP | libc::ENOTDIR) => Err(NotTrashed::Unsafe),
                _ => Err(NotTrashed::Elsewhere),
            };
        }
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        verify_private_fd(fd.as_raw_fd())?;
        Ok(fd)
    }

    fn verify_private_fd(fd: std::os::fd::RawFd) -> Result<libc::stat, NotTrashed> {
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(fd, &raw mut stat) } != 0 {
            return Err(NotTrashed::Elsewhere);
        }
        let is_dir = (stat.st_mode & libc::S_IFMT) == libc::S_IFDIR;
        let owner_ok = stat.st_uid == unsafe { libc::geteuid() };
        let mode_ok = (stat.st_mode & 0o077) == 0;
        if is_dir && owner_ok && mode_ok {
            Ok(stat)
        } else {
            Err(NotTrashed::Unsafe)
        }
    }

    #[cfg(target_os = "macos")]
    fn rename_into_dir(
        src: &std::ffi::CStr,
        dir_fd: std::os::fd::RawFd,
        name: &std::ffi::CStr,
    ) -> bool {
        unsafe {
            libc::renameatx_np(
                libc::AT_FDCWD,
                src.as_ptr(),
                dir_fd,
                name.as_ptr(),
                libc::RENAME_EXCL,
            ) == 0
        }
    }

    #[cfg(target_os = "linux")]
    fn rename_into_dir(
        src: &std::ffi::CStr,
        dir_fd: std::os::fd::RawFd,
        name: &std::ffi::CStr,
    ) -> bool {
        unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                src.as_ptr(),
                dir_fd,
                name.as_ptr(),
                libc::RENAME_NOREPLACE,
            ) == 0
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    fn rename_into_dir(_: &std::ffi::CStr, _: std::os::fd::RawFd, _: &std::ffi::CStr) -> bool {
        false
    }

    fn entry_exists_in_dir(dir_fd: std::os::fd::RawFd, name: &std::ffi::CStr) -> bool {
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        unsafe {
            libc::fstatat(
                dir_fd,
                name.as_ptr(),
                &raw mut stat,
                libc::AT_SYMLINK_NOFOLLOW,
            ) == 0
        }
    }

    pub(crate) fn find_landed(folders: &[PathBuf], device: u64, inode: u64) -> Option<PathBuf> {
        const LOOKED_AT: usize = 10_000;
        folders.iter().find_map(|folder| {
            std::fs::read_dir(folder)
                .ok()?
                .flatten()
                .take(LOOKED_AT)
                .map(|entry| entry.path())
                .find(|candidate| {
                    std::fs::symlink_metadata(candidate)
                        .is_ok_and(|meta| meta.dev() == device && meta.ino() == inode)
                })
        })
    }

    pub(crate) fn trash_into(
        path: &Path,
        trash: &Path,
        deleted: &str,
    ) -> Result<PathBuf, NotTrashed> {
        use std::os::fd::{AsRawFd, FromRawFd};
        let elsewhere = NotTrashed::Elsewhere;
        let item = std::fs::symlink_metadata(path).map_err(|_| elsewhere)?;
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(elsewhere)?;
        let c_src = std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|_| elsewhere)?;
        let trash_fd = open_private_root(trash)?;
        let files_fd = open_private_child(trash_fd.as_raw_fd(), "files")?;
        let info_fd = open_private_child(trash_fd.as_raw_fd(), "info")?;
        let trash_meta = trash_fd.metadata().map_err(|_| elsewhere)?;
        if trash_meta.dev() != item.dev() {
            return Err(elsewhere);
        }
        let files = trash.join("files");
        let text = super::trash_info(path.as_os_str().as_bytes(), deleted);
        for attempt in 0..NAME_ATTEMPTS {
            let chosen = super::trash_name(name, attempt);
            let info_name = format!("{chosen}.trashinfo");
            let c_info = std::ffi::CString::new(info_name.as_str()).map_err(|_| elsewhere)?;
            let c_chosen = std::ffi::CString::new(chosen.as_str()).map_err(|_| elsewhere)?;
            let raw_info = unsafe {
                libc::openat(
                    info_fd.as_raw_fd(),
                    c_info.as_ptr(),
                    libc::O_WRONLY
                        | libc::O_CREAT
                        | libc::O_EXCL
                        | libc::O_NOFOLLOW
                        | libc::O_CLOEXEC,
                    0o600 as libc::c_uint,
                )
            };
            if raw_info < 0 {
                if std::io::Error::last_os_error().raw_os_error() == Some(libc::EEXIST) {
                    continue;
                }
                return Err(elsewhere);
            }
            let mut written = unsafe { std::fs::File::from_raw_fd(raw_info) };
            if written.write_all(text.as_bytes()).is_err() {
                drop(written);
                unsafe { libc::unlinkat(info_fd.as_raw_fd(), c_info.as_ptr(), 0) };
                return Err(elsewhere);
            }
            drop(written);
            if rename_into_dir(&c_src, files_fd.as_raw_fd(), &c_chosen) {
                return Ok(files.join(&chosen));
            }
            unsafe { libc::unlinkat(info_fd.as_raw_fd(), c_info.as_ptr(), 0) };
            if entry_exists_in_dir(files_fd.as_raw_fd(), &c_chosen) {
                continue;
            }
            return Err(elsewhere);
        }
        Err(elsewhere)
    }
}
