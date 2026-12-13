use std::path::{Path, PathBuf};

use ardia_state::persistence::documents;
use ardia_state::{DataDir, ProfileId};
use ardia_ui::host_data::{
    HostTopics, SharedFolderStatus, SyncDevice, SyncFolderState, SyncStatus, SyncedProfile,
};

use crate::coordinator::AppCoordinator;

pub fn folder_state(folder: Option<&str>) -> SyncFolderState {
    let Some(folder) = folder.filter(|folder| !folder.trim().is_empty()) else {
        return SyncFolderState::Unset;
    };
    if ardia_ui::sync_api::google_drive_account(folder).is_some()
        || ardia_ui::sync_api::relay_url(folder).is_some()
    {
        return SyncFolderState::Reachable;
    }
    match std::fs::metadata(folder) {
        Ok(found) if found.is_dir() => SyncFolderState::Reachable,
        Ok(_) => SyncFolderState::Unreadable("not a folder".to_owned()),
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => SyncFolderState::Missing,
        Err(problem) => SyncFolderState::Unreadable(problem.kind().to_string()),
    }
}

type ProbedFolder = (Option<String>, SyncFolderState, bool);

#[derive(Default)]
enum ProbeTarget {
    #[default]
    Unset,
    Folder(Option<String>),
}

impl ProbeTarget {
    fn differs_from(&self, target: &Option<String>) -> bool {
        matches!(self, Self::Folder(wanted) if wanted != target)
    }

    fn folder_or(&self, fallback: Option<String>) -> Option<String> {
        match self {
            Self::Folder(wanted) => wanted.clone(),
            Self::Unset => fallback,
        }
    }
}

#[derive(Default)]
pub struct FolderProbe {
    known: Option<ProbedFolder>,
    wanted: ProbeTarget,
    stale: bool,
    probing: bool,
}

impl FolderProbe {
    pub fn mark_stale(&mut self) {
        self.stale = true;
    }

    pub fn settled(&self, folder: Option<&str>) -> bool {
        !self.probing
            && !self.stale
            && self
                .known
                .as_ref()
                .is_some_and(|(probed, _, _)| probed.as_deref() == folder)
    }
}

pub fn folder_probe_settled(coordinator: &AppCoordinator, folder: Option<&str>) -> bool {
    coordinator.bridge.lock().sync_folder_probe.settled(folder)
}

fn probe_folder(folder: Option<&str>) -> (SyncFolderState, bool) {
    let exists = folder.is_some_and(|folder| Path::new(folder).is_dir());
    (folder_state(folder), exists)
}

fn spawn_folder_probe_with<F>(coordinator: &AppCoordinator, target: Option<String>, probe_fn: F)
where
    F: Fn(Option<&str>) -> (SyncFolderState, bool) + Clone + Send + 'static,
{
    let me = coordinator.weak();
    let carried = crate::counted::carried();
    let next_fn = probe_fn.clone();
    let spawned = std::thread::Builder::new()
        .name("ardia-sync-folder".into())
        .spawn(move || {
            let _counting = carried.enter();
            let (state, exists) = probe_fn(target.as_deref());
            let Some(coordinator) = me.upgrade() else {
                return;
            };
            let (changed, next_target) = {
                let mut bridge = coordinator.bridge.lock();
                let probe = &mut bridge.sync_folder_probe;
                let next = (target.clone(), state, exists);
                let changed = probe.known.as_ref() != Some(&next);
                probe.known = Some(next);
                let retry = probe.stale || probe.wanted.differs_from(&target);
                if retry {
                    probe.stale = false;
                    let next_target = probe.wanted.folder_or(target);
                    (changed, Some(next_target))
                } else {
                    probe.probing = false;
                    (changed, None)
                }
            };
            if changed {
                coordinator.signal.emit(HostTopics::SYNC);
            }
            if let Some(again) = next_target {
                spawn_folder_probe_with(&coordinator, again, next_fn);
            }
        });
    if spawned.is_err() {
        let mut bridge = coordinator.bridge.lock();
        bridge.sync_folder_probe.probing = false;
        bridge.sync_folder_probe.stale = true;
    }
}

