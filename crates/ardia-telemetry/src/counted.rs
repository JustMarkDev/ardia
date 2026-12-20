use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::Consent;
use crate::counts::{CountingScope, consent_in_scope, counting_scope, counting_under};
use futures::channel::oneshot;
use parking_lot::{Condvar, Mutex};

struct Scheduled {
    due: Instant,
    seq: u64,
    job: Box<dyn FnOnce() + Send>,
}

impl PartialEq for Scheduled {
    fn eq(&self, other: &Self) -> bool {
        self.due == other.due && self.seq == other.seq
    }
}

impl Eq for Scheduled {}

impl PartialOrd for Scheduled {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Scheduled {
    fn cmp(&self, other: &Self) -> Ordering {
        (other.due, other.seq).cmp(&(self.due, self.seq))
    }
}

struct TimerState {
    queue: BinaryHeap<Scheduled>,
    next_seq: u64,
    #[cfg(test)]
    on_wait_for: Option<(Instant, std::sync::mpsc::Sender<()>)>,
    #[cfg(test)]
    stop: bool,
}

struct TimerWheel {
    state: Mutex<TimerState>,
    wake: Condvar,
}

static TIMER_WHEEL: Mutex<Option<Arc<TimerWheel>>> = Mutex::new(None);

fn get_or_start<T>(
    slot: &Mutex<Option<Arc<T>>>,
    start: impl FnOnce() -> Option<Arc<T>>,
) -> Option<Arc<T>> {
    let mut guard = slot.lock();
    if let Some(existing) = guard.as_ref() {
        return Some(Arc::clone(existing));
    }
    let started = start()?;
    *guard = Some(Arc::clone(&started));
    Some(started)
}

impl TimerWheel {
    fn start() -> Option<Arc<TimerWheel>> {
        let wheel = Arc::new(TimerWheel {
            state: Mutex::new(TimerState {
                queue: BinaryHeap::new(),
                next_seq: 0,
                #[cfg(test)]
                on_wait_for: None,
                #[cfg(test)]
                stop: false,
            }),
            wake: Condvar::new(),
        });
        let worker = Arc::clone(&wheel);
        let spawned = std::thread::Builder::new()
            .name("ardia-timers".into())
            .spawn(move || {
                loop {
                    let due_jobs = {
                        let mut state = worker.state.lock();
                        loop {
                            #[cfg(test)]
                            if state.stop {
                                return;
                            }
                            let Some(due) = state.queue.peek().map(|item| item.due) else {
                                worker.wake.wait(&mut state);
                                continue;
                            };
                            let now = Instant::now();
                            if due > now {
                                #[cfg(test)]
                                if let Some((target, tx)) = state.on_wait_for.take() {
                                    if due >= target {
                                        let _ = tx.send(());
                                    } else {
                                        state.on_wait_for = Some((target, tx));
                                    }
                                }
                                worker.wake.wait_for(&mut state, due - now);
                                continue;
                            }
                            let mut ready = Vec::new();
                            while state.queue.peek().is_some_and(|item| item.due <= now) {
                                if let Some(item) = state.queue.pop() {
                                    ready.push(item.job);
                                }
                            }
                            break ready;
                        }
                    };
                    for job in due_jobs {
                        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).is_err() {
                            log::error!("a scheduled timer panicked");
                        }
                    }
                }
            });
        match spawned {
            Ok(_) => Some(wheel),
            Err(problem) => {
                log::warn!("timer wheel didn't start: {problem}");
                None
            }
        }
    }

    fn push_at(&self, due: Instant, job: impl FnOnce() + Send + 'static) {
        let mut state = self.state.lock();
        let seq = state.next_seq;
        state.next_seq = state.next_seq.wrapping_add(1);
        state.queue.push(Scheduled {
            due,
            seq,
            job: Box::new(job),
        });
        if state.queue.peek().is_some_and(|top| top.seq == seq) {
            self.wake.notify_one();
        }
    }
}

pub fn schedule(delay: Duration, job: impl FnOnce() + Send + 'static) -> bool {
    let Some(wheel) = get_or_start(&TIMER_WHEEL, TimerWheel::start) else {
        return false;
    };
    wheel.push_at(Instant::now() + delay, job);
    true
}

pub type Token = Option<Consent>;

pub fn token() -> Token {
    consent_in_scope()
}

pub fn current_period() -> Token {
    crate::consent_now()
}

pub fn stamp() -> Option<std::sync::Arc<str>> {
    token().map(|consent| std::sync::Arc::from(consent.epoch()))
}

pub fn token_of(stamp: Option<&str>) -> Token {
    stamp.and_then(crate::Consent::from_epoch)
}

