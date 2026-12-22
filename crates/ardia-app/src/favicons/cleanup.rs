use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::DISK_ICON_TTL;

pub fn prune_disk(dir: &Path, budget: u64, now: SystemTime) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut icons: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_icon = path
            .extension()
            .is_some_and(|ext| ext == "icon" || ext == "partial");
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !is_icon || !meta.is_file() {
            continue;
        }
        let at = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let expired = now.duration_since(at).unwrap_or(Duration::ZERO) >= DISK_ICON_TTL;
        if expired {
            let _ = std::fs::remove_file(&path);
        } else {
            icons.push((at, meta.len(), path));
        }
    }
    let mut used: u64 = icons.iter().map(|(_, size, _)| size).sum();
    icons.sort_by_key(|(at, _, _)| *at);
    for (_, size, path) in icons {
        if used <= budget {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            used = used.saturating_sub(size);
        }
    }
}

fn is_cache_file_name(name: &str) -> bool {
    name.strip_suffix(".partial")
        .unwrap_or(name)
        .strip_suffix(".icon")
        .is_some_and(|hash| hash.len() == 16 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

fn removed(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(problem) if problem.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

#[cfg_attr(debug_assertions, track_caller)]
pub fn clear_disk(dir: &Path) -> io::Result<()> {
    ardia_profile::strict::blocking(ardia_profile::strict::Blocking::File);
    match std::fs::symlink_metadata(dir) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(io::ErrorKind::NotADirectory.into()),
        Err(problem) => return removed(Err(problem)),
    }
    let mut outcome = Ok(());
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_name().to_str().is_some_and(is_cache_file_name) {
            continue;
        }
        let gone = match entry.file_type() {
            Ok(kind) if kind.is_file() => removed(std::fs::remove_file(entry.path())),
            Ok(_) => Ok(()),
            Err(problem) => removed(Err(problem)),
        };
        outcome = outcome.and(gone);
    }
    outcome
}
