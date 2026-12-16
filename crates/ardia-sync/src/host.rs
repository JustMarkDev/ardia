use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use ardia_engine::SecretValue;
use ardia_state::actions::{Action, ActionError, Outcome};
use ardia_state::{BrowserState, BrowserStore, ProfileId};
use serde_json::Value;

use super::COMPUTER_TITLE;

pub fn device_name() -> String {
    #[cfg(target_os = "linux")]
    {
        let mut buffer = [0u8; 256];
        if unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) } == 0
            && let Ok(name) = std::ffi::CStr::from_bytes_until_nul(&buffer)
            && let Ok(name) = name.to_str().map(str::trim)
            && !name.is_empty()
        {
            return name.to_owned();
        }
    }
    #[cfg(target_os = "macos")]
    {
        use objc2::msg_send;
        use objc2::rc::Retained;
        use objc2::runtime::{AnyClass, AnyObject};
        use objc2_foundation::NSString;
        if let Some(class) = AnyClass::get(c"NSHost") {
            let host: *mut AnyObject = unsafe { msg_send![class, currentHost] };
            if !host.is_null() {
                let name: Option<Retained<NSString>> = unsafe { msg_send![host, localizedName] };
                if let Some(name) = name.map(|n| n.to_string()).filter(|n| !n.is_empty()) {
                    return name;
                }
            }
        }
    }
    format!("This {COMPUTER_TITLE}")
}

pub type MainJob = Box<dyn FnOnce(&dyn MainThread) + Send>;

pub trait MainThread: Send + Sync {
    fn is_shutting_down(&self) -> bool;
    fn on_main_thread(&self) -> bool;
    fn post(&self, job: MainJob);
    fn store(&self) -> &BrowserStore;
    fn dispatch_action(&self, action: Action) -> Result<Outcome, ActionError>;
    fn profile_open(&self, profile: &ProfileId) -> bool;
    fn history_ready(&self, profile: &ProfileId) -> bool;
    fn bookmarks_read(&self, engine: &str) -> bool;
    fn data_dir(&self) -> Option<std::path::PathBuf>;
    fn call(
        &self,
        profile: &ProfileId,
        name: &str,
        args: Value,
        sender: std::sync::mpsc::SyncSender<Option<Value>>,
    ) -> bool;
    fn call_secret(
        &self,
        profile: &ProfileId,
        name: &str,
        args: Value,
        sender: std::sync::mpsc::SyncSender<Option<SecretValue>>,
    ) -> bool;
}

pub const ENGINE_TIMEOUT: Duration = Duration::from_secs(30);
pub const MAIN_TIMEOUT: Duration = Duration::from_secs(10);
pub const STALE_TRIES: usize = 6;
pub const QUIT_CHECK: Duration = Duration::from_millis(20);

#[cfg(any(test, feature = "test-hooks"))]
pub type BeforeInstall = Arc<parking_lot::Mutex<Option<Box<dyn FnMut(&BrowserStore) + Send>>>>;

#[derive(Clone)]
pub struct SyncHost {
    store: Arc<BrowserStore>,
    main: Option<Weak<dyn MainThread>>,
    quitting: Arc<AtomicBool>,
    #[cfg(any(test, feature = "test-hooks"))]
    pub before_install: BeforeInstall,
    #[cfg(test)]
    pub unanswered: Arc<std::sync::atomic::AtomicUsize>,
    #[cfg(test)]
    pub empty_outcome: Arc<std::sync::atomic::AtomicUsize>,
    #[cfg(test)]
    pub fail_on_call: Arc<std::sync::atomic::AtomicUsize>,
}

impl SyncHost {
    pub fn new(
        store: Arc<BrowserStore>,
        main: Option<Weak<dyn MainThread>>,
        quitting: Arc<AtomicBool>,
    ) -> Self {
        SyncHost {
            store,
            main,
            quitting,
            #[cfg(any(test, feature = "test-hooks"))]
            before_install: BeforeInstall::default(),
            #[cfg(test)]
            unanswered: Arc::default(),
            #[cfg(test)]
            empty_outcome: Arc::default(),
            #[cfg(test)]
            fail_on_call: Arc::default(),
        }
    }

