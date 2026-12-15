#[cfg(windows)]
use std::cell::Cell;
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::Duration;

use ardia_ui::host::UpdateChannel;
#[cfg(windows)]
use base64::Engine as _;
use serde_json::Value;

use super::{
    SwitchEvent, current_channel, display_version, note_later, notify_updates, set_pending,
    settle_now,
};
use crate::coordinator::AppCoordinator;
#[cfg(target_os = "linux")]
use crate::linux_update_kind as kind;
#[cfg(target_os = "linux")]
use crate::linux_updates as updates;
pub(crate) use crate::updater_progress::later_on;
use crate::updater_progress::{
    DESKTOP_LABELS as LABELS, desktop_progress_reporter, note_desktop_failed, note_desktop_ready,
    note_desktop_up_to_date,
};
#[cfg(windows)]
use crate::windows_updates as updates;
use crate::windows_updates::Prefs;
use updates::{Backend, Install, Ready, Session};

const AUTOMATIC_CHECKS_KEY: &str = "SUEnableAutomaticChecks";
const AUTOMATIC_DOWNLOADS_KEY: &str = "SUAutomaticallyUpdate";
#[cfg(target_os = "linux")]
const AUTOMATIC_DOWNLOADS_PREF: &str = AUTOMATIC_DOWNLOADS_KEY;
#[cfg(windows)]
const AUTOMATIC_DOWNLOADS_PREF: &str = AUTOMATIC_CHECKS_KEY;
const LAST_CHECK_MS_KEY: &str = "ACUpdateLastCheckMs";
#[cfg(windows)]
pub const INSTALL_FAILED_KEY: &str = "ACUpdateInstallFailedBuild";
#[cfg(windows)]
const INSTALL_RETRY_AFTER: Duration = Duration::from_secs(60);

pub(crate) struct Attached {
    pub(crate) coordinator: Weak<AppCoordinator>,
    pub(crate) data_dir: Option<PathBuf>,
    #[cfg(target_os = "linux")]
    pub(crate) scratch: bool,
    #[cfg(target_os = "linux")]
    pub(crate) named_data_dir: bool,
    #[cfg(target_os = "linux")]
    pub(crate) background: bool,
}

thread_local! {
    static ATTACHED: RefCell<Option<Attached>> = const { RefCell::new(None) };
    static PREFS: RefCell<Option<Prefs>> = const { RefCell::new(None) };
    #[cfg(windows)]
    static INSTALL: RefCell<Option<Option<Install>>> = const { RefCell::new(None) };
    #[cfg(windows)]
    static OFFERED: Cell<Option<(UpdateChannel, u64)>> = const { Cell::new(None) };
    #[cfg(windows)]
    static INSTALLING: Cell<bool> = const { Cell::new(false) };
}

