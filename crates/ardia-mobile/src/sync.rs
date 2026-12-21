use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_mobile_sync::companion::send_state::SendState;
use ardia_mobile_sync::engine::{CachedSnapshot, FolderCheck};
use ardia_mobile_sync::{
    ChainStatus, CycleOutcome, EngineOptions, HistoryRemoval, LocalBrowsing, ReceivedTab,
    SyncEngine, SyncError,
};
use parking_lot::Mutex;
use zeroize::Zeroizing;

use ardia_mobile_store::now_ms;

mod bridge;
mod records;

pub(crate) use bridge::{FolderBridge, StoreBridge};
pub use bridge::{
    LocalStore, LocalStoreError, SyncFolder, SyncFolderError, sync_folder_at, sync_store_at,
};
pub use records::{
    CachedSyncView, SyncAttention, SyncCycle, SyncSearch, SyncSnapshot, SyncStart, SyncStarted,
    SyncView,
};

use crate::core::Inner;
use crate::error::{CoreError, CoreResult, InvalidReason, SyncCode};
use crate::events::CoreEvent;
use crate::worker::Lane;

const LONGEST_SYNC_TEXT: usize = 8 * 1024;
const LONGEST_ASIDE_REASON: usize = 32;
const LONGEST_DEADLINE_MS: u32 = 10 * 60 * 1000;
const FOREGROUND_DEADLINE_MS: u32 = 2 * 60 * 1000;
const MOST_GHOSTS: usize = 64;
const ENTROPY_BYTES: usize = 32;
const MATERIAL_BYTES: usize = ardia_mobile_sync::keys::MATERIAL_BYTES;

pub(crate) fn checked_text(text: &str, field: &str) -> CoreResult<()> {
    if text.len() > LONGEST_SYNC_TEXT {
        return Err(CoreError::TooLarge {
            field: field.to_owned(),
            limit: LONGEST_SYNC_TEXT as u64,
        });
    }
    if text.chars().any(char::is_control) {
        return Err(CoreError::invalid(field, InvalidReason::ControlCharacters));
    }
    Ok(())
}

fn cycle_deadline(deadline_ms: Option<u32>) -> Instant {
    let ms = deadline_ms.map_or(FOREGROUND_DEADLINE_MS, |ms| ms.min(LONGEST_DEADLINE_MS));
    Instant::now() + Duration::from_millis(u64::from(ms))
}

fn checked_entropy(entropy: &[u8]) -> CoreResult<()> {
    if entropy.len() == ENTROPY_BYTES {
        Ok(())
    } else {
        Err(CoreError::Sync {
            code: SyncCode::BadKeys,
        })
    }
}

fn checked_secret(secret: &[u8]) -> CoreResult<()> {
    if secret.len() == ENTROPY_BYTES || secret.len() == MATERIAL_BYTES {
        Ok(())
    } else {
        Err(CoreError::Sync {
            code: SyncCode::BadKeys,
        })
    }
}

fn checked_reason(reason: &str) -> CoreResult<()> {
    let clean = !reason.is_empty()
        && reason.len() <= LONGEST_ASIDE_REASON
        && reason
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if clean {
        Ok(())
    } else {
        Err(CoreError::invalid("reason", InvalidReason::NotAllowed))
    }
}

#[derive(uniffi::Object)]
pub struct SyncSession {
    inner: Arc<Inner>,
    lane: Lane,
    engine: Arc<Mutex<SyncEngine>>,
    cancel: ardia_mobile_sync::CancelToken,
    device_id: String,
}

impl SyncSession {
    pub(crate) async fn start(
        inner: Arc<Inner>,
        start: SyncStart,
        folder: Arc<dyn SyncFolder>,
        store: Arc<dyn LocalStore>,
    ) -> CoreResult<SyncStarted> {
        let SyncStart {
            device_id,
            secret,
            folder_identity,
            chain_seen,
        } = start;
        let secret = Zeroizing::new(secret);
        checked_secret(&secret)?;
        checked_text(&device_id, "device id")?;
        checked_text(&folder_identity, "folder identity")?;
        let options = EngineOptions {
            chain_seen,
            ..EngineOptions::default()
        };
        let opening_device = device_id.clone();
        let (engine, cached) = inner
            .worker
            .run(move || {
                let engine = SyncEngine::new(
                    &opening_device,
                    &secret,
                    Arc::new(FolderBridge(folder)),
                    &folder_identity,
                    Arc::new(StoreBridge(store)),
                    options,
                )?;
                let cached = engine.cached_snapshot();
                Ok((engine, cached))
            })
            .await?;
        let cancel = engine.cancel_token();
        let engine = Arc::new(Mutex::new(engine));
        inner.desk.attach(&engine);
        if let CachedSnapshot::Read(snapshot) = &cached {
            inner.spaces.learn(&snapshot.view, &inner.hub);
        }
        let lane = Lane::new("ardia-sync")?;
        let session = Arc::new(Self {
            inner,
            lane,
            engine,
            cancel,
            device_id,
        });
        Ok(SyncStarted {
            session,
            cached: cached.into(),
        })
    }

