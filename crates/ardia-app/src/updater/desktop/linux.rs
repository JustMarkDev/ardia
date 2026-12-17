use std::path::PathBuf;
use std::sync::{Arc, Weak};

use ardia_ui::host::UpdateChannel;

use super::{AUTOMATIC_DOWNLOADS_KEY, DesktopUpdateDriver, SessionOutcome, data_dir};
use crate::coordinator::{AppCoordinator, CoordinatorConfig};
use crate::linux_update_kind as kind;
use crate::linux_updates::{self as updates, Backend, Install, Offer, Ready, Session};
use crate::net::Transport;
use crate::updater::{display_version, pending_update};
use crate::updater_progress::DesktopLabels;

const LABELS: DesktopLabels = DesktopLabels {
    platform: "Linux",
    downloads: "linux_update_downloads",
    download_failures: "linux_update_download_failures",
    check_failures: "linux_update_check_failures",
    checks: "linux_update_checks",
};

impl From<Session> for SessionOutcome<Offer, Ready> {
    fn from(session: Session) -> Self {
        match session {
            Session::UpToDate { newer_than_latest } => Self::UpToDate { newer_than_latest },
            Session::Found(offer) => Self::Found(offer),
            Session::Ready(ready) => Self::Ready(ready),
            Session::Failed(failure) => Self::Failed(failure),
        }
    }
}

pub(crate) struct LinuxDriver;

impl DesktopUpdateDriver for LinuxDriver {
    type Backend = Backend;
    type Install = Install;
    type Offer = Offer;
    type Ready = Ready;

    const AUTOMATIC_DOWNLOADS_PREF: &'static str = AUTOMATIC_DOWNLOADS_KEY;
    const LABELS: DesktopLabels = LABELS;

    fn names_data_dir(config: &CoordinatorConfig) -> bool {
        kind::names_data_dir(config)
    }

    fn available() -> bool {
        data_dir().is_some()
    }

