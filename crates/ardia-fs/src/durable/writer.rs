use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use super::plan::{Finished, Ledger};
use super::{Options, Validate};

#[cfg(test)]
mod retry_tests;

pub(crate) const RETRY_AFTER: Duration = Duration::from_secs(1);
pub(crate) const LONGEST_RETRY: Duration = Duration::from_secs(30);
pub(crate) const REFUSALS_BEFORE_QUIT: u32 = 3;

fn retry_after(refusals: u32) -> Duration {
    RETRY_AFTER
        .saturating_mul(1 << refusals.saturating_sub(1).min(5))
        .min(LONGEST_RETRY)
}

fn out_of_space(problem: &io::Error) -> bool {
    matches!(
        problem.kind(),
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
    )
}

pub(crate) type WriteFn = fn(&Path, &[u8], Options) -> io::Result<()>;

struct Entry {
    ledger: Ledger,
    bytes: Arc<[u8]>,
    options: Options,
    unless_valid: Option<Validate>,
    retry_at: Option<Instant>,
    refusals: u32,
    out_of_space: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Saved,
    Refused,
    StillWriting,
}

#[derive(Default)]
struct Queue {
    entries: HashMap<PathBuf, Entry>,
    ended: Vec<PathBuf>,
    worker: bool,
    closed: bool,
}

struct Inner {
    queue: Mutex<Queue>,
    wake: Condvar,
    settled: Condvar,
    write: WriteFn,
    threads: bool,
}

pub(crate) struct Writer {
    inner: Arc<Inner>,
}

struct Job {
    path: PathBuf,
    ticket: u64,
    bytes: Arc<[u8]>,
    options: Options,
    unless_valid: Option<Validate>,
}

fn lock(inner: &Inner) -> MutexGuard<'_, Queue> {
    inner.queue.lock().unwrap_or_else(PoisonError::into_inner)
}

fn is_ended(ended: &[PathBuf], path: &Path) -> bool {
    ended.iter().any(|folder| path.starts_with(folder))
}

fn next_retry(queue: &Queue) -> Option<Instant> {
    queue
        .entries
        .iter()
        .filter(|(path, _)| !is_ended(&queue.ended, path))
        .filter_map(|(_, entry)| entry.retry_at)
        .min()
}

fn next_job(queue: &mut Queue, now: Instant) -> Option<Job> {
    let ended = &queue.ended;
    queue.entries.iter_mut().find_map(|(path, entry)| {
        if entry.retry_at.is_some_and(|at| at > now) || is_ended(ended, path) {
            return None;
        }
        let ticket = entry.ledger.take()?;
        Some(Job {
            path: path.clone(),
            ticket,
            bytes: Arc::clone(&entry.bytes),
            options: entry.options,
            unless_valid: entry.unless_valid,
        })
    })
}

fn finish(queue: &mut Queue, job: &Job, outcome: io::Result<()>, now: Instant) {
    let Some(entry) = queue.entries.get_mut(&job.path) else {
        return;
    };
    match &outcome {
        Ok(()) => entry.refusals = 0,
        Err(_) => entry.refusals = entry.refusals.saturating_add(1),
    }
    entry.out_of_space = outcome.as_ref().is_err_and(out_of_space);
    if entry.ledger.finish(job.ticket, outcome.is_ok()) == Finished::Retry {
        entry.retry_at = Some(now + retry_after(entry.refusals));
    }
    if entry.ledger.settled() {
        queue.entries.remove(&job.path);
    }
    if outcome.is_ok() {
        for entry in queue.entries.values_mut().filter(|e| e.out_of_space) {
            entry.retry_at = None;
        }
    }
}

fn still_broken(path: &Path, valid: Validate) -> bool {
    match super::read_bounded(path, super::MAX_BACKUP_CHECK_BYTES) {
        Ok(Some(bytes)) => !valid(&bytes),
        Ok(None) => false,
        Err(_) => true,
    }
}

fn run_job(inner: &Inner, job: &Job) -> io::Result<()> {
    if let Some(valid) = job.unless_valid
        && !still_broken(&job.path, valid)
    {
        return super::sync_folder(super::folder_of(&job.path));
    }
    (inner.write)(&job.path, &job.bytes, job.options)
}

fn work(inner: &Inner) {
    let mut queue = lock(inner);
    loop {
        if let Some(job) = next_job(&mut queue, Instant::now()) {
            drop(queue);
            let outcome = run_job(inner, &job);
            queue = lock(inner);
            finish(&mut queue, &job, outcome, Instant::now());
            inner.settled.notify_all();
            continue;
        }
        if queue.closed && queue.entries.is_empty() {
            queue.worker = false;
            return;
        }
        queue = match next_retry(&queue) {
            Some(at) => {
                let wait = at.saturating_duration_since(Instant::now());
                inner
                    .wake
                    .wait_timeout(queue, wait)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0
            }
            None => inner
                .wake
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner),
        };
    }
}

fn run_one_inline(inner: &Inner) -> bool {
    let mut queue = lock(inner);
    let Some(job) = next_job(&mut queue, Instant::now()) else {
        return false;
    };
    drop(queue);
    let outcome = run_job(inner, &job);
    queue = lock(inner);
    finish(&mut queue, &job, outcome, Instant::now());
    drop(queue);
    inner.settled.notify_all();
    true
}

fn run_inline(inner: &Inner) {
    let mut queue = lock(inner);
    while let Some(job) = next_job(&mut queue, Instant::now()) {
        drop(queue);
        let outcome = run_job(inner, &job);
        queue = lock(inner);
        finish(&mut queue, &job, outcome, Instant::now());
    }
    inner.settled.notify_all();
}

impl Writer {
    pub(crate) fn new(write: WriteFn) -> Writer {
        Writer::with_threads(write, true)
    }