pub fn deliver_stamped(stamp: &Option<std::sync::Arc<str>>, run: &mut dyn FnMut()) {
    counting_under(token_of(stamp.as_deref()), run)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Carried(Token);

pub fn carried() -> Carried {
    Carried(token())
}

impl Carried {
    pub fn enter(&self) -> CountingScope {
        counting_scope(self.0.clone())
    }
}

#[derive(Clone, Debug)]
pub struct Counted<T> {
    item: T,
    carried: Carried,
}

impl<T> Counted<T> {
    pub fn new(item: T) -> Self {
        Self {
            item,
            carried: carried(),
        }
    }

    pub fn under(token: Token, item: T) -> Self {
        Self {
            item,
            carried: Carried(token),
        }
    }

    pub fn get(&self) -> &T {
        &self.item
    }

    pub fn get_mut(&mut self) -> &mut T {
        &mut self.item
    }

    pub fn enter(&self) -> CountingScope {
        self.carried.enter()
    }

    pub fn into_inner(self) -> T {
        self.item
    }

    pub fn run<R>(self, job: impl FnOnce(T) -> R) -> R {
        let _counting = self.carried.enter();
        job(self.item)
    }
}

pub fn utility_under(
    name: &str,
    token: Token,
    job: impl FnOnce() + Send + 'static,
) -> std::io::Result<()> {
    thread_under(name, token, ardia_platform::scheduling::background(job))
}

pub fn thread_under(
    name: &str,
    token: Token,
    job: impl FnOnce() + Send + 'static,
) -> std::io::Result<()> {
    let scope = crate::scope::Carried::here();
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || scope.run(|| counting_under(token, job)))
        .map(|_| ())
}

pub fn schedule_under(name: &str, delay: Duration, job: impl FnOnce() + Send + 'static) -> bool {
    let scope = crate::scope::Carried::here();
    let carried = carried();
    let started = schedule(delay, move || {
        scope.run(|| {
            let _counting = carried.enter();
            job();
        });
    });
    if !started {
        log::debug!("a {name} timer didn't start");
    }
    started
}

pub fn sleep_under(name: &str, delay: Duration) -> oneshot::Receiver<()> {
    let (done, wait) = oneshot::channel();
    if !schedule(delay, move || {
        let _ = done.send(());
    }) {
        log::debug!("a {name} timer didn't start");
    }
    wait
}

#[cfg(test)]
mod timer_tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use parking_lot::Mutex;

    use super::{TimerWheel, get_or_start, schedule};

    #[test]
    fn failed_timer_start_retries_and_caches_once_started() {
        let slot: Mutex<Option<Arc<usize>>> = Mutex::new(None);
        let attempts = AtomicUsize::new(0);
        assert!(
            get_or_start(&slot, || {
                attempts.fetch_add(1, Ordering::SeqCst);
                None
            })
            .is_none()
        );
        let first = get_or_start(&slot, || {
            let n = attempts.fetch_add(1, Ordering::SeqCst);
            Some(Arc::new(n))
        })
        .expect("second startup attempt should succeed");
        let second = get_or_start(&slot, || {
            attempts.fetch_add(1, Ordering::SeqCst);
            Some(Arc::new(99))
        })
        .expect("cached instance should be returned");
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn earlier_deadline_wakes_and_runs_before_later_deadline() {
        let wheel = TimerWheel::start().expect("timer wheel starts");
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        wheel.push_at(Instant::now(), move || {
            let _ = entered_tx.send(());
            let _ = release_rx.recv_timeout(Duration::from_secs(5));
        });
        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("worker should enter test gate");
        let (tx, rx) = mpsc::channel();
        let base = Instant::now();
        let tx_late = tx.clone();
        wheel.push_at(base + Duration::from_millis(40), move || {
            let _ = tx_late.send("late");
        });
        wheel.push_at(base + Duration::from_millis(10), move || {
            let _ = tx.send("early");
        });
        release_tx.send(()).expect("worker gate should release");
        let first = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("earlier timer should run first");
        let second = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("later timer should still run");
        assert_eq!([first, second], ["early", "late"]);

        let (waiting_tx, waiting_rx) = mpsc::channel();
        wheel.state.lock().on_wait_for =
            Some((Instant::now() + Duration::from_secs(30), waiting_tx));
        wheel.push_at(Instant::now() + Duration::from_secs(60), || {});
        waiting_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("worker should enter timed wait for the 60s deadline");
        let (wake_tx, wake_rx) = mpsc::channel();
        wheel.push_at(Instant::now() + Duration::from_millis(10), move || {
            let _ = wake_tx.send("woke");
        });
        assert_eq!(
            wake_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("earlier timer should wake a sleeping worker"),
            "woke"
        );
        wheel.state.lock().stop = true;
        wheel.wake.notify_one();
    }

    #[test]
    fn worker_keeps_running_after_a_timer_callback_panics() {
        let (tx, rx) = mpsc::channel();
        assert!(schedule(Duration::from_millis(5), || {
            panic!("timer callback failure");
        }));
        assert!(schedule(Duration::from_millis(30), move || {
            let _ = tx.send("recovered");
        }));
        let got = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("timer scheduled after a panic should still fire");
        assert_eq!(got, "recovered");
    }
}