    fn start_backend(downloads: PathBuf, transport: Arc<dyn Transport>) -> Option<Self::Backend> {
        Some(Backend::new(
            kind::feed()?,
            std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(PathBuf::from)),
            updates::helper_env(|name| std::env::var(name).ok()),
            downloads,
            transport,
        ))
    }

    fn info_string(key: &str, _peek: bool) -> Option<String> {
        kind::info_string(key, data_dir().is_some())
    }

    fn clear_offer() {
        kind::clear_found();
    }

    fn has_offer_on_other_channel(current: UpdateChannel) -> bool {
        kind::has_other_channel_found(current)
    }

    fn record_offer(channel: UpdateChannel, install: Self::Install, offer: &Self::Offer) {
        kind::set_found(channel, install, offer.clone());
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
        !pending_update().is_some_and(|pending| {
            pending.downloaded && pending.version == display_version(version)
        })
    }

    fn on_found_install_after(install: &Self::Install, offer: &Self::Offer) {
        kind::show_offer(install, offer);
    }

    fn installed_awaiting_relaunch() -> bool {
        kind::installed_awaiting_relaunch()
    }

    fn handle_installed_relaunch() -> bool {
        if kind::installed_awaiting_relaunch() {
            kind::quit_to_relaunch();
            true
        } else {
            false
        }
    }

    fn handle_install_without_ready(channel: UpdateChannel) -> bool {
        kind::show_found_steps(channel)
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

    fn feed_url(backend: &Self::Backend, _channel: UpdateChannel) -> String {
        backend.feed_url()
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
            crate::cli::current_app_version(),
            fetch_package,
            move |offer, got, total| progress(&offer.version, got, total),
            move |id, install, session| finish(id, install, session.into()),
        )
    }

    fn install_ready(
        coordinator: Weak<AppCoordinator>,
        backend: &Self::Backend,
        ready: Self::Ready,
        channel: UpdateChannel,
    ) {
        kind::install_ready(coordinator, backend, ready, channel);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    use super::super::super as updater;
    use super::super::{
        ATTACHED, Attached, PREFS, Prefs, Sparkle, SwitchEvent, channel_switched, current_channel,
        default_string, deliver_outcome, remember_offer, set_default_string, set_pending,
    };
    use super::*;
    use crate::linux_update_kind::{
        FOUND, Found, InstallKind, PackageManager, RELAUNCH, RpmRepositories, UpdateNotice,
        finish_install, installed_awaiting_relaunch, names_data_dir, present_with,
        relaunch_command, shows_steps, take_relaunch,
    };

    static RELAUNCH_TESTS: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

    fn deliver(
        backend: &Backend,
        channel: UpdateChannel,
        session_id: u64,
        install: Install,
        session: Session,
        install_after: bool,
    ) {
        deliver_outcome::<LinuxDriver>(
            backend,
            channel,
            session_id,
            install,
            session.into(),
            install_after,
        );
    }

    fn keep_offer(
        channel: UpdateChannel,
        install: Install,
        offer: updates::Offer,
        downloaded: bool,
    ) {
        remember_offer::<LinuxDriver>(channel, install, &offer, downloaded);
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
                (PackageManager::Nix, 0),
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
                kind::ARCH_INSTRUCTIONS.to_owned(),
                kind::NIX_INSTRUCTIONS.to_owned()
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
        assert_eq!(field("linux_update_offers_nix"), 1, "{counts:?}");
        assert_eq!(
            field("linux_update_nix_instructions_opens"),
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
        assert!(updater::pending_update().is_some());
        channel_switched(UpdateChannel::Nightly);
        assert!(updater::pending_update().is_some());
        channel_switched(UpdateChannel::Stable);
        assert_eq!(updater::pending_update(), None);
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
        updater::pending_update().map(|pending| pending.downloaded)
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
        let mut switch_after_discard = updater::SwitchCheck::default();
        switch_after_discard.handle(SwitchEvent::Ready {
            channel: current_channel(),
            version: Some("0.2.99".into()),
        });
        for event in updater::NOTED.with(|noted| std::mem::take(&mut *noted.borrow_mut())) {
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
        let sparkle = Sparkle::from_backend(backend.clone());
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
        updater::set_install_when_ready_for(Some(session_b));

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
        assert_eq!(updater::pending_update(), Some(downloading));
        assert!(updater::install_when_ready());
        assert!(updater::take_install_when_ready_for(Some(session_b)));

        updater::clear_install_when_ready();
        set_pending(None);
    }

    #[test]
    fn manual_recheck_transfers_install_request_to_replacement_session() {
        let _serial = RELAUNCH_TESTS.lock();
        updater::CHANNEL.with(|channel| channel.set(UpdateChannel::Stable));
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
        updater::set_install_when_ready_for(Some(session_a));

        let sparkle = Sparkle::from_backend(backend.clone());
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
        assert!(updater::install_when_ready_for(Some(session_b)));
        assert!(updater::take_install_when_ready_for(Some(session_b)));
        assert!(!updater::install_when_ready());

        updater::NOTED.with(|noted| noted.borrow_mut().clear());
        set_pending(None);
    }

    #[test]
    fn ready_delivery_settles_scheduled_check_before_auto_install() {
        let _serial = RELAUNCH_TESTS.lock();
        updater::CHANNEL.with(|channel| channel.set(UpdateChannel::Stable));
        let lib = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let downloads = data.path().join(updates::DOWNLOADS_FOLDER);
        let backend = backend_in(lib.path(), &downloads);
        PREFS.with(|prefs| {
            *prefs.borrow_mut() = Some(Prefs::open(Some(data.path().join(updates::PREFS_FILE))));
        });
        set_default_string(updater::FAILURES_DEFAULTS_KEY, "3");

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

        let mut updater_instance = updater::Updater::new(true, true);
        updater_instance.sparkle = Some(Sparkle::from_backend(backend.clone()));
        updater_instance.scheduled_check = Some(crate::update_cadence::Cadence::Normal);
        updater::UPDATER.with(|slot| *slot.borrow_mut() = Some(updater_instance));
        updater::NOTED.with(|noted| noted.borrow_mut().clear());
        updater::set_install_when_ready_for(Some(session_a));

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
            default_string(updater::FAILURES_DEFAULTS_KEY).as_deref(),
            Some("0")
        );
        updater::UPDATER.with(|slot| {
            assert_eq!(slot.borrow().as_ref().unwrap().scheduled_check, None);
            *slot.borrow_mut() = None;
        });
        PREFS.with(|prefs| *prefs.borrow_mut() = None);
        updater::NOTED.with(|noted| noted.borrow_mut().clear());
        updater::clear_install_when_ready();
        set_pending(None);
    }
}
