use crate::sync_engine::store::durable::Durable;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

use super::files::{Budget, scan, scan_up_to};
use super::manifest::{hex, kept_sources, payload_matches, read_manifest, source_listing};
use super::reason::{incomplete, reason_for, reason_of};
use super::{
    ADOPTED_FILE, ADOPTIONS, Adopted, Adoption, BACKUP_PREFIX, BACKUPS_DIR, LIMITS, Limits, Listed,
    MANIFEST_FILE, MANIFEST_VERSION, MAX_CANDIDATES, MAX_ENTRIES, MAX_SCAN, MAX_SMALL_DOC,
    PARTIAL_PREFIX, PendingCounts, REUSES, Reason, Refusal, Startup, create_new, real_dir,
};

fn copy_into(
    fs: &dyn Durable,
    data_dir: &Path,
    partial: &Path,
    sources: &[String],
    limits: Limits,
) -> std::io::Result<(Vec<Listed>, String)> {
    let mut folders = std::collections::BTreeSet::new();
    let mut budget = Budget::new(limits);
    for path in sources {
        let to = partial.join(path);
        if let Some(parent) = to.parent()
            && parent != partial
        {
            std::fs::create_dir_all(parent)?;
            folders.insert(parent.to_path_buf());
        }
        let mut copy = create_new(&to)?;
        budget.stream(data_dir, path, &mut copy)?;
        drop(copy);
        fs.fsync(&to)?;
    }
    for folder in folders.iter().rev() {
        fs.fsync_dir(folder)?;
    }
    let listed = source_listing(partial, sources, limits)?;
    let entries: Vec<serde_json::Value> = listed
        .iter()
        .map(|file| serde_json::json!({ "path": file.path, "size": file.size, "sha256": file.sha256 }))
        .collect();
    let manifest = serde_json::to_vec_pretty(
        &serde_json::json!({ "version": MANIFEST_VERSION, "files": entries }),
    )?;
    if manifest.len() as u64 > MAX_SMALL_DOC || listed.len() > MAX_ENTRIES {
        return Err(std::io::Error::other(format!(
            "the backup's manifest would be {} bytes for {} files, over what a start reads back",
            manifest.len(),
            listed.len()
        )));
    }
    let manifest_sha = hex(&Sha256::digest(&manifest));
    {
        use std::io::Write;
        let mut file = create_new(&partial.join(MANIFEST_FILE))?;
        file.write_all(&manifest)?;
    }
    fs.fsync(&partial.join(MANIFEST_FILE))?;
    fs.fsync_dir(partial)?;
    Ok((listed, manifest_sha))
}

pub(crate) fn backups_folder(data_dir: &Path) -> std::io::Result<(PathBuf, bool)> {
    let backups = data_dir.join(BACKUPS_DIR);
    match std::fs::symlink_metadata(&backups) {
        Ok(meta) if meta.file_type().is_dir() => Ok((backups, false)),
        Ok(_) => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "{} isn't a folder of its own (a link or a file), so no backup goes there",
                backups.display()
            ),
        )),
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir(&backups)?;
            Ok((backups, true))
        }
        Err(problem) => Err(problem),
    }
}

fn interrupted(name: &str) -> Option<&str> {
    let kept = name.strip_prefix(PARTIAL_PREFIX).unwrap_or(name);
    kept.starts_with(BACKUP_PREFIX).then_some(kept)
}

pub(super) fn reusable(
    backups: &Path,
    now: &[Listed],
) -> std::io::Result<Option<(PathBuf, String, String)>> {
    reusable_within(backups, now, &mut Budget::new(LIMITS))
}

pub(super) fn reusable_within(
    backups: &Path,
    now: &[Listed],
    budget: &mut Budget,
) -> std::io::Result<Option<(PathBuf, String, String)>> {
    let mut candidates = Vec::new();
    for entry in scan(backups)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let name = entry.file_name();
        if let Some(kept) = name.to_str().and_then(interrupted) {
            candidates.push((entry.path(), kept.to_owned()));
        }
    }
    candidates.sort_by(|a, b| b.1.cmp(&a.1));
    for (path, kept) in candidates.into_iter().take(MAX_CANDIDATES) {
        if let Some((files, manifest_sha)) = read_manifest(&path)
            && files == now
            && payload_matches(&path, &files, budget)
        {
            return Ok(Some((path, kept, manifest_sha)));
        }
    }
    Ok(None)
}

