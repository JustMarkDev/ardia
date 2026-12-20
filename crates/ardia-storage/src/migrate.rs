use crate::error::{Result, StorageError};
use crate::recovery::{Artifact, DiskView, LegacySource, MigrationStep, Plan, plan};
use crate::schema;
use crate::snapshot::Snapshot;
use crate::store::Store;
use serde_json::{Map, Value};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const DATABASE: &str = "session.db";
pub const LEGACY: &str = "session.json";
pub const BACKUP: &str = "session-premigration-sqlite.json";
const STAGING: &str = "session.db-migrating";
const BACKUP_STAGING: &str = "session-premigration-sqlite.json.tmp";
const QUARANTINE: &str = "session.db.corrupt-";
const SIDECARS: [&str; 2] = ["-wal", "-shm"];
const MAX_LEGACY_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    Continue,
    Stop,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Database,
    Migrated { from: LegacySource },
    Fresh,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenReport {
    pub source: Source,
    pub quarantined: Option<PathBuf>,
}

pub struct Opened {
    pub store: Store,
    pub report: OpenReport,
}

pub fn open_session_store(dir: &Path) -> Result<Opened> {
    open_session_store_with(dir, &mut |_| Flow::Continue)
}

pub fn open_session_store_with(
    dir: &Path,
    hook: &mut dyn FnMut(MigrationStep) -> Flow,
) -> Result<Opened> {
    discard_staging(dir)?;
    let database = dir.join(DATABASE);
    let (db_state, opened) = probe_database(&database)?;
    if let Some(store) = opened {
        return Ok(Opened {
            store,
            report: OpenReport {
                source: Source::Database,
                quarantined: None,
            },
        });
    }
    let legacy = read_legacy(&dir.join(LEGACY));
    let backup = read_legacy(&dir.join(BACKUP));
    let view = DiskView {
        database: db_state,
        legacy: legacy.artifact(),
        backup: backup.artifact(),
        quarantined: has_quarantined(dir)?,
    };
    let decided = plan(view);
    let quarantine = matches!(
        decided,
        Plan::Migrate {
            quarantine: true,
            ..
        }
    );
    let quarantined = if quarantine {
        Some(quarantine_database(dir)?)
    } else {
        None
    };
    let (store, source) = match (decided, legacy, backup) {
        (
            Plan::Migrate {
                from: LegacySource::Primary,
                ..
            },
            Legacy::Valid(bytes, doc),
            _,
        ) => (
            migrate(dir, &bytes, &doc, true, hook)?,
            Source::Migrated {
                from: LegacySource::Primary,
            },
        ),
        (
            Plan::Migrate {
                from: LegacySource::Backup,
                ..
            },
            _,
            Legacy::Valid(bytes, doc),
        ) => (
            migrate(dir, &bytes, &doc, false, hook)?,
            Source::Migrated {
                from: LegacySource::Backup,
            },
        ),
        (Plan::Fresh, _, _) => (fresh(dir)?, Source::Fresh),
        (_, legacy, backup) => {
            return Err(legacy
                .into_error()
                .or_else(|| backup.into_error())
                .unwrap_or(StorageError::Unrecoverable));
        }
    };
    Ok(Opened {
        store,
        report: OpenReport {
            source,
            quarantined,
        },
    })
}

enum Legacy {
    Absent,
    Corrupt,
    Unreadable(StorageError),
    Valid(Vec<u8>, Map<String, Value>),
}

impl Legacy {
    fn artifact(&self) -> Artifact {
        match self {
            Legacy::Absent => Artifact::Absent,
            Legacy::Corrupt | Legacy::Unreadable(_) => Artifact::Corrupt,
            Legacy::Valid(..) => Artifact::Valid,
        }
    }

    fn into_error(self) -> Option<StorageError> {
        match self {
            Legacy::Unreadable(error) => Some(error),
            Legacy::Absent | Legacy::Corrupt | Legacy::Valid(..) => None,
        }
    }
}

fn read_legacy(path: &Path) -> Legacy {
    let read = match fs::metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Legacy::Absent,
        Ok(meta) if meta.len() > MAX_LEGACY_BYTES => return Legacy::Corrupt,
        Err(error) => Err(error),
        Ok(_) => fs::read(path),
    };
    match read {
        Err(error) => Legacy::Unreadable(StorageError::io(path, error)),
        Ok(bytes) => match parse_document(&bytes) {
            Ok(doc) => Legacy::Valid(bytes, doc),
            Err(_) => Legacy::Corrupt,
        },
    }
}

