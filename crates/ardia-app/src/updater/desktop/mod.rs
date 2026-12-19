use std::cell::RefCell;
use std::marker::PhantomData;
use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::Duration;

use ardia_ui::host::UpdateChannel;
use serde_json::Value;

use super::{
    SwitchEvent, current_channel, display_version, note_later, notify_updates, set_pending,
    settle_now,
};
use crate::coordinator::AppCoordinator;
use crate::net::Transport;
pub(crate) use crate::updater_progress::later_on;
use crate::updater_progress::{
    DesktopLabels, desktop_progress_reporter, note_desktop_failed, note_desktop_ready,
    note_desktop_up_to_date,
};
use crate::windows_updates::{Failure, Prefs};

#[cfg(any(target_os = "linux", windows))]
#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(not(windows), path = "linux.rs")]
mod driver;

const AUTOMATIC_CHECKS_KEY: &str = "SUEnableAutomaticChecks";
const AUTOMATIC_DOWNLOADS_KEY: &str = "SUAutomaticallyUpdate";
const LAST_CHECK_MS_KEY: &str = "ACUpdateLastCheckMs";
const DOWNLOADS_FOLDER: &str = "Updates";
const PREFS_FILE: &str = "update-settings.json";

pub(crate) enum SessionOutcome<O, R> {
    UpToDate { newer_than_latest: bool },
    Found(O),
    Ready(R),
    Failed(Failure),
}

pub(crate) trait DesktopUpdateDriver: 'static {
    type Backend: Clone + Send + 'static;
    type Install: Clone + Send + 'static;
    type Offer: Clone + Send + 'static;
    type Ready: Clone + Send + 'static;

    const AUTOMATIC_DOWNLOADS_PREF: &'static str;
    const LABELS: DesktopLabels;

    fn available() -> bool;

    fn start_backend(downloads: PathBuf, transport: Arc<dyn Transport>) -> Option<Self::Backend>;

    fn info_string(key: &str, peek: bool) -> Option<String>;

    fn on_held_update_dropped() {}

    fn remember_install_failure(_build: u64) {}

    fn after_launch(_coordinator: &AppCoordinator) {}

    fn on_channel_switched(_channel: UpdateChannel) {}

    fn clear_offer();

    fn has_offer_on_other_channel(current: UpdateChannel) -> bool;

    fn record_offer(channel: UpdateChannel, install: Self::Install, offer: &Self::Offer);

    fn offer_version(offer: &Self::Offer) -> &str;

    fn ready_offer(ready: &Self::Ready) -> &Self::Offer;

    fn ready_matches_offer(ready: &Self::Ready, offer: &Self::Offer) -> bool;

    fn should_count_download(_version: &str) -> bool {
        true
    }

    fn on_found_install_after(_install: &Self::Install, _offer: &Self::Offer) {}

    fn installed_awaiting_relaunch() -> bool {
        false
    }

    fn handle_installed_relaunch() -> bool {
        false
    }

    fn handle_install_without_ready(_channel: UpdateChannel) -> bool {
        false
    }

    fn busy(backend: &Self::Backend) -> bool;

    fn active_session(backend: &Self::Backend) -> Option<u64>;

    fn current_session(backend: &Self::Backend) -> u64;

    fn ready(backend: &Self::Backend, channel: UpdateChannel) -> Option<Self::Ready>;

    fn feed_url(backend: &Self::Backend, channel: UpdateChannel) -> String;

    fn begin_with_progress(
        backend: &Self::Backend,
        channel: UpdateChannel,
        fetch_package: bool,
        progress: impl FnMut(&str, u64, u64) + Send + 'static,
        finish: impl FnOnce(u64, Self::Install, SessionOutcome<Self::Offer, Self::Ready>)
        + Send
        + 'static,
    ) -> Option<u64>;

    fn install_ready(
        coordinator: Weak<AppCoordinator>,
        backend: &Self::Backend,
        ready: Self::Ready,
        channel: UpdateChannel,
    );

    fn dispatch_later(
        coordinator: &Weak<AppCoordinator>,
        after: Duration,
        job: impl FnOnce() + Send + 'static,
    ) -> bool {
        later_on(coordinator, after, job)
    }
}

pub(crate) struct Attached {
    pub(crate) coordinator: Weak<AppCoordinator>,
    pub(crate) data_dir: Option<PathBuf>,
    #[allow(dead_code)]
    pub(crate) scratch: bool,
    #[allow(dead_code)]
    pub(crate) named_data_dir: bool,
    #[allow(dead_code)]
    pub(crate) background: bool,
    #[cfg(target_os = "linux")]
    pub(crate) relaunch_flags: crate::relaunch::RelaunchFlags,
}

thread_local! {
    static ATTACHED: RefCell<Option<Attached>> = const { RefCell::new(None) };
    static PREFS: RefCell<Option<Prefs>> = const { RefCell::new(None) };
}

fn attach_desktop(coordinator: &Arc<AppCoordinator>) {
    let config = coordinator.config();
    let data_dir = config.data_dir.clone();
    PREFS.with(|prefs| {
        *prefs.borrow_mut() = Some(Prefs::open(
            data_dir.as_ref().map(|dir| dir.join(PREFS_FILE)),
        ))
    });
    ATTACHED.with(|attached| {
        *attached.borrow_mut() = Some(Attached {
            coordinator: coordinator.weak(),
            data_dir,
            scratch: config.scratch,
            named_data_dir: crate::relaunch::names_data_dir(config),
            background: config.background,
            #[cfg(target_os = "linux")]
            relaunch_flags: config.relaunch_flags.clone(),
        })
    });
}

#[cfg(test)]
pub(super) fn set_attached_for_test(data_dir: Option<PathBuf>) {
    PREFS.with(|prefs| {
        *prefs.borrow_mut() = data_dir
            .as_ref()
            .map(|dir| Prefs::open(Some(dir.join(PREFS_FILE))))
    });
    ATTACHED.with(|attached| {
        *attached.borrow_mut() = data_dir.map(|data_dir| Attached {
            coordinator: Weak::new(),
            data_dir: Some(data_dir),
            scratch: false,
            named_data_dir: false,
            background: false,
            #[cfg(target_os = "linux")]
            relaunch_flags: Default::default(),
        })
    });
}

pub(crate) fn with_attached<T>(read: impl FnOnce(&Attached) -> T) -> Option<T> {
    ATTACHED.with(|attached| attached.borrow().as_ref().map(read))
}

pub(crate) fn attached_coordinator() -> Weak<AppCoordinator> {
    with_attached(|attached| attached.coordinator.clone()).unwrap_or_default()
}

fn data_dir() -> Option<PathBuf> {
    with_attached(|attached| attached.data_dir.clone()).flatten()
}

