use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use ardia_engine::EngineProfileId;
use ardia_state::{BrowserState, ProfileId};
use parking_lot::{Condvar, Mutex};
use serde_json::{Map, Value, json};

use crate::coordinator::AppCoordinator;
use crate::folder_watch::FolderWatcher;

mod engine;
mod reconcile;
mod snapshot;
mod worker;

#[cfg(any(not(unix), test))]
#[cfg_attr(all(unix, test), allow(dead_code))]
mod path_tree;
#[cfg(unix)]
#[path = "user_scripts/unix.rs"]
mod tree;
#[cfg(not(unix))]
use path_tree as tree;

use worker::worker;

pub const SCRIPTS_DIR: &str = "Scripts";
const EXTENSION_DIR: &str = "extension";
const GENERATION_FILE: &str = "generation";
const STATUS_FILE: &str = "status.json";
const LOCK_FILE: &str = ".lock";
const MANIFEST_FILE: &str = "manifest.json";
const STATUS_VERSION: i64 = 1;
const MANIFEST_LIMIT: u64 = 1 << 20;
const GENERATION_LIMIT: u64 = 64;
const STATUS_LIMIT: u64 = 1 << 20;
const FIRST_RETRY: Duration = Duration::from_millis(150);
const MAX_RETRY: Duration = Duration::from_secs(2);
const RETRIES: u32 = 8;
const BLOCKED_MESSAGE: &str =
    "Ardia Scripts can only hold content scripts, and the engine blocked this copy.";
const PROFILE_UNREADY_MESSAGE: &str = "This profile isn't loaded yet.";
const PROFILE_MOVED_MESSAGE: &str =
    "This profile moved before the new copy could be kept disabled.";
const UNFINISHED_MESSAGE: &str = "The Scripts install didn't finish: Scripts/extension/generation is missing or older than Scripts/generation.";

pub fn plain_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', ':', '\0'])
}

fn refused_input(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, what.to_owned())
}

pub(crate) struct Held {
    file: std::fs::File,
}

impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

fn try_shared(file: std::fs::File) -> io::Result<Option<Held>> {
    match file.try_lock_shared() {
        Ok(()) => Ok(Some(Held { file })),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(problem)) => Err(problem),
    }
}

