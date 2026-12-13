pub mod adapters;
mod chain_outage;
pub mod choices;
pub mod commits;
mod device_details;
mod doc_edits;
mod drive;
mod engine_thread;
mod folder_paths;
pub mod host;
pub mod keys;
pub mod links;
pub mod oauth;
pub mod outside;
pub mod owner_check;
pub mod pairing;
pub mod pin_choices;
pub mod profile_sync;
pub mod relay;
pub mod remote_tab;
mod scope_sync;
pub mod session_marks;
pub mod store;
pub mod summary;
pub mod telemetry_events;
pub mod vault;

#[cfg(all(test, unix))]
mod crash_tests;
#[cfg(all(test, unix))]
mod growth_invariants;
#[cfg(all(test, unix))]
mod phone_interop_tests;
#[cfg(all(test, unix))]
mod rebase_tests;
#[cfg(all(test, unix))]
mod settings_commit_tests;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ardia_state::sync::SyncDoc;
use ardia_state::sync_api::{
    DEFAULT_RELAY_URL, FolderInfo, FolderRecreateResult, PairingPollView, PairingSlotView,
    PhraseProblem, SyncState, google_drive_account, google_drive_location, relay_location,
    relay_url,
};
use ardia_state::sync_engine::Clock;
use ardia_state::sync_engine::scope::TransportError;
use ardia_state::{BrowserStore, ProfileId};
use ardia_telemetry::Consent;
use parking_lot::{Condvar, Mutex};
use serde_json::Value;
use zeroize::Zeroizing;

use adapters::{AdapterMemory, CycleView, DeviceDetails};
use commits::{Live, Step, Writer};
use host::SyncHost;
use keys::{KeyState, KeyStore};
use outside::EngineOutside;
pub use store::Scopes;
use store::{CommitError, Durable, RealFs, StoreHandle};
use vault::{ChainStatus, NewFolderError, Ubiquity, Vault};

use chain_outage::{FolderLoss, folder_loss_after};
pub use chain_outage::{
    has_scope_data, note_chain_healthy, note_chain_missing, reseed_scopes, reseeding,
};
pub use device_details::{device_name, this_device_details};
#[cfg(test)]
use folder_paths::folder_key;
use folder_paths::writable;
pub use folder_paths::{answer_folder_path, folder_answer_with, ordinary_default_folder};
use scope_sync::{note_session_writes, reseed_one};

pub const CYCLE_MS: u64 = 15_000;
pub const AFTER_EDIT_MS: u64 = 3_000;
pub const RELAY_AFTER_EDIT_MS: u64 = 200;
pub const QUIT_WAIT: Duration = Duration::from_secs(3);
pub const CHAIN_OUTAGE: &str = "chainOutage";
pub const RESEED_SCOPES: &str = "reseedScopes";
pub const RESEED_CYCLE_OWED: &str = "reseedCycleOwed";
pub const APP_SCOPE: &str = "app";
pub const SETTING_EDITS_REFUSED: &str = "sync_setting_edits_refused";

pub fn profile_scope(sync_id: &str) -> String {
    format!("p:{sync_id}")
}

pub fn history_scope(sync_id: &str) -> String {
    format!("p:{sync_id}:h")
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

#[derive(Default)]
struct Schedule {
    due: Option<Instant>,
    again: bool,
    force_passwords: bool,
    stop: bool,
    running: bool,
}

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
    relay_clients: Mutex<std::collections::HashMap<(String, String, String), Arc<relay::Relay>>>,
    relay_stream: Mutex<Option<(String, relay::StreamGuard)>>,
    active_pairing: Mutex<Option<ActivePairing>>,
    pending_join: Mutex<Option<PendingPairingJoin>>,
    #[cfg(test)]
    hooks: Mutex<TestHooks>,
}

struct ActivePairing {
    slot_id: String,
    code: String,
    relay_url: String,
    keypair: pairing::PairingKeypair,
}

