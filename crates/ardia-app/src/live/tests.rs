use std::sync::Arc;

use ardia_state::live::{LiveCommand, LiveFolderKind, LiveSourceId};
use ardia_state::windows::WindowKind;
use ardia_state::{Action, BrowserStore, NewTab};
use serde_json::{Value, json};

use super::*;
use crate::net::stub::{StubTransport, json as reply};

fn github_stub() -> Arc<StubTransport> {
    let pr = json!({"id": "PR_1", "state": "OPEN", "number": 1, "title": "One", "url": "https://github.com/a/b/pull/1", "isDraft": false, "updatedAt": "2026-01-01T00:00:00Z", "headRefName": "h", "baseRefName": "main", "mergeable": "MERGEABLE", "repository": {"nameWithOwner": "a/b"}, "author": {"login": "me"}, "comments": {"totalCount": 0}, "commits": {"nodes": []}});
    StubTransport::new(Box::new(move |_, _, body| {
        let body: Value = serde_json::from_slice(body.unwrap_or_default()).unwrap_or_default();
        let query = body["query"].as_str().unwrap_or_default();
        if query.contains("viewer") {
            reply(
                200,
                json!({"data": {"viewer": {"login": "octo", "name": "Octo", "avatarUrl": "a"}}}),
            )
        } else if query.contains("LiveFolderSearch") {
            let q = body["variables"]["q"].as_str().unwrap_or_default();
            let nodes = if q.contains("author:@me") {
                json!([{"id": "PR_1", "updatedAt": "t"}])
            } else {
                json!([])
            };
            reply(200, json!({"data": {"search": {"nodes": nodes}}}))
        } else if query.contains("LiveFolderDirect") {
            reply(200, json!({"data": {"search": {"nodes": []}}}))
        } else {
            reply(200, json!({"data": {"nodes": [pr.clone()]}}))
        }
    }))
}

fn hub_with(
    dir: &std::path::Path,
    transport: Arc<StubTransport>,
    store: Option<Arc<BrowserStore>>,
) -> Arc<LiveHub> {
    LiveHub::new(
        Some(dir.to_path_buf()),
        SecretStore::isolated(dir.to_path_buf()),
        Some(transport as Arc<dyn Transport>),
        Endpoints {
            mock: Some("http://stub".into()),
        },
        store,
    )
}

#[test]
fn connect_create_refresh_and_open_an_item() {
    let dir = tempfile::tempdir().expect("dir");
    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("live"),
    ));
    let window = store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: Some("https://notes.test/".into()),
            frame: None,
        })
        .expect("open a window")
        .window
        .expect("window id");
    let regular = store
        .snapshot()
        .active_tab(window.as_str())
        .expect("the regular tab")
        .id
        .clone();
    let recent =
        || ardia_ui::sidebar::tab_switcher::recent_tab_ids(&store.snapshot(), window.as_str(), 0);
    let hub = hub_with(dir.path(), github_stub(), Some(Arc::clone(&store)));
    hub.connect(LiveSourceId::Github, " tok ", None, None)
        .expect("connected");
    assert_eq!(hub.snapshot().accounts[&LiveSourceId::Github].login, "octo");
    hub.command(LiveCommand::CreateFolder {
        window: window.clone(),
        kind: LiveFolderKind::PullRequests,
        sources: None,
        name: None,
    });
    let folder = hub.snapshot().folder_order[0].clone();
    hub.refresh_folder(&folder, true);
    let live = hub.snapshot();
    assert_eq!(live.items[&folder].len(), 1);
    assert_eq!(hub.status_text(&folder), "Updated just now");
    assert_eq!(recent(), std::slice::from_ref(&regular));
    hub.command(LiveCommand::OpenItem {
        window: window.clone(),
        folder: folder.clone(),
        item: "github:PR_1".into(),
        background: false,
    });
    let state = store.snapshot();
    let tab = state
        .tabs
        .values()
        .find(|t| t.live_item.is_some())
        .expect("a live tab");
    assert_eq!(recent(), [tab.id.clone(), regular]);
    assert_eq!(
        tab.pinned_url.as_deref(),
        Some("https://github.com/a/b/pull/1")
    );
    hub.command(LiveCommand::RemoveFolder { folder });
    assert!(
        store
            .snapshot()
            .tabs
            .values()
            .all(|t| t.live_item.is_none())
    );
    let _ = NewTab::default();
}

#[test]
fn a_query_leaves_pull_requests_out_of_refreshes_until_it_matches_them() {
    let dir = tempfile::tempdir().expect("dir");
    let transport = github_stub();
    let hub = hub_with(dir.path(), Arc::clone(&transport), None);
    hub.connect(LiveSourceId::Github, "tok", None, None)
        .expect("connected");
    let folder = hub.update(false, |s| {
        s.create_folder(
            "lf-query".into(),
            "default",
            LiveFolderKind::PullRequests,
            Some(vec![LiveSourceId::Github]),
            1,
        )
    });
    let listed = || hub.snapshot().items.get(&folder).map_or(0, Vec::len);
    let unread = || {
        hub.snapshot()
            .unread
            .get(&folder)
            .cloned()
            .unwrap_or_default()
    };
    hub.update(false, |s| s.set_query(&folder, "-org:a"));
    hub.refresh_folder(&folder, true);
    assert_eq!(listed(), 0);
    let (tx, rx) = channel();
    *hub.jobs.lock() = Some(tx);
    let ask = |query: &str| {
        let calls = transport.calls.lock().len();
        hub.command(LiveCommand::SetQuery {
            folder: folder.clone(),
            query: query.into(),
        });
        assert!(
            !rx.try_iter()
                .any(|job| matches!(job.get(), Job::Refresh { .. }))
        );
        assert_eq!(transport.calls.lock().len(), calls);
    };
    ask("");
    assert_eq!(listed(), 1);
    assert_eq!(unread(), vec!["github:PR_1".to_owned()]);
    ask("-org:a");
    assert_eq!(listed(), 0);
    let revision = hub.revision();
    ask("-org:a");
    ask("  -org:a  ");
    assert_eq!(hub.revision(), revision);
    ask("org:a draft:false");
    assert_eq!(listed(), 1);
    hub.refresh_folder(&folder, true);
    assert_eq!(listed(), 1);
    assert!(unread().is_empty());
    ask("-org:a");
    hub.refresh_folder(&folder, true);
    let live = hub.snapshot();
    assert_eq!(listed(), 0);
    assert!(live.unread.get(&folder).is_none_or(Vec::is_empty));
    assert!(live.completed.get(&folder).is_none_or(Vec::is_empty));
    ask("");
    assert_eq!(listed(), 1);
    assert!(unread().is_empty());
}