pub fn chromium_version(version: &str) -> bool {
    let parts: Vec<&str> = version.split('.').collect();
    (1..=4).contains(&parts.len())
        && parts.iter().enumerate().all(|(index, part)| {
            !part.is_empty()
                && part.bytes().all(|b| b.is_ascii_digit())
                && part
                    .parse::<u32>()
                    .is_ok_and(|value| index > 0 || value.to_string() == *part)
        })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderState {
    Empty,
    Pending {
        generation: Option<i64>,
    },
    Absent {
        generation: i64,
        path: String,
    },
    Invalid {
        generation: i64,
        path: String,
        error: String,
    },
    Ready {
        generation: i64,
        path: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserScriptsFolder {
    pub state: FolderState,
    pub token: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScriptsOutcome {
    Ok,
    Disabled,
    Removed,
    Error(String),
}

impl ScriptsOutcome {
    fn to_json(&self) -> Value {
        match self {
            Self::Ok => json!({ "ok": true }),
            Self::Disabled => json!({ "disabled": true }),
            Self::Removed => json!({ "removed": true }),
            Self::Error(error) => json!({ "error": error }),
        }
    }

    fn from_json(value: &Value) -> Option<Self> {
        let obj = value.as_object()?;
        if obj.get("ok") == Some(&Value::Bool(true)) {
            return Some(Self::Ok);
        }
        if obj.get("disabled") == Some(&Value::Bool(true)) {
            return Some(Self::Disabled);
        }
        if obj.get("removed") == Some(&Value::Bool(true)) {
            return Some(Self::Removed);
        }
        obj.get("error")
            .and_then(Value::as_str)
            .map(|error| Self::Error(error.to_owned()))
    }

    fn is_error(&self) -> bool {
        matches!(self, Self::Error(_))
    }

    fn wanted(&self) -> Wanted {
        match self {
            Self::Removed => Wanted::Absent,
            Self::Ok | Self::Disabled | Self::Error(_) => Wanted::Present,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wanted {
    Present,
    Absent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Applied {
    generation: i64,
    wanted: Wanted,
    token: Option<String>,
    engine: Option<EngineProfileId>,
    outcome: ScriptsOutcome,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    names: Vec<String>,
    engine: EngineProfileId,
    profile: ProfileId,
}

pub fn scripts_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(SCRIPTS_DIR)
}

fn extension_path_string(data_dir: &Path) -> String {
    let base = std::fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    base.join(SCRIPTS_DIR)
        .join(EXTENSION_DIR)
        .to_string_lossy()
        .into_owned()
}

fn watch_roots(data_dir: &Path) -> Vec<String> {
    let dir = scripts_dir(data_dir);
    [dir.join(GENERATION_FILE), dir.join(EXTENSION_DIR)]
        .into_iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect()
}

pub fn parse_generation(text: &str) -> Option<i64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    trimmed.parse::<i64>().ok()
}

fn display_names(bases: &[String]) -> Vec<String> {
    let reserved: HashSet<&str> = bases.iter().map(String::as_str).collect();
    let mut used: HashSet<String> = HashSet::new();
    let mut names = Vec::with_capacity(bases.len());
    for base in bases {
        if used.insert(base.clone()) {
            names.push(base.clone());
            continue;
        }
        let mut suffix = 2usize;
        loop {
            let candidate = format!("{base} ({suffix})");
            if !reserved.contains(candidate.as_str()) && used.insert(candidate.clone()) {
                names.push(candidate);
                break;
            }
            suffix += 1;
        }
    }
    names
}

fn scripts_targets(coordinator: &AppCoordinator, state: &BrowserState) -> BTreeMap<String, Target> {
    let profiles: Vec<_> = state
        .profile_order
        .iter()
        .filter(|id| !id.is_incognito())
        .filter_map(|id| state.profiles.get(id).map(|profile| (id, profile)))
        .collect();
    let bases: Vec<String> = profiles
        .iter()
        .map(|(id, profile)| {
            if profile.name.trim().is_empty() {
                id.as_str().to_owned()
            } else {
                profile.name.trim().to_owned()
            }
        })
        .collect();
    let mut targets: BTreeMap<String, Target> = BTreeMap::new();
    for ((id, _), name) in profiles.iter().zip(display_names(&bases)) {
        let Some(engine) = coordinator.engine_profile(id) else {
            continue;
        };
        let folder = crate::reconcile::canonical_profile_folder(state, id);
        targets
            .entry(folder)
            .or_insert_with(|| Target {
                names: Vec::new(),
                engine,
                profile: (*id).clone(),
            })
            .names
            .push(name);
    }
    targets
}

#[derive(Clone, Debug)]
struct Finished {
    outcome: ScriptsOutcome,
    retry: bool,
    owes_disable: bool,
}

impl Finished {
    fn settled(outcome: ScriptsOutcome) -> Self {
        Self {
            outcome,
            retry: false,
            owes_disable: false,
        }
    }

    fn engine_failed(error: impl Into<String>) -> Self {
        Self {
            outcome: ScriptsOutcome::Error(error.into()),
            retry: true,
            owes_disable: false,
        }
    }

    fn owing_disable(mut self, owes: bool) -> Self {
        self.owes_disable = owes;
        self
    }
}

fn format_status(generation: i64, profiles: &BTreeMap<String, ScriptsOutcome>) -> String {
    let mut map = Map::new();
    for (name, outcome) in profiles {
        map.insert(name.clone(), outcome.to_json());
    }
    serde_json::to_string_pretty(&json!({
        "version": STATUS_VERSION,
        "generation": generation,
        "profiles": map,
    }))
    .unwrap_or_default()
}

#[derive(Clone, Debug)]
enum Work {
    Load(String),
    Unload(String),
    Refuse { path: String, error: String },
}

impl Work {
    fn path(&self) -> &str {
        match self {
            Self::Load(path) | Self::Unload(path) | Self::Refuse { path, .. } => path,
        }
    }

    fn wanted(&self) -> Wanted {
        match self {
            Self::Load(_) => Wanted::Present,
            Self::Unload(_) | Self::Refuse { .. } => Wanted::Absent,
        }
    }
}

#[derive(Clone, Debug)]
enum Verify {
    Saved(ScriptsOutcome),
    Live,
}

#[derive(Clone, Debug)]
struct Job {
    folder: String,
    profile: ProfileId,
    engine: EngineProfileId,
    work: Work,
    verify: Option<Verify>,
    owed: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub first_retry: Duration,
    pub max_retry: Duration,
    pub watch_folder: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            first_retry: FIRST_RETRY,
            max_retry: MAX_RETRY,
            watch_folder: true,
        }
    }
}

type EngineReply = Option<Vec<(String, Finished)>>;

#[derive(Default)]
struct Inner {
    stopped: bool,
    watching: bool,
    armed: bool,
    stream_live: bool,
    rearm: bool,
    dirty: bool,
    verify_live: bool,
    attempts: u32,
    retry_at: Option<Instant>,
    seeded: bool,
    last_targets: BTreeMap<String, Target>,
    applied: HashMap<String, Applied>,
    owed: HashSet<String>,
    request: u64,
    reply: Option<(u64, EngineReply)>,
    passes: u64,
    in_pass: bool,
}

#[cfg(test)]
type Hook = Arc<dyn Fn() + Send + Sync>;

struct Shared {
    data_dir: PathBuf,
    options: Options,
    inner: Mutex<Inner>,
    changed: Condvar,
    #[cfg(test)]
    scripted_starts: Mutex<std::collections::VecDeque<bool>>,
    #[cfg(test)]
    manual_now: Mutex<Option<Instant>>,
    #[cfg(test)]
    refused_publishes: std::sync::atomic::AtomicU32,
    #[cfg(test)]
    before_publish: Mutex<Option<Hook>>,
    #[cfg(test)]
    after_publish_lock: Mutex<Option<Hook>>,
    #[cfg(test)]
    after_publish: Mutex<Option<Hook>>,
}

struct ReplySlot {
    shared: Weak<Shared>,
    id: u64,
    sent: bool,
}

impl ReplySlot {
    fn send(mut self, reply: EngineReply) {
        self.sent = true;
        if let Some(shared) = self.shared.upgrade() {
            shared.inner.lock().reply = Some((self.id, reply));
            shared.changed.notify_all();
        }
    }
}

impl Drop for ReplySlot {
    fn drop(&mut self) {
        if self.sent {
            return;
        }
        if let Some(shared) = self.shared.upgrade() {
            shared.inner.lock().reply = Some((self.id, None));
            shared.changed.notify_all();
        }
    }
}

enum Step {
    Exit,
    Watch(bool),
    Rearm,
    Pass,
}

pub struct UserScripts {
    shared: Arc<Shared>,
    #[cfg(test)]
    watcher: Weak<FolderWatcher>,
    coordinator: Weak<AppCoordinator>,
}

impl UserScripts {
    pub fn start(coordinator: &Arc<AppCoordinator>, data_dir: PathBuf) -> Arc<Self> {
        Self::start_with_options(coordinator, data_dir, Options::default())
    }

    pub fn start_with_options(
        coordinator: &Arc<AppCoordinator>,
        data_dir: PathBuf,
        options: Options,
    ) -> Arc<Self> {
        let shared = Arc::new(Shared::new(data_dir, options));
        let noticed = Arc::downgrade(&shared);
        let watcher = Arc::new(FolderWatcher::new(Box::new(move |_| {
            if let Some(shared) = noticed.upgrade() {
                shared.notice();
            }
        })));
        let controller = Arc::new(Self {
            shared: Arc::clone(&shared),
            #[cfg(test)]
            watcher: Arc::downgrade(&watcher),
            coordinator: Arc::downgrade(coordinator),
        });
        let weak = Arc::downgrade(coordinator);
        let started = crate::counted::thread_under(
            "ardia-user-scripts",
            crate::counted::token(),
            move || worker(shared, watcher, weak),
        );
        if let Err(problem) = started {
            log::warn!("[scripts] the Scripts watcher couldn't start: {problem}");
        }
        controller.sync();
        controller
    }

    pub fn stop(&self) {
        {
            let mut inner = self.shared.inner.lock();
            inner.stopped = true;
            inner.watching = false;
            inner.retry_at = None;
        }
        self.shared.changed.notify_all();
    }

    pub fn sync(&self) {
        let Some(coordinator) = self.coordinator.upgrade() else {
            return;
        };
        let on = coordinator.program_control_on();
        let targets = if on {
            scripts_targets(&coordinator, &coordinator.store().snapshot())
        } else {
            BTreeMap::new()
        };
        drop(coordinator);
        {
            let mut inner = self.shared.inner.lock();
            if inner.stopped {
                return;
            }
            if inner.watching == on && inner.last_targets == targets {
                return;
            }
            let turning_on = on && !inner.watching;
            inner.watching = on;
            inner.last_targets = targets;
            inner.verify_live |= turning_on;
            if on {
                inner.dirty = true;
            } else {
                inner.attempts = 0;
                inner.retry_at = None;
            }
        }
        self.shared.changed.notify_all();
    }

    pub fn wake(&self) {
        {
            let mut inner = self.shared.inner.lock();
            if inner.stopped || !inner.watching {
                return;
            }
            inner.dirty = true;
            inner.verify_live = true;
            if self.shared.options.watch_folder && !inner.stream_live {
                inner.armed = false;
                inner.attempts = 0;
                inner.retry_at = None;
            } else {
                inner.rearm = true;
            }
        }
        self.shared.changed.notify_all();
    }

    pub fn notice(&self) {
        self.shared.notice();
    }
}

impl Drop for UserScripts {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests;
