use std::collections::BTreeMap;
use std::path::Path;

use super::platform::{self, TreeEntryKind, file_stamp_kind, remove_sealed_file};
use super::{
    Limits, Pinned, PinnedFile, digest_lines, is_real_folder, is_reparse, random_suffix,
    sha256_file,
};
use crate::fs_modes::{KEEPS_EXECUTE_BITS, mode_of, pinned_executable, set_mode};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeStamp {
    entries: Vec<TreeEntryStamp>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TreeEntryStamp {
    name: String,
    kind: TreeEntryKind,
}

pub fn tree_stamp(root: &Path) -> Option<TreeStamp> {
    let root_meta = std::fs::symlink_metadata(root).ok()?;
    if !root_meta.is_dir() || is_reparse(&root_meta) {
        return None;
    }
    let mut entries = Vec::new();
    let mut pending = vec![String::new()];
    while let Some(relative) = pending.pop() {
        for entry in std::fs::read_dir(root.join(&relative)).ok()? {
            let entry = entry.ok()?;
            let file_name = entry.file_name();
            let leaf = file_name.to_str()?;
            let name = if relative.is_empty() {
                leaf.to_owned()
            } else {
                format!("{relative}/{leaf}")
            };
            let path = root.join(&name);
            let meta = std::fs::symlink_metadata(&path).ok()?;
            if meta.is_dir() && !is_reparse(&meta) {
                entries.push(TreeEntryStamp {
                    name: name.clone(),
                    kind: TreeEntryKind::Dir,
                });
                pending.push(name);
            } else if meta.is_file() && !is_reparse(&meta) {
                let executable = pinned_executable(u64::from(mode_of(&meta)), KEEPS_EXECUTE_BITS);
                entries.push(TreeEntryStamp {
                    name,
                    kind: file_stamp_kind(&meta, executable),
                });
            } else {
                return None;
            }
        }
    }
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    Some(TreeStamp { entries })
}

#[cfg(test)]
static TREE_HASHES: std::sync::Mutex<Vec<(std::path::PathBuf, std::thread::ThreadId)>> =
    std::sync::Mutex::new(Vec::new());

#[cfg(test)]
pub fn tree_hashes_so_far() -> usize {
    TREE_HASHES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .len()
}

#[cfg(test)]
pub fn threads_that_hashed(root: &Path, since: usize) -> Vec<std::thread::ThreadId> {
    TREE_HASHES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .skip(since)
        .filter(|(hashed, _)| hashed.starts_with(root))
        .map(|(_, thread)| *thread)
        .collect()
}

pub fn tree_pinned(root: &Path) -> Option<Pinned> {
    #[cfg(test)]
    TREE_HASHES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push((root.to_path_buf(), std::thread::current().id()));
    tree_pinned_as(root, KEEPS_EXECUTE_BITS)
}

pub(super) fn tree_pinned_as(root: &Path, keeps_execute_bits: bool) -> Option<Pinned> {
    if !is_real_folder(root) {
        return None;
    }
    let limits = Limits::default();
    let mut remaining = limits.expanded;
    let mut lines = Vec::new();
    let mut files = BTreeMap::new();
    let mut pending = vec![String::new()];
    while let Some(relative) = pending.pop() {
        for entry in std::fs::read_dir(root.join(&relative)).ok()? {
            let entry = entry.ok()?;
            let file_name = entry.file_name();
            let leaf = file_name.to_str()?;
            let name = if relative.is_empty() {
                leaf.to_owned()
            } else {
                format!("{relative}/{leaf}")
            };
            let path = root.join(&name);
            let meta = std::fs::symlink_metadata(&path).ok()?;
            if is_reparse(&meta)
                || lines.len() >= limits.entries
                || !super::archive::portable_piece(leaf)
            {
                return None;
            }
            if meta.is_dir() {
                lines.push((name.clone(), format!("d {name}\n")));
                pending.push(name);
            } else if meta.is_file() {
                remaining = remaining.checked_sub(meta.len())?;
                let digest = sha256_file(&path)?;
                let executable = pinned_executable(u64::from(mode_of(&meta)), keeps_execute_bits);
                let mode = if executable { "755" } else { "644" };
                lines.push((name.clone(), format!("f {mode} {digest} {name}\n")));
                files.insert(name, PinnedFile { digest, executable });
            } else {
                return None;
            }
        }
    }
    Some(Pinned {
        payload: digest_lines(lines),
        files,
    })
}

fn walk_tree(root: &Path, visit: &mut dyn FnMut(&Path, &std::fs::Metadata) -> bool) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(root) else {
        return false;
    };
    if meta.is_dir() && !is_reparse(&meta) {
        let Ok(entries) = std::fs::read_dir(root) else {
            return false;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                return false;
            };
            if !walk_tree(&entry.path(), visit) {
                return false;
            }
        }
    }
    visit(root, &meta)
}

pub fn seal(root: &Path) -> bool {
    walk_tree(root, &mut |path, meta| {
        if is_reparse(meta) {
            return false;
        }
        let mode = mode_of(meta) & 0o777;
        let sealed = if meta.is_dir() || mode & 0o111 != 0 {
            0o555
        } else {
            0o444
        };
        set_mode(path, sealed).is_ok()
    })
}

pub fn is_sealed(root: &Path) -> bool {
    walk_tree(root, &mut |_, meta| {
        !is_reparse(meta) && mode_of(meta) & 0o222 == 0
    })
}

fn unseal(root: &Path) {
    let Ok(meta) = std::fs::symlink_metadata(root) else {
        return;
    };
    if is_reparse(&meta) {
        return;
    }
    if meta.is_dir() {
        let _ = set_mode(root, 0o700);
        if let Ok(entries) = std::fs::read_dir(root) {
            for entry in entries.flatten() {
                unseal(&entry.path());
            }
        }
    } else if meta.is_file() {
        platform::unseal_file(root);
    }
}

pub fn discard(path: &Path) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if !meta.is_dir() {
        let _ = remove_sealed_file(path);
        return;
    }
    unseal(path);
    let trash = path.with_file_name(format!(".trash-{}", random_suffix()));
    let doomed = if std::fs::rename(path, &trash).is_ok() {
        trash
    } else {
        path.to_path_buf()
    };
    let _ = std::fs::remove_dir_all(doomed);
}
