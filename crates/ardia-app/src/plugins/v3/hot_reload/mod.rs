pub mod apply;
pub mod fingerprint;
pub mod plan;
pub mod settle;

#[cfg(test)]
mod recover_tests;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};

use super::manager::Manager;
use super::manifest::ManifestV3;
use crate::folder_watch::FolderWatcher;
use fingerprint::Fingerprint;
use plan::Plan;
use settle::Settle;

pub use apply::apply;

pub const QUIET: Duration = Duration::from_millis(20);
pub const LONGEST_WAIT: Duration = Duration::from_millis(250);
pub const WATCH_LATENCY: Duration = Duration::from_millis(5);
pub const BUDGET: Duration = Duration::from_millis(50);
pub const WORKER: &str = "ardia-plugins-v3-hot-reload";
pub const NOT_RUNNING: &str = "it has no page scripts, styles or extensions running";

pub type Scanner = Arc<dyn Fn(&Path) -> Fingerprint + Send + Sync>;

#[derive(Clone, Debug)]
pub struct Tracked {
    pub id: String,
    pub dir: PathBuf,
    pub manifest: Option<ManifestV3>,
}

struct Watched {
    dir: PathBuf,
    shown: Option<String>,
    manifest: Option<ManifestV3>,
    prints: Option<Fingerprint>,
    epoch: u64,
}

struct State {
    watched: BTreeMap<String, Watched>,
    settle: Settle,
    armed: bool,
    queue: BTreeSet<String>,
    baselines: BTreeSet<String>,
    rewatch: bool,
    sent: Option<Vec<String>>,
    epochs: u64,
    working: bool,
}

enum Job {
    Baseline {
        id: String,
        dir: PathBuf,
        epoch: u64,
    },
    Rewatch,
    Rescan(String),
}

pub struct HotReloader {
    manager: Weak<Manager>,
    watcher: Mutex<Option<Arc<FolderWatcher>>>,
    state: Mutex<State>,
    idle: Condvar,
    stopped: AtomicBool,
    auto: bool,
    scanner: Scanner,
}

fn shown(dir: &Path) -> String {
    crate::folder_watch::resolved(&dir.to_string_lossy())
}

impl HotReloader {
    pub fn new(manager: &Arc<Manager>) -> Arc<HotReloader> {
        HotReloader::build(
            manager,
            false,
            Arc::new(|dir: &Path| Fingerprint::scan(dir)),
        )
    }

    pub fn build(manager: &Arc<Manager>, auto: bool, scanner: Scanner) -> Arc<HotReloader> {
        Arc::new(HotReloader {
            manager: Arc::downgrade(manager),
            watcher: Mutex::new(None),
            state: Mutex::new(State {
                watched: BTreeMap::new(),
                settle: Settle::new(QUIET, LONGEST_WAIT),
                armed: false,
                queue: BTreeSet::new(),
                baselines: BTreeSet::new(),
                rewatch: false,
                sent: None,
                epochs: 0,
                working: false,
            }),
            idle: Condvar::new(),
            stopped: AtomicBool::new(false),
            auto,
            scanner,
        })
    }

    pub fn start(manager: &Arc<Manager>) -> Arc<HotReloader> {
        let me = HotReloader::build(manager, true, Arc::new(|dir: &Path| Fingerprint::scan(dir)));
        let weak = Arc::downgrade(&me);
        let telemetry = ardia_telemetry::scope::Carried::here();
        let watcher = Arc::new(FolderWatcher::with_latency(
            WATCH_LATENCY,
            Box::new(move |roots| {
                if let Some(me) = weak.upgrade() {
                    telemetry.run(|| me.noticed(&roots, Instant::now()));
                }
            }),
        ));
        *me.watcher.lock() = Some(watcher);
        me
    }

    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    pub fn track(self: &Arc<Self>, running: Vec<Tracked>) {
        self.track_replacing(running, None);
    }