struct PendingPairingJoin {
    slot_id: String,
    code: String,
    relay_url: String,
    opener_pub: [u8; 32],
    joiner_keypair: pairing::PairingKeypair,
    device_key_seed: zeroize::Zeroizing<[u8; 32]>,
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

const SYNC_FOLDERS_UNSUPPORTED: &str = "Sync folders need Ardia on macOS or Linux for now.";
const RELAY_KEY_SUPERSEDED: &str = "This Ardia Sync setup is from an earlier version. Turn sync off, create a new Recovery Kit on one trusted computer, and pair your other devices again. Don't reuse your old recovery phrase.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unlock {
    Opened,
    Locked,
    Superseded,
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
            .filter(|doc| doc.enabled)
            .and_then(|doc| {
                let device = doc.device_id.clone()?;
                outside
                    .key_for(&device, doc.folder.as_deref())
                    .map(|key| (device, key))
            });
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
            relay_clients: Mutex::new(std::collections::HashMap::new()),
            relay_stream: Mutex::new(None),
            active_pairing: Mutex::new(None),
            pending_join: Mutex::new(None),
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
        if !cfg!(target_os = "macos") {
            return false;
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        vault::is_dir(&vault::icloud_drive(&home))
    }

    pub fn folder_info(&self, path: Option<&str>) -> FolderInfo {
        let default = self.default_folder().unwrap_or_default();
        let default_relay = relay_location(DEFAULT_RELAY_URL);
        let path = if path.is_none() && !self.local_folders {
            Some(default_relay.as_str())
        } else {
            path
        };
        if let Some((location, url)) = path.and_then(|path| relay_url(path).map(|url| (path, url)))
        {
            let reachable = relay::Relay::probe_health(url);
            return FolderInfo {
                path: location.to_owned(),
                default_path: default.to_string_lossy().into_owned(),
                icloud_available: self.icloud_available(),
                in_icloud: false,
                exists: reachable,
                writable: reachable,
                has_sync_data: false,
                drive_cleanup_pending: false,
            };
        }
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
        let icloud_drive_exists_here = cfg!(target_os = "macos");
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
        let cleanup_pending = self.pending_drive_cleanup().is_some();
        let chosen = answer_folder_path(
            ardia_state::platform_copy::PLATFORM,
            path,
            enabled_folder.as_deref(),
            |path| vault::has_sync_data(Path::new(path)),
        )
        .or_else(|| {
            let default_folder = self.default_folder_path();
            if default_folder
                .as_deref()
                .is_some_and(|p| vault::has_sync_data(Path::new(p)))
            {
                return default_folder;
            }
            if cleanup_pending && drive::configured() {
                return None;
            }
            if !self.local_folders {
                Some(ardia_state::sync_api::relay_location(
                    ardia_state::sync_api::DEFAULT_RELAY_URL,
                ))
            } else {
                default_folder
            }
        })
        .map(|path| self.folder_info(Some(&path)));
        folder_answer_with(
            chosen,
            cleanup_pending,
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

    fn relay_for(
        &self,
        url: &str,
        keys: &ardia_state::sync_engine::sync_core::SyncKeys,
        device_id: &str,
    ) -> Result<Arc<relay::Relay>, relay::RelayError> {
        let key = (
            url.trim_end_matches('/').to_owned(),
            keys.chain_tag().to_owned(),
            device_id.to_owned(),
        );
        if let Some(existing) = self.relay_clients.lock().get(&key) {
            return Ok(Arc::clone(existing));
        }
        let signing_key =
            relay::Relay::load_or_create_device_key(self.key_store.as_ref(), device_id)?;
        let client = Arc::new(relay::Relay::new(
            key.0.clone(),
            key.1.clone(),
            key.2.clone(),
            signing_key,
        ));
        self.relay_clients.lock().insert(key, Arc::clone(&client));
        Ok(client)
    }

    fn discard_relay_device(&self, device: &str) {
        relay::Relay::device_key_gone(self.key_store.as_ref(), device);
        self.relay_clients
            .lock()
            .retain(|(_, _, known), _| known != device);
    }

    fn drop_relay_clients(&self) {
        *self.relay_stream.lock() = None;
        self.relay_clients.lock().clear();
    }

    pub fn uses_relay(&self) -> bool {
        self.doc
            .lock()
            .folder
            .as_deref()
            .and_then(relay_url)
            .is_some()
    }

    pub fn choose_relay(&self, url: Option<String>) -> Result<String, String> {
        let target = url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_RELAY_URL);
        let location = relay_location(target);
        if relay_url(&location).is_none() {
            return Err("Relay URL must use https:// (or http:// on localhost).".to_owned());
        }
        self.set_folder(&location)?;
        Ok(location)
    }

    pub fn open_pairing(&self, session: &std::sync::Weak<()>) -> Result<PairingSlotView, String> {
        let (folder, device) = {
            let doc = self.doc.lock();
            if !doc.enabled {
                return Err("Turn on Ardia Sync before pairing another device.".to_owned());
            }
            (doc.folder.clone(), doc.device_id.clone())
        };
        let url = folder
            .as_deref()
            .and_then(relay_url)
            .ok_or_else(|| "Pairing codes require Ardia Sync.".to_owned())?
            .to_owned();
        let device_id = device.ok_or_else(|| "No active sync device.".to_owned())?;
        let keys = self
            .keys
            .keys()
            .ok_or_else(|| "Ardia Sync is locked.".to_owned())?;
        let client = self
            .relay_for(&url, &keys, &device_id)
            .map_err(|_| "Ardia Sync relay is unavailable.".to_owned())?;
        let keypair = pairing::generate_keypair()
            .map_err(|_| "Could not generate pairing key.".to_owned())?;
        let opener_payload = pairing::encode_pub(&keypair.public);
        let opened = client
            .open_pairing(&opener_payload)
            .map_err(|e| e.to_string())?;
        let mut active = self.active_pairing.lock();
        if session.upgrade().is_none() {
            return Err("Pairing was cancelled.".to_owned());
        }
        *active = Some(ActivePairing {
            slot_id: opened.slot_id.clone(),
            code: opened.code.clone(),
            relay_url: url,
            keypair,
        });
        Ok(PairingSlotView {
            slot_id: opened.slot_id,
            code: opened.code,
            expires_at_ms: opened.expires_at_ms,
        })
    }

    pub fn poll_pairing(&self, slot_id: &str) -> Result<PairingPollView, String> {
        let url = {
            let active = self.active_pairing.lock();
            active
                .as_ref()
                .filter(|a| a.slot_id == slot_id)
                .map(|a| a.relay_url.clone())
                .ok_or_else(|| "Pairing session expired.".to_owned())?
        };
        let reply = relay::Relay::poll_pairing_anonymous(&url, slot_id, false)
            .map_err(|e| e.to_string())?;
        Ok(PairingPollView {
            status: reply.status,
            joiner_device_name: reply.joiner_device_name,
        })
    }

    pub fn confirm_pairing(&self, slot_id: &str) -> Result<(), String> {
        let (folder, device) = {
            let doc = self.doc.lock();
            (doc.folder.clone(), doc.device_id.clone())
        };
        let url = folder
            .as_deref()
            .and_then(relay_url)
            .ok_or_else(|| "Pairing codes require Ardia Sync.".to_owned())?
            .to_owned();
        let device_id = device.ok_or_else(|| "No active sync device.".to_owned())?;
        let keys = self
            .keys
            .keys()
            .ok_or_else(|| "Ardia Sync is locked.".to_owned())?;
        let sync_root = self
            .keys
            .relay_sync_root()
            .ok_or_else(|| "Ardia Sync key is unavailable.".to_owned())?;
        let client = self
            .relay_for(&url, &keys, &device_id)
            .map_err(|_| "Ardia Sync relay is unavailable.".to_owned())?;
        let reply = relay::Relay::poll_pairing_anonymous(&url, slot_id, false)
            .map_err(|e| e.to_string())?;
        let joiner_payload = reply
            .joiner_payload
            .as_deref()
            .ok_or_else(|| "Waiting for the other device to enter the code.".to_owned())?;
        let joiner_pub = pairing::decode_pub(joiner_payload)
            .ok_or_else(|| "Invalid pairing key from joining device.".to_owned())?;
        let new_device_id = ardia_state::sync_engine::sync_core::new_file_id()
            .map_err(|_| "Could not generate device ID.".to_owned())?;
        let confirm_bundle = {
            let active = self.active_pairing.lock();
            let slot = active
                .as_ref()
                .filter(|a| a.slot_id == slot_id)
                .ok_or_else(|| "Pairing session expired.".to_owned())?;
            pairing::seal_sync_root_for_joiner(
                &sync_root,
                &slot.keypair,
                &joiner_pub,
                &slot.code,
                slot_id,
                keys.chain_tag(),
                &new_device_id,
            )
            .ok_or_else(|| "Could not seal sync key for joining device.".to_owned())?
        };
        client
            .confirm_pairing(slot_id, &new_device_id, &confirm_bundle, None)
            .map_err(|e| e.to_string())?;
        self.active_pairing
            .lock()
            .take_if(|slot| slot.slot_id == slot_id);
        Ok(())
    }

    pub fn join_with_pairing_code(
        &self,
        relay_url_str: &str,
        code: &str,
        session: &std::sync::Weak<()>,
    ) -> Result<PairingSlotView, String> {
        if self.enabled() {
            return Err("This device is already syncing.".to_owned());
        }
        let base_url = relay_url_str.trim().trim_end_matches('/');
        let location = relay_location(base_url);
        let validated = relay_url(&location)
            .ok_or_else(|| "Invalid sync relay URL.".to_owned())?
            .to_owned();
        let joiner_keypair = pairing::generate_keypair()
            .map_err(|_| "Could not generate pairing key.".to_owned())?;
        let device_key_seed =
            relay::Relay::generate_device_key_seed().map_err(|e| e.to_string())?;
        let ed25519_pub = relay::Relay::device_key_pub_b64(&device_key_seed);
        let joiner_payload = pairing::encode_pub(&joiner_keypair.public);
        let joined = relay::Relay::join_pairing_anonymous(
            &validated,
            code,
            &self.device_name,
            &ed25519_pub,
            &joiner_payload,
        )
        .map_err(|e| e.to_string())?;
        let opener_pub = pairing::decode_pub(&joined.opener_payload)
            .ok_or_else(|| "Invalid pairing response from existing device.".to_owned())?;
        let mut pending = self.pending_join.lock();
        if session.upgrade().is_none() {
            return Err("Pairing was cancelled.".to_owned());
        }
        *pending = Some(PendingPairingJoin {
            slot_id: joined.slot_id.clone(),
            code: code.to_owned(),
            relay_url: validated,
            opener_pub,
            joiner_keypair,
            device_key_seed,
        });
        Ok(PairingSlotView {
            slot_id: joined.slot_id,
            code: code.to_owned(),
            expires_at_ms: joined.expires_at_ms,
        })
    }

    pub fn complete_pairing_join(
        &self,
        slot_id: &str,
        session: &std::sync::Weak<()>,
    ) -> Result<PairingPollView, String> {
        let (url, code, opener_pub) = {
            let pending = self.pending_join.lock();
            let slot = pending
                .as_ref()
                .filter(|p| p.slot_id == slot_id)
                .ok_or_else(|| "No active pairing request.".to_owned())?;
            (slot.relay_url.clone(), slot.code.clone(), slot.opener_pub)
        };
        let reply =
            relay::Relay::poll_pairing_anonymous(&url, slot_id, true).map_err(|e| e.to_string())?;
        if reply.status != "confirmed" {
            return Ok(PairingPollView {
                status: reply.status,
                joiner_device_name: reply.joiner_device_name,
            });
        }
        let chain_tag = reply
            .chain_tag
            .as_deref()
            .ok_or_else(|| "Missing chain identifier from pairing confirmation.".to_owned())?;
        let bundle = reply
            .confirm_bundle
            .as_deref()
            .ok_or_else(|| "Missing key bundle from pairing confirmation.".to_owned())?;
        let (sync_root, new_device_id, device_key_seed) = {
            let mut pending = self.pending_join.lock();
            if session.upgrade().is_none() || self.enabled() {
                return Err("Pairing was cancelled.".to_owned());
            }
            let slot = pending
                .take_if(|p| p.slot_id == slot_id)
                .ok_or_else(|| "No active pairing request.".to_owned())?;
            let (sync_root, new_device_id) = pairing::open_sync_root_from_opener(
                bundle,
                &slot.joiner_keypair,
                &opener_pub,
                &code,
                slot_id,
                chain_tag,
            )
            .ok_or_else(|| "Could not verify the pairing key bundle.".to_owned())?;
            (sync_root, new_device_id, slot.device_key_seed)
        };
        if session.upgrade().is_none() {
            return Err("Pairing was cancelled.".to_owned());
        }
        let encoded_root = keys::KeySecret::RelayPaired(sync_root).encode();
        if !self.key_store.save(&encoded_root, &new_device_id)
            || !relay::Relay::save_device_key_seed(
                self.key_store.as_ref(),
                &new_device_id,
                &device_key_seed,
            )
        {
            self.forget(&new_device_id);
            return Err(SECRET_STORE.to_owned());
        }
        self.keys.set(Some(&encoded_root));
        let location = relay_location(&url);
        if let Err(problem) = self.begin(&location, &new_device_id, true) {
            self.forget(&new_device_id);
            return Err(problem);
        }
        ardia_telemetry::counts::count("sync_pairing_code_joins");
        Ok(PairingPollView {
            status: "confirmed".to_owned(),
            joiner_device_name: None,
        })
    }

    fn ensure_relay_stream(self: &Arc<Self>) {
        let (enabled, folder, device) = {
            let doc = self.doc.lock();
            (doc.enabled, doc.folder.clone(), doc.device_id.clone())
        };
        let target = enabled
            .then_some(())
            .and_then(|_| folder.as_deref().and_then(relay_url).map(str::to_owned))
            .zip(device)
            .zip(self.keys.keys());
        let Some(((url, device_id), keys)) = target else {
            *self.relay_stream.lock() = None;
            return;
        };
        let stream_key = format!("{url}|{}|{device_id}", keys.chain_tag());
        if self
            .relay_stream
            .lock()
            .as_ref()
            .is_some_and(|(k, _)| k == &stream_key)
        {
            return;
        }
        if let Ok(client) = self.relay_for(&url, &keys, &device_id) {
            let weak = Arc::downgrade(self);
            let guard = client.spawn_stream(Arc::new(move || {
                if let Some(me) = weak.upgrade() {
                    me.schedule(Duration::ZERO);
                }
            }));
            *self.relay_stream.lock() = Some((stream_key, guard));
        }
    }

    fn vault_with_keys_and_device(
        &self,
        folder: &str,
        keys: Arc<ardia_state::sync_engine::sync_core::SyncKeys>,
        device_id: Option<&str>,
    ) -> Vault {
        if let Some(url) = relay_url(folder) {
            let client = device_id.and_then(|device| {
                self.relay_for(url, &keys, device)
                    .inspect_err(|problem| log::warn!("[sync] no relay client: {problem}"))
                    .ok()
            });
            return Vault::relay(keys, client);
        }
        if let Some(account) = google_drive_account(folder) {
            Vault::google_drive(keys, self.drive_credentials(account))
        } else {
            Vault::new(Path::new(folder), keys, self.ubiquity.clone())
        }
    }

    fn vault_with_keys(
        &self,
        folder: &str,
        keys: Arc<ardia_state::sync_engine::sync_core::SyncKeys>,
    ) -> Vault {
        let device = self.doc.lock().device_id.clone();
        self.vault_with_keys_and_device(folder, keys, device.as_deref())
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
                self.set_folder(&chosen)?;
            }
            ardia_telemetry::counts::count("sync_drive_connected");
            Ok(chosen)
        })();
        self.drive_sign_in.store(false, Ordering::Release);
        result
    }

    fn unlock(&self, device: &str) -> Unlock {
        let relay = self.uses_relay();
        match self.key_store.load(device) {
            Some(secret) if keys::is_valid_key_secret(&secret, relay) => {
                self.keys.set(Some(&secret));
                if self.open_with_key(device) {
                    Unlock::Opened
                } else {
                    Unlock::Locked
                }
            }
            Some(secret) if relay && keys::is_superseded_relay_secret(&secret) => {
                Unlock::Superseded
            }
            _ => Unlock::Locked,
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

    fn edit_delay(&self) -> Duration {
        if self.uses_relay() {
            Duration::from_millis(RELAY_AFTER_EDIT_MS)
        } else {
            Duration::from_millis(AFTER_EDIT_MS)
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
        let mut schedule = self.schedule.lock();
        schedule.running = false;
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
        snapshot.view.phrase = self.keys.phrase_availability();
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
            .spawn(move || me.drain_setting_edits());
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
            schedule.again = true;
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
        let (chain, relay_problem) = match vault.relay_hello() {
            None => (vault.status(), None),
            Some(Ok(hello)) => {
                self.resequence_after_hello(&hello);
                (ChainStatus::Ok, None)
            }
            Some(Err(relay::RelayError::ChainMissing)) => (ChainStatus::Missing, None),
            Some(Err(problem)) => (ChainStatus::Unavailable, Some(problem.to_string())),
        };
        if chain != ChainStatus::Ok {
            if relay_problem.is_some() && !retiring {
                let _ = self.journal_offline_edits(&device, setup.as_ref());
            }
            self.publish_chain_gone(chain, &folder, consent.as_ref(), was_offline, relay_problem);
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
                self.publish_chain_gone(status, folder, consent, was_offline, None)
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

    fn resequence_after_hello(&self, hello: &relay::HelloReply) {
        let Some(keys) = self.keys.keys() else {
            return;
        };
        let mut inner = self.inner.lock();
        for (scope_name, scope_state) in inner.scopes.iter_mut() {
            let tag = keys.scope_tag(scope_name);
            if let Some(head) = hello.scopes.get(&tag)
                && head.device_highest_seq > scope_state.seq as i64
            {
                ardia_state::sync_engine::resequence_journal_before_pull(
                    scope_state,
                    head.device_highest_seq as u64,
                );
            }
        }
    }

    fn publish_chain_gone(
        &self,
        status: ChainStatus,
        folder: &str,
        consent: Option<&Consent>,
        was_offline: bool,
        relay_problem: Option<String>,
    ) {
        let (state, error, data_missing) = match status {
            ChainStatus::Ok => return,
            ChainStatus::Unavailable => {
                if !was_offline {
                    ardia_telemetry::counts::add_for(consent, "sync_folder_unavailable", 1);
                }
                let error = if let Some(problem) = relay_problem {
                    problem
                } else if relay_url(folder).is_some() {
                    relay::RelayError::Unavailable.to_string()
                } else if let Some(account) = google_drive_account(folder) {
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
                    self.publish_chain_gone(status, folder, consent, false, None)
                }
                _ => self.publish_status(SyncState::Stalled, Some(message.clone()), None),
            }
            return FolderRecreateResult::UploadFailed(message);
        }
        ardia_telemetry::counts::add_for(consent, "sync_folder_recreates", 1);
        FolderRecreateResult::Recreated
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
        let view = CycleView::new(&self.host, self.host.state());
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
        let split_history = vault.is_relay();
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
            let mut list = adapters::profile_adapters_with_history(
                &cx,
                &profile,
                retire,
                force_passwords,
                !split_history,
            );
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
            if split_history
                && !retire
                && !self.quitting.load(Ordering::Acquire)
                && cx.type_synced("history", &profile)
            {
                let h_scope = history_scope(&link.sync_id);
                inner
                    .scopes
                    .entry(h_scope.clone())
                    .or_insert_with(|| links::scope_for_link(&link));
                let h_cx = self.context(&inner, device, Some(&view));
                let mut h_list = adapters::history_adapters(&h_cx, &profile);
                if !h_list.is_empty() {
                    self.sync_one(
                        &mut inner,
                        &h_scope,
                        vault,
                        device,
                        &mut h_list,
                        Some(&view),
                    )?;
                    pending += inner.scopes.get(&h_scope).map_or(0, |s| s.pending);
                }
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
                    inner.scopes.shift_remove(&history_scope(&link.sync_id));
                }
            }
        }
        Ok(pending)
    }

    fn forget(&self, device: &str) {
        self.key_store.delete(device);
        relay::Relay::device_key_gone(self.key_store.as_ref(), device);
        self.drop_relay_clients();
        self.keys.set(None);
        owner_check::revoke();
        self.inner.lock().writer.outside().using(None, None);
    }

    fn journal_offline_edits(
        &self,
        device: &str,
        setup: Option<&store::SetupId>,
    ) -> Result<(), TransportError> {
        struct OfflineTransport;
        impl ardia_state::sync_engine::Transport for OfflineTransport {
            fn max_payload_bytes(&self) -> Option<usize> {
                Some(vault::RELAY_PAYLOAD_BYTES)
            }
            fn write(&self, _scope: &str, _payload: &str) -> Result<String, TransportError> {
                Err(TransportError::Unreadable("offline".to_owned()))
            }
            fn read(
                &self,
                _scope: &str,
                _known: &[String],
            ) -> Result<ardia_state::sync_engine::Listing, TransportError> {
                Err(TransportError::Unreadable("offline".to_owned()))
            }
            fn remove(&self, _scope: &str, _ids: &[String]) -> Result<(), TransportError> {
                Err(TransportError::Unreadable("offline".to_owned()))
            }
        }
        let mut inner = self.inner.lock();
        SyncEngine::same_setup(&mut inner, setup)?;
        let view = CycleView::new(&self.host, self.host.state());
        let cx = self.context(&inner, device, Some(&view));
        let mut app_list = adapters::app_adapters(&cx, false);
        let offline = OfflineTransport;
        let _ = self.sync_one_with(
            &mut inner,
            APP_SCOPE,
            &offline,
            device,
            &mut app_list,
            Some(&view),
        );
        drop(app_list);
        let links_now: Vec<(String, ardia_state::sync::ProfileLink)> = inner
            .doc
            .lock()
            .profiles
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (profile_id, link) in links_now {
            let profile = ProfileId::new(profile_id.as_str());
            let retiring = link.extra.get("retire") == Some(&Value::Bool(true));
            if retiring || !link.enabled || !view.member(&profile) {
                continue;
            }
            let scope = profile_scope(&link.sync_id);
            if !inner.scopes.contains_key(&scope) {
                continue;
            }
            let cx = self.context(&inner, device, Some(&view));
            let mut prepared = None;
            if let Some(state) = inner.scopes.get_mut(&scope) {
                state.track_touched();
                adapters::pinned::prepare_scope(&cx, &profile, state);
                prepared = Some(state.take_touched());
                view.refresh();
            }
            if let Some(touched) = prepared {
                inner.writer.owe(&scope, touched);
            }
            let mut list = adapters::profile_adapters(&cx, &profile, false, false);
            let _ =
                self.sync_one_with(&mut inner, &scope, &offline, device, &mut list, Some(&view));
        }
        Ok(())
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
        let default_relay;
        let folder = if folder.is_empty() && !self.local_folders {
            default_relay =
                ardia_state::sync_api::relay_location(ardia_state::sync_api::DEFAULT_RELAY_URL);
            default_relay.as_str()
        } else {
            folder
        };
        let is_relay = relay_url(folder).is_some();
        if cfg!(windows) && !is_relay {
            return Err(TurnOnError::Folder(SYNC_FOLDERS_UNSUPPORTED.to_owned()));
        }
        let device = ardia_state::sync_engine::sync_core::new_file_id()
            .map_err(|_| TurnOnError::Unavailable)?;
        let entropy = ardia_state::sync_engine::sync_core::phrase::generate_entropy()
            .map_err(|_| TurnOnError::Unavailable)?;
        let secret = keys::phrase_secret(&entropy, is_relay).encode();
        if !self.key_store.save(&secret, &device) {
            return Err(TurnOnError::Keychain(SECRET_STORE.to_owned()));
        }
        self.keys.set(Some(&secret));
        let created = if let Some(url) = relay_url(folder) {
            self.keys
                .keys()
                .ok_or_else(|| "locked".to_owned())
                .and_then(|keys| {
                    self.relay_for(url, &keys, &device)
                        .and_then(|client| client.bootstrap(&entropy[..]))
                        .map_err(|e| e.to_string())
                })
        } else {
            let ready = if google_drive_account(folder).is_some() {
                Ok(())
            } else {
                std::fs::create_dir_all(folder).map_err(|e| e.to_string())
            };
            ready.and_then(|_| {
                self.vault(folder)
                    .ok_or_else(|| "locked".to_owned())?
                    .create_chain()
                    .map_err(|e| e.to_string())
            })
        };
        if let Err(problem) = created {
            self.forget(&device);
            return Err(TurnOnError::Folder(problem));
        }
        if let Err(problem) = self.begin(folder, &device, false) {
            let removed = match (relay_url(folder), self.keys.keys()) {
                (Some(url), Some(keys)) => self
                    .relay_for(url, &keys, &device)
                    .and_then(|client| client.leave())
                    .map_err(|e| e.to_string()),
                (None, Some(keys)) => self
                    .vault_with_keys_and_device(folder, keys, Some(&device))
                    .delete_chain()
                    .map_err(|e| e.to_string()),
                (_, None) => Ok(()),
            };
            if let Err(left) = removed {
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
        let superseded = rejoin
            && relay_url(&folder).is_some()
            && self
                .key_store
                .load(&device)
                .is_some_and(|stored| keys::is_superseded_relay_secret(&stored));
        if superseded {
            return Err(PhraseProblem::NoData);
        }
        let entropy = phrase_entropy(text)?;
        let secret = keys::phrase_secret(&entropy, relay_url(&folder).is_some());
        let keys = Arc::new(secret.sync_keys());
        let secret = secret.encode();
        let mut enrolled = None;
        if let Some(url) = relay_url(&folder) {
            let client = self
                .relay_for(url, &keys, &device)
                .map_err(|_| PhraseProblem::Keychain)?;
            if let Err(problem) = client.recover_with_entropy(&entropy[..]) {
                if !rejoin {
                    self.discard_relay_device(&device);
                }
                return Err(match problem {
                    relay::RelayError::ChainMissing => PhraseProblem::NoData,
                    relay::RelayError::Unauthorized => PhraseProblem::Mismatch,
                    _ => PhraseProblem::Unavailable,
                });
            }
            enrolled = (!rejoin).then_some(client);
        } else {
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
        }
        let leave_relay = || {
            if let Some(client) = &enrolled {
                if let Err(left) = client.leave() {
                    log::warn!("[sync] the relay still lists this device: {left}");
                }
                self.discard_relay_device(&device);
            }
        };
        if !self.key_store.save(&secret, &device) {
            leave_relay();
            return Err(PhraseProblem::Keychain);
        }
        self.keys.set(Some(&secret));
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
            leave_relay();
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
            schedule.again = false;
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
            let target = delete_data
                .then(|| folder.clone().or(shown))
                .flatten()
                .filter(|location| relay_url(location).is_none());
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
            self.drop_relay_clients();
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
        self.drop_relay_clients();
        {
            let mut schedule = self.schedule.lock();
            schedule.due = None;
            schedule.again = false;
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

    pub fn set_folder(&self, path: &str) -> Result<(), String> {
        let mut previous = None;
        let mut enabled = false;
        let saved = self.edit_doc_saved(|doc, _| {
            enabled = doc.enabled;
            if enabled || doc.folder.as_deref() == Some(path) {
                return false;
            }
            previous = doc.folder.replace(path.to_owned());
            true
        });
        if enabled {
            return Err("Stop syncing before choosing another sync location.".to_owned());
        }
        match saved {
            None => Ok(()),
            Some(true) => {
                if let Some(account) = previous.as_deref().and_then(google_drive_account) {
                    self.drive_credentials(account).forget();
                }
                Ok(())
            }
            Some(false) => {
                self.edit_doc(|doc, _| {
                    if doc.enabled || doc.folder.as_deref() != Some(path) {
                        return false;
                    }
                    doc.folder = previous.take();
                    true
                });
                Err("The sync location couldn’t be saved. Try again.".to_owned())
            }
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
        let (folder, my_device) = {
            let doc = self.doc.lock();
            (doc.folder.clone(), doc.device_id.clone())
        };
        if let (Some(url), Some(my_dev), Some(keys)) = (
            folder.as_deref().and_then(relay_url),
            my_device.as_deref(),
            self.keys.keys(),
        ) {
            let revoked = self
                .relay_for(url, &keys, my_dev)
                .and_then(|client| client.revoke_device(id));
            if let Err(problem) = revoked
                && !matches!(problem, relay::RelayError::NotFound)
            {
                log::warn!("[sync] the relay still lists that device: {problem}");
                return false;
            }
        }
        self.edit_doc(|doc, scopes| links::mark_device_removed(doc, scopes, id))
    }

    pub fn recovery_words(&self) -> Option<Vec<String>> {
        self.keys.words()
    }

    pub fn note_store_edit(&self) {
        if !self.enabled() {
            return;
        }
        let applied_by_cycle = self.schedule.lock().running && pin_choices::writing_from_sync();
        if !applied_by_cycle {
            self.schedule(self.edit_delay());
        }
    }
}

fn merge_back(doc: &mut SyncDoc, mut meta: SyncDoc) {
    if let Some(closes) = doc.extra.get("tabCloses").cloned() {
        meta.extra.insert("tabCloses".into(), closes);
    }
    *doc = meta;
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