fn with_prefs<T>(run: impl FnOnce(&mut Prefs) -> T) -> Option<T> {
    PREFS.with(|prefs| prefs.borrow_mut().as_mut().map(run))
}

fn pref_bool(key: &str, fallback: bool) -> bool {
    with_prefs(|prefs| prefs.flag(key))
        .flatten()
        .unwrap_or(fallback)
}

pub(crate) fn held_update_dropped_with<D: DesktopUpdateDriver>() {
    D::on_held_update_dropped();
}

pub(crate) fn remember_install_failure_with<D: DesktopUpdateDriver>(build: u64) {
    D::remember_install_failure(build);
}

pub(crate) fn after_launch_with<D: DesktopUpdateDriver>(coordinator: &AppCoordinator) {
    D::after_launch(coordinator);
}

pub fn flush_settings(wait_at_most: Duration) {
    PREFS.with(|prefs| {
        if let Some(prefs) = prefs.borrow().as_ref()
            && !prefs.flush_within(wait_at_most)
        {
            log::warn!("[updater] the update settings weren't all saved before quitting");
        }
    });
}

pub(crate) fn channel_switched_with<D: DesktopUpdateDriver>(channel: UpdateChannel) {
    super::set_install_when_ready(false);
    drop_offer_from_another_channel::<D>(channel);
    if super::pending_update().is_some_and(|pending| pending.in_progress()) {
        set_pending(None);
    }
    D::on_channel_switched(channel);
}

pub fn short_version() -> Option<String> {
    Some(crate::cli::current_app_version())
}

pub fn build_channel() -> UpdateChannel {
    super::channel_of_version(&crate::cli::current_app_version())
}

pub(crate) fn info_string_with<D: DesktopUpdateDriver>(key: &str, peek: bool) -> Option<String> {
    D::info_string(key, peek)
}

pub fn default_string(key: &str) -> Option<String> {
    with_prefs(|prefs| prefs.string(key)).flatten()
}

pub fn set_default_string(key: &str, value: &str) {
    with_prefs(|prefs| prefs.set(key, Value::from(value)));
}

pub fn default_bool(key: &str) -> bool {
    pref_bool(key, false)
}

pub fn set_default_bool(key: &str, on: bool) {
    with_prefs(|prefs| prefs.set(key, Value::from(on)));
}

pub fn set_default_integer(key: &str, value: i64) {
    with_prefs(|prefs| prefs.set(key, Value::from(value)));
}

pub fn show_not_set_up() {}

pub fn retry_after(after: Duration) {
    later(after, super::retry_switch);
}

pub fn later(after: Duration, job: impl FnOnce() + Send + 'static) {
    later_on(&attached_coordinator(), after, job);
}

pub fn now_secs() -> i64 {
    crate::updater_progress::now_secs()
}

pub fn read_feed(b: String, c: UpdateChannel, g: u64, _f: String, _a: Vec<String>) {
    super::staged_checked(b, c, g, Ok(None))
}

fn drop_offer<D: DesktopUpdateDriver>() {
    D::clear_offer();
    set_pending(None);
    crate::updater_progress::retire_desktop_ready();
}

fn drop_offer_from_another_channel<D: DesktopUpdateDriver>(current: UpdateChannel) {
    if D::has_offer_on_other_channel(current) {
        drop_offer::<D>();
    }
}

fn remember_offer<D: DesktopUpdateDriver>(
    channel: UpdateChannel,
    install: D::Install,
    offer: &D::Offer,
    downloaded: bool,
) {
    let shown = display_version(D::offer_version(offer));
    D::record_offer(channel, install, offer);
    set_pending(Some(crate::updater_progress::pending_offer(
        shown.clone(),
        downloaded,
    )));
    if !downloaded {
        note_later(SwitchEvent::RetireReady);
    }
    note_later(SwitchEvent::Found(shown));
}

pub(crate) fn deliver_outcome<D: DesktopUpdateDriver>(
    backend: &D::Backend,
    channel: UpdateChannel,
    session_id: u64,
    install: D::Install,
    session: SessionOutcome<D::Offer, D::Ready>,
    install_after: bool,
) {
    if session_id != D::current_session(backend) {
        return;
    }
    let current = current_channel();
    drop_offer_from_another_channel::<D>(current);
    if channel != current {
        log::info!(
            "[updater] dropped a {} check's result after the switch to {}",
            super::channel_name(channel),
            super::channel_name(current)
        );
        note_later(SwitchEvent::finished(false, Some(session_id)));
        return settle_now();
    }
    let mut ready_to_install = None;
    match session {
        SessionOutcome::UpToDate { newer_than_latest } => {
            super::clear_install_when_ready_for(Some(session_id));
            drop_offer::<D>();
            note_desktop_up_to_date(newer_than_latest, session_id);
        }
        SessionOutcome::Found(offer) => {
            let downloaded = D::ready(backend, channel)
                .is_some_and(|ready| D::ready_matches_offer(&ready, &offer));
            remember_offer::<D>(channel, install.clone(), &offer, downloaded);
            note_later(SwitchEvent::finished(false, Some(session_id)));
            if install_after {
                D::on_found_install_after(&install, &offer);
            }
        }
        SessionOutcome::Ready(ready) => {
            let version = D::offer_version(D::ready_offer(&ready)).to_owned();
            if D::should_count_download(&version) {
                ardia_telemetry::counts::count(D::LABELS.downloads);
            }
            remember_offer::<D>(channel, install, D::ready_offer(&ready), true);
            note_desktop_ready(channel, &version, session_id);
            if super::take_install_when_ready_for(Some(session_id)) || install_after {
                ready_to_install = Some(ready);
            }
        }
        SessionOutcome::Failed(failure) => {
            super::clear_install_when_ready_for(Some(session_id));
            note_desktop_failed(
                D::LABELS,
                failure.downloading(),
                failure.describe(),
                session_id,
            );
        }
    }
    settle_now();
    notify_updates();
    if let Some(ready) = ready_to_install {
        D::install_ready(attached_coordinator(), backend, ready, channel);
    }
}

fn finish_check<D: DesktopUpdateDriver>(
    coordinator: &Weak<AppCoordinator>,
    backend: D::Backend,
    run: impl FnOnce(&D::Backend) + Send + 'static,
) {
    D::dispatch_later(coordinator, Duration::ZERO, move || {
        set_default_integer(LAST_CHECK_MS_KEY, now_secs().saturating_mul(1000));
        run(&backend);
    });
}

pub(crate) struct DesktopSparkle<D: DesktopUpdateDriver> {
    backend: D::Backend,
    _driver: PhantomData<D>,
}

impl<D: DesktopUpdateDriver> DesktopSparkle<D> {
    pub(crate) fn from_backend(backend: D::Backend) -> Self {
        Self {
            backend,
            _driver: PhantomData,
        }
    }

