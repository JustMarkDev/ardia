mod backup;
mod counts;
mod files;
mod manifest;
mod platform;
mod reason;
mod refusal;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) use backup::backups_folder;
pub use counts::{
    PendingCounts, cache_root, data_dir_key, deliver_startup_counts, pending_path, sharing_epoch,
    take_pending,
};
use files::scan_up_to;
pub(crate) use files::{open_regular, read_regular, real_dir, regular_file};
pub use manifest::{Listed, adopted, backup_is_whole};
pub use platform::QUIT_BUTTON;
pub(crate) use platform::create_new;
use reason::reason_of;
pub use reason::{Reason, Refusal};
pub use refusal::*;

pub const ADOPTED_FILE: &str = "gpui-adopted.json";
pub const BACKUPS_DIR: &str = "Backups";
pub const BACKUP_PREFIX: &str = "react-native-";
pub const ENGINE_DIR: &str = "Chromium";
pub const ENGINE_LOCK: &str = "Chromium/SingletonLock";
pub const ENGINE_FILES: &[&str] = &["Preferences", "Secure Preferences"];
pub const ENGINE_ROOT_FILES: &[&str] = &["Local State", "Last Version"];
pub const APP_EXECUTABLES: &[&str] = &["Ardia", "ardia", "Netnyahoo"];
pub const ADOPTIONS: &str = "gpui_adoptions";
pub const ADOPTION_FAILURES: &str = "gpui_adoption_failures";
pub const BESIDE_REFUSALS: &str = "gpui_refused_beside_running_app";
pub const MANIFEST_FILE: &str = "session-files.json";
pub const MANIFEST_VERSION: u64 = 2;
pub const TEST_ENGINE_GATE_ENV: &str = "ARDIA_TEST_ENGINE_GATE";
pub const TEST_ENGINE_GATE_LIMIT: std::time::Duration = std::time::Duration::from_secs(120);
pub const TEST_ADOPT_ENV: &str = "ARDIA_TEST_ADOPT";
pub const PARTIAL_PREFIX: &str = ".partial-";
pub const REUSES: &str = "gpui_adoption_reuses";
pub const MAX_SMALL_DOC: u64 = 1024 * 1024;
pub const MAX_ENTRIES: usize = 4096;
pub const MAX_CANDIDATES: usize = 8;
pub const MAX_SCAN: usize = 16384;
pub const MAX_DOCUMENT: u64 = 250_000_000;
pub const MAX_BACKUP: u64 = 1_000_000_000;
pub const INCOMPLETE_READS: &str = "gpui_adoption_incomplete_reads";
pub const SKIPPED_BACKUPS: &str = "gpui_adoption_skipped";
pub const TEST_REFUSAL_ANSWER_ENV: &str = "ARDIA_TEST_REFUSAL_ANSWER";
pub const PENDING_VERSION: u64 = 1;
pub const PENDING_FIELDS: &[&str] = &[
    ADOPTIONS,
    REUSES,
    ADOPTION_FAILURES,
    INCOMPLETE_READS,
    SKIPPED_BACKUPS,
    BESIDE_REFUSALS,
    ENGINE_REFUSALS,
    FOREIGN_REFUSALS,
    crate::webui_import::IMPORTS,
    crate::webui_import::IMPORT_FAILURES,
];
pub const MAX_PENDING: u64 = 10_000;
pub const MAX_ASKS: usize = 32;
pub const LIMITS: Limits = Limits {
    document: MAX_DOCUMENT,
    total: MAX_BACKUP,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub document: u64,
    pub total: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Adoption {
    stamp: u128,
    unreadable: Option<Reason>,
    startup: Startup,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Startup {
    pub cache: Option<PathBuf>,
}

impl Startup {
    pub fn from_env(env: &dyn Fn(&str) -> Option<String>) -> Startup {
        Startup {
            cache: cache_root(env),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Adopted {
    pub backup: PathBuf,
    pub files: usize,
    pub reused: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Prepared {
    Scratch,
    Fresh,
    Needed(Adoption),
    AlreadyAdopted,
    OtherAppRunning { pid: u32 },
}

pub fn adopts(scratch: bool, test_hooks: bool, env: &dyn Fn(&str) -> Option<String>) -> bool {
    !scratch || (test_hooks && env(TEST_ADOPT_ENV).as_deref() == Some("1"))
}

pub fn test_engine_gate(test_hooks: bool, env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    test_hooks
        .then(|| env(TEST_ENGINE_GATE_ENV))
        .flatten()
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

pub fn wait_for_test_gate(config: &crate::cli::LaunchConfig) {
    let test_hooks = crate::cli::test_hooks_allowed(config.scratch);
    let Some(gate) = test_engine_gate(test_hooks, &|name| std::env::var(name).ok()) else {
        return;
    };
    log::info!("waiting for {} before the engine starts", gate.display());
    let deadline = std::time::Instant::now() + TEST_ENGINE_GATE_LIMIT;
    while std::time::Instant::now() < deadline && !gate.exists() {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

pub fn other_app_holding(data_dir: &Path) -> Option<u32> {
    let _ = counts::STARTUP_DATA_DIR.set(data_dir.to_path_buf());
    deliver_startup_counts(data_dir);
    platform::engine_lock_holder(data_dir)
}

pub fn prepare(data_dir: &Path, adopts: bool) -> Prepared {
    if let Some(pid) = platform::engine_lock_holder(data_dir) {
        return Prepared::OtherAppRunning { pid };
    }
    decide(data_dir, adopts)
}

pub fn decide(data_dir: &Path, adopts: bool) -> Prepared {
    decide_with(
        data_dir,
        adopts,
        Startup::from_env(&|name| std::env::var(name).ok()),
    )
}

pub fn decide_with(data_dir: &Path, adopts: bool, startup: Startup) -> Prepared {
    if !adopts {
        return Prepared::Scratch;
    }
    if adopted(data_dir) || crate::webui_import::has_valid_marker(data_dir) {
        return Prepared::AlreadyAdopted;
    }
    let unreadable = match holds_a_session(data_dir) {
        Ok(false) => return Prepared::Fresh,
        Ok(true) => None,
        Err(problem) => Some(reason_of(&problem).unwrap_or_else(|| Reason::Unreadable {
            path: data_dir.to_path_buf(),
            problem: problem.to_string(),
        })),
    };
    Prepared::Needed(Adoption {
        stamp: now_ms(),
        unreadable,
        startup,
    })
}

pub fn holds_a_session(data_dir: &Path) -> std::io::Result<bool> {
    holds_a_session_within(data_dir, MAX_SCAN)
}

fn holds_a_session_within(data_dir: &Path, limit: usize) -> std::io::Result<bool> {
    if regular_file(&data_dir.join("session.json"))? {
        return Ok(true);
    }
    let entries = match scan_up_to(data_dir, limit) {
        Ok(entries) => entries,
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(problem) => return Err(problem),
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("session-backup-")
            && name.ends_with(".json")
            && entry.file_type()?.is_file()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or_default()
}

pub fn holds_engine_lock(data_dir: &Path, acquired: &Path) -> Result<(), String> {
    let expected = data_dir.join(ENGINE_DIR);
    if !crate::cli::same_folder(&expected, acquired) {
        return Err(format!(
            "the engine took {} but this app opens {}",
            acquired.display(),
            expected.display()
        ));
    }
    let lock = data_dir.join(ENGINE_LOCK);
    let target = std::fs::read_link(&lock)
        .map_err(|problem| format!("{} isn't the engine's lock: {problem}", lock.display()))?;
    let Some((host, pid)) = target.to_str().and_then(lock_owner) else {
        return Err(format!("{} names {}", lock.display(), target.display()));
    };
    match platform::this_host() {
        Some(here) if here == host && pid == std::process::id() => Ok(()),
        _ => Err(format!(
            "{} names {host}-{pid}, not this process ({})",
            lock.display(),
            std::process::id()
        )),
    }
}

pub fn lock_owner(target: &str) -> Option<(String, u32)> {
    let (host, pid) = target.rsplit_once('-')?;
    let pid = pid.parse::<u32>().ok().filter(|pid| *pid > 0)?;
    (!host.is_empty()).then(|| (host.to_owned(), pid))
}

pub fn is_app_executable(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| APP_EXECUTABLES.contains(&name))
}
