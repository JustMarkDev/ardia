use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::mpsc;

use parking_lot::Mutex;
use tokio::runtime::{Builder, Handle, Runtime};
use tokio::sync::oneshot;

use crate::cancel::CancelToken;
use crate::error::{CoreError, CoreResult};

const MOST_BLOCKING_THREADS: usize = 4;

pub(crate) struct Worker {
    runtime: Mutex<Option<Runtime>>,
}

impl Worker {
    pub(crate) fn new(threads: u8) -> CoreResult<Self> {
        let runtime = Builder::new_multi_thread()
            .worker_threads(usize::from(threads.clamp(1, 4)))
            .max_blocking_threads(MOST_BLOCKING_THREADS)
            .thread_name("ardia-core")
            .build()
            .map_err(|_| CoreError::internal("runtime.start"))?;
        Ok(Self {
            runtime: Mutex::new(Some(runtime)),
        })
    }

    pub(crate) fn ensure_open(&self) -> CoreResult<()> {
        self.runtime
            .lock()
            .as_ref()
            .map(|_| ())
            .ok_or(CoreError::Closed)
    }

    fn handle(&self) -> CoreResult<Handle> {
        self.runtime
            .lock()
            .as_ref()
            .map(|runtime| runtime.handle().clone())
            .ok_or(CoreError::Closed)
    }

    pub(crate) async fn run<T, F>(&self, work: F) -> CoreResult<T>
    where
        T: Send + 'static,
        F: FnOnce() -> CoreResult<T> + Send + 'static,
    {
        let handle = self.handle()?;
        let (reply, answer) = oneshot::channel();
        handle.spawn_blocking(move || {
            let _ = reply.send(work());
        });
        answer
            .await
            .map_err(|_| CoreError::internal("worker.lost"))?
    }

    pub(crate) fn spawn(&self, work: impl FnOnce() + Send + 'static) -> bool {
        let Ok(handle) = self.handle() else {
            return false;
        };
        drop(handle.spawn_blocking(work));
        true
    }

    pub(crate) async fn run_cancellable<T, F>(
        &self,
        cancel: Option<Arc<CancelToken>>,
        work: F,
    ) -> CoreResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&CancelToken) -> CoreResult<T> + Send + 'static,
    {
        let token = cancel.unwrap_or_default();
        if token.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        let inside = Arc::clone(&token);
        let job = self.run(move || {
            if inside.is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            work(&inside)
        });
        tokio::select! {
            biased;
            () = token.cancelled() => Err(CoreError::Cancelled),
            outcome = job => match outcome {
                Ok(_) if token.is_cancelled() => Err(CoreError::Cancelled),
                other => other,
            },
        }
    }

    pub(crate) fn shut_down(&self) {
        if let Some(runtime) = self.runtime.lock().take() {
            runtime.shutdown_background();
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.shut_down();
    }
}

type Job = Box<dyn FnOnce() + Send>;

pub(crate) struct Lane {
    jobs: mpsc::Sender<Job>,
}

impl Lane {
    pub(crate) fn new(name: &str) -> CoreResult<Self> {
        let (jobs, queue) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                while let Ok(job) = queue.recv() {
                    let _ = catch_unwind(AssertUnwindSafe(job));
                }
            })
            .map_err(|_| CoreError::internal("lane.start"))?;
        Ok(Self { jobs })
    }

    pub(crate) async fn run<T, F>(&self, work: F) -> CoreResult<T>
    where
        T: Send + 'static,
        F: FnOnce() -> CoreResult<T> + Send + 'static,
    {
        let (reply, answer) = oneshot::channel();
        let job: Job = Box::new(move || {
            if reply.is_closed() {
                return;
            }
            let _ = reply.send(work());
        });
        self.jobs.send(job).map_err(|_| CoreError::Closed)?;
        answer.await.map_err(|_| CoreError::internal("lane.lost"))?
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_abandoned_lane_call_never_runs_and_frees_the_lane() {
        let lane = Arc::new(Lane::new("lane-test").unwrap());
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let holding = {
            let lane = Arc::clone(&lane);
            tokio::spawn(async move {
                lane.run(move || {
                    entered_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    Ok(())
                })
                .await
            })
        };
        tokio::task::spawn_blocking(move || entered_rx.recv().unwrap())
            .await
            .unwrap();
        let ran = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&ran);
        let mut abandoned = Box::pin(lane.run(move || {
            flag.store(true, Ordering::SeqCst);
            Ok(())
        }));
        tokio::select! {
            biased;
            _ = abandoned.as_mut() => panic!("the lane is held"),
            () = std::future::ready(()) => {}
        }
        drop(abandoned);
        release_tx.send(()).unwrap();
        holding.await.unwrap().unwrap();
        assert_eq!(lane.run(|| Ok(7)).await, Ok(7));
        assert!(!ran.load(Ordering::SeqCst));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_panicking_lane_call_fails_alone() {
        let lane = Lane::new("lane-test").unwrap();
        let failed: CoreResult<()> = lane.run(|| panic!("boom")).await;
        assert_eq!(failed, Err(CoreError::internal("lane.lost")));
        assert_eq!(lane.run(|| Ok(1)).await, Ok(1));
    }
}