    async fn with_engine<T, F>(&self, work: F) -> CoreResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut SyncEngine) -> CoreResult<T> + Send + 'static,
    {
        let engine = Arc::clone(&self.engine);
        self.lane.run(move || work(&mut engine.lock())).await
    }

    fn announce(&self, outcome: &CycleOutcome) {
        let hub = &self.inner.hub;
        hub.send(CoreEvent::SyncStatusChanged {
            status: outcome.status,
            chain_seen: outcome.chain_seen,
            pending: outcome.pending,
        });
        if let Some(snapshot) = &outcome.snapshot {
            hub.send(CoreEvent::SyncViewChanged);
            self.inner.spaces.learn(&snapshot.view, hub);
        }
        if outcome.status == ChainStatus::Missing && outcome.chain_seen {
            hub.send(CoreEvent::SyncNeedsAttention {
                reason: SyncAttention::ChainMissing,
            });
        }
    }
}

#[uniffi::export]
impl SyncSession {
    #[must_use]
    pub fn device_id(&self) -> String {
        self.device_id.clone()
    }

    #[must_use]
    pub fn chain_seen(&self) -> bool {
        self.engine
            .try_lock()
            .is_some_and(|engine| engine.chain_seen())
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    pub async fn cycle(
        &self,
        local: LocalBrowsing,
        retiring: bool,
        deadline_ms: Option<u32>,
    ) -> CoreResult<SyncCycle> {
        let ticket = self.cancel.ticket();
        checked_text(&local.device_name, "device name")?;
        let deadline = cycle_deadline(deadline_ms);
        let desk = self.inner.desk.clone();
        let outcome = self
            .with_engine(move |engine| {
                desk.drain_quietly(engine, now_ms());
                let outcome = engine.cycle_since(ticket, &local, retiring, Some(deadline));
                desk.drain_quietly(engine, now_ms());
                Ok(outcome)
            })
            .await?;
        match outcome {
            Ok(outcome) => {
                self.announce(&outcome);
                Ok(outcome.into())
            }
            Err(error) => {
                if error == SyncError::StateUnreadable {
                    self.inner.hub.send(CoreEvent::SyncNeedsAttention {
                        reason: SyncAttention::StateUnreadable,
                    });
                }
                Err(error.into())
            }
        }
    }

    pub async fn cached_snapshot(&self) -> CoreResult<CachedSyncView> {
        self.with_engine(|engine| Ok(engine.cached_snapshot().into()))
            .await
    }

    pub async fn send(
        &self,
        url: String,
        title: String,
        to_device: String,
        profile_sync_id: String,
        key: String,
    ) -> CoreResult<()> {
        for (text, field) in [
            (&url, "url"),
            (&title, "title"),
            (&to_device, "device"),
            (&profile_sync_id, "profile"),
            (&key, "key"),
        ] {
            checked_text(text, field)?;
        }
        self.with_engine(move |engine| {
            Ok(engine.send(&url, &title, &to_device, &profile_sync_id, &key, None)?)
        })
        .await
    }

    pub async fn send_state(
        &self,
        key: String,
        profile_sync_id: Option<String>,
    ) -> CoreResult<SendState> {
        checked_text(&key, "key")?;
        if let Some(profile) = &profile_sync_id {
            checked_text(profile, "profile")?;
        }
        self.with_engine(move |engine| Ok(engine.send_state(&key, profile_sync_id.as_deref())?))
            .await
    }

    pub async fn acknowledge(&self, tabs: Vec<ReceivedTab>) -> CoreResult<()> {
        self.with_engine(move |engine| Ok(engine.acknowledge(&tabs)?))
            .await
    }

    pub async fn acknowledge_removals(&self, removals: Vec<HistoryRemoval>) -> CoreResult<()> {
        self.with_engine(move |engine| Ok(engine.acknowledge_removals(&removals)?))
            .await
    }

    pub async fn add_bookmark(
        &self,
        url: String,
        title: String,
        profile_sync_id: String,
    ) -> CoreResult<bool> {
        checked_text(&url, "url")?;
        checked_text(&title, "title")?;
        checked_text(&profile_sync_id, "profile")?;
        self.with_engine(move |engine| Ok(engine.add_bookmark(&url, &title, &profile_sync_id)?))
            .await
    }

    pub async fn remove_bookmark(&self, key: String, profile_sync_id: String) -> CoreResult<()> {
        checked_text(&key, "key")?;
        checked_text(&profile_sync_id, "profile")?;
        self.with_engine(move |engine| Ok(engine.remove_bookmark(&key, &profile_sync_id)?))
            .await
    }

    pub async fn save_login(
        &self,
        owner: String,
        origin: String,
        username: String,
        sealed: String,
        profile_sync_id: String,
    ) -> CoreResult<()> {
        for (text, field) in [
            (&owner, "owner"),
            (&origin, "origin"),
            (&username, "username"),
            (&sealed, "sealed"),
            (&profile_sync_id, "profile"),
        ] {
            checked_text(text, field)?;
        }
        self.with_engine(move |engine| {
            Ok(engine.save_login(&owner, &origin, &username, &sealed, &profile_sync_id)?)
        })
        .await
    }

    pub async fn seal_password(
        &self,
        password: String,
        origin: String,
        username: String,
        entropy: Vec<u8>,
    ) -> CoreResult<String> {
        let password = Zeroizing::new(password);
        let entropy = Zeroizing::new(entropy);
        checked_text(&password, "password")?;
        checked_text(&origin, "origin")?;
        checked_text(&username, "username")?;
        checked_entropy(&entropy)?;
        self.with_engine(move |engine| {
            Ok(engine.seal_password(&password, &origin, &username, &entropy)?)
        })
        .await
    }

    pub async fn open_password(
        &self,
        sealed: String,
        origin: String,
        username: String,
        entropy: Vec<u8>,
    ) -> CoreResult<String> {
        let entropy = Zeroizing::new(entropy);
        checked_text(&sealed, "sealed")?;
        checked_entropy(&entropy)?;
        self.with_engine(move |engine| {
            let opened = engine.open_password(&sealed, &origin, &username, &entropy)?;
            Ok(opened.as_str().to_owned())
        })
        .await
    }

    pub async fn change_folder(
        &self,
        folder: Arc<dyn SyncFolder>,
        folder_identity: String,
    ) -> CoreResult<()> {
        checked_text(&folder_identity, "folder identity")?;
        self.with_engine(move |engine| {
            Ok(engine.change_folder(Arc::new(FolderBridge(folder)), &folder_identity)?)
        })
        .await
    }

    pub async fn forget_view(&self) -> CoreResult<()> {
        self.with_engine(|engine| {
            engine.forget_view();
            Ok(())
        })
        .await
    }

    pub async fn stop(&self, local: LocalBrowsing) -> CoreResult<bool> {
        self.cancel.cancel();
        let deadline = cycle_deadline(None);
        self.with_engine(move |engine| Ok(engine.stop(&local, Some(deadline))?))
            .await
    }

    pub async fn forget(&self) -> CoreResult<()> {
        self.cancel.cancel();
        self.with_engine(|engine| {
            engine.forget();
            Ok(())
        })
        .await
    }

    pub async fn set_aside(&self, reason: String) -> CoreResult<()> {
        checked_reason(&reason)?;
        self.cancel.cancel();
        self.with_engine(move |engine| {
            engine.set_aside(&reason);
            Ok(())
        })
        .await
    }

    pub async fn retire(&self) -> CoreResult<()> {
        self.cancel.cancel();
        self.with_engine(|engine| {
            engine.retire();
            Ok(())
        })
        .await
    }
}

#[uniffi::export]
pub fn sync_generate_entropy() -> CoreResult<Vec<u8>> {
    let entropy = ardia_mobile_sync::keys::generate_entropy()?;
    Ok(entropy.to_vec())
}

#[uniffi::export]
pub fn sync_phrase_of(entropy: Vec<u8>) -> CoreResult<String> {
    let entropy = Zeroizing::new(entropy);
    checked_entropy(&entropy)?;
    let phrase = ardia_mobile_sync::keys::phrase_of(&entropy)?;
    Ok(phrase.as_str().to_owned())
}

#[uniffi::export]
pub fn sync_entropy_of(phrase: String) -> CoreResult<Vec<u8>> {
    let phrase = Zeroizing::new(phrase);
    if phrase.len() > crate::MOST_PHRASE_INPUT {
        return Err(CoreError::TooLarge {
            field: "phrase".to_owned(),
            limit: crate::MOST_PHRASE_INPUT as u64,
        });
    }
    let entropy = ardia_mobile_sync::keys::entropy_of(&phrase).map_err(SyncError::from)?;
    Ok(entropy.to_vec())
}

#[uniffi::export]
pub fn sync_new_device_id() -> CoreResult<String> {
    Ok(ardia_mobile_sync::keys::new_device_id()?)
}

#[uniffi::export]
pub fn sync_material_of(entropy: Vec<u8>) -> CoreResult<Vec<u8>> {
    let entropy = Zeroizing::new(entropy);
    checked_entropy(&entropy)?;
    let keys = ardia_mobile_sync::SyncKeys::from_entropy(&entropy)?;
    Ok(keys.material().to_vec())
}

#[uniffi::export]
pub fn sync_check_folder(secret: Vec<u8>, folder: Arc<dyn SyncFolder>) -> FolderCheck {
    let secret = Zeroizing::new(secret);
    SyncEngine::check(&secret, &FolderBridge(folder))
}

#[uniffi::export]
pub fn sync_prepare_fresh(
    store: Arc<dyn LocalStore>,
    device_id: String,
    ghosts: Vec<String>,
) -> CoreResult<()> {
    checked_text(&device_id, "device id")?;
    if ghosts.len() > MOST_GHOSTS {
        return Err(CoreError::TooLarge {
            field: "ghosts".to_owned(),
            limit: MOST_GHOSTS as u64,
        });
    }
    for ghost in &ghosts {
        checked_text(ghost, "ghost")?;
    }
    Ok(SyncEngine::prepare_fresh(
        &StoreBridge(store),
        &device_id,
        &ghosts,
    )?)
}
