use std::path::Path;

use super::Trashed;

pub fn move_to_trash(path: &str) -> Trashed {
    let path = Path::new(path);
    if !path.is_absolute() {
        return Trashed::NotMoved;
    }
    os::move_to_trash(path)
}

pub type Opening = futures::future::BoxFuture<'static, bool>;

pub fn open_file_path(path: &str) -> Opening {
    let path = Path::new(path);
    if !path.is_absolute() {
        return Box::pin(std::future::ready(false));
    }
    #[cfg(target_os = "macos")]
    return os::open(path);
    #[cfg(not(target_os = "macos"))]
    Box::pin(std::future::ready(os::open(path)))
}

#[cfg(any(test, not(target_os = "macos")))]
mod links;
#[cfg(not(target_os = "macos"))]
pub use links::open_link;

pub fn reveal_path(path: &str) -> bool {
    let path = Path::new(path);
    path.is_absolute() && os::reveal(path)
}

#[cfg(any(test, all(unix, not(target_os = "macos"))))]
pub(crate) mod freedesktop {
    use std::path::PathBuf;

    const KEPT_IN_URIS: &[u8] = b"-_.~/";
    #[cfg(unix)]
    const NAME_ATTEMPTS: u32 = 1000;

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
    pub(crate) use on_unix::{find_landed, local_deletion_date, trash_into};

    #[cfg(not(windows))]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum NotTrashed {
        Unsafe,
        Elsewhere,
    }

    #[cfg(unix)]
    mod on_unix {
        use std::io::Write;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        use std::path::{Path, PathBuf};

        use super::NotTrashed;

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
                if meta.is_dir()
                    && meta.uid() == unsafe { libc::geteuid() }
                    && meta.mode() & 0o077 == 0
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
            let c_src =
                std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|_| elsewhere)?;
            let trash_fd = open_private_root(trash)?;
            let files_fd = open_private_child(trash_fd.as_raw_fd(), "files")?;
            let info_fd = open_private_child(trash_fd.as_raw_fd(), "info")?;
            let trash_meta = trash_fd.metadata().map_err(|_| elsewhere)?;
            if trash_meta.dev() != item.dev() {
                return Err(elsewhere);
            }
            let files = trash.join("files");
            let text = super::trash_info(path.as_os_str().as_bytes(), deleted);
            for attempt in 0..super::NAME_ATTEMPTS {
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
}

#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
fn reap_later(name: &str, child: std::process::Child) {
    reap_with(name, child, |job| {
        crate::counted::thread_under(name, crate::counted::token(), job)
    });
}

#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
fn reap_with(
    name: &str,
    child: std::process::Child,
    watch: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()>,
) {
    let held = std::sync::Arc::new(std::sync::Mutex::new(Some(child)));
    let watched = std::sync::Arc::clone(&held);
    let reaped = watch(Box::new(move || reap_held(&watched)));
    if let Err(problem) = reaped {
        log::debug!("a {name} helper wasn't watched, so it's reaped here: {problem}");
        reap_held(&held);
    }
}

#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
fn reap_held(held: &std::sync::Mutex<Option<std::process::Child>>) {
    let taken = held
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if let Some(mut child) = taken {
        let _ = child.wait();
    }
}

#[cfg(target_os = "macos")]
mod os {
    use std::path::{Path, PathBuf};

    use super::Trashed;

    pub fn move_to_trash(path: &Path) -> Trashed {
        match path.to_str() {
            Some(text) => crate::native_ui::mac::move_to_trash(text),
            None => Trashed::NotMoved,
        }
    }

    pub fn open(path: &Path) -> super::Opening {
        let opening = ardia_engine::macos::platform::open_path(path);
        Box::pin(async move {
            opening.await.unwrap_or_else(|problem| {
                log::warn!("couldn't open a file: {problem}");
                false
            })
        })
    }