    pub fn detached(store: Arc<BrowserStore>) -> Self {
        SyncHost {
            store,
            main: None,
            quitting: Arc::new(AtomicBool::new(false)),
            #[cfg(any(test, feature = "test-hooks"))]
            before_install: BeforeInstall::default(),
            #[cfg(test)]
            unanswered: Arc::default(),
            #[cfg(test)]
            empty_outcome: Arc::default(),
            #[cfg(test)]
            fail_on_call: Arc::default(),
        }
    }

    pub fn store(&self) -> &Arc<BrowserStore> {
        &self.store
    }

    pub fn state(&self) -> Arc<BrowserState> {
        self.store.snapshot()
    }

    pub fn quitting(&self) -> bool {
        self.quitting.load(Ordering::Acquire)
    }

    pub fn stop_waiting_for_main(&self) {
        self.quitting.store(true, Ordering::Release);
    }

    pub fn app_shutting_down(&self) -> bool {
        self.main
            .as_ref()
            .and_then(Weak::upgrade)
            .is_some_and(|coordinator| coordinator.is_shutting_down())
    }

    pub fn bookmarks_read(&self, engine: &str) -> bool {
        self.main
            .as_ref()
            .and_then(Weak::upgrade)
            .is_none_or(|app| app.bookmarks_read(engine))
    }

    pub fn has_main(&self) -> bool {
        self.main.as_ref().is_some_and(|m| m.strong_count() > 0)
    }

