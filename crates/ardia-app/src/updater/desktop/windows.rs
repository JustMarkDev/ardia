use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::Duration;

use ardia_ui::host::UpdateChannel;
use base64::Engine as _;
use serde_json::Value;

use super::{
    AUTOMATIC_CHECKS_KEY, DesktopUpdateDriver, SessionOutcome, attached_coordinator, data_dir,
    default_string, drop_offer, held_update_dropped_with, later, later_on, set_default_integer,
    with_prefs,
};
use crate::coordinator::AppCoordinator;
use crate::net::Transport;
use crate::updater::{self, Updater};
use crate::updater_progress::desktop::DesktopLabels;
use crate::windows_updates::{self as updates, Backend, Install, Offer, Ready, Session};

pub(crate) const INSTALL_FAILED_KEY: &str = "ACUpdateInstallFailedBuild";
const INSTALL_RETRY_AFTER: Duration = Duration::from_secs(60);

const LABELS: DesktopLabels = DesktopLabels {
    platform: "Windows",
    downloads: "windows_update_downloads",
    download_failures: "windows_update_download_failures",
    check_failures: "windows_update_check_failures",
    checks: "windows_update_checks",
};

thread_local! {
    static INSTALL: RefCell<Option<Option<Install>>> = const { RefCell::new(None) };
    static OFFERED: Cell<Option<(UpdateChannel, u64)>> = const { Cell::new(None) };
    static INSTALLING: Cell<bool> = const { Cell::new(false) };
}

fn install() -> Option<Install> {
    INSTALL.with(|slot| {
        slot.borrow_mut()
            .get_or_insert_with(updates::read_current_install)
            .clone()
    })
}

fn peek_install() -> Option<Install> {
    INSTALL
        .with(|slot| slot.borrow().clone())
        .unwrap_or_else(updates::read_current_install)
}

fn feed() -> updates::Feed {
    updates::Feed::release(Updater::feed_override())
}

fn drop_offer_if(drops: impl FnOnce(UpdateChannel, u64) -> bool) {
    if OFFERED
        .with(Cell::get)
        .is_some_and(|(channel, build)| drops(channel, build))
    {
        drop_offer::<WindowsDriver>();
    }
}

impl From<Session> for SessionOutcome<Offer, Ready> {
    fn from(session: Session) -> Self {
        match session {
            Session::UpToDate => Self::UpToDate {
                newer_than_latest: false,
            },
            Session::Found(offer) => Self::Found(offer),
            Session::Ready(ready) => Self::Ready(ready),
            Session::Failed(failure) => Self::Failed(failure),
        }
    }
}

pub(crate) fn held_for_quit(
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
                coordinator.hold_update_for_quit(held, updater::current_channel())
            });
            if kept {
                later(
                    INSTALL_RETRY_AFTER,
                    held_update_dropped_with::<WindowsDriver>,
                );
            } else {
                held_update_dropped_with::<WindowsDriver>();
            }
        }
        Err(failure) => {
            held_update_dropped_with::<WindowsDriver>();
            backend.forget_ready_of(channel, build);
            if channel != updater::current_channel() {
                log::info!(
                    "[updater] a {} update that no longer applies failed its check: {}",
                    updater::channel_name(channel),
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

#[cfg(test)]
pub(crate) fn attach_for_test(data_dir: Option<PathBuf>, install: Option<Install>) {
    super::set_attached_for_test(data_dir);
    INSTALL.with(|slot| *slot.borrow_mut() = Some(install));
}

#[cfg(test)]
pub(crate) fn deliver(
    backend: &Backend,
    channel: UpdateChannel,
    session_id: u64,
    session: Session,
    install_after: bool,
) {
    super::deliver_outcome::<WindowsDriver>(
        backend,
        channel,
        session_id,
        (),
        session.into(),
        install_after,
    );
}

pub(super) use WindowsDriver as ActiveDriver;

pub(crate) struct WindowsDriver;

impl DesktopUpdateDriver for WindowsDriver {
    type Backend = Backend;
    type Install = ();
    type Offer = Offer;
    type Ready = Ready;

    const AUTOMATIC_DOWNLOADS_PREF: &'static str = AUTOMATIC_CHECKS_KEY;
    const LABELS: DesktopLabels = LABELS;

    fn available() -> bool {
        data_dir().is_some() && peek_install().is_some()
    }

    fn start_backend(downloads: PathBuf, transport: Arc<dyn Transport>) -> Option<Self::Backend> {
        Some(Backend::new(install()?, feed(), downloads, transport))
    }

    fn info_string(key: &str, peek: bool) -> Option<String> {
        let refused_override = Updater::feed_override()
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

    fn on_held_update_dropped() {
        INSTALLING.with(|installing| installing.set(false));
    }

    fn remember_install_failure(build: u64) {
        set_default_integer(INSTALL_FAILED_KEY, build as i64);
    }

    fn after_launch(coordinator: &AppCoordinator) {
        if let Some(build) = default_string(INSTALL_FAILED_KEY) {
            with_prefs(|prefs| prefs.set(INSTALL_FAILED_KEY, Value::Null));
            log::info!(
                "[updater] the installer for build {build} didn't start when Ardia last quit"
            );
            if !coordinator.show_update_notice(updates::install_failure_notice()) {
                log::info!("[updater] no window to tell about the failed update");
            }
        }
    }

    fn on_channel_switched(channel: UpdateChannel) {
        if let Some(coordinator) = attached_coordinator().upgrade() {
            coordinator.drop_held_update_off_channel(channel);
        }
    }

    fn clear_offer() {
        OFFERED.with(|offered| offered.set(None));
    }

    fn has_offer_on_other_channel(current: UpdateChannel) -> bool {
        OFFERED
            .with(Cell::get)
            .is_some_and(|(channel, _)| channel != current)
    }

    fn record_offer(channel: UpdateChannel, _install: Self::Install, offer: &Self::Offer) {
        OFFERED.with(|offered| offered.set(Some((channel, offer.build))));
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
        backend.busy()
    }

    fn active_session(backend: &Self::Backend) -> Option<u64> {
        backend.active_session()
    }

    fn current_session(backend: &Self::Backend) -> u64 {
        backend.current_session()
    }

    fn ready(backend: &Self::Backend, channel: UpdateChannel) -> Option<Self::Ready> {
        backend.ready(channel)
    }

    fn feed_url(backend: &Self::Backend, channel: UpdateChannel) -> String {
        backend.feed_url(channel)
    }

    fn begin_with_progress(
        backend: &Self::Backend,
        channel: UpdateChannel,
        fetch_package: bool,
        mut progress: impl FnMut(&str, u64, u64) + Send + 'static,
        finish: impl FnOnce(u64, Self::Install, SessionOutcome<Self::Offer, Self::Ready>)
        + Send
        + 'static,
    ) -> Option<u64> {
        backend.begin_with_progress(
            channel,
            fetch_package,
            move |offer, got, total| progress(&offer.version, got, total),
            move |id, session| finish(id, (), session.into()),
        )
    }

    fn install_ready(
        coordinator: Weak<AppCoordinator>,
        backend: &Self::Backend,
        ready: Self::Ready,
        channel: UpdateChannel,
    ) {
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
