use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::thread::JoinHandle;
use std::time::Duration;

use parking_lot::Mutex;
use rusqlite::{Connection, Transaction, TransactionBehavior};

use crate::error::{StoreError, StoreResult};

type Job = Box<dyn FnOnce(&mut Connection) + Send>;
type BatchStep = Box<dyn Fn(&Transaction<'_>) -> StoreResult<()> + Send>;

enum Message {
    Run(Job),
    Batch(BatchStep),
    Flush(SyncSender<StoreResult<()>>),
    Close(SyncSender<StoreResult<()>>),
}

const FIRST_RETRY: Duration = Duration::from_millis(100);
const LONGEST_RETRY: Duration = Duration::from_secs(2);
const TRIES_ALONE: usize = 3;

pub struct Writer {
    sender: Mutex<Option<Sender<Message>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
    closed: Arc<AtomicBool>,
}

type OnError = Arc<dyn Fn(&StoreError) + Send + Sync>;

fn guarded<T>(work: impl FnOnce() -> StoreResult<T>) -> StoreResult<T> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or(Err(StoreError::Panicked))
}

fn report(on_error: &OnError, error: &StoreError) {
    let _ = catch_unwind(AssertUnwindSafe(|| on_error(error)));
}

fn commit_steps(conn: &mut Connection, steps: &[BatchStep]) -> StoreResult<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for step in steps {
        guarded(|| step(&tx))?;
    }
    tx.commit()?;
    Ok(())
}

fn commit_alone(conn: &mut Connection, step: &BatchStep) -> StoreResult<()> {
    let mut outcome = commit_steps(conn, std::slice::from_ref(step));
    for _ in 1..TRIES_ALONE {
        if !matches!(&outcome, Err(error) if error.can_never_succeed()) {
            break;
        }
        outcome = commit_steps(conn, std::slice::from_ref(step));
    }
    outcome
}

struct Pending {
    steps: Vec<BatchStep>,
    retry: Option<Duration>,
    on_error: OnError,
}

impl Pending {
    fn commit(&mut self, conn: &mut Connection) -> StoreResult<()> {
        if self.steps.is_empty() {
            return Ok(());
        }
        let outcome = match commit_steps(conn, &self.steps) {
            Ok(()) => {
                self.steps.clear();
                Ok(())
            }
            Err(error) if error.can_never_succeed() => self.commit_apart(conn),
            Err(error) => Err(error),
        };
        self.retry = outcome.is_err().then(|| {
            self.retry
                .map_or(FIRST_RETRY, |wait| (wait * 2).min(LONGEST_RETRY))
        });
        outcome
    }

    fn commit_apart(&mut self, conn: &mut Connection) -> StoreResult<()> {
        let mut steps = std::mem::take(&mut self.steps).into_iter();
        while let Some(step) = steps.next() {
            match commit_alone(conn, &step) {
                Ok(()) => {}
                Err(error) if error.can_never_succeed() => report(&self.on_error, &error),
                Err(error) => {
                    self.steps.push(step);
                    self.steps.extend(steps);
                    return Err(error);
                }
            }
        }
        Ok(())
    }
}

fn run_loop(mut conn: Connection, receiver: &Receiver<Message>, on_error: &OnError) {
    let mut pending = Pending {
        steps: Vec::new(),
        retry: None,
        on_error: Arc::clone(on_error),
    };
    loop {
        let first = match pending.retry {
            Some(wait) => match receiver.recv_timeout(wait) {
                Ok(message) => Some(message),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            },
            None => match receiver.recv() {
                Ok(message) => Some(message),
                Err(_) => break,
            },
        };
        let mut messages: Vec<Message> = first.into_iter().collect();
        messages.extend(receiver.try_iter());
        let mut closing = None;
        for message in messages {
            match message {
                Message::Batch(step) => pending.steps.push(step),
                Message::Run(job) => {
                    if let Err(error) = pending.commit(&mut conn) {
                        report(on_error, &error);
                    }
                    if catch_unwind(AssertUnwindSafe(|| job(&mut conn))).is_err() {
                        report(on_error, &StoreError::Panicked);
                    }
                }
                Message::Flush(reply) => {
                    let _ = reply.send(pending.commit(&mut conn));
                }
                Message::Close(reply) => {
                    closing = Some(reply);
                    break;
                }
            }
        }
        if let Some(reply) = closing {
            let result = pending.commit(&mut conn);
            let _ = conn.execute_batch("PRAGMA optimize");
            let closed = conn.close().map_err(|(_, error)| StoreError::from(error));
            let _ = reply.send(result.and(closed));
            return;
        }
        if let Err(error) = pending.commit(&mut conn) {
            report(on_error, &error);
        }
    }
    let _ = pending.commit(&mut conn);
}

impl Writer {
    pub(crate) fn spawn(conn: Connection, on_error: OnError) -> StoreResult<Self> {
        let (sender, receiver) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("ardia-store-writer".into())
            .spawn(move || run_loop(conn, &receiver, &on_error))?;
        Ok(Self {
            sender: Mutex::new(Some(sender)),
            thread: Mutex::new(Some(thread)),
            closed: Arc::new(AtomicBool::new(false)),
        })
    }

    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    fn send(&self, message: Message) -> StoreResult<()> {
        let guard = self.sender.lock();
        let sender = guard.as_ref().ok_or(StoreError::Closed)?;
        sender.send(message).map_err(|_| StoreError::Closed)
    }

    pub fn enqueue(
        &self,
        step: impl Fn(&Transaction<'_>) -> StoreResult<()> + Send + 'static,
    ) -> StoreResult<()> {
        self.send(Message::Batch(Box::new(step)))
    }

    pub fn post(&self, job: impl FnOnce(&mut Connection) + Send + 'static) {
        let _ = self.send(Message::Run(Box::new(job)));
    }

    pub fn call<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Connection) -> StoreResult<T> + Send + 'static,
    ) -> StoreResult<T> {
        let (reply, answer) = mpsc::sync_channel(1);
        self.send(Message::Run(Box::new(move |conn| {
            let _ = reply.send(guarded(|| work(conn)));
        })))?;
        answer.recv().map_err(|_| StoreError::Closed)?
    }

    pub fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Transaction<'_>) -> StoreResult<T> + Send + 'static,
    ) -> StoreResult<T> {
        self.call(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let value = work(&tx)?;
            tx.commit()?;
            Ok(value)
        })
    }

    pub fn flush(&self) -> StoreResult<()> {
        let (reply, answer) = mpsc::sync_channel(1);
        self.send(Message::Flush(reply))?;
        answer.recv().map_err(|_| StoreError::Closed)?
    }

    pub fn close(&self) -> StoreResult<()> {
        if self.closed.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        let (reply, answer) = mpsc::sync_channel(1);
        let sent = self.send(Message::Close(reply));
        self.sender.lock().take();
        let result = match sent {
            Ok(()) => answer
                .recv()
                .map_err(|_| StoreError::Closed)
                .and_then(|r| r),
            Err(error) => Err(error),
        };
        if let Some(thread) = self.thread.lock().take() {
            let _ = thread.join();
        }
        result
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

#[cfg(test)]
#[path = "writer_tests.rs"]
mod tests;
