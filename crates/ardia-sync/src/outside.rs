use std::path::{Path, PathBuf};
use std::sync::Arc;

use ardia_state::ProfileId;
use ardia_state::actions::Action;
use ardia_state::sync_engine::sync_core::SyncKeys;
use parking_lot::Mutex;

use super::host::SyncHost;
use super::keys::{KeyState, KeyStore, decode_sync_keys};
use super::store::{Effect, EffectOutcome, Outside};
use super::vault::{Ubiquity, Vault, is_dir};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Active {
    device: Option<String>,
    folder: Option<PathBuf>,
}

pub struct EngineOutside {
    host: SyncHost,
    key_store: Arc<dyn KeyStore>,
    keys: Arc<KeyState>,
    ubiquity: Arc<dyn Ubiquity>,
    data_dir: PathBuf,
    active: Mutex<Active>,
}

fn same_folder(a: &Path, b: &Path) -> bool {
    let canonical = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    a == b || canonical(a) == canonical(b)
}

impl EngineOutside {
    pub fn new(
        host: SyncHost,
        key_store: Arc<dyn KeyStore>,
        keys: Arc<KeyState>,
        ubiquity: Arc<dyn Ubiquity>,
        data_dir: &Path,
    ) -> EngineOutside {
        EngineOutside {
            host,
            key_store,
            keys,
            ubiquity,
            data_dir: data_dir.to_path_buf(),
            active: Mutex::new(Active::default()),
        }
    }

    pub fn using(&self, device: Option<&str>, folder: Option<&str>) {
        *self.active.lock() = Active {
            device: device.map(str::to_owned),
            folder: folder.map(PathBuf::from),
        };
    }

    pub fn key_for(&self, device: &str, folder: Option<&str>) -> Option<Arc<SyncKeys>> {
        let relay = folder.and_then(ardia_state::sync_api::relay_url).is_some();
        let secret = self.key_store.load(device)?;
        decode_sync_keys(&secret, relay)
    }

    fn forget_key(&self, device: &str) -> EffectOutcome {
        self.key_store.delete(device);
        if self.active.lock().device.as_deref() == Some(device) {
            self.keys.set(None);
            super::owner_check::revoke();
            self.active.lock().device = None;
        }
        let relay_key_gone = super::relay::Relay::device_key_gone(self.key_store.as_ref(), device);
        if self.key_store.load(device).is_some() || !relay_key_gone {
            log::warn!("[sync] the old sync key couldn't be removed yet");
            return EffectOutcome::Later;
        }
        EffectOutcome::Done
    }

    fn in_use(&self, folder: &Path, chain: &Path) -> Option<bool> {
        let active = self.active.lock().folder.clone();
        let Some(active) = active.filter(|active| same_folder(active, folder)) else {
            return Some(false);
        };
        let keys = self.keys.keys()?;
        let mine = Vault::new(&active, keys, self.ubiquity.clone()).chain_path();
        Some(same_folder(&mine, chain))
    }

    fn delete_chain(&self, folder: &str, device: &str) -> EffectOutcome {
        if ardia_state::sync_api::relay_url(folder).is_some() {
            log::warn!("[sync] the sync relay keeps its data, so nothing is deleted there");
            return EffectOutcome::Done;
        }
        let Some(keys) = self.key_for(device, Some(folder)) else {
            log::warn!("[sync] the sync data can't be deleted without its key, so it stays");
            return EffectOutcome::Done;
        };
        if let Some(account) = ardia_state::sync_api::google_drive_account(folder) {
            let is_current = self.active.lock().folder.as_deref() == Some(Path::new(folder));
            if is_current {
                let Some(active) = self.keys.keys() else {
                    return EffectOutcome::Later;
                };
                if active.chain_tag() == keys.chain_tag() {
                    return EffectOutcome::Done;
                }
            }
            let session = super::drive::Credentials::for_directory(&self.data_dir, account);
            return match Vault::google_drive(keys, session).delete_chain() {
                Ok(()) => EffectOutcome::Done,
                Err(problem) => {
                    log::warn!("[sync] deleting Google Drive sync data is pending: {problem}");
                    EffectOutcome::Later
                }
            };
        }
        let vault = Vault::new(Path::new(folder), keys, self.ubiquity.clone());
        let Some(in_use) = self.in_use(Path::new(folder), &vault.chain_path()) else {
            return EffectOutcome::Later;
        };
        if in_use {
            log::warn!("[sync] sync was set up again on this data, so it stays");
            ardia_telemetry::counts::count("sync_chain_deletes_skipped_for_rejoin");
            return EffectOutcome::Done;
        }
        if !is_dir(Path::new(folder)) {
            return EffectOutcome::Later;
        }
        match vault.delete_chain() {
            Ok(()) => EffectOutcome::Done,
            Err(problem) => {
                log::warn!("[sync] deleting sync data failed: {problem}");
                EffectOutcome::Later
            }
        }
    }

    fn create_profile(&self, profile: &str, details: &serde_json::Value) -> EffectOutcome {
        let state = self.host.state();
        let id = ProfileId::new(profile);
        if state.sync_retired().iter().any(|p| p == profile) {
            return EffectOutcome::Done;
        }
        if self.host.quitting() || self.host.app_shutting_down() {
            return EffectOutcome::Later;
        }
        if state.profiles.contains_key(&id) {
            super::links::finish_linked_profile(&self.host, &id, details);
            return EffectOutcome::Done;
        }
        if !super::links::reusable_id(&state, profile) {
            log::warn!("[sync] a profile from sync can't take its saved id, so it waits here");
            ardia_telemetry::counts::count("sync_profile_adds_moved");
            return EffectOutcome::Done;
        }
        if super::links::create_linked_profile(&self.host, &id, details) {
            EffectOutcome::Done
        } else {
            EffectOutcome::Later
        }
    }
}

impl Outside for EngineOutside {
    fn quitting(&self) -> bool {
        self.host.quitting()
    }

    fn run(&self, effect: &Effect, _at_launch: bool) -> EffectOutcome {
        match effect {
            Effect::StoreMark { mark } => {
                if !self.host.quitting() {
                    self.host
                        .post_action(Action::SetSyncMark { mark: mark.clone() });
                }
                EffectOutcome::Done
            }
            Effect::ForgetRetired { profiles } => {
                self.host.post_action(Action::ForgetSyncRetired {
                    profiles: profiles.clone(),
                });
                EffectOutcome::Done
            }
            Effect::CreateProfile {
                profile, details, ..
            } => self.create_profile(profile, details),
            Effect::DeleteChain { folder, device } => self.delete_chain(folder, device),
            Effect::ForgetDrive { account } => {
                let in_use = self
                    .active
                    .lock()
                    .folder
                    .as_deref()
                    .and_then(Path::to_str)
                    .and_then(ardia_state::sync_api::google_drive_account)
                    == Some(account.as_str());
                if in_use
                    || super::drive::Credentials::for_directory(&self.data_dir, account).forget()
                {
                    EffectOutcome::Done
                } else {
                    EffectOutcome::Later
                }
            }
            Effect::ForgetKey { device } => self.forget_key(device),
        }
    }
}