fn clear_partials(backups: &Path) -> Result<(), String> {
    clear_partials_within(backups, MAX_SCAN)
}

pub(super) fn clear_partials_within(backups: &Path, limit: usize) -> Result<(), String> {
    let mut problems = Vec::new();
    match scan_up_to(backups, limit) {
        Err(problem) => problems.push(format!("listing {}: {problem}", backups.display())),
        Ok(entries) => {
            for entry in entries {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(problem) => {
                        problems.push(match reason_of(&problem) {
                            Some(Reason::TooMany { limit, .. }) => format!(
                                "stopped looking for partial copies in {} after {limit} entries, so any past those weren't checked",
                                backups.display()
                            ),
                            _ => format!("listing {}: {problem}", backups.display()),
                        });
                        continue;
                    }
                };
                if !entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(PARTIAL_PREFIX)
                {
                    continue;
                }
                let path = entry.path();
                let removed = match entry.file_type() {
                    Ok(kind) if kind.is_dir() => std::fs::remove_dir_all(&path),
                    Ok(_) => std::fs::remove_file(&path),
                    Err(problem) => Err(problem),
                };
                if let Err(problem) = removed
                    && problem.kind() != std::io::ErrorKind::NotFound
                {
                    problems.push(format!("removing {}: {problem}", path.display()));
                }
            }
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

#[derive(Default)]
pub(super) struct Made {
    backups: Option<PathBuf>,
    created_backups: bool,
    copies: Vec<PathBuf>,
    staging: Option<PathBuf>,
    marker: Option<PathBuf>,
}

impl Made {
    pub(super) fn undo(&self, fs: &dyn Durable, data_dir: &Path) -> Result<(), String> {
        let mut problems = Vec::new();
        let mut note = |what: String, done: std::io::Result<()>| match done {
            Err(problem) if problem.kind() != std::io::ErrorKind::NotFound => {
                problems.push(format!("{what}: {problem}"));
            }
            _ => {}
        };
        if let Some(marker) = &self.marker {
            note(
                format!("removing {}", marker.display()),
                std::fs::remove_file(marker),
            );
        }
        if let Some(staging) = &self.staging {
            note(
                format!("removing {}", staging.display()),
                std::fs::remove_file(staging),
            );
        }
        for copy in &self.copies {
            note(
                format!("removing {}", copy.display()),
                std::fs::remove_dir_all(copy),
            );
        }
        let existing = data_dir.join(BACKUPS_DIR);
        let backups = match &self.backups {
            Some(backups) => Some(backups.clone()),
            None => match real_dir(&existing) {
                Ok(true) => Some(existing),
                Ok(false) => None,
                Err(problem) => {
                    note(format!("looking for {}", existing.display()), Err(problem));
                    None
                }
            },
        };
        if let Some(backups) = &backups {
            note(
                format!("clearing partial copies in {}", backups.display()),
                clear_partials(backups).map_err(std::io::Error::other),
            );
            if self.created_backups {
                note(
                    format!("removing {}", backups.display()),
                    std::fs::remove_dir(backups),
                );
            } else {
                note(
                    format!("syncing {}", backups.display()),
                    fs.fsync_dir(backups),
                );
            }
        }
        note(
            format!("syncing {}", data_dir.display()),
            fs.fsync_dir(data_dir),
        );
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; "))
        }
    }
}

fn write_marker(
    fs: &dyn Durable,
    data_dir: &Path,
    marker: &serde_json::Value,
    made: &mut Made,
) -> std::io::Result<()> {
    use std::io::Write;
    let staging = data_dir.join(format!(".{ADOPTED_FILE}.partial"));
    match std::fs::symlink_metadata(&staging) {
        Ok(meta) if meta.file_type().is_dir() => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("{} is a folder", staging.display()),
            ));
        }
        Ok(_) => std::fs::remove_file(&staging)?,
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => {}
        Err(problem) => return Err(problem),
    }
    made.staging = Some(staging.clone());
    {
        let mut file = create_new(&staging)?;
        file.write_all(&serde_json::to_vec_pretty(marker)?)?;
    }
    fs.fsync(&staging)?;
    let kept = data_dir.join(ADOPTED_FILE);
    std::fs::rename(&staging, &kept)?;
    made.staging = None;
    made.marker = Some(kept);
    fs.fsync_dir(data_dir)
}

