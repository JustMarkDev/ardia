use crate::delta::Delta;
use crate::error::{Result, StorageError};
use crate::mailbox::{Full, Mailbox};
use crate::platform::{self, Priority};
use crate::store::Store;
use parking_lot::{Condvar, Mutex};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const DEFAULT_CAPACITY: usize = 16_384;
const GIVE_UP_AFTER: u32 = 3;
const BACKOFF_FLOOR: Duration = Duration::from_millis(25);
const BACKOFF_CEILING: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendError {
    Full { pending: usize },
    Stopped(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActorStats {
    pub applied_seq: u64,
    pub last_seq: u64,
    pub pending: usize,
    pub batches: u64,
    pub failures: u32,
    pub priority: Option<Priority>,
    pub needs_checkpoint: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShutdownReport {
    pub applied_seq: u64,
    pub batches: u64,
}

struct Inbox {
    mailbox: Mailbox<Delta>,
    applied: u64,
    shutdown: bool,
    stopped: Option<String>,
    failures: u32,
    batches: u64,
    priority: Option<Priority>,
}

struct Shared {
    inbox: Mutex<Inbox>,
    wake: Condvar,
    progress: Condvar,
}

pub struct StorageActor {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<Result<()>>>,
}

impl StorageActor {
    pub fn spawn(store: Store) -> Result<StorageActor> {
        StorageActor::spawn_with_capacity(store, DEFAULT_CAPACITY)
    }

    pub fn spawn_with_capacity(store: Store, capacity: usize) -> Result<StorageActor> {
        let applied = store.applied_seq()?;
        let shared = Arc::new(Shared {
            inbox: Mutex::new(Inbox {
                mailbox: Mailbox::new(applied, capacity),
                applied,
                shutdown: false,
                stopped: None,
                failures: 0,
                batches: 0,
                priority: None,
            }),
            wake: Condvar::new(),
            progress: Condvar::new(),
        });
        let writer = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("ardia-storage-writer".to_owned())
            .spawn(move || run(&writer, store))
            .map_err(|e| StorageError::io("ardia-storage-writer", e))?;
        Ok(StorageActor {
            shared,
            thread: Some(thread),
        })
    }

    pub fn send(&self, delta: Delta) -> std::result::Result<u64, SendError> {
        let mut inbox = self.shared.inbox.lock();
        if let Some(reason) = &inbox.stopped {
            return Err(SendError::Stopped(reason.clone()));
        }
        if inbox.shutdown {
            return Err(SendError::Stopped("shutting down".to_owned()));
        }
        let seq = inbox
            .mailbox
            .push(delta)
            .map_err(|Full { pending }| SendError::Full { pending })?;
        drop(inbox);
        self.shared.wake.notify_one();
        Ok(seq)
    }

    pub fn stats(&self) -> ActorStats {
        let inbox = self.shared.inbox.lock();
        ActorStats {
            applied_seq: inbox.applied,
            last_seq: inbox.mailbox.last_seq(),
            pending: inbox.mailbox.held(),
            batches: inbox.batches,
            failures: inbox.failures,
            priority: inbox.priority,
            needs_checkpoint: inbox.mailbox.starved(),
        }
    }

    pub fn flush(&self, timeout: Duration) -> Result<u64> {
        let deadline = Instant::now() + timeout;
        let mut inbox = self.shared.inbox.lock();
        let target = inbox.mailbox.last_seq();
        while inbox.applied < target {
            if let Some(reason) = &inbox.stopped {
                return Err(StorageError::WriterStopped(reason.clone()));
            }
            if self
                .shared
                .progress
                .wait_until(&mut inbox, deadline)
                .timed_out()
                && inbox.applied < target
            {
                return Err(StorageError::FlushTimeout);
            }
        }
        Ok(inbox.applied)
    }

    pub fn shutdown(mut self) -> Result<ShutdownReport> {
        self.stop()
    }

    fn stop(&mut self) -> Result<ShutdownReport> {
        {
            let mut inbox = self.shared.inbox.lock();
            inbox.shutdown = true;
        }
        self.shared.wake.notify_all();
        let outcome = match self.thread.take() {
            Some(thread) => thread
                .join()
                .unwrap_or_else(|_| Err(StorageError::WriterStopped("writer panicked".to_owned()))),
            None => Ok(()),
        };
        let inbox = self.shared.inbox.lock();
        outcome.map(|()| ShutdownReport {
            applied_seq: inbox.applied,
            batches: inbox.batches,
        })
    }
}

impl Drop for StorageActor {
    fn drop(&mut self) {
        if self.thread.is_some() {
            let _ = self.stop();
        }
    }
}

fn run(shared: &Shared, mut store: Store) -> Result<()> {
    let priority = platform::lower_current_thread();
    shared.inbox.lock().priority = Some(priority);
    loop {
        let batch = {
            let mut inbox = shared.inbox.lock();
            loop {
                if !inbox.mailbox.is_empty() {
                    break inbox.mailbox.drain();
                }
                if inbox.shutdown {
                    drop(inbox);
                    return store.checkpoint();
                }
                shared.wake.wait(&mut inbox);
            }
        };
        match store.apply_batch(&batch) {
            Ok(report) => {
                let mut inbox = shared.inbox.lock();
                inbox.mailbox.settle();
                inbox.applied = report.applied_seq;
                inbox.failures = 0;
                inbox.batches += 1;
                drop(inbox);
                shared.progress.notify_all();
            }
            Err(error) => {
                let mut inbox = shared.inbox.lock();
                inbox.mailbox.restore(batch);
                inbox.failures += 1;
                if inbox.shutdown && inbox.failures >= GIVE_UP_AFTER {
                    inbox.stopped = Some(error.to_string());
                    drop(inbox);
                    shared.progress.notify_all();
                    return Err(error);
                }
                let wait = backoff(inbox.failures);
                shared.wake.wait_for(&mut inbox, wait);
            }
        }
    }
}

fn backoff(failures: u32) -> Duration {
    let factor = 1u32 << failures.min(7);
    (BACKOFF_FLOOR * factor).min(BACKOFF_CEILING)
}
