use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread::Thread;
use std::time::Duration;

use super::{
    Armed, BACKEND, BUSY_SINCE_NS, CORE, SAMPLING, Sampler, TURNED_FOR_NS, WATCHDOG, Wait,
    WatchBackend, active_backend, disarm, fallback_rest, turn,
};
use crate::record::now_ns;

pub(in crate::platform::freeze) trait Timer: WatchBackend {
    fn wait(&self) -> Option<bool>;
}

fn attach_watchdog(watchdog: Thread, timer: Option<Arc<dyn WatchBackend>>) {
    let _ = WATCHDOG.set(watchdog);
    if let Some(timer) = timer {
        let _ = BACKEND.set(timer);
    }
    CORE.mark_awake();
    SAMPLING.store(true, Ordering::Release);
    if let Some(backend) = active_backend() {
        backend.wake();
    } else if let Some(thread) = WATCHDOG.get() {
        thread.unpark();
    }
}

fn arm_wait(delay_ns: u64, timer: &dyn WatchBackend) -> Armed {
    CORE.arm_wait(
        delay_ns,
        TURNED_FOR_NS.load(Ordering::SeqCst),
        &BUSY_SINCE_NS,
        &crate::STOPPING,
        timer,
    )
}

const FAILED_WAIT_RETRY: Duration = Duration::from_millis(100);

fn retry_after_failed_wait(wait: Duration) {
    if !crate::STOPPING.load(Ordering::Acquire) {
        std::thread::park_timeout(wait.min(FAILED_WAIT_RETRY));
    }
}

fn watch(main: &mut impl Sampler, timer: Option<&impl Timer>) {
    while !crate::STOPPING.load(Ordering::Acquire) {
        match turn(now_ns(), main) {
            Wait::Until(at) => {
                let delay = at.saturating_sub(now_ns());
                if delay == 0 {
                    continue;
                }
                if let Some(timer) = timer {
                    match arm_wait(delay, timer) {
                        Armed::Waiting => {
                            if timer.wait().is_none() {
                                retry_after_failed_wait(Duration::from_nanos(delay));
                            }
                            CORE.mark_awake();
                        }
                        Armed::Stale => {}
                        Armed::Failed => {
                            if !crate::STOPPING.load(Ordering::Acquire) {
                                std::thread::park_timeout(fallback_rest(delay));
                            }
                        }
                    }
                } else {
                    std::thread::park_timeout(fallback_rest(delay));
                }
            }
            Wait::Idle(done) => {
                if !disarm(done) {
                    if let Some(timer) = timer {
                        if timer.wait().is_none() {
                            retry_after_failed_wait(FAILED_WAIT_RETRY);
                        }
                        CORE.mark_awake();
                    } else {
                        std::thread::park();
                    }
                }
            }
        }
    }
}

pub(in crate::platform::freeze) fn spawn(
    mut main: impl Sampler + Send + 'static,
    timer: Option<impl Timer + 'static>,
) -> bool {
    let timer = timer.map(Arc::new);
    let thread_timer = timer.clone();
    let spawned = std::thread::Builder::new()
        .name("ardia-freeze-watch".into())
        .spawn(ardia_platform::scheduling::background(move || {
            watch(&mut main, thread_timer.as_deref())
        }));
    match spawned {
        Ok(handle) => {
            attach_watchdog(
                handle.thread().clone(),
                timer.map(|timer| timer as Arc<dyn WatchBackend>),
            );
            true
        }
        Err(problem) => {
            drop(timer);
            log::warn!("freezes can't be sampled: {problem}");
            false
        }
    }
}