pub fn attach(coordinator: &Arc<AppCoordinator>) {
    let config = coordinator.config();
    let data_dir = config.data_dir.clone();
    PREFS.with(|prefs| {
        *prefs.borrow_mut() = Some(Prefs::open(
            data_dir.as_ref().map(|dir| dir.join(updates::PREFS_FILE)),
        ))
    });
    ATTACHED.with(|attached| {
        *attached.borrow_mut() = Some(Attached {
            coordinator: coordinator.weak(),
            data_dir,
            #[cfg(target_os = "linux")]
            scratch: config.scratch,
            #[cfg(target_os = "linux")]
            named_data_dir: kind::names_data_dir(config),
            #[cfg(target_os = "linux")]
            background: config.background,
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

#[cfg(windows)]
fn install() -> Option<Install> {
    INSTALL.with(|slot| {
        slot.borrow_mut()
            .get_or_insert_with(updates::read_current_install)
            .clone()
    })
}

#[cfg(windows)]
fn peek_install() -> Option<Install> {
    INSTALL
        .with(|slot| slot.borrow().clone())
        .unwrap_or_else(updates::read_current_install)
}

fn with_prefs<T>(run: impl FnOnce(&mut Prefs) -> T) -> Option<T> {
    PREFS.with(|prefs| prefs.borrow_mut().as_mut().map(run))
}

fn pref_bool(key: &str, fallback: bool) -> bool {
    with_prefs(|prefs| prefs.flag(key))
        .flatten()
        .unwrap_or(fallback)
}

#[cfg(windows)]
fn feed() -> updates::Feed {
    updates::Feed::release(super::Updater::feed_override())
}

pub fn held_update_dropped() {
    #[cfg(windows)]
    INSTALLING.with(|installing| installing.set(false));
}

pub fn remember_install_failure(_build: u64) {
    #[cfg(windows)]
    set_default_integer(INSTALL_FAILED_KEY, _build as i64);
}

pub fn after_launch(_coordinator: &AppCoordinator) {
    #[cfg(windows)]
    if let Some(build) = default_string(INSTALL_FAILED_KEY) {
        with_prefs(|prefs| prefs.set(INSTALL_FAILED_KEY, Value::Null));
        log::info!("[updater] the installer for build {build} didn't start when Ardia last quit");
        if !_coordinator.show_update_notice(updates::install_failure_notice()) {
            log::info!("[updater] no window to tell about the failed update");
        }
    }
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

pub fn channel_switched(channel: UpdateChannel) {
    super::set_install_when_ready(false);
    drop_offer_from_another_channel(channel);
    if super::pending_update().is_some_and(|pending| pending.in_progress()) {
        set_pending(None);
    }
    #[cfg(windows)]
    if let Some(coordinator) = attached_coordinator().upgrade() {
        coordinator.drop_held_update_off_channel(channel);
    }
}

pub fn short_version() -> Option<String> {
    Some(crate::cli::current_app_version())
}

pub fn build_channel() -> UpdateChannel {
    super::channel_of_version(&crate::cli::current_app_version())
}

pub fn info_string(key: &str) -> Option<String> {
    info_string_for(key, false)
}

pub fn info_string_peek(key: &str) -> Option<String> {
    info_string_for(key, true)
}

#[cfg(target_os = "linux")]
fn info_string_for(key: &str, _peek: bool) -> Option<String> {
    kind::info_string(key, data_dir().is_some())
}

#[cfg(windows)]
fn info_string_for(key: &str, peek: bool) -> Option<String> {
    let refused_override = super::Updater::feed_override()
        .is_some_and(|feed| !ardia_update_core::is_valid_windows_published_under(&feed));
    if refused_override || data_dir().is_none() {
        return None;
    }
    let current = if peek { peek_install() } else { install() };
    current?;
    match key {
        "SUFeedURL" => Some(feed().base),
        "SUPublicEDKey" => Some(base64::engine::general_purpose::STANDARD.encode(feed().key)),
        _ => None,
    }
}

#[cfg(all(test, windows))]
pub fn attach_for_test(data_dir: Option<PathBuf>, install: Option<Install>) {
    PREFS.with(|prefs| {
        *prefs.borrow_mut() = data_dir
            .as_ref()
            .map(|dir| Prefs::open(Some(dir.join(updates::PREFS_FILE))))
    });
    ATTACHED.with(|attached| {
        *attached.borrow_mut() = data_dir.map(|data_dir| Attached {
            coordinator: Weak::new(),
            data_dir: Some(data_dir),
        })
    });
    INSTALL.with(|slot| *slot.borrow_mut() = Some(install));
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

fn drop_offer() {
    #[cfg(target_os = "linux")]
    kind::clear_found();
    #[cfg(windows)]
    OFFERED.with(|offered| offered.set(None));
    set_pending(None);
    crate::updater_progress::retire_desktop_ready();
}

#[cfg(windows)]
fn drop_offer_if(drops: impl FnOnce(UpdateChannel, u64) -> bool) {
    if OFFERED
        .with(Cell::get)
        .is_some_and(|(channel, build)| drops(channel, build))
    {
        drop_offer();
    }
}

fn drop_offer_from_another_channel(current: UpdateChannel) {
    #[cfg(target_os = "linux")]
    if kind::has_other_channel_found(current) {
        drop_offer();
    }
    #[cfg(windows)]
    drop_offer_if(|channel, _| channel != current);
}

fn remember_offer(
    channel: UpdateChannel,
    #[cfg(target_os = "linux")] install: Install,
    offer: &updates::Offer,
    downloaded: bool,
) {
    let shown = display_version(&offer.version);
    #[cfg(target_os = "linux")]
    kind::set_found(channel, install, offer.clone());
    #[cfg(windows)]
    OFFERED.with(|offered| offered.set(Some((channel, offer.build))));
    set_pending(Some(crate::updater_progress::pending_offer(
        shown.clone(),
        downloaded,
    )));
    if !downloaded {
        note_later(SwitchEvent::RetireReady);
    }
    note_later(SwitchEvent::Found(shown));
}

pub(crate) fn deliver(
    backend: &Backend,
    channel: UpdateChannel,
    session_id: u64,
    #[cfg(target_os = "linux")] install: Install,
    session: Session,
    install_after: bool,
) {
    if session_id != backend.current_session() {
        return;
    }
    let current = current_channel();
    drop_offer_from_another_channel(current);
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
        #[cfg(target_os = "linux")]
        Session::UpToDate { newer_than_latest } => {
            super::clear_install_when_ready_for(Some(session_id));
            drop_offer();
            note_desktop_up_to_date(newer_than_latest, session_id);
        }
        #[cfg(windows)]
        Session::UpToDate => {
            super::clear_install_when_ready_for(Some(session_id));
            drop_offer();
            note_desktop_up_to_date(false, session_id);
        }
        Session::Found(offer) => {
            #[cfg(target_os = "linux")]
            let downloaded = backend
                .ready(channel)
                .is_some_and(|ready| ready.offer.version == offer.version);
            #[cfg(windows)]
            let downloaded = backend
                .ready(channel)
                .is_some_and(|ready| ready.offer.build == offer.build);
            #[cfg(target_os = "linux")]
            remember_offer(channel, install.clone(), &offer, downloaded);
            #[cfg(windows)]
            remember_offer(channel, &offer, downloaded);
            note_later(SwitchEvent::finished(false, Some(session_id)));
            #[cfg(target_os = "linux")]
            if install_after {
                kind::show_offer(&install, &offer);
            }
        }
        Session::Ready(ready) => {
            #[cfg(target_os = "linux")]
            if !super::pending_update().is_some_and(|pending| {
                pending.downloaded && pending.version == display_version(&ready.offer.version)
            }) {
                ardia_telemetry::counts::count(LABELS.1);
            }
            #[cfg(windows)]
            ardia_telemetry::counts::count(LABELS.1);
            #[cfg(target_os = "linux")]
            remember_offer(channel, install, &ready.offer, true);
            #[cfg(windows)]
            remember_offer(channel, &ready.offer, true);
            note_desktop_ready(channel, &ready.offer.version, session_id);
            if super::take_install_when_ready_for(Some(session_id)) || install_after {
                ready_to_install = Some(ready);
            }
        }
        Session::Failed(failure) => {
            super::clear_install_when_ready_for(Some(session_id));
            note_desktop_failed(failure.downloading(), failure.describe(), session_id);
        }
    }
    settle_now();
    notify_updates();
    if let Some(ready) = ready_to_install {
        install_ready(backend, ready, channel);
    }
}

fn install_ready(backend: &Backend, ready: Ready, channel: UpdateChannel) {
    let coordinator = attached_coordinator();
    #[cfg(target_os = "linux")]
    kind::install_ready(coordinator, backend, ready, channel);
    #[cfg(windows)]
    {
        let after = backend.clone();
        if INSTALLING.with(|installing| installing.replace(true)) {
            return;
        }
        let started = crate::counted::thread_under(
            "windows-update-install",
            crate::counted::token(),
            move || {
                let build = ready.offer.build;
                let held = updates::hold(&ready, channel);
                later_on(&coordinator, Duration::ZERO, move || {
                    held_for_quit(&after, channel, build, held)
                });
            },
        );
        if let Err(problem) = started {
            INSTALLING.with(|installing| installing.set(false));
            log::warn!("[updater] couldn't check the Windows update before installing: {problem}");
        }
    }
}

#[cfg(windows)]
pub fn held_for_quit(
    backend: &Backend,
    channel: UpdateChannel,
    build: u64,
    held: Result<updates::Held, updates::Failure>,
) {
    match held {
        Ok(held) => {
            log::info!(
                "[updater] build {} is verified and held; it installs once Ardia has quit",
                held.ready().offer.build
            );
            let kept = attached_coordinator().upgrade().is_some_and(|coordinator| {
                coordinator.hold_update_for_quit(held, current_channel())
            });
            if kept {
                later(INSTALL_RETRY_AFTER, held_update_dropped);
            } else {
                held_update_dropped();
            }
        }
        Err(failure) => {
            held_update_dropped();
            backend.forget_ready_of(channel, build);
            if channel != current_channel() {
                log::info!(
                    "[updater] a {} update that no longer applies failed its check: {}",
                    super::channel_name(channel),
                    failure.describe()
                );
            } else {
                ardia_telemetry::counts::count("windows_update_install_failures");
                log::warn!(
                    "[updater] the Windows update didn't install: {}",
                    failure.describe()
                );
                drop_offer_if(|offered_on, offered| offered_on == channel && offered == build);
            }
        }
    }
}

fn finish_check(
    coordinator: &Weak<AppCoordinator>,
    backend: Backend,
    run: impl FnOnce(&Backend) + Send + 'static,
) {
    later_on(coordinator, Duration::ZERO, move || {
        set_default_integer(LAST_CHECK_MS_KEY, now_secs().saturating_mul(1000));
        run(&backend);
    });
}

pub struct Sparkle {
    backend: Backend,
}

impl Sparkle {
    #[cfg(target_os = "linux")]
    pub fn available() -> bool {
        data_dir().is_some()
    }

    #[cfg(windows)]
    pub fn available() -> bool {
        data_dir().is_some() && peek_install().is_some()
    }

    pub fn start() -> Option<Sparkle> {
        let downloads = data_dir()?.join(updates::DOWNLOADS_FOLDER);
        let transport = crate::net::shared_when_first_used()?;
        #[cfg(target_os = "linux")]
        let backend = Backend::new(
            kind::feed()?,
            std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(PathBuf::from)),
            updates::helper_env(|name| std::env::var(name).ok()),
            downloads,
            transport,
        );
        #[cfg(windows)]
        let backend = Backend::new(install()?, feed(), downloads, transport);
        Some(Sparkle { backend })
    }

    pub fn automatic_checks(&self) -> bool {
        pref_bool(AUTOMATIC_CHECKS_KEY, true)
    }

    pub fn automatic_downloads(&self) -> bool {
        pref_bool(AUTOMATIC_DOWNLOADS_PREF, true)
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
        drop_offer_from_another_channel(current_channel());
        note_later(SwitchEvent::ManualStarted(current_channel()));
        self.begin(true, false);
    }

    pub fn check_in_background(&self) {
        self.begin(self.automatic_downloads(), false);
    }

    #[cfg(target_os = "linux")]
    pub fn feed_url(&self) -> Option<String> {
        Some(self.backend.feed_url())
    }

    #[cfg(windows)]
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
        #[cfg(target_os = "linux")]
        if kind::installed_awaiting_relaunch() {
            kind::quit_to_relaunch();
            return true;
        }
        if let Some(session) = self.backend.active_session() {
            super::set_install_when_ready_for(Some(session));
            return true;
        }
        super::clear_install_when_ready();
        let channel = current_channel();
        drop_offer_from_another_channel(channel);
        if let Some(ready) = self.backend.ready(channel) {
            install_ready(&self.backend, ready, channel);
            return true;
        }
        #[cfg(target_os = "linux")]
        if kind::show_found_steps(channel) {
            return true;
        }
        if let Some(session) = self.begin(true, true) {
            super::set_install_when_ready_for(Some(session));
        }
        true
    }

    fn begin(&self, fetch_package: bool, install_after: bool) -> Option<u64> {
        #[cfg(target_os = "linux")]
        if kind::installed_awaiting_relaunch() {
            log::info!("[updater] an installed update waits for Ardia to relaunch");
            note_later(SwitchEvent::finished(false, None));
            return None;
        }
        let previous = self.backend.current_session();
        let fetch_package = fetch_package || super::install_when_ready_for(Some(previous));
        let (backend, probe) = (self.backend.clone(), self.backend.clone());
        let coordinator = attached_coordinator();
        let channel = current_channel();
        let mut report =
            desktop_progress_reporter(coordinator.clone(), channel, move || probe.active_session());
        let on_progress = move |o: &updates::Offer, got, total| report(&o.version, got, total);
        #[cfg(target_os = "linux")]
        let started = self.backend.begin_with_progress(
            channel,
            crate::cli::current_app_version(),
            fetch_package,
            on_progress,
            move |id, install, s| {
                finish_check(&coordinator, backend, move |b| {
                    deliver(b, channel, id, install, s, install_after)
                })
            },
        );
        #[cfg(windows)]
        let started =
            self.backend
                .begin_with_progress(channel, fetch_package, on_progress, move |id, s| {
                    finish_check(&coordinator, backend, move |b| {
                        deliver(b, channel, id, s, install_after)
                    })
                });
        if let Some(session) = started {
            super::transfer_install_when_ready(Some(previous), Some(session));
            ardia_telemetry::counts::count(LABELS.4);
        } else if self.backend.busy() {
            log::info!("[updater] a {} update check is already running", LABELS.0);
        } else {
            note_later(SwitchEvent::finished(true, None));
        }
        started
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;
    use crate::linux_update_kind::{
        FOUND, Found, InstallKind, PackageManager, RELAUNCH, RpmRepositories, UpdateNotice,
        finish_install, installed_awaiting_relaunch, names_data_dir, present_with,
        relaunch_command, shows_steps, take_relaunch,
    };

    static RELAUNCH_TESTS: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

    fn keep_offer(
        channel: UpdateChannel,
        install: Install,
        offer: updates::Offer,
        downloaded: bool,
    ) {
        remember_offer(channel, install, &offer, downloaded);
    }

    fn notice(manager: Option<PackageManager>) -> UpdateNotice {
        UpdateNotice {
            title: "Ardia 0.2.99 is available".to_owned(),
            message: "You have Ardia 0.2.51.".to_owned(),
            release_page: kind::release_page("0.2.99"),
            manager,
        }
    }

    #[test]
    fn a_managed_offer_is_counted_only_when_its_alert_opens_under_the_check_consent() {
        let _started = crate::telemetry::test_client::start_isolated(true);
        let consent = ardia_telemetry::consent_now();
        let opened: Rc<RefCell<Vec<String>>> = Rc::default();
        let mut answers: Vec<Box<dyn FnMut(usize)>> = Vec::new();
        let carried =
            ardia_telemetry::counts::counting_under(consent.clone(), crate::counted::carried);
        ardia_telemetry::counts::counting_under(None, || {
            assert!(!present_with(
                notice(Some(PackageManager::Rpm)),
                carried.clone(),
                |_| Ok(()),
                |_, _| Err(anyhow::anyhow!("no display"))
            ));
            for (manager, choice) in [
                (PackageManager::Rpm, 0),
                (PackageManager::Rpm, 1),
                (PackageManager::Pacman, 0),
                (PackageManager::Pacman, 1),
            ] {
                let opened = opened.clone();
                assert!(present_with(
                    notice(Some(manager)),
                    carried.clone(),
                    move |url| {
                        opened.borrow_mut().push(url.to_owned());
                        Ok(())
                    },
                    |alert, answer| {
                        assert_eq!((alert.buttons.len(), alert.cancel), (2, 1));
                        answers.push(answer);
                        Ok(())
                    },
                ));
                assert!(present_with(
                    notice(Some(PackageManager::Rpm)),
                    carried.clone(),
                    |_| Ok(()),
                    |_, _| panic!("a second alert opened while one was up"),
                ));
                (answers.last_mut().unwrap())(choice);
            }
        });
        assert_eq!(
            *opened.borrow(),
            [
                kind::release_page("0.2.99"),
                kind::ARCH_INSTRUCTIONS.to_owned()
            ]
        );
        let counts = ardia_telemetry::counts::take(consent.as_ref());
        let field = |name: &str| {
            counts
                .get(name)
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0)
        };
        assert_eq!(field("linux_update_offers_rpm"), 2, "{counts:?}");
        assert_eq!(field("linux_update_release_page_opens"), 1, "{counts:?}");
        assert_eq!(field("linux_update_offers_pacman"), 2, "{counts:?}");
        assert_eq!(
            field("linux_update_arch_instructions_opens"),
            1,
            "{counts:?}"
        );
        assert_eq!(field("linux_update_notices_dismissed"), 2, "{counts:?}");
    }

    #[test]
    fn an_offer_from_the_channel_left_is_dropped_on_a_switch() {
        let _serial = RELAUNCH_TESTS.lock();
        set_pending(None);
        keep_offer(
            UpdateChannel::Nightly,
            Install {
                kind: InstallKind::Managed,
                manager: PackageManager::Rpm,
                repositories: RpmRepositories::NONE,
            },
            updates::Offer {
                version: "0.2.99-nightly.1".to_owned(),
                manifest: Vec::new(),
                signature: Vec::new(),
                package: None,
            },
            false,
        );
        assert!(super::super::pending_update().is_some());
        channel_switched(UpdateChannel::Nightly);
        assert!(super::super::pending_update().is_some());
        channel_switched(UpdateChannel::Stable);
        assert_eq!(super::super::pending_update(), None);
        assert!(FOUND.with(|found| found.borrow().is_none()));
    }

    fn backend_in(lib: &std::path::Path, downloads: &std::path::Path) -> Backend {
        Backend::new(
            updates::Feed::release(),
            Some(lib.to_path_buf()),
            updates::helper_env(|_| None),
            downloads.to_path_buf(),
            crate::net::stub::StubTransport::new(Box::new(|_, _, _| crate::net::Reply::default())),
        )
    }

    fn ready_in(downloads: &std::path::Path) -> Ready {
        let folder = downloads.join("0.2.99");
        std::fs::create_dir_all(&folder).unwrap();
        Ready {
            offer: updates::Offer {
                version: "0.2.99".to_owned(),
                manifest: Vec::new(),
                signature: Vec::new(),
                package: None,
            },
            kind: ardia_update_core::PackageKind::Deb,
            folder,
        }
    }

    #[test]
    fn update_shows_steps_only_for_an_install_whose_kind_was_read() {
        let found = |kind| Found {
            channel: UpdateChannel::Stable,
            install: Install {
                kind,
                manager: PackageManager::Rpm,
                repositories: RpmRepositories::NONE,
            },
            offer: updates::Offer {
                version: "0.2.99".to_owned(),
                manifest: Vec::new(),
                signature: Vec::new(),
                package: None,
            },
        };
        assert!(shows_steps(
            &found(InstallKind::Managed),
            UpdateChannel::Stable
        ));
        assert!(!shows_steps(
            &found(InstallKind::Managed),
            UpdateChannel::Nightly
        ));
        assert!(
            !shows_steps(&found(InstallKind::HelperFailed), UpdateChannel::Stable),
            "a kind the helper couldn't report is read again instead"
        );
    }

    #[test]
    fn the_relaunch_names_the_data_folder_only_when_the_launch_did() {
        let launched = |scratch, data_dir_from_env| crate::coordinator::CoordinatorConfig {
            scratch,
            data_dir_from_env,
            ..crate::coordinator::CoordinatorConfig::default()
        };
        assert!(
            !names_data_dir(&launched(false, false)),
            "the default folder, or --data-dir over ARDIA_DATA_DIR naming it"
        );
        assert!(
            names_data_dir(&launched(false, true)),
            "ARDIA_DATA_DIR naming the default folder"
        );
        assert!(
            names_data_dir(&launched(true, false)),
            "a scratch folder from --data-dir"
        );
    }

    fn pending_downloaded() -> Option<bool> {
        super::super::pending_update().map(|pending| pending.downloaded)
    }

    #[test]
    fn an_install_relaunches_only_through_the_quit_it_asked_for_and_failures_keep_the_right_state()
    {
        let _serial = RELAUNCH_TESTS.lock();
        use std::os::unix::fs::PermissionsExt;
        let lib = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let launcher = lib.path().join(updates::LAUNCHER);
        std::fs::write(&launcher, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755)).unwrap();
        ATTACHED.with(|attached| {
            *attached.borrow_mut() = Some(Attached {
                coordinator: Weak::new(),
                data_dir: Some(data.path().to_path_buf()),
                scratch: false,
                named_data_dir: true,
                background: true,
            })
        });
        let downloads = data.path().join(updates::DOWNLOADS_FOLDER);
        let backend = backend_in(lib.path(), &downloads);
        *RELAUNCH.lock() = None;
        set_pending(None);

        finish_install(
            &backend,
            ready_in(&downloads),
            current_channel(),
            updates::Installed::Failed("cancelled"),
        );
        assert_eq!(
            pending_downloaded(),
            None,
            "a dismissed password prompt changes nothing"
        );
        assert!(!installed_awaiting_relaunch());

        finish_install(
            &backend,
            ready_in(&downloads),
            current_channel(),
            updates::Installed::Failed("checksum"),
        );
        assert_eq!(
            pending_downloaded(),
            Some(false),
            "a thrown-away download leaves the offer to download again"
        );
        let mut switch_after_discard = super::super::SwitchCheck::default();
        switch_after_discard.handle(SwitchEvent::Ready {
            channel: current_channel(),
            version: Some("0.2.99".into()),
        });
        for event in super::super::NOTED.with(|noted| std::mem::take(&mut *noted.borrow_mut())) {
            switch_after_discard.handle(event);
        }
        assert_eq!(switch_after_discard.report(), None);

        finish_install(
            &backend,
            ready_in(&downloads),
            current_channel(),
            updates::Installed::Failed("missing"),
        );
        assert_eq!(
            pending_downloaded(),
            Some(false),
            "a download the helper couldn't read is checked again"
        );
        assert!(
            downloads.join("0.2.99").exists(),
            "its files are kept for that check"
        );

        finish_install(
            &backend,
            ready_in(&downloads),
            current_channel(),
            updates::Installed::Done,
        );
        assert_eq!(
            pending_downloaded(),
            Some(true),
            "an installed update keeps the button lit until Ardia relaunches"
        );
        assert!(installed_awaiting_relaunch());
        channel_switched(UpdateChannel::Nightly);
        channel_switched(UpdateChannel::Stable);
        assert_eq!(
            pending_downloaded(),
            Some(true),
            "a channel switch doesn't hide an update that's already installed"
        );
        let sparkle = Sparkle {
            backend: backend.clone(),
        };
        assert!(sparkle.install());
        assert!(
            !backend.busy(),
            "Update after an install only asks to quit again"
        );
        sparkle.check_in_background();
        assert!(
            !backend.busy(),
            "no check runs while an installed update waits"
        );

        assert!(
            take_relaunch(false).is_none(),
            "another quit doesn't relaunch"
        );
        let relaunch = take_relaunch(true).expect("the quit to relaunch takes it");
        assert_eq!(relaunch.program, launcher);
        assert!(take_relaunch(true).is_none());
        let (lifeline, _keep) = std::io::pipe().unwrap();
        let command = relaunch_command(&relaunch, lifeline);
        let envs: Vec<(String, Option<String>)> = command
            .get_envs()
            .map(|(name, value)| {
                (
                    name.to_string_lossy().into_owned(),
                    value.map(|value| value.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert!(envs.contains(&(
            crate::cli::DATA_DIR_ENV.to_owned(),
            Some(data.path().display().to_string())
        )));
        assert!(envs.contains(&(crate::cli::BACKGROUND_ENV.to_owned(), Some("1".to_owned()))));
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(args.contains(&launcher.display().to_string()), "{args:?}");

        finish_install(
            &backend,
            ready_in(&downloads),
            current_channel(),
            updates::Installed::Failed("notNewer"),
        );
        assert!(
            installed_awaiting_relaunch(),
            "an update already on disk relaunches instead of failing"
        );
        *RELAUNCH.lock() = None;
        ATTACHED.with(|attached| *attached.borrow_mut() = None);
        set_pending(None);
    }

    #[test]
    fn obsolete_session_deliver_does_not_clear_newer_sessions_install_request_or_pending() {
        let _serial = RELAUNCH_TESTS.lock();
        let lib = tempfile::tempdir().unwrap();
        let downloads = tempfile::tempdir().unwrap();
        let backend = backend_in(lib.path(), downloads.path());
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let started = backend.begin_with_progress(
            UpdateChannel::Stable,
            "0.2.51".to_owned(),
            false,
            |_, _, _| {},
            move |session, _, _| {
                let _ = done_tx.send(session);
            },
        );
        let session_a = started.expect("session A started");
        assert_eq!(done_rx.recv().unwrap(), session_a);
        let (done_b_tx, done_b_rx) = std::sync::mpsc::channel();
        let session_b = backend
            .begin_with_progress(
                UpdateChannel::Stable,
                "0.2.51".to_owned(),
                false,
                |_, _, _| {},
                move |session, _, _| {
                    let _ = done_b_tx.send(session);
                },
            )
            .expect("session B started");
        assert_eq!(done_b_rx.recv().unwrap(), session_b);
        assert_ne!(session_a, session_b);
        assert_eq!(backend.current_session(), session_b);

        let install = Install {
            kind: InstallKind::Managed,
            manager: PackageManager::Rpm,
            repositories: RpmRepositories::NONE,
        };
        let offer = updates::Offer {
            version: "0.2.99".to_owned(),
            manifest: Vec::new(),
            signature: Vec::new(),
            package: None,
        };
        let downloading = ardia_ui::host::PendingUpdate::downloading("0.2.100", 50, Some(100));
        set_pending(Some(downloading.clone()));
        super::super::set_install_when_ready_for(Some(session_b));

        deliver(
            &backend,
            current_channel(),
            session_a,
            install.clone(),
            Session::Found(offer),
            false,
        );
        deliver(
            &backend,
            current_channel(),
            session_a,
            install.clone(),
            Session::UpToDate {
                newer_than_latest: false,
            },
            false,
        );
        deliver(
            &backend,
            current_channel(),
            session_a,
            install,
            Session::Failed(crate::windows_updates::Failure::Status(503)),
            false,
        );
        assert_eq!(super::super::pending_update(), Some(downloading));
        assert!(super::super::install_when_ready());
        assert!(super::super::take_install_when_ready_for(Some(session_b)));

        super::super::clear_install_when_ready();
        set_pending(None);
    }

    #[test]
    fn manual_recheck_transfers_install_request_to_replacement_session() {
        let _serial = RELAUNCH_TESTS.lock();
        super::super::CHANNEL.with(|channel| channel.set(UpdateChannel::Stable));
        let lib = tempfile::tempdir().unwrap();
        let downloads = tempfile::tempdir().unwrap();
        let backend = backend_in(lib.path(), downloads.path());
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let session_a = backend
            .begin_with_progress(
                UpdateChannel::Stable,
                "0.2.51".to_owned(),
                false,
                |_, _, _| {},
                move |session, _, _| {
                    let _ = done_tx.send(session);
                },
            )
            .expect("session A started");
        assert_eq!(done_rx.recv().unwrap(), session_a);
        assert_eq!(backend.current_session(), session_a);

        set_pending(Some(ardia_ui::host::PendingUpdate::downloading(
            "0.2.99",
            50,
            Some(100),
        )));
        super::super::set_install_when_ready_for(Some(session_a));

        let sparkle = Sparkle {
            backend: backend.clone(),
        };
        sparkle.check();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while backend.busy() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!backend.busy());
        let session_b = backend.current_session();
        assert_ne!(session_b, session_a);

        let install = Install {
            kind: InstallKind::Managed,
            manager: PackageManager::Rpm,
            repositories: RpmRepositories::NONE,
        };
        deliver(
            &backend,
            current_channel(),
            session_a,
            install,
            Session::Ready(ready_in(downloads.path())),
            false,
        );
        assert!(super::super::install_when_ready_for(Some(session_b)));
        assert!(super::super::take_install_when_ready_for(Some(session_b)));
        assert!(!super::super::install_when_ready());

        super::super::NOTED.with(|noted| noted.borrow_mut().clear());
        set_pending(None);
    }

    #[test]
    fn ready_delivery_settles_scheduled_check_before_auto_install() {
        let _serial = RELAUNCH_TESTS.lock();
        super::super::CHANNEL.with(|channel| channel.set(UpdateChannel::Stable));
        let lib = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let downloads = data.path().join(updates::DOWNLOADS_FOLDER);
        let backend = backend_in(lib.path(), &downloads);
        PREFS.with(|prefs| {
            *prefs.borrow_mut() = Some(Prefs::open(Some(data.path().join(updates::PREFS_FILE))));
        });
        set_default_string(super::super::FAILURES_DEFAULTS_KEY, "3");

        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let session_a = backend
            .begin_with_progress(
                UpdateChannel::Stable,
                "0.2.51".to_owned(),
                false,
                |_, _, _| {},
                move |session, _, _| {
                    let _ = done_tx.send(session);
                },
            )
            .expect("session A started");
        assert_eq!(done_rx.recv().unwrap(), session_a);

        let mut updater = super::super::Updater::new(true, true);
        updater.sparkle = Some(Sparkle {
            backend: backend.clone(),
        });
        updater.scheduled_check = Some(crate::update_cadence::Cadence::Normal);
        super::super::UPDATER.with(|slot| *slot.borrow_mut() = Some(updater));
        super::super::NOTED.with(|noted| noted.borrow_mut().clear());
        super::super::set_install_when_ready_for(Some(session_a));

        let install = Install {
            kind: InstallKind::Managed,
            manager: PackageManager::Rpm,
            repositories: RpmRepositories::NONE,
        };
        deliver(
            &backend,
            current_channel(),
            session_a,
            install,
            Session::Ready(ready_in(&downloads)),
            false,
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while backend.busy() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }

        assert_eq!(backend.current_session(), session_a);
        assert_eq!(
            default_string(super::super::FAILURES_DEFAULTS_KEY).as_deref(),
            Some("0")
        );
        super::super::UPDATER.with(|slot| {
            assert_eq!(slot.borrow().as_ref().unwrap().scheduled_check, None);
            *slot.borrow_mut() = None;
        });
        PREFS.with(|prefs| *prefs.borrow_mut() = None);
        super::super::NOTED.with(|noted| noted.borrow_mut().clear());
        super::super::clear_install_when_ready();
        set_pending(None);
    }
}
