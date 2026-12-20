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

pub fn open_file(path: &Path) -> super::Opening {
    let (answer, answered) = futures::channel::oneshot::channel();
    let owned = path.to_path_buf();
    let started = crate::counted::thread_under("open-file", crate::counted::token(), move || {
        let _ = answer.send(shell_open(&owned));
    });
    if started.is_err() {
        return Box::pin(std::future::ready(false));
    }
    Box::pin(async move { answered.await.unwrap_or(false) })
}

pub(super) fn open(path: &Path) -> bool {
    let owned = path.to_path_buf();
    crate::counted::thread_under("open-link", crate::counted::token(), move || {
        if !shell_open(&owned) {
            log::info!("the desktop couldn't open an external link");
        }
    })
    .is_ok()
}

fn shell_open(path: &Path) -> bool {
    let _apartment = super::recycle::Apartment::enter();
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

pub fn reveal(path: &Path) -> super::Opening {
    Box::pin(std::future::ready(reveal_in_explorer(path)))
}

fn reveal_in_explorer(path: &Path) -> bool {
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
            super::helpers::reap_later("reveal-file", child);
            true
        }
        Err(problem) => {
            log::warn!("couldn't show a file in Explorer: {problem}");
            false
        }
    }
}