    pub(super) fn track_replacing(self: &Arc<Self>, running: Vec<Tracked>, replaced: Option<&str>) {
        if self.stopped() {
            return;
        }
        let work = {
            let mut state = self.state.lock();
            let before: Vec<String> = state.watched.keys().cloned().collect();
            let mut next = BTreeMap::new();
            for tracked in running {
                let known = state.watched.remove(&tracked.id).filter(|known| {
                    known.dir == tracked.dir && replaced != Some(tracked.id.as_str())
                });
                let watched = match known {
                    Some(known) => Watched {
                        manifest: tracked.manifest,
                        ..known
                    },
                    None => {
                        state.epochs += 1;
                        state.baselines.insert(tracked.id.clone());
                        Watched {
                            shown: None,
                            dir: tracked.dir,
                            manifest: tracked.manifest,
                            prints: None,
                            epoch: state.epochs,
                        }
                    }
                };
                next.insert(tracked.id, watched);
            }
            let State {
                watched,
                settle,
                queue,
                baselines,
                ..
            } = &mut *state;
            for gone in watched.keys() {
                settle.forget(gone);
                queue.remove(gone);
                baselines.remove(gone);
            }
            let reshaped = !before.iter().eq(next.keys());
            state.watched = next;
            state.rewatch |= reshaped;
            let wanted = state.rewatch || !state.baselines.is_empty();
            wanted && !std::mem::replace(&mut state.working, true)
        };
        if work {
            self.spawn_worker();
        }
    }

    #[cfg(test)]
    pub fn idle(&self, within: Duration) -> bool {
        let deadline = Instant::now() + within;
        let mut state = self.state.lock();
        while state.working {
            if self.idle.wait_until(&mut state, deadline).timed_out() {
                return false;
            }
        }
        true
    }

    pub fn tracked(&self) -> Vec<String> {
        self.state.lock().watched.keys().cloned().collect()
    }

    pub fn owner_of(&self, root: &str) -> Option<String> {
        self.state
            .lock()
            .watched
            .iter()
            .find(|(_, watched)| {
                watched
                    .shown
                    .as_deref()
                    .is_some_and(|shown| crate::folder_watch::touches(root, shown))
            })
            .map(|(id, _)| id.clone())
    }

    pub fn noticed(self: &Arc<Self>, roots: &[String], now: Instant) {
        if self.stopped() {
            return;
        }
        let wait = {
            let mut state = self.state.lock();
            let ids: Vec<String> = state
                .watched
                .iter()
                .filter(|(_, watched)| {
                    watched.shown.as_deref().is_some_and(|shown| {
                        roots
                            .iter()
                            .any(|root| crate::folder_watch::touches(root, shown))
                    })
                })
                .map(|(id, _)| id.clone())
                .collect();
            for id in &ids {
                state.settle.note(id, now);
            }
            if ids.is_empty() || state.armed || !self.auto {
                return;
            }
            state.armed = true;
            state.settle.next_check(now).unwrap_or(QUIET)
        };
        self.arm(wait);
    }

    fn arm(self: &Arc<Self>, wait: Duration) {
        let me = Arc::clone(self);
        let armed = crate::counted::schedule_under(WORKER, wait, move || {
            me.settle(Instant::now());
        });
        if !armed {
            self.state.lock().armed = false;
        }
    }

    pub fn rescan(&self, id: &str) -> Option<Plan> {
        self.rescan_with_epoch(id).map(|(_, plan)| plan)
    }

    fn rescan_with_epoch(&self, id: &str) -> Option<(u64, Plan)> {
        let (dir, epoch) = {
            let state = self.state.lock();
            let watched = state.watched.get(id)?;
            (watched.dir.clone(), watched.epoch)
        };
        let fresh = (self.scanner)(dir.as_path());
        if self.stopped() {
            return None;
        }
        let mut state = self.state.lock();
        let watched = state
            .watched
            .get_mut(id)
            .filter(|watched| watched.epoch == epoch)?;
        let older = watched.prints.replace(fresh)?;
        let changed = watched.prints.as_ref()?.changed_since(&older);
        let plan = match &watched.manifest {
            Some(manifest) => plan::plan(manifest, &changed),
            None => plan::unparsed(&changed),
        };
        (!plan.is_empty()).then_some((epoch, plan))
    }

    fn baseline(&self, id: &str, dir: &Path, epoch: u64) {
        let seen = shown(dir);
        {
            let mut state = self.state.lock();
            let Some(watched) = state
                .watched
                .get_mut(id)
                .filter(|watched| watched.epoch == epoch)
            else {
                return;
            };
            watched.shown = Some(seen);
        }
        self.rewatch();
        let prints = (self.scanner)(dir);
        if let Some(watched) = self
            .state
            .lock()
            .watched
            .get_mut(id)
            .filter(|watched| watched.epoch == epoch)
        {
            watched.prints = Some(prints);
        }
    }

