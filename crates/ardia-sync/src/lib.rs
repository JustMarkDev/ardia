pub mod adapters;
pub mod choices;
#[cfg(any(windows, test))]
mod cloud_folders;
pub mod commits;
mod drive;
pub mod host;
pub mod keys;
pub mod links;
pub mod oauth;
pub mod outside;
pub mod owner_check;
pub mod pin_choices;
#[cfg_attr(target_os = "macos", path = "platform/macos.rs")]
mod platform;
pub mod policy;
pub mod profile_sync;
pub mod remote_tab;
pub mod session_marks;
pub mod store;
pub mod summary;
pub mod telemetry_events;
pub mod vault;
mod vault_cloud;
mod vault_parallel;

#[cfg(test)]
mod crash_tests;
#[cfg(test)]
mod growth_invariants;
#[cfg(test)]
mod join_claims_tests;
#[cfg(test)]
mod phone_interop_tests;
#[cfg(test)]
mod pinned_home_tests;
#[cfg(test)]
mod rebase_tests;
#[cfg(test)]
mod settings_commit_tests;
#[cfg(test)]
mod skipped_profile_tests;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ardia_state::sync::SyncDoc;
use ardia_state::sync_api::{
    FolderInfo, FolderRecreateResult, PhraseProblem, SyncState, google_drive_account,
    google_drive_location,
};
use ardia_state::sync_engine::Clock;
use ardia_state::sync_engine::scope::{
    ScopeOptions, ScopeState, SyncScopeArgs, TransportError, compact, sync_scope,
    take_session_base_writes,
};
use ardia_state::{BrowserStore, ProfileId};
use ardia_telemetry::Consent;
use parking_lot::{Condvar, Mutex};
use serde_json::Value;
use zeroize::Zeroizing;

use adapters::{AdapterMemory, CycleContext, CycleView, DeviceDetails};
use commits::{Live, Step, Writer};
use host::SyncHost;
pub use host::device_name;
use keys::{KeyState, KeyStore};
use outside::EngineOutside;
pub use store::Scopes;
use store::{CommitError, Durable, RealFs, StoreHandle};
use vault::{ChainStatus, NewFolderError, Ubiquity, Vault};

pub const CYCLE_MS: u64 = 15_000;
pub const AFTER_EDIT_MS: u64 = 3_000;
const FOLDER_WATCH_DEBOUNCE_MS: u64 = 75;
pub const QUIT_WAIT: Duration = Duration::from_secs(3);
pub const CHAIN_OUTAGE: &str = "chainOutage";
pub const RESEED_SCOPES: &str = "reseedScopes";
pub const RESEED_CYCLE_OWED: &str = "reseedCycleOwed";
pub const APP_SCOPE: &str = "app";
pub const SETTING_EDITS_REFUSED: &str = "sync_setting_edits_refused";
pub const SYNC_FOLDERS_UNSUPPORTED: &str = "Sync folders need Ardia on macOS or Linux for now.";

pub use policy::SyncPlatformPolicy;