    pub(crate) fn with_threads(write: WriteFn, threads: bool) -> Writer {
        Writer {
            inner: Arc::new(Inner {
                queue: Mutex::new(Queue::default()),
                wake: Condvar::new(),
                settled: Condvar::new(),
                write,
                threads,
            }),
        }
    }

    fn ensure_worker(&self, queue: &mut Queue) -> bool {
        queue.worker || {
            let worker = Arc::clone(&self.inner);
            let started = self.inner.threads
                && std::thread::Builder::new()
                    .name("ardia-durable-save".into())
                    .spawn(move || work(&worker))
                    .is_ok();
            queue.worker = started;
            started
        }
    }

    pub(crate) fn submit(&self, path: PathBuf, bytes: Arc<[u8]>, options: Options) -> u64 {
        self.submit_unless(path, bytes, options, None)
    }

    pub(crate) fn submit_unless(
        &self,
        path: PathBuf,
        bytes: Arc<[u8]>,
        options: Options,
        unless_valid: Option<Validate>,
    ) -> u64 {
        let mut queue = lock(&self.inner);
        if unless_valid.is_some() && queue.entries.contains_key(&path) {
            return 0;
        }
        let entry = queue.entries.entry(path).or_insert_with(|| Entry {
            ledger: Ledger::default(),
            bytes: Arc::clone(&bytes),
            options,
            unless_valid,
            retry_at: None,
            refusals: 0,
            out_of_space: false,
        });
        let ticket = entry.ledger.submit();
        entry.bytes = bytes;
        entry.options = options;
        entry.unless_valid = unless_valid;
        entry.retry_at = None;
        let spawned = self.ensure_worker(&mut queue);
        drop(queue);
        if spawned {
            self.inner.wake.notify_all();
        } else {
            run_inline(&self.inner);
        }
        ticket
    }

    pub(crate) fn is_pending(&self, path: &Path) -> bool {
        lock(&self.inner).entries.contains_key(path)
    }

    pub(crate) fn flush(&self, timeout: Duration) -> bool {
        self.flush_owed(Instant::now() + timeout, &|_| true, None)
    }

    pub(crate) fn flush_path(&self, path: &Path, timeout: Duration) -> bool {
        self.flush_owed(Instant::now() + timeout, &|owed| owed == path, None)
    }

    pub(crate) fn try_now(&self) {
        for entry in lock(&self.inner).entries.values_mut() {
            entry.retry_at = None;
        }
        self.inner.wake.notify_all();
    }

    pub(crate) fn end_folder_by(&self, folder: &Path, deadline: Instant) -> Ended {
        let inside = |path: &Path| path.starts_with(folder);
        self.flush_owed(deadline, &inside, Some(REFUSALS_BEFORE_QUIT));
        let mut queue = lock(&self.inner);
        queue.ended.push(folder.to_path_buf());
        loop {
            let mut owed = queue
                .entries
                .iter()
                .filter(|(path, _)| inside(path))
                .peekable();
            if owed.peek().is_none() {
                return Ended::Saved;
            }
            if !owed.any(|(_, entry)| entry.ledger.writing()) {
                return Ended::Refused;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ended::StillWriting;
            }
            queue = self
                .inner
                .settled
                .wait_timeout(queue, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    fn flush_owed(
        &self,
        deadline: Instant,
        wanted: &dyn Fn(&Path) -> bool,
        refusals_allowed: Option<u32>,
    ) -> bool {
        let mut queue = lock(&self.inner);
        let owed = |queue: &Queue| queue.entries.keys().any(|path| wanted(path));
        let retry_now = |queue: &mut Queue| {
            for (path, entry) in &mut queue.entries {
                if wanted(path) {
                    entry.retry_at = None;
                }
            }
        };
        retry_now(&mut queue);
        for (path, entry) in &mut queue.entries {
            if wanted(path) {
                entry.refusals = 0;
            }
        }
        loop {
            if !owed(&queue) {
                return true;
            }
            if refusals_allowed.is_some_and(|most| {
                queue
                    .entries
                    .iter()
                    .all(|(path, entry)| !wanted(path) || entry.refusals >= most)
            }) {
                return false;
            }
            if Instant::now() >= deadline {
                return false;
            }
            if !self.ensure_worker(&mut queue) {
                retry_now(&mut queue);
                drop(queue);
                let ran = run_one_inline(&self.inner);
                queue = lock(&self.inner);
                if ran {
                    continue;
                }
            }
            self.inner.wake.notify_all();
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let wait = if queue.worker {
                deadline - now
            } else {
                (deadline - now).min(RETRY_AFTER)
            };
            queue = self
                .inner
                .settled
                .wait_timeout(queue, wait)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        lock(&self.inner).closed = true;
        self.inner.wake.notify_all();
    }
}

fn global() -> &'static Writer {
    static GLOBAL: OnceLock<Writer> = OnceLock::new();
    GLOBAL.get_or_init(|| Writer::new(super::replace_durably))
}

pub fn save_later(path: PathBuf, bytes: Vec<u8>, options: Options) {
    global().submit(path, bytes.into(), options);
}

pub fn restore_later(path: PathBuf, bytes: Vec<u8>, options: Options, unless_valid: Validate) {
    global().submit_unless(path, bytes.into(), options, Some(unless_valid));
}

pub fn is_pending(path: &Path) -> bool {
    global().is_pending(path)
}

pub fn try_now() {
    global().try_now()
}

pub fn end_folder_by(folder: &Path, deadline: Instant) -> Ended {
    global().end_folder_by(folder, deadline)
}

pub fn flush(timeout: Duration) -> bool {
    global().flush(timeout)
}

pub fn flush_path(path: &Path, timeout: Duration) -> bool {
    global().flush_path(path, timeout)
}