#[test]
fn a_query_set_while_a_pull_request_resolves_keeps_its_tab_from_completing() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{OnceLock, Weak};

    let dir = tempfile::tempdir().expect("dir");
    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("live"),
    ));
    let Some(window) = store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: None,
            frame: None,
        })
        .ok()
        .and_then(|o| o.window)
    else {
        return;
    };
    let merged = Arc::new(AtomicBool::new(false));
    let slot: Arc<OnceLock<Weak<LiveHub>>> = Arc::new(OnceLock::new());
    let pr = |state: &str| json!({"id": "PR_1", "state": state, "number": 1, "title": "One", "url": "https://github.com/a/b/pull/1", "isDraft": false, "updatedAt": "2026-01-01T00:00:00Z", "headRefName": "h", "baseRefName": "main", "mergeable": "MERGEABLE", "repository": {"nameWithOwner": "a/b"}, "author": {"login": "me"}, "comments": {"totalCount": 0}, "commits": {"nodes": []}});
    let transport = {
        let merged = Arc::clone(&merged);
        let slot = Arc::clone(&slot);
        StubTransport::new(Box::new(move |_, _, body| {
            let body: Value = serde_json::from_slice(body.unwrap_or_default()).unwrap_or_default();
            let query = body["query"].as_str().unwrap_or_default();
            let gone = merged.load(Ordering::Acquire);
            if query.contains("viewer") {
                reply(
                    200,
                    json!({"data": {"viewer": {"login": "octo", "name": "Octo", "avatarUrl": "a"}}}),
                )
            } else if query.contains("LiveFolderSearch") || query.contains("LiveFolderDirect") {
                let q = body["variables"]["q"].as_str().unwrap_or_default();
                let nodes = if !gone && q.contains("author:@me") {
                    json!([{"id": "PR_1", "updatedAt": "t"}])
                } else {
                    json!([])
                };
                reply(200, json!({"data": {"search": {"nodes": nodes}}}))
            } else if gone {
                if let Some(hub) = slot.get().and_then(Weak::upgrade) {
                    hub.update(true, |s| {
                        let folders: Vec<String> = s.folders.keys().cloned().collect();
                        for folder in folders {
                            s.set_query(&folder, "-org:a");
                        }
                    });
                }
                reply(200, json!({"data": {"nodes": [pr("MERGED")]}}))
            } else {
                reply(200, json!({"data": {"nodes": [pr("OPEN")]}}))
            }
        }))
    };
    let hub = hub_with(dir.path(), transport, Some(Arc::clone(&store)));
    let _ = slot.set(Arc::downgrade(&hub));
    hub.connect(LiveSourceId::Github, "tok", None, None)
        .expect("connected");
    hub.command(LiveCommand::CreateFolder {
        window: window.clone(),
        kind: LiveFolderKind::PullRequests,
        sources: None,
        name: None,
    });
    let folder = hub.snapshot().folder_order[0].clone();
    hub.refresh_folder(&folder, true);
    hub.command(LiveCommand::OpenItem {
        window,
        folder: folder.clone(),
        item: "github:PR_1".into(),
        background: false,
    });
    let completed = || {
        store
            .snapshot()
            .tabs
            .values()
            .find_map(|t| t.live_item.as_ref().map(|l| l.completed))
    };
    assert_eq!(completed(), Some(false));
    merged.store(true, Ordering::Release);
    hub.refresh_folder(&folder, true);
    assert_eq!(hub.snapshot().folders[&folder].query, "-org:a");
    assert!(
        hub.snapshot()
            .completed
            .get(&folder)
            .is_none_or(Vec::is_empty)
    );
    assert_eq!(completed(), Some(false));
}

#[test]
fn state_saves_to_the_canonical_document_and_loads_back() {
    let dir = tempfile::tempdir().expect("dir");
    std::fs::write(
        dir.path().join(CANONICAL_DOC),
        json!({"format": 1, "revision": 4, "epoch": "e", "payload": {"folders": {}, "folderOrder": [], "version": 1}}).to_string(),
    )
    .expect("write");
    let hub = hub_with(dir.path(), github_stub(), None);
    hub.update(false, |s| {
        s.create_folder("lf-x".into(), "default", LiveFolderKind::Documents, None, 1);
    });
    assert!(hub.save_now());
    let saved: Value =
        serde_json::from_slice(&std::fs::read(dir.path().join(CANONICAL_DOC)).expect("read"))
            .expect("json");
    assert_eq!(saved["revision"], 5);
    assert_eq!(saved["epoch"], "e");
    assert_eq!(saved["payload"]["folderOrder"][0], "lf-x");
    let again = hub_with(dir.path(), github_stub(), None);
    assert!(again.snapshot().folders.contains_key("lf-x"));
}