fn probed_folder_with<F>(
    coordinator: &AppCoordinator,
    folder: Option<&str>,
    fallback: (SyncFolderState, bool),
    probe_fn: F,
) -> (SyncFolderState, bool)
where
    F: Fn(Option<&str>) -> (SyncFolderState, bool) + Clone + Send + 'static,
{
    let (result, spawn_target) = {
        let mut bridge = coordinator.bridge.lock();
        let probe = &mut bridge.sync_folder_probe;
        probe.wanted = ProbeTarget::Folder(folder.map(str::to_owned));
        let known = probe
            .known
            .as_ref()
            .filter(|(probed, _, _)| probed.as_deref() == folder)
            .map(|(_, state, exists)| (state.clone(), *exists));
        let spawn_target = if (known.is_none() || probe.stale) && !probe.probing {
            probe.probing = true;
            probe.stale = false;
            Some(folder.map(str::to_owned))
        } else {
            None
        };
        (known.unwrap_or(fallback), spawn_target)
    };
    if let Some(target) = spawn_target {
        spawn_folder_probe_with(coordinator, target, probe_fn);
    }
    result
}

pub fn probed_folder(
    coordinator: &AppCoordinator,
    folder: Option<&str>,
    fallback: (SyncFolderState, bool),
) -> (SyncFolderState, bool) {
    probed_folder_with(coordinator, folder, fallback, probe_folder)
}

pub fn read_status(data_dir: &Path) -> SyncStatus {
    let dir = DataDir::new(data_dir);
    let (doc, paused) = crate::sync_engine::commits::head_or_legacy_doc(data_dir);
    let folder_state = if doc.enabled {
        folder_state(doc.folder.as_deref())
    } else {
        SyncFolderState::Unset
    };
    let shared_folders: Vec<SharedFolderStatus> = documents::load_shared_folders(&dir)
        .into_iter()
        .map(|folder| SharedFolderStatus {
            reachable: Path::new(&folder.path).is_dir(),
            profile_id: ProfileId::new(folder.profile_id),
            group_key: folder.group_key,
            path: folder.path,
            added_at: folder.added_at,
            ..SharedFolderStatus::default()
        })
        .collect();
    let mut errors: Vec<String> = paused.into_iter().collect();
    match &folder_state {
        SyncFolderState::Missing => errors
            .push("The sync folder is missing. Reconnect the drive or choose it again.".to_owned()),
        SyncFolderState::Unreadable(problem) => {
            errors.push(format!("Ardia can't read the sync folder ({problem})."))
        }
        SyncFolderState::Unset if doc.enabled => {
            errors.push("Sync is on but has no folder.".to_owned())
        }
        _ => {}
    }
    let missing = shared_folders
        .iter()
        .filter(|folder| !folder.reachable)
        .count();
    match missing {
        0 => {}
        1 => errors.push("A shared folder is missing.".to_owned()),
        count => errors.push(format!("{count} shared folders are missing.")),
    }
    let devices = doc
        .device_id
        .iter()
        .filter(|_| doc.enabled)
        .map(|id| SyncDevice {
            id: id.clone(),
            name: "This device".to_owned(),
            current: true,
            last_seen: doc.last_synced_at,
            ..SyncDevice::default()
        })
        .collect();
    let folder_exists = doc
        .folder
        .as_deref()
        .is_some_and(|folder| Path::new(folder).is_dir());
    SyncStatus {
        folder_exists,
        loaded: true,
        enabled: doc.enabled,
        joining: doc.joining,
        folder: doc.folder.clone(),
        folder_state,
        device_id: doc.device_id.clone(),
        last_synced_at: doc.last_synced_at,
        setup_at: doc.setup_at,
        data_types: doc
            .types
            .iter()
            .map(|(name, on)| (name.clone(), *on))
            .collect(),
        profiles: doc
            .profiles
            .iter()
            .map(|(profile, link)| SyncedProfile {
                profile_id: ProfileId::new(profile.as_str()),
                enabled: link.enabled,
            })
            .collect(),
        shared_folders,
        devices,
        errors,
        ..SyncStatus::default()
    }
}

impl AppCoordinator {
    pub(crate) fn refresh_sync(&self) {
        let Some(data_dir) = self.config.data_dir.clone() else {
            self.set_sync_status(SyncStatus {
                loaded: true,
                ..SyncStatus::default()
            });
            return;
        };
        {
            let mut bridge = self.bridge.lock();
            match &mut bridge.sync_refresh {
                crate::coordinator::SyncRefreshState::Running { queued } => {
                    *queued = true;
                    return;
                }
                crate::coordinator::SyncRefreshState::Idle => {
                    bridge.sync_refresh =
                        crate::coordinator::SyncRefreshState::Running { queued: false };
                }
            }
        }
        let me = self.weak();
        let carried = crate::counted::carried();
        let spawned = std::thread::Builder::new()
            .name("ardia-sync-status".into())
            .spawn(move || {
                let _counting = carried.enter();
                let status = read_status(&data_dir);
                if let Some(coordinator) = me.upgrade() {
                    coordinator.post(move |coordinator| {
                        let again = {
                            let mut bridge = coordinator.bridge.lock();
                            matches!(
                                std::mem::take(&mut bridge.sync_refresh),
                                crate::coordinator::SyncRefreshState::Running { queued: true }
                            )
                        };
                        coordinator.set_sync_status(status);
                        if again {
                            coordinator.refresh_sync();
                        }
                    });
                }
            });
        if let Err(problem) = spawned {
            self.bridge.lock().sync_refresh = crate::coordinator::SyncRefreshState::Idle;
            log::warn!("the sync status couldn't be read: {problem}");
        }
    }

