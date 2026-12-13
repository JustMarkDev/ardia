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
    PendingUpdate, SwitchEvent, current_channel, display_version, note_later, set_pending,
    settle_now,
};
use crate::coordinator::AppCoordinator;
#[cfg(target_os = "linux")]
use crate::linux_update_kind as kind;
#[cfg(target_os = "linux")]
use crate::linux_updates as updates;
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

#[cfg(target_os = "linux")]
const LABELS: (&str, &str, &str, &str, &str) = (
    "Linux",
    "linux_update_downloads",
    "linux_update_download_failures",
    "linux_update_check_failures",
    "linux_update_checks",
);
#[cfg(windows)]
const LABELS: (&str, &str, &str, &str, &str) = (
    "Windows",
    "windows_update_downloads",
    "windows_update_download_failures",
    "windows_update_check_failures",
    "windows_update_checks",
);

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

fn automatic(key: &str) -> bool {
    with_prefs(|prefs| prefs.flag(key))
        .flatten()
        .unwrap_or(true)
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
    drop_offer_from_another_channel(channel);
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
    with_prefs(|prefs| prefs.flag(key))
        .flatten()
        .unwrap_or(false)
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

pub(crate) fn later_on(
    coordinator: &Weak<AppCoordinator>,
    after: Duration,
    job: impl FnOnce() + Send + 'static,
) -> bool {
    match coordinator.upgrade() {
        Some(coordinator) => {
            coordinator.later_under("updater", crate::counted::token(), after, move |_| job())
        }
        None => {
            log::debug!("[updater] no app to run an update step on");
            false
        }
    }
}

pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

pub fn read_feed(
    build: String,
    channel: UpdateChannel,
    generation: u64,
    _feed: String,
    _allowed: Vec<String>,
) {
    super::staged_checked(build, channel, generation, Ok(None))
}

fn drop_offer() {
    #[cfg(target_os = "linux")]
    kind::clear_found();
    #[cfg(windows)]
    OFFERED.with(|offered| offered.set(None));
    set_pending(None);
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
    set_pending(Some(PendingUpdate {
        version: shown.clone(),
        downloaded,
    }));
    note_later(SwitchEvent::Found(shown));
}

pub(crate) fn deliver(
    backend: &Backend,
    channel: UpdateChannel,
    #[cfg(target_os = "linux")] install: Install,
    session: Session,
    install_after: bool,
) {
    let current = current_channel();
    drop_offer_from_another_channel(current);
    if channel != current {
        log::info!(
            "[updater] dropped a {} check's result after the switch to {}",
            super::channel_name(channel),
            super::channel_name(current)
        );
        note_later(SwitchEvent::Finished { failed: false });
        return settle_now();
    }
    match session {
        #[cfg(target_os = "linux")]
        Session::UpToDate { newer_than_latest } => {
            drop_offer();
            note_later(SwitchEvent::NotFound { newer_than_latest });
            note_later(SwitchEvent::Finished { failed: false });
        }
        #[cfg(windows)]
        Session::UpToDate => {
            drop_offer();
            note_later(SwitchEvent::NotFound {
                newer_than_latest: false,
            });
            note_later(SwitchEvent::Finished { failed: false });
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
            note_later(SwitchEvent::Finished { failed: false });
            #[cfg(target_os = "linux")]
            if install_after {
                kind::show_offer(&install, &offer);
            }
        }
        Session::Ready(ready) => {
            #[cfg(target_os = "linux")]
            let already_downloaded = super::pending_update().is_some_and(|pending| {
                pending.downloaded && pending.version == display_version(&ready.offer.version)
            });
            #[cfg(windows)]
            let already_downloaded = false;
            if !already_downloaded {
                ardia_telemetry::counts::count(LABELS.1);
            }
            #[cfg(target_os = "linux")]
            remember_offer(channel, install, &ready.offer, true);
            #[cfg(windows)]
            remember_offer(channel, &ready.offer, true);
            note_later(SwitchEvent::Finished { failed: false });
            if install_after {
                install_ready(backend, ready, channel);
            }
        }
        Session::Failed(failure) => {
            ardia_telemetry::counts::count(if failure.downloading() {
                LABELS.2
            } else {
                LABELS.3
            });
            log::warn!(
                "[updater] the {} update check failed: {}",
                LABELS.0,
                failure.describe()
            );
            note_later(SwitchEvent::Finished { failed: true });
        }
    }
    settle_now();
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
    channel: UpdateChannel,
    #[cfg(target_os = "linux")] install: Install,
    session: Session,
    install_after: bool,
) {
    later_on(coordinator, Duration::ZERO, move || {
        set_default_integer(LAST_CHECK_MS_KEY, now_secs().saturating_mul(1000));
        #[cfg(target_os = "linux")]
        deliver(&backend, channel, install, session, install_after);
        #[cfg(windows)]
        deliver(&backend, channel, session, install_after);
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
        let backend = {
            let env = updates::helper_env(|name| std::env::var(name).ok());
            let lib_dir = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(PathBuf::from));
            Backend::new(kind::feed()?, lib_dir, env, downloads, transport)
        };
        #[cfg(windows)]
        let backend = Backend::new(install()?, feed(), downloads, transport);
        Some(Sparkle { backend })
    }

    pub fn automatic_checks(&self) -> bool {
        automatic(AUTOMATIC_CHECKS_KEY)
    }

    pub fn automatic_downloads(&self) -> bool {
        automatic(AUTOMATIC_DOWNLOADS_PREF)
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

    pub fn last_check_ms(&self) -> Option<f64> {
        default_string(LAST_CHECK_MS_KEY).and_then(|ms| ms.parse().ok())
    }

    pub fn check(&self) {
        drop_offer_from_another_channel(current_channel());
        note_later(SwitchEvent::Switched(current_channel()));
        note_later(SwitchEvent::Started);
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

    pub fn install(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            if kind::installed_awaiting_relaunch() {
                kind::quit_to_relaunch();
                return true;
            }
            if self.backend.busy() {
                return true;
            }
        }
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
        self.begin(true, true);
        true
    }

    fn begin(&self, fetch_package: bool, install_after: bool) {
        #[cfg(target_os = "linux")]
        if kind::installed_awaiting_relaunch() {
            log::info!("[updater] an installed update waits for Ardia to relaunch");
            note_later(SwitchEvent::Finished { failed: false });
            return;
        }
        let backend = self.backend.clone();
        let coordinator = attached_coordinator();
        let channel = current_channel();
        #[cfg(target_os = "linux")]
        let started = self.backend.begin(
            channel,
            crate::cli::current_app_version(),
            fetch_package,
            move |install, session| {
                finish_check(
                    &coordinator,
                    backend,
                    channel,
                    install,
                    session,
                    install_after,
                )
            },
        );
        #[cfg(windows)]
        let started = self.backend.begin(channel, fetch_package, move |session| {
            finish_check(&coordinator, backend, channel, session, install_after)
        });
        if started {
            ardia_telemetry::counts::count(LABELS.4);
        } else if self.backend.busy() {
            log::info!("[updater] a {} update check is already running", LABELS.0);
        } else {
            note_later(SwitchEvent::Finished { failed: true });
        }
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
}