fn taken(field: &str) -> u64 {
    ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
        .get(field)
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

#[test]
fn a_save_with_nothing_new_is_counted_and_leaves_the_document_alone() {
    let _started = crate::telemetry::test_client::start(true);
    let dir = tempfile::tempdir().expect("dir");
    let hub = hub_with(dir.path(), github_stub(), None);
    hub.update(false, |s| {
        s.create_folder(
            "lf-same".into(),
            "default",
            LiveFolderKind::Documents,
            None,
            1,
        );
    });
    let _ = taken("live_saves_unchanged");
    assert!(hub.save_now());
    let read = || -> Value {
        serde_json::from_slice(&std::fs::read(dir.path().join(CANONICAL_DOC)).expect("read"))
            .expect("json")
    };
    let first = read()["revision"].clone();
    assert!(hub.save_now());
    assert_eq!(read()["revision"], first);
    assert_eq!(taken("live_saves_unchanged"), 1);
    hub.update(false, |s| {
        s.create_folder(
            "lf-more".into(),
            "default",
            LiveFolderKind::Documents,
            None,
            2,
        );
    });
    assert!(hub.save_now());
    assert_ne!(read()["revision"], first);
    assert_eq!(taken("live_saves_unchanged"), 0);
}

#[test]
fn each_source_a_folder_refresh_asks_is_counted_as_a_fetch() {
    let _started = crate::telemetry::test_client::start(true);
    let dir = tempfile::tempdir().expect("dir");
    let hub = hub_with(dir.path(), github_stub(), None);
    hub.update(false, |s| {
        s.create_folder(
            "lf-fetches".into(),
            "p",
            LiveFolderKind::Documents,
            Some(vec![LiveSourceId::Notion, LiveSourceId::Confluence]),
            0,
        );
    });
    let _ = taken("live_source_fetches");
    hub.refresh_folder("lf-fetches", false);
    assert_eq!(taken("live_source_fetches"), 2);
}

#[test]
fn refreshes_asked_while_a_source_fetch_runs_share_it() {
    let _started = crate::telemetry::test_client::start(true);
    let dir = tempfile::tempdir().expect("dir");
    let hub = hub_with(dir.path(), github_stub(), None);
    hub.connect(LiveSourceId::Github, "tok", None, None)
        .expect("connected");
    hub.update(false, |s| {
        for id in ["lf-a", "lf-b"] {
            s.create_folder(
                id.into(),
                "p",
                LiveFolderKind::PullRequests,
                Some(vec![LiveSourceId::Github]),
                0,
            );
        }
    });
    let fetches = || {
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        let field = |name: &str| counts.get(name).and_then(Value::as_u64).unwrap_or(0);
        (
            field("live_source_fetches"),
            field("live_source_fetches_shared"),
        )
    };
    let _ = fetches();
    hub.refresh_folders(vec!["lf-a".into(), "lf-b".into()], false);
    assert_eq!(fetches(), (1, 1), "folders refreshed together");
    for folder in ["lf-a", "lf-b"] {
        assert_eq!(hub.snapshot().items[folder].len(), 1, "{folder}");
    }
    hub.refresh_folder("lf-b", true);
    assert_eq!(fetches(), (1, 0), "a refresh asked after the fetch landed");
    let asked = hub.fetch_clock.load(Ordering::Acquire);
    hub.refresh_folder("lf-a", false);
    hub.refresh_folder_asked("lf-b", false, asked);
    assert_eq!(fetches(), (1, 1), "a refresh queued while the fetch ran");
    hub.update(false, |s| {
        s.update_folder("lf-b", |f| f.filters.authored = !f.filters.authored)
    });
    let asked = hub.fetch_clock.load(Ordering::Acquire);
    hub.refresh_folder("lf-a", false);
    hub.refresh_folder_asked("lf-b", false, asked);
    assert_eq!(fetches(), (2, 0), "other filters fetch on their own");
    hub.forget_shared_fetches();
    assert!(hub.shared_fetches.lock().is_empty());
}

#[test]
fn signed_out_sources_report_an_error_on_first_fetch() {
    let dir = tempfile::tempdir().expect("dir");
    let hub = hub_with(dir.path(), github_stub(), None);
    hub.update(false, |s| {
        s.create_folder(
            "lf".into(),
            "p",
            LiveFolderKind::Documents,
            Some(vec![LiveSourceId::Notion]),
            0,
        );
    });
    hub.refresh_folder("lf", false);
    assert_eq!(hub.status_text("lf"), "Connect Notion in Settings");
    assert_eq!(radix36(35), "z");
}

#[test]
fn a_scheduled_save_runs_under_the_consent_of_the_change_that_scheduled_it() {
    let started = crate::telemetry::test_client::start(false);
    let dir = tempfile::tempdir().expect("dir");
    let hub = hub_with(dir.path(), github_stub(), None);
    hub.update(true, |s| {
        s.create_folder(
            "lf-save".into(),
            "default",
            LiveFolderKind::Documents,
            None,
            1,
        );
    });
    started
        .client
        .set_sharing(true, ardia_telemetry::SharingSource::Settings, None);
    assert!(ardia_telemetry::consent_now().is_some());
    let (due, _) = hub.take_due(i64::MAX);
    let saves: Vec<_> = due
        .into_iter()
        .filter(|timer| *timer.get() == Timer::Save)
        .map(|timer| timer.run(|_| crate::counted::token()))
        .collect();
    assert_eq!(
        saves,
        vec![None],
        "the change was made while sharing was off"
    );
}

#[test]
fn the_google_sign_in_takes_its_code_from_the_loopback_listener_not_the_tab() {
    let dir = tempfile::tempdir().expect("dir");
    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("live"),
    ));
    let window = store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: None,
            frame: None,
        })
        .ok()
        .and_then(|o| o.window)
        .expect("window");
    let transport = StubTransport::new(Box::new(|_, _, _| {
        reply(400, json!({"error": "invalid_grant"}))
    }));
    let hub = hub_with(dir.path(), transport.clone(), Some(Arc::clone(&store)));
    let signing_in = {
        let hub = Arc::clone(&hub);
        std::thread::spawn(move || {
            let cancel = std::sync::atomic::AtomicBool::new(false);
            hub.connect_google(&window, "client", "secret", &cancel)
        })
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let (tab, state) = loop {
        let found = store.snapshot().tabs.values().find_map(|t| {
            if !t.url.contains("/google/auth?") {
                return None;
            }
            let params = super::oauth::query_of(&t.url);
            let state = params
                .iter()
                .find(|(k, _)| k == "state")
                .map(|(_, v)| v.clone())?;
            Some((t.id.clone(), state))
        });
        if let Some(found) = found {
            break found;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the consent tab never opened"
        );
        std::thread::yield_now();
    };
    let mut browser =
        std::net::TcpStream::connect(super::oauth::GOOGLE_LISTEN).expect("the sign-in listens");
    browser
        .set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .expect("read timeout");
    std::io::Write::write_all(
        &mut browser,
        format!(
            "GET /ardia-oauth?state={state}&code=4/secret-code HTTP/1.1\r\nHost: 127.0.0.1:53682\r\n\r\n"
        )
        .as_bytes(),
    )
    .expect("the redirect is sent");
    let mut answer = String::new();
    std::io::Read::read_to_string(&mut browser, &mut answer).expect("the listener answers");
    assert!(
        answer.starts_with("HTTP/1.1 204 "),
        "the redirect is answered with nothing to commit: {answer}"
    );
    let _ = signing_in.join().expect("sign-in thread");
    let state = store.snapshot();
    assert!(state.tab(tab.as_str()).is_none(), "the sign-in tab closes");
    assert!(
        state
            .closed
            .tabs
            .iter()
            .all(|closed| !closed.tab.url.contains("secret-code")),
        "the redirect carrying the code isn't kept in Recently Closed"
    );
    assert!(
        transport.calls.lock().iter().any(|(_, _, _, body)| body
            .as_deref()
            .is_some_and(|body| String::from_utf8_lossy(body).contains("secret-code"))),
        "the code reaches the token exchange"
    );
}

