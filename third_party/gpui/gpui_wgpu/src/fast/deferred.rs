use std::{
    ops::Deref,
    sync::{Arc, OnceLock},
};
#[cfg(not(target_family = "wasm"))]
use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread::JoinHandle,
};

#[cfg(not(target_family = "wasm"))]
type Build<T> = Box<dyn Fn() -> T + Send + Sync>;
#[cfg(target_family = "wasm")]
type Build<T> = Box<dyn Fn() -> T>;

pub(crate) struct Deferred<T> {
    value: OnceLock<T>,
    build: Build<T>,
}

impl<T> Deferred<T> {
    pub(crate) fn new(build: Build<T>) -> Arc<Self> {
        Arc::new(Self {
            value: OnceLock::new(),
            build,
        })
    }
}

impl<T> Deref for Deferred<T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.value.get_or_init(&self.build)
    }
}

#[cfg(not(target_family = "wasm"))]
pub(crate) struct Warmup {
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

#[cfg(not(target_family = "wasm"))]
impl Warmup {
    pub(crate) fn start<T: Send + Sync + 'static>(items: Vec<Arc<Deferred<T>>>) -> Option<Self> {
        Self::spawn(items, None)
    }

    pub(crate) fn restart<T: Send + Sync + 'static>(
        self,
        items: Vec<Arc<Deferred<T>>>,
    ) -> Option<Self> {
        self.stop.store(true, Ordering::Relaxed);
        Self::spawn(items, Some(self))
    }

    fn spawn<T: Send + Sync + 'static>(
        items: Vec<Arc<Deferred<T>>>,
        previous: Option<Self>,
    ) -> Option<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let worker = std::thread::Builder::new()
            .name("gpui pipelines".into())
            .spawn({
                let stop = Arc::clone(&stop);
                move || {
                    drop(previous);
                    for item in &items {
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                        let _: &T = item;
                    }
                }
            })
            .inspect_err(|error| log::warn!("GPU pipelines build on first use: {error}"))
            .ok()?;
        Some(Self {
            stop,
            worker: Some(worker),
        })
    }
}

#[cfg(not(target_family = "wasm"))]
impl Drop for Warmup {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take()
            && worker.join().is_err()
        {
            log::error!("the GPU pipeline worker panicked");
        }
    }
}
