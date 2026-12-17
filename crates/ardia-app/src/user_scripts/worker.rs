use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::Instant;

use parking_lot::{Condvar, Mutex};

use super::snapshot::open_scripts;
use super::{Inner, Options, RETRIES, Shared, Step, watch_roots};
use crate::coordinator::AppCoordinator;
use crate::folder_watch::FolderWatcher;

impl Shared {
    pub(super) fn new(data_dir: PathBuf, options: Options) -> Self {
        Self {
            data_dir,
            options,
            inner: Mutex::new(Inner::default()),
            changed: Condvar::new(),
            #[cfg(test)]
            scripted_starts: Mutex::new(std::collections::VecDeque::new()),
            #[cfg(test)]
            manual_now: Mutex::new(None),
            #[cfg(test)]
            refused_publishes: std::sync::atomic::AtomicU32::new(0),
            #[cfg(test)]
            before_publish: Mutex::new(None),
            #[cfg(test)]
            after_publish_lock: Mutex::new(None),
            #[cfg(test)]
            after_publish: Mutex::new(None),
        }
    }

    pub(super) fn halted(&self) -> bool {
        let inner = self.inner.lock();
        inner.stopped || !inner.watching
    }

    pub(super) fn notice(&self) {
        {
            let mut inner = self.inner.lock();
            if inner.stopped || !inner.watching {
                return;
            }
            inner.dirty = true;
            inner.attempts = 0;
            inner.retry_at = None;
        }
        self.changed.notify_all();
    }

    pub(super) fn next_step(&self) -> Step {
        let mut inner = self.inner.lock();
        loop {
            if inner.stopped {
                return Step::Exit;
            }
            if !inner.watching {
                if inner.armed {
                    return Step::Watch(false);
                }
                self.changed.wait(&mut inner);
                continue;
            }
            let due = inner.retry_at;
            let ready = due.is_some_and(|at| self.now() >= at);
            if !inner.armed && (due.is_none() || ready) {
                inner.retry_at = None;
                return Step::Watch(true);
            }
            if inner.rearm {
                inner.rearm = false;
                return Step::Rearm;
            }
            if inner.armed && (inner.dirty || ready) {
                inner.dirty = false;
                inner.retry_at = None;
                inner.in_pass = true;
                return Step::Pass;
            }
            match due {
                Some(at) => self.wait_for_retry(&mut inner, at),
                None => self.changed.wait(&mut inner),
            }
        }
    }

    pub(super) fn arm_retry(&self) -> bool {
        let armed = {
            let mut inner = self.inner.lock();
            if inner.stopped || !inner.watching {
                return false;
            }
            inner.attempts += 1;
            if inner.attempts > RETRIES {
                log::warn!(
                    "[scripts] stopped retrying after {RETRIES} tries until the folder changes"
                );
                inner.retry_at = None;
                false
            } else {
                let wait = self
                    .options
                    .first_retry
                    .saturating_mul(1u32 << (inner.attempts - 1).min(16))
                    .min(self.options.max_retry);
                inner.retry_at = Some(self.now() + wait);
                true
            }
        };
        self.changed.notify_all();
        armed
    }

    pub(super) fn now(&self) -> Instant {
        #[cfg(test)]
        if let Some(now) = *self.manual_now.lock() {
            return now;
        }
        Instant::now()
    }

    fn wait_for_retry(&self, inner: &mut parking_lot::MutexGuard<'_, Inner>, at: Instant) {
        #[cfg(test)]
        if self.manual_now.lock().is_some() {
            self.changed.wait(inner);
            return;
        }
        let _ = self.changed.wait_until(inner, at);
    }

    #[cfg(test)]
    pub(super) fn advance_clock(&self, by: std::time::Duration) {
        {
            let _inner = self.inner.lock();
            let mut now = self.manual_now.lock();
            *now = Some(now.unwrap_or_else(Instant::now) + by);
        }
        self.changed.notify_all();
    }

    pub(super) fn clear_retry(&self) {
        let mut inner = self.inner.lock();
        inner.attempts = 0;
        inner.retry_at = None;
    }
}

fn start_stream(shared: &Shared, watcher: &FolderWatcher) -> bool {
    #[cfg(test)]
    {
        let scripted = shared.scripted_starts.lock().pop_front();
        if let Some(live) = scripted {
            return live;
        }
    }
    let _ = open_scripts(&shared.data_dir);
    watcher.watch(watch_roots(&shared.data_dir));
    watcher.flush();
    let live = watcher.watching();
    if !live {
        log::warn!("[scripts] the Scripts folder watcher didn't start");
    }
    live
}

pub(super) fn worker(
    shared: Arc<Shared>,
    watcher: Arc<FolderWatcher>,
    coordinator: Weak<AppCoordinator>,
) {
    let watch_folder = shared.options.watch_folder;
    loop {
        match shared.next_step() {
            Step::Exit => {
                watcher.stop();
                return;
            }
            Step::Watch(false) => {
                watcher.stop();
                let mut inner = shared.inner.lock();
                inner.stream_live = false;
                inner.armed = false;
            }
            Step::Watch(true) => {
                let live = watch_folder && start_stream(&shared, &watcher);
                shared.inner.lock().stream_live = live;
                if live || !watch_folder || !shared.arm_retry() {
                    if watch_folder && !live {
                        log::warn!(
                            "[scripts] reconciling without a folder watcher until the next wake"
                        );
                    }
                    let mut inner = shared.inner.lock();
                    inner.armed = true;
                    inner.dirty = true;
                    inner.attempts = 0;
                    inner.retry_at = None;
                }
            }
            Step::Rearm if watch_folder => {
                watcher.rearm();
                let live = start_stream(&shared, &watcher);
                let mut inner = shared.inner.lock();
                inner.stream_live = live;
                inner.dirty = true;
                if !live {
                    inner.armed = false;
                    inner.attempts = 0;
                    inner.retry_at = None;
                }
            }
            Step::Rearm => {}
            Step::Pass => {
                shared.pass(&coordinator);
                shared.inner.lock().in_pass = false;
            }
        }
    }
}
