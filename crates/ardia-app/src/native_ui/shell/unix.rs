use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use oo7::zbus;

use crate::native_ui::shell::{
    BUS_TIMEOUT, FILE_MANAGER_TIMEOUT, GIO_TIMEOUT, PORTAL_TIMEOUT, REVEAL_TIMEOUT,
};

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
            .take_while(|folder| std::fs::metadata(folder).is_ok_and(|meta| meta.dev() == device))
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
    if !finished.is_ok_and(|status| status.success()) || std::fs::symlink_metadata(path).is_ok() {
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
    let trash =
        super::freedesktop::home_trash(std::env::var_os("XDG_DATA_HOME"), std::env::var_os("HOME"));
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

pub(super) fn start_opener(
    mut expired: impl FnMut() -> bool,
    mut start: impl FnMut() -> std::io::Result<Child>,
) -> std::io::Result<Child> {
    crate::spawn::retry_busy(
        || {
            if expired() {
                return Err(std::io::ErrorKind::TimedOut.into());
            }
            start()
        },
        std::thread::sleep,
    )
}

fn xdg_open(path: &Path, expires: Option<Instant>) -> Option<Child> {
    let Some(opener) = tool("xdg-open") else {
        log::info!("xdg-open isn't installed, so a file couldn't be opened");
        return None;
    };
    let mut command = quiet(&opener);
    command.arg(path);
    start_opener(
        || expires.is_some_and(|end| Instant::now() >= end),
        || command.spawn(),
    )
    .inspect_err(|problem| log::warn!("couldn't open a file: {problem}"))
    .ok()
}

pub fn open_file(path: &Path) -> super::Opening {
    Box::pin(std::future::ready(open(path)))
}

pub(super) fn open(path: &Path) -> bool {
    let Some(child) = xdg_open(path, None) else {
        return false;
    };
    super::helpers::reap_later("open-file", child);
    true
}

pub fn reveal(path: &Path) -> super::Opening {
    let expires = Instant::now() + REVEAL_TIMEOUT;
    reveal_with(path, zbus::Address::session(), move |folder| {
        open_folder_with(
            folder,
            gio_open,
            |path| xdg_open(path, Some(expires)),
            GIO_TIMEOUT,
            expires,
        )
    })
}

pub(super) fn reveal_with(
    path: &Path,
    bus: zbus::Result<zbus::Address>,
    open_folder: impl FnOnce(&Path) -> bool + Send + 'static,
) -> super::Opening {
    let path = path.to_path_buf();
    let (answer, reply) = futures::channel::oneshot::channel();
    if let Err(error) =
        crate::counted::thread_under("reveal-file", crate::counted::token(), move || {
            let shown = std::fs::symlink_metadata(&path)
                .ok()
                .and_then(|meta| reveal_on_bus(&path, meta.is_file(), bus))
                .unwrap_or_else(|| open_parent(&path, open_folder));
            if !shown {
                log::warn!("the desktop couldn't show a file or its folder");
            }
            let _ = answer.send(shown);
        })
    {
        log::warn!("couldn't start the reveal worker: {error}");
    }
    Box::pin(futures_lite::future::or(
        async move { reply.await.unwrap_or(false) },
        async {
            let _ = crate::counted::sleep_under("reveal-timeout", REVEAL_TIMEOUT).await;
            false
        },
    ))
}

async fn portal_reveal(path: &Path, connection: &zbus::Connection) -> Option<bool> {
    use ashpd::desktop::{ResponseError, open_uri::OpenURIProxy};
    use std::os::unix::fs::OpenOptionsExt;

    let file = std::fs::File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let portal = OpenURIProxy::with_connection(connection.clone())
        .await
        .ok()?;
    match portal
        .open_directory(None, &file, Default::default())
        .await
        .and_then(|request| request.response())
    {
        Ok(()) => Some(true),
        Err(
            ashpd::Error::Response(ResponseError::Cancelled)
            | ashpd::Error::Portal(ashpd::PortalError::Cancelled(_)),
        ) => Some(false),
        Err(_) => None,
    }
}

pub(super) async fn portal_attempt(
    path: &Path,
    connection: &zbus::Connection,
    deadline: impl Future,
) -> Option<bool> {
    let timeout = async {
        deadline.await;
        let _ = connection.clone().close().await;
        None
    };
    futures_lite::future::or(portal_reveal(path, connection), timeout).await
}

fn reveal_on_bus(
    path: &Path,
    regular_file: bool,
    bus: zbus::Result<zbus::Address>,
) -> Option<bool> {
    const FILE_MANAGER: &str = "org.freedesktop.FileManager1";
    let bus_timeout = if regular_file {
        BUS_TIMEOUT
    } else {
        FILE_MANAGER_TIMEOUT
    };
    let address = bus.ok()?;
    let connect = || async {
        zbus::connection::Builder::address(address.clone())
            .ok()?
            .build()
            .await
            .ok()
    };
    let request = async {
        let connection = connect().await?;
        if regular_file {
            let mut deadline = crate::counted::sleep_under("portal-reveal-timeout", PORTAL_TIMEOUT);
            let portal = futures_lite::future::or(connect(), async {
                let _ = (&mut deadline).await;
                None
            })
            .await;
            if let Some(portal) = portal
                && let Some(shown) = portal_attempt(path, &portal, deadline).await
            {
                return Some(shown);
            }
        }
        let uri = super::freedesktop::file_uri(path.as_os_str().as_bytes());
        let show = async {
            connection
                .call_method(
                    Some(FILE_MANAGER),
                    "/org/freedesktop/FileManager1",
                    Some(FILE_MANAGER),
                    "ShowItems",
                    &(vec![uri], ""),
                )
                .await
                .ok()?;
            Some(true)
        };
        futures_lite::future::or(show, async {
            let _ = crate::counted::sleep_under("show-items-timeout", FILE_MANAGER_TIMEOUT).await;
            None
        })
        .await
    };
    async_io::block_on(futures_lite::future::or(request, async {
        let _ = crate::counted::sleep_under("reveal-bus-timeout", bus_timeout).await;
        None
    }))
}

fn gio_open(folder: &Path, expires: Instant) -> Option<Child> {
    let gio = tool("gio")?;
    let mut command = quiet(&gio);
    command.arg("open").arg(folder);
    start_opener(|| Instant::now() >= expires, || command.spawn()).ok()
}

pub(super) fn open_folder_with(
    folder: &Path,
    gio: impl FnOnce(&Path, Instant) -> Option<Child>,
    xdg: impl FnOnce(&Path) -> Option<Child>,
    gio_timeout: Duration,
    expires: Instant,
) -> bool {
    let deadline = expires.min(Instant::now() + gio_timeout);
    if Instant::now() < expires
        && let Some(mut child) = gio(folder, deadline)
    {
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => return true,
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => {
                    let _ = async_io::block_on(crate::counted::sleep_under(
                        "gio-open",
                        Duration::from_millis(20),
                    ));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
            }
        }
    }
    Instant::now() < expires
        && xdg(folder).is_some_and(|mut child| child.wait().is_ok_and(|status| status.success()))
}

fn open_parent(path: &Path, open_folder: impl FnOnce(&Path) -> bool) -> bool {
    path.parent()
        .filter(|folder| folder.is_dir())
        .is_some_and(open_folder)
}