    pub(crate) fn write_sync_type(&self, data_type: &str, on: bool) {
        self.write_sync_type_then(data_type, on, None);
    }

    pub(crate) fn write_sync_type_then(
        &self,
        data_type: &str,
        on: bool,
        ack: Option<crate::sync_engine::ui_bridge::ChoiceAck>,
    ) {
        if !ardia_state::sync::DATA_TYPES.contains(&data_type) {
            if let Some(ack) = ack {
                ack.answer(false);
            }
            return;
        }
        crate::sync_engine::ui_bridge::choose_then(
            self,
            crate::sync_engine::ui_bridge::SyncChoice::Type(data_type.to_owned(), on),
            ack,
        );
    }

    pub(crate) fn write_open_tabs_synced(&self, on: bool) {
        let engine = crate::sync_engine::ui_bridge::running(self);
        let synced: Vec<ProfileId> = match &engine {
            Some(engine) => engine
                .published()
                .profiles
                .into_iter()
                .filter(|(_, on)| *on)
                .map(|(id, _)| id)
                .collect(),
            None => self
                .bridge
                .lock()
                .sync_status
                .profiles
                .iter()
                .filter(|link| link.enabled)
                .map(|link| link.profile_id.clone())
                .collect(),
        };
        for profile in synced {
            self.write_profile_tabs_synced(profile, on);
        }
    }

    pub(crate) fn set_sync_status(&self, status: SyncStatus) {
        let changed = {
            let mut bridge = self.bridge.lock();
            crate::telemetry_events::note_sync_status(
                (bridge.sync_status.loaded, bridge.sync_status.enabled),
                (status.loaded, status.enabled),
            );
            let changed = bridge.sync_status != status;
            bridge.sync_status = status;
            changed
        };
        if changed {
            self.signal.emit(HostTopics::SYNC);
        }
    }

