use sha2::{Digest, Sha256};
use std::path::Path;

use super::files::{Budget, scan};
use super::reason::read_problem;
use super::{
    ADOPTED_FILE, BACKUPS_DIR, ENGINE_DIR, ENGINE_FILES, ENGINE_ROOT_FILES, LIMITS, Limits,
    MANIFEST_FILE, MANIFEST_VERSION, MAX_ENTRIES, read_regular, real_dir, regular_file,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

pub fn adopted(data_dir: &Path) -> bool {
    let Ok(bytes) = read_regular(data_dir, ADOPTED_FILE) else {
        return false;
    };
    let Ok(marker) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    let Some(relative) = marker["backup"].as_str().filter(|relative| {
        relative.starts_with(&format!("{BACKUPS_DIR}/"))
            && relative.split('/').count() == 2
            && !relative
                .split('/')
                .any(|part| part == ".." || part == "." || part.is_empty())
    }) else {
        return false;
    };
    let (Some(files), Some(manifest_sha)) =
        (marker["files"].as_u64(), marker["manifestSha256"].as_str())
    else {
        return false;
    };
    let manifest = format!("{relative}/{MANIFEST_FILE}");
    read_regular(data_dir, &manifest)
        .is_ok_and(|bytes| hex(&Sha256::digest(&bytes)) == manifest_sha)
        && backup_listing(&data_dir.join(relative)).is_some_and(|count| count as u64 == files)
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn digest_regular(
    root: &Path,
    relative: &str,
    budget: &mut Budget,
) -> std::io::Result<(u64, String)> {
    let mut hasher = Sha256::new();
    let size = budget.stream(root, relative, &mut hasher)?;
    Ok((size, hex(&hasher.finalize())))
}

pub fn backup_is_whole(backup: &Path) -> bool {
    backup_listing(backup).is_some()
}

fn backup_listing(backup: &Path) -> Option<usize> {
    manifest_of(backup).map(|(files, _)| files.len())
}

fn manifest_of(backup: &Path) -> Option<(Vec<Listed>, String)> {
    let (files, manifest_sha) = read_manifest(backup)?;
    payload_matches(backup, &files, &mut Budget::new(LIMITS)).then_some((files, manifest_sha))
}

pub(super) fn payload_matches(backup: &Path, files: &[Listed], budget: &mut Budget) -> bool {
    files.iter().all(|file| {
        digest_regular(backup, &file.path, budget)
            .is_ok_and(|(found, hash)| found == file.size && hash == file.sha256)
    })
}

pub(super) fn read_manifest(backup: &Path) -> Option<(Vec<Listed>, String)> {
    if !real_dir(backup).ok()? {
        return None;
    }
    let bytes = read_regular(backup, MANIFEST_FILE).ok()?;
    let manifest = serde_json::from_slice::<serde_json::Value>(&bytes).ok()?;
    if manifest["version"].as_u64() != Some(MANIFEST_VERSION) {
        return None;
    }
    let entries = manifest["files"].as_array()?;
    if entries.len() > MAX_ENTRIES {
        return None;
    }
    let mut seen = std::collections::HashSet::new();
    let mut files = Vec::with_capacity(entries.len());
    for file in entries {
        let (Some(path), Some(size), Some(sha)) = (
            file["path"].as_str(),
            file["size"].as_u64(),
            file["sha256"].as_str(),
        ) else {
            return None;
        };
        if path.is_empty()
            || path.starts_with('/')
            || path == MANIFEST_FILE
            || path
                .split('/')
                .any(|part| part == ".." || part == "." || part.is_empty())
            || !seen.insert(path.to_owned())
        {
            return None;
        }
        files.push(Listed {
            path: path.to_owned(),
            size,
            sha256: sha.to_owned(),
        });
    }
    (!files.is_empty()).then(|| (files, hex(&Sha256::digest(&bytes))))
}

fn kept_document(name: &str) -> bool {
    name != ADOPTED_FILE
        && !name.starts_with('.')
        && (name.ends_with(".json") || name.ends_with(".nns"))
}

fn engine_profiles(engine: &Path) -> std::io::Result<Vec<String>> {
    let mut profiles = Vec::new();
    for entry in scan(engine)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let shown = name.to_string_lossy().into_owned();
        if shown == "Default" || shown.starts_with("Profile ") {
            let Some(name) = name.to_str() else {
                return Err(std::io::Error::other(format!(
                    "an engine profile folder's name isn't UTF-8: {shown}"
                )));
            };
            profiles.push(name.to_owned());
        }
    }
    profiles.sort();
    Ok(profiles)
}

pub(super) fn kept_sources(data_dir: &Path) -> std::io::Result<Vec<String>> {
    let mut sources = Vec::new();
    for entry in scan(data_dir).map_err(|problem| read_problem(problem, data_dir))? {
        let entry = entry.map_err(|problem| read_problem(problem, data_dir))?;
        let file = entry.file_name();
        let Some(file) = file.to_str() else {
            if kept_document(&file.to_string_lossy()) {
                return Err(std::io::Error::other(format!(
                    "a document's name isn't UTF-8: {}",
                    file.to_string_lossy()
                )));
            }
            continue;
        };
        if kept_document(file)
            && entry
                .file_type()
                .map_err(|problem| read_problem(problem, &entry.path()))?
                .is_file()
        {
            sources.push(file.to_owned());
        }
    }
    let engine = data_dir.join(ENGINE_DIR);
    if real_dir(&engine).map_err(|problem| read_problem(problem, &engine))? {
        for file in ENGINE_ROOT_FILES {
            let path = engine.join(file);
            if regular_file(&path).map_err(|problem| read_problem(problem, &path))? {
                sources.push(format!("{ENGINE_DIR}/{file}"));
            }
        }
        for profile in engine_profiles(&engine).map_err(|problem| read_problem(problem, &engine))? {
            for file in ENGINE_FILES {
                let path = engine.join(&profile).join(file);
                if regular_file(&path).map_err(|problem| read_problem(problem, &path))? {
                    sources.push(format!("{ENGINE_DIR}/{profile}/{file}"));
                }
            }
        }
    }
    if sources.len() > MAX_ENTRIES {
        return Err(std::io::Error::other(format!(
            "{} documents to keep, over the {MAX_ENTRIES} a backup holds",
            sources.len()
        )));
    }
    sources.sort();
    Ok(sources)
}

pub(super) fn source_listing(
    data_dir: &Path,
    sources: &[String],
    limits: Limits,
) -> std::io::Result<Vec<Listed>> {
    let mut budget = Budget::new(limits);
    sources
        .iter()
        .map(|path| {
            digest_regular(data_dir, path, &mut budget).map(|(size, sha256)| Listed {
                path: path.clone(),
                size,
                sha256,
            })
        })
        .collect()
}
