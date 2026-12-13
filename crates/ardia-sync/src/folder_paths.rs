use std::path::{Path, PathBuf};

use ardia_state::sync_api::FolderInfo;

use super::vault;

pub fn folder_answer_with(
    chosen: Option<FolderInfo>,
    cleanup_pending: bool,
    drive_offered: bool,
    icloud_available: bool,
) -> Option<FolderInfo> {
    chosen.or_else(|| {
        (cleanup_pending && drive_offered).then(|| FolderInfo {
            icloud_available,
            drive_cleanup_pending: true,
            ..FolderInfo::default()
        })
    })
}

pub fn answer_folder_path(
    platform: ardia_state::platform_copy::Platform,
    path: Option<String>,
    enabled_folder: Option<&str>,
    has_sync_data: impl FnOnce(&str) -> bool,
) -> Option<String> {
    let saved = enabled_folder.filter(|saved| !saved.trim().is_empty());
    match path.filter(|path| !path.trim().is_empty()) {
        Some(path)
            if saved.is_some_and(|saved| {
                folder_key(platform, saved) == folder_key(platform, &path)
            }) =>
        {
            Some(path)
        }
        path => ardia_state::sync_api::chosen_folder(platform, path, has_sync_data),
    }
}

pub(super) fn folder_key(platform: ardia_state::platform_copy::Platform, path: &str) -> String {
    if !matches!(platform, ardia_state::platform_copy::Platform::Windows) {
        let kept = path.trim_end_matches('/').len().max(1).min(path.len());
        return path[..kept].to_owned();
    }
    let key = path.replace('/', "\\").to_lowercase();
    let trimmed = key.trim_end_matches('\\');
    if trimmed.is_empty() {
        return key;
    }
    if trimmed.len() < key.len() && is_drive(trimmed) {
        return format!("{trimmed}\\");
    }
    trimmed.to_owned()
}

fn is_drive(path: &str) -> bool {
    let mut chars = path.chars();
    matches!(
        (chars.next(), chars.next(), chars.next()),
        (Some(letter), Some(':'), None) if letter.is_ascii_alphabetic()
    )
}

pub fn ordinary_default_folder() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    vault::icloud_default_folder(&home)
}

pub(super) fn writable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| !m.permissions().readonly())
}
