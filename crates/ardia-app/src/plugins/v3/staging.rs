use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::contributions::{SCRIPTS_NAME, valid_name};
use super::manifest::valid_id;

pub const FOLDER: &str = "PluginExtensions";
pub const JOURNAL_FILE: &str = "journal.json";
pub const MAX_STAGE_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_STAGE_FILES: usize = 4096;
pub const MAX_STAGE_DEPTH: usize = 16;
pub const MAX_JOURNAL_BYTES: u64 = 1024 * 1024;
pub const MAX_JOURNAL_ENTRIES: usize = 4096;
pub const MAX_PROFILE_BYTES: usize = 512;
pub const STAGING_SUFFIX: &str = ".staging";
pub const NEXT_SUFFIX: &str = ".next";
pub const MAX_PENDING_PATH: usize = 4096;
pub const PENDING_TTL_MS: i64 = 10 * 60 * 1000;

pub fn root(data_dir: &Path) -> PathBuf {
    data_dir.join(FOLDER)
}

pub fn plugin_dir(data_dir: &Path, plugin: &str) -> Option<PathBuf> {
    valid_id(plugin).then(|| root(data_dir).join(plugin))
}

pub fn staged_dir(data_dir: &Path, plugin: &str, name: &str) -> Option<PathBuf> {
    let name_ok = valid_name(name) || name == SCRIPTS_NAME;
    plugin_dir(data_dir, plugin)
        .filter(|_| name_ok)
        .map(|dir| dir.join(name))
}

pub use super::journal::{Journal, Owned, Pending};

pub fn valid_extension_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| (b'a'..=b'p').contains(&byte))
}

pub fn clean_profile(profile: &str) -> bool {
    !profile.is_empty()
        && profile.len() <= MAX_PROFILE_BYTES
        && !profile.chars().any(char::is_control)
}

struct Budget {
    bytes: u64,
    files: usize,
}

fn refuse_link(path: &Path) -> Result<std::fs::Metadata, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "{} is a symbolic link; plugin extensions can't hold links",
            path.display()
        ));
    }
    Ok(meta)
}

fn copy_dir(from: &Path, to: &Path, budget: &mut Budget, depth: usize) -> Result<(), String> {
    if depth > MAX_STAGE_DEPTH {
        return Err(format!(
            "a plugin extension nests folders at most {MAX_STAGE_DEPTH} deep"
        ));
    }
    std::fs::create_dir_all(to).map_err(|error| error.to_string())?;
    let mut entries: Vec<_> = std::fs::read_dir(from)
        .map_err(|error| error.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|error| error.to_string())?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        if budget.files == 0 {
            return Err(format!(
                "a plugin extension holds at most {MAX_STAGE_FILES} files"
            ));
        }
        budget.files -= 1;
        let source = entry.path();
        let meta = refuse_link(&source)?;
        if meta.is_dir() {
            copy_dir(&source, &to.join(&name), budget, depth + 1)?;
        } else if meta.is_file() {
            copy_file(&source, &to.join(&name), meta.len(), budget)?;
        }
    }
    Ok(())
}

pub fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    let mut budget = Budget {
        bytes: MAX_STAGE_BYTES,
        files: MAX_STAGE_FILES,
    };
    copy_dir(from, to, &mut budget, 0)
}

fn copy_file(from: &Path, to: &Path, size: u64, budget: &mut Budget) -> Result<(), String> {
    if size > budget.bytes {
        return Err(format!(
            "a plugin extension holds at most {} MB",
            MAX_STAGE_BYTES / 1024 / 1024
        ));
    }
    budget.bytes -= size;
    let copied = std::fs::copy(from, to).map_err(|error| error.to_string())?;
    if copied != size {
        return Err(format!("{} changed while it was copied", from.display()));
    }
    Ok(())
}

pub(crate) fn swap_in(staged: &Path, target: &Path) -> Result<(), String> {
    let backup = sibling(target, ".prev");
    remove_any(&backup);
    let had_target = std::fs::symlink_metadata(target).is_ok();
    if had_target {
        std::fs::rename(target, &backup).map_err(|error| error.to_string())?;
    }
    if let Err(error) = std::fs::rename(staged, target) {
        if had_target {
            let _ = std::fs::rename(&backup, target);
        }
        return Err(error.to_string());
    }
    if had_target {
        remove_any(&backup);
    }
    Ok(())
}

fn sibling(target: &Path, suffix: &str) -> PathBuf {
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    target.with_file_name(name)
}

fn staging_path(target: &Path) -> PathBuf {
    sibling(target, STAGING_SUFFIX)
}

fn remove_any(path: &Path) {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => {
            let _ = std::fs::remove_dir_all(path);
        }
        Ok(_) => {
            let _ = std::fs::remove_file(path);
        }
        Err(_) => {}
    }
}