    pub fn available() -> bool {
        D::available()
    }

    pub fn start() -> Option<Self> {
        let downloads = data_dir()?.join(DOWNLOADS_FOLDER);
        let transport = crate::net::shared_when_first_used()?;
        let backend = D::start_backend(downloads, transport)?;
        Some(Self::from_backend(backend))
    }

    pub fn automatic_checks(&self) -> bool {
        pref_bool(AUTOMATIC_CHECKS_KEY, true)
    }

    pub fn automatic_downloads(&self) -> bool {
        pref_bool(D::AUTOMATIC_DOWNLOADS_PREF, true)
    }

    pub fn set_automatic(&self, on: bool) {
        set_default_bool(AUTOMATIC_CHECKS_KEY, on);
        set_default_bool(AUTOMATIC_DOWNLOADS_KEY, on);
    }

    pub fn can_check(&self) -> bool {
        !D::busy(&self.backend)
    }

    pub fn session_in_progress(&self) -> bool {
        D::busy(&self.backend)
    }

    pub fn current_session(&self) -> Option<u64> {
        Some(D::current_session(&self.backend))
    }

    pub fn last_check_ms(&self) -> Option<f64> {
        default_string(LAST_CHECK_MS_KEY).and_then(|ms| ms.parse().ok())
    }

    pub fn check(&self) {
        drop_offer_from_another_channel::<D>(current_channel());
        note_later(SwitchEvent::ManualStarted(current_channel()));
        self.begin(true, false);
    }

    pub fn check_in_background(&self) {
        self.begin(self.automatic_downloads(), false);
    }

    pub fn feed_url(&self) -> Option<String> {
        Some(D::feed_url(&self.backend, current_channel()))
    }

    pub fn has_ready_reply(&self) -> bool {
        false
    }

    pub fn retry_termination(&self) -> bool {
        false
    }

    pub fn dismiss_ready_for_channel_switch(&self, _channel: UpdateChannel) {}

    pub fn install(&self) -> bool {
        if D::handle_installed_relaunch() {
            return true;
        }
        if let Some(session) = D::active_session(&self.backend) {
            super::set_install_when_ready_for(Some(session));
            return true;
        }
        super::clear_install_when_ready();
        let channel = current_channel();
        drop_offer_from_another_channel::<D>(channel);
        if let Some(ready) = D::ready(&self.backend, channel) {
            D::install_ready(attached_coordinator(), &self.backend, ready, channel);
            return true;
        }
        if D::handle_install_without_ready(channel) {
            return true;
        }
        if let Some(session) = self.begin(true, true) {
            super::set_install_when_ready_for(Some(session));
        }
        true
    }

    fn begin(&self, fetch_package: bool, install_after: bool) -> Option<u64> {
        if D::installed_awaiting_relaunch() {
            log::info!("[updater] an installed update waits for Ardia to relaunch");
            note_later(SwitchEvent::finished(false, None));
            return None;
        }
        let previous = D::current_session(&self.backend);
        let fetch_package = fetch_package || super::install_when_ready_for(Some(previous));
        let (backend, probe) = (self.backend.clone(), self.backend.clone());
        let coordinator = attached_coordinator();
        let channel = current_channel();
        let mut report = desktop_progress_reporter(coordinator.clone(), channel, move || {
            D::active_session(&probe)
        });
        let started = D::begin_with_progress(
            &self.backend,
            channel,
            fetch_package,
            move |version, got, total| report(version, got, total),
            move |id, install, session| {
                finish_check::<D>(&coordinator, backend, move |b| {
                    deliver_outcome::<D>(b, channel, id, install, session, install_after)
                })
            },
        );
        if let Some(session) = started {
            super::transfer_install_when_ready(Some(previous), Some(session));
            ardia_telemetry::counts::count(D::LABELS.checks);
        } else if D::busy(&self.backend) {
            log::info!(
                "[updater] a {} update check is already running",
                D::LABELS.platform
            );
        } else {
            note_later(SwitchEvent::finished(true, None));
        }
        started
    }
}

#[cfg(any(target_os = "linux", windows))]
mod active {
    use std::sync::Arc;

    use ardia_ui::host::UpdateChannel;

    use super::driver::ActiveDriver;
    use crate::coordinator::AppCoordinator;

    pub(crate) type Sparkle = super::DesktopSparkle<ActiveDriver>;

    pub const STARTS_ON_LAUNCH: bool = true;
    pub(crate) fn prepare_install() {}
    pub fn reject_prewarm() {}
    pub fn stop_prewarm() {}
    pub fn can_offer_restart(_backend: Option<&Sparkle>) -> bool {
        crate::updater::pending_update().is_some_and(|pending| pending.downloaded)
    }

    pub fn attach(coordinator: &Arc<AppCoordinator>) {
        super::attach_desktop(coordinator);
    }

    pub fn held_update_dropped() {
        super::held_update_dropped_with::<ActiveDriver>();
    }

    pub fn remember_install_failure(build: u64) {
        super::remember_install_failure_with::<ActiveDriver>(build);
    }

    pub fn after_launch(coordinator: &AppCoordinator) {
        super::after_launch_with::<ActiveDriver>(coordinator);
    }

    pub fn channel_switched(channel: UpdateChannel) {
        super::channel_switched_with::<ActiveDriver>(channel);
    }

    pub fn info_string(key: &str) -> Option<String> {
        super::info_string_with::<ActiveDriver>(key, false)
    }

    pub fn info_string_peek(key: &str) -> Option<String> {
        super::info_string_with::<ActiveDriver>(key, true)
    }
}

#[cfg(any(target_os = "linux", windows))]
pub use active::*;