    pub fn on_main<T: Send + 'static>(
        &self,
        timeout: Duration,
        job: impl FnOnce(&dyn MainThread) -> T + Send + 'static,
    ) -> Option<T> {
        let coordinator = self.main.as_ref()?.upgrade()?;
        if self.quitting() || coordinator.is_shutting_down() {
            return None;
        }
        if coordinator.on_main_thread() {
            return Some(super::pin_choices::from_sync(|| job(coordinator.as_ref())));
        }
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let given_up = Arc::new(AtomicBool::new(false));
        let skip = given_up.clone();
        coordinator.post(Box::new(move |coordinator| {
            if skip.load(Ordering::Acquire) || coordinator.is_shutting_down() {
                return;
            }
            let _ = sender.send(super::pin_choices::from_sync(|| job(coordinator)));
        }));
        drop(coordinator);
        let answer = self.answer_unless_quitting(&receiver, timeout);
        if answer.is_none() {
            given_up.store(true, Ordering::Release);
        }
        answer
    }

    fn answer_unless_quitting<T>(
        &self,
        receiver: &std::sync::mpsc::Receiver<T>,
        timeout: Duration,
    ) -> Option<T> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            match receiver.recv_timeout(left.min(QUIT_CHECK)) {
                Ok(answer) => return Some(answer),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if left.is_zero() || self.quitting() || self.app_shutting_down() {
                        return None;
                    }
                }
            }
        }
    }

    pub fn post(&self, job: impl FnOnce(&dyn MainThread) + Send + 'static) {
        if let Some(coordinator) = self.main.as_ref().and_then(Weak::upgrade) {
            coordinator.post(Box::new(job));
        }
    }

    pub fn post_action(&self, action: Action) {
        if !self.has_main() {
            let _ = self.store.dispatch(action);
            return;
        }
        self.post(move |coordinator| {
            if !coordinator.is_shutting_down() {
                let _ = coordinator.dispatch_action(action);
            }
        });
    }

    #[cfg(test)]
    fn goes_unanswered(&self) -> bool {
        self.unanswered
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1))
            .is_ok()
    }

    #[cfg(not(test))]
    fn goes_unanswered(&self) -> bool {
        false
    }

    #[cfg(test)]
    fn takes_empty_outcome(&self) -> bool {
        self.empty_outcome
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1))
            .is_ok()
    }

    #[cfg(not(test))]
    fn takes_empty_outcome(&self) -> bool {
        false
    }

    #[cfg(test)]
    fn fails_this_call(&self) -> bool {
        self.fail_on_call
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1))
            .is_ok_and(|prev| prev == 1)
    }

    #[cfg(not(test))]
    fn fails_this_call(&self) -> bool {
        false
    }

    pub fn dispatch(&self, action: Action) -> Result<Outcome, ActionError> {
        if self.goes_unanswered() || self.fails_this_call() {
            return Err(ActionError::Invalid("the app didn't answer"));
        }
        if self.takes_empty_outcome() {
            return Ok(Outcome::default());
        }
        if !self.has_main() {
            return super::pin_choices::from_sync(|| self.store.dispatch(action));
        }
        self.on_main(MAIN_TIMEOUT, move |coordinator| {
            coordinator.dispatch_action(action)
        })
        .unwrap_or(Err(ActionError::Invalid("the app didn't answer")))
    }

    pub fn dispatch_started_by_sync(&self, action: Action) -> Result<Outcome, ActionError> {
        use ardia_state::sync_writes::started_by_sync;
        if self.goes_unanswered() {
            return Err(ActionError::Invalid("the app didn't answer"));
        }
        let Some(coordinator) = self.main.as_ref().and_then(Weak::upgrade) else {
            return started_by_sync(|| self.store.dispatch(action));
        };
        if self.quitting() || coordinator.is_shutting_down() {
            return Err(ActionError::Invalid("the app is quitting"));
        }
        if coordinator.on_main_thread() {
            return started_by_sync(|| coordinator.dispatch_action(action));
        }
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let given_up = Arc::new(AtomicBool::new(false));
        let skip = given_up.clone();
        coordinator.post(Box::new(move |coordinator| {
            if skip.load(Ordering::Acquire) || coordinator.is_shutting_down() {
                return;
            }
            let _ = sender.send(started_by_sync(|| coordinator.dispatch_action(action)));
        }));
        drop(coordinator);
        let answer = self.answer_unless_quitting(&receiver, MAIN_TIMEOUT);
        if answer.is_none() {
            given_up.store(true, Ordering::Release);
        }
        answer.unwrap_or(Err(ActionError::Invalid("the app didn't answer")))
    }

    pub fn update_state<T>(
        &self,
        mut compute: impl FnMut(&BrowserState) -> (Option<BrowserState>, T),
    ) -> Option<T> {
        for _ in 0..STALE_TRIES {
            let base = self.state();
            let (next, out) = compute(&base);
            let Some(next) = next else {
                return Some(out);
            };
            match self.install_if_current(base, next) {
                Some(true) => return Some(out),
                Some(false) => ardia_telemetry::counts::count("sync_stale_state_retries"),
                None => return None,
            }
        }
        ardia_telemetry::counts::count("sync_stale_state_gave_up");
        None
    }

    fn install_if_current(&self, base: Arc<BrowserState>, next: BrowserState) -> Option<bool> {
        #[cfg(any(test, feature = "test-hooks"))]
        let before = self.before_install.clone();
        let install = move |store: &BrowserStore| {
            #[cfg(any(test, feature = "test-hooks"))]
            if let Some(hook) = before.lock().as_mut() {
                hook(store);
            }
            store.replace_settled_if_current(&base, next).is_ok()
        };
        if !self.has_main() {
            return Some(super::pin_choices::from_sync(|| install(&self.store)));
        }
        self.on_main(MAIN_TIMEOUT, move |coordinator| {
            install(coordinator.store())
        })
    }

    pub fn engine_call(
        &self,
        profile: &ProfileId,
        name: &str,
        args: Value,
        timeout: Duration,
    ) -> Option<Value> {
        let profile = profile.clone();
        let name = name.to_owned();
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let started = self.on_main(MAIN_TIMEOUT, move |coordinator| {
            coordinator.call(&profile, &name, args, sender)
        })?;
        if !started {
            return None;
        }
        self.answer_unless_quitting(&receiver, timeout).flatten()
    }

    pub fn engine_call_secret(
        &self,
        profile: &ProfileId,
        name: &str,
        args: Value,
        timeout: Duration,
    ) -> Option<SecretValue> {
        let profile = profile.clone();
        let name = name.to_owned();
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let started = self.on_main(MAIN_TIMEOUT, move |coordinator| {
            coordinator.call_secret(&profile, &name, args, sender)
        })?;
        if !started {
            return None;
        }
        self.answer_unless_quitting(&receiver, timeout).flatten()
    }
}
