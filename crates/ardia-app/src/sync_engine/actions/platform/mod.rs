use std::path::{Path, PathBuf};

use super::ActionContext;

#[cfg(windows)]
#[path = "windows.rs"]
mod copy;
#[cfg(not(windows))]
#[path = "no_clipboard.rs"]
mod copy;
pub use copy::{copy_concealed, copy_file};

#[cfg(target_os = "linux")]
mod linux_reauth;
#[cfg(not(target_os = "linux"))]
pub(super) fn confirm_disclosure(_engine: &ActionContext, reason: &str) -> bool {
    super::owner_check::confirm(reason)
}
#[cfg(target_os = "linux")]
pub(super) use linux_reauth::confirm_disclosure;

pub fn choose_folder(engine: &ActionContext, current: Option<String>) -> Option<String> {
    pick_folder(engine, current, super::CHOOSE_PROMPT, None)
}

pub fn pick_folder(
    engine: &ActionContext,
    _current: Option<String>,
    prompt: &'static str,
    _message: Option<&'static str>,
) -> Option<String> {
    let host = engine.host();
    let (id, reply) = engine.on_main(move |app| app.choose_sync_folder(prompt))??;
    let started = std::time::Instant::now();
    loop {
        match reply.recv_timeout(std::time::Duration::from_millis(100)) {
            Ok(folder) => return folder,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
        if host.quitting() || host.app_shutting_down() || started.elapsed() >= super::PANEL_WAIT {
            if let Some(app) = engine.app.upgrade() {
                app.post(move |app| app.answer_sync_picker(id, None));
            }
            return None;
        }
    }
}

pub fn save_panel(
    engine: &ActionContext,
    name: &'static str,
    _text: bool,
) -> Result<Option<PathBuf>, String> {
    let host = engine.host();
    let Some(reply) = engine.on_main(move |app| {
        let picked = app.choose_path(crate::path_picker::PathRequest::save(name));
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        app.spawn(async move {
            if let Ok(result) = picked.await {
                let _ = tx.send(result);
            }
        });
        rx
    }) else {
        return Ok(None);
    };
    loop {
        match reply.recv_timeout(std::time::Duration::from_millis(100)) {
            Ok(Ok(path)) => return Ok(path),
            Ok(Err(problem)) => {
                log::warn!("recovery kit save panel failed: {problem}");
                return Err(format!("Couldn't open the save dialog: {problem}"));
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Ok(None),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
        if host.quitting() || host.app_shutting_down() {
            return Ok(None);
        }
    }
}

pub fn share_file(_engine: &ActionContext, _kit: super::recovery_kit::TempKit) -> bool {
    false
}

pub fn reveal(path: &str) {
    if !Path::new(path).is_dir() {
        log::warn!("the sync folder is not a directory");
        return;
    }
    if !crate::native_ui::shell::reveal_path(path) {
        log::warn!("the sync folder could not be shown");
    }
}

pub fn open_url(url: &str) {
    crate::native_ui::shell::open_link(url, super::owner_check::background());
}

pub fn backing_scale() -> f64 {
    2.0
}
