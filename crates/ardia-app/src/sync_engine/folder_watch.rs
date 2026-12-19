use std::sync::Arc;
use std::time::Duration;

use parking_lot::{Mutex, MutexGuard};

use super::SyncEngine;
use crate::coordinator::AppCoordinator;
use crate::folder_watch::FolderWatcher;

#[derive(Default)]
struct WatchState {
    watcher: Option<Arc<FolderWatcher>>,
    requested: Option<String>,
    closed: bool,
}

#[derive(Clone, Default)]
pub(crate) struct SyncFolderWatch {
    inner: Arc<Mutex<WatchState>>,
}

pub(crate) struct StopHandle(Arc<Mutex<WatchState>>);

impl SyncFolderWatch {
    pub(crate) fn start(&self, engine: &Arc<SyncEngine>) {
        self.register(engine, || Self::watcher(engine));
    }

    fn watcher(engine: &Arc<SyncEngine>) -> Arc<FolderWatcher> {
        let weak = Arc::downgrade(engine);
        Arc::new(FolderWatcher::with_changed_paths(
            Duration::from_millis(50),
            Box::new(move |paths| {
                if let Some(engine) = weak.upgrade() {
                    engine.note_folder_changed_paths(&paths);
                }
            }),
        ))
    }

    fn register(&self, engine: &SyncEngine, mut build: impl FnMut() -> Arc<FolderWatcher>) {
        for attempt in 0..2 {
            if self.inner.lock().closed {
                return;
            }
            let watcher = build();
            let target = engine.watched_folder();
            let mut state = self.inner.lock();
            if state.closed {
                return;
            }
            state.watcher = Some(watcher);
            state.requested = None;
            if Self::watch_target(&mut state, target) || attempt != 0 {
                return;
            }
            state.requested = None;
            let failed = state.watcher.take();
            drop(state);
            drop(failed);
        }
    }

    pub(crate) fn sync_coordinator(coordinator: &AppCoordinator, engine: &SyncEngine) {
        let inner = {
            let bridge = coordinator.bridge.lock();
            if bridge.sync_init.closed {
                return;
            }
            bridge.sync_init.folder_watch.inner.clone()
        };
        Self::sync_inner(&inner, engine);
    }

    fn sync_inner(inner: &Mutex<WatchState>, engine: &SyncEngine) {
        let target = engine.watched_folder();
        Self::watch_target(&mut inner.lock(), target);
    }

    fn watch_target(guard: &mut MutexGuard<'_, WatchState>, target: Option<String>) -> bool {
        let state = &mut **guard;
        if state.closed {
            return false;
        }
        let Some(watcher) = state.watcher.as_ref() else {
            return false;
        };
        if state.requested == target && (target.is_none() || watcher.watching()) {
            return true;
        }
        if state.requested.is_some() && state.requested != target {
            watcher.stop();
        }
        state.requested = target;
        let Some(path) = &state.requested else {
            return true;
        };
        watcher.watch(vec![path.clone()]);
        watcher.watching()
    }

    #[cfg(test)]
    pub(super) fn watched(&self) -> Option<String> {
        let state = self.inner.lock();
        let path = state.requested.as_ref()?;
        state.watcher.as_ref()?.watching().then(|| path.clone())
    }

    pub(crate) fn stop_handle(&self) -> StopHandle {
        StopHandle(self.inner.clone())
    }

    pub(crate) fn stop(handle: StopHandle) {
        let mut state = handle.0.lock();
        state.closed = true;
        state.requested = None;
        if let Some(watcher) = state.watcher.take() {
            watcher.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn test_engine(
        data: &std::path::Path,
        name: &str,
    ) -> (Arc<ardia_state::BrowserStore>, Arc<SyncEngine>) {
        let state = ardia_state::BrowserState::from_session(
            ardia_state::persistence::session::SessionData::fresh(
                ardia_state::persistence::session::LoadOptions::default(),
            ),
            1_795_000_000_000,
        );
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            state,
            ardia_state::ids::IdGen::with_launch(name),
        ));
        let engine = SyncEngine::with_parts(
            data,
            true,
            store.clone(),
            None,
            Box::new(crate::sync_engine::keys::FileKeyStore::new(data)),
            Arc::new(crate::sync_engine::vault::PlainFolders),
            name.into(),
            Default::default(),
        );
        engine.prepare();
        (store, engine)
    }

