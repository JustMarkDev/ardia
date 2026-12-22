use std::sync::Arc;
use std::time::Duration;

use parking_lot::{Condvar, Mutex};

use crate::coordinator::AppCoordinator;
use crate::folder_watch::FolderWatcher;
use crate::sync_engine::SyncEngine;

#[derive(Default)]
struct RequestState {
    asked: u64,
    closed: bool,
    #[cfg(test)]
    served: u64,
    #[cfg(test)]
    ended: bool,
    #[cfg(test)]
    watched: Option<String>,
}

#[derive(Default)]
struct Requests {
    state: Mutex<RequestState>,
    changed: Condvar,
}

impl Requests {
    fn ask(&self) {
        let mut state = self.state.lock();
        if state.closed {
            return;
        }
        state.asked += 1;
        drop(state);
        self.changed.notify_all();
    }

    fn close(&self) {
        self.state.lock().closed = true;
        self.changed.notify_all();
    }

    fn next(&self, served: u64) -> Option<u64> {
        let mut state = self.state.lock();
        #[cfg(test)]
        {
            state.served = served;
            self.changed.notify_all();
        }
        while !state.closed && state.asked == served {
            self.changed.wait(&mut state);
        }
        (!state.closed).then_some(state.asked)
    }
}

struct CloseOnDrop(Arc<Requests>);

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        self.0.close();
    }
}

#[derive(Clone)]
pub(crate) struct SyncFolderWatch {
    owner: Arc<CloseOnDrop>,
}

impl Default for SyncFolderWatch {
    fn default() -> Self {
        Self {
            owner: Arc::new(CloseOnDrop(Arc::default())),
        }
    }
}