pub fn stage_prepared(
    plugin_root: &Path,
    relative: &str,
    target: &Path,
    prepare: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let next = sibling(target, NEXT_SUFFIX);
    stage(plugin_root, relative, &next)?;
    if let Err(problem) = prepare(&next) {
        remove_any(&next);
        return Err(problem);
    }
    swap_in(&next, target).inspect_err(|_| remove_any(&next))
}

fn inside(base: &Path, path: &Path) -> Result<PathBuf, String> {
    let base = std::fs::canonicalize(base).map_err(|error| error.to_string())?;
    let real = std::fs::canonicalize(path).map_err(|error| error.to_string())?;
    if real.starts_with(&base) {
        Ok(real)
    } else {
        Err(format!("{} leaves the plugin folder", path.display()))
    }
}

pub fn stage(plugin_root: &Path, relative: &str, target: &Path) -> Result<(), String> {
    if !super::contributions::valid_relative(relative) {
        return Err(format!("{relative} isn't a path inside the plugin"));
    }
    let source = plugin_root.join(relative);
    let mut walked = plugin_root.to_path_buf();
    for part in relative.split('/') {
        walked.push(part);
        refuse_link(&walked)?;
    }
    let source = inside(plugin_root, &source)?;
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let staged = staging_path(target);
    let _ = std::fs::remove_dir_all(&staged);
    let _ = std::fs::remove_file(&staged);
    let mut budget = Budget {
        bytes: MAX_STAGE_BYTES,
        files: MAX_STAGE_FILES,
    };
    let meta = refuse_link(&source)?;
    let copied = if meta.is_dir() {
        copy_dir(&source, &staged, &mut budget, 0)
    } else if meta.is_file() && relative.ends_with(".crx") {
        copy_file(&source, &staged, meta.len(), &mut budget)
    } else {
        Err(format!("{relative} must be a folder or a .crx file"))
    };
    if let Err(problem) = copied {
        let _ = std::fs::remove_dir_all(&staged);
        let _ = std::fs::remove_file(&staged);
        return Err(problem);
    }
    swap_in(&staged, target)
}

pub fn plugin_file(plugin_root: &Path, relative: &str) -> Result<PathBuf, String> {
    if !super::contributions::valid_relative(relative) {
        return Err(format!("{relative} isn't a path inside the plugin"));
    }
    let mut walked = plugin_root.to_path_buf();
    for part in relative.split('/') {
        walked.push(part);
        refuse_link(&walked)?;
    }
    inside(plugin_root, &walked)?;
    Ok(walked)
}

pub fn read_plugin_file(plugin_root: &Path, relative: &str, max: u64) -> Result<String, String> {
    let walked = plugin_file(plugin_root, relative)?;
    crate::plugins::folders::read_regular_capped(&walked, max).map_err(|problem| match problem {
        crate::plugins::folders::ReadProblem::Missing => format!("{relative} is missing"),
        crate::plugins::folders::ReadProblem::TooLarge => {
            format!("{relative} is over {} KB", max / 1024)
        }
        crate::plugins::folders::ReadProblem::Unreadable => format!("{relative} can't be read"),
    })
}

pub fn write_tree(target: &Path, files: &[(String, String)]) -> Result<(), String> {
    let staged = staging_path(target);
    let _ = std::fs::remove_dir_all(&staged);
    let written = (|| -> std::io::Result<()> {
        std::fs::create_dir_all(&staged)?;
        for (relative, text) in files {
            if !super::contributions::valid_relative(relative) {
                return Err(std::io::Error::other(format!(
                    "{relative} isn't a relative path"
                )));
            }
            let path = staged.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            super::bridge_shim::write_private(&path, text.as_bytes())
                .map_err(std::io::Error::other)?;
        }
        Ok(())
    })();
    if let Err(error) = written {
        let _ = std::fs::remove_dir_all(&staged);
        return Err(error.to_string());
    }
    swap_in(&staged, target)
}

fn digest_into(hasher: &mut Sha256, base: &Path, path: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    let shown = path.strip_prefix(base).unwrap_or(path).to_string_lossy();
    hasher.update((shown.len() as u64).to_le_bytes());
    hasher.update(shown.as_bytes());
    if meta.is_dir() {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(path)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<Result<_, _>>()?;
        entries.sort();
        for entry in entries {
            digest_into(hasher, base, &entry)?;
        }
    } else if meta.is_file() {
        let bytes = std::fs::read(path)?;
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes);
    }
    Ok(())
}

pub fn digest(path: &Path) -> String {
    let mut hasher = Sha256::new();
    if digest_into(&mut hasher, path, path).is_err() {
        return String::new();
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    ardia_fs::durable::replace(path, bytes, ardia_fs::durable::Options::PLAIN)
}
