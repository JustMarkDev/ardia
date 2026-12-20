use std::path::{Path, PathBuf};

use crate::sync_engine::store::durable::{Durable, RealFs, write_atomic};

pub const MARKER_FILE: &str = "linux-webui-imported.json";
pub const MOVING_FILE: &str = "linux-webui-import.moving";
pub const DOCUMENTS_DIR: &str = "Ardia";
pub const HOST_PROFILE: &str = "Default";
pub const WEBUI_SESSION: &str = "linux-session.json";
pub const SESSION: &str = "session.json";
pub const UNSTAMPED_SESSION_VERSION: u64 = 9;
pub const STAGING_DIR: &str = ".linux-webui-import";
pub const KEPT_ASIDE_PREFIX: &str = "before-linux-webui-import-";
pub const DOCUMENTS: &[&str] = &[
    WEBUI_SESSION,
    "onboarding.json",
    "release-notes.json",
    "air-traffic.json",
    "link-sources.json",
    "omnibox-redirects.json",
    "bookmarks-cache.json",
    "shared-folders.json",
    "pins-backup.json",
    "bangs.txt",
    "sync.json",
    "sync-state.nns",
    "sync-journal.nns",
    "sync-extensions.json",
    "plugins.json",
    "live.canonical.json",
    "live.json",
    "imported-bookmarks.json",
    "download-moves.json",
    "downloads.json",
    "extensions-load-health.json",
    "report-draft.json",
    "telemetry.json",
    "telemetry-queue.json",
    "telemetry-daily.json",
    "automation-approvals.json",
];
pub const MAX_FILES: usize = 512;
pub const TELEMETRY_CONSENT: &str = "telemetry.json";
pub const TELEMETRY_DOCUMENTS: &[&str] = &[
    TELEMETRY_CONSENT,
    "telemetry-queue.json",
    "telemetry-daily.json",
];
pub const MAX_FILE: u64 = 64 * 1024 * 1024;
pub const MAX_TOTAL: u64 = 512 * 1024 * 1024;
pub const IMPORTS: &str = "linux_webui_imports";
pub const IMPORT_FAILURES: &str = "linux_webui_import_failures";

#[derive(Debug, PartialEq, Eq)]
pub enum Imported {
    AlreadyImported,
    NothingToImport,
    Done {
        files: usize,
        kept_aside: Option<PathBuf>,
    },
}

#[derive(Debug)]
pub enum Failure {
    Untouched(std::io::Error),
    Unfinished(std::io::Error),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Untouched(problem) => write!(f, "{problem}"),
            Failure::Unfinished(problem) => write!(
                f,
                "{problem} after documents had started to move, so the next start finishes the import"
            ),
        }
    }
}

pub fn documents_of(engine_dir: &Path) -> PathBuf {
    engine_dir.join(HOST_PROFILE).join(DOCUMENTS_DIR)
}

fn digits(text: &str) -> bool {
    !text.is_empty() && text.len() <= 20 && text.bytes().all(|b| b.is_ascii_digit())
}

pub fn importable(name: &str) -> bool {
    DOCUMENTS.contains(&name)
        || name
            .strip_prefix("pins-backup-")
            .and_then(|rest| rest.strip_suffix(".json"))
            .is_some_and(|rest| match rest.split_once('-') {
                Some((stamp, sequence)) => digits(stamp) && digits(sequence),
                None => digits(rest),
            })
}

pub fn target_name(name: &str) -> &str {
    if name == WEBUI_SESSION { SESSION } else { name }
}

pub fn overlapping(engine_dir: &Path, data_dir: &Path) -> bool {
    let engine = crate::cli::resolved_folder(engine_dir);
    let data = crate::cli::resolved_folder(data_dir);
    engine.starts_with(&data) || data.starts_with(&engine)
}

fn invalid(message: String) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, message)
}

pub type Hook<'a> = &'a dyn Fn(usize) -> std::io::Result<()>;

pub fn import(engine_dir: &Path, data_dir: &Path, stamp: u128) -> Result<Imported, Failure> {
    import_with(engine_dir, data_dir, stamp, &|_| Ok(()))
}

