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

pub struct Writer {
    sender: Mutex<Option<Sender<Message>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
    closed: Arc<AtomicBool>,
}

struct Pending {
    steps: Vec<BatchStep>,
    retry: Option<Duration>,
    last_error: Option<StoreError>,
}

impl Pending {
    fn commit(&mut self, conn: &mut Connection) -> StoreResult<()> {
        if self.steps.is_empty() {
            return Ok(());
        }
        let outcome: StoreResult<()> = (|| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            for step in &self.steps {
                step(&tx)?;
            }
            tx.commit()?;
            Ok(())
        })();
        match outcome {
            Ok(()) => {
                self.steps.clear();
                self.retry = None;
                self.last_error = None;
                Ok(())
            }
            Err(error) => {
                let next = self
                    .retry
                    .map_or(FIRST_RETRY, |wait| (wait * 2).min(LONGEST_RETRY));
                self.retry = Some(next);
                self.last_error = Some(error.clone());
                Err(error)
            }
        }
    }
}

fn run_loop(
    mut conn: Connection,
    receiver: &Receiver<Message>,
    on_error: &Arc<dyn Fn(&StoreError) + Send + Sync>,
) {
    let mut pending = Pending {
        steps: Vec::new(),
        retry: None,
        last_error: None,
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
                        on_error(&error);
                    }
                    job(&mut conn);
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
            on_error(&error);
        }
    }
    let _ = pending.commit(&mut conn);
}

impl Writer {
    pub(crate) fn spawn(
        conn: Connection,
        on_error: Arc<dyn Fn(&StoreError) + Send + Sync>,
    ) -> StoreResult<Self> {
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
            let _ = reply.send(work(conn));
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