pub(crate) struct StopHandle(Arc<Requests>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Followed {
    Unchanged,
    Idle,
    Started,
    Failed,
}

struct Follower {
    watcher: Arc<FolderWatcher>,
    folder: Option<String>,
}

impl Follower {
    fn new(watcher: Arc<FolderWatcher>) -> Self {
        Self {
            watcher,
            folder: None,
        }
    }

    fn follow(&mut self, folder: Option<String>) -> Followed {
        if self.folder == folder && (folder.is_none() || self.watcher.watching()) {
            return Followed::Unchanged;
        }
        if self.folder.is_some() && self.folder != folder {
            self.watcher.stop();
        }
        self.folder = folder;
        let Some(folder) = &self.folder else {
            return Followed::Idle;
        };
        self.watcher.watch(vec![folder.clone()]);
        if self.watcher.watching() {
            Followed::Started
        } else {
            Followed::Failed
        }
    }
}

#[cfg(test)]
impl Follower {
    fn watched(&self) -> Option<String> {
        self.folder.clone().filter(|_| self.watcher.watching())
    }
}

fn serve(
    requests: &Requests,
    mut build: impl FnMut() -> Arc<FolderWatcher>,
    folder: impl Fn() -> Option<String>,
    look_at_folder: impl Fn(),
) {
    let mut follower = Follower::new(build());
    let mut served = 0;
    while let Some(asked) = requests.next(served) {
        let mut followed = follower.follow(folder());
        if served == 0 && followed == Followed::Failed {
            follower = Follower::new(build());
            followed = follower.follow(folder());
        }
        if followed == Followed::Started {
            look_at_folder();
        }
        #[cfg(test)]
        {
            requests.state.lock().watched = follower.watched();
        }
        served = asked;
    }
    follower.watcher.stop();
    #[cfg(test)]
    {
        let mut state = requests.state.lock();
        state.watched = follower.watched();
        state.ended = true;
        drop(state);
        requests.changed.notify_all();
    }
}

impl SyncFolderWatch {
    pub(crate) fn start(&self, engine: &Arc<SyncEngine>) {
        let watched = Arc::downgrade(engine);
        self.start_with(engine, move || Self::watcher(&watched));
    }

    fn start_with(
        &self,
        engine: &Arc<SyncEngine>,
        build: impl FnMut() -> Arc<FolderWatcher> + Send + 'static,
    ) {
        let requests = Arc::clone(&self.owner.0);
        requests.ask();
        let read = Arc::downgrade(engine);
        let noted = Arc::downgrade(engine);
        let started = crate::counted::utility_under(
            "ardia-sync-folder-watch",
            crate::counted::token(),
            move || {
                serve(
                    &requests,
                    build,
                    || read.upgrade()?.watched_folder(),
                    || {
                        if let Some(engine) = noted.upgrade() {
                            engine.note_folder_changed_paths(&[]);
                        }
                    },
                );
            },
        );
        if let Err(problem) = started {
            log::warn!("[sync] the sync folder can't be watched: {problem}");
        }
    }

    fn watcher(engine: &std::sync::Weak<SyncEngine>) -> Arc<FolderWatcher> {
        let weak = engine.clone();
        Arc::new(FolderWatcher::with_changed_paths(
            Duration::from_millis(50),
            Box::new(move |paths| {
                if let Some(engine) = weak.upgrade() {
                    engine.note_folder_changed_paths(&paths);
                }
            }),
        ))
    }

    pub(crate) fn follow_folder(&self) {
        self.owner.0.ask();
    }

    pub(crate) fn sync_coordinator(coordinator: &AppCoordinator) {
        let watch = coordinator.bridge.lock().sync_init.folder_watch.clone();
        watch.follow_folder();
    }

    pub(crate) fn stop_handle(&self) -> StopHandle {
        StopHandle(Arc::clone(&self.owner.0))
    }

    pub(crate) fn stop(handle: StopHandle) {
        handle.0.close();
    }
}

#[cfg(test)]
impl SyncFolderWatch {
    fn wait_until(&self, what: &str, done: impl Fn(&RequestState) -> bool) {
        let requests = &self.owner.0;
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        let mut state = requests.state.lock();
        while !done(&state) {
            assert!(
                !requests
                    .changed
                    .wait_until(&mut state, deadline)
                    .timed_out(),
                "timed out waiting until {what}"
            );
        }
    }

    pub(crate) fn settle(&self) {
        self.wait_until("every request is served", |state| {
            state.served == state.asked
        });
    }

    pub(crate) fn watched(&self) -> Option<String> {
        self.owner.0.state.lock().watched.clone()
    }

    pub(crate) fn wait_for_end(&self) {
        self.wait_until("the folder watch has ended", |state| state.ended);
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
        let watcher = SyncFolderWatch::watcher(&Arc::downgrade(&engine_b));
        let built = watcher.clone();
        watch.start_with(&engine_b, move || built.clone());
        watch.settle();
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
        watch.follow_folder();
        watch.wait_for_end();
        assert!(!watcher.watching());
    }

    fn silent_watcher() -> Arc<FolderWatcher> {
        Arc::new(FolderWatcher::with_changed_paths(
            Duration::from_millis(25),
            Box::new(|_| {}),
        ))
    }

    #[test]
    fn a_change_between_the_request_and_the_watch_starting_is_not_missed() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_string_lossy().into_owned();
        let change = dir.path().join("changed-file.nns");
        let watcher = silent_watcher();
        let looks = Mutex::new(Vec::new());
        let requests = Requests::default();
        requests.ask();
        serve(
            &requests,
            || {
                assert!(!watcher.watching());
                std::fs::write(&change, b"payload").unwrap();
                watcher.clone()
            },
            || {
                requests.close();
                Some(folder.clone())
            },
            || looks.lock().push((watcher.watching(), change.exists())),
        );
        assert_eq!(
            *looks.lock(),
            [(true, true)],
            "one look, once the watch is live, that sees the change"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_watch_going_live_wakes_sync_once() {
        let _started = crate::telemetry::test_client::start_isolated(true);
        let data = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let (_store, engine) = enabled_engine(data.path(), folder.path());
        let watch = SyncFolderWatch::default();
        watch.start_with(&engine, silent_watcher);
        watch.settle();
        watch.follow_folder();
        watch.settle();
        assert_eq!(watch.watched().as_deref(), folder.path().to_str());
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(
            counts.get("sync_folder_watch_wakeups"),
            Some(&serde_json::json!(1))
        );
    }

    #[cfg(unix)]
    pub(super) fn enabled_engine(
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
    fn asking_and_stopping_return_while_the_worker_is_stuck() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let data = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let (_store, engine) = enabled_engine(data.path(), folder.path());
        let watch = SyncFolderWatch::default();
        let watcher = SyncFolderWatch::watcher(&Arc::downgrade(&engine));
        let stuck = Arc::new(AtomicBool::new(false));
        let (entered, inside) = std::sync::mpsc::channel();
        let (release, held) = std::sync::mpsc::channel::<()>();
        let built = watcher.clone();
        let flag = Arc::clone(&stuck);
        watch.start_with(&engine, move || {
            flag.store(true, Ordering::SeqCst);
            entered.send(()).unwrap();
            let _ = held.recv_timeout(Duration::from_secs(5));
            flag.store(false, Ordering::SeqCst);
            built.clone()
        });
        inside.recv().unwrap();
        watch.follow_folder();
        SyncFolderWatch::stop(watch.stop_handle());
        assert!(stuck.load(Ordering::SeqCst), "the caller waited");
        release.send(()).unwrap();
        watch.wait_for_end();
        assert!(
            !watcher.watching(),
            "a stop during construction watches nothing"
        );
    }

    #[cfg(unix)]
    #[test]
    fn disabled_sync_watches_nothing_and_builds_once() {
        let data = tempfile::tempdir().unwrap();
        let (_store, engine) = test_engine(data.path(), "Disabled");
        let watch = SyncFolderWatch::default();
        let watcher = SyncFolderWatch::watcher(&Arc::downgrade(&engine));
        let (built, builds) = std::sync::mpsc::channel();
        let kept = watcher.clone();
        watch.start_with(&engine, move || {
            built.send(()).unwrap();
            kept.clone()
        });
        watch.settle();
        assert_eq!(builds.try_iter().count(), 1);
        assert!(!watcher.watching());
    }

    #[cfg(unix)]
    #[test]
    fn dropping_the_watch_ends_its_worker() {
        let data = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let (_store, engine) = enabled_engine(data.path(), folder.path());
        let watch = SyncFolderWatch::default();
        let watcher = SyncFolderWatch::watcher(&Arc::downgrade(&engine));
        let kept = watcher.clone();
        watch.start_with(&engine, move || kept.clone());
        watch.settle();
        assert!(watcher.watching());
        let requests = Arc::clone(&watch.owner.0);
        drop(watch);
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        let mut state = requests.state.lock();
        while !state.ended {
            assert!(
                !requests
                    .changed
                    .wait_until(&mut state, deadline)
                    .timed_out()
            );
        }
        drop(state);
        assert!(!watcher.watching());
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