pub fn import_with(
    engine_dir: &Path,
    data_dir: &Path,
    stamp: u128,
    hook: Hook<'_>,
) -> Result<Imported, Failure> {
    let moving = data_dir.join(MOVING_FILE);
    if has_valid_marker(data_dir) {
        let _ = std::fs::remove_file(&moving);
        return Ok(Imported::AlreadyImported);
    }
    let interrupted = std::fs::symlink_metadata(&moving).is_ok();
    let failed = |problem| {
        if interrupted {
            Failure::Unfinished(problem)
        } else {
            Failure::Untouched(problem)
        }
    };
    if let Ok(meta) = std::fs::symlink_metadata(data_dir.join(MARKER_FILE)) {
        let unusable = if meta.is_file() {
            crate::adopt::read_regular(data_dir, MARKER_FILE).err()
        } else {
            Some(invalid(format!(
                "{MARKER_FILE} isn't a plain file, so the import couldn't record that it finished"
            )))
        };
        if let Some(problem) = unusable {
            return Err(failed(problem));
        }
    }
    let source = documents_of(engine_dir);
    let found = (|| {
        Ok::<bool, std::io::Error>(
            crate::adopt::real_dir(&engine_dir.join(HOST_PROFILE))?
                && crate::adopt::real_dir(&source)?
                && crate::adopt::regular_file(&source.join(WEBUI_SESSION))?,
        )
    })()
    .map_err(failed)?;
    if !found && interrupted {
        return Err(Failure::Unfinished(invalid(format!(
            "{} is gone",
            source.display()
        ))));
    }
    if !found {
        return Ok(Imported::NothingToImport);
    }
    if overlapping(engine_dir, data_dir) {
        return Err(Failure::Untouched(invalid(format!(
            "{} and {} overlap, so neither can be carried into the other",
            engine_dir.display(),
            data_dir.display()
        ))));
    }
    let staging = data_dir.join(STAGING_DIR);
    let imported = match stage(engine_dir, data_dir, &staging) {
        Ok(targets) => install(data_dir, &staging, &targets, stamp, interrupted, hook),
        Err(problem) => Err(failed(problem)),
    };
    let _ = std::fs::remove_dir_all(&staging);
    imported
}

fn stage(engine_dir: &Path, data_dir: &Path, staging: &Path) -> std::io::Result<Vec<String>> {
    match std::fs::remove_dir_all(staging) {
        Err(problem) if problem.kind() != std::io::ErrorKind::NotFound => return Err(problem),
        _ => {}
    }
    std::fs::create_dir_all(data_dir)?;
    std::fs::create_dir(staging)?;
    let keeps_telemetry = std::fs::symlink_metadata(data_dir.join(TELEMETRY_CONSENT)).is_ok();
    let mut names = Vec::new();
    for entry in std::fs::read_dir(documents_of(engine_dir))? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let carried =
            importable(&name) && !(keeps_telemetry && TELEMETRY_DOCUMENTS.contains(&name.as_str()));
        if carried && entry.file_type()?.is_file() {
            names.push(name);
        }
    }
    if names.len() > MAX_FILES {
        return Err(invalid(format!(
            "more than {MAX_FILES} documents to carry over"
        )));
    }
    names.sort();
    let mut budget = MAX_TOTAL;
    for name in &names {
        let (file, _) = crate::adopt::open_regular(
            engine_dir,
            &format!("{HOST_PROFILE}/{DOCUMENTS_DIR}/{name}"),
        )?;
        copy_bounded(file, name, &staging.join(target_name(name)), &mut budget)?;
    }
    stamp_session(&staging.join(SESSION))?;
    RealFs.fsync_dir(staging)?;
    Ok(names
        .iter()
        .map(|name| target_name(name).to_owned())
        .collect())
}

fn copy_bounded(
    source: std::fs::File,
    name: &str,
    to: &Path,
    budget: &mut u64,
) -> std::io::Result<()> {
    use std::io::Read;
    let cap = MAX_FILE.min(*budget);
    let mut copy = crate::adopt::create_new(to)?;
    let copied = std::io::copy(&mut source.take(cap + 1), &mut copy)?;
    if copied > cap {
        return Err(invalid(format!("{name} is larger than an import carries")));
    }
    *budget -= copied;
    copy.sync_all()
}

fn stamp_session(path: &Path) -> std::io::Result<()> {
    let mut bytes = std::fs::read(path)?;
    let mut session: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|problem| invalid(format!("{WEBUI_SESSION} isn't JSON: {problem}")))?;
    if let Some(fields) = session.as_object_mut()
        && !fields.contains_key("version")
    {
        fields.insert("version".into(), UNSTAMPED_SESSION_VERSION.into());
        bytes = serde_json::to_vec(&session)?;
        ardia_fs::durable::replace(path, &bytes, ardia_fs::durable::Options::PLAIN.private())?;
    }
    ardia_state::persistence::session::usable_session(&bytes)
        .map(drop)
        .map_err(|problem| {
            invalid(format!(
                "this app wouldn't open the earlier session ({problem})"
            ))
        })
}

