use super::*;

#[test]
fn an_installed_windows_build_sets_up_updates_and_lights_the_button_for_a_verified_download() {
    use crate::updater::lifecycle::SessionBackend;
    use crate::windows_updates::{Backend, Feed, Install, Offer, Ready, Session};
    let _clean = CleanState;
    let data = tempfile::tempdir().unwrap();
    let install = Install {
        folder: data.path().to_path_buf(),
        version: "0.2.51-nightly.3".to_owned(),
        build: 7300,
        cpu: crate::windows_updates::this_cpu(),
    };
    platform::attach_for_test(None, None);
    assert!(!Updater::new(false, false).state().configured);
    platform::attach_for_test(Some(data.path().to_path_buf()), Some(install.clone()));
    let updater = Updater::new(false, false);
    let state = updater.state();
    assert!(
        state.configured,
        "an installed Windows build has updates set up"
    );
    assert!(state.automatic_checks && state.automatic_downloads);
    assert!(state.can_check);
    updater.sparkle.as_ref().unwrap().set_automatic(false);
    assert!(!updater.state().automatic_checks);
    assert_eq!(
        Updater::new(false, false)
            .sparkle
            .map(|sparkle| sparkle.automatic_checks()),
        Some(false),
        "the automatic setting is saved"
    );

    let backend = Backend::new(
        install,
        Feed::release(None),
        data.path().join("Updates"),
        crate::net::shared_when_first_used().unwrap(),
    );
    let offer = Offer {
        version: "0.2.51-nightly.4".to_owned(),
        build: 7400,
        url: String::new(),
        sha256: [0; 32],
        bytes: 1,
    };
    CHANNEL.with(|current| current.set(NIGHTLY));
    let ready = Ready {
        offer: offer.clone(),
        path: data.path().join("Updates").join("Ardia-Setup-7400.exe"),
    };
    let session = backend.current_session();
    platform::deliver(&backend, NIGHTLY, session, Session::Found(offer), false);
    assert_eq!(
        pending_update(),
        Some(PendingUpdate::available("0.2.51 Nightly 4"))
    );
    platform::deliver(
        &backend,
        NIGHTLY,
        session,
        Session::Ready(ready.clone()),
        false,
    );
    assert_eq!(
        pending_update(),
        Some(PendingUpdate::ready("0.2.51 Nightly 4"))
    );
    platform::deliver(&backend, NIGHTLY, session, Session::UpToDate {
            newer_than_latest: false,
        }, false);
    assert_eq!(pending_update(), None);

    platform::deliver(
        &backend,
        NIGHTLY,
        session,
        Session::Ready(ready.clone()),
        false,
    );
    CHANNEL.with(|current| current.set(STABLE));
    platform::deliver(
        &backend,
        STABLE,
        session,
        Session::Failed(crate::windows_updates::Failure::Status(503)),
        false,
    );
    assert_eq!(
        pending_update(),
        None,
        "a nightly offered before the switch to Stable is gone even when Stable's check fails"
    );
    platform::deliver(&backend, NIGHTLY, session, Session::Ready(ready), false);
    assert_eq!(
        pending_update(),
        None,
        "a nightly check that finishes after the switch to Stable offers nothing"
    );
    NOTED.with(|noted| noted.borrow_mut().clear());
    platform::attach_for_test(None, None);
}

#[test]
fn a_failed_install_drops_only_its_own_build_and_keeps_a_newer_offer() {
    use crate::updater::lifecycle::SessionBackend;
    use crate::windows_updates::{Backend, Failure, Feed, Install, Offer, Ready, Session};
    let _clean = CleanState;
    let data = tempfile::tempdir().unwrap();
    let install = Install {
        folder: data.path().to_path_buf(),
        version: "0.2.51-nightly.3".to_owned(),
        build: 7300,
        cpu: crate::windows_updates::this_cpu(),
    };
    platform::attach_for_test(Some(data.path().to_path_buf()), Some(install.clone()));
    let backend = Backend::new(
        install,
        Feed::release(None),
        data.path().join("Updates"),
        crate::net::shared_when_first_used().unwrap(),
    );
    let newer = Ready {
        offer: Offer {
            version: "0.2.51-nightly.5".to_owned(),
            build: 7500,
            url: String::new(),
            sha256: [0; 32],
            bytes: 1,
        },
        path: data.path().join("Updates").join("Ardia-Setup-7500.exe"),
    };
    CHANNEL.with(|current| current.set(NIGHTLY));
    platform::deliver(
        &backend,
        NIGHTLY,
        backend.current_session(),
        Session::Ready(newer),
        false,
    );
    let mut check = SwitchCheck::default();
    for event in NOTED.with(|noted| std::mem::take(&mut *noted.borrow_mut())) {
        check.handle(event);
    }
    assert_eq!(phase(&check), Some(P::Ready));
    platform::held_for_quit(&backend, NIGHTLY, 7400, Err(Failure::Checksum));
    for event in NOTED.with(|noted| std::mem::take(&mut *noted.borrow_mut())) {
        check.handle(event);
    }
    assert_eq!(
        pending_update(),
        Some(PendingUpdate::ready("0.2.51 Nightly 5")),
        "a failed install of an older build keeps the newer offer another check made meanwhile"
    );
    assert_eq!(phase(&check), Some(P::Ready));
    platform::held_for_quit(&backend, NIGHTLY, 7500, Err(Failure::Checksum));
    for event in NOTED.with(|noted| std::mem::take(&mut *noted.borrow_mut())) {
        check.handle(event);
    }
    assert_eq!(pending_update(), None);
    assert_eq!(phase(&check), None);
    NOTED.with(|noted| noted.borrow_mut().clear());
    platform::attach_for_test(None, None);
}

#[test]
fn an_installer_that_wouldnt_start_is_told_once_on_the_next_launch() {
    let data = tempfile::tempdir().unwrap();
    platform::attach_for_test(Some(data.path().to_path_buf()), None);
    remember_install_failure(7400);
    assert_eq!(
        platform::default_string(platform::INSTALL_FAILED_KEY).as_deref(),
        Some("7400")
    );
    let store = std::sync::Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("install-failed"),
    ));
    let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
        std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
    let app =
        crate::coordinator::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    app.set_waker(|| {});
    app.start();
    for _ in 0..12 {
        if app.pump().rounds == 0 && app.poll_parked() == 0 {
            break;
        }
    }
    let shown = |app: &crate::coordinator::AppCoordinator| {
        let state = app.store().snapshot();
        state
            .window_order
            .iter()
            .filter_map(|id| state.window(id.as_str()))
            .flat_map(|window| window.chrome.toasts.iter())
            .filter(|toast| toast.message == crate::windows_updates::install_failure_notice())
            .count()
    };
    platform::after_launch(&app);
    assert_eq!(shown(&app), 1);
    assert_eq!(platform::default_string(platform::INSTALL_FAILED_KEY), None);
    platform::after_launch(&app);
    assert_eq!(shown(&app), 1, "it is told once");
    platform::attach_for_test(None, None);
}
