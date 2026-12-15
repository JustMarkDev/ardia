use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use parking_lot::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallOutcome {
    Proceed,
    Reject,
}

pub(super) type InstallCallback = Box<dyn FnOnce(InstallOutcome) + Send>;

pub(super) struct PendingSlot {
    cancelled: AtomicBool,
    callback: Mutex<Option<InstallCallback>>,
    hold_ran_out_for: OnceLock<String>,
}

impl PendingSlot {
    pub(super) fn new(callback: InstallCallback) -> Self {
        Self {
            cancelled: AtomicBool::new(false),
            callback: Mutex::new(Some(callback)),
            hold_ran_out_for: OnceLock::new(),
        }
    }

    pub(super) fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    pub(super) fn mark_hold_ran_out(&self, version: &str) {
        let _ = self.hold_ran_out_for.set(version.to_owned());
    }

    pub(super) fn holds_install_of(&self, version: &str) -> bool {
        self.hold_ran_out_for
            .get()
            .is_some_and(|held| held == version)
            && self.is_waiting()
    }

    pub(super) fn is_waiting(&self) -> bool {
        !self.is_cancelled() && self.callback.lock().is_some()
    }

    pub(super) fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        let dropped = self.callback.lock().take();
        drop(dropped);
    }

    pub(super) fn reject(&self) {
        let callback = if self.is_cancelled() {
            None
        } else {
            self.callback.lock().take()
        };
        if let Some(run) = callback {
            run(InstallOutcome::Reject);
        }
    }

    pub(super) fn take_to_proceed(&self) -> Option<InstallCallback> {
        if self.is_cancelled() {
            return None;
        }
        self.callback.lock().take()
    }

    pub(super) fn take_for_reject(&self) -> Option<InstallCallback> {
        if self.is_cancelled() {
            return None;
        }
        self.callback.lock().take()
    }

    #[cfg(test)]
    pub(super) fn fire(&self, outcome: InstallOutcome) {
        if self.is_cancelled() {
            return;
        }
        let Some(run) = self.callback.lock().take() else {
            return;
        };
        if self.is_cancelled() {
            return;
        }
        run(outcome);
    }
}

#[derive(Clone, Default)]
pub struct InstallHold(pub(super) Option<Arc<PendingSlot>>);

impl InstallHold {
    pub fn cancel(&self) {
        if let Some(slot) = &self.0 {
            slot.cancel();
        }
    }

    pub fn reject(&self) {
        if let Some(slot) = &self.0 {
            slot.reject();
        }
    }
}

#[derive(Clone, Default)]
pub struct PendingInstall(pub(super) Arc<Mutex<Option<InstallHold>>>);

impl PendingInstall {
    pub fn replace(&self, next: Option<InstallHold>) {
        let previous = std::mem::replace(&mut *self.0.lock(), next);
        if let Some(previous) = previous {
            previous.cancel();
        }
    }

    pub fn clear(&self) {
        self.replace(None);
    }

    pub fn reject(&self) {
        let previous = self.0.lock().take();
        if let Some(previous) = previous {
            previous.reject();
        }
    }
}

#[cfg(test)]
pub fn hold_for_test(install: impl FnOnce(InstallOutcome) + Send + 'static) -> InstallHold {
    InstallHold(Some(Arc::new(PendingSlot::new(Box::new(install)))))
}
