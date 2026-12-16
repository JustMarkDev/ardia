#[cfg(any(windows, test))]
use std::collections::{HashSet, VecDeque};
#[cfg(any(windows, test))]
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::vault::Ubiquity;

#[cfg(any(windows, test))]
type HydrateFn = Arc<dyn Fn(&Path) + Send + Sync>;

#[cfg(any(windows, test))]
#[derive(Default)]
struct HydrationState {
    in_flight: HashSet<PathBuf>,
    pending: VecDeque<PathBuf>,
    queued: HashSet<PathBuf>,
    watermark: Option<PathBuf>,
    wave_max: Option<PathBuf>,
}

#[cfg(any(windows, test))]
struct HydrationQueue {
    max_workers: usize,
    max_queued: usize,
    state: parking_lot::Mutex<HydrationState>,
}

#[cfg(any(windows, test))]
impl HydrationQueue {
    fn new(max_workers: usize, max_queued: usize) -> Arc<Self> {
        Arc::new(Self {
            max_workers,
            max_queued,
            state: parking_lot::Mutex::new(HydrationState::default()),
        })
    }

    fn enqueue(self: &Arc<Self>, target: PathBuf, hydrate: HydrateFn) {
        let should_run = {
            let mut state = self.state.lock();
            if state.in_flight.contains(&target) || state.queued.contains(&target) {
                return;
            }
            if state.in_flight.len() >= self.max_workers {
                if state.pending.len() < self.max_queued {
                    if state.queued.insert(target.clone()) {
                        state.pending.push_back(target);
                    }
                } else if let Some(mark) = state.watermark.as_ref()
                    && target > *mark
                    && let Some(pos) = state.pending.iter().position(|queued| queued <= mark)
                    && let Some(evicted) = state.pending.remove(pos)
                {
                    state.queued.remove(&evicted);
                    if state.queued.insert(target.clone()) {
                        state.pending.push_back(target);
                    }
                }
                return;
            }
            state.in_flight.insert(target.clone())
        };
        if should_run {
            self.spawn_one(target, hydrate);
        }
    }

    fn finish(self: &Arc<Self>, done: &Path, hydrate: HydrateFn) {
        let next = {
            let mut state = self.state.lock();
            state.in_flight.remove(done);
            if state
                .wave_max
                .as_ref()
                .is_none_or(|max| done > max.as_path())
            {
                state.wave_max = Some(done.to_path_buf());
            }
            let next = state.pending.pop_front().inspect(|path| {
                state.queued.remove(path);
                state.in_flight.insert(path.clone());
            });
            if next.is_none() && state.in_flight.is_empty() {
                state.watermark = state.wave_max.take();
            }
            next
        };
        if let Some(path) = next {
            self.spawn_one(path, hydrate);
        }
    }

    fn spawn_one(self: &Arc<Self>, target: PathBuf, hydrate: HydrateFn) {
        let queue = Arc::clone(self);
        let rollback = target.clone();
        let spawned = std::thread::Builder::new()
            .name("ardia-sync-hydrate".into())
            .spawn(move || {
                struct Release {
                    queue: Arc<HydrationQueue>,
                    path: PathBuf,
                    hydrate: HydrateFn,
                }
                impl Drop for Release {
                    fn drop(&mut self) {
                        self.queue.finish(&self.path, Arc::clone(&self.hydrate));
                    }
                }
                let release = Release {
                    queue,
                    path: target,
                    hydrate,
                };
                (release.hydrate)(&release.path);
            });
        if spawned.is_err() {
            let mut state = self.state.lock();
            state.in_flight.remove(&rollback);
            if state.in_flight.is_empty() {
                state.pending.clear();
                state.queued.clear();
                if let Some(max) = state.wave_max.take() {
                    state.watermark = Some(max);
                }
            }
        }
    }
}

#[cfg(windows)]
struct WindowsCloudFolders {
    queue: Arc<HydrationQueue>,
    hydrate: HydrateFn,
}

#[cfg(windows)]
impl WindowsCloudFolders {
    const MAX_CONCURRENT_HYDRATIONS: usize = 4;
    const MAX_QUEUED_HYDRATIONS: usize = 512;

