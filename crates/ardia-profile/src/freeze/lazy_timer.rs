use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use super::watch::WatchBackend;
use super::watch::worker::Timer;

#[derive(Default)]
struct Pending {
    due: Option<Instant>,
    woken: bool,
}

#[derive(Default)]
pub(in crate::platform::freeze) struct LazyTimer {
    pending: Mutex<Pending>,
    ready: Condvar,
}

impl LazyTimer {
    fn pending(&self) -> MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl WatchBackend for LazyTimer {
    fn arm_timer(&self, delay_ns: u64) -> bool {
        let Some(due) = Instant::now().checked_add(Duration::from_nanos(delay_ns.max(1))) else {
            return false;
        };
        let mut pending = self.pending();
        if pending.due.is_some_and(|armed| armed <= due) {
            return true;
        }
        pending.due = Some(due);
        drop(pending);
        self.ready.notify_one();
        true
    }

    fn disarm_timer(&self) -> bool {
        false
    }

    fn wake(&self) {
        self.pending().woken = true;
        self.ready.notify_one();
    }
}

impl Timer for LazyTimer {
    fn wait(&self) -> Option<bool> {
        let mut pending = self.pending();
        loop {
            if std::mem::take(&mut pending.woken) {
                return Some(false);
            }
            pending = match pending.due {
                None => self
                    .ready
                    .wait(pending)
                    .unwrap_or_else(PoisonError::into_inner),
                Some(due) => {
                    let now = Instant::now();
                    if now >= due {
                        pending.due = None;
                        return Some(true);
                    }
                    self.ready
                        .wait_timeout(pending, due - now)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use super::*;
    use crate::freeze::watch::{MARK_NS, WatchCore};

    const MS: u64 = 1_000_000;

    #[test]
    fn an_armed_timer_fires_once_after_its_delay_and_a_wake_returns_at_once() {
        let timer = LazyTimer::default();
        timer.wake();
        assert_eq!(timer.wait(), Some(false));
        let armed = Instant::now();
        assert!(timer.arm_timer(20 * MS));
        assert_eq!(timer.wait(), Some(true));
        assert!(armed.elapsed() >= Duration::from_millis(20));
        timer.wake();
        assert_eq!(timer.wait(), Some(false));
    }

    #[test]
    fn a_later_arm_keeps_the_sooner_deadline_and_disarming_leaves_it_to_fire() {
        let timer = LazyTimer::default();
        assert!(timer.arm_timer(10 * MS));
        assert!(timer.arm_timer(10_000 * MS));
        assert!(!timer.disarm_timer());
        let armed = Instant::now();
        assert_eq!(timer.wait(), Some(true));
        assert!(armed.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn many_short_turns_cost_the_watcher_one_wakeup_per_mark_not_one_per_turn() {
        let core = WatchCore::new();
        let stopping = AtomicBool::new(false);
        let timer = Arc::new(LazyTimer::default());
        let start = 1_000 * MS;
        for turn in 0..50 {
            let at = start + turn * MS;
            core.busy_began(at, at, &stopping, Some(timer.as_ref()), None);
            assert!(core.is_armed());
            core.busy_ended(Some(timer.as_ref()));
        }
        let pending = timer.pending();
        assert!(!pending.woken);
        let due = pending.due.expect("one deadline for every turn");
        assert!(due <= Instant::now() + Duration::from_nanos(MARK_NS));
    }

    #[test]
    fn stopping_wakes_a_waiting_watcher() {
        let timer = Arc::new(LazyTimer::default());
        let waiting = Arc::clone(&timer);
        let watcher = std::thread::spawn(move || waiting.wait());
        timer.wake();
        assert_eq!(watcher.join().expect("watcher"), Some(false));
    }
}