    fn rewatch(&self) {
        let paths: Vec<String> = {
            let mut state = self.state.lock();
            let paths: Vec<String> = state
                .watched
                .values()
                .filter_map(|watched| watched.shown.clone())
                .collect();
            if state.sent.as_ref() == Some(&paths) {
                return;
            }
            state.sent = Some(paths.clone());
            paths
        };
        if let Some(watcher) = self.watcher.lock().clone() {
            watcher.watch(paths);
        }
    }

    pub fn settle(self: &Arc<Self>, now: Instant) -> Vec<(String, Plan)> {
        if self.stopped() {
            return Vec::new();
        }
        let (due, again, work) = {
            let mut state = self.state.lock();
            let due = state.settle.due(now);
            let again = state.settle.next_check(now).filter(|_| self.auto);
            state.armed = again.is_some();
            let mut work = false;
            if self.auto && !due.is_empty() {
                state.queue.extend(due.iter().cloned());
                work = !std::mem::replace(&mut state.working, true);
            }
            (due, again, work)
        };
        if let Some(wait) = again {
            self.arm(wait);
        }
        if self.auto {
            if work {
                self.spawn_worker();
            }
            return Vec::new();
        }
        due.into_iter()
            .filter_map(|id| self.rescan(&id).map(|plan| (id, plan)))
            .collect()
    }

    fn spawn_worker(self: &Arc<Self>) {
        let me = Arc::clone(self);
        let spawned = crate::counted::thread_under(WORKER, crate::counted::token(), move || {
            me.drain();
        });
        if spawned.is_err() {
            self.state.lock().working = false;
            self.idle.notify_all();
            log::warn!(target: "ardia_app::plugins::v3", "couldn't start a hot reload");
        }
    }

    fn next_job(&self) -> Option<Job> {
        let mut state = self.state.lock();
        if !self.stopped() {
            while let Some(id) = state.baselines.pop_first() {
                if let Some(watched) = state.watched.get(&id) {
                    let (dir, epoch) = (watched.dir.clone(), watched.epoch);
                    return Some(Job::Baseline { id, dir, epoch });
                }
            }
            if std::mem::take(&mut state.rewatch) {
                return Some(Job::Rewatch);
            }
            if let Some(id) = state.queue.pop_first() {
                return Some(Job::Rescan(id));
            }
        }
        state.working = false;
        self.idle.notify_all();
        None
    }

    fn drain(&self) {
        while let Some(job) = self.next_job() {
            match job {
                Job::Baseline { id, dir, epoch } => self.baseline(&id, &dir, epoch),
                Job::Rewatch => self.rewatch(),
                Job::Rescan(id) => {
                    if let Some((epoch, plan)) = self.rescan_with_epoch(&id) {
                        self.dispatch(&id, epoch, &plan);
                    }
                }
            }
        }
    }

    fn dispatch(&self, id: &str, epoch: u64, plan: &Plan) {
        let Some(manager) = self.manager.upgrade().filter(|_| !self.stopped()) else {
            return;
        };
        let Some(outcome) = manager.apply_hot_reload_if(id, plan, || {
            self.state
                .lock()
                .watched
                .get(id)
                .is_some_and(|watched| watched.epoch == epoch)
        }) else {
            return;
        };
        match outcome {
            Ok(()) => {
                log::info!(target: "ardia_app::plugins::v3", "{id} hot-reloaded {} file(s)", plan.files.len())
            }
            Err(problem) => {
                log::warn!(target: "ardia_app::plugins::v3", "{id} didn't hot-reload: {problem}")
            }
        }
    }

    pub fn working(&self) -> bool {
        self.state.lock().working
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        if let Some(watcher) = self.watcher.lock().take() {
            watcher.stop();
        }
        let mut state = self.state.lock();
        state.watched.clear();
        state.queue.clear();
        state.baselines.clear();
        state.settle = Settle::new(QUIET, LONGEST_WAIT);
        state.armed = false;
    }
}