    pub fn reveal(path: &Path) -> bool {
        ardia_engine::macos::platform::reveal_in_finder(&[PathBuf::from(path)]).unwrap_or_else(
            |problem| {
                log::warn!("couldn't show a file in Finder: {problem}");
                false
            },
        )
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod os {
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    use super::Trashed;

    const TOOL_FOLDERS: [&str; 4] = [
        "/usr/bin",
        "/bin",
        "/usr/local/bin",
        "/run/current-system/sw/bin",
    ];

    fn trusted_tool_owner(uid: u32) -> bool {
        uid == 0 || uid == unsafe { libc::geteuid() }
    }

    fn safe_step_chain(path: &Path, stop: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        if !path.is_absolute() || !path.starts_with(stop) {
            return false;
        }
        let mut cursor = stop.to_path_buf();
        let Ok(rest) = path.strip_prefix(stop) else {
            return false;
        };
        let check_dir = |step: &Path| {
            std::fs::symlink_metadata(step).is_ok_and(|meta| {
                trusted_tool_owner(meta.uid())
                    && (meta.is_symlink() || (meta.is_dir() && meta.mode() & 0o022 == 0))
            })
        };
        if !check_dir(&cursor) {
            return false;
        }
        for part in rest.components() {
            if !matches!(part, std::path::Component::Normal(_)) {
                return false;
            }
            cursor.push(part);
            if !check_dir(&cursor) {
                return false;
            }
        }
        true
    }

    fn safe_tool_folder_under(folder: &Path, stop: &Path) -> Option<PathBuf> {
        use std::os::unix::fs::MetadataExt;
        if !safe_step_chain(folder, stop) {
            return None;
        }
        let resolved = std::fs::canonicalize(folder).ok()?;
        (safe_step_chain(&resolved, stop)
            && std::fs::metadata(&resolved).is_ok_and(|meta| {
                meta.is_dir() && trusted_tool_owner(meta.uid()) && meta.mode() & 0o022 == 0
            }))
        .then_some(resolved)
    }

    fn safe_tool_file_under(path: &Path, stop: &Path) -> Option<PathBuf> {
        use std::os::unix::fs::MetadataExt;
        if !std::fs::symlink_metadata(path).is_ok_and(|meta| trusted_tool_owner(meta.uid())) {
            return None;
        }
        let resolved = std::fs::canonicalize(path).ok()?;
        let parent = resolved.parent()?;
        (safe_step_chain(parent, stop)
            && std::fs::metadata(&resolved).is_ok_and(|meta| {
                meta.is_file()
                    && trusted_tool_owner(meta.uid())
                    && meta.mode() & 0o022 == 0
                    && meta.mode() & 0o111 != 0
            }))
        .then_some(resolved)
    }

    pub(super) fn safe_path_env_under(
        path_env: Option<&std::ffi::OsStr>,
        stop: &Path,
    ) -> std::ffi::OsString {
        let mut folders: Vec<PathBuf> = TOOL_FOLDERS
            .iter()
            .filter_map(|folder| safe_tool_folder_under(Path::new(folder), stop))
            .filter(|resolved| !resolved.as_os_str().as_bytes().contains(&b':'))
            .collect();
        if let Some(path) = path_env {
            for folder in std::env::split_paths(path) {
                if let Some(resolved) = safe_tool_folder_under(&folder, stop)
                    && !resolved.as_os_str().as_bytes().contains(&b':')
                    && !folders.iter().any(|kept| kept == &resolved)
                {
                    folders.push(resolved);
                }
            }
        }
        if folders.is_empty() {
            return std::ffi::OsString::from("/nonexistent");
        }
        std::env::join_paths(folders).unwrap_or_else(|_| std::ffi::OsString::from("/nonexistent"))
    }

    pub(super) fn tool_in(
        name: &str,
        path_env: Option<&std::ffi::OsStr>,
        stop: &Path,
    ) -> Option<PathBuf> {
        let searched = path_env
            .map(|path| std::env::split_paths(path).collect::<Vec<_>>())
            .unwrap_or_default();
        TOOL_FOLDERS
            .iter()
            .map(PathBuf::from)
            .chain(searched)
            .filter_map(|folder| safe_tool_folder_under(&folder, stop))
            .map(|folder| folder.join(name))
            .find_map(|candidate| safe_tool_file_under(&candidate, stop))
    }

    fn tool(name: &str) -> Option<PathBuf> {
        tool_in(name, std::env::var_os("PATH").as_deref(), Path::new("/"))
    }

    fn quiet(program: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .env(
                "PATH",
                safe_path_env_under(std::env::var_os("PATH").as_deref(), Path::new("/")),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    fn volume_trashes(path: &Path, device: u64, home: Option<PathBuf>) -> Vec<PathBuf> {
        use std::os::unix::fs::MetadataExt;
        let uid = unsafe { libc::geteuid() };
        let parent = path
            .parent()
            .and_then(|folder| std::fs::canonicalize(folder).ok())
            .or_else(|| path.parent().map(Path::to_path_buf));
        let top = parent.as_deref().and_then(|start| {
            start
                .ancestors()
                .take_while(|folder| {
                    std::fs::metadata(folder).is_ok_and(|meta| meta.dev() == device)
                })
                .last()
                .map(Path::to_path_buf)
        });
        home.map(|trash| trash.join("files"))
            .into_iter()
            .chain(top.into_iter().flat_map(|top| {
                [
                    top.join(format!(".Trash-{uid}")).join("files"),
                    top.join(".Trash").join(uid.to_string()).join("files"),
                ]
            }))
            .collect()
    }

    fn gio_trash(path: &Path, home: Option<PathBuf>) -> Trashed {
        use std::os::unix::fs::MetadataExt;
        let Some(gio) = tool("gio") else {
            return Trashed::NotMoved;
        };
        let Ok(before) = std::fs::symlink_metadata(path) else {
            return Trashed::NotMoved;
        };
        let mut command = quiet(&gio);
        command.arg("trash").arg("--").arg(path);
        let finished = crate::spawn::spawn(&mut command).and_then(|mut child| child.wait());
        if !finished.is_ok_and(|status| status.success()) || std::fs::symlink_metadata(path).is_ok()
        {
            return Trashed::NotMoved;
        }
        let folders = volume_trashes(path, before.dev(), home);
        gio_landing(super::freedesktop::find_landed(
            &folders,
            before.dev(),
            before.ino(),
        ))
    }

    pub(super) fn gio_landing(landed: Option<PathBuf>) -> Trashed {
        match landed {
            Some(landed) => Trashed::Moved {
                landed: Some(landed),
            },
            None => {
                log::warn!("gio moved an item to the Trash where Ardia couldn't find it again");
                Trashed::Moved { landed: None }
            }
        }
    }

    pub fn move_to_trash(path: &Path) -> Trashed {
        if !path.is_absolute() || std::fs::symlink_metadata(path).is_err() {
            return Trashed::NotMoved;
        }
        let trash = super::freedesktop::home_trash(
            std::env::var_os("XDG_DATA_HOME"),
            std::env::var_os("HOME"),
        );
        let deleted = super::freedesktop::local_deletion_date();
        trash_with(path, trash, &deleted, gio_trash)
    }

    pub(super) fn trash_with(
        path: &Path,
        trash: Option<PathBuf>,
        deleted: &str,
        gio: impl FnOnce(&Path, Option<PathBuf>) -> Trashed,
    ) -> Trashed {
        use super::freedesktop::NotTrashed;
        let tried = match &trash {
            Some(trash) => super::freedesktop::trash_into(path, trash, deleted),
            None => Err(NotTrashed::Elsewhere),
        };
        match tried {
            Ok(landed) => Trashed::Moved {
                landed: Some(landed),
            },
            Err(NotTrashed::Unsafe) => {
                log::warn!(
                    "the Trash folder is a link or other users can reach it, so nothing was moved"
                );
                Trashed::NotMoved
            }
            Err(NotTrashed::Elsewhere) => gio(path, trash),
        }
    }

    fn xdg_open(path: &Path) -> bool {
        let Some(opener) = tool("xdg-open") else {
            log::info!("xdg-open isn't installed, so a file couldn't be opened");
            return false;
        };
        let mut command = quiet(&opener);
        command.arg(path);
        match crate::spawn::spawn(&mut command) {
            Ok(child) => {
                super::reap_later("open-file", child);
                true
            }
            Err(problem) => {
                log::warn!("couldn't open a file: {problem}");
                false
            }
        }
    }

    pub fn open(path: &Path) -> bool {
        xdg_open(path)
    }

    fn show_items(path: &Path) -> bool {
        let Some(sender) = tool("dbus-send") else {
            return false;
        };
        let mut command = quiet(&sender);
        command
            .arg("--session")
            .arg("--print-reply")
            .arg("--dest=org.freedesktop.FileManager1")
            .arg("--type=method_call")
            .arg("/org/freedesktop/FileManager1")
            .arg("org.freedesktop.FileManager1.ShowItems")
            .arg(format!(
                "array:string:{}",
                super::freedesktop::file_uri(path.as_os_str().as_bytes())
            ))
            .arg("string:");
        crate::spawn::spawn(&mut command)
            .and_then(|mut child| child.wait())
            .is_ok_and(|status| status.success())
    }

    pub fn reveal(path: &Path) -> bool {
        reveal_with(path, |name| tool(name).is_some())
    }

    pub(super) fn reveal_with(path: &Path, installed: impl Fn(&str) -> bool) -> bool {
        if !installed("dbus-send") && !installed("xdg-open") {
            log::info!("neither dbus-send nor xdg-open is installed, so a file couldn't be shown");
            return false;
        }
        if std::fs::symlink_metadata(path).is_err() {
            return path.parent().is_some_and(xdg_open);
        }
        let path = path.to_path_buf();
        let started =
            crate::counted::thread_under("reveal-file", crate::counted::token(), move || {
                if !show_items(&path)
                    && let Some(folder) = path.parent()
                {
                    xdg_open(folder);
                }
            });
        started.is_ok()
    }
}

#[cfg(windows)]
mod os {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    use super::Trashed;

    fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
        text.encode_wide().chain([0]).collect()
    }

    pub fn move_to_trash(path: &Path) -> Trashed {
        if !path.is_absolute() || std::fs::symlink_metadata(path).is_err() {
            return Trashed::NotMoved;
        }
        let owned = path.to_path_buf();
        let carried = crate::counted::carried();
        let recycled = std::thread::Builder::new()
            .name("move-to-trash".into())
            .spawn(move || {
                let _counting = carried.enter();
                super::recycle::recycle(&owned)
            })
            .ok()
            .and_then(|worker| worker.join().ok())
            .flatten();
        match recycled {
            Some(landed) if std::fs::symlink_metadata(path).is_err() => Trashed::Moved { landed },
            _ => Trashed::NotMoved,
        }
    }

    pub fn open(path: &Path) -> bool {
        let verb = wide(std::ffi::OsStr::new("open"));
        let file = wide(path.as_os_str());
        let opened = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        opened as isize > 32
    }

    fn explorer() -> PathBuf {
        std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .filter(|root| root.is_absolute())
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
            .join("explorer.exe")
    }

    pub fn reveal(path: &Path) -> bool {
        let Some(text) = path.to_str().filter(|text| !text.contains(['"', '\0'])) else {
            return false;
        };
        if std::fs::symlink_metadata(path).is_err() {
            return path.parent().is_some_and(open);
        }
        let mut command = Command::new(explorer());
        command.raw_arg(format!("/select,\"{text}\""));
        match crate::spawn::spawn(&mut command) {
            Ok(child) => {
                super::reap_later("reveal-file", child);
                true
            }
            Err(problem) => {
                log::warn!("couldn't show a file in Explorer: {problem}");
                false
            }
        }
    }
}

#[cfg(windows)]
pub(crate) mod recycle {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
        CoInitializeEx, CoTaskMemFree, CoUninitialize,
    };
    use windows::Win32::UI::Shell::{
        FILEOPERATION_FLAGS, FOF_ALLOWUNDO, FOF_NO_UI, FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE,
        FileOperation, IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl,
        IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH, TSF_DELETE_RECYCLE_IF_POSSIBLE,
    };
    use windows_core::{HRESULT, PCWSTR, Ref};

    const ABORTED: HRESULT = HRESULT(0x8000_4004_u32 as i32);

    pub fn recycles(flags: u32) -> bool {
        flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 != 0
    }

    #[windows_core::implement(IFileOperationProgressSink)]
    pub struct RecycleOnly {
        pub refused: Arc<AtomicBool>,
        pub landed: Arc<Mutex<Option<PathBuf>>>,
    }

    impl IFileOperationProgressSink_Impl for RecycleOnly_Impl {
        fn StartOperations(&self) -> windows_core::Result<()> {
            Ok(())
        }
        fn FinishOperations(&self, _result: HRESULT) -> windows_core::Result<()> {
            Ok(())
        }
        fn PreRenameItem(
            &self,
            _flags: u32,
            _item: Ref<IShellItem>,
            _name: &PCWSTR,
        ) -> windows_core::Result<()> {
            Ok(())
        }
        fn PostRenameItem(
            &self,
            _flags: u32,
            _item: Ref<IShellItem>,
            _name: &PCWSTR,
            _result: HRESULT,
            _created: Ref<IShellItem>,
        ) -> windows_core::Result<()> {
            Ok(())
        }
        fn PreMoveItem(
            &self,
            _flags: u32,
            _item: Ref<IShellItem>,
            _folder: Ref<IShellItem>,
            _name: &PCWSTR,
        ) -> windows_core::Result<()> {
            Ok(())
        }
        fn PostMoveItem(
            &self,
            _flags: u32,
            _item: Ref<IShellItem>,
            _folder: Ref<IShellItem>,
            _name: &PCWSTR,
            _result: HRESULT,
            _created: Ref<IShellItem>,
        ) -> windows_core::Result<()> {
            Ok(())
        }
        fn PreCopyItem(
            &self,
            _flags: u32,
            _item: Ref<IShellItem>,
            _folder: Ref<IShellItem>,
            _name: &PCWSTR,
        ) -> windows_core::Result<()> {
            Ok(())
        }
        fn PostCopyItem(
            &self,
            _flags: u32,
            _item: Ref<IShellItem>,
            _folder: Ref<IShellItem>,
            _name: &PCWSTR,
            _result: HRESULT,
            _created: Ref<IShellItem>,
        ) -> windows_core::Result<()> {
            Ok(())
        }
        fn PreDeleteItem(&self, flags: u32, _item: Ref<IShellItem>) -> windows_core::Result<()> {
            if recycles(flags) {
                return Ok(());
            }
            self.refused.store(true, Ordering::SeqCst);
            Err(ABORTED.into())
        }
        fn PostDeleteItem(
            &self,
            _flags: u32,
            _item: Ref<IShellItem>,
            result: HRESULT,
            created: Ref<IShellItem>,
        ) -> windows_core::Result<()> {
            if result.is_ok()
                && let Some(item) = created.as_ref()
                && let Ok(name) = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }
            {
                let path = PathBuf::from(OsString::from_wide(unsafe { name.as_wide() }));
                unsafe { CoTaskMemFree(Some(name.0.cast())) };
                if let Ok(mut slot) = self.landed.lock() {
                    *slot = Some(path);
                }
            }
            Ok(())
        }
        fn PreNewItem(
            &self,
            _flags: u32,
            _folder: Ref<IShellItem>,
            _name: &PCWSTR,
        ) -> windows_core::Result<()> {
            Ok(())
        }
        fn PostNewItem(
            &self,
            _flags: u32,
            _folder: Ref<IShellItem>,
            _name: &PCWSTR,
            _template: &PCWSTR,
            _attributes: u32,
            _result: HRESULT,
            _created: Ref<IShellItem>,
        ) -> windows_core::Result<()> {
            Ok(())
        }
        fn UpdateProgress(&self, _total: u32, _done: u32) -> windows_core::Result<()> {
            Ok(())
        }
        fn ResetTimer(&self) -> windows_core::Result<()> {
            Ok(())
        }
        fn PauseTimer(&self) -> windows_core::Result<()> {
            Ok(())
        }
        fn ResumeTimer(&self) -> windows_core::Result<()> {
            Ok(())
        }
    }

    pub(super) struct Apartment;

    #[cfg(test)]
    thread_local! {
        pub(super) static LEFT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    impl Apartment {
        fn enter() -> Option<Apartment> {
            Apartment::admit(unsafe {
                CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
            })
        }

        pub(super) fn admit(entered: HRESULT) -> Option<Apartment> {
            if entered.is_ok() {
                Some(Apartment)
            } else {
                None
            }
        }
    }

    impl Drop for Apartment {
        fn drop(&mut self) {
            #[cfg(test)]
            LEFT.with(|left| left.set(left.get() + 1));
            unsafe { CoUninitialize() };
        }
    }

    pub fn recycle(path: &Path) -> Option<Option<PathBuf>> {
        let _apartment = Apartment::enter()?;
        recycle_in_apartment(path).ok().flatten()
    }

    fn recycle_in_apartment(path: &Path) -> windows_core::Result<Option<Option<PathBuf>>> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let item: IShellItem = unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None)? };
        let operation: IFileOperation =
            unsafe { CoCreateInstance(&FileOperation, None, CLSCTX_ALL)? };
        let flags = FILEOPERATION_FLAGS(
            FOF_ALLOWUNDO.0 | FOF_NO_UI.0 | FOFX_RECYCLEONDELETE.0 | FOFX_EARLYFAILURE.0,
        );
        unsafe { operation.SetOperationFlags(flags)? };
        let refused = Arc::new(AtomicBool::new(false));
        let landed = Arc::new(Mutex::new(None));
        let sink: IFileOperationProgressSink = RecycleOnly {
            refused: Arc::clone(&refused),
            landed: Arc::clone(&landed),
        }
        .into();
        let cookie = unsafe { operation.Advise(&sink)? };
        let deleted = unsafe { operation.DeleteItem(&item, None::<&IFileOperationProgressSink>) }
            .and_then(|()| unsafe { operation.PerformOperations() });
        let _ = unsafe { operation.Unadvise(cookie) };
        let aborted = unsafe { operation.GetAnyOperationsAborted() }
            .map_or(true, |aborted| aborted.as_bool());
        if deleted.is_ok() && !aborted && !refused.load(Ordering::SeqCst) {
            Ok(Some(landed.lock().ok().and_then(|mut slot| slot.take())))
        } else {
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::PathBuf;

    use super::freedesktop::{
        deletion_date, file_uri, home_trash, percent_encoded, trash_info, trash_name,
    };

    #[test]
    fn a_trash_path_keeps_slashes_and_plain_letters_and_escapes_the_rest() {
        assert_eq!(
            percent_encoded(b"/home/a/My File.txt"),
            "/home/a/My%20File.txt"
        );
        assert_eq!(
            percent_encoded("/tmp/café#1%".as_bytes()),
            "/tmp/caf%C3%A9%231%25"
        );
        assert_eq!(percent_encoded(b"a-b_c.d~e"), "a-b_c.d~e");
        assert_eq!(file_uri(b"/x/a b"), "file:///x/a%20b");
    }

    #[test]
    fn a_trash_info_names_where_the_item_came_from_and_when() {
        let date = deletion_date(2026, 3, 7, 9, 5, 1);
        assert_eq!(date, "2026-03-07T09:05:01");
        assert_eq!(
            trash_info(b"/home/a/b c", &date),
            "[Trash Info]\nPath=/home/a/b%20c\nDeletionDate=2026-03-07T09:05:01\n"
        );
    }

    #[test]
    fn a_taken_trash_name_gets_a_number_before_its_extension() {
        assert_eq!(trash_name("report.pdf", 0), "report.pdf");
        assert_eq!(trash_name("report.pdf", 1), "report.2.pdf");
        assert_eq!(trash_name("archive.tar.gz", 2), "archive.tar.3.gz");
        assert_eq!(trash_name(".bashrc", 1), ".bashrc.2");
        assert_eq!(trash_name("README", 4), "README.5");
    }

    #[test]
    fn the_home_trash_follows_xdg_data_home_then_home() {
        let absolute = if cfg!(windows) { r"C:\data" } else { "/data" };
        let home = if cfg!(windows) { r"C:\home" } else { "/home/a" };
        assert_eq!(
            home_trash(Some(OsString::from(absolute)), Some(OsString::from(home))),
            Some(PathBuf::from(absolute).join("Trash"))
        );
        assert_eq!(
            home_trash(Some(OsString::from("relative")), Some(OsString::from(home))),
            Some(PathBuf::from(home).join(".local/share").join("Trash"))
        );
        assert_eq!(home_trash(None, Some(OsString::from("relative"))), None);
        assert_eq!(home_trash(None, None), None);
    }

    #[test]
    fn a_relative_path_is_never_opened_revealed_or_trashed() {
        assert!(!futures::executor::block_on(super::open_file_path(
            "relative/file.txt"
        )));
        assert!(!super::reveal_path("relative/file.txt"));
        assert_eq!(
            super::move_to_trash("relative/file.txt"),
            super::Trashed::NotMoved
        );
    }

    #[cfg(unix)]
    mod freedesktop {
        use std::os::unix::fs::PermissionsExt;

        use super::super::freedesktop::{local_deletion_date, trash_into};

        #[test]
        fn the_deletion_date_is_local_seconds_without_a_zone() {
            let date = local_deletion_date();
            assert_eq!(date.len(), 19, "{date}");
            assert_eq!(&date[10..11], "T");
            assert!(date[..4].parse::<i32>().is_ok_and(|year| year >= 2024));
        }

        #[test]
        fn an_item_lands_in_files_with_its_info_beside_it() {
            let dir = tempfile::tempdir().expect("dir");
            let trash = dir.path().join("Trash");
            let item = dir.path().join("my report.pdf");
            std::fs::write(&item, b"pdf").expect("item");
            let landed =
                trash_into(&item, &trash, "2026-01-02T03:04:05").expect("moved to the trash");
            assert_eq!(landed, trash.join("files/my report.pdf"));
            assert!(!item.exists());
            assert_eq!(std::fs::read(&landed).expect("landed"), b"pdf");
            let info =
                std::fs::read_to_string(trash.join("info/my report.pdf.trashinfo")).expect("info");
            assert!(info.starts_with("[Trash Info]\nPath="));
            assert!(info.contains("my%20report.pdf\n"));
            assert!(info.ends_with("DeletionDate=2026-01-02T03:04:05\n"));
            for folder in ["files", "info"] {
                let mode = std::fs::metadata(trash.join(folder))
                    .expect("folder")
                    .permissions()
                    .mode();
                assert_eq!(mode & 0o777, 0o700, "{folder} is private");
            }
        }

        #[test]
        fn a_second_item_with_the_same_name_gets_its_own_slot() {
            let dir = tempfile::tempdir().expect("dir");
            let trash = dir.path().join("Trash");
            for (folder, body) in [("a", "first"), ("b", "second")] {
                let parent = dir.path().join(folder);
                std::fs::create_dir(&parent).expect("parent");
                std::fs::write(parent.join("notes.txt"), body).expect("item");
            }
            let first = trash_into(&dir.path().join("a/notes.txt"), &trash, "d").expect("first");
            std::fs::remove_file(trash.join("info/notes.txt.trashinfo")).expect("orphan");
            let second = trash_into(&dir.path().join("b/notes.txt"), &trash, "d").expect("second");
            assert_eq!(first, trash.join("files/notes.txt"));
            assert_eq!(second, trash.join("files/notes.2.txt"));
            assert_eq!(std::fs::read_to_string(first).expect("first"), "first");
            assert_eq!(std::fs::read_to_string(second).expect("second"), "second");
            assert!(!trash.join("info/notes.txt.trashinfo").exists());
            assert!(trash.join("info/notes.2.txt.trashinfo").exists());
        }

        #[test]
        fn a_trash_others_can_reach_or_a_linked_one_is_never_used() {
            let dir = tempfile::tempdir().expect("dir");
            let item = dir.path().join("notes.txt");
            std::fs::write(&item, "mine").expect("item");
            let open = dir.path().join("OpenTrash");
            std::fs::create_dir_all(open.join("files")).expect("files");
            std::fs::create_dir_all(open.join("info")).expect("info");
            for folder in [open.clone(), open.join("files"), open.join("info")] {
                std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700))
                    .expect("private");
            }
            std::fs::set_permissions(open.join("files"), std::fs::Permissions::from_mode(0o755))
                .expect("readable by others");
            assert!(
                trash_into(&item, &open, "d") == Err(super::super::freedesktop::NotTrashed::Unsafe)
            );
            std::fs::set_permissions(open.join("files"), std::fs::Permissions::from_mode(0o700))
                .expect("private again");
            std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o750))
                .expect("group can enter");
            assert!(
                trash_into(&item, &open, "d") == Err(super::super::freedesktop::NotTrashed::Unsafe)
            );
            let real = dir.path().join("Elsewhere");
            std::fs::create_dir_all(&real).expect("real");
            let linked = dir.path().join("LinkedTrash");
            std::os::unix::fs::symlink(&real, &linked).expect("link");
            assert!(
                trash_into(&item, &linked, "d")
                    == Err(super::super::freedesktop::NotTrashed::Unsafe)
            );
            let inner = dir.path().join("InnerLink");
            std::fs::create_dir(&inner).expect("trash");
            std::fs::set_permissions(&inner, std::fs::Permissions::from_mode(0o700)).expect("mode");
            std::os::unix::fs::symlink(&real, inner.join("files")).expect("files link");
            assert!(
                trash_into(&item, &inner, "d")
                    == Err(super::super::freedesktop::NotTrashed::Unsafe)
            );
            assert_eq!(std::fs::read_to_string(&item).expect("kept"), "mine");
            assert!(std::fs::read_dir(&real).expect("real").next().is_none());
        }

        #[test]
        fn a_folder_moves_whole_and_a_missing_item_moves_nothing() {
            let dir = tempfile::tempdir().expect("dir");
            let trash = dir.path().join("Trash");
            let folder = dir.path().join("plugin-data");
            std::fs::create_dir_all(folder.join("inner")).expect("folder");
            std::fs::write(folder.join("inner/state.json"), "{}").expect("file");
            let landed = trash_into(&folder, &trash, "d").expect("moved");
            assert!(landed.join("inner/state.json").is_file());
            assert!(trash_into(&dir.path().join("gone"), &trash, "d").is_err());
            assert!(
                std::fs::read_dir(trash.join("info"))
                    .expect("info")
                    .flatten()
                    .all(|entry| entry.file_name() == "plugin-data.trashinfo")
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_delete_that_would_not_reach_the_recycle_bin_is_refused() {
        use super::recycle::recycles;
        assert!(recycles(0x80));
        assert!(!recycles(0));
        assert!(!recycles(0x40));
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_trash_either_moves_the_file_or_leaves_it_whole() {
        let dir = tempfile::tempdir().expect("dir");
        let item = std::fs::canonicalize(dir.path())
            .expect("real")
            .join("draft.txt");
        std::fs::write(&item, b"keep me").expect("item");
        let trashed = super::move_to_trash(&item.to_string_lossy());
        if trashed.moved() {
            assert!(!item.exists());
        } else {
            assert_eq!(std::fs::read(&item).expect("still there"), b"keep me");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_trashed_item_is_found_again_by_its_identity_alone() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().expect("dir");
        let files = dir.path().join("files");
        std::fs::create_dir(&files).expect("files");
        std::fs::write(files.join("other.txt"), "other").expect("other");
        let landed = files.join("renamed by gio.txt");
        std::fs::write(&landed, "mine").expect("landed");
        let meta = std::fs::metadata(&landed).expect("meta");
        let missing = dir.path().join("missing");
        assert_eq!(
            super::freedesktop::find_landed(
                &[missing.clone(), files.clone()],
                meta.dev(),
                meta.ino()
            ),
            Some(landed)
        );
        assert_eq!(
            super::freedesktop::find_landed(&[missing, files], meta.dev(), meta.ino() + 1_000_000),
            None
        );
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn revealing_without_any_helper_installed_reports_failure() {
        let dir = tempfile::tempdir().expect("dir");
        let item = dir.path().join("shown.txt");
        std::fs::write(&item, "x").expect("item");
        assert!(!super::os::reveal_with(&item, |_| false));
        assert!(!super::os::reveal_with(&dir.path().join("gone"), |_| false));
    }

    #[cfg(windows)]
    #[test]
    fn a_failed_com_start_never_leaves_an_apartment_it_never_entered() {
        let left = || super::recycle::LEFT.with(std::cell::Cell::get);
        let before = left();
        let refused = windows_core::HRESULT(0x8001_0106_u32 as i32);
        assert!(super::recycle::Apartment::admit(refused).is_none());
        assert_eq!(left(), before);
    }

    #[cfg(any(windows, all(unix, not(target_os = "macos"))))]
    #[test]
    fn a_helper_no_thread_could_watch_is_reaped_where_it_was_started() {
        let child = if cfg!(windows) {
            std::process::Command::new("cmd")
                .args(["/C", "exit 0"])
                .spawn()
        } else {
            std::process::Command::new("/bin/sh")
                .args(["-c", "exit 0"])
                .spawn()
        }
        .expect("helper");
        let pid = child.id();
        super::reap_with("test-helper", child, |_| {
            Err(std::io::Error::other("no threads"))
        });
        #[cfg(unix)]
        {
            let pid = libc::pid_t::try_from(pid).expect("pid");
            let mut status = 0;
            let waited = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
            assert_eq!(
                waited, -1,
                "the helper was already reaped, so nothing is left to wait on"
            );
        }
        #[cfg(windows)]
        let _ = pid;
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn an_unsafe_trash_ends_the_move_without_handing_it_to_gio() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("dir");
        let item = dir.path().join("notes.txt");
        std::fs::write(&item, "mine").expect("item");
        let trash = dir.path().join("Trash");
        std::fs::create_dir_all(trash.join("files")).expect("files");
        std::fs::create_dir_all(trash.join("info")).expect("info");
        std::fs::set_permissions(&trash, std::fs::Permissions::from_mode(0o777)).expect("open");
        let moved = super::os::trash_with(&item, Some(trash), "d", |_, _| {
            panic!("gio must not run against a Trash Ardia refused")
        });
        assert_eq!(moved, super::Trashed::NotMoved);
        assert_eq!(std::fs::read_to_string(&item).expect("kept"), "mine");
        let elsewhere = super::os::trash_with(&item, None, "d", |_, _| super::Trashed::NotMoved);
        assert_eq!(elsewhere, super::Trashed::NotMoved);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn a_gio_trash_ardia_cant_find_again_is_moved_to_an_unknown_place() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;
        assert_eq!(
            super::os::gio_landing(None),
            super::Trashed::Moved { landed: None }
        );
        let raw = std::path::PathBuf::from(OsString::from_vec(b"/t/files/\xff".to_vec()));
        assert_eq!(
            super::os::gio_landing(Some(raw.clone())),
            super::Trashed::Moved { landed: Some(raw) }
        );
        assert_eq!(
            super::os::gio_landing(Some(std::path::PathBuf::from("/t/files/a"))),
            super::Trashed::Moved {
                landed: Some(std::path::PathBuf::from("/t/files/a"))
            }
        );
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn an_uncreatable_home_trash_allows_gio_fallback_and_tool_refuses_shared_path_dirs() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("dir");
        let root = std::fs::canonicalize(dir.path()).expect("root");
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).expect("root mode");
        let item = root.join("notes.txt");
        std::fs::write(&item, "mine").expect("item");
        let locked = root.join("not-a-dir");
        std::fs::write(&locked, b"file").expect("locked");
        let mut called_gio = false;
        let moved = super::os::trash_with(&item, Some(locked.join("Trash")), "d", |_, _| {
            called_gio = true;
            super::Trashed::NotMoved
        });
        assert_eq!(moved, super::Trashed::NotMoved);
        assert!(called_gio);

        let shared_parent = root.join("shared-parent");
        let nested_under_shared = shared_parent.join("bin");
        let private_bin = root.join("private-bin");
        std::fs::create_dir_all(&nested_under_shared).expect("shared");
        std::fs::create_dir(&private_bin).expect("private");
        let helper = "ardia-unique-helper-probe";
        for folder in [&nested_under_shared, &private_bin] {
            let file = folder.join(helper);
            std::fs::write(&file, "#!/bin/sh\n").expect("write");
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).expect("exec");
        }
        std::fs::set_permissions(&nested_under_shared, std::fs::Permissions::from_mode(0o700))
            .expect("nested mode");
        std::fs::set_permissions(&shared_parent, std::fs::Permissions::from_mode(0o777))
            .expect("shared parent mode");
        std::fs::set_permissions(&private_bin, std::fs::Permissions::from_mode(0o700))
            .expect("private mode");
        let path_env = std::env::join_paths([&nested_under_shared, &private_bin]).expect("join");
        assert_eq!(
            super::os::tool_in(helper, Some(&path_env), &root),
            Some(private_bin.join(helper))
        );
        let safe_env = super::os::safe_path_env_under(Some(&path_env), &root);
        let kept: Vec<_> = std::env::split_paths(&safe_env).collect();
        assert!(!kept.contains(&nested_under_shared));
        assert!(kept.contains(&private_bin));
        let shared_only = std::env::join_paths([&nested_under_shared]).expect("shared only");
        assert_eq!(
            super::os::tool_in(helper, Some(&shared_only), std::path::Path::new("/")),
            None
        );
    }
}