#[cfg(all(test, windows))]
pub(crate) use driver::{INSTALL_FAILED_KEY, attach_for_test, deliver, held_for_quit};

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use ardia_ui::host::{PendingUpdate, SwitchPhase};
    use parking_lot::Mutex;

    use super::super as updater;
    use super::*;
    use crate::coordinator::CoordinatorConfig;
    use crate::updater::SwitchCheck;

    const FAKE_INSTALL_FAILED_KEY: &str = "ACUpdateInstallFailedBuild";

    const FAKE_LINUX_LABELS: DesktopLabels = DesktopLabels {
        platform: "Linux",
        downloads: "linux_update_downloads",
        download_failures: "linux_update_download_failures",
        check_failures: "linux_update_check_failures",
        checks: "linux_update_checks",
    };

    const FAKE_WINDOWS_LABELS: DesktopLabels = DesktopLabels {
        platform: "Windows",
        downloads: "windows_update_downloads",
        download_failures: "windows_update_download_failures",
        check_failures: "windows_update_check_failures",
        checks: "windows_update_checks",
    };

    #[derive(Clone, Debug, PartialEq, Eq)]
    struct FakeOffer {
        version: String,
        build: u64,
        managed: bool,
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    struct FakeReady {
        offer: FakeOffer,
    }

    type FinishCallback =
        Box<dyn FnOnce(u64, (), SessionOutcome<FakeOffer, FakeReady>) + Send + 'static>;

    struct PendingBegin {
        session: u64,
        channel: UpdateChannel,
        finish: FinishCallback,
    }

    #[derive(Default)]
    struct FakeBackendInner {
        busy: bool,
        active_session: Option<u64>,
        current_session: u64,
        fail_next_begin: bool,
        ready: Option<(UpdateChannel, FakeReady)>,
        started_fetches: Vec<(UpdateChannel, bool)>,
        pending_begins: VecDeque<PendingBegin>,
        install_calls: Vec<(UpdateChannel, FakeReady)>,
        feed_base: String,
    }

    #[derive(Clone, Default)]
    struct FakeBackend(Arc<Mutex<FakeBackendInner>>);

    impl FakeBackend {
        fn new(feed_base: &str) -> Self {
            Self(Arc::new(Mutex::new(FakeBackendInner {
                feed_base: feed_base.to_owned(),
                ..FakeBackendInner::default()
            })))
        }

        fn set_ready(&self, channel: UpdateChannel, ready: FakeReady) {
            self.0.lock().ready = Some((channel, ready));
        }

        fn forget_ready_of(&self, channel: UpdateChannel, build: u64) {
            let mut inner = self.0.lock();
            if inner
                .ready
                .as_ref()
                .is_some_and(|(from, ready)| *from == channel && ready.offer.build == build)
            {
                inner.ready = None;
            }
        }

        fn complete_next(&self, outcome: SessionOutcome<FakeOffer, FakeReady>) -> u64 {
            let pending = self
                .0
                .lock()
                .pending_begins
                .pop_front()
                .expect("a started check");
            {
                let mut inner = self.0.lock();
                inner.busy = false;
                inner.active_session = None;
                match &outcome {
                    SessionOutcome::Ready(ready) => {
                        inner.ready = Some((pending.channel, ready.clone()));
                    }
                    SessionOutcome::UpToDate { .. } => inner.ready = None,
                    SessionOutcome::Found(offer) => {
                        if inner.ready.as_ref().is_some_and(|(from, ready)| {
                            *from != pending.channel || ready.offer.version != offer.version
                        }) {
                            inner.ready = None;
                        }
                    }
                    SessionOutcome::Failed(_) => {}
                }
            }
            let session = pending.session;
            (pending.finish)(session, (), outcome);
            session
        }
    }

    #[derive(Default)]
    struct FakeState {
        backend_to_start: Option<FakeBackend>,
        has_install: bool,
        offered: Option<(UpdateChannel, FakeOffer)>,
        awaiting_relaunch: bool,
        relaunch_requests: usize,
        shown_steps: Vec<String>,
        shown_after_found: Vec<String>,
        installing: bool,
        held_for_quit: Option<(UpdateChannel, u64)>,
        channel_switches: Vec<UpdateChannel>,
        after_launch_notices: usize,
    }

    thread_local! {
        static FAKE_LINUX: RefCell<FakeState> = RefCell::new(FakeState::default());
        static FAKE_WINDOWS: RefCell<FakeState> = RefCell::new(FakeState::default());
        static DEFERRED_JOBS: RefCell<Vec<Box<dyn FnOnce() + Send>>> = const { RefCell::new(Vec::new()) };
    }

    struct ResetGuard;

    impl Drop for ResetGuard {
        fn drop(&mut self) {
            reset_fake_env();
        }
    }

    fn reset_fake_env() {
        ATTACHED.with(|attached| *attached.borrow_mut() = None);
        PREFS.with(|prefs| *prefs.borrow_mut() = None);
        FAKE_LINUX.with(|state| *state.borrow_mut() = FakeState::default());
        FAKE_WINDOWS.with(|state| *state.borrow_mut() = FakeState::default());
        DEFERRED_JOBS.with(|jobs| jobs.borrow_mut().clear());
        updater::CHANNEL.with(|channel| channel.set(UpdateChannel::Stable));
        updater::NOTED.with(|noted| noted.borrow_mut().clear());
        updater::clear_install_when_ready();
        set_pending(None);
    }

    fn drain_deferred() {
        loop {
            let jobs = DEFERRED_JOBS.with(|jobs| std::mem::take(&mut *jobs.borrow_mut()));
            if jobs.is_empty() {
                break;
            }
            for job in jobs {
                job();
            }
        }
    }

    fn take_noted() -> Vec<SwitchEvent> {
        updater::NOTED.with(|noted| std::mem::take(&mut *noted.borrow_mut()))
    }

    struct FakeLinuxDriver;

    impl DesktopUpdateDriver for FakeLinuxDriver {
        type Backend = FakeBackend;
        type Install = ();
        type Offer = FakeOffer;
        type Ready = FakeReady;

        const AUTOMATIC_DOWNLOADS_PREF: &'static str = AUTOMATIC_DOWNLOADS_KEY;
        const LABELS: DesktopLabels = FAKE_LINUX_LABELS;

        fn available() -> bool {
            data_dir().is_some()
        }

        fn start_backend(
            _downloads: PathBuf,
            _transport: Arc<dyn Transport>,
        ) -> Option<Self::Backend> {
            FAKE_LINUX.with(|state| state.borrow().backend_to_start.clone())
        }

        fn info_string(key: &str, _peek: bool) -> Option<String> {
            data_dir()?;
            match key {
                "SUFeedURL" => Some("https://example.invalid/appcast.xml".to_owned()),
                "SUPublicEDKey" => Some("fake-linux-key".to_owned()),
                _ => None,
            }
        }

        fn clear_offer() {
            FAKE_LINUX.with(|state| state.borrow_mut().offered = None);
        }

        fn has_offer_on_other_channel(current: UpdateChannel) -> bool {
            FAKE_LINUX.with(|state| {
                let state = state.borrow();
                !state.awaiting_relaunch
                    && state
                        .offered
                        .as_ref()
                        .is_some_and(|(channel, _)| *channel != current)
            })
        }

        fn record_offer(channel: UpdateChannel, _install: Self::Install, offer: &Self::Offer) {
            FAKE_LINUX.with(|state| state.borrow_mut().offered = Some((channel, offer.clone())));
        }

        fn offer_version(offer: &Self::Offer) -> &str {
            &offer.version
        }

        fn ready_offer(ready: &Self::Ready) -> &Self::Offer {
            &ready.offer
        }

        fn ready_matches_offer(ready: &Self::Ready, offer: &Self::Offer) -> bool {
            ready.offer.version == offer.version
        }

        fn should_count_download(version: &str) -> bool {
            !updater::pending_update().is_some_and(|pending| {
                pending.downloaded && pending.version == display_version(version)
            })
        }

        fn on_found_install_after(_install: &Self::Install, offer: &Self::Offer) {
            FAKE_LINUX.with(|state| {
                state
                    .borrow_mut()
                    .shown_after_found
                    .push(offer.version.clone())
            });
        }

        fn installed_awaiting_relaunch() -> bool {
            FAKE_LINUX.with(|state| state.borrow().awaiting_relaunch)
        }

        fn handle_installed_relaunch() -> bool {
            FAKE_LINUX.with(|state| {
                let mut state = state.borrow_mut();
                if state.awaiting_relaunch {
                    state.relaunch_requests += 1;
                    true
                } else {
                    false
                }
            })
        }

        fn handle_install_without_ready(channel: UpdateChannel) -> bool {
            FAKE_LINUX.with(|state| {
                let mut state = state.borrow_mut();
                let matched = state
                    .offered
                    .as_ref()
                    .filter(|(from, offer)| *from == channel && offer.managed)
                    .map(|(_, offer)| offer.version.clone());
                if let Some(version) = matched {
                    state.shown_steps.push(version);
                    true
                } else {
                    false
                }
            })
        }

        fn busy(backend: &Self::Backend) -> bool {
            backend.0.lock().busy
        }

        fn active_session(backend: &Self::Backend) -> Option<u64> {
            backend.0.lock().active_session
        }

        fn current_session(backend: &Self::Backend) -> u64 {
            backend.0.lock().current_session
        }

        fn ready(backend: &Self::Backend, channel: UpdateChannel) -> Option<Self::Ready> {
            backend
                .0
                .lock()
                .ready
                .as_ref()
                .filter(|(from, _)| *from == channel)
                .map(|(_, ready)| ready.clone())
        }

        fn feed_url(backend: &Self::Backend, _channel: UpdateChannel) -> String {
            format!("{}appcast.xml", backend.0.lock().feed_base)
        }

        fn begin_with_progress(
            backend: &Self::Backend,
            channel: UpdateChannel,
            fetch_package: bool,
            _progress: impl FnMut(&str, u64, u64) + Send + 'static,
            finish: impl FnOnce(u64, Self::Install, SessionOutcome<Self::Offer, Self::Ready>)
            + Send
            + 'static,
        ) -> Option<u64> {
            let mut inner = backend.0.lock();
            if inner.busy || inner.fail_next_begin {
                inner.fail_next_begin = false;
                return None;
            }
            inner.busy = true;
            inner.current_session += 1;
            let session = inner.current_session;
            inner.active_session = Some(session);
            inner.started_fetches.push((channel, fetch_package));
            inner.pending_begins.push_back(PendingBegin {
                session,
                channel,
                finish: Box::new(finish),
            });
            Some(session)
        }

        fn install_ready(
            _coordinator: Weak<AppCoordinator>,
            backend: &Self::Backend,
            ready: Self::Ready,
            channel: UpdateChannel,
        ) {
            backend.0.lock().install_calls.push((channel, ready));
        }

        fn dispatch_later(
            _coordinator: &Weak<AppCoordinator>,
            _after: Duration,
            job: impl FnOnce() + Send + 'static,
        ) -> bool {
            DEFERRED_JOBS.with(|jobs| jobs.borrow_mut().push(Box::new(job)));
            true
        }
    }

    struct FakeWindowsDriver;

    impl FakeWindowsDriver {
        fn held_for_quit(
            backend: &FakeBackend,
            channel: UpdateChannel,
            build: u64,
            held: Result<u64, Failure>,
        ) {
            match held {
                Ok(held_build) => {
                    FAKE_WINDOWS.with(|state| {
                        state.borrow_mut().held_for_quit = Some((channel, held_build));
                    });
                }
                Err(_) => {
                    held_update_dropped_with::<FakeWindowsDriver>();
                    backend.forget_ready_of(channel, build);
                    if channel == current_channel() {
                        let matches = FAKE_WINDOWS.with(|state| {
                            state
                                .borrow()
                                .offered
                                .as_ref()
                                .is_some_and(|(from, offer)| {
                                    *from == channel && offer.build == build
                                })
                        });
                        if matches {
                            drop_offer::<FakeWindowsDriver>();
                        }
                    }
                }
            }
        }
    }

    impl DesktopUpdateDriver for FakeWindowsDriver {
        type Backend = FakeBackend;
        type Install = ();
        type Offer = FakeOffer;
        type Ready = FakeReady;

        const AUTOMATIC_DOWNLOADS_PREF: &'static str = AUTOMATIC_CHECKS_KEY;
        const LABELS: DesktopLabels = FAKE_WINDOWS_LABELS;

        fn available() -> bool {
            data_dir().is_some() && FAKE_WINDOWS.with(|state| state.borrow().has_install)
        }

        fn start_backend(
            _downloads: PathBuf,
            _transport: Arc<dyn Transport>,
        ) -> Option<Self::Backend> {
            FAKE_WINDOWS.with(|state| {
                let state = state.borrow();
                state
                    .has_install
                    .then(|| state.backend_to_start.clone())
                    .flatten()
            })
        }

        fn info_string(key: &str, peek: bool) -> Option<String> {
            data_dir()?;
            if !FAKE_WINDOWS.with(|state| state.borrow().has_install) {
                return None;
            }
            match key {
                "SUFeedURL" => Some(if peek {
                    "https://example.invalid/peek/".to_owned()
                } else {
                    "https://example.invalid/live/".to_owned()
                }),
                "SUPublicEDKey" => Some("fake-windows-key".to_owned()),
                _ => None,
            }
        }

        fn on_held_update_dropped() {
            FAKE_WINDOWS.with(|state| {
                let mut state = state.borrow_mut();
                state.installing = false;
                state.held_for_quit = None;
            });
        }

        fn remember_install_failure(build: u64) {
            set_default_integer(FAKE_INSTALL_FAILED_KEY, build as i64);
        }

        fn after_launch(_coordinator: &AppCoordinator) {
            if default_string(FAKE_INSTALL_FAILED_KEY).is_some() {
                with_prefs(|prefs| prefs.set(FAKE_INSTALL_FAILED_KEY, Value::Null));
                FAKE_WINDOWS.with(|state| state.borrow_mut().after_launch_notices += 1);
            }
        }

        fn on_channel_switched(channel: UpdateChannel) {
            FAKE_WINDOWS.with(|state| {
                let mut state = state.borrow_mut();
                state.channel_switches.push(channel);
                if state
                    .held_for_quit
                    .is_some_and(|(held_channel, _)| held_channel != channel)
                {
                    state.held_for_quit = None;
                    state.installing = false;
                }
            });
        }

        fn clear_offer() {
            FAKE_WINDOWS.with(|state| state.borrow_mut().offered = None);
        }

        fn has_offer_on_other_channel(current: UpdateChannel) -> bool {
            FAKE_WINDOWS.with(|state| {
                state
                    .borrow()
                    .offered
                    .as_ref()
                    .is_some_and(|(channel, _)| *channel != current)
            })
        }

        fn record_offer(channel: UpdateChannel, _install: Self::Install, offer: &Self::Offer) {
            FAKE_WINDOWS.with(|state| state.borrow_mut().offered = Some((channel, offer.clone())));
        }

        fn offer_version(offer: &Self::Offer) -> &str {
            &offer.version
        }

        fn ready_offer(ready: &Self::Ready) -> &Self::Offer {
            &ready.offer
        }

        fn ready_matches_offer(ready: &Self::Ready, offer: &Self::Offer) -> bool {
            ready.offer.build == offer.build
        }

        fn busy(backend: &Self::Backend) -> bool {
            backend.0.lock().busy
        }

        fn active_session(backend: &Self::Backend) -> Option<u64> {
            backend.0.lock().active_session
        }

        fn current_session(backend: &Self::Backend) -> u64 {
            backend.0.lock().current_session
        }

        fn ready(backend: &Self::Backend, channel: UpdateChannel) -> Option<Self::Ready> {
            backend
                .0
                .lock()
                .ready
                .as_ref()
                .filter(|(from, _)| *from == channel)
                .map(|(_, ready)| ready.clone())
        }

        fn feed_url(backend: &Self::Backend, channel: UpdateChannel) -> String {
            let suffix = match channel {
                UpdateChannel::Stable => "stable.feed",
                UpdateChannel::Nightly => "nightly.feed",
            };
            format!("{}{suffix}", backend.0.lock().feed_base)
        }

        fn begin_with_progress(
            backend: &Self::Backend,
            channel: UpdateChannel,
            fetch_package: bool,
            progress: impl FnMut(&str, u64, u64) + Send + 'static,
            finish: impl FnOnce(u64, Self::Install, SessionOutcome<Self::Offer, Self::Ready>)
            + Send
            + 'static,
        ) -> Option<u64> {
            FakeLinuxDriver::begin_with_progress(backend, channel, fetch_package, progress, finish)
        }

        fn install_ready(
            _coordinator: Weak<AppCoordinator>,
            backend: &Self::Backend,
            ready: Self::Ready,
            channel: UpdateChannel,
        ) {
            let already = FAKE_WINDOWS.with(|state| {
                let mut state = state.borrow_mut();
                std::mem::replace(&mut state.installing, true)
            });
            if already {
                return;
            }
            backend.0.lock().install_calls.push((channel, ready));
        }

        fn dispatch_later(
            _coordinator: &Weak<AppCoordinator>,
            _after: Duration,
            job: impl FnOnce() + Send + 'static,
        ) -> bool {
            DEFERRED_JOBS.with(|jobs| jobs.borrow_mut().push(Box::new(job)));
            true
        }
    }

    fn test_coordinator(data_dir: PathBuf) -> Arc<AppCoordinator> {
        let store = Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("updater-desktop-test"),
        ));
        let engine: Arc<dyn ardia_engine::BrowserEngine> =
            Arc::new(ardia_engine::MockBrowserEngine::started());
        AppCoordinator::new(
            store,
            engine,
            CoordinatorConfig {
                data_dir: Some(data_dir),
                scratch: true,
                background: true,
                ..CoordinatorConfig::default()
            },
        )
    }

    #[test]
    fn linux_style_lifecycle_covers_found_ready_relaunch_and_newer_than_latest() {
        reset_fake_env();
        let _guard = ResetGuard;
        let _telemetry = crate::telemetry::test_client::start_isolated(true);
        let consent = ardia_telemetry::consent_now();
        let data = tempfile::tempdir().unwrap();
        let backend = FakeBackend::new("https://example.invalid/");
        FAKE_LINUX.with(|state| state.borrow_mut().backend_to_start = Some(backend.clone()));

        assert!(!DesktopSparkle::<FakeLinuxDriver>::available());
        assert_eq!(
            info_string_with::<FakeLinuxDriver>("SUFeedURL", false),
            None
        );

        let coordinator = test_coordinator(data.path().to_path_buf());
        attach_desktop(&coordinator);
        assert!(with_attached(|a| a.scratch && a.named_data_dir && a.background).unwrap());
        assert!(DesktopSparkle::<FakeLinuxDriver>::available());
        assert_eq!(
            info_string_with::<FakeLinuxDriver>("SUFeedURL", false).as_deref(),
            Some("https://example.invalid/appcast.xml")
        );

        let sparkle = DesktopSparkle::<FakeLinuxDriver>::start().expect("started");
        assert_eq!(
            sparkle.feed_url().as_deref(),
            Some("https://example.invalid/appcast.xml")
        );
        assert!(sparkle.automatic_checks());
        assert!(sparkle.automatic_downloads());
        set_default_bool(AUTOMATIC_DOWNLOADS_KEY, false);
        assert!(!sparkle.automatic_downloads());
        assert!(sparkle.automatic_checks());
        sparkle.set_automatic(true);
        assert!(sparkle.automatic_checks() && sparkle.automatic_downloads());

        let managed_offer = FakeOffer {
            version: "0.2.99".to_owned(),
            build: 9900,
            managed: true,
        };
        sparkle.check();
        assert!(sparkle.session_in_progress());
        assert!(!sparkle.can_check());
        let session1 = backend.complete_next(SessionOutcome::Found(managed_offer.clone()));
        assert_eq!(sparkle.current_session(), Some(session1));
        drain_deferred();
        assert!(sparkle.last_check_ms().is_some());
        assert_eq!(
            updater::pending_update(),
            Some(PendingUpdate::available("0.2.99"))
        );

        assert!(sparkle.install());
        assert!(
            !sparkle.session_in_progress(),
            "managed install shows steps instead of starting a new check"
        );
        assert_eq!(
            FAKE_LINUX.with(|state| state.borrow().shown_steps.clone()),
            vec!["0.2.99".to_owned()]
        );

        deliver_outcome::<FakeLinuxDriver>(
            &backend,
            UpdateChannel::Stable,
            session1,
            (),
            SessionOutcome::Found(managed_offer),
            true,
        );
        assert_eq!(
            FAKE_LINUX.with(|state| state.borrow().shown_after_found.clone()),
            vec!["0.2.99".to_owned()]
        );

        let ready = FakeReady {
            offer: FakeOffer {
                version: "0.2.100".to_owned(),
                build: 10000,
                managed: false,
            },
        };
        let _ = ardia_telemetry::counts::take(consent.as_ref());
        deliver_outcome::<FakeLinuxDriver>(
            &backend,
            UpdateChannel::Stable,
            session1,
            (),
            SessionOutcome::Ready(ready.clone()),
            false,
        );
        deliver_outcome::<FakeLinuxDriver>(
            &backend,
            UpdateChannel::Stable,
            session1,
            (),
            SessionOutcome::Ready(ready.clone()),
            false,
        );
        let counts = ardia_telemetry::counts::take(consent.as_ref());
        assert_eq!(
            counts.get("linux_update_downloads").and_then(Value::as_u64),
            Some(1),
            "Linux deduplicates download telemetry when the same downloaded version is already pending"
        );
        assert_eq!(
            updater::pending_update(),
            Some(PendingUpdate::ready("0.2.100"))
        );

        backend.set_ready(UpdateChannel::Stable, ready);
        assert!(sparkle.install());
        assert_eq!(backend.0.lock().install_calls.len(), 1);

        FAKE_LINUX.with(|state| state.borrow_mut().awaiting_relaunch = true);
        channel_switched_with::<FakeLinuxDriver>(UpdateChannel::Nightly);
        assert_eq!(
            updater::pending_update(),
            Some(PendingUpdate::ready("0.2.100")),
            "channel switch preserves an already-installed update awaiting relaunch"
        );
        assert!(sparkle.install());
        assert_eq!(FAKE_LINUX.with(|state| state.borrow().relaunch_requests), 1);
        sparkle.check_in_background();
        assert!(!sparkle.session_in_progress());

        FAKE_LINUX.with(|state| state.borrow_mut().awaiting_relaunch = false);
        updater::CHANNEL.with(|channel| channel.set(UpdateChannel::Stable));
        let _ = take_noted();
        updater::set_install_when_ready_for(Some(session1));
        deliver_outcome::<FakeLinuxDriver>(
            &backend,
            UpdateChannel::Stable,
            session1,
            (),
            SessionOutcome::UpToDate {
                newer_than_latest: true,
            },
            false,
        );
        assert_eq!(updater::pending_update(), None);
        assert!(!updater::install_when_ready());
        let mut switch = SwitchCheck::default();
        switch.handle(SwitchEvent::ManualStarted(UpdateChannel::Stable));
        for event in take_noted() {
            switch.handle(event);
        }
        assert_eq!(
            switch.report().map(|report| report.phase),
            Some(SwitchPhase::NewerThanLatest)
        );
    }

    #[test]
    fn windows_style_lifecycle_covers_held_for_quit_installing_guard_and_failure_recovery() {
        reset_fake_env();
        let _guard = ResetGuard;
        let data = tempfile::tempdir().unwrap();
        let backend = FakeBackend::new("https://example.invalid/");
        FAKE_WINDOWS.with(|state| {
            let mut state = state.borrow_mut();
            state.backend_to_start = Some(backend.clone());
            state.has_install = false;
        });

        set_attached_for_test(Some(data.path().to_path_buf()));
        assert!(!DesktopSparkle::<FakeWindowsDriver>::available());
        assert_eq!(
            info_string_with::<FakeWindowsDriver>("SUFeedURL", true),
            None
        );

        FAKE_WINDOWS.with(|state| state.borrow_mut().has_install = true);
        assert!(DesktopSparkle::<FakeWindowsDriver>::available());
        assert_eq!(
            info_string_with::<FakeWindowsDriver>("SUFeedURL", false).as_deref(),
            Some("https://example.invalid/live/")
        );
        assert_eq!(
            info_string_with::<FakeWindowsDriver>("SUFeedURL", true).as_deref(),
            Some("https://example.invalid/peek/")
        );

        let sparkle = DesktopSparkle::<FakeWindowsDriver>::start().expect("started");
        updater::CHANNEL.with(|channel| channel.set(UpdateChannel::Nightly));
        assert_eq!(
            sparkle.feed_url().as_deref(),
            Some("https://example.invalid/nightly.feed")
        );
        set_default_bool(AUTOMATIC_DOWNLOADS_KEY, false);
        assert!(
            sparkle.automatic_downloads(),
            "Windows ties automatic_downloads to SUEnableAutomaticChecks"
        );
        set_default_bool(AUTOMATIC_CHECKS_KEY, false);
        assert!(!sparkle.automatic_downloads());

        let ready_7400 = FakeReady {
            offer: FakeOffer {
                version: "0.2.51-nightly.4".to_owned(),
                build: 7400,
                managed: false,
            },
        };
        backend.set_ready(UpdateChannel::Nightly, ready_7400.clone());
        deliver_outcome::<FakeWindowsDriver>(
            &backend,
            UpdateChannel::Nightly,
            0,
            (),
            SessionOutcome::Ready(ready_7400.clone()),
            false,
        );
        assert_eq!(
            updater::pending_update(),
            Some(PendingUpdate::ready("0.2.51 Nightly 4"))
        );

        assert!(sparkle.install());
        assert!(sparkle.install());
        assert_eq!(
            backend.0.lock().install_calls.len(),
            1,
            "INSTALLING guard prevents duplicate hold_for_quit threads"
        );

        FakeWindowsDriver::held_for_quit(
            &backend,
            UpdateChannel::Nightly,
            7300,
            Err(Failure::Checksum),
        );
        assert!(
            !FAKE_WINDOWS.with(|state| state.borrow().installing),
            "failed hold clears INSTALLING"
        );
        assert_eq!(
            updater::pending_update(),
            Some(PendingUpdate::ready("0.2.51 Nightly 4")),
            "failed hold for an older build keeps a newer offer"
        );

        FakeWindowsDriver::held_for_quit(
            &backend,
            UpdateChannel::Nightly,
            7400,
            Err(Failure::Checksum),
        );
        assert_eq!(updater::pending_update(), None);
        assert_eq!(backend.0.lock().ready, None);

        backend.set_ready(UpdateChannel::Nightly, ready_7400.clone());
        deliver_outcome::<FakeWindowsDriver>(
            &backend,
            UpdateChannel::Nightly,
            0,
            (),
            SessionOutcome::Ready(ready_7400),
            false,
        );
        assert!(sparkle.install());
        FakeWindowsDriver::held_for_quit(&backend, UpdateChannel::Nightly, 7400, Ok(7400));
        assert_eq!(
            FAKE_WINDOWS.with(|state| state.borrow().held_for_quit),
            Some((UpdateChannel::Nightly, 7400))
        );
        held_update_dropped_with::<FakeWindowsDriver>();
        assert!(!FAKE_WINDOWS.with(|state| state.borrow().installing));
        assert_eq!(
            FAKE_WINDOWS.with(|state| state.borrow().held_for_quit),
            None
        );

        let coordinator = test_coordinator(data.path().to_path_buf());
        remember_install_failure_with::<FakeWindowsDriver>(7400);
        assert_eq!(
            default_string(FAKE_INSTALL_FAILED_KEY).as_deref(),
            Some("7400")
        );
        after_launch_with::<FakeWindowsDriver>(&coordinator);
        assert_eq!(default_string(FAKE_INSTALL_FAILED_KEY), None);
        assert_eq!(
            FAKE_WINDOWS.with(|state| state.borrow().after_launch_notices),
            1
        );
        after_launch_with::<FakeWindowsDriver>(&coordinator);
        assert_eq!(
            FAKE_WINDOWS.with(|state| state.borrow().after_launch_notices),
            1
        );
    }

    #[test]
    fn channel_switch_drops_off_channel_offer_clears_in_progress_and_notifies_driver() {
        reset_fake_env();
        let _guard = ResetGuard;
        let backend = FakeBackend::new("https://example.invalid/");
        let nightly_ready = FakeReady {
            offer: FakeOffer {
                version: "0.2.99-nightly.1".to_owned(),
                build: 9901,
                managed: false,
            },
        };
        updater::CHANNEL.with(|channel| channel.set(UpdateChannel::Nightly));
        deliver_outcome::<FakeWindowsDriver>(
            &backend,
            UpdateChannel::Nightly,
            0,
            (),
            SessionOutcome::Ready(nightly_ready.clone()),
            false,
        );
        FakeWindowsDriver::held_for_quit(&backend, UpdateChannel::Nightly, 9901, Ok(9901));
        assert!(updater::pending_update().is_some());

        channel_switched_with::<FakeWindowsDriver>(UpdateChannel::Nightly);
        assert!(updater::pending_update().is_some());
        assert_eq!(
            FAKE_WINDOWS.with(|state| state.borrow().held_for_quit),
            Some((UpdateChannel::Nightly, 9901))
        );

        updater::set_install_when_ready(true);
        updater::CHANNEL.with(|channel| channel.set(UpdateChannel::Stable));
        channel_switched_with::<FakeWindowsDriver>(UpdateChannel::Stable);
        assert_eq!(updater::pending_update(), None);
        assert!(!updater::install_when_ready());
        assert_eq!(
            FAKE_WINDOWS.with(|state| state.borrow().held_for_quit),
            None
        );
        assert_eq!(
            FAKE_WINDOWS.with(|state| state.borrow().channel_switches.clone()),
            vec![UpdateChannel::Nightly, UpdateChannel::Stable]
        );

        set_pending(Some(PendingUpdate::downloading("0.2.99", 50, Some(100))));
        channel_switched_with::<FakeLinuxDriver>(UpdateChannel::Stable);
        assert_eq!(updater::pending_update(), None);

        let _ = take_noted();
        deliver_outcome::<FakeWindowsDriver>(
            &backend,
            UpdateChannel::Nightly,
            0,
            (),
            SessionOutcome::Ready(nightly_ready),
            false,
        );
        assert_eq!(updater::pending_update(), None);
        assert_eq!(take_noted(), vec![SwitchEvent::finished(false, Some(0))]);
    }

    #[test]
    fn stale_sessions_failures_and_active_install_transfer_behave_consistently() {
        reset_fake_env();
        let _guard = ResetGuard;
        let data = tempfile::tempdir().unwrap();
        set_attached_for_test(Some(data.path().to_path_buf()));
        let backend = FakeBackend::new("https://example.invalid/");
        let sparkle = DesktopSparkle::<FakeLinuxDriver>::from_backend(backend.clone());

        assert!(short_version().is_some());
        let _ = build_channel();
        assert!(!sparkle.has_ready_reply());
        assert!(!sparkle.retry_termination());
        sparkle.dismiss_ready_for_channel_switch(UpdateChannel::Stable);
        set_default_string("customKey", "value");
        assert_eq!(default_string("customKey").as_deref(), Some("value"));
        assert!(!default_bool("missingFlag"));
        show_not_set_up();
        retry_after(Duration::from_secs(1));
        assert!(now_secs() >= 0);
        read_feed(
            "1".to_owned(),
            UpdateChannel::Stable,
            1,
            String::new(),
            Vec::new(),
        );
        flush_settings(Duration::from_secs(1));

        sparkle.check();
        let session_a = backend.complete_next(SessionOutcome::UpToDate {
            newer_than_latest: false,
        });
        drain_deferred();

        updater::set_install_when_ready_for(Some(session_a));
        sparkle.check_in_background();
        let (_, fetch_package) = backend.0.lock().started_fetches.last().copied().unwrap();
        assert!(
            fetch_package,
            "pending install request forces package fetch on replacement check"
        );
        let session_b = sparkle.current_session().unwrap();
        assert_ne!(session_a, session_b);
        assert!(updater::install_when_ready_for(Some(session_b)));

        let downloading = PendingUpdate::downloading("0.2.100", 50, Some(100));
        set_pending(Some(downloading.clone()));
        deliver_outcome::<FakeLinuxDriver>(
            &backend,
            UpdateChannel::Stable,
            session_a,
            (),
            SessionOutcome::Failed(Failure::Status(503)),
            false,
        );
        assert_eq!(updater::pending_update(), Some(downloading));
        assert!(updater::install_when_ready_for(Some(session_b)));

        assert!(sparkle.install());
        assert!(updater::install_when_ready_for(Some(session_b)));

        let ready = FakeReady {
            offer: FakeOffer {
                version: "0.2.100".to_owned(),
                build: 10000,
                managed: false,
            },
        };
        backend.complete_next(SessionOutcome::Ready(ready));
        drain_deferred();
        assert_eq!(
            backend.0.lock().install_calls.len(),
            1,
            "armed install_when_ready auto-installs when its session finishes ready"
        );

        sparkle.check();
        let session_c = sparkle.current_session().unwrap();
        set_pending(Some(PendingUpdate::downloading("0.2.101", 10, Some(100))));
        updater::set_install_when_ready_for(Some(session_c));
        let _ = take_noted();
        backend.complete_next(SessionOutcome::Failed(Failure::Download(
            "reset".to_owned(),
        )));
        drain_deferred();
        assert_eq!(updater::pending_update(), None);
        assert!(!updater::install_when_ready());
        assert_eq!(
            take_noted(),
            vec![SwitchEvent::finished(true, Some(session_c))]
        );

        backend.0.lock().fail_next_begin = true;
        let _ = take_noted();
        sparkle.check_in_background();
        assert_eq!(take_noted(), vec![SwitchEvent::finished(true, None)]);
    }
}