    pub fn data_dir(&self) -> Option<PathBuf> {
        self.config.data_dir.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn statuses_read_the_real_documents_and_check_folders() {
        let data = tempfile::tempdir().unwrap();
        let synced = tempfile::tempdir().unwrap();
        let status = read_status(data.path());
        assert!(status.loaded && !status.enabled && status.errors.is_empty());
        std::fs::write(
            data.path().join("sync.json"),
            json!({"v": 1, "enabled": true, "folder": synced.path(), "deviceId": "dev-1",
                   "types": {"history": false}, "profiles": {"default": {"syncId": "s", "enabled": true}},
                   "lastSyncedAt": 1_795_000_000_000u64})
            .to_string(),
        )
        .unwrap();
        let status = read_status(data.path());
        assert!(status.enabled);
        assert_eq!(status.folder_state, SyncFolderState::Reachable);
        assert_eq!(status.data_types.get("history"), Some(&false));
        assert_eq!(status.data_types.get("bookmarks"), Some(&true));
        assert_eq!(status.profiles.len(), 1);
        assert_eq!(status.devices[0].id, "dev-1");
        assert!(status.errors.is_empty());
        let gone = synced.path().to_path_buf();
        drop(synced);
        assert_eq!(folder_state(gone.to_str()), SyncFolderState::Missing);
        let status = read_status(data.path());
        assert_eq!(status.folder_state, SyncFolderState::Missing);
        assert_eq!(status.errors.len(), 1);
        assert_eq!(folder_state(Some("  ")), SyncFolderState::Unset);
    }

    #[test]
    fn a_paired_relay_reads_as_reachable_without_a_missing_folder_error() {
        let data = tempfile::tempdir().unwrap();
        let relay = ardia_ui::sync_api::relay_location(ardia_ui::sync_api::DEFAULT_RELAY_URL);
        assert_eq!(folder_state(Some(&relay)), SyncFolderState::Reachable);
        std::fs::write(
            data.path().join("sync.json"),
            json!({"v": 1, "enabled": true, "folder": relay, "deviceId": "dev-1"}).to_string(),
        )
        .unwrap();
        let status = read_status(data.path());
        assert_eq!(status.folder_state, SyncFolderState::Reachable);
        assert!(status.errors.is_empty(), "{:?}", status.errors);
        std::fs::write(
            data.path().join("shared-folders.json"),
            json!({"version": 1, "folders": {"default": {"g": {
                   "path": data.path().join("gone"), "addedAt": 1}}}})
            .to_string(),
        )
        .unwrap();
        let status = read_status(data.path());
        assert_eq!(status.folder_state, SyncFolderState::Reachable);
        assert_eq!(
            status.errors,
            vec!["A shared folder is missing.".to_owned()]
        );
    }

    #[test]
    fn folder_probe_is_only_settled_when_idle_fresh_and_matching() {
        let mut probe = FolderProbe::default();
        assert!(!probe.settled(Some("/vault")));
        probe.known = Some((Some("/vault".to_owned()), SyncFolderState::Reachable, true));
        assert!(probe.settled(Some("/vault")));
        assert!(!probe.settled(Some("/other")));
        probe.probing = true;
        assert!(!probe.settled(Some("/vault")));
        probe.probing = false;
        probe.mark_stale();
        assert!(!probe.settled(Some("/vault")));
    }

    fn test_coordinator() -> std::sync::Arc<AppCoordinator> {
        let store = std::sync::Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("syncstatus"),
        ));
        let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
            std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        AppCoordinator::new(store, engine, crate::CoordinatorConfig::default())
    }

    fn wait_settled(coordinator: &AppCoordinator, folder: Option<&str>) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !folder_probe_settled(coordinator, folder) {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for folder probe to settle on {folder:?}"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn a_stale_mark_during_an_in_flight_probe_reruns_and_stores_the_latest_result() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex, mpsc};
        let app = test_coordinator();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release_rx = Arc::new(Mutex::new(release_rx));
        let calls = Arc::new(AtomicUsize::new(0));
        let probe_fn = {
            let calls = Arc::clone(&calls);
            let release_rx = Arc::clone(&release_rx);
            move |_folder: Option<&str>| {
                let n = calls.fetch_add(1, Ordering::SeqCst);
                if n == 0 {
                    let _ = entered_tx.send(());
                    let _ = release_rx
                        .lock()
                        .unwrap()
                        .recv_timeout(std::time::Duration::from_secs(5));
                    (SyncFolderState::Reachable, true)
                } else {
                    (SyncFolderState::Missing, false)
                }
            }
        };
        let first = probed_folder_with(
            &app,
            Some("/vault"),
            (SyncFolderState::Unset, false),
            probe_fn,
        );
        assert_eq!(first, (SyncFolderState::Unset, false));
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("first probe entered");
        assert!(!folder_probe_settled(&app, Some("/vault")));
        app.bridge.lock().sync_folder_probe.mark_stale();
        release_tx.send(()).unwrap();
        wait_settled(&app, Some("/vault"));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        let latest = probed_folder(&app, Some("/vault"), (SyncFolderState::Unset, true));
        assert_eq!(latest, (SyncFolderState::Missing, false));
    }

    #[test]
    fn switching_folders_during_an_in_flight_probe_checks_the_new_folder() {
        use std::sync::{Arc, Mutex, mpsc};
        let app = test_coordinator();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release_rx = Arc::new(Mutex::new(release_rx));
        let seen = Arc::new(Mutex::new(Vec::<Option<String>>::new()));
        let probe_fn = {
            let seen = Arc::clone(&seen);
            let release_rx = Arc::clone(&release_rx);
            move |folder: Option<&str>| {
                let owned = folder.map(str::to_owned);
                let first = {
                    let mut log = seen.lock().unwrap();
                    log.push(owned);
                    log.len() == 1
                };
                if first {
                    let _ = entered_tx.send(());
                    let _ = release_rx
                        .lock()
                        .unwrap()
                        .recv_timeout(std::time::Duration::from_secs(5));
                    (SyncFolderState::Missing, false)
                } else {
                    (SyncFolderState::Reachable, true)
                }
            }
        };
        let _ = probed_folder_with(
            &app,
            Some("/first"),
            (SyncFolderState::Unset, false),
            probe_fn.clone(),
        );
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("first probe entered");
        let _ = probed_folder_with(
            &app,
            Some("/second"),
            (SyncFolderState::Unset, false),
            probe_fn,
        );
        release_tx.send(()).unwrap();
        wait_settled(&app, Some("/second"));
        assert_eq!(
            *seen.lock().unwrap(),
            vec![Some("/first".to_owned()), Some("/second".to_owned())]
        );
        let latest = probed_folder(&app, Some("/second"), (SyncFolderState::Unset, false));
        assert_eq!(latest, (SyncFolderState::Reachable, true));
    }
}