    #[cfg(unix)]
    #[test]
    fn sync_folder_watch_delivers_external_file_events_to_sync_engine() {
        let data_a = tempfile::tempdir().unwrap();
        let data_b = tempfile::tempdir().unwrap();
        let sync_dir = tempfile::tempdir().unwrap();
        let folder = sync_dir.path().join("Ardia Sync");
        let folder_str = folder.to_string_lossy().into_owned();
        let (store_a, engine_a) = test_engine(data_a.path(), "Sender");
        let (store_b, engine_b) = test_engine(data_b.path(), "Receiver");
        let profile = ardia_state::ProfileId::new("default");
        store_b
            .dispatch(ardia_state::actions::Action::OpenWindow {
                profile: Some(profile.clone()),
                url: Some("https://start.example/".into()),
                frame: None,
                kind: ardia_state::windows::WindowKind::Main,
            })
            .unwrap();
        engine_a.turn_on(&folder_str).unwrap();
        engine_a.run_cycle_now(false, false);
        let words = engine_a.recovery_words().unwrap().join(" ");
        engine_b.enter_phrase(&folder_str, &words).unwrap();
        engine_b.run_cycle_now(false, false);
        engine_a.run_cycle_now(false, false);
        engine_b.run_cycle_now(false, false);
        engine_a.run_cycle_now(false, false);

        let watch = SyncFolderWatch::default();
        let mut builds = 0;
        watch.register(&engine_b, || {
            builds += 1;
            SyncFolderWatch::watcher(&engine_b)
        });
        assert_eq!(builds, 1);
        assert_eq!(watch.watched().as_deref(), Some(folder_str.as_str()));
        engine_b.start_loop();

        let target_device = engine_b
            .published()
            .view
            .devices
            .iter()
            .find(|d| d.current)
            .expect("receiver device id")
            .id
            .clone();
        store_a
            .dispatch(ardia_state::actions::Action::OpenWindow {
                profile: Some(profile),
                url: Some("https://folder-watch-e2e.example/".into()),
                frame: None,
                kind: ardia_state::windows::WindowKind::Main,
            })
            .unwrap();
        let tab = store_a
            .snapshot()
            .tabs
            .values()
            .find(|t| t.url == "https://folder-watch-e2e.example/")
            .expect("sender tab")
            .id
            .clone();
        assert!(engine_a.send_tab(&tab, &target_device));
        engine_a.run_cycle_now(false, false);

        let arrived = || {
            store_b
                .snapshot()
                .tabs
                .values()
                .any(|t| t.url == "https://folder-watch-e2e.example/")
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < deadline && !arrived() {
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(arrived());
        let _ = engine_b.shutdown_by(std::time::Instant::now() + Duration::from_secs(2));
        SyncFolderWatch::stop(watch.stop_handle());
        SyncFolderWatch::sync_inner(&watch.inner, &engine_b);
        watch.start(&engine_b);
        assert!(watch.watched().is_none() && watch.inner.lock().watcher.is_none());
    }

    #[cfg(unix)]
    fn enabled_engine(
        data: &std::path::Path,
        folder: &std::path::Path,
    ) -> (Arc<ardia_state::BrowserStore>, Arc<SyncEngine>) {
        std::fs::write(
            data.join("sync.json"),
            serde_json::json!({"v": 1, "enabled": true, "folder": folder, "deviceId": "dev-1"})
                .to_string(),
        )
        .unwrap();
        test_engine(data, "Startup")
    }

    #[cfg(unix)]
    #[test]
    fn shutdown_during_construction_prevents_stream_registration() {
        let data = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let (_store, engine) = enabled_engine(data.path(), folder.path());
        assert_eq!(engine.watched_folder().as_deref(), folder.path().to_str());
        let watch = SyncFolderWatch::default();
        let watcher = SyncFolderWatch::watcher(&engine);
        watch.register(&engine, || {
            assert!(watch.inner.try_lock().is_some());
            SyncFolderWatch::stop(watch.stop_handle());
            watcher.clone()
        });
        assert!(!watcher.watching());
        assert!(watch.inner.lock().watcher.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn disabled_sync_does_not_schedule_a_watch_retry() {
        let data = tempfile::tempdir().unwrap();
        let (_store, engine) = test_engine(data.path(), "Disabled");
        let watch = SyncFolderWatch::default();
        let mut builds = 0;
        watch.register(&engine, || {
            builds += 1;
            SyncFolderWatch::watcher(&engine)
        });
        assert_eq!(builds, 1);
        assert!(watch.watched().is_none());
        SyncFolderWatch::stop(watch.stop_handle());
        watch.register(&engine, || panic!("shutdown must prevent registration"));
    }

    #[cfg(target_os = "macos")]
    mod macos {
        use super::*;

        #[test]
        fn cold_registration_rebuilds_a_failed_watcher_once_without_a_status_change() {
            let data = tempfile::tempdir().unwrap();
            let folder = tempfile::tempdir().unwrap();
            let (_store, engine) = enabled_engine(data.path(), folder.path());
            let watch = SyncFolderWatch::default();
            let mut attempts = Vec::new();
            watch.register(&engine, || {
                let watcher = SyncFolderWatch::watcher(&engine);
                watcher.refuse_streams(attempts.is_empty());
                attempts.push(watcher.clone());
                watcher
            });
            assert_eq!(attempts.len(), 2);
            assert!(!attempts[0].watching());
            assert!(attempts[1].watching());
            assert_eq!(watch.watched().as_deref(), folder.path().to_str());
            SyncFolderWatch::stop(watch.stop_handle());
            assert!(!attempts[1].watching());
        }

        #[test]
        fn failed_switch_to_a_new_folder_drops_the_old_stream_and_retries() {
            let old_dir = tempfile::tempdir().unwrap();
            let new_dir = tempfile::tempdir().unwrap();
            let old_folder = old_dir.path().to_string_lossy().into_owned();
            let new_folder = new_dir.path().to_string_lossy().into_owned();
            let watcher = Arc::new(FolderWatcher::with_changed_paths(
                Duration::from_millis(25),
                Box::new(|_| {}),
            ));
            let watch = SyncFolderWatch::default();
            watch.inner.lock().watcher = Some(watcher.clone());

            SyncFolderWatch::watch_target(&mut watch.inner.lock(), Some(old_folder.clone()));
            assert_eq!(watch.watched().as_deref(), Some(old_folder.as_str()));
            assert!(watcher.watching());

            watcher.refuse_streams(true);
            SyncFolderWatch::watch_target(&mut watch.inner.lock(), Some(new_folder.clone()));
            assert!(watch.watched().is_none());
            assert!(!watcher.watching());

            watcher.refuse_streams(false);
            SyncFolderWatch::watch_target(&mut watch.inner.lock(), Some(new_folder.clone()));
            assert_eq!(watch.watched().as_deref(), Some(new_folder.as_str()));
            assert!(watcher.watching());

            watcher.refuse_streams(true);
            SyncFolderWatch::watch_target(&mut watch.inner.lock(), Some(old_folder));
            assert!(watch.watched().is_none());
            watcher.refuse_streams(false);
            watcher.watch(vec![new_folder]);
            assert!(watcher.watching());
            SyncFolderWatch::watch_target(&mut watch.inner.lock(), None);
            assert!(!watcher.watching());
        }
    }

    #[test]
    fn folder_watcher_with_changed_paths_reports_actual_file_paths() {
        let dir = tempfile::tempdir().unwrap();
        let watched = dir.path().to_string_lossy().into_owned();
        let (tx, rx) = std::sync::mpsc::channel();
        let watcher = FolderWatcher::with_changed_paths(
            Duration::from_millis(25),
            Box::new(move |paths| {
                let _ = tx.send(paths);
            }),
        );
        watcher.watch(vec![watched]);
        let probe = dir.path().join("changed-file.nns");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut saw_file = false;
        while std::time::Instant::now() < deadline {
            std::fs::write(&probe, b"payload").unwrap();
            if let Ok(paths) = rx.recv_timeout(Duration::from_millis(100))
                && paths.iter().any(|p| p.ends_with("changed-file.nns"))
            {
                saw_file = true;
                break;
            }
        }
        watcher.stop();
        assert!(saw_file, "changed-paths watcher must deliver file names");
    }
}