pub fn profile_scope(sync_id: &str) -> String {
    format!("p:{sync_id}")
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EngineStatus {
    pub state: SyncState,
    pub error: Option<String>,
    pub pending: u64,
    pub data_missing: bool,
}

pub struct Inner {
    pub doc: Arc<Mutex<SyncDoc>>,
    pub scopes: Scopes,
    pub writer: Writer,
    pub clock: Option<Clock>,
    pub status: EngineStatus,
}

use vault_parallel::{NextWake, Schedule};

pub type StatusSink = Arc<dyn Fn(&SyncEngine) + Send + Sync>;

type SettingEdit = Box<dyn FnOnce(&SyncEngine) -> bool + Send>;
type SettingPreview = Box<dyn Fn(&mut summary::Published) + Send>;

#[derive(Default)]
struct SettingEdits {
    queue: std::collections::VecDeque<(Option<SettingEdit>, SettingPreview)>,
    draining: bool,
    saved: u64,
}

const SETTING_EDITS_WAIT: Duration = Duration::from_secs(10);

pub struct SyncEngine {
    inner: Mutex<Inner>,
    doc: Arc<Mutex<SyncDoc>>,
    keys: Arc<KeyState>,
    key_store: Arc<dyn KeyStore>,
    fs: Arc<dyn Durable>,
    store: Option<StoreHandle>,
    data_dir: PathBuf,
    local_folders: bool,
    policy: Mutex<SyncPlatformPolicy>,
    host: SyncHost,
    ubiquity: Arc<dyn Ubiquity>,
    schedule: Arc<Mutex<Schedule>>,
    wake: Arc<Condvar>,
    stopping: AtomicBool,
    remote_edits: Mutex<()>,
    folder_op: AtomicBool,
    drive_sign_in: AtomicBool,
    quitting: Arc<AtomicBool>,
    memory: Arc<Mutex<AdapterMemory>>,
    published: Mutex<summary::Published>,
    setting_edits: Mutex<SettingEdits>,
    setting_edits_settled: Condvar,
    sink: Mutex<Option<StatusSink>>,
    device_name: String,
    details: DeviceDetails,
    edit_clock: Mutex<Clock>,
    #[cfg(test)]
    hooks: Mutex<TestHooks>,
}

#[cfg(test)]
type TestHook = Arc<dyn Fn() + Send + Sync>;

#[cfg(test)]
type DocHook = Arc<dyn Fn(&SyncDoc) + Send + Sync>;

#[cfg(test)]
#[derive(Default)]
struct TestHooks {
    edit_clock_held: Option<TestHook>,
    retired: Option<TestHook>,
    setting_edit_held: Option<TestHook>,
    setting_staged: Option<TestHook>,
    publication_built: Option<TestHook>,
    cycle_began: Option<DocHook>,
    snapshot_taken: Option<TestHook>,
    vault_taken: Option<TestHook>,
    launch: Option<String>,
    monotonic: Option<fn() -> f64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnOnError {
    Unavailable,
    Keychain(String),
    Folder(String),
}

pub fn note_cycle_work(snapshot_bytes: u64, reapplied: u64) {
    if snapshot_bytes > 0 {
        ardia_telemetry::counts::count("sync_snapshots_written");
        ardia_telemetry::counts::add("sync_snapshot_kb_written", (snapshot_bytes + 512) / 1024);
    }
    ardia_telemetry::counts::add("sync_crash_reapplies", reapplied);
}

pub const SYNC_CYCLES: &str = "sync_cycles";
pub const SYNC_CYCLE_MS: &str = "sync_cycle_ms";
pub const SYNC_CYCLE_LONGEST_MS: &str = "sync_cycle_longest_ms";

pub struct CycleTimer {
    consent: Option<ardia_telemetry::Consent>,
    started: Instant,
}

impl CycleTimer {
    pub fn start(consent: Option<ardia_telemetry::Consent>) -> CycleTimer {
        CycleTimer {
            consent,
            started: Instant::now(),
        }
    }
}

impl Drop for CycleTimer {
    fn drop(&mut self) {
        let ms = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        ardia_telemetry::counts::counting_under(self.consent.clone(), || {
            ardia_telemetry::counts::count(SYNC_CYCLES);
            ardia_telemetry::counts::add(SYNC_CYCLE_MS, ms);
            ardia_telemetry::counts::raise(SYNC_CYCLE_LONGEST_MS, ms);
        });
    }
}

impl TurnOnError {
    pub fn text(&self) -> String {
        match self {
            TurnOnError::Unavailable => "Sync isn’t available in this build.".to_owned(),
            TurnOnError::Keychain(store) => format!("Couldn’t save the sync key in {store}."),
            TurnOnError::Folder(problem) => format!("Couldn’t use that folder: {problem}"),
        }
    }
}

pub use ardia_state::platform_copy::{COMPUTER, COMPUTER_TITLE, OS_NAME, SECRET_STORE};

fn now_ms() -> i64 {
    ardia_state::store::now_ms()
}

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

fn folder_key(platform: ardia_state::platform_copy::Platform, path: &str) -> String {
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

pub fn this_device_details(version: String) -> DeviceDetails {
    DeviceDetails {
        version: Some(version),
        os: host::os_label(),
    }
}

impl SyncEngine {
    #[allow(clippy::too_many_arguments)]
    pub fn with_parts(
        data_dir: &Path,
        local_folders: bool,
        store: Arc<BrowserStore>,
        main: Option<std::sync::Weak<dyn host::MainThread>>,
        key_store: Box<dyn KeyStore>,
        ubiquity: Arc<dyn Ubiquity>,
        device_name: String,
        details: DeviceDetails,
    ) -> Arc<SyncEngine> {
        SyncEngine::with_fs(
            data_dir,
            local_folders,
            store,
            main,
            key_store,
            ubiquity,
            device_name,
            details,
            Arc::new(RealFs),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn with_fs(
        data_dir: &Path,
        local_folders: bool,
        store: Arc<BrowserStore>,
        main: Option<std::sync::Weak<dyn host::MainThread>>,
        key_store: Box<dyn KeyStore>,
        ubiquity: Arc<dyn Ubiquity>,
        device_name: String,
        details: DeviceDetails,
        fs: Arc<dyn Durable>,
    ) -> Arc<SyncEngine> {
        let keys = Arc::new(KeyState::default());
        let quitting = Arc::new(AtomicBool::new(false));
        let host = SyncHost::new(store, main, quitting.clone());
        let key_store: Arc<dyn KeyStore> = Arc::from(key_store);
        let outside = Arc::new(EngineOutside::new(
            host.clone(),
            key_store.clone(),
            keys.clone(),
            ubiquity.clone(),
            data_dir,
        ));
        let prepared_key = store::migrate::still_deferred(fs.as_ref(), data_dir)
            .ok()
            .filter(|waiting| *waiting)
            .and_then(|_| store::migrate::legacy_doc(fs.as_ref(), data_dir))
            .and_then(|doc| doc.device_id.filter(|_| doc.enabled))
            .and_then(|device| outside.key_for(&device).map(|key| (device, key)));
        let key_for = |device: &str| {
            prepared_key
                .as_ref()
                .filter(|(prepared_for, _)| prepared_for == device)
                .map(|(_, key)| key.clone())
        };
        let (opened, legacy) = match store::migrate::open_with_outcome(
            data_dir,
            fs.clone(),
            &key_for,
        ) {
            Ok((handle, store::migrate::Outcome::Deferred)) => {
                match store::migrate::waiting_legacy_doc(fs.as_ref(), data_dir) {
                    Ok(doc) => (Ok(handle), Some((data_dir.to_path_buf(), fs.clone(), doc))),
                    Err(problem) => (
                        Err(store::OpenError::Io(format!(
                            "the old sync.json couldn't be checked, so sync waits for the next launch: {problem}"
                        ))),
                        None,
                    ),
                }
            }
            Ok((handle, _)) => (Ok(handle), None),
            Err(problem) => {
                let recoverable = store::migrate::still_deferred(fs.as_ref(), data_dir)
                    .ok()
                    .filter(|waiting| *waiting)
                    .and_then(|_| store::migrate::waiting_legacy_doc(fs.as_ref(), data_dir).ok());
                (
                    Err(problem),
                    recoverable.map(|doc| (data_dir.to_path_buf(), fs.clone(), doc)),
                )
            }
        };
        let shown = legacy.as_ref().map(|(_, _, doc)| doc.clone());
        let unmigrated = legacy.is_some();
        let writer = Writer::new(opened, outside, legacy);
        let handle = writer.handle().cloned().or_else(|| {
            unmigrated
                .then(|| store::shared(data_dir, fs.clone()).ok())
                .flatten()
        });
        let doc = match (shown, writer.head().filter(|_| writer.initialized())) {
            (Some(legacy), _) => legacy,
            (None, Some(head)) => (*head.doc).clone(),
            (None, None) => SyncDoc::default(),
        };
        let status = match writer.problem() {
            Some(problem) => EngineStatus {
                state: SyncState::Stalled,
                error: Some(problem),
                ..EngineStatus::default()
            },
            None => EngineStatus {
                state: if doc.enabled {
                    SyncState::Starting
                } else {
                    SyncState::Off
                },
                ..EngineStatus::default()
            },
        };
        let doc = Arc::new(Mutex::new(doc));
        Arc::new(SyncEngine {
            inner: Mutex::new(Inner {
                doc: doc.clone(),
                scopes: Scopes::new(),
                writer,
                clock: None,
                status,
            }),
            doc,
            keys,
            key_store,
            fs,
            store: handle,
            data_dir: data_dir.to_path_buf(),
            local_folders,
            policy: Mutex::new(SyncPlatformPolicy::current()),
            host,
            ubiquity,
            schedule: Arc::new(Mutex::new(Schedule::default())),
            wake: Arc::new(Condvar::new()),
            stopping: AtomicBool::new(false),
            remote_edits: Mutex::new(()),
            folder_op: AtomicBool::new(false),
            drive_sign_in: AtomicBool::new(false),
            quitting,
            memory: Arc::new(Mutex::new(AdapterMemory::default())),
            published: Mutex::new(summary::Published::default()),
            setting_edits: Mutex::new(SettingEdits::default()),
            setting_edits_settled: Condvar::new(),
            sink: Mutex::new(None),
            device_name,
            details,
            edit_clock: Mutex::new(Clock::new("", None)),
            #[cfg(test)]
            hooks: Mutex::new(TestHooks::default()),
        })
    }

    pub fn set_sink(&self, sink: StatusSink) {
        *self.sink.lock() = Some(sink);
    }

    pub fn host(&self) -> &SyncHost {
        &self.host
    }

    pub fn keys(&self) -> &Arc<KeyState> {
        &self.keys
    }

    pub fn published(&self) -> summary::Published {
        self.published.lock().clone()
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn policy(&self) -> SyncPlatformPolicy {
        *self.policy.lock()
    }

    pub fn set_policy(&self, policy: SyncPlatformPolicy) {
        *self.policy.lock() = policy;
    }

    pub fn with_policy(self: Arc<Self>, policy: SyncPlatformPolicy) -> Arc<Self> {
        self.set_policy(policy);
        self
    }

    pub fn default_folder(&self) -> Option<PathBuf> {
        if self.local_folders {
            return Some(self.data_dir.join(vault::FOLDER_NAME));
        }
        ordinary_default_folder()
    }

    pub fn default_folder_path(&self) -> Option<String> {
        self.default_folder()
            .map(|folder| folder.to_string_lossy().into_owned())
    }

    pub fn icloud_available(&self) -> bool {
        if self.local_folders {
            return true;
        }
        if !self.policy().icloud_supported {
            return false;
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        vault::is_dir(&vault::icloud_drive(&home))
    }

    pub fn folder_info(&self, path: Option<&str>) -> FolderInfo {
        let default = self.default_folder().unwrap_or_default();
        if let Some((location, account)) =
            path.and_then(|path| google_drive_account(path).map(|account| (path, account)))
        {
            let storage = drive::Drive::new(self.drive_credentials(account));
            let chains = storage.chains().ok();
            return FolderInfo {
                path: location.to_owned(),
                default_path: default.to_string_lossy().into_owned(),
                icloud_available: self.icloud_available(),
                in_icloud: false,
                exists: chains.is_some(),
                writable: chains.is_some(),
                has_sync_data: chains.is_some_and(|chains| !chains.is_empty()),
                drive_cleanup_pending: false,
            };
        }
        let chosen = path.map(PathBuf::from).unwrap_or_else(|| default.clone());
        let icloud_drive_exists_here = self.policy().icloud_supported;
        let exists = vault::is_dir(&chosen);
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let drive = vault::icloud_drive(&home);
        FolderInfo {
            path: chosen.to_string_lossy().into_owned(),
            default_path: default.to_string_lossy().into_owned(),
            icloud_available: self.icloud_available(),
            in_icloud: icloud_drive_exists_here
                && !home.as_os_str().is_empty()
                && chosen.starts_with(&drive),
            exists,
            writable: exists && writable(&chosen),
            has_sync_data: exists && vault::has_sync_data(&chosen),
            drive_cleanup_pending: drive::configured() && self.pending_drive_cleanup().is_some(),
        }
    }

    pub fn folder_answer(&self, path: Option<String>) -> Option<FolderInfo> {
        let enabled_folder = {
            let doc = self.doc.lock();
            doc.enabled.then(|| doc.folder.clone()).flatten()
        };
        let chosen = answer_folder_path(
            self.policy().platform,
            path,
            enabled_folder.as_deref(),
            |path| vault::has_sync_data(Path::new(path)),
        )
        .or_else(|| self.default_folder_path())
        .map(|path| self.folder_info(Some(&path)));
        folder_answer_with(
            chosen,
            self.pending_drive_cleanup().is_some(),
            drive::configured(),
            self.icloud_available(),
        )
    }

    fn pending_drive_cleanup(&self) -> Option<String> {
        self.inner
            .lock()
            .writer
            .handle()?
            .lock()
            .pending_drive_cleanup()
            .map(str::to_owned)
    }

    fn drive_credentials(&self, account: &str) -> Arc<drive::Credentials> {
        drive::Credentials::for_directory(&self.data_dir, account)
    }

    fn vault_with_keys(
        &self,
        folder: &str,
        keys: Arc<ardia_state::sync_engine::sync_core::SyncKeys>,
    ) -> Vault {
        if let Some(account) = google_drive_account(folder) {
            Vault::google_drive(keys, self.drive_credentials(account))
        } else {
            Vault::new(Path::new(folder), keys, self.ubiquity.clone())
        }
    }

    fn vault(&self, folder: &str) -> Option<Vault> {
        Some(self.vault_with_keys(folder, self.keys.keys()?))
    }

    pub fn choose_google_drive(
        &self,
        cleanup: bool,
        open: impl FnOnce(&str),
    ) -> Result<String, String> {
        if !drive::configured() {
            return Err("Google Drive sign-in isn’t configured in this build.".into());
        }
        if self.drive_sign_in.swap(true, Ordering::AcqRel) {
            return Err("Google Drive sign-in is already open.".into());
        }
        let result = (|| {
            let (enabled, location) = {
                let doc = self.doc.lock();
                (doc.enabled, doc.folder.clone())
            };
            let expected = location.as_deref().and_then(google_drive_account);
            let pending = self.pending_drive_cleanup();
            if cleanup {
                let Some(account) = pending else {
                    return Ok(self.default_folder_path().unwrap_or_default());
                };
                self.inner.lock().writer.run_launch_effects();
                if self.pending_drive_cleanup().is_some()
                    && self.drive_credentials(&account).needs_access()
                {
                    let grant =
                        drive::Credentials::authorize(&self.data_dir, Some(&account), open)?;
                    grant.save()?;
                    self.inner.lock().writer.run_launch_effects();
                }
                self.save_doc_now()?;
                return if self.pending_drive_cleanup().is_some() {
                    Err("Google Drive cleanup is still pending. Check your connection and try again.".into())
                } else {
                    Ok(self.default_folder_path().unwrap_or_default())
                };
            }
            if enabled && expected.is_none() {
                return Err(format!(
                    "Turn off sync on this {COMPUTER} before setting up Google Drive."
                ));
            }
            let grant = drive::Credentials::authorize(
                &self.data_dir,
                if enabled { expected } else { None },
                open,
            )?;
            {
                let doc = self.doc.lock();
                if doc.enabled != enabled
                    || doc.folder != location
                    || self.stopping.load(Ordering::Acquire)
                    || self.quitting.load(Ordering::Acquire)
                {
                    return Err(
                        "Sync settings changed during Google Drive sign-in. Try again.".into(),
                    );
                }
            }
            if !enabled && pending.as_deref() == Some(grant.account.as_str()) {
                return Err(
                    "Finish the previous Google Drive cleanup before using this account again."
                        .into(),
                );
            }
            let chosen = google_drive_location(&grant.account);
            grant.save()?;
            if enabled {
                self.schedule(Duration::ZERO);
            } else {
                self.set_folder(&chosen);
            }
            ardia_telemetry::counts::count("sync_drive_connected");
            Ok(chosen)
        })();
        self.drive_sign_in.store(false, Ordering::Release);
        result
    }

    pub fn start_loop(self: &Arc<Self>) {
        let me = Arc::downgrade(self);
        let schedule = Arc::clone(&self.schedule);
        let wake = Arc::clone(&self.wake);
        let spawned = std::thread::Builder::new().name("ardia-sync".into()).spawn(
            ardia_platform::scheduling::background(move || run_loop(me, schedule, wake)),
        );
        if let Err(problem) = spawned {
            log::warn!("[sync] the sync thread couldn't start: {problem}");
        }
    }

    pub fn prepare(&self) {
        {
            let inner = self.inner.lock();
            inner
                .writer
                .consent_from(ardia_telemetry::counts::consent_in_scope());
            let doc = inner.doc.lock();
            if doc.enabled {
                inner
                    .writer
                    .outside()
                    .using(doc.device_id.as_deref(), doc.folder.as_deref());
            }
        }
        let (enabled, device) = {
            let inner = self.inner.lock();
            let doc = inner.doc.lock();
            (doc.enabled, doc.device_id.clone())
        };
        let problem = self.inner.lock().writer.problem();
        if let Some(problem) = problem {
            self.set_status(SyncState::Stalled, Some(problem), None);
            return;
        }
        if enabled && let Some(device) = device {
            let unlocked = self.unlock(&device);
            self.inner.lock().writer.run_launch_effects();
            if unlocked {
                self.load_saved_state();
                self.publish(None);
                self.schedule(Duration::from_millis(500));
            } else {
                self.set_status(
                    SyncState::Locked,
                    Some(format!(
                        "Enter your recovery phrase to keep syncing on this {COMPUTER}."
                    )),
                    None,
                );
            }
        } else {
            self.inner.lock().writer.run_launch_effects();
            let retired = self.host.state().sync_retired();
            if !retired.is_empty() {
                self.host
                    .post_action(ardia_state::actions::Action::ForgetSyncRetired {
                        profiles: retired,
                    });
            }
            self.settle_settings_without_sync();
            self.publish(None);
        }
    }

    pub fn shutdown(&self) -> bool {
        self.shutdown_within(QUIT_WAIT)
    }

    pub fn shutdown_within(&self, wait: Duration) -> bool {
        self.shutdown_by(Instant::now() + wait).succeeded
    }

    pub fn shutdown_by(&self, deadline: Instant) -> ardia_state::settled::Settled {
        self.quitting.store(true, Ordering::Release);
        let mut settled = true;
        let mut committed = true;
        {
            let mut schedule = self.schedule.lock();
            schedule.stop = true;
            self.wake.notify_all();
            while schedule.running && Instant::now() < deadline {
                self.wake.wait_until(&mut schedule, deadline);
            }
            settled &= !schedule.running;
        }
        while (self.setting_edits.lock().draining || self.stopping.load(Ordering::Acquire))
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        settled &= !(self.setting_edits.lock().draining || self.stopping.load(Ordering::Acquire));
        let inner = self
            .inner
            .try_lock_for(deadline.saturating_duration_since(Instant::now()));
        let inner_taken = inner.is_some();
        if let Some(mut inner) = inner {
            let Inner {
                doc,
                scopes,
                writer,
                clock,
                ..
            } = &mut *inner;
            note_session_writes(&mut doc.lock(), scopes, writer);
            let step = Step {
                deltas: scopes.keys().cloned().collect(),
                clock: clock.as_ref().map(Clock::last),
                ..Step::default()
            };
            if let Err(problem) = writer.commit(doc, scopes, Live::None, step) {
                log::warn!("[sync] couldn't save sync's state at quit: {problem}");
                committed = false;
            }
        }
        settled &= inner_taken;
        if let Some(store) = &self.store {
            match store.try_lock_for(deadline.saturating_duration_since(Instant::now())) {
                Some(mut store) => store.close(),
                None => {
                    log::warn!("[sync] sync's state was busy at quit, so it wasn't closed");
                    settled = false;
                }
            }
        }
        ardia_state::settled::Settled::of(settled, committed)
    }

    fn unlock(&self, device: &str) -> bool {
        match self.key_store.load(device) {
            Some(entropy) if entropy.len() == keys::ENTROPY_BYTES => {
                self.keys.set(Some(&entropy));
                self.open_with_key(device)
            }
            _ => false,
        }
    }

    fn open_with_key(&self, device: &str) -> bool {
        let Some(keys) = self.keys.keys() else {
            return false;
        };
        let Some(handle) = self.store.clone() else {
            return false;
        };
        let mut inner = self.inner.lock();
        let deferred = inner.writer.deferred() || !handle.lock().initialized();
        if deferred {
            match store::migrate::complete(&handle, &self.data_dir, self.fs.as_ref(), keys.clone())
            {
                Ok(store::migrate::Outcome::Deferred) => return false,
                Ok(_) => {}
                Err(problem) => {
                    log::warn!(
                        "[sync] sync's saved state couldn't be moved to its new format: {problem}"
                    );
                    return false;
                }
            }
        }
        if let Err(problem) = handle.lock().unlock(keys) {
            log::warn!("[sync] sync's saved state couldn't be opened: {problem}");
            return false;
        }
        if !Self::carry_deferred_tab_closes(
            &inner.writer,
            &mut inner.doc.lock(),
            &handle.lock().head().doc,
        ) {
            return false;
        }
        if deferred {
            inner.writer.migrated();
        }
        let folder = handle.lock().head().doc.folder.clone();
        inner
            .writer
            .outside()
            .using(Some(device), folder.as_deref());
        true
    }

    fn carry_deferred_tab_closes(writer: &Writer, live: &mut SyncDoc, saved: &SyncDoc) -> bool {
        let Some(baseline) = writer.deferred_baseline() else {
            return true;
        };
        match store::migrate::replay_tab_closes(baseline, live, saved) {
            Ok(Some(closes)) => {
                live.extra.insert("tabCloses".into(), closes);
            }
            Ok(None) => {
                live.extra.shift_remove("tabCloses");
            }
            Err(problem) => {
                log::warn!("[sync] queued tab closes couldn't be moved: {problem}");
                return false;
            }
        }
        true
    }

    fn adopt_head(inner: &mut Inner) -> bool {
        let Inner {
            doc,
            scopes,
            writer,
            clock,
            ..
        } = inner;
        let Some(head) = writer.adopt_head() else {
            return false;
        };
        if writer.deferred() {
            if !Self::carry_deferred_tab_closes(writer, &mut doc.lock(), &head.doc) {
                return false;
            }
            writer.migrated();
        }
        let mut meta = (*head.doc).clone();
        *scopes = (*head.scopes).clone();
        let device = meta.device_id.clone().unwrap_or_default();
        let mut known = Clock::new(&device, meta.clock.as_deref());
        if let Some(saved) = head.clock.as_deref() {
            known.observe(saved);
        }
        drop(head);
        for scoped in scopes.values() {
            for record in scoped.records.values() {
                known.observe(&record.h);
            }
        }
        if meta.device_id.is_some() {
            meta.clock = Some(known.last());
        }
        *clock = Some(known);
        merge_back(&mut doc.lock(), meta);
        true
    }

    fn reload_from_head(&self) {
        let mut inner = self.inner.lock();
        let mine = inner.doc.lock().clone();
        let was_deferred = inner.writer.deferred();
        let before = inner.writer.based_on().clone();
        if !SyncEngine::adopt_head(&mut inner) {
            return;
        }
        inner.writer.count("sync_reloads_after_stale_commits");
        let now = inner.writer.based_on().clone();
        if !was_deferred && now.setup == before.setup {
            let replayed = commits::replay_edits(&before.doc, &mine, &now.doc);
            merge_back(&mut inner.doc.lock(), replayed);
        }
        let Inner { doc, scopes, .. } = &mut *inner;
        session_marks::resume_rebases(&doc.lock(), scopes);
    }

    fn load_saved_state(&self) {
        let mut inner = self.inner.lock();
        if !SyncEngine::adopt_head(&mut inner) {
            return;
        }
        let Inner {
            doc,
            scopes,
            writer,
            clock,
            ..
        } = &mut *inner;
        let mut meta = doc.lock().clone();
        let device = meta.device_id.clone().unwrap_or_default();
        links::settle_theme_adoption(&mut meta, scopes.get(APP_SCOPE), false);
        let settings_synced = meta.enabled && meta.types.get("settings").copied().unwrap_or(false);
        let here = self.host.state();
        if meta.enabled {
            session_marks::settle_launch_mark(&mut meta, scopes, writer, &here);
        }
        merge_back(&mut doc.lock(), meta);
        let step = Step {
            deltas: scopes.keys().cloned().collect(),
            clock: clock.as_ref().map(Clock::last),
            ..Step::default()
        };
        if let Err(problem) = writer.commit(doc, scopes, Live::None, step) {
            log::warn!("[sync] couldn't save the session mark at launch: {problem}");
        }
        drop(inner);
        let inner_ref = self.inner.lock();
        let cx = self.context(&inner_ref, &device, None);
        drop(inner_ref);
        let mut app = self.inner.lock().scopes.shift_remove(APP_SCOPE);
        adapters::settings::settle_from_saved_sync(&cx, app.as_mut(), settings_synced);
        if let Some(app) = app {
            self.inner.lock().scopes.insert(APP_SCOPE.to_owned(), app);
        }
    }

    fn settle_settings_without_sync(&self) {
        let synced = {
            let doc = self.doc.lock();
            doc.enabled && doc.types.get("settings").copied().unwrap_or(false)
        };
        if synced {
            return;
        }
        let inner = self.inner.lock();
        let cx = self.context(&inner, "", None);
        drop(inner);
        adapters::settings::settle_without_sync(&cx);
    }

    pub fn schedule(&self, delay: Duration) {
        let mut schedule = self.schedule.lock();
        let due = Instant::now() + delay;
        schedule.due = Some(schedule.due.map_or(due, |known| known.min(due)));
        self.wake.notify_all();
    }

    pub fn watched_folder(&self) -> Option<String> {
        let doc = self.doc.lock();
        doc.enabled
            .then(|| doc.folder.clone())
            .flatten()
            .filter(|f| !f.trim().is_empty() && google_drive_account(f).is_none())
    }

    pub fn note_folder_changed_paths(&self, paths: &[String]) {
        if !paths.is_empty()
            && self
                .inner
                .try_lock()
                .is_some_and(|inner| vault_parallel::only_known_vault_paths(&inner.scopes, paths))
        {
            return;
        }
        self.note_folder_changed();
    }

    pub fn note_folder_changed(&self) {
        if self.quitting.load(Ordering::Acquire)
            || self.stopping.load(Ordering::Acquire)
            || !self.enabled()
        {
            return;
        }
        if self.schedule.lock().note_folder_changed(Instant::now()) {
            ardia_telemetry::counts::count("sync_folder_watch_wakeups");
            self.wake.notify_all();
        }
    }

    pub fn enabled(&self) -> bool {
        self.doc.lock().enabled
    }

    pub fn status(&self) -> EngineStatus {
        self.published.lock().status.clone()
    }

    fn set_status(&self, state: SyncState, error: Option<String>, pending: Option<u64>) {
        {
            let mut inner = self.inner.lock();
            inner.status.state = state;
            inner.status.error = error;
            if let Some(pending) = pending {
                inner.status.pending = pending;
            }
        }
        self.publish(None);
    }

    fn exclusively<R>(&self, refused_once_quitting: bool, work: impl FnOnce() -> R) -> Option<R> {
        {
            let mut schedule = self.schedule.lock();
            while schedule.running && !(refused_once_quitting && schedule.stop) {
                self.wake
                    .wait_for(&mut schedule, Duration::from_millis(200));
            }
            if refused_once_quitting && schedule.stop {
                return None;
            }
            schedule.running = true;
        }
        let result = work();
        let enabled = self.enabled();
        let mut schedule = self.schedule.lock();
        schedule.finish_run(enabled, Instant::now(), false);
        self.wake.notify_all();
        Some(result)
    }

    pub fn publish(&self, patch: Option<EngineStatus>) {
        let saved_before = self.setting_edits.lock().saved;
        #[cfg(test)]
        let built = self.hooks.lock().publication_built.take();
        let mut snapshot = {
            let mut inner = self.inner.lock();
            if let Some(patch) = patch {
                inner.status = patch;
            }
            let doc = inner.doc.lock().clone();
            summary::Published::build(
                &doc,
                &inner.scopes,
                &inner.status,
                &self.host.state(),
                now_ms(),
            )
        };
        #[cfg(test)]
        if let Some(built) = built {
            built();
        }
        {
            let edits = self.setting_edits.lock();
            if edits.saved != saved_before {
                ardia_telemetry::counts::count("sync_stale_publications_dropped");
                return;
            }
            for (_, preview) in &edits.queue {
                preview(&mut snapshot);
            }
            *self.published.lock() = snapshot;
        }
        self.notify_sink();
    }

    fn notify_sink(&self) {
        let sink = self.sink.lock().clone();
        if let Some(sink) = sink {
            sink(self);
        }
    }

    fn queue_setting_edit(
        self: &Arc<Self>,
        preview: impl Fn(&mut summary::Published) + Send + 'static,
        edit: impl FnOnce(&SyncEngine, Option<choices::ChoiceAck>) -> bool + Send + 'static,
        ack: Option<choices::ChoiceAck>,
    ) {
        let consent = ardia_telemetry::counts::consent_in_scope();
        let edit = move |engine: &SyncEngine| {
            let landed = edit(engine, ack);
            if !landed {
                ardia_telemetry::counts::add_for(consent.as_ref(), SETTING_EDITS_REFUSED, 1);
            }
            landed
        };
        let start = {
            let mut edits = self.setting_edits.lock();
            preview(&mut self.published.lock());
            edits
                .queue
                .push_back((Some(Box::new(edit)), Box::new(preview)));
            if edits.queue.len() > 1 {
                ardia_telemetry::counts::count("sync_setting_edits_queued_behind");
            }
            !std::mem::replace(&mut edits.draining, true)
        };
        self.notify_sink();
        if !start {
            return;
        }
        let me = self.clone();
        let spawned = std::thread::Builder::new()
            .name("ardia-sync-settings".into())
            .spawn(ardia_platform::scheduling::background(move || {
                me.drain_setting_edits()
            }));
        if let Err(problem) = spawned {
            log::warn!("[sync] the sync setting couldn't be saved in the background: {problem}");
            self.drain_setting_edits();
        }
    }

    fn drain_setting_edits(&self) {
        loop {
            let edit = {
                let mut edits = self.setting_edits.lock();
                match edits.queue.front_mut() {
                    Some((edit, _)) => edit.take(),
                    None => {
                        edits.draining = false;
                        self.setting_edits_settled.notify_all();
                        return;
                    }
                }
            };
            #[cfg(test)]
            let held = self.hooks.lock().setting_edit_held.take();
            #[cfg(test)]
            held.into_iter().for_each(|held| held());
            if let Some(edit) = edit {
                let _ = edit(self);
            }
            {
                let mut edits = self.setting_edits.lock();
                edits.queue.pop_front();
                edits.saved += 1;
            }
            self.publish(None);
        }
    }

    pub fn queue_type_synced(self: &Arc<Self>, data_type: &str, on: bool) {
        self.queue_type_synced_then(data_type, on, None);
    }

    pub fn queue_type_synced_then(
        self: &Arc<Self>,
        data_type: &str,
        on: bool,
        ack: Option<choices::ChoiceAck>,
    ) {
        let shown = data_type.to_owned();
        let data_type = data_type.to_owned();
        self.queue_setting_edit(
            move |published| {
                published.types.insert(shown.clone(), on);
            },
            move |engine, ack| engine.set_type_synced_then(&data_type, on, ack),
            ack,
        );
    }

    pub fn queue_profile_synced_then(
        self: &Arc<Self>,
        profile: &ProfileId,
        on: bool,
        ack: Option<choices::ChoiceAck>,
    ) {
        let shown = profile.clone();
        let profile = profile.clone();
        self.queue_setting_edit(
            move |published| {
                if let Some(found) = published.profiles.iter_mut().find(|(id, _)| *id == shown) {
                    found.1 = on;
                }
            },
            move |engine, ack| engine.set_profile_synced_then(&profile, on, ack),
            ack,
        );
    }

    pub fn queue_open_tabs_synced_then(
        self: &Arc<Self>,
        profile: &ProfileId,
        on: bool,
        ack: Option<choices::ChoiceAck>,
    ) {
        let profile = profile.clone();
        self.queue_setting_edit(
            |_| {},
            move |engine, ack| engine.set_open_tabs_synced_then(&profile, on, ack),
            ack,
        );
    }

    pub fn sync_now(&self) -> bool {
        if self.stopping.load(Ordering::Acquire)
            || !self.enabled()
            || self.status().state == SyncState::Locked
        {
            return false;
        }
        let mut schedule = self.schedule.lock();
        schedule.force_passwords = true;
        if schedule.running {
            schedule.next_wake = NextWake::Immediate;
        }
        schedule.due = Some(Instant::now());
        self.wake.notify_all();
        true
    }

    pub fn run_cycle_now(&self, retiring: bool, force_passwords: bool) {
        self.exclusively(false, || {
            let _span = ardia_profile::span(ardia_profile::Span::SyncCycle);
            self.cycle(retiring, force_passwords);
        });
    }

    fn setting_edits_saved(&self) -> bool {
        let deadline = Instant::now() + SETTING_EDITS_WAIT;
        let mut edits = self.setting_edits.lock();
        while edits.draining {
            if self
                .setting_edits_settled
                .wait_until(&mut edits, deadline)
                .timed_out()
            {
                return !edits.draining;
            }
        }
        true
    }

    fn cycle(&self, retiring: bool, force_passwords: bool) {
        if !retiring && self.stopping.load(Ordering::Acquire) {
            return;
        }
        let consent = ardia_telemetry::counts::consent_in_scope();
        self.inner.lock().writer.consent_from(consent.clone());
        if self.inner.lock().writer.take_broken() == Some(CommitError::Stale) {
            self.reload_from_head();
        }
        if !self.setting_edits_saved() {
            ardia_telemetry::counts::add_for(
                consent.as_ref(),
                "sync_cycles_waiting_on_settings",
                1,
            );
            self.schedule(Duration::from_millis(AFTER_EDIT_MS));
            return;
        }
        let (folder, device, setup) = {
            let inner = self.inner.lock();
            let doc = inner.doc.lock();
            if !doc.enabled || inner.status.state == SyncState::Locked {
                return;
            }
            let setup = inner.writer.based_on().setup.clone();
            #[cfg(test)]
            let began = self.hooks.lock().cycle_began.clone();
            #[cfg(test)]
            began.into_iter().for_each(|began| began(&doc));
            match (doc.folder.clone(), doc.device_id.clone()) {
                (Some(f), Some(d)) => (f, d, setup),
                _ => return,
            }
        };
        let _timed = CycleTimer::start(consent.clone());
        let Some(vault) = self.vault(&folder) else {
            return;
        };
        #[cfg(test)]
        let hook = self.hooks.lock().vault_taken.take();
        #[cfg(test)]
        hook.into_iter().for_each(|hook| hook());
        let was_offline = self.inner.lock().status.state == SyncState::Offline;
        let chain = vault.status();
        if chain != ChainStatus::Ok {
            self.publish_chain_gone(chain, &folder, consent.as_ref(), was_offline);
            self.save();
            return;
        }
        let outcome = ardia_telemetry::counts::counting_under(consent.clone(), || {
            self.reseed_pending(&vault, &device, setup.as_ref())
                .and_then(|_| {
                    self.cycle_scopes(&vault, &device, setup.as_ref(), retiring, force_passwords)
                })
        });
        let broken = self.inner.lock().writer.take_broken();
        match broken {
            Some(CommitError::Stale) => {
                self.reload_from_head();
                self.schedule(Duration::ZERO);
                return;
            }
            Some(CommitError::WrongSetup | CommitError::Closed) => return,
            Some(problem) => {
                self.inner.lock().writer.consent_from(consent.clone());
                if outcome.is_ok() {
                    log::warn!("[sync] cycle couldn't save its state: {problem}");
                    self.publish_status(SyncState::Stalled, Some(problem.to_string()), None);
                    self.save();
                    return;
                }
            }
            None => {}
        }
        match outcome {
            Ok(pending) => {
                {
                    let inner = self.inner.lock();
                    let mut doc = inner.doc.lock();
                    if let Some(clock) = inner.clock.as_ref() {
                        doc.clock = Some(clock.last());
                        self.edit_clock.lock().observe(&clock.last());
                    }
                    doc.extra.shift_remove(RESEED_SCOPES);
                    doc.extra.shift_remove(RESEED_CYCLE_OWED);
                    if summary::oversized_by_kind(&doc, &inner.scopes).is_empty() {
                        doc.last_synced_at = Some(now_ms());
                    }
                    note_chain_healthy(&mut doc, &folder);
                }
                self.publish(Some(EngineStatus {
                    state: SyncState::Updated,
                    error: None,
                    pending,
                    data_missing: false,
                }));
            }
            Err(problem) => {
                self.cycle_failed(problem, &vault, &folder, consent.as_ref(), was_offline)
            }
        }
        self.save();
    }

    fn cycle_failed(
        &self,
        problem: TransportError,
        vault: &Vault,
        folder: &str,
        consent: Option<&Consent>,
        was_offline: bool,
    ) {
        let first_look = !self.doc.lock().extra.contains_key(CHAIN_OUTAGE);
        match folder_loss_after(vault, &problem, first_look) {
            Some(FolderLoss::Back) => {
                note_chain_missing(&mut self.doc.lock(), folder, consent, false);
                self.schedule(Duration::ZERO);
            }
            Some(FolderLoss::Gone(status)) => {
                self.publish_chain_gone(status, folder, consent, was_offline)
            }
            None => match problem {
                TransportError::Unreadable(_) => self.publish_status(
                    SyncState::Offline,
                    Some("The sync folder can’t be read. Check that it’s still there and that Ardia can open it.".to_owned()),
                    None,
                ),
                problem => {
                    if self.status().state != SyncState::Locked {
                        log::warn!("[sync] cycle failed: {problem}");
                        self.publish_status(SyncState::Stalled, Some(problem.to_string()), None);
                    }
                }
            },
        }
    }

    fn publish_chain_gone(
        &self,
        status: ChainStatus,
        folder: &str,
        consent: Option<&Consent>,
        was_offline: bool,
    ) {
        let (state, error, data_missing) = match status {
            ChainStatus::Ok => return,
            ChainStatus::Unavailable => {
                if !was_offline {
                    ardia_telemetry::counts::add_for(consent, "sync_folder_unavailable", 1);
                }
                let error = if let Some(account) = google_drive_account(folder) {
                    if self.drive_credentials(account).needs_access() {
                        drive::Problem::Access.to_string()
                    } else {
                        drive::Problem::Unavailable.to_string()
                    }
                } else {
                    let info = self.folder_info(Some(folder));
                    ardia_state::sync_api::unavailable_folder_error(Some(&info), COMPUTER)
                };
                (SyncState::Offline, error, false)
            }
            ChainStatus::Missing => {
                note_chain_missing(&mut self.doc.lock(), folder, consent, true);
                (
                    SyncState::Stalled,
                    ardia_state::sync_api::chain_missing_text(COMPUTER),
                    true,
                )
            }
        };
        let pending = self.inner.lock().status.pending;
        self.publish(Some(EngineStatus {
            state,
            error: Some(error),
            pending,
            data_missing,
        }));
    }

    fn publish_status(&self, state: SyncState, error: Option<String>, pending: Option<u64>) {
        let status = {
            let inner = self.inner.lock();
            EngineStatus {
                state,
                error,
                pending: pending.unwrap_or(inner.status.pending),
                data_missing: inner.status.data_missing,
            }
        };
        self.publish(Some(status));
    }

    fn same_setup(inner: &mut Inner, setup: Option<&store::SetupId>) -> Result<(), TransportError> {
        if inner.writer.based_on().setup.as_ref() == setup {
            return Ok(());
        }
        let problem = inner.writer.refused(CommitError::WrongSetup);
        Err(TransportError::Failed(problem.to_string()))
    }

    fn reseed_pending(
        &self,
        vault: &Vault,
        device: &str,
        setup: Option<&store::SetupId>,
    ) -> Result<(), TransportError> {
        let owed = reseed_scopes(&self.doc.lock());
        for scope in owed {
            {
                let mut inner = self.inner.lock();
                SyncEngine::same_setup(&mut inner, setup)?;
                if inner.scopes.get(&scope).is_some_and(has_scope_data) {
                    reseed_one(&mut inner, &scope, vault, device)?;
                }
                let mut doc = inner.doc.lock();
                let left: Vec<String> = reseed_scopes(&doc)
                    .into_iter()
                    .filter(|entry| *entry != scope)
                    .collect();
                if left.is_empty() {
                    doc.extra.shift_remove(RESEED_SCOPES);
                } else {
                    doc.extra.insert(RESEED_SCOPES.into(), Value::from(left));
                }
            }
            self.save();
        }
        Ok(())
    }

    pub fn recreate_folder(&self) -> FolderRecreateResult {
        let consent = ardia_telemetry::counts::consent_in_scope();
        let shown = self.status().state;
        if !self.enabled()
            || self.stopping.load(Ordering::Acquire)
            || self.doc.lock().folder.is_none()
            || shown == SyncState::Starting
        {
            return FolderRecreateResult::Busy;
        }
        if shown == SyncState::Locked {
            return FolderRecreateResult::Locked;
        }
        if self.folder_op.swap(true, Ordering::AcqRel) {
            return FolderRecreateResult::Busy;
        }
        let result = self.exclusively(true, || {
            let (folder, device) = {
                let doc = self.doc.lock();
                (doc.folder.clone(), doc.device_id.clone())
            };
            match (folder, device) {
                _ if self.stopping.load(Ordering::Acquire) || !self.enabled() => {
                    FolderRecreateResult::Busy
                }
                _ if self.status().state == SyncState::Locked => FolderRecreateResult::Locked,
                (Some(folder), Some(device)) => {
                    self.recreate_chain_folder(&folder, &device, consent.as_ref())
                }
                _ => FolderRecreateResult::Busy,
            }
        });
        self.folder_op.store(false, Ordering::Release);
        let Some(result) = result else {
            return FolderRecreateResult::Busy;
        };
        let usable = self.enabled()
            && !self.stopping.load(Ordering::Acquire)
            && !self.quitting.load(Ordering::Acquire);
        if result.ok() && usable && self.status().state != SyncState::Locked {
            self.run_cycle_now(false, true);
        } else if usable {
            self.schedule(if result == FolderRecreateResult::Exists {
                Duration::ZERO
            } else {
                Duration::from_millis(CYCLE_MS)
            });
        }
        result
    }

    fn save_doc_now(&self) -> Result<(), String> {
        let mut inner = self.inner.lock();
        inner
            .writer
            .consent_from(ardia_telemetry::counts::consent_in_scope());
        let Inner {
            doc,
            scopes,
            writer,
            ..
        } = &mut *inner;
        writer
            .commit(doc, scopes, Live::None, Step::default())
            .map(|_| ())
            .map_err(|problem| problem.to_string())
    }

    fn recreate_chain_folder(
        &self,
        folder: &str,
        device: &str,
        consent: Option<&Consent>,
    ) -> FolderRecreateResult {
        let failed =
            || ardia_telemetry::counts::add_for(consent, "sync_folder_recreate_failures", 1);
        let Some(vault) = self.vault(folder) else {
            return FolderRecreateResult::Locked;
        };
        let chain = vault.status();
        if chain == ChainStatus::Ok {
            return FolderRecreateResult::Existing;
        }
        if google_drive_account(folder).is_some() {
            return FolderRecreateResult::Failed(
                "Set up a new Google Drive sync if the previous sync was deleted.".into(),
            );
        }
        let info = self.folder_info(Some(folder));
        if info.in_icloud && !info.icloud_available {
            failed();
            return FolderRecreateResult::CloudDriveOff;
        }
        if chain == ChainStatus::Missing || info.exists {
            failed();
            return FolderRecreateResult::Exists;
        }
        let (queued, owed) = {
            let doc = self.doc.lock();
            (
                doc.extra.get(RESEED_SCOPES).cloned(),
                doc.extra.get(RESEED_CYCLE_OWED).cloned(),
            )
        };
        let put_back = || {
            {
                let mut doc = self.doc.lock();
                match &queued {
                    Some(queued) => doc.extra.insert(RESEED_SCOPES.into(), queued.clone()),
                    None => doc.extra.shift_remove(RESEED_SCOPES),
                };
                match &owed {
                    Some(owed) => doc.extra.insert(RESEED_CYCLE_OWED.into(), owed.clone()),
                    None => doc.extra.shift_remove(RESEED_CYCLE_OWED),
                };
            }
            if self.save_doc_now().is_err() {
                self.save();
            }
        };
        {
            let inner = self.inner.lock();
            let with_data: Vec<String> = inner
                .scopes
                .iter()
                .filter(|(_, state)| has_scope_data(state))
                .map(|(scope, _)| scope.clone())
                .collect();
            let mut doc = inner.doc.lock();
            if !with_data.is_empty() {
                let mut all = reseed_scopes(&doc);
                for scope in with_data {
                    if !all.contains(&scope) {
                        all.push(scope);
                    }
                }
                doc.extra.insert(RESEED_SCOPES.into(), Value::from(all));
            }
            doc.extra
                .insert(RESEED_CYCLE_OWED.into(), Value::Bool(true));
        }
        if let Err(problem) = self.save_doc_now() {
            put_back();
            failed();
            return FolderRecreateResult::Failed(problem);
        }
        if self.folder_info(Some(folder)).exists {
            put_back();
            failed();
            return FolderRecreateResult::Exists;
        }
        if self.quitting.load(Ordering::Acquire) {
            put_back();
            return FolderRecreateResult::Busy;
        }
        match vault.create_chain_in_new_folder() {
            Ok(()) => {}
            Err(NewFolderError::Exists) => {
                put_back();
                failed();
                return FolderRecreateResult::Exists;
            }
            Err(NewFolderError::Failed(problem)) => {
                put_back();
                failed();
                return FolderRecreateResult::Failed(problem);
            }
        }
        self.publish_status(SyncState::Updating, None, None);
        let setup = self.inner.lock().writer.based_on().setup.clone();
        if let Err(problem) = self.reseed_pending(&vault, device, setup.as_ref()) {
            failed();
            let message = problem.to_string();
            log::warn!("[sync] recreating sync folder failed while uploading data: {message}");
            match folder_loss_after(&vault, &problem, false) {
                Some(FolderLoss::Gone(status)) => {
                    self.publish_chain_gone(status, folder, consent, false)
                }
                _ => self.publish_status(SyncState::Stalled, Some(message.clone()), None),
            }
            return FolderRecreateResult::UploadFailed(message);
        }
        ardia_telemetry::counts::add_for(consent, "sync_folder_recreates", 1);
        FolderRecreateResult::Recreated
    }

    fn context(&self, inner: &Inner, device: &str, view: Option<&Arc<CycleView>>) -> CycleContext {
        let doc = inner.doc.lock().clone();
        let view = view
            .cloned()
            .unwrap_or_else(|| CycleView::new(&self.host, self.host.state()));
        let state = view.state();
        CycleContext {
            removed_profile_keys: Arc::new(links::removed_record_keys(&doc, &inner.scopes, &state)),
            removed_device_keys: Arc::new(links::removed_device_keys(&doc, &inner.scopes)),
            keys: self.keys.keys(),
            host: self.host.clone(),
            view,
            doc: inner.doc.clone(),
            device_id: device.to_owned(),
            device_name: self.device_name.clone(),
            app_records: Arc::new(
                inner
                    .scopes
                    .get(APP_SCOPE)
                    .map(|s| s.records.clone())
                    .unwrap_or_default(),
            ),
            memory: self.memory.clone(),
            details: self.details.clone(),
        }
    }

    fn sync_one(
        &self,
        inner: &mut Inner,
        scope: &str,
        vault: &Vault,
        device: &str,
        adapters: &mut [Box<dyn ardia_state::sync_engine::Adapter>],
        view: Option<&Arc<CycleView>>,
    ) -> Result<u64, TransportError> {
        let history = scope != APP_SCOPE;
        let quitting = self.quitting.clone();
        let hold = move || quitting.load(Ordering::Acquire);
        let Inner {
            doc,
            scopes,
            writer,
            clock,
            ..
        } = inner;
        let doc: &Mutex<SyncDoc> = doc;
        let clock = clock.get_or_insert_with(|| Clock::new(device, doc.lock().clock.as_deref()));
        let mut state = scopes.shift_remove(scope).unwrap_or_default();
        if writer.needs_reset(scope, &state)
            && let Err(problem) =
                writer.commit(doc, scopes, Live::State(scope, &mut state), Step::default())
        {
            scopes.insert(scope.to_owned(), state);
            return Err(TransportError::Failed(problem.to_string()));
        }
        state.track_touched();
        let expired =
            |key: &str, value: &Value, now: i64| adapters::history::expired(key, value, now);
        let result = {
            let held = std::cell::RefCell::new((&mut *writer, &mut *scopes));
            let scope_name = scope.to_owned();
            let persist = |batches: &[ardia_state::sync_engine::LogFile]| {
                let mut held = held.borrow_mut();
                let (writer, others) = &mut *held;
                let step = Step {
                    outgoing: Some(batches.to_vec()),
                    ..Step::default()
                };
                writer
                    .commit(doc, others, Live::Named(&scope_name), step)
                    .map(|_| ())
                    .map_err(|problem| TransportError::Failed(problem.to_string()))
            };
            let persist_applying = |batch: &ardia_state::sync_engine::apply_batches::ApplyBatch| {
                let mut held = held.borrow_mut();
                let (writer, others) = &mut *held;
                let step = Step {
                    applying: ardia_state::sync_engine::apply_batches::chunks_of(batch),
                    ..Step::default()
                };
                let written = writer
                    .commit(doc, others, Live::Named(&scope_name), step)
                    .map(|_| ())
                    .map_err(|problem| TransportError::Failed(problem.to_string()));
                if let Some(view) = view {
                    view.refresh();
                }
                written
            };
            let before_apply = view.map(|view| {
                Box::new(move || {
                    view.refresh();
                }) as Box<dyn FnMut()>
            });
            let before_durable = |durable: ardia_state::sync_engine::scope::Durable| {
                let mut held = held.borrow_mut();
                session_marks::moved(&mut doc.lock(), held.0, durable.session_writes);
                Ok(())
            };
            let now = || now_ms();
            #[allow(unused_mut)]
            let mut options = ScopeOptions {
                expired: history.then_some(&expired as &dyn Fn(&str, &Value, i64) -> bool),
                persist: Some(Box::new(persist)),
                hold_apply: Some(&hold),
                persist_applying: Some(Box::new(persist_applying)),
                before_apply,
                before_durable: Some(Box::new(before_durable)),
                ..ScopeOptions::default()
            };
            #[cfg(test)]
            {
                let hooks = self.hooks.lock();
                if let Some(launch) = hooks.launch.clone() {
                    options.launch = launch;
                }
                if let Some(monotonic) = hooks.monotonic {
                    options.monotonic = monotonic;
                }
            }
            sync_scope(SyncScopeArgs {
                scope,
                state: &mut state,
                transport: vault,
                adapters,
                clock,
                device,
                now: &now,
                options,
            })
        };
        if let Ok(cycle) = &result {
            note_cycle_work(cycle.snapshot_bytes, cycle.reapplied);
        }
        let session_writes = take_session_base_writes(&mut state);
        session_marks::moved(&mut doc.lock(), writer, session_writes);
        let step = Step {
            touched: Some(state.take_touched()),
            deltas: vec![scope.to_owned()],
            clock: Some(clock.last()),
            ..Step::default()
        };
        if let Err(problem) = writer.commit(doc, scopes, Live::State(scope, &mut state), step) {
            log::warn!("[sync] couldn't save this cycle's changes: {problem}");
        }
        let pending = state.pending;
        scopes.insert(scope.to_owned(), state);
        result.map(|cycle| {
            ardia_telemetry::counts::add("sync_stamps_refused", cycle.stamps_refused);
            ardia_telemetry::counts::add("sync_apply_steps_dropped", cycle.steps_dropped);
            ardia_telemetry::counts::add("sync_applies_waited", cycle.applies_waited);
            pending
        })
    }

    fn cycle_scopes(
        &self,
        vault: &Vault,
        device: &str,
        setup: Option<&store::SetupId>,
        retiring: bool,
        force_passwords: bool,
    ) -> Result<u64, TransportError> {
        let mut inner = self.inner.lock();
        SyncEngine::same_setup(&mut inner, setup)?;
        let view = CycleView::captured(&self.host);
        {
            let Inner {
                doc,
                scopes,
                writer,
                ..
            } = &mut *inner;
            let mut meta = doc.lock();
            let state = view.state();
            let retired = session_marks::settle_retired(&mut meta, &state);
            if !retired.superseded.is_empty() {
                self.host
                    .post_action(ardia_state::actions::Action::ForgetSyncRetired {
                        profiles: retired.superseded,
                    });
            }
            writer.owe_acks(retired.unlinked);
            links::app_scope_of(&mut meta, scopes, now_ms());
            links::freeze_removals(&mut meta, scopes, &state);
        }
        #[cfg(test)]
        let hook = self.hooks.lock().snapshot_taken.clone();
        #[cfg(test)]
        hook.into_iter().for_each(|hook| hook());
        let cx = self.context(&inner, device, Some(&view));
        let mut app_list = adapters::app_adapters(&cx, retiring);
        self.sync_one(
            &mut inner,
            APP_SCOPE,
            vault,
            device,
            &mut app_list,
            Some(&view),
        )?;
        drop(app_list);
        {
            let Inner {
                doc,
                scopes,
                writer,
                ..
            } = &mut *inner;
            let mut meta = doc.lock().clone();
            if let Some(app) = scopes.get(APP_SCOPE) {
                links::settle_removals(&mut meta, app, &self.host.state());
            }
            let ready = scopes
                .get(APP_SCOPE)
                .is_some_and(|app| app.joined && links::ready_to_pair(&meta, app, now_ms()));
            if ready && !self.quitting.load(Ordering::Acquire) {
                links::link_profiles(&mut meta, scopes, &self.host);
                view.refresh();
            }
            links::settle_theme_adoption(&mut meta, scopes.get(APP_SCOPE), true);
            merge_back(&mut doc.lock(), meta);
            if let Err(problem) = writer.commit(doc, scopes, Live::None, Step::default()) {
                return Err(TransportError::Failed(problem.to_string()));
            }
        }
        let mut pending = inner.scopes.get(APP_SCOPE).map_or(0, |s| s.pending);
        let links_now: Vec<(String, ardia_state::sync::ProfileLink)> = inner
            .doc
            .lock()
            .profiles
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (profile_id, link) in links_now {
            let profile = ProfileId::new(profile_id.as_str());
            let exists = view.member(&profile);
            let retire = retiring || link.extra.get("retire") == Some(&Value::Bool(true));
            if !retire && (!exists || !link.enabled) {
                continue;
            }
            let scope = profile_scope(&link.sync_id);
            inner
                .scopes
                .entry(scope.clone())
                .or_insert_with(|| links::scope_for_link(&link));
            let cx = self.context(&inner, device, Some(&view));
            let mut prepared = None;
            if !retire && let Some(state) = inner.scopes.get_mut(&scope) {
                state.track_touched();
                adapters::pinned::prepare_scope(&cx, &profile, state);
                prepared = Some(state.take_touched());
                view.refresh();
            }
            if let Some(touched) = prepared {
                inner.writer.owe(&scope, touched);
            }
            let mut list = adapters::profile_adapters(&cx, &profile, retire, force_passwords);
            self.sync_one(&mut inner, &scope, vault, device, &mut list, Some(&view))?;
            drop(list);
            pending += inner.scopes.get(&scope).map_or(0, |s| s.pending);
            if !retire
                && !self.quitting.load(Ordering::Acquire)
                && cx.type_synced("extensions", &profile)
            {
                let visible = inner
                    .scopes
                    .get(&scope)
                    .map(|s| s.visible(adapters::extensions::EXTENSION))
                    .unwrap_or_default();
                adapters::extensions::reconcile(&cx, &profile, &visible);
                view.refresh();
            }
            if retire {
                let mut doc = inner.doc.lock();
                if let Some(link) = doc.profiles.get_mut(&profile_id) {
                    link.extra.shift_remove("retire");
                }
                if !self.host.state().profiles.contains_key(&profile) {
                    doc.profiles.shift_remove(&profile_id);
                    if let Some(Value::Object(sends)) = doc.extra.get_mut("sends") {
                        sends.shift_remove(&scope);
                    }
                    drop(doc);
                    inner.scopes.shift_remove(&scope);
                }
            }
        }
        Ok(pending)
    }

    fn forget(&self, device: &str) {
        self.key_store.delete(device);
        self.keys.set(None);
        owner_check::revoke();
        self.inner.lock().writer.outside().using(None, None);
    }

    pub fn save(&self) {
        self.save_landed();
    }

    fn save_landed(&self) -> bool {
        let _span = ardia_profile::span(ardia_profile::Span::SyncSave);
        for attempt in 0..2 {
            let mut inner = self.inner.lock();
            inner
                .writer
                .consent_from(ardia_telemetry::counts::consent_in_scope());
            let Inner {
                doc,
                scopes,
                writer,
                clock,
                ..
            } = &mut *inner;
            note_session_writes(&mut doc.lock(), scopes, writer);
            let step = Step {
                deltas: scopes.keys().cloned().collect(),
                clock: clock.as_ref().map(Clock::last),
                ..Step::default()
            };
            match writer.commit(doc, scopes, Live::None, step) {
                Ok(_) => {
                    writer.compact_if_due();
                    return true;
                }
                Err(CommitError::Stale) if attempt == 0 => {
                    writer.take_broken();
                    drop(inner);
                    self.reload_from_head();
                }
                Err(CommitError::Unsynced(problem)) => {
                    log::warn!(
                        "[sync] sync's state was written here, but the disk hasn't confirmed it yet: {problem}"
                    );
                    return true;
                }
                Err(problem) => {
                    log::warn!("[sync] couldn't save sync's state: {problem}");
                    return false;
                }
            }
        }
        false
    }

    fn begin(&self, folder: &str, device: &str, joining: bool) -> Result<(), String> {
        let keys = self
            .keys
            .keys()
            .ok_or_else(|| format!("Sync isn't set up on this {COMPUTER}."))?;
        if self.inner.lock().writer.deferred() {
            return Err(
                "Sync's saved state from before this version is still waiting for its recovery phrase."
                    .to_owned(),
            );
        }
        {
            let mut inner = self.inner.lock();
            let Inner {
                doc,
                scopes,
                writer,
                clock,
                status,
            } = &mut *inner;
            let types = doc.lock().types.clone();
            let mut fresh = SyncDoc {
                types,
                enabled: true,
                folder: Some(folder.to_owned()),
                device_id: Some(device.to_owned()),
                setup_at: Some(now_ms()),
                joining,
                ..SyncDoc::default()
            };
            if let Some(head) = writer.head() {
                commits::carry_legacy_markers(&head.doc, &mut fresh);
            }
            writer.consent_from(ardia_telemetry::counts::consent_in_scope());
            let here = self.host.state();
            session_marks::mark_new_sync(&mut fresh, writer, here.sync_mark());
            writer.outside().using(Some(device), Some(folder));
            let setup = store::new_setup();
            let made = writer.with_store(|store, at| {
                if store.initialized() {
                    store.begin_setup(at, setup, device.to_owned(), fresh.clone(), keys)
                } else {
                    store.install(store::Generation {
                        setup: Some(setup),
                        device: Some(device.to_owned()),
                        doc: fresh.clone(),
                        scopes: Scopes::new(),
                        sgens: Default::default(),
                        clock: None,
                        effects: Vec::new(),
                        carry_effects: false,
                        keys: Some(keys),
                    })
                }
            });
            match writer.regenerated(made) {
                Ok(_) => {}
                Err(CommitError::Unsynced(problem)) => {
                    log::warn!("[sync] the new setup isn't confirmed on disk yet: {problem}")
                }
                Err(problem) => {
                    writer.outside().using(None, None);
                    return Err(problem.to_string());
                }
            }
            *doc.lock() = fresh;
            scopes.clear();
            *clock = Some(Clock::new(device, None));
            *status = EngineStatus {
                state: SyncState::Starting,
                ..EngineStatus::default()
            };
            if let Err(problem) = writer.commit(doc, scopes, Live::None, Step::default()) {
                log::warn!("[sync] the new sync mark couldn't be saved: {problem}");
            }
        }
        self.memory.lock().clear();
        self.publish(None);
        self.schedule(Duration::ZERO);
        Ok(())
    }

    pub fn turn_on(&self, folder: &str) -> Result<(), TurnOnError> {
        if !self.policy().folder_sync_supported && google_drive_account(folder).is_none() {
            return Err(TurnOnError::Folder(SYNC_FOLDERS_UNSUPPORTED.to_owned()));
        }
        let device = ardia_state::sync_engine::sync_core::new_file_id()
            .map_err(|_| TurnOnError::Unavailable)?;
        let entropy = ardia_state::sync_engine::sync_core::phrase::generate_entropy()
            .map_err(|_| TurnOnError::Unavailable)?;
        if !self.key_store.save(&entropy[..], &device) {
            return Err(TurnOnError::Keychain(SECRET_STORE.to_owned()));
        }
        self.keys.set(Some(&entropy[..]));
        let ready = if google_drive_account(folder).is_some() {
            Ok(())
        } else {
            std::fs::create_dir_all(folder).map_err(|e| e.to_string())
        };
        let created = ready.and_then(|_| {
            self.vault(folder)
                .ok_or_else(|| "locked".to_owned())?
                .create_chain()
                .map_err(|e| e.to_string())
        });
        if let Err(problem) = created {
            self.forget(&device);
            return Err(TurnOnError::Folder(problem));
        }
        if let Err(problem) = self.begin(folder, &device, false) {
            if let Some(vault) = self.vault(folder)
                && let Err(left) = vault.delete_chain()
            {
                log::warn!("[sync] the new sync data couldn't be removed: {left}");
            }
            self.forget(&device);
            return Err(TurnOnError::Folder(problem));
        }
        Ok(())
    }

    pub fn enter_phrase(&self, folder: &str, text: &str) -> Result<(), PhraseProblem> {
        let locked = {
            let inner = self.inner.lock();
            let doc = inner.doc.lock();
            (doc.enabled && inner.status.state == SyncState::Locked)
                .then(|| (doc.device_id.clone(), doc.folder.clone()))
        };
        let (device, folder, rejoin) = match locked {
            Some((Some(device), saved)) => {
                (device, saved.unwrap_or_else(|| folder.to_owned()), true)
            }
            _ => (
                ardia_state::sync_engine::sync_core::new_file_id()
                    .map_err(|_| PhraseProblem::Unavailable)?,
                folder.to_owned(),
                false,
            ),
        };
        let entropy = phrase_entropy(text)?;
        let keys = Arc::new(ardia_state::sync_engine::sync_core::SyncKeys::new(
            &entropy[..],
        ));
        let probe = self.vault_with_keys(&folder, keys);
        let matches = match probe.drive_chain_exists() {
            Some(Err(drive::Problem::MarkerNotVisible)) => false,
            Some(result) => result.map_err(|_| PhraseProblem::Unavailable)?,
            None => probe.local_chain_state().map_err(|_| {
                if vault::is_dir(Path::new(&folder)) {
                    PhraseProblem::Unavailable
                } else {
                    PhraseProblem::FolderMissing
                }
            })?,
        };
        if !matches {
            let found = if let Some(account) = google_drive_account(&folder) {
                !drive::Drive::new(self.drive_credentials(account))
                    .chains()
                    .map_err(|_| PhraseProblem::Unavailable)?
                    .is_empty()
            } else {
                vault::has_sync_data(Path::new(&folder))
            };
            return Err(if found {
                PhraseProblem::Mismatch
            } else {
                PhraseProblem::NoData
            });
        }
        if !self.key_store.save(&entropy[..], &device) {
            return Err(PhraseProblem::Keychain);
        }
        self.keys.set(Some(&entropy[..]));
        if rejoin {
            if !self.open_with_key(&device) {
                self.keys.set(None);
                return Err(PhraseProblem::Unavailable);
            }
            self.load_saved_state();
            self.publish(Some(EngineStatus {
                state: SyncState::Starting,
                ..EngineStatus::default()
            }));
            self.schedule(Duration::ZERO);
        } else if let Err(problem) = self.begin(&folder, &device, true) {
            log::warn!("[sync] joining couldn't save sync.json: {problem}");
            self.forget(&device);
            return Err(PhraseProblem::Unavailable);
        }
        Ok(())
    }

    pub fn stop(&self, delete_data: bool) {
        if let Err(problem) = self.stop_checked(delete_data) {
            log::warn!("[sync] turning sync off failed: {problem}");
        }
    }

    pub fn stop_checked(&self, delete_data: bool) -> Result<(), String> {
        if !self.enabled() {
            return self.confirm_saved();
        }
        if self.stopping.swap(true, Ordering::AcqRel) {
            let deadline = Instant::now() + Duration::from_secs(60);
            while self.stopping.load(Ordering::Acquire) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            if self.stopping.load(Ordering::Acquire) {
                return Err("Sync is still being turned off.".to_owned());
            }
            if self.enabled() {
                return Err("Sync couldn't be turned off.".to_owned());
            }
            return self.confirm_saved();
        }
        let _remote_edits = self.remote_edits.lock();
        {
            let mut schedule = self.schedule.lock();
            schedule.due = None;
            schedule.next_wake = NextWake::None;
        }
        let shown = self.inner.lock().doc.lock().folder.clone();
        let drive_account = shown
            .as_deref()
            .and_then(google_drive_account)
            .map(str::to_owned);
        if self.status().state != SyncState::Locked {
            self.run_cycle_now(true, false);
        }
        #[cfg(test)]
        let hook = self.hooks.lock().retired.take();
        #[cfg(test)]
        hook.into_iter().for_each(|hook| hook());
        let committed = {
            let mut inner = self.inner.lock();
            let Inner {
                doc,
                scopes,
                writer,
                clock,
                status,
            } = &mut *inner;
            let (folder, types) = {
                let doc = doc.lock();
                (doc.folder.clone(), doc.types.clone())
            };
            let mut fresh = SyncDoc {
                folder: if drive_account.is_none() {
                    folder.clone()
                } else {
                    None
                },
                types,
                ..SyncDoc::default()
            };
            if let Some(head) = writer.head() {
                commits::carry_legacy_markers(&head.doc, &mut fresh);
            }
            let consent = ardia_telemetry::counts::consent_in_scope();
            writer.consent_from(consent.clone());
            let device = doc.lock().device_id.clone();
            writer.outside().using(None, None);
            let target = delete_data.then(|| folder.clone().or(shown)).flatten();
            let unmigrated = writer.deferred();
            let stalled = self
                .store
                .clone()
                .filter(|_| unmigrated && writer.handle().is_none());
            let made = match writer.handle().cloned().or_else(|| stalled.clone()) {
                Some(handle) if unmigrated => store::migrate::stop_unmigrated(
                    &handle,
                    &self.data_dir,
                    self.fs.as_ref(),
                    fresh.clone(),
                    target,
                ),
                _ => writer.with_store(|store, at| store.stop(at, fresh.clone(), target)),
            };
            let landed = matches!(made, Ok(_) | Err(CommitError::Unsynced(_)));
            if let Some(handle) = stalled.filter(|_| landed) {
                *writer = Writer::new(Ok(handle), writer.outside().clone(), None);
                writer.consent_from(consent);
            }
            let made = writer.regenerated(made);
            match &made {
                Ok(_) | Err(CommitError::Unsynced(_)) => {
                    writer.migrated();
                    let committed = writer
                        .head()
                        .map(|head| (*head.doc).clone())
                        .unwrap_or(fresh);
                    *doc.lock() = committed;
                    scopes.clear();
                    *clock = None;
                    *status = EngineStatus::default();
                }
                Err(_) => writer.outside().using(device.as_deref(), folder.as_deref()),
            }
            made
        };
        if let Err(CommitError::Unsynced(problem)) = &committed {
            let error = format!(
                "Sync was turned off, but the disk hasn't confirmed it yet, so its key is kept until it does: {problem}"
            );
            self.memory.lock().clear();
            self.stopping.store(false, Ordering::Release);
            self.settle_settings_without_sync();
            self.publish_status(SyncState::Off, Some(error.clone()), None);
            return Err(error);
        }
        if let Err(problem) = committed {
            self.stopping.store(false, Ordering::Release);
            let state = self.status().state;
            let error = format!(
                "Sync couldn't be turned off because its settings couldn't be saved: {problem}"
            );
            self.publish_status(state, Some(error.clone()), None);
            self.schedule(Duration::from_millis(AFTER_EDIT_MS));
            return Err(error);
        }
        self.memory.lock().clear();
        {
            let mut schedule = self.schedule.lock();
            schedule.due = None;
            schedule.next_wake = NextWake::None;
        }
        self.stopping.store(false, Ordering::Release);
        self.settle_settings_without_sync();
        self.publish(None);
        if drive_account.is_some() && self.pending_drive_cleanup().is_some() {
            Err("Sync is off. Google Drive cleanup is pending. Retry it in Settings.".into())
        } else {
            Ok(())
        }
    }

    fn confirm_saved(&self) -> Result<(), String> {
        let confirmed = || {
            self.store
                .as_ref()
                .is_none_or(|store| store.lock().synced())
        };
        if confirmed() {
            return Ok(());
        }
        let _ = self.save_doc_now();
        if confirmed() {
            return Ok(());
        }
        Err("Sync was turned off, but the disk hasn't confirmed it yet.".to_owned())
    }

    fn doc_changed(&self) -> bool {
        let saved = self.save_landed();
        self.publish(None);
        if self.enabled() {
            self.schedule(Duration::ZERO);
        }
        saved
    }

    fn save_setting_alone(&self, op: &commits::DocOp) -> Result<(), CommitError> {
        for attempt in 0..2 {
            let mut inner = self.inner.lock();
            inner
                .writer
                .consent_from(ardia_telemetry::counts::consent_in_scope());
            let Inner {
                doc,
                scopes,
                writer,
                ..
            } = &mut *inner;
            let step = Step {
                doc_edit: Some(commits::DocEdit(op.clone())),
                ..Step::default()
            };
            match writer.commit(doc, scopes, Live::None, step) {
                Ok(_) | Err(CommitError::Unsynced(_)) => return Ok(()),
                Err(CommitError::Stale) if attempt == 0 => {
                    writer.take_broken();
                    drop(inner);
                    self.reload_from_head();
                }
                Err(problem) => return Err(problem),
            }
        }
        Err(CommitError::Stale)
    }

    fn edit_setting(&self, op: commits::DocOp, ack: Option<choices::ChoiceAck>) -> bool {
        #[cfg(test)]
        let staged = self.hooks.lock().setting_staged.take();
        #[cfg(test)]
        staged.into_iter().for_each(|staged| staged());
        if let Err(problem) = self.save_setting_alone(&op) {
            log::warn!(
                "[sync] the sync setting couldn't be saved, so it wasn't applied: {problem}"
            );
            self.publish(None);
            if let Some(ack) = ack {
                ack.answer(false);
            }
            return false;
        }
        self.publish(None);
        if let Some(ack) = ack {
            ack.answer(true);
        }
        self.doc_changed();
        true
    }

    pub fn edit_doc(&self, edit: impl FnOnce(&mut SyncDoc, &Scopes) -> bool) -> bool {
        self.edit_doc_saved(edit).is_some()
    }

    fn edit_doc_saved(&self, edit: impl FnOnce(&mut SyncDoc, &Scopes) -> bool) -> Option<bool> {
        let changed = {
            let inner = self.inner.lock();
            let mut doc = inner.doc.lock();
            edit(&mut doc, &inner.scopes)
        };
        changed.then(|| self.doc_changed())
    }

    pub fn set_type_synced(&self, data_type: &str, on: bool) -> bool {
        self.set_type_synced_then(data_type, on, None)
    }

    fn set_type_synced_then(
        &self,
        data_type: &str,
        on: bool,
        ack: Option<choices::ChoiceAck>,
    ) -> bool {
        let named = data_type.to_owned();
        let landed = self.edit_setting(
            Arc::new(move |doc: &mut SyncDoc| {
                doc.types.insert(named.clone(), on);
                true
            }),
            ack,
        );
        if landed && data_type == "settings" && !on {
            self.settle_settings_without_sync();
        }
        landed
    }

    pub fn set_profile_synced(&self, profile: &ProfileId, on: bool) -> bool {
        self.set_profile_synced_then(profile, on, None)
    }

    fn set_profile_synced_then(
        &self,
        profile: &ProfileId,
        on: bool,
        ack: Option<choices::ChoiceAck>,
    ) -> bool {
        let profile = profile.clone();
        self.edit_setting(
            Arc::new(move |doc: &mut SyncDoc| {
                crate::profile_sync::mark_profile_synced(doc, &profile, on)
            }),
            ack,
        )
    }

    pub fn set_open_tabs_synced(&self, profile: &ProfileId, on: bool) -> bool {
        self.set_open_tabs_synced_then(profile, on, None)
    }

    fn set_open_tabs_synced_then(
        &self,
        profile: &ProfileId,
        on: bool,
        ack: Option<choices::ChoiceAck>,
    ) -> bool {
        let profile = profile.clone();
        self.edit_setting(
            Arc::new(move |doc: &mut SyncDoc| {
                if !doc.profiles.contains_key(profile.as_str()) {
                    return false;
                }
                crate::profile_sync::mark_open_tabs_synced(doc, &profile, on);
                true
            }),
            ack,
        )
    }

    pub fn set_folder(&self, path: &str) {
        let mut previous = None;
        let changed = self.edit_doc(|doc, _| {
            if doc.enabled || doc.folder.as_deref() == Some(path) {
                return false;
            }
            previous = doc.folder.replace(path.to_owned());
            true
        });
        if changed && let Some(account) = previous.as_deref().and_then(google_drive_account) {
            self.drive_credentials(account).forget();
        }
    }

    pub fn send_tab(&self, tab: &ardia_state::TabId, device: &str) -> bool {
        self.send_tab_if(tab, device, None, || true)
    }

    pub fn send_tab_if(
        &self,
        tab: &ardia_state::TabId,
        device: &str,
        checked_url: Option<&str>,
        still_wanted: impl FnOnce() -> bool,
    ) -> bool {
        if self.stopping() || self.status().state == SyncState::Locked {
            return false;
        }
        let queued = {
            let inner = self.inner.lock();
            let mut doc = inner.doc.lock();
            let state = self.host.state();
            let moved = checked_url
                .is_some_and(|url| state.tab(tab.as_str()).is_none_or(|now| now.url != url));
            if moved || !still_wanted() {
                return false;
            }
            adapters::tabs::queue_send(&mut doc, &inner.scopes, &state, tab, device, now_ms())
        };
        if queued {
            self.save();
            self.schedule(Duration::ZERO);
        }
        queued
    }

    pub fn stopping(&self) -> bool {
        self.stopping.load(Ordering::Acquire)
    }

    pub fn add_remote_profile(&self, sync_id: &str) -> Option<ProfileId> {
        self.add_remote_profile_if(sync_id, || true)
    }

    pub fn add_remote_profile_if(
        &self,
        sync_id: &str,
        still_wanted: impl FnOnce() -> bool,
    ) -> Option<ProfileId> {
        let _remote_edits = self.remote_edits.lock();
        if self.stopping() || !self.enabled() {
            return None;
        }
        let added = {
            let mut inner = self.inner.lock();
            inner
                .writer
                .consent_from(ardia_telemetry::counts::consent_in_scope());
            let Inner {
                doc,
                scopes,
                writer,
                ..
            } = &mut *inner;
            let prior_doc = {
                let held = doc.lock();
                if !still_wanted() {
                    return None;
                }
                held.clone()
            };
            let prior_scopes = scopes.clone();
            let mut meta = prior_doc.clone();
            let mut adds = Vec::new();
            let added =
                links::add_remote_profile(&mut meta, scopes, &self.host, sync_id, &mut adds);
            let committed = match &added {
                Some(_) => {
                    merge_back(&mut doc.lock(), meta);
                    let step = Step {
                        effects: adds.iter().map(links::Adding::effect).collect(),
                        ..Step::default()
                    };
                    writer.commit(doc, scopes, Live::None, step).map(|_| ())
                }
                None => Ok(()),
            };
            if let Err(problem) = &committed {
                log::warn!("[sync] the profile couldn't be added from sync: {problem}");
            }
            let landed = matches!(committed, Ok(()) | Err(CommitError::Unsynced(_)));
            if !landed || (added.is_none() && !adds.is_empty()) {
                merge_back(&mut doc.lock(), prior_doc);
                *scopes = prior_scopes;
                if committed == Err(CommitError::Stale) {
                    writer.take_broken();
                    drop(inner);
                    self.reload_from_head();
                }
                None
            } else {
                added
            }
        };
        let added = added.filter(|id| self.host.state().profiles.contains_key(id));
        self.publish(None);
        if self.enabled() {
            self.schedule(Duration::ZERO);
        }
        added
    }

    pub fn remove_remote_profile(&self, sync_id: &str) -> bool {
        self.remove_remote_profile_saved(sync_id).is_some()
    }

    pub fn remove_remote_profile_saved(&self, sync_id: &str) -> Option<bool> {
        self.remove_remote_profile_saved_if(sync_id, || true)
    }

    pub fn remove_remote_profile_saved_if(
        &self,
        sync_id: &str,
        still_wanted: impl FnOnce() -> bool,
    ) -> Option<bool> {
        let _remote_edits = self.remote_edits.lock();
        if self.stopping() || !self.enabled() {
            return None;
        }
        let state = self.host.state();
        self.edit_doc_saved(|doc, scopes| {
            still_wanted() && links::mark_removed(doc, scopes, &state, sync_id)
        })
    }

    pub fn remove_device(&self, id: &str) -> bool {
        let _remote_edits = self.remote_edits.lock();
        if self.stopping() {
            return false;
        }
        self.edit_doc(|doc, scopes| links::mark_device_removed(doc, scopes, id))
    }

    pub fn recovery_words(&self) -> Option<Vec<String>> {
        self.keys.words()
    }

    pub fn note_store_edit(&self) {
        if self.enabled() && !self.schedule.lock().running {
            self.schedule(Duration::from_millis(AFTER_EDIT_MS));
        }
    }

    pub fn note_pin_choices(
        &self,
        prev: &ardia_state::BrowserState,
        next: &ardia_state::BrowserState,
    ) {
        if pin_choices::writing_from_sync() {
            return;
        }
        let marks = pin_choices::choice_marks(prev, next);
        if marks.is_empty() {
            return;
        }
        let (device, saved_clock) = {
            let doc = self.doc.lock();
            (doc.device_id.clone().unwrap_or_default(), doc.clock.clone())
        };
        let stamps: Vec<String> = {
            let mut clock = self.edit_clock.lock();
            #[cfg(test)]
            let hook = self.hooks.lock().edit_clock_held.clone();
            #[cfg(test)]
            hook.into_iter().for_each(|hook| hook());
            if clock.device() != device {
                let mut fresh = Clock::new(&device, saved_clock.as_deref());
                fresh.observe(&clock.last());
                *clock = fresh;
            }
            marks.iter().map(|_| clock.tick()).collect()
        };
        let store = self.host.store().clone();
        let apply = move || {
            let mut stamps = stamps.into_iter();
            let current = store.snapshot();
            if let Some(next) =
                pin_choices::with_marks(&current, &marks, &mut || stamps.next().unwrap_or_default())
            {
                pin_choices::from_sync(|| store.replace(next));
            }
        };
        if self.host.has_main() {
            self.host.post(move |_| apply());
        } else {
            apply();
        }
    }

    pub fn record_open_tab_closes(&self, closes: &[(ProfileId, String)]) {
        if closes.is_empty() || self.quitting.load(Ordering::Acquire) {
            return;
        }
        let recorded = adapters::tabs::record_open_tab_closes(&mut self.doc.lock(), closes);
        if recorded {
            self.schedule(Duration::from_millis(AFTER_EDIT_MS));
        }
    }
}

enum FolderLoss {
    Back,
    Gone(ChainStatus),
}

fn folder_loss_after(
    vault: &Vault,
    problem: &TransportError,
    first_look: bool,
) -> Option<FolderLoss> {
    if !matches!(problem, TransportError::ChainMissing) {
        return None;
    }
    Some(match vault.status() {
        ChainStatus::Ok if first_look => FolderLoss::Back,
        ChainStatus::Ok => FolderLoss::Gone(ChainStatus::Missing),
        gone => FolderLoss::Gone(gone),
    })
}

fn outage_consent(outage: &Value) -> Option<Consent> {
    outage
        .get("seen")
        .and_then(Value::as_str)
        .and_then(Consent::from_epoch)
}

pub fn note_chain_missing(
    doc: &mut SyncDoc,
    folder: &str,
    consent: Option<&Consent>,
    verdict: bool,
) {
    let mut outage = doc
        .extra
        .get(CHAIN_OUTAGE)
        .filter(|outage| outage.get("folder").and_then(Value::as_str) == Some(folder))
        .cloned()
        .unwrap_or_else(|| {
            serde_json::json!({
                "folder": folder,
                "seen": consent.map(|c| c.epoch().to_owned()),
                "counted": false,
            })
        });
    let seen = outage_consent(&outage);
    let counted = outage.get("counted").and_then(Value::as_bool) == Some(true);
    if verdict && !counted && ardia_telemetry::still_valid(seen.as_ref()) {
        outage["counted"] = Value::Bool(true);
        ardia_telemetry::counts::add_for(seen.as_ref(), "sync_chain_missing_cycles", 1);
    }
    doc.extra.insert(CHAIN_OUTAGE.into(), outage);
}

pub fn note_chain_healthy(doc: &mut SyncDoc, folder: &str) {
    let Some(outage) = doc.extra.shift_remove(CHAIN_OUTAGE) else {
        return;
    };
    let seen = outage_consent(&outage);
    if outage.get("folder").and_then(Value::as_str) == Some(folder)
        && outage.get("counted").and_then(Value::as_bool) == Some(true)
        && ardia_telemetry::still_valid(seen.as_ref())
    {
        ardia_telemetry::counts::add_for(seen.as_ref(), "sync_chain_returns", 1);
    }
}

pub fn reseed_scopes(doc: &SyncDoc) -> Vec<String> {
    doc.extra
        .get(RESEED_SCOPES)
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

pub fn reseeding(doc: &SyncDoc) -> bool {
    !reseed_scopes(doc).is_empty()
        || doc.extra.get(RESEED_CYCLE_OWED).and_then(Value::as_bool) == Some(true)
}

pub fn has_scope_data(state: &ScopeState) -> bool {
    !state.records.is_empty()
        || !state.outbox.is_empty()
        || state.journal.as_ref().is_some_and(|j| !j.is_empty())
        || !state.vv.is_empty()
}

fn reseed_one(
    inner: &mut Inner,
    scope: &str,
    vault: &Vault,
    device: &str,
) -> Result<(), TransportError> {
    let Inner {
        doc,
        scopes,
        writer,
        clock,
        ..
    } = inner;
    let doc: &Mutex<SyncDoc> = doc;
    let clock = clock.get_or_insert_with(|| Clock::new(device, doc.lock().clock.as_deref()));
    let mut state = scopes.shift_remove(scope).unwrap_or_default();
    state.track_touched();
    state.files.clear();
    state.damaged.clear();
    state.pending_since = None;
    state.pending = 0;
    let expired = |key: &str, value: &Value, now: i64| adapters::history::expired(key, value, now);
    let result = {
        let held = std::cell::RefCell::new((&mut *writer, &mut *scopes));
        let scope_name = scope.to_owned();
        let persist = |batches: &[ardia_state::sync_engine::LogFile]| {
            let mut held = held.borrow_mut();
            let (writer, others) = &mut *held;
            let step = Step {
                outgoing: Some(batches.to_vec()),
                ..Step::default()
            };
            writer
                .commit(doc, others, Live::Named(&scope_name), step)
                .map(|_| ())
                .map_err(|problem| TransportError::Failed(problem.to_string()))
        };
        let before_durable = |durable: ardia_state::sync_engine::scope::Durable| {
            let mut held = held.borrow_mut();
            session_marks::moved(&mut doc.lock(), held.0, durable.session_writes);
            Ok(())
        };
        let mut options = ScopeOptions {
            expired: (scope != APP_SCOPE).then_some(&expired as &dyn Fn(&str, &Value, i64) -> bool),
            persist: Some(Box::new(persist)),
            before_durable: Some(Box::new(before_durable)),
            ..ScopeOptions::default()
        };
        compact(
            &mut state,
            vault,
            scope,
            device,
            now_ms(),
            &mut options,
            true,
        )
    };
    let step = Step {
        touched: Some(state.take_touched()),
        deltas: vec![scope.to_owned()],
        clock: Some(clock.last()),
        ..Step::default()
    };
    if let Err(problem) = writer.commit(doc, scopes, Live::State(scope, &mut state), step) {
        log::warn!("[sync] couldn't save the reseeded scope: {problem}");
    }
    scopes.insert(scope.to_owned(), state);
    result.map(|_| ())
}

fn note_session_writes(doc: &mut SyncDoc, scopes: &mut Scopes, writer: &mut Writer) {
    let writes: u64 = scopes.values_mut().map(take_session_base_writes).sum();
    session_marks::moved(doc, writer, writes);
}

fn merge_back(doc: &mut SyncDoc, mut meta: SyncDoc) {
    if let Some(closes) = doc.extra.get("tabCloses").cloned() {
        meta.extra.insert("tabCloses".into(), closes);
    }
    *doc = meta;
}

pub fn ordinary_default_folder() -> Option<PathBuf> {
    host::ordinary_default_folder()
}

fn writable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| !m.permissions().readonly())
}

pub fn phrase_entropy(text: &str) -> Result<Zeroizing<[u8; 32]>, PhraseProblem> {
    use ardia_state::sync_engine::sync_core::PhraseError;
    let tokens = ardia_state::sync_engine::sync_core::phrase::tokens(text);
    match ardia_state::sync_engine::sync_core::phrase::entropy(text) {
        Ok(entropy) => Ok(entropy),
        Err(PhraseError::WordCount(n)) => Err(PhraseProblem::WordCount(n)),
        Err(PhraseError::UnknownWord(index)) => Err(PhraseProblem::UnknownWord(
            tokens.get(index).map(|t| t.to_string()).unwrap_or_default(),
        )),
        Err(PhraseError::Checksum) => Err(PhraseProblem::Checksum),
    }
}

impl Drop for SyncEngine {
    fn drop(&mut self) {
        self.schedule.lock().stop = true;
        self.wake.notify_all();
    }
}

fn run_loop(
    engine: std::sync::Weak<SyncEngine>,
    schedule_lock: Arc<Mutex<Schedule>>,
    wake: Arc<Condvar>,
) {
    loop {
        let (me, job) = {
            let mut schedule = schedule_lock.lock();
            loop {
                if schedule.stop {
                    return;
                }
                if schedule.running {
                    wake.wait(&mut schedule);
                    continue;
                }
                match schedule.due {
                    Some(due) if due <= Instant::now() => break,
                    Some(due) => {
                        wake.wait_until(&mut schedule, due);
                    }
                    None => {
                        wake.wait(&mut schedule);
                    }
                }
            }
            let Some(me) = engine.upgrade() else {
                return;
            };
            schedule.due = None;
            schedule.running = true;
            let force = std::mem::take(&mut schedule.force_passwords);
            schedule.next_wake = NextWake::None;
            (me, force)
        };
        ardia_platform::scheduling::drained(|| me.cycle(false, job));
        let mut schedule = schedule_lock.lock();
        let enabled = me.inner.try_lock().is_none_or(|i| i.doc.lock().enabled);
        schedule.finish_run(enabled, Instant::now(), true);
        wake.notify_all();
        drop(schedule);
        drop(me);
    }
}

#[cfg(test)]
mod cycle_timer_tests {
    use super::*;

    #[test]
    fn each_timed_cycle_adds_to_the_count_the_total_and_the_longest() {
        let _started = ardia_telemetry::test_client::start(true);
        let consent = ardia_telemetry::consent_now();
        assert!(consent.is_some());
        drop(CycleTimer::start(consent.clone()));
        drop(CycleTimer {
            consent: consent.clone(),
            started: Instant::now() - Duration::from_millis(40),
        });
        drop(CycleTimer::start(None));
        let taken = ardia_telemetry::counts::take(consent.as_ref());
        assert_eq!(taken[SYNC_CYCLES], serde_json::json!(2));
        for key in [SYNC_CYCLE_MS, SYNC_CYCLE_LONGEST_MS] {
            assert!(taken[key].as_u64().unwrap_or(0) >= 40, "{key}");
        }
    }
}

#[cfg(test)]
mod stalled_migration_tests {
    use std::fs;
    use std::path::Path;

    use ardia_state::sync_api::SyncState;

    use super::keys::{FileKeyStore, KeyStore};
    use super::store::migrate;
    use super::tests::{fresh_store, open_engine, pstr, tmp};
    use super::{Durable, RealFs};

    const FIXTURES: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/store/fixtures/with-device"
    );

    #[test]
    fn stalled_migration_stop_and_away_folder_keep_key_and_handle_unchecked_sync_json() {
        let _quiet = ardia_telemetry::test_client::quiet_unless_counting();
        let fixture = || {
            let dir = tmp();
            for e in fs::read_dir(FIXTURES).unwrap().map(Result::unwrap) {
                fs::copy(e.path(), dir.path().join(e.file_name())).unwrap();
            }
            dir
        };
        let launch = |d: &Path| open_engine(d, fresh_store("stalled"), "Stalled Mac");
        let has_key = |d: &Path| FileKeyStore::new(d).load("DEV").is_some();
        let id = |p: &Path| {
            let m = fs::metadata(p).unwrap();
            (m.len(), m.modified().unwrap())
        };
        let stall_and_stop = |d: &Path, delete_data: bool| {
            assert!(FileKeyStore::new(d).save(&[9u8; 32], "DEV"));
            let state = d.join(migrate::LEGACY_STATE);
            ardia_fs::sparse_files::grow(&fs::File::create(&state).unwrap(), 1 << 40).unwrap();
            let before = id(&state);
            let e = launch(d);
            assert_eq!(e.published().status.state, SyncState::Stalled);
            assert!(e.enabled() && e.stop_checked(delete_data).is_ok() && !e.enabled());
            assert!(e.published().status.state != SyncState::Stalled && has_key(d));
            (state, before)
        };
        let restore_and_move = |d: &Path, state: &Path| {
            fs::copy(Path::new(FIXTURES).join(migrate::LEGACY_STATE), state).unwrap();
            assert!(!launch(d).enabled() && !RealFs.exists(state) && has_key(d));
        };

        let data = fixture();
        let (state, before) = stall_and_stop(data.path(), false);
        assert!(id(&state) == before && !migrate::deferred(&RealFs, data.path()));
        let rel = launch(data.path());
        assert_eq!(rel.published().status.state, SyncState::Off);
        assert!(
            !rel.enabled() && RealFs.exists(&state) && id(&state) == before && has_key(data.path())
        );
        drop(rel);
        restore_and_move(data.path(), &state);

        let unchecked = fixture();
        let marker = super::store::store_root(unchecked.path()).join(migrate::MARKER);
        fs::create_dir_all(marker).unwrap();
        let launched = launch(unchecked.path());
        let w = &launched.inner.lock().writer;
        assert!(
            !w.deferred()
                && w.problem()
                    .is_some_and(|p| p.contains("couldn't be checked"))
        );

        let away_dir = fixture();
        let d = away_dir.path();
        let (away, doc) = (d.join("away-folder"), d.join(migrate::LEGACY_DOC));
        let mut legacy: serde_json::Value =
            serde_json::from_slice(&fs::read(&doc).unwrap()).unwrap();
        legacy["folder"] = serde_json::Value::String(pstr(&away));
        fs::write(&doc, serde_json::to_vec(&legacy).unwrap()).unwrap();
        let (away_state, _) = stall_and_stop(d, true);
        restore_and_move(d, &away_state);
        fs::create_dir(&away).unwrap();
        assert!(!launch(d).enabled() && has_key(d));
    }
}