#[test]
fn github_disconnect_does_not_wait_for_inflight_renewal_and_discards_stale_tokens() {
    let _telemetry = crate::telemetry::test_client::start_isolated(true);
    let dir = tempfile::tempdir().expect("dir");
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let release_rx = Arc::new(parking_lot::Mutex::new(release_rx));
    let transport = StubTransport::new(Box::new(move |_, url, body| {
        if url.ends_with("/login/oauth/access_token") {
            let _ = entered_tx.send(());
            let _ = release_rx.lock().recv();
            return reply(
                200,
                json!({"access_token": "ghu_stale", "refresh_token": "ghr_stale", "expires_in": 28800}),
            );
        }
        let body: Value = serde_json::from_slice(body.unwrap_or_default()).unwrap_or_default();
        if body["query"]
            .as_str()
            .unwrap_or_default()
            .contains("viewer")
        {
            return reply(
                200,
                json!({"data": {"viewer": {"login": "octo", "name": "Octo", "avatarUrl": ""}}}),
            );
        }
        reply(200, json!({"data": {"search": {"nodes": []}}}))
    }));
    let hub = hub_with(dir.path(), transport, None);
    hub.set_main_runner(Arc::new(|work| {
        let _ = work;
    }));
    hub.connect_github_tokens(sources::GithubTokens {
        access_token: "ghu_old".into(),
        refresh_token: Some("ghr_old".into()),
        expires_at: Some(1),
        client_id: Some("Iv1.cid".into()),
    })
    .expect("connect");
    let folder = hub.update(false, |s| {
        s.create_folder(
            "f1".into(),
            "default",
            LiveFolderKind::PullRequests,
            Some(vec![LiveSourceId::Github]),
            1,
        )
    });
    let hub_t = Arc::clone(&hub);
    let folder_t = folder.clone();
    let scope = ardia_telemetry::scope::Carried::here();
    let worker = std::thread::spawn(move || {
        scope.run(|| {
            hub_t.refresh_folder(&folder_t, true);
        });
    });
    entered_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("renewal started");

    assert_eq!(hub.paused_until(LiveSourceId::Github), None);
    let _ = hub.status_text(&folder);

    let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
    let hub_cmd = Arc::clone(&hub);
    let cmd_thread = std::thread::spawn(move || {
        hub_cmd.command(LiveCommand::Disconnect {
            source: LiveSourceId::Github,
        });
        let _ = cmd_tx.send(());
    });
    let cmd_ok = cmd_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .is_ok();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut disconnected = false;
    if cmd_ok {
        loop {
            if !hub.snapshot().accounts.contains_key(&LiveSourceId::Github)
                && hub.secrets.get("mock:github").is_none()
            {
                disconnected = true;
                break;
            }
            if std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::yield_now();
        }
    }
    let _ = release_tx.send(());
    cmd_thread.join().expect("cmd join");
    worker.join().expect("worker join");
    assert!(
        cmd_ok && disconnected,
        "background disconnect completes without waiting for the blocked renewal"
    );
    assert!(hub.secrets.get("mock:github").is_none());
    assert!(!hub.snapshot().accounts.contains_key(&LiveSourceId::Github));
    let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
    assert_eq!(
        counts
            .get("live_github_token_refreshes")
            .and_then(Value::as_u64),
        None
    );
}

