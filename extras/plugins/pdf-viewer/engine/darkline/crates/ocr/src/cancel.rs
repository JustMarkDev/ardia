use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

type Hook = Box<dyn FnOnce() + Send>;

/// Cooperative cancellation. Clone it, hand one copy to the OCR call and call
/// [`CancelToken::cancel`] on another (e.g. when the page scrolls away).
#[derive(Clone, Default)]
pub struct CancelToken {
    inner: Arc<Inner>,
}

#[derive(Default)]
struct Inner {
    cancelled: AtomicBool,
    hooks: Mutex<Vec<Hook>>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        if !self.inner.cancelled.swap(true, Ordering::SeqCst) {
            let hooks = std::mem::take(&mut *self.inner.hooks.lock().unwrap());
            for h in hooks {
                h();
            }
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::Relaxed)
    }

    /// Run `f` when the token is cancelled (immediately if it already is).
    /// Engines use this to abort native work.
    pub fn on_cancel(&self, f: impl FnOnce() + Send + 'static) {
        let mut hooks = self.inner.hooks.lock().unwrap();
        if self.is_cancelled() {
            drop(hooks);
            f();
        } else {
            hooks.push(Box::new(f));
        }
    }

    pub(crate) fn check(&self) -> Result<(), crate::OcrError> {
        if self.is_cancelled() { Err(crate::OcrError::Cancelled) } else { Ok(()) }
    }
}

impl std::fmt::Debug for CancelToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CancelToken").field("cancelled", &self.is_cancelled()).finish()
    }
}