impl Adoption {
    pub fn at(stamp: u128) -> Self {
        Adoption {
            stamp,
            unreadable: None,
            startup: Startup::default(),
        }
    }

    pub fn take(self, fs: &dyn Durable, data_dir: &Path) -> Result<Adopted, Refusal> {
        self.take_within(fs, data_dir, LIMITS)
    }

    pub fn take_within(
        self,
        fs: &dyn Durable,
        data_dir: &Path,
        limits: Limits,
    ) -> Result<Adopted, Refusal> {
        let pending = self
            .startup
            .cache
            .as_deref()
            .and_then(|cache| PendingCounts::under(cache, data_dir));
        let note = |field: &'static str| {
            if let Some(pending) = &pending {
                pending.note(field);
            }
        };
        let mut made = Made::default();
        match self.keep_copy(fs, data_dir, limits, &mut made) {
            Ok(adopted) => {
                note(ADOPTIONS);
                if adopted.reused {
                    note(REUSES);
                }
                Ok(adopted)
            }
            Err(problem) => Err(Refusal {
                data_dir: data_dir.to_path_buf(),
                reason: reason_for(&problem),
                cleanup: made.undo(fs, data_dir).err(),
            }),
        }
    }

    fn keep_copy(
        self,
        fs: &dyn Durable,
        data_dir: &Path,
        limits: Limits,
        made: &mut Made,
    ) -> std::io::Result<Adopted> {
        if let Some(reason) = self.unreadable {
            return Err(incomplete(reason));
        }
        let sources = kept_sources(data_dir)?;
        let now = source_listing(data_dir, &sources, limits)?;
        let (backups, created_backups) = backups_folder(data_dir)?;
        made.backups = Some(backups.clone());
        made.created_backups = created_backups;
        let (from, name, manifest_sha, reused) = match reusable(&backups, &now)? {
            Some((from, name, manifest_sha)) => (from, name, manifest_sha, true),
            None => {
                clear_partials(&backups).map_err(std::io::Error::other)?;
                let name = (0..)
                    .map(|n: u32| match n {
                        0 => format!("{BACKUP_PREFIX}{}", self.stamp),
                        n => format!("{BACKUP_PREFIX}{}-{n}", self.stamp),
                    })
                    .find(|name| {
                        std::fs::symlink_metadata(backups.join(name)).is_err()
                            && std::fs::symlink_metadata(
                                backups.join(format!("{PARTIAL_PREFIX}{name}")),
                            )
                            .is_err()
                    })
                    .unwrap_or_else(|| format!("{BACKUP_PREFIX}{}", self.stamp));
                let partial = backups.join(format!("{PARTIAL_PREFIX}{name}"));
                std::fs::create_dir(&partial)?;
                made.copies.push(partial.clone());
                let (_, manifest_sha) = copy_into(fs, data_dir, &partial, &sources, limits)?;
                (partial, name, manifest_sha, false)
            }
        };
        let kept = backups.join(&name);
        if from != kept {
            std::fs::rename(&from, &kept)?;
            if !reused {
                made.copies = vec![kept.clone()];
            }
            fs.fsync_dir(&backups)?;
        }
        clear_partials(&backups).map_err(std::io::Error::other)?;
        write_marker(
            fs,
            data_dir,
            &serde_json::json!({
                "version": 1,
                "adoptedAt": self.stamp as u64,
                "backup": format!("{BACKUPS_DIR}/{name}"),
                "files": now.len(),
                "manifestSha256": manifest_sha,
                "app": crate::cli::current_app_version(),
            }),
            made,
        )?;
        Ok(Adopted {
            backup: kept,
            files: now.len(),
            reused,
        })
    }
}