fn install(
    data_dir: &Path,
    staging: &Path,
    targets: &[String],
    stamp: u128,
    interrupted: bool,
    hook: Hook<'_>,
) -> Result<Imported, Failure> {
    let moving = data_dir.join(MOVING_FILE);
    let in_the_way: Vec<&String> = targets
        .iter()
        .filter(|name| std::fs::symlink_metadata(data_dir.join(name)).is_ok())
        .collect();
    let mut kept_aside = None;
    let mut moved = 0;
    let installed = (|| {
        let mut step = 0;
        let mut next = || {
            step += 1;
            hook(step)
        };
        if !interrupted {
            crate::adopt::create_new(&moving)?.sync_all()?;
        }
        if !in_the_way.is_empty() {
            let (backups, _) = crate::adopt::backups_folder(data_dir)?;
            let aside = backups.join(format!("{KEPT_ASIDE_PREFIX}{stamp}"));
            std::fs::create_dir(&aside)?;
            RealFs.fsync_dir(&backups)?;
            kept_aside = Some(aside);
        }
        RealFs.fsync_dir(data_dir)?;
        if let Some(aside) = &kept_aside {
            for name in &in_the_way {
                next()?;
                std::fs::rename(data_dir.join(name), aside.join(name))?;
                moved += 1;
            }
            RealFs.fsync_dir(aside)?;
        }
        for name in targets {
            next()?;
            std::fs::rename(staging.join(name), data_dir.join(name))?;
            moved += 1;
        }
        RealFs.fsync_dir(data_dir)?;
        let marker = serde_json::json!({
            "version": 1,
            "importedAt": stamp as u64,
            "files": targets,
            "keptAside": kept_aside.as_ref().map(|_| format!("{}/{KEPT_ASIDE_PREFIX}{stamp}", crate::adopt::BACKUPS_DIR)),
            "app": crate::cli::current_app_version(),
        });
        next()?;
        write_atomic(
            &RealFs,
            data_dir,
            MARKER_FILE,
            &serde_json::to_vec_pretty(&marker)?,
        )?;
        std::fs::remove_file(&moving)?;
        next()
    })();
    match installed {
        Ok(()) => Ok(Imported::Done {
            files: targets.len(),
            kept_aside,
        }),
        Err(problem) if moved == 0 && !interrupted => {
            let _ = std::fs::remove_file(&moving);
            Err(Failure::Untouched(problem))
        }
        Err(problem) => Err(Failure::Unfinished(problem)),
    }
}

pub fn has_valid_marker(data_dir: &Path) -> bool {
    crate::adopt::read_regular(data_dir, MARKER_FILE)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .is_some_and(|marker| marker["importedAt"].as_u64().is_some())
}

fn count_for_start(config: &crate::cli::LaunchConfig, field: &'static str) {
    if let Some(pending) = crate::adopt::PendingCounts::for_start(&config.data_dir)
        && let Err(problem) = pending.record(field)
    {
        log::warn!("couldn't keep the {field} count: {problem}");
    }
}

pub fn import_for_start(config: &crate::cli::LaunchConfig) -> Result<(), String> {
    let stopped = |problem: Failure| {
        count_for_start(config, IMPORT_FAILURES);
        Err(format!(
            "Ardia didn't start because an import of the earlier Linux app's documents into {} stopped halfway: {problem}",
            config.data_dir.display()
        ))
    };
    let Some(engine_dir) = config.kept_engine_dir.as_deref() else {
        if std::fs::symlink_metadata(config.data_dir.join(MOVING_FILE)).is_ok()
            && !has_valid_marker(&config.data_dir)
        {
            return stopped(Failure::Unfinished(invalid(
                "the earlier Linux app's profile is gone".into(),
            )));
        }
        return Ok(());
    };
    let source = documents_of(engine_dir);
    match import(engine_dir, &config.data_dir, crate::adopt::now_ms()) {
        Ok(Imported::Done { files, kept_aside }) => {
            log::info!(
                "carried {files} documents of the earlier Linux app over from {}{}",
                source.display(),
                kept_aside
                    .map(|aside| format!(", keeping what was here in {}", aside.display()))
                    .unwrap_or_default()
            );
            count_for_start(config, IMPORTS);
            Ok(())
        }
        Ok(Imported::AlreadyImported | Imported::NothingToImport) => Ok(()),
        Err(Failure::Untouched(problem)) => {
            log::error!(
                "couldn't carry the earlier Linux app's documents over from {}; nothing changed and the next start tries again: {problem}",
                source.display()
            );
            count_for_start(config, IMPORT_FAILURES);
            Ok(())
        }
        Err(problem) => stopped(problem),
    }
}

#[cfg(all(test, unix))]
mod tests;
