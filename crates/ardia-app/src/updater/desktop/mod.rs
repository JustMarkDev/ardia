#[path = "../../updater_progress/desktop.rs"]
pub(crate) mod progress;

use std::cell::RefCell;
use std::marker::PhantomData;
use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::Duration;

use ardia_ui::host::UpdateChannel;
use serde_json::Value;

pub(crate) use self::progress::later_on;
use self::progress::{
    DesktopLabels, desktop_progress_reporter, note_desktop_failed, note_desktop_ready,
    note_desktop_up_to_date,
};
use crate::coordinator::AppCoordinator;
use crate::net::Transport;
use crate::updater::lifecycle::{Session, SessionBackend};
use crate::updater::{
    self, SwitchEvent, current_channel, display_version, note_later, notify_updates, set_pending,
    settle_now,
};
use crate::windows_updates::{Flushed, Prefs};

pub(super) const AUTOMATIC_CHECKS_KEY: &str = "SUEnableAutomaticChecks";
pub(super) const AUTOMATIC_DOWNLOADS_KEY: &str = "SUAutomaticallyUpdate";
const LAST_CHECK_MS_KEY: &str = "ACUpdateLastCheckMs";
const DOWNLOADS_FOLDER: &str = "Updates";
const PREFS_FILE: &str = "update-settings.json";

pub(crate) type OfferOf<D> = <<D as DesktopUpdateDriver>::Backend as SessionBackend>::Offer;
pub(crate) type ReadyOf<D> = <<D as DesktopUpdateDriver>::Backend as SessionBackend>::Ready;
pub(crate) type InstallOf<D> = <<D as DesktopUpdateDriver>::Backend as SessionBackend>::Install;

pub(crate) trait DesktopUpdateDriver: 'static {
    type Backend: SessionBackend;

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

    fn record_offer(channel: UpdateChannel, install: InstallOf<Self>, offer: &OfferOf<Self>);

    fn should_count_download(_version: &str) -> bool {
        true
    }

    fn on_found_install_after(_install: &InstallOf<Self>, _offer: &OfferOf<Self>) {}

    fn installed_awaiting_relaunch() -> bool {
        false
    }

    fn handle_installed_relaunch() -> bool {
        false
    }

    fn handle_install_without_ready(_channel: UpdateChannel) -> bool {
        false
    }

    fn install_ready(
        coordinator: Weak<AppCoordinator>,
        backend: &Self::Backend,
        ready: ReadyOf<Self>,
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

#[derive(Default)]
pub(crate) struct Attached {
    pub(crate) coordinator: Weak<AppCoordinator>,
    pub(crate) data_dir: Option<PathBuf>,
    #[allow(dead_code)]
    pub(crate) scratch: bool,
    #[allow(dead_code)]
    pub(crate) named_data_dir: bool,
    #[allow(dead_code)]
    pub(crate) background: bool,
    #[allow(dead_code)]
    pub(crate) relaunch_flags: crate::platform::UpdateFlags,
}

thread_local! {
    pub(super) static ATTACHED: RefCell<Option<Attached>> = const { RefCell::new(None) };
    pub(super) static PREFS: RefCell<Option<Prefs>> = const { RefCell::new(None) };
}

pub(super) fn attach_desktop(coordinator: &Arc<AppCoordinator>) {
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
            relaunch_flags: crate::platform::update_flags(config),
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
            data_dir: Some(data_dir),
            ..Default::default()
        })
    });
}

pub(crate) fn with_attached<T>(read: impl FnOnce(&Attached) -> T) -> Option<T> {
    ATTACHED.with(|attached| attached.borrow().as_ref().map(read))
}

pub(crate) fn attached_coordinator() -> Weak<AppCoordinator> {
    with_attached(|attached| attached.coordinator.clone()).unwrap_or_default()
}

pub(super) fn data_dir() -> Option<PathBuf> {
    with_attached(|attached| attached.data_dir.clone()).flatten()
}