#[test]
fn cancelled_github_device_flow_during_viewer_never_saves_or_overwrites() {
    let _telemetry = crate::telemetry::test_client::start_isolated(true);
    let dir = tempfile::tempdir().expect("dir");
    let (viewer_tx, viewer_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let release_rx = Arc::new(parking_lot::Mutex::new(release_rx));
    let first_viewer = std::sync::atomic::AtomicBool::new(true);
    let transport = StubTransport::new(Box::new(move |_, url, body| {
        if url.ends_with("/login/oauth/access_token") {
            return reply(
                200,
                json!({"access_token": "ghu_device", "refresh_token": "ghr_device", "expires_in": 28800}),
            );
        }
        let body: Value = serde_json::from_slice(body.unwrap_or_default()).unwrap_or_default();
        let query = body["query"].as_str().unwrap_or_default();
        if query.contains("viewer") {
            if first_viewer.swap(false, std::sync::atomic::Ordering::SeqCst) {
                let _ = viewer_tx.send(());
                let _ = release_rx.lock().recv();
                return reply(
                    200,
                    json!({"data": {"viewer": {"login": "old-device", "name": null, "avatarUrl": ""}}}),
                );
            }
            return reply(
                200,
                json!({"data": {"viewer": {"login": "newer", "name": null, "avatarUrl": ""}}}),
            );
        }
        reply(200, json!({"data": {"search": {"nodes": []}}}))
    }));
    let hub = hub_with(dir.path(), transport, None);
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancel_t = Arc::clone(&cancel);
    let hub_t = Arc::clone(&hub);
    let start = oauth::DeviceStart {
        device_code: "dev-1".into(),
        user_code: "ABCD-1234".into(),
        verification_uri: "https://github.com/login/device".into(),
        expires_in: 60,
        interval: 1,
    };
    let worker =
        std::thread::spawn(move || hub_t.finish_github_device("Iv1.cid", &start, &cancel_t));
    viewer_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("viewer started");
    cancel.store(true, std::sync::atomic::Ordering::Release);
    let (conn_tx, conn_rx) = std::sync::mpsc::channel();
    let hub_conn = Arc::clone(&hub);
    let conn_thread = std::thread::spawn(move || {
        let res = hub_conn.connect_github_tokens(sources::GithubTokens {
            access_token: "ghp_newer".into(),
            refresh_token: None,
            expires_at: None,
            client_id: None,
        });
        let _ = conn_tx.send(res);
    });
    let conn_res = conn_rx.recv_timeout(std::time::Duration::from_secs(5));
    let _ = release_tx.send(());
    conn_thread.join().expect("conn join");
    let err = worker
        .join()
        .expect("join")
        .expect_err("cancelled flow fails");
    conn_res
        .expect("newer connect does not block on viewer")
        .expect("newer connect succeeds");
    assert_eq!(err.kind, LiveErrorKind::SignedOut);
    assert_eq!(hub.secrets.get("mock:github").as_deref(), Some("ghp_newer"));
    assert_eq!(
        hub.snapshot()
            .accounts
            .get(&LiveSourceId::Github)
            .map(|a| a.login.as_str()),
        Some("newer")
    );
}

#[test]
fn stale_github_refresh_does_not_publish_after_disconnect_or_reconnect() {
    let _telemetry = crate::telemetry::test_client::start_isolated(true);
    let dir = tempfile::tempdir().expect("dir");
    let (search_tx, search_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let release_rx = Arc::new(parking_lot::Mutex::new(release_rx));
    let first_search = std::sync::atomic::AtomicBool::new(true);
    let folder_requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let folder_requests_t = Arc::clone(&folder_requests);
    let pr = json!({"id": "PR_STALE", "state": "OPEN", "number": 9, "title": "Stale", "url": "https://github.com/a/b/pull/9", "isDraft": false, "updatedAt": "2026-01-01T00:00:00Z", "headRefName": "h", "baseRefName": "main", "mergeable": "MERGEABLE", "repository": {"nameWithOwner": "a/b"}, "author": {"login": "old"}, "comments": {"totalCount": 0}, "commits": {"nodes": []}});
    let transport = StubTransport::new(Box::new(move |_, _, body| {
        let body: Value = serde_json::from_slice(body.unwrap_or_default()).unwrap_or_default();
        let query = body["query"].as_str().unwrap_or_default();
        if query.contains("viewer") {
            return reply(
                200,
                json!({"data": {"viewer": {"login": "octo", "name": null, "avatarUrl": ""}}}),
            );
        }
        folder_requests_t.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        if query.contains("LiveFolderSearch") {
            if first_search.swap(false, std::sync::atomic::Ordering::SeqCst) {
                let _ = search_tx.send(());
                let _ = release_rx.lock().recv();
            }
            return reply(
                200,
                json!({"data": {"search": {"nodes": [{"id": "PR_STALE", "updatedAt": "t"}]}}}),
            );
        }
        if query.contains("LiveFolderDirect") {
            return reply(200, json!({"data": {"search": {"nodes": []}}}));
        }
        reply(200, json!({"data": {"nodes": [pr.clone()]}}))
    }));
    let hub = hub_with(dir.path(), transport, None);
    hub.connect_github_tokens(sources::GithubTokens {
        access_token: "ghp_old".into(),
        refresh_token: None,
        expires_at: None,
        client_id: None,
    })
    .expect("connect");
    let folder = hub.update(false, |s| {
        s.create_folder(
            "f1".into(),
            "default",
            LiveFolderKind::PullRequests,
            Some(vec![LiveSourceId::Github]),
            1,
        )
    });
    let hub_t = Arc::clone(&hub);
    let folder_t = folder.clone();
    let scope = ardia_telemetry::scope::Carried::here();
    let worker = std::thread::spawn(move || {
        scope.run(|| {
            hub_t.refresh_folder(&folder_t, true);
        });
    });
    search_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("search started");
    hub.command(LiveCommand::Disconnect {
        source: LiveSourceId::Github,
    });
    release_tx.send(()).expect("release");
    worker.join().expect("join");
    assert!(
        hub.snapshot()
            .items
            .get(&folder)
            .is_none_or(|items| items.is_empty()),
        "stale account A items must not publish after disconnect"
    );
    assert_eq!(
        folder_requests.load(std::sync::atomic::Ordering::Acquire),
        1,
        "no further GitHub requests may start after disconnect"
    );
}

#[test]
fn cancelled_device_code_start_does_not_overwrite_client_id_or_supersede_newer_connect() {
    let _telemetry = crate::telemetry::test_client::start_isolated(true);
    let dir = tempfile::tempdir().expect("dir");
    let (code_tx, code_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let release_rx = Arc::new(parking_lot::Mutex::new(release_rx));
    let transport = StubTransport::new(Box::new(move |_, url, body| {
        if url.ends_with("/login/device/code") {
            let _ = code_tx.send(());
            let _ = release_rx.lock().recv();
            return reply(
                200,
                json!({"device_code": "d1", "user_code": "U1", "verification_uri": "https://github.com/login/device", "expires_in": 60, "interval": 1}),
            );
        }
        let body: Value = serde_json::from_slice(body.unwrap_or_default()).unwrap_or_default();
        if body["query"]
            .as_str()
            .unwrap_or_default()
            .contains("viewer")
        {
            return reply(
                200,
                json!({"data": {"viewer": {"login": "newer", "name": null, "avatarUrl": ""}}}),
            );
        }
        reply(200, json!({}))
    }));
    let hub = hub_with(dir.path(), transport, None);
    let cancel_a = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let seq_a = hub.begin_github_connect();
    let hub_t = Arc::clone(&hub);
    let cancel_t = Arc::clone(&cancel_a);
    let worker = std::thread::spawn(move || {
        hub_t.start_github_device_unless("Iv1.stale", Some(&cancel_t), Some(seq_a))
    });
    code_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("device code started");
    cancel_a.store(true, std::sync::atomic::Ordering::Release);
    let (conn_tx, conn_rx) = std::sync::mpsc::channel();
    let hub_conn = Arc::clone(&hub);
    let conn_thread = std::thread::spawn(move || {
        let res = hub_conn.connect_github_tokens(sources::GithubTokens {
            access_token: "ghp_newer".into(),
            refresh_token: None,
            expires_at: None,
            client_id: None,
        });
        let _ = conn_tx.send(res);
    });
    let conn_res = conn_rx.recv_timeout(std::time::Duration::from_secs(5));
    let _ = release_tx.send(());
    conn_thread.join().expect("conn join");
    let err = worker
        .join()
        .expect("join")
        .expect_err("cancelled start fails");
    conn_res
        .expect("newer connect does not block on device start")
        .expect("newer connect succeeds");
    assert_eq!(err.kind, LiveErrorKind::SignedOut);
    assert_eq!(hub.snapshot().config.github_client_id, "");
    assert_eq!(hub.secrets.get("mock:github").as_deref(), Some("ghp_newer"));
}

type SessionReply = Box<dyn Fn(&str) -> Result<Value, LiveError> + Send + Sync>;

struct MockSessionRunner {
    calls: Mutex<Vec<String>>,
    reply: SessionReply,
}

impl session::SessionPageRunner for MockSessionRunner {
    fn run_session_page(
        &self,
        profile_id: &str,
        _url: &str,
        _script: &str,
    ) -> Result<Value, LiveError> {
        self.calls.lock().push(profile_id.to_owned());
        (self.reply)(profile_id)
    }
}

fn session_pr(id: &str, number: u64, title: &str) -> Value {
    json!({
        "id": id,
        "number": number,
        "title": title,
        "url": format!("https://github.com/org/repo/pull/{number}"),
        "repo": "org/repo",
        "author": "octo",
        "updatedAt": "2026-11-14T10:00:00+00:00",
        "draft": false,
        "comments": 3,
        "category": null,
        "labels": [{ "name": "bug", "color": "ff0000" }]
    })
}

#[test]
fn github_session_fetches_per_profile_and_shares_within_same_profile() {
    let dir = tempfile::tempdir().expect("tempdir");
    let transport = StubTransport::new(Box::new(|_, _, _| reply(500, json!({}))));
    let hub = hub_with(dir.path(), transport, None);
    let runner = Arc::new(MockSessionRunner {
        calls: Mutex::new(Vec::new()),
        reply: Box::new(|profile| {
            let pr = if profile == "work" {
                session_pr("PR_work_1", 10, "Work PR")
            } else {
                session_pr("PR_personal_1", 20, "Personal PR")
            };
            Ok(json!({
                "signedOut": false,
                "login": profile,
                "authored": [pr],
                "reviewRequested": [],
                "deferred": [],
                "conflicts": []
            }))
        }),
    });
    hub.set_session_runner(runner.clone());

    let work_a = hub.update(false, |s| {
        s.create_folder(
            "work-a".into(),
            "work",
            LiveFolderKind::PullRequests,
            Some(vec![LiveSourceId::Github]),
            1,
        )
    });
    let work_b = hub.update(false, |s| {
        s.create_folder(
            "work-b".into(),
            "work",
            LiveFolderKind::PullRequests,
            Some(vec![LiveSourceId::Github]),
            2,
        )
    });
    let personal = hub.update(false, |s| {
        s.create_folder(
            "personal".into(),
            "personal",
            LiveFolderKind::PullRequests,
            Some(vec![LiveSourceId::Github]),
            3,
        )
    });

    hub.refresh_folders(vec![work_a.clone(), work_b.clone(), personal.clone()], true);

    let snap = hub.snapshot();
    assert_eq!(snap.items[&work_a].len(), 1);
    assert_eq!(snap.items[&work_a][0].id, "github:PR_work_1");
    assert_eq!(snap.items[&work_b].len(), 1);
    assert_eq!(snap.items[&work_b][0].id, "github:PR_work_1");
    assert_eq!(snap.items[&personal].len(), 1);
    assert_eq!(snap.items[&personal][0].id, "github:PR_personal_1");
    assert_eq!(
        *runner.calls.lock(),
        vec!["work".to_owned(), "personal".to_owned()]
    );
}

#[test]
fn github_session_transient_error_preserves_existing_items_and_does_not_sign_out() {
    let dir = tempfile::tempdir().expect("tempdir");
    let transport = StubTransport::new(Box::new(|_, _, _| reply(500, json!({}))));
    let hub = hub_with(dir.path(), transport, None);
    let fail = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let fail_flag = Arc::clone(&fail);
    let runner = Arc::new(MockSessionRunner {
        calls: Mutex::new(Vec::new()),
        reply: Box::new(move |_| {
            if fail_flag.load(std::sync::atomic::Ordering::Acquire) {
                Ok(json!({
                    "signedOut": false,
                    "login": "octo",
                    "error": "HTTP 503",
                    "authored": [],
                    "reviewRequested": []
                }))
            } else {
                Ok(json!({
                    "signedOut": false,
                    "login": "octo",
                    "authored": [session_pr("PR_1", 1, "Keep me")],
                    "reviewRequested": [],
                    "deferred": [],
                    "conflicts": []
                }))
            }
        }),
    });
    hub.set_session_runner(runner);

    let folder = hub.update(false, |s| {
        s.create_folder(
            "f1".into(),
            "default",
            LiveFolderKind::PullRequests,
            Some(vec![LiveSourceId::Github]),
            1,
        )
    });

    hub.refresh_folder(&folder, true);
    assert_eq!(hub.snapshot().items[&folder].len(), 1);

    fail.store(true, std::sync::atomic::Ordering::Release);
    hub.refresh_folder(&folder, true);
    let snap = hub.snapshot();
    assert_eq!(snap.items[&folder].len(), 1);
    assert_eq!(snap.items[&folder][0].id, "github:PR_1");
    let err = snap.status[&folder].error.as_ref().expect("error recorded");
    assert_eq!(err.kind, LiveErrorKind::Other);
}

#[test]
fn github_session_signed_out_reports_signed_out_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let transport = StubTransport::new(Box::new(|_, _, _| reply(500, json!({}))));
    let hub = hub_with(dir.path(), transport, None);
    let runner = Arc::new(MockSessionRunner {
        calls: Mutex::new(Vec::new()),
        reply: Box::new(|_| Ok(json!({ "signedOut": true }))),
    });
    hub.set_session_runner(runner);

    let folder = hub.update(false, |s| {
        s.create_folder(
            "f1".into(),
            "default",
            LiveFolderKind::PullRequests,
            Some(vec![LiveSourceId::Github]),
            1,
        )
    });

    hub.refresh_folder(&folder, true);
    let snap = hub.snapshot();
    let err = snap.status[&folder]
        .error
        .as_ref()
        .expect("signed out error");
    assert_eq!(err.kind, LiveErrorKind::SignedOut);
    let retry_at = hub.next_auto_at.lock().get(&folder).copied().unwrap_or(0);
    assert_ne!(retry_at, i64::MAX);
}

#[test]
fn github_session_page_error_keeps_the_signed_in_status() {
    let dir = tempfile::tempdir().expect("tempdir");
    let transport = StubTransport::new(Box::new(|_, _, _| reply(500, json!({}))));
    let hub = hub_with(dir.path(), transport, None);
    let runner = Arc::new(MockSessionRunner {
        calls: Mutex::new(Vec::new()),
        reply: Box::new(|_| {
            Ok(json!({
                "signedOut": false,
                "login": "octo",
                "error": "HTTP 500",
                "authored": [session_pr("bad", 1, "Broken")],
                "reviewRequested": []
            }))
        }),
    });
    hub.set_session_runner(runner);

    hub.update(false, |s| s.record_github_session("default", None));
    hub.check_github_session("default");
    let status = hub
        .snapshot()
        .github_sessions
        .get("default")
        .cloned()
        .expect("login survives a page error");
    assert_eq!(
        status,
        ardia_state::live::GithubSessionStatus::SignedIn {
            login: "octo".to_owned()
        }
    );
}

#[test]
fn github_session_runner_error_records_check_failed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let transport = StubTransport::new(Box::new(|_, _, _| reply(500, json!({}))));
    let hub = hub_with(dir.path(), transport, None);
    let runner = Arc::new(MockSessionRunner {
        calls: Mutex::new(Vec::new()),
        reply: Box::new(|_| Err(LiveError::new(LiveErrorKind::Network, "offline"))),
    });
    hub.set_session_runner(runner);

    hub.check_github_session("default");
    assert_eq!(
        hub.snapshot().github_sessions.get("default"),
        Some(&ardia_state::live::GithubSessionStatus::CheckFailed {
            message: "offline".to_owned()
        })
    );

    hub.command(LiveCommand::CheckGithubSession {
        profile: "default".to_owned(),
    });
    assert!(!hub.snapshot().github_sessions.contains_key("default"));
}

fn connected_notion(hub: &LiveHub) {
    assert!(hub.store_account_secret(LiveSourceId::Notion, "secret_notion"));
    hub.update(true, |s| {
        s.set_account(
            LiveSourceId::Notion,
            Some(sources::account("Team", None, None, 1)),
        )
    });
}

#[test]
fn disconnecting_a_source_from_the_ui_thread_leaves_the_keychain_to_a_worker() {
    let dir = tempfile::tempdir().expect("dir");
    let hub = hub_with(dir.path(), github_stub(), None);
    hub.set_main_runner(Arc::new(|work| {
        let _ = work;
    }));
    connected_notion(&hub);
    let keychain_busy = hub.account_writes.lock();
    let (returned, answered) = std::sync::mpsc::channel();
    let ui = Arc::clone(&hub);
    let ui_thread = std::thread::spawn(move || {
        ui.command(LiveCommand::Disconnect {
            source: LiveSourceId::Notion,
        });
        let _ = returned.send(());
    });
    assert!(
        answered
            .recv_timeout(std::time::Duration::from_secs(5))
            .is_ok(),
        "the command returns while the keychain is busy"
    );
    assert!(
        hub.secrets.get("mock:notion").is_some(),
        "the command returns before the keychain is touched"
    );
    drop(keychain_busy);
    ui_thread.join().expect("the UI caller returns");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while hub.secrets.get("mock:notion").is_some()
        || hub.snapshot().accounts.contains_key(&LiveSourceId::Notion)
    {
        assert!(
            std::time::Instant::now() < deadline,
            "the worker disconnects"
        );
        std::thread::yield_now();
    }
}

#[test]
fn a_disconnect_that_lands_after_a_newer_connect_keeps_the_newer_sign_in() {
    let dir = tempfile::tempdir().expect("dir");
    let hub = hub_with(dir.path(), github_stub(), None);
    connected_notion(&hub);
    let clicked = hub.begin_account_write(LiveSourceId::Notion);
    assert!(hub.store_account_secret(LiveSourceId::Notion, "secret_newer"));
    assert!(!hub.disconnect_account_at(LiveSourceId::Notion, clicked));
    assert_eq!(
        hub.secrets.get("mock:notion").as_deref(),
        Some("secret_newer")
    );
    let clicked = hub.begin_account_write(LiveSourceId::Notion);
    assert!(hub.disconnect_account_at(LiveSourceId::Notion, clicked));
    assert!(hub.secrets.get("mock:notion").is_none());
}

fn confluence_stub() -> Arc<StubTransport> {
    StubTransport::new(Box::new(|_, url, _| {
        if url.ends_with("/wiki/rest/api/user/current") {
            reply(200, json!({"accountId": "acc-1", "displayName": "Octo"}))
        } else {
            reply(200, json!({"results": []}))
        }
    }))
}

fn confluence_hub(dir: &std::path::Path) -> (Arc<LiveHub>, Arc<StubTransport>) {
    let transport = confluence_stub();
    let hub = LiveHub::new(
        Some(dir.to_path_buf()),
        SecretStore::isolated(dir.to_path_buf()),
        Some(Arc::clone(&transport) as Arc<dyn Transport>),
        Endpoints { mock: None },
        None,
    );
    (hub, transport)
}

fn connect_confluence(hub: &LiveHub, site: &str) -> Result<(), LiveError> {
    hub.connect(
        LiveSourceId::Confluence,
        "tok",
        Some("me@example.com"),
        Some(site),
    )
}

#[test]
fn confluence_setup_refuses_anything_but_https_before_it_sends_or_saves() {
    let dir = tempfile::tempdir().expect("dir");
    let (hub, transport) = confluence_hub(dir.path());
    for (site, message) in [
        ("http://wiki.example.com", sources::CONFLUENCE_NEEDS_HTTPS),
        ("HTTP://wiki.example.com", sources::CONFLUENCE_NEEDS_HTTPS),
        (
            "  hTTp://wiki.example.com/ ",
            sources::CONFLUENCE_NEEDS_HTTPS,
        ),
        ("http:wiki.example.com", sources::CONFLUENCE_NEEDS_HTTPS),
        ("ht\ttp://wiki.example.com", sources::CONFLUENCE_NEEDS_HTTPS),
        ("ftp://wiki.example.com", sources::CONFLUENCE_NEEDS_HTTPS),
        ("https://", sources::CONFLUENCE_NEEDS_HTTPS),
        (
            "https://me:pw@wiki.example.com",
            sources::CONFLUENCE_ADDRESS_HAS_SIGN_IN,
        ),
        (
            "me@wiki.example.com",
            sources::CONFLUENCE_ADDRESS_HAS_SIGN_IN,
        ),
    ] {
        let refused = connect_confluence(&hub, site).expect_err(site);
        assert_eq!(refused.message, message, "{site}");
        assert!(!ardia_ui::i18n::both(message)[1].is_empty(), "{message}");
    }
    assert!(transport.calls.lock().is_empty());
    assert_eq!(hub.snapshot().config.confluence_site, "");
    assert!(hub.snapshot().accounts.is_empty());
    assert!(hub.secrets.get("confluence").is_none());
}

#[test]
fn confluence_setup_connects_over_https_with_or_without_a_scheme() {
    for (typed, site) in [
        ("https://acme.atlassian.net", "https://acme.atlassian.net"),
        (
            " HTTPS://acme.atlassian.net/ ",
            "https://acme.atlassian.net",
        ),
        ("acme.atlassian.net", "https://acme.atlassian.net"),
        (
            "wiki.example.com:8443/docs/",
            "https://wiki.example.com:8443/docs",
        ),
    ] {
        let dir = tempfile::tempdir().expect("dir");
        let (hub, transport) = confluence_hub(dir.path());
        connect_confluence(&hub, typed).expect(typed);
        assert_eq!(hub.snapshot().config.confluence_site, site);
        assert_eq!(
            transport.calls.lock()[0].1,
            format!("{site}/wiki/rest/api/user/current")
        );
    }
}

#[test]
fn a_confluence_account_saved_with_http_fetches_nothing_and_asks_to_connect_again() {
    let dir = tempfile::tempdir().expect("dir");
    let (hub, transport) = confluence_hub(dir.path());
    assert!(hub.store_account_secret(LiveSourceId::Confluence, "tok"));
    hub.update(false, |s| {
        s.config.confluence_site = "http://wiki.example.com".into();
        s.config.confluence_email = "me@example.com".into();
        s.set_account(
            LiveSourceId::Confluence,
            Some(sources::account("acc-1", None, None, 1)),
        );
        s.create_folder(
            "lf".into(),
            "p",
            LiveFolderKind::Documents,
            Some(vec![LiveSourceId::Confluence]),
            0,
        );
    });
    hub.refresh_folder("lf", true);
    assert!(transport.calls.lock().is_empty());
    assert_eq!(hub.status_text("lf"), "Connect Confluence in Settings");
    assert_eq!(hub.secrets.get("confluence").as_deref(), Some("tok"));
    let live = hub.snapshot();
    assert_eq!(live.config.confluence_site, "http://wiki.example.com");
    assert!(live.accounts.contains_key(&LiveSourceId::Confluence));

    connect_confluence(&hub, "https://wiki.example.com").expect("connected again");
    hub.refresh_folder("lf", true);
    assert_eq!(hub.status_text("lf"), "Updated just now");
}
