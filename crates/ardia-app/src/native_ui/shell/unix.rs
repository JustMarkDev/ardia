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

fn xdg_open(path: &Path) -> bool {
    let Some(opener) = tool("xdg-open") else {
        log::info!("xdg-open isn't installed, so a file couldn't be opened");
        return false;
    };
    let mut command = quiet(&opener);
    command.arg(path);
    match crate::spawn::spawn(&mut command) {
        Ok(child) => {
            super::helpers::reap_later("open-file", child);
            true
        }
        Err(problem) => {
            log::warn!("couldn't open a file: {problem}");
            false
        }
    }
}

pub(super) fn open_file(path: &Path) -> super::Opening {
    Box::pin(std::future::ready(open(path)))
}

pub(super) fn open(path: &Path) -> bool {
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
    let started = crate::counted::thread_under("reveal-file", crate::counted::token(), move || {
        if !show_items(&path)
            && let Some(folder) = path.parent()
        {
            xdg_open(folder);
        }
    });
    started.is_ok()
}