pub(super) fn with_prefs<T>(run: impl FnOnce(&mut Prefs) -> T) -> Option<T> {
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

pub fn flush_settings(wait_at_most: Duration) -> bool {
    PREFS.with(|prefs| {
        let Some(flushed) = prefs
            .borrow_mut()
            .as_mut()
            .map(|prefs| prefs.flush_within(wait_at_most))
        else {
            return true;
        };
        if flushed != Flushed::Saved {
            log::warn!("[updater] the update settings weren't all saved before quitting");
        }
        flushed != Flushed::StillWriting
    })
}

pub(crate) fn channel_switched_with<D: DesktopUpdateDriver>(channel: UpdateChannel) {
    updater::set_install_when_ready(false);
    drop_offer_from_another_channel::<D>(channel);
    if updater::pending_update().is_some_and(|pending| pending.in_progress()) {
        set_pending(None);
    }
    D::on_channel_switched(channel);
}

pub fn short_version() -> Option<String> {
    Some(crate::cli::current_app_version())
}

pub fn build_channel() -> UpdateChannel {
    updater::channel_of_version(&crate::cli::current_app_version())
}

pub(crate) fn info_string_with<D: DesktopUpdateDriver>(key: &str, peek: bool) -> Option<String> {
    D::info_string(key, peek)
}

pub fn default_string(key: &str) -> Option<String> {
    with_prefs(|prefs| {
        prefs.string(key).or_else(|| {
            (key == updater::CHANNEL_DEFAULTS_KEY && prefs.is_unread())
                .then(|| updater::channel_name(build_channel()).to_owned())
        })
    })
    .flatten()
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
    later(after, updater::retry_switch);
}

pub fn later(after: Duration, job: impl FnOnce() + Send + 'static) {
    later_on(&attached_coordinator(), after, job);
}

pub fn now_secs() -> i64 {
    self::progress::now_secs()
}

pub fn read_feed(b: String, c: UpdateChannel, g: u64, _f: String, _a: Vec<String>) {
    updater::staged_checked(b, c, g, Ok(None))
}

pub(super) fn drop_offer<D: DesktopUpdateDriver>() {
    D::clear_offer();
    set_pending(None);
    self::progress::retire_desktop_ready();
}

fn drop_offer_from_another_channel<D: DesktopUpdateDriver>(current: UpdateChannel) {
    if D::has_offer_on_other_channel(current) {
        drop_offer::<D>();
    }
}

pub(super) fn remember_offer<D: DesktopUpdateDriver>(
    channel: UpdateChannel,
    install: InstallOf<D>,
    offer: &OfferOf<D>,
    downloaded: bool,
) {
    let shown = display_version(D::Backend::offer_version(offer));
    D::record_offer(channel, install, offer);
    set_pending(Some(self::progress::pending_offer(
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
    install: InstallOf<D>,
    session: Session<OfferOf<D>, ReadyOf<D>>,
    install_after: bool,
) {
    if session_id != backend.current_session() {
        return;
    }
    let current = current_channel();
    drop_offer_from_another_channel::<D>(current);
    if channel != current {
        log::info!(
            "[updater] dropped a {} check's result after the switch to {}",
            updater::channel_name(channel),
            updater::channel_name(current)
        );
        note_later(SwitchEvent::finished(false, Some(session_id)));
        return settle_now();
    }
    let mut ready_to_install = None;
    match session {
        Session::UpToDate { newer_than_latest } => {
            updater::clear_install_when_ready_for(Some(session_id));
            drop_offer::<D>();
            note_desktop_up_to_date(newer_than_latest, session_id);
        }
        Session::Found(offer) => {
            let downloaded = backend.ready(channel).is_some_and(|ready| {
                D::Backend::same_release(D::Backend::ready_offer(&ready), &offer)
            });
            remember_offer::<D>(channel, install.clone(), &offer, downloaded);
            note_later(SwitchEvent::finished(false, Some(session_id)));
            if install_after {
                D::on_found_install_after(&install, &offer);
            }
        }
        Session::Ready(ready) => {
            let version = D::Backend::offer_version(D::Backend::ready_offer(&ready)).to_owned();
            if D::should_count_download(&version) {
                ardia_telemetry::counts::count(D::LABELS.downloads);
            }
            remember_offer::<D>(channel, install, D::Backend::ready_offer(&ready), true);
            note_desktop_ready(channel, &version, session_id);
            if updater::take_install_when_ready_for(Some(session_id)) || install_after {
                ready_to_install = Some(ready);
            }
        }
        Session::Failed(failure) => {
            updater::clear_install_when_ready_for(Some(session_id));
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
        !self.backend.busy()
    }

    pub fn session_in_progress(&self) -> bool {
        self.backend.busy()
    }

    pub fn current_session(&self) -> Option<u64> {
        Some(self.backend.current_session())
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
        Some(self.backend.feed_url(current_channel()))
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
        if let Some(session) = self.backend.active_session() {
            updater::set_install_when_ready_for(Some(session));
            return true;
        }
        updater::clear_install_when_ready();
        let channel = current_channel();
        drop_offer_from_another_channel::<D>(channel);
        if let Some(ready) = self.backend.ready(channel) {
            D::install_ready(attached_coordinator(), &self.backend, ready, channel);
            return true;
        }
        if D::handle_install_without_ready(channel) {
            return true;
        }
        if let Some(session) = self.begin(true, true) {
            updater::set_install_when_ready_for(Some(session));
        }
        true
    }

    fn begin(&self, fetch_package: bool, install_after: bool) -> Option<u64> {
        if D::installed_awaiting_relaunch() {
            log::info!("[updater] an installed update waits for Ardia to relaunch");
            note_later(SwitchEvent::finished(false, None));
            return None;
        }
        let previous = self.backend.current_session();
        let fetch_package = fetch_package || updater::install_when_ready_for(Some(previous));
        let (backend, probe) = (self.backend.clone(), self.backend.clone());
        let coordinator = attached_coordinator();
        let channel = current_channel();
        let mut report =
            desktop_progress_reporter(coordinator.clone(), channel, move || probe.active_session());
        let started = self.backend.begin_with_progress(
            channel,
            fetch_package,
            move |offer, got, total| report(D::Backend::offer_version(offer), got, total),
            move |id, install, session| {
                finish_check::<D>(&coordinator, backend, move |b| {
                    deliver_outcome::<D>(b, channel, id, install, session, install_after)
                })
            },
        );
        if let Some(session) = started {
            updater::transfer_install_when_ready(Some(previous), Some(session));
            ardia_telemetry::counts::count(D::LABELS.checks);
        } else if self.backend.busy() {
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

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use ardia_ui::host::{PendingUpdate, SwitchPhase};
    use parking_lot::Mutex;

    use super::*;
    use crate::coordinator::CoordinatorConfig;
    use crate::updater;
    use crate::updater::SwitchCheck;
    use crate::windows_updates::Failure;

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

    type FinishCallback = Box<dyn FnOnce(u64, (), Session<FakeOffer, FakeReady>) + Send + 'static>;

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
        channel_feeds: bool,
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

        fn windows(feed_base: &str) -> Self {
            let backend = Self::new(feed_base);
            backend.0.lock().channel_feeds = true;
            backend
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

        fn complete_next(&self, outcome: Session<FakeOffer, FakeReady>) -> u64 {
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
                crate::updater::lifecycle::settle_staged(
                    &mut inner.ready,
                    pending.channel,
                    &outcome,
                    |ready, offer| FakeBackend::same_release(&ready.offer, offer),
                );
            }
            let session = pending.session;
            (pending.finish)(session, (), outcome);
            session
        }
    }

    impl SessionBackend for FakeBackend {
        type Install = ();
        type Offer = FakeOffer;
        type Ready = FakeReady;

        fn busy(&self) -> bool {
            self.0.lock().busy
        }

        fn active_session(&self) -> Option<u64> {
            self.0.lock().active_session
        }

        fn current_session(&self) -> u64 {
            self.0.lock().current_session
        }

        fn ready(&self, channel: UpdateChannel) -> Option<FakeReady> {
            crate::updater::lifecycle::staged_for(&self.0.lock().ready, channel)
        }

        fn feed_url(&self, channel: UpdateChannel) -> String {
            let inner = self.0.lock();
            let name = match (inner.channel_feeds, channel) {
                (false, _) => "appcast.xml",
                (true, UpdateChannel::Stable) => "stable.feed",
                (true, UpdateChannel::Nightly) => "nightly.feed",
            };
            format!("{}{name}", inner.feed_base)
        }

        fn offer_version(offer: &FakeOffer) -> &str {
            &offer.version
        }

        fn ready_offer(ready: &FakeReady) -> &FakeOffer {
            &ready.offer
        }

        fn same_release(staged: &FakeOffer, offered: &FakeOffer) -> bool {
            staged.version == offered.version && staged.build == offered.build
        }

        fn begin_with_progress(
            &self,
            channel: UpdateChannel,
            fetch_package: bool,
            _progress: impl FnMut(&FakeOffer, u64, u64) + Send + 'static,
            finish: impl FnOnce(u64, (), Session<FakeOffer, FakeReady>) + Send + 'static,
        ) -> Option<u64> {
            let mut inner = self.0.lock();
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

        fn record_offer(channel: UpdateChannel, _install: (), offer: &FakeOffer) {
            FAKE_LINUX.with(|state| state.borrow_mut().offered = Some((channel, offer.clone())));
        }

        fn should_count_download(version: &str) -> bool {
            !updater::pending_update().is_some_and(|pending| {
                pending.downloaded && pending.version == display_version(version)
            })
        }

        fn on_found_install_after(_install: &(), offer: &FakeOffer) {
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

        fn install_ready(
            _coordinator: Weak<AppCoordinator>,
            backend: &Self::Backend,
            ready: FakeReady,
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

        fn record_offer(channel: UpdateChannel, _install: (), offer: &FakeOffer) {
            FAKE_WINDOWS.with(|state| state.borrow_mut().offered = Some((channel, offer.clone())));
        }

        fn install_ready(
            _coordinator: Weak<AppCoordinator>,
            backend: &Self::Backend,
            ready: FakeReady,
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
        let session1 = backend.complete_next(Session::Found(managed_offer.clone()));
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
            Session::Found(managed_offer),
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
            Session::Ready(ready.clone()),
            false,
        );
        deliver_outcome::<FakeLinuxDriver>(
            &backend,
            UpdateChannel::Stable,
            session1,
            (),
            Session::Ready(ready.clone()),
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
            Session::UpToDate {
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
        let backend = FakeBackend::windows("https://example.invalid/");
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
            Session::Ready(ready_7400.clone()),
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
            Session::Ready(ready_7400),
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
        let backend = FakeBackend::windows("https://example.invalid/");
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
            Session::Ready(nightly_ready.clone()),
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
            Session::Ready(nightly_ready),
            false,
        );
        assert_eq!(updater::pending_update(), None);
        assert_eq!(take_noted(), vec![SwitchEvent::finished(false, Some(0))]);
    }

    fn start_remembering_the_channel() {
        updater::remember_build_channel(build_channel(), default_string, set_default_string);
    }

    #[test]
    fn starting_while_the_settings_cant_be_read_never_replaces_the_chosen_channel() {
        use crate::windows_updates::unreadable::{hold_unreadable, let_read};
        let other = match build_channel() {
            UpdateChannel::Stable => "nightly",
            UpdateChannel::Nightly => "stable",
        };
        for (picked_meanwhile, kept) in [(false, other), (true, "picked")] {
            let data = tempfile::tempdir().unwrap();
            let path = data.path().join(PREFS_FILE);
            std::fs::write(&path, format!(r#"{{"ACUpdateChannel": "{other}"}}"#)).unwrap();
            let held = hold_unreadable(&path);
            set_attached_for_test(Some(data.path().to_path_buf()));
            start_remembering_the_channel();
            set_default_string("customKey", "value");
            if picked_meanwhile {
                set_default_string(updater::CHANNEL_DEFAULTS_KEY, "picked");
            }
            let session = default_string(updater::CHANNEL_DEFAULTS_KEY);
            let_read(held, &path);
            assert_eq!(with_prefs(|prefs| prefs.flush()), Some(Flushed::Saved));
            assert_eq!(
                default_string(updater::CHANNEL_DEFAULTS_KEY),
                session,
                "the session keeps its channel when the file can be read again"
            );
            let saved = Prefs::open(Some(path));
            assert_eq!(
                saved.string(updater::CHANNEL_DEFAULTS_KEY).as_deref(),
                Some(kept)
            );
            assert_eq!(saved.string("customKey").as_deref(), Some("value"));
            set_attached_for_test(None);
        }
        let fresh = tempfile::tempdir().unwrap();
        set_attached_for_test(Some(fresh.path().to_path_buf()));
        start_remembering_the_channel();
        assert_eq!(
            with_prefs(|prefs| prefs.string(updater::CHANNEL_DEFAULTS_KEY))
                .flatten()
                .as_deref(),
            Some(updater::channel_name(build_channel())),
        );
        set_attached_for_test(None);
    }

    #[test]
    fn no_change_ever_writes_over_settings_that_cant_be_read_even_after_quitting() {
        use crate::windows_updates::unreadable::{hold_unreadable, let_read};
        let before = br#"{"ACUpdateChannel":"nightly","kept":"yes","SUAutomaticallyUpdate":false}"#;
        let changes: [(&str, fn()); 6] = [
            ("text", || set_default_string("text", "new")),
            ("flag", || set_default_bool("flag", true)),
            ("number", || set_default_integer("number", 7)),
            ("cleared", || {
                with_prefs(|prefs| prefs.set("cleared", Value::Null));
            }),
            ("start", start_remembering_the_channel),
            ("several", || {
                set_default_integer("several", 1);
                set_default_integer("several", 2);
            }),
        ];
        for (name, change) in changes {
            let data = tempfile::tempdir().unwrap();
            let path = data.path().join(PREFS_FILE);
            std::fs::write(&path, before).unwrap();
            let held = hold_unreadable(&path);
            set_attached_for_test(Some(data.path().to_path_buf()));
            change();
            flush_settings(Duration::from_secs(60));
            let_read(held, &path);
            assert_eq!(
                with_prefs(|prefs| prefs.flush()),
                Some(Flushed::Saved),
                "{name}"
            );
            assert_eq!(std::fs::read(&path).unwrap(), before, "{name}");
            set_attached_for_test(None);
        }
    }

    #[test]
    fn a_save_refused_while_quitting_is_never_tried_again() {
        let data = tempfile::tempdir().unwrap();
        let path = data.path().join(PREFS_FILE);
        std::fs::write(&path, br#"{"kept":"yes"}"#).unwrap();
        set_attached_for_test(Some(data.path().to_path_buf()));
        let refused = ardia_fs::durable::refuse_writes_to(&path);
        set_default_string(updater::CHANNEL_DEFAULTS_KEY, "nightly");
        assert_eq!(with_prefs(|prefs| prefs.flush()), Some(Flushed::Refused));
        drop(refused);
        set_default_bool("later", true);
        assert_eq!(
            with_prefs(|prefs| prefs.flush()),
            Some(Flushed::Saved),
            "nothing is owed any more: the next Ardia may own the file by now"
        );
        assert_eq!(std::fs::read(&path).unwrap(), br#"{"kept":"yes"}"#);
        set_attached_for_test(None);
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
        let session_a = backend.complete_next(Session::UpToDate {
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
            Session::Failed(Failure::Status(503)),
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
        backend.complete_next(Session::Ready(ready));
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
        backend.complete_next(Session::Failed(Failure::Download("reset".to_owned())));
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
