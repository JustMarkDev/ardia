use super::*;
use ardia_engine::BrowsingDataKind;
use ardia_state::actions::Action;
use ardia_ui::ClearBrowsingData;

#[test]
fn archives_are_told_apart_from_other_downloads() {
    for name in ["a.zip", "a.ZIP", "a.tar.gz", "a.tgz", "a.tar.xz", "a.gz"] {
        assert!(is_archive(&format!("/d/{name}")), "{name}");
    }
    for name in ["a.dmg", "a.pdf", "zip", "a.zip.pdf"] {
        assert!(!is_archive(&format!("/d/{name}")), "{name}");
    }
}

#[test]
fn opening_a_downloaded_zip_reveals_it_once_and_other_files_only_open() {
    let _sharing = crate::telemetry::test_client::start(true);
    let on = ardia_telemetry::consent_now();
    let _ = ardia_telemetry::counts::take(on.as_ref());
    let calls = std::cell::RefCell::new(Vec::new());
    let present = ["/d/Report.zip", "/d/a.pdf"];
    let run = |path: &str| {
        futures::executor::block_on(open_download_with(
            path,
            |path| {
                calls.borrow_mut().push(("open", path.to_owned()));
                std::future::ready(present.contains(&path))
            },
            |path| calls.borrow_mut().push(("reveal", path.to_owned())),
        ))
    };
    assert!(run("/d/Report.zip"));
    assert!(run("/d/a.pdf"));
    assert!(!run("/d/gone.zip"), "a missing archive isn't revealed");
    assert_eq!(
        calls.into_inner(),
        [
            ("open", "/d/Report.zip".to_owned()),
            ("reveal", "/d/Report.zip".to_owned()),
            ("open", "/d/a.pdf".to_owned()),
            ("open", "/d/gone.zip".to_owned()),
        ]
    );
    let counts = ardia_telemetry::counts::take(on.as_ref());
    assert_eq!(
        counts
            .get("download_archives_opened")
            .and_then(|v| v.as_u64()),
        Some(1)
    );
}

#[test]
fn an_archive_is_revealed_only_after_its_open_answers_yes() {
    let _sharing = crate::telemetry::test_client::start(true);
    for answer in [true, false] {
        let reveals = std::cell::Cell::new(0);
        let (answered, waiting) = futures::channel::oneshot::channel::<bool>();
        let mut opening = Box::pin(open_download_with(
            "/d/Report.zip",
            |_| async move { waiting.await.unwrap_or(false) },
            |_| reveals.set(reveals.get() + 1),
        ));
        assert_eq!(futures::FutureExt::now_or_never(&mut opening), None);
        assert_eq!(reveals.get(), 0, "Finder waits while the open is pending");
        answered.send(answer).expect("the open is still waiting");
        assert_eq!(futures::executor::block_on(opening), answer);
        assert_eq!(
            reveals.get(),
            usize::from(answer),
            "revealed once after a yes, never after a no"
        );
    }
}

fn downloads_app(launch: &str) -> (Arc<AppCoordinator>, Arc<ardia_engine::MockBrowserEngine>) {
    use ardia_engine::BrowserEngine;
    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch(launch),
    ));
    let engine = Arc::new(ardia_engine::MockBrowserEngine::started());
    let shared: Arc<dyn BrowserEngine> = engine.clone();
    let app = AppCoordinator::new(store, shared, crate::CoordinatorConfig::default());
    app.start();
    app.pump();
    (app, engine)
}

fn send_download(
    app: &AppCoordinator,
    engine: &ardia_engine::MockBrowserEngine,
    id: &str,
    state: &str,
    received: f64,
) {
    use ardia_engine::{DownloadEvent, DownloadItem, EngineEvent};
    engine.emit(EngineEvent::Download(DownloadEvent::Changed {
        profile: None,
        item: Box::new(DownloadItem {
            id: id.into(),
            url: "https://files.example/a.zip".into(),
            filename: "a.zip".into(),
            path: "/tmp/a.zip".into(),
            state: state.into(),
            received,
            total: 100.0,
            ..DownloadItem::default()
        }),
    }));
    app.pump();
}

fn taken(field: &str) -> u64 {
    ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
        .get(field)
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0)
}

#[test]
fn downloads_after_allowing_multiple_downloads_count_as_follow_ups_once_the_window_ends() {
    use ardia_engine::{EngineEvent, PermissionRequest, PermissionResult};
    use ardia_ui::UiHost as _;
    let _started = crate::telemetry::test_client::start(true);
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine) = downloads_app("download-follow-ups");
    let window = app
        .dispatch_action(Action::OpenWindow {
            kind: ardia_state::windows::WindowKind::Main,
            profile: None,
            url: Some("https://files.example/".into()),
            frame: None,
        })
        .unwrap()
        .window
        .unwrap();
    app.pump();
    let tab = app
        .store()
        .snapshot()
        .active_tab(window.as_str())
        .unwrap()
        .id
        .clone();
    let engine_tab = app.engine_tab(&tab).expect("a live tab");
    let allow = |id: &str| {
        engine.emit(EngineEvent::PermissionRequested {
            tab: Some(engine_tab),
            request: PermissionRequest {
                id: id.into(),
                origin: "https://files.example".into(),
                permissions: vec!["multipleDownloads".into()],
                ..PermissionRequest::default()
            },
        });
        app.pump();
        app.send(ardia_ui::HostCommand::ResolvePermission {
            request: id.into(),
            result: PermissionResult::Accept,
            remember: false,
        });
        app.pump();
    };
    let later = || ardia_state::store::now_ms() as f64 + FOLLOW_UP_MS + 1.0;
    let _ = taken("multiple_download_follow_ups");
    allow("md-1");
    send_download(&app, &engine, "dl-one", "downloading", 0.0);
    assert_eq!(taken("multiple_download_follow_ups"), 0);
    settle_follow_ups(later());
    let fields = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
    assert_eq!(fields["multiple_download_follow_ups"], 1);
    assert_eq!(fields["multiple_download_single_follow_ups"], 1);
    allow("md-2");
    send_download(&app, &engine, "dl-two", "downloading", 0.0);
    send_download(&app, &engine, "dl-three", "downloading", 0.0);
    let settled = settled_follow_ups_at(ardia_telemetry::consent_now().as_ref(), later());
    assert_eq!(settled["multiple_download_follow_ups"], 1);
    assert!(!settled.contains_key("multiple_download_single_follow_ups"));
    allow("md-3");
    settle_follow_ups(later());
    assert_eq!(taken("multiple_download_follow_ups"), 0);
}

