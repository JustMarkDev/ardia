#[cfg(all(test, unix))]
pub(crate) mod round_tests;
mod rounds;

use super::*;
pub use rounds::local_signature;
use rounds::{run, watcher_for};

type Ref = (String, String);

#[derive(Default)]
struct Mutations {
    closed: bool,
    in_flight: u32,
}

struct MutationPass<'a> {
    folders: &'a SharedFolders,
}

impl Drop for MutationPass<'_> {
    fn drop(&mut self) {
        let mut mutations = self.folders.mutations.lock();
        mutations.in_flight = mutations.in_flight.saturating_sub(1);
        if mutations.in_flight == 0 {
            self.folders.mutations_settled.notify_all();
        }
    }
}

#[derive(Default)]
pub(crate) struct Plan {
    pub(crate) due: HashMap<Ref, Instant>,
    check_local_at: Option<Instant>,
    next_poll: Option<Instant>,
    rewatch: bool,
    stop: bool,
    running: bool,
}

pub struct SharedFolders {
    data_dir: PathBuf,
    location: PathBuf,
    icloud_available: bool,
    store: Arc<BrowserStore>,
    main: Weak<AppCoordinator>,
    folders: Mutex<HashMap<Ref, Folder>>,
    sync: Mutex<HashMap<Ref, SharedFolderState>>,
    signatures: Mutex<HashMap<Ref, String>>,
    pub(crate) watcher: crate::folder_watch::FolderWatcher,
    pub(crate) plan: Mutex<Plan>,
    save_failed: std::sync::atomic::AtomicBool,
    mutations: Mutex<Mutations>,
    mutations_settled: Condvar,
    saving: Mutex<()>,
    #[cfg(test)]
    pub(crate) after_save_snapshot: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    wake: Condvar,
    ubiquity: Arc<dyn crate::sync_engine::vault::Ubiquity>,
    confirmed_removals: Mutex<HashSet<GroupId>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binding {
    AlreadyBound,
    Bound,
    NotSaved,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Removal {
    Detached,
    Waiting,
    Failed,
}

impl SharedFolders {
    pub fn new(
        data_dir: &Path,
        scratch: bool,
        store: Arc<BrowserStore>,
        main: Weak<AppCoordinator>,
    ) -> Arc<SharedFolders> {
        let real = crate::sync_engine::keys::uses_keychain(data_dir, scratch);
        let instance = std::env::var("ARDIA_INSTANCE").ok().and_then(|v| {
            v.split(',')
                .find_map(|p| p.strip_prefix("sharedFolders=").map(PathBuf::from))
        });
        let location = instance.unwrap_or_else(|| {
            if real {
                icloud_drive().join("Ardia Shared")
            } else {
                data_dir.join("Ardia Shared")
            }
        });
        let icloud_available = !real || crate::sync_engine::vault::is_dir(&icloud_drive());
        Arc::new_cyclic(|me: &Weak<SharedFolders>| SharedFolders {
            data_dir: data_dir.to_path_buf(),
            location,
            icloud_available,
            store,
            main,
            folders: Mutex::new(load_folders(data_dir)),
            sync: Mutex::new(HashMap::new()),
            signatures: Mutex::new(HashMap::new()),
            watcher: watcher_for(me.clone()),
            plan: Mutex::new(Plan::default()),
            save_failed: std::sync::atomic::AtomicBool::new(false),
            mutations: Mutex::new(Mutations::default()),
            mutations_settled: Condvar::new(),
            saving: Mutex::new(()),
            #[cfg(test)]
            after_save_snapshot: Mutex::new(None),
            wake: Condvar::new(),
            ubiquity: crate::sync_engine::vault::ubiquity(),
            confirmed_removals: Mutex::new(HashSet::new()),
        })
    }

    pub fn remove_then_detach(
        &self,
        group: &GroupId,
        remove: impl FnOnce()
            -> Result<ardia_state::actions::Outcome, ardia_state::actions::ActionError>,
    ) -> Removal {
        let binding = shared_group_of(&self.store.snapshot(), self, group);
        if let Err(problem) = remove() {
            log::warn!("[shared-folders] the shared folder stays: {problem:?}");
            ardia_telemetry::counts::count("shared_folder_removal_failed");
            return Removal::Failed;
        }
        let Some((profile, key, _)) = binding else {
            return Removal::Detached;
        };
        let still_shared = shared_group_of(&self.store.snapshot(), self, group)
            .is_some_and(|(now_profile, now_key, _)| now_profile == profile && now_key == key);
        if still_shared {
            self.confirmed_removals.lock().insert(group.clone());
            ardia_telemetry::counts::count("shared_folder_removals_waiting");
            return Removal::Waiting;
        }
        self.confirmed_removals.lock().remove(group);
        self.unbind(&profile, &key);
        Removal::Detached
    }

    pub(super) fn take_confirmed_removal(&self, group: &GroupId) -> bool {
        self.confirmed_removals.lock().remove(group)
    }

    pub fn location(&self) -> (PathBuf, bool) {
        (self.location.clone(), self.icloud_available)
    }

    pub fn start(self: &Arc<Self>) {
        let me = Arc::downgrade(self);
        {
            let mut plan = self.plan.lock();
            plan.running = true;
            plan.rewatch = true;
        }
        let spawned = std::thread::Builder::new()
            .name("ardia-shared-folders".into())
            .spawn(move || run(me));
        if spawned.is_err() {
            self.plan.lock().running = false;
        }
        self.sync_all(Duration::ZERO);
    }

    pub fn stop(&self) {
        let worker_stops_the_watcher = {
            let mut plan = self.plan.lock();
            plan.stop = true;
            plan.running
        };
        self.wake.notify_all();
        if !worker_stops_the_watcher {
            self.watcher.stop();
        }
    }

    fn answer_unless_stopping<T>(
        &self,
        receiver: &std::sync::mpsc::Receiver<T>,
        timeout: Duration,
    ) -> Option<T> {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match receiver.recv_timeout(left.min(crate::sync_engine::host::QUIT_CHECK)) {
                Ok(answer) => return Some(answer),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    let quitting = self
                        .main
                        .upgrade()
                        .is_none_or(|main| main.is_shutting_down());
                    if left.is_zero() || quitting || self.plan.lock().stop {
                        return None;
                    }
                }
            }
        }
    }