    fn new() -> Self {
        Self {
            queue: HydrationQueue::new(
                Self::MAX_CONCURRENT_HYDRATIONS,
                Self::MAX_QUEUED_HYDRATIONS,
            ),
            hydrate: Arc::new(|target| {
                let _ = ardia_fs::beneath_windows::hydrate_cloud_placeholder(target);
            }),
        }
    }
}

#[cfg(windows)]
impl Ubiquity for WindowsCloudFolders {
    fn downloading(&self, path: &std::path::Path) -> bool {
        ardia_fs::beneath_windows::is_cloud_placeholder(path)
    }

    fn start_download(&self, path: &std::path::Path) {
        self.queue
            .enqueue(path.to_path_buf(), Arc::clone(&self.hydrate));
    }
}

pub fn ubiquity() -> Arc<dyn Ubiquity> {
    #[cfg(target_os = "macos")]
    {
        Arc::new(crate::vault::ICloudFolders)
    }
    #[cfg(windows)]
    {
        Arc::new(WindowsCloudFolders::new())
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        Arc::new(crate::vault::PlainFolders)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use super::{HydrateFn, HydrationQueue};

    fn wait_drained(queue: &HydrationQueue, deadline: Instant) {
        while Instant::now() < deadline {
            let empty = {
                let guard = queue.state.lock();
                guard.in_flight.is_empty() && guard.pending.is_empty() && guard.queued.is_empty()
            };
            if empty {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn queued_placeholders_drain_in_order_without_starving_past_worker_cap() {
        let queue = HydrationQueue::new(2, 16);
        let seen = Arc::new(parking_lot::Mutex::new(Vec::<PathBuf>::new()));
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new((parking_lot::Mutex::new(false), parking_lot::Condvar::new()));

        let seen_ref = Arc::clone(&seen);
        let active_ref = Arc::clone(&active);
        let peak_ref = Arc::clone(&peak);
        let gate_ref = Arc::clone(&gate);
        let hydrate: HydrateFn = Arc::new(move |target| {
            let now = active_ref.fetch_add(1, Ordering::SeqCst) + 1;
            peak_ref.fetch_max(now, Ordering::SeqCst);
            let mut open = gate_ref.0.lock();
            if !*open {
                let _ = gate_ref.1.wait_for(&mut open, Duration::from_secs(5));
            }
            drop(open);
            seen_ref.lock().push(target.to_path_buf());
            active_ref.fetch_sub(1, Ordering::SeqCst);
        });

        for idx in 0..6 {
            let path = PathBuf::from(format!("placeholder-{idx}.nns"));
            queue.enqueue(path.clone(), Arc::clone(&hydrate));
            queue.enqueue(path, Arc::clone(&hydrate));
        }
        *gate.0.lock() = true;
        gate.1.notify_all();

        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && seen.lock().len() < 6 {
            std::thread::sleep(Duration::from_millis(5));
        }
        wait_drained(&queue, deadline);
        assert_eq!(seen.lock().len(), 6);
        assert!(peak.load(Ordering::SeqCst) <= 2);
        let guard = queue.state.lock();
        assert!(guard.in_flight.is_empty() && guard.pending.is_empty() && guard.queued.is_empty());
    }

    #[test]
    fn saturated_queue_rotates_past_earlier_placeholders_across_scans() {
        let queue = HydrationQueue::new(2, 2);
        let attempted = Arc::new(parking_lot::Mutex::new(HashSet::<PathBuf>::new()));
        let gate = Arc::new((parking_lot::Mutex::new(false), parking_lot::Condvar::new()));

        let attempted_ref = Arc::clone(&attempted);
        let gate_ref = Arc::clone(&gate);
        let hydrate: HydrateFn = Arc::new(move |target| {
            let mut open = gate_ref.0.lock();
            if !*open {
                let _ = gate_ref.1.wait_for(&mut open, Duration::from_secs(5));
            }
            drop(open);
            attempted_ref.lock().insert(target.to_path_buf());
        });

        let paths: Vec<PathBuf> = (0..6)
            .map(|idx| PathBuf::from(format!("placeholder-{idx}.nns")))
            .collect();
        for _ in 0..2 {
            *gate.0.lock() = false;
            for path in &paths {
                queue.enqueue(path.clone(), Arc::clone(&hydrate));
            }
            *gate.0.lock() = true;
            gate.1.notify_all();
            wait_drained(&queue, Instant::now() + Duration::from_secs(5));
        }

        assert_eq!(attempted.lock().len(), 6);
    }
}