#[test]
fn download_failures_count_once_per_transition_under_consent() {
    let _started = crate::telemetry::test_client::start_isolated(true);
    let _scope = crate::control_scope::ControlScope::isolated();
    let mut download: Download = serde_json::from_value(serde_json::json!({
        "id": "dl-failure-reason", "state": "downloading"
    }))
    .unwrap();
    let _ = taken("download_failed_disk_full");
    let mut fail = || {
        download.state = DownloadState::Downloading;
        download.failure_reason = None;
        note_download_flow(&download, false);
        download.state = DownloadState::Failed;
        download.failure_reason = Some(ardia_state::downloads::DownloadFailureReason::DiskFull);
        note_download_flow(&download, false);
        note_download_flow(&download, false);
    };
    ardia_telemetry::counts::counting_under(None, &mut fail);
    assert_eq!(taken("download_failed_disk_full"), 0);
    fail();
    assert_eq!(taken("download_failed_disk_full"), 1);
    download.state = DownloadState::Cancelled;
    note_download_flow(&download, false);
}

#[test]
fn download_progress_is_counted_each_time_a_running_download_shows_new_numbers() {
    let _started = crate::telemetry::test_client::start(true);
    let (app, engine) = downloads_app("download-progress");
    let _ = taken("download_progress_updates");
    send_download(&app, &engine, "dl-progress", "downloading", 10.0);
    send_download(&app, &engine, "dl-progress", "downloading", 10.0);
    send_download(&app, &engine, "dl-progress", "downloading", 40.0);
    send_download(&app, &engine, "dl-progress", "finished", 100.0);
    assert_eq!(taken("download_progress_updates"), 2);
}

#[test]
fn site_data_clears_cookies_and_cache() {
    let request = ClearBrowsingData {
        history: false,
        site_data: true,
        since: None,
        started_at: 0,
    };
    assert_eq!(
        browsing_data_kinds(&request),
        vec![BrowsingDataKind::SiteData, BrowsingDataKind::Cache]
    );
}

#[test]
fn an_unverifiable_supplied_trash_landing_fails_closed() {
    let _started = crate::telemetry::test_client::start(true);
    let dir = tempfile::tempdir().expect("dir");
    let file = dir.path().join("report.pdf");
    std::fs::write(&file, b"pdf").expect("file");
    let path = file.to_string_lossy().into_owned();
    let mut download: Download = serde_json::from_value(serde_json::json!({
        "id": "dl-unverifiable",
        "url": "https://files.example/report.pdf",
        "filename": "report.pdf",
        "path": path,
        "state": "finished",
        "received": 3.0,
        "total": 3.0,
        "startTime": 1000.0,
    }))
    .expect("download");
    download.file = FileIdentity::without_following(&download.path);
    assert!(download.file.is_some());
    let (app, _engine) = downloads_app("unverifiable-landing");
    app.store()
        .dispatch(Action::UpsertDownload {
            download: Box::new(download.clone()),
        })
        .expect("upsert");
    let request = TrashRequest { download };
    fn vanished_landing(_: &str) -> crate::native_ui::Trashed {
        crate::native_ui::Trashed::Moved {
            landed: Some(std::path::PathBuf::from(
                "/nonexistent/ardia-trash-landing-missing",
            )),
        }
    }
    let _ = taken(TRASH_LANDING_UNKNOWN);
    assert!(!trash_the_downloaded_file(
        app.store(),
        &request,
        vanished_landing
    ));
    assert_eq!(taken(TRASH_LANDING_UNKNOWN), 1);

    let mut unrecorded = request.download;
    unrecorded.id = "dl-unrecorded-unverifiable".into();
    unrecorded.file = None;
    app.store()
        .dispatch(Action::UpsertDownload {
            download: Box::new(unrecorded.clone()),
        })
        .expect("upsert unrecorded");
    let unrecorded_request = TrashRequest {
        download: unrecorded,
    };
    assert!(!trash_the_downloaded_file(
        app.store(),
        &unrecorded_request,
        vanished_landing
    ));
    assert_eq!(taken(TRASH_LANDING_UNKNOWN), 1);
    fn landed_somewhere(_: &str) -> crate::native_ui::Trashed {
        crate::native_ui::Trashed::Moved { landed: None }
    }
    assert!(
        !trash_the_downloaded_file(app.store(), &unrecorded_request, landed_somewhere),
        "a move nothing can check never stands for an unrecorded download"
    );
    assert_eq!(taken(TRASH_LANDING_UNKNOWN), 1);
}