    fn admit(&self) -> Option<MutationPass<'_>> {
        let mut mutations = self.mutations.lock();
        if mutations.closed {
            return None;
        }
        mutations.in_flight += 1;
        Some(MutationPass { folders: self })
    }

    pub fn stop_by(&self, deadline: Instant) -> ardia_state::settled::Settled {
        self.stop();
        let settled = {
            let mut mutations = self.mutations.lock();
            mutations.closed = true;
            while mutations.in_flight > 0 {
                if self
                    .mutations_settled
                    .wait_until(&mut mutations, deadline)
                    .timed_out()
                {
                    break;
                }
            }
            mutations.in_flight == 0
        };
        let mut plan = self.plan.lock();
        while plan.running {
            if self.wake.wait_until(&mut plan, deadline).timed_out() {
                break;
            }
        }
        let stopped = !plan.running;
        drop(plan);
        ardia_state::settled::Settled::of(settled && stopped, !self.save_failed())
    }

    pub(super) fn save_failed(&self) -> bool {
        self.save_failed.load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn statuses(&self) -> Vec<SharedFolderStatus> {
        let folders = self.folders.lock();
        let sync = self.sync.lock();
        let mut out: Vec<SharedFolderStatus> = folders
            .iter()
            .map(|((profile, key), f)| {
                let state = sync
                    .get(&(profile.clone(), key.clone()))
                    .cloned()
                    .unwrap_or(SharedFolderState::Syncing);
                SharedFolderStatus {
                    profile_id: ProfileId::new(profile.as_str()),
                    group_key: key.clone(),
                    path: f.path.clone(),
                    reachable: !matches!(
                        state,
                        SharedFolderState::Missing | SharedFolderState::Error(_)
                    ),
                    added_at: Some(f.added_at),
                    status_text: status_text(&state, &f.path),
                    state,
                }
            })
            .collect();
        out.sort_by(|a, b| a.path.cmp(&b.path));
        out
    }

    pub fn bound(&self, profile: &ProfileId, key: &str) -> Option<Folder> {
        self.folders
            .lock()
            .get(&(profile.as_str().to_owned(), key.to_owned()))
            .cloned()
    }

    pub(crate) fn save(&self) -> bool {
        let saving = self.saving.lock();
        let folders = self.folders.lock().clone();
        #[cfg(test)]
        {
            let between = self.after_save_snapshot.lock().take();
            if let Some(between) = between {
                between();
            }
        }
        let saved = save_folders(&self.data_dir, &folders, Some(&self.store));
        self.save_failed
            .store(saved.is_err(), std::sync::atomic::Ordering::Release);
        drop(saving);
        if let Err(problem) = &saved {
            log::warn!("the shared folders list wasn't saved: {problem}");
        }
        self.rewatch();
        saved.is_ok()
    }

    pub(crate) fn rewatch(&self) {
        self.plan.lock().rewatch = true;
        self.wake.notify_all();
    }

    pub(crate) fn watch_current_folders(&self) {
        let mut paths: Vec<String> = self
            .folders
            .lock()
            .values()
            .map(|f| f.path.clone())
            .collect();
        paths.sort();
        paths.dedup();
        self.watcher.watch(paths);
    }

    fn folders_at(&self, paths: &[String]) -> Vec<Ref> {
        self.folders
            .lock()
            .iter()
            .filter(|(_, f)| paths.contains(&f.path))
            .map(|(r, _)| r.clone())
            .collect()
    }

    fn set_sync(&self, r: &Ref, state: SharedFolderState) {
        let changed = self.sync.lock().insert(r.clone(), state.clone()) != Some(state);
        if changed {
            self.notify();
        }
    }

    fn notify(&self) {
        if let Some(main) = self.main.upgrade() {
            main.post(|coordinator| {
                coordinator
                    .signal
                    .emit(ardia_ui::host_data::HostTopics::SYNC)
            });
        }
    }

    pub fn bind(
        &self,
        profile: &ProfileId,
        key: &str,
        path: &str,
        identity: Option<Identity>,
    ) -> bool {
        let Some(_pass) = self.admit() else {
            return false;
        };
        self.folders.lock().insert(
            (profile.as_str().to_owned(), key.to_owned()),
            Folder {
                path: path.to_owned(),
                base: Vec::new(),
                added_at: ardia_state::store::now_ms(),
                identity,
            },
        );
        let saved = self.save();
        drop(self.plan.lock());
        self.wake.notify_all();
        self.notify();
        saved
    }

    pub fn bind_if_unbound(&self, profile: &ProfileId, key: &str, made: &Resolved) -> Binding {
        if self.bound(profile, key).is_some() {
            return Binding::AlreadyBound;
        }
        if self.bind(profile, key, &made.path, Some(made.identity)) {
            Binding::Bound
        } else {
            Binding::NotSaved
        }
    }

    pub fn unbind(&self, profile: &ProfileId, key: &str) -> bool {
        let Some(_pass) = self.admit() else {
            return false;
        };
        let r = (profile.as_str().to_owned(), key.to_owned());
        if self.folders.lock().remove(&r).is_none() {
            return true;
        }
        self.sync.lock().remove(&r);
        let saved = self.save();
        self.notify();
        saved
    }

    pub fn bound_at(&self, profile: &ProfileId, found: &Resolved) -> Option<String> {
        self.folders
            .lock()
            .iter()
            .find(|((p, _), f)| {
                *p == profile.as_str()
                    && match f.identity {
                        Some(id) => id == found.identity,
                        None => f.path == found.path,
                    }
            })
            .map(|((_, k), _)| k.clone())
    }

    pub(super) fn sync_state(&self, profile: &ProfileId, key: String) -> Option<SharedFolderState> {
        self.sync
            .lock()
            .get(&(profile.as_str().to_owned(), key))
            .cloned()
    }
}