fn has_quarantined(dir: &Path) -> Result<bool> {
    let entries = fs::read_dir(dir).map_err(|e| StorageError::io(dir, e))?;
    for entry in entries {
        let entry = entry.map_err(|e| StorageError::io(dir, e))?;
        if entry.file_name().to_string_lossy().starts_with(QUARANTINE) {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn parse_document(bytes: &[u8]) -> Result<Map<String, Value>> {
    match serde_json::from_slice(bytes).map_err(StorageError::LegacyJson)? {
        Value::Object(doc) => Ok(doc),
        _ => Err(StorageError::LegacyShape),
    }
}

fn probe_database(path: &Path) -> Result<(Artifact, Option<Store>)> {
    if !path.exists() {
        return Ok((Artifact::Absent, None));
    }
    match Store::open_existing(path) {
        Ok(store) => Ok((Artifact::Valid, Some(store))),
        Err(error) if schema::corrupt(&error) => Ok((Artifact::Corrupt, None)),
        Err(error) => Err(error),
    }
}

fn quarantine_database(dir: &Path) -> Result<PathBuf> {
    let mut n = 1u32;
    let target = loop {
        let candidate = dir.join(format!("{QUARANTINE}{n}"));
        if !candidate.exists() {
            break candidate;
        }
        n += 1;
    };
    let database = dir.join(DATABASE);
    rename(&database, &target)?;
    for suffix in SIDECARS {
        let sidecar = sidecar(&database, suffix);
        if sidecar.exists() {
            rename(&sidecar, &self::sidecar(&target, suffix))?;
        }
    }
    sync_dir(dir)?;
    Ok(target)
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn discard_staging(dir: &Path) -> Result<()> {
    let staging = dir.join(STAGING);
    for path in [
        staging.clone(),
        sidecar(&staging, "-wal"),
        sidecar(&staging, "-shm"),
        dir.join(BACKUP_STAGING),
    ] {
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(StorageError::io(path, error)),
        }
    }
    Ok(())
}

fn step(hook: &mut dyn FnMut(MigrationStep) -> Flow, at: MigrationStep) -> Result<()> {
    match hook(at) {
        Flow::Continue => Ok(()),
        Flow::Stop => Err(StorageError::Interrupted(at.name())),
    }
}

fn migrate(
    dir: &Path,
    bytes: &[u8],
    doc: &Map<String, Value>,
    write_backup: bool,
    hook: &mut dyn FnMut(MigrationStep) -> Flow,
) -> Result<Store> {
    step(hook, MigrationStep::ReadLegacy)?;
    let snapshot = Snapshot::from_document(doc);
    if write_backup {
        step(hook, MigrationStep::WriteBackup)?;
        write_durably(dir, BACKUP_STAGING, BACKUP, bytes)?;
        step(hook, MigrationStep::VerifyBackup)?;
        let backup = dir.join(BACKUP);
        let readback = fs::read(&backup).map_err(|e| StorageError::io(&backup, e))?;
        if readback != bytes {
            return Err(StorageError::BackupMismatch(backup));
        }
    }
    step(hook, MigrationStep::CreateDatabase)?;
    let staging = dir.join(STAGING);
    let mut store = Store::open(&staging)?;
    step(hook, MigrationStep::ImportRows)?;
    store.import(&snapshot)?;
    step(hook, MigrationStep::VerifyDatabase)?;
    store.verify()?;
    if &store.load_full()?.to_document() != doc {
        return Err(StorageError::ImportMismatch);
    }
    step(hook, MigrationStep::Checkpoint)?;
    store.checkpoint()?;
    drop(store);
    let wal = sidecar(&staging, "-wal");
    if fs::metadata(&wal).is_ok_and(|meta| meta.len() > 0) {
        return Err(StorageError::WalLeftBehind(wal));
    }
    discard_sidecars(&staging)?;
    step(hook, MigrationStep::Publish)?;
    sync_file(&staging)?;
    let database = dir.join(DATABASE);
    rename(&staging, &database)?;
    sync_dir(dir)?;
    Store::open_existing(&database)
}

fn fresh(dir: &Path) -> Result<Store> {
    let staging = dir.join(STAGING);
    let mut store = Store::open(&staging)?;
    store.import(&Snapshot::empty())?;
    store.checkpoint()?;
    drop(store);
    discard_sidecars(&staging)?;
    sync_file(&staging)?;
    let database = dir.join(DATABASE);
    rename(&staging, &database)?;
    sync_dir(dir)?;
    Store::open_existing(&database)
}

fn discard_sidecars(path: &Path) -> Result<()> {
    for suffix in SIDECARS {
        let sidecar = sidecar(path, suffix);
        match fs::remove_file(&sidecar) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(StorageError::io(sidecar, error)),
        }
    }
    Ok(())
}

fn write_durably(dir: &Path, staging: &str, name: &str, bytes: &[u8]) -> Result<()> {
    let temp = dir.join(staging);
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&temp)
        .map_err(|e| StorageError::io(&temp, e))?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| StorageError::io(&temp, e))?;
    drop(file);
    rename(&temp, &dir.join(name))?;
    sync_dir(dir)
}

fn rename(from: &Path, to: &Path) -> Result<()> {
    fs::rename(from, to).map_err(|e| StorageError::io(to, e))
}

fn sync_file(path: &Path) -> Result<()> {
    crate::platform::sync_file(path).map_err(|e| StorageError::io(path, e))
}

fn sync_dir(dir: &Path) -> Result<()> {
    crate::platform::sync_dir(dir).map_err(|e| StorageError::io(dir, e))
}
