use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ardia_engine::mock::MockCall;
use ardia_engine::{
    BrowserEngine, EngineEvent, EngineTabId, EngineWindowId, GlobalCommand, HostPolicy,
    MockBrowserEngine, PromptKey,
};
use ardia_state::actions::PageUpdate;
use ardia_state::settings::SettingsPatch;
use ardia_state::tabs::FindState;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, ProfileId, TabId, WindowId};
use ardia_ui::{HostCommand, UiHost};
use parking_lot::Mutex;

use super::closing::same_tabs;
use super::{AppCoordinator, ClosingPages, CoordinatorConfig, ShellEffect, action_name};

fn unstarted_app(launch: &str) -> (Arc<AppCoordinator>, Arc<MockBrowserEngine>) {
    unstarted_app_with(launch, CoordinatorConfig::default())
}

pub(crate) fn unstarted_app_with(
    launch: &str,
    config: CoordinatorConfig,
) -> (Arc<AppCoordinator>, Arc<MockBrowserEngine>) {
    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch(launch),
    ));
    let mock = Arc::new(MockBrowserEngine::started());
    let engine: Arc<dyn BrowserEngine> = mock.clone();
    let app = AppCoordinator::new(store, engine, config);
    (app, mock)
}

fn plain_app() -> (Arc<AppCoordinator>, Arc<MockBrowserEngine>) {
    let (app, mock) = unstarted_app("unit");
    app.start();
    app.pump();
    app.take_effects();
    (app, mock)
}

#[test]
fn service_overflow_requeries_loaded_projections_without_another_change() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, mock) = plain_app();
    let profile = ProfileId::default_profile();
    app.fetch_extensions(&profile);
    app.pump();
    mock.set_service_handler("ac_history_query", |_, _| {
        Ok(serde_json::json!({"entries":[{"u":"https://recovered.test/","t":"Fresh","v":[100]}]}))
    });
    mock.take_calls();
    for i in 0..ardia_engine::DEFAULT_EVENT_CAPACITY {
        mock.emit(EngineEvent::TabWillClose {
            tab: EngineTabId::from_raw(100_000 + i as u64).unwrap(),
        });
    }
    for topic in ["bookmarks.changed", "history.changed", "extensions.changed"] {
        mock.emit(EngineEvent::Service(ardia_engine::ServiceEvent {
            topic: topic.into(),
            profile: None,
            off_the_record: false,
            payload: serde_json::Value::Null,
        }));
    }
    app.pump();
    let calls = mock.take_calls();
    assert!(
        app.store()
            .snapshot()
            .history_of(&profile)
            .and_then(|history| history.get("https://recovered.test/"))
            .is_some_and(|entry| entry.title == "Fresh")
    );
    for service in [
        "ac_bookmarks_tree",
        "ac_history_query",
        "ac_extensions_list",
    ] {
        assert!(
            calls
                .iter()
                .any(|call| matches!(call, MockCall::Service { name, .. } if name == service)),
            "{service}"
        );
    }
}

#[test]
fn host_commands_route_find_to_the_bound_page_and_reset_the_tab() {
    use ardia_engine::TabCommand;

    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, mock) = plain_app();
    let tab = app.active_tab().expect("active tab");
    let page = app.engine_tab(&tab).expect("bound page");
    let host: &dyn UiHost = app.as_ref();
    host.send(HostCommand::FindInPage {
        tab: tab.clone(),
        query: "needle".into(),
        forward: false,
    });
    let find = || {
        host.store()
            .read(|state| state.tab(tab.as_str()).expect("tab").live.find.clone())
    };
    assert!(find().open);
    let query = TabCommand::Find {
        text: "needle".into(),
        forward: false,
    };
    assert!(mock.calls().contains(&MockCall::Tab(page, query)));
    host.send(HostCommand::StopFinding(tab.clone()));
    assert_eq!(find(), FindState::default());
    assert!(
        mock.calls()
            .contains(&MockCall::Tab(page, TabCommand::StopFinding))
    );
}

fn page_work(mock: &MockBrowserEngine) -> Vec<String> {
    mock.take_calls()
        .into_iter()
        .filter_map(|call| match call {
            MockCall::DevTools(_, method, params) if method == "Runtime.evaluate" => {
                let script = params?["expression"].as_str()?.to_owned();
                Some(script.rsplit_once("})()).")?.1.to_owned())
            }
            MockCall::Tab(_, ardia_engine::TabCommand::Find { text, forward }) => {
                Some(format!("find {text}{}", if forward { "" } else { " back" }))
            }
            _ => None,
        })
        .collect()
}

fn show_find(host: &dyn UiHost, tab: &TabId, query: &str, open: bool, replace: bool) {
    host.dispatch(Action::SetFind {
        tab: tab.clone(),
        find: FindState {
            open,
            replace,
            query: query.into(),
            ..FindState::default()
        },
    });
}

fn search(host: &dyn UiHost, tab: &TabId, query: &str, replace: bool) {
    show_find(host, tab, query, true, replace);
    host.send(HostCommand::FindInPage {
        tab: tab.clone(),
        query: query.into(),
        forward: true,
    });
}

#[test]
fn a_search_remembers_the_text_field_before_it_takes_the_focus_away() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, mock) = plain_app();
    let tab = app.active_tab().expect("active tab");
    let host: &dyn UiHost = app.as_ref();
    let searched = |query: &str, replace: bool| {
        search(host, &tab, query, replace);
        page_work(&mock)
    };
    mock.take_calls();
    assert_eq!(searched("a", false), ["remember()", "find a"]);
    assert_eq!(searched("aw", true), ["remember()", "find aw"]);
    host.send(HostCommand::ReplaceInPage {
        tab: tab.clone(),
        query: "aw".into(),
        replacement: "here".into(),
        all: true,
    });
    let replaced = ["remember()", r#"replace("aw", "here", true)"#, "find aw"];
    assert_eq!(page_work(&mock), replaced);
    host.send(HostCommand::StopFinding(tab.clone()));
    show_find(host, &tab, "", true, true);
    let cleared = searched("a", true);
    assert_eq!(cleared, ["remember()", "find a"], "clearing keeps it");
    host.send(HostCommand::StopFinding(tab.clone()));
    show_find(host, &tab, "a", false, true);
    assert_eq!(page_work(&mock), ["forget()"], "closing forgets it");
    assert_eq!(searched("a", true), ["remember()", "find a"]);
    let window = app.window_of(&tab).expect("the tab's window");
    assert!(app.handle_unclaimed_escape_in_window(window));
    app.pump();
    assert_eq!(page_work(&mock), ["forget()"], "so does Escape");
}

#[test]
fn find_work_waits_for_the_page_and_runs_in_the_order_it_was_asked() {
    use ardia_engine::mock_gate::HeldKind;

    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, mock) = plain_app();
    let tab = app.active_tab().expect("active tab");
    let host: &dyn UiHost = app.as_ref();
    let idle = app.poll_parked();
    let while_the_page_is_slow = |ask: &dyn Fn()| {
        mock.take_calls();
        mock.gate()
            .hold(|kind| matches!(kind, HeldKind::DevTools { .. }));
        ask();
        let early = mock.take_calls().into_iter().any(|call| {
            matches!(
                call,
                MockCall::Tab(_, ardia_engine::TabCommand::Find { .. })
            )
        });
        assert!(!early, "nothing is searched before the page answers");
        mock.gate().stop_holding();
        mock.gate().release_all();
        assert_eq!(app.poll_parked(), idle, "nothing is left waiting");
        let mut work = page_work(&mock);
        work.retain(|step| step != "remember()");
        work
    };
    let typed = while_the_page_is_slow(&|| {
        for query in ["a", "aw", "away"] {
            search(host, &tab, query, false);
        }
    });
    assert_eq!(typed, ["find away"], "only the newest text is searched");
    let retyped = while_the_page_is_slow(&|| {
        for query in ["a", "ab", "a"] {
            search(host, &tab, query, false);
        }
    });
    assert_eq!(retyped, ["find a"], "going back to a text searches it once");
    let stepped = while_the_page_is_slow(&|| {
        search(host, &tab, "away", true);
        for forward in [true, false] {
            host.send(HostCommand::FindInPage {
                tab: tab.clone(),
                query: "away".into(),
                forward,
            });
        }
    });
    let steps = ["find away", "find away", "find away back"];
    assert_eq!(stepped, steps, "each Next and Previous counts");
    let reopened = while_the_page_is_slow(&|| {
        search(host, &tab, "away", true);
        show_find(host, &tab, "away", false, true);
        search(host, &tab, "away", true);
    });
    assert_eq!(
        reopened,
        ["forget()", "find away"],
        "a reopened bar starts over"
    );
}

#[test]
fn a_search_never_lands_on_a_page_that_was_not_asked_about_its_field() {
    use ardia_engine::OpenTab;
    use ardia_engine::mock_gate::HeldKind;

    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, mock) = plain_app();
    let tab = app.active_tab().expect("active tab");
    let window = app.window_of(&tab).expect("the tab's window");
    let host: &dyn UiHost = app.as_ref();
    let move_to_a_new_page = || {
        let engine_window = app.engine_window(&window).expect("an engine window");
        let profile = app
            .engine_profile(&ProfileId::default_profile())
            .expect("a profile");
        let request = OpenTab {
            url: "https://moved.test/".into(),
            profile,
            foreground: false,
            container: None,
        };
        let fresh = mock.open_tab(engine_window, request).expect("a new page");
        app.bind_tab_in(&tab, fresh, &window, Some(profile));
        fresh
    };
    let searched = |calls: &[MockCall]| {
        calls
            .iter()
            .filter(|call| {
                matches!(
                    call,
                    MockCall::Tab(_, ardia_engine::TabCommand::Find { .. })
                )
            })
            .count()
    };
    search(host, &tab, "away", true);
    assert_eq!(searched(&mock.take_calls()), 1, "a tab that stays searches");

    let replace = || {
        host.send(HostCommand::ReplaceInPage {
            tab: tab.clone(),
            query: "away".into(),
            replacement: "here".into(),
            all: true,
        });
    };
    let find = || search(host, &tab, "away", true);
    for (what, ask) in [("Find", &find as &dyn Fn()), ("Replace", &replace)] {
        mock.gate()
            .hold(|kind| matches!(kind, HeldKind::DevTools { .. }));
        ask();
        let fresh = move_to_a_new_page();
        mock.gate().stop_holding();
        mock.gate().release_all();
        app.poll_parked();
        assert_eq!(searched(&mock.take_calls()), 0, "{what} on the new page");

        find();
        let calls = mock.take_calls();
        assert_eq!(searched(&calls), 1, "the next search after {what} runs");
        let worlds: Vec<u64> = calls
            .iter()
            .filter_map(|call| match call {
                MockCall::DevTools(_, method, params) if method == "Runtime.evaluate" => {
                    params.as_ref()?["contextId"].as_u64()
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            worlds,
            [fresh.get() + 1000],
            "only the new page's own world"
        );
    }
}

fn open_window(
    app: &AppCoordinator,
    kind: WindowKind,
    profile: Option<ProfileId>,
    url: Option<&str>,
) -> WindowId {
    app.dispatch_action(Action::OpenWindow {
        kind,
        profile,
        url: url.map(str::to_owned),
        frame: None,
    })
    .expect("window")
    .window
    .expect("window id")
}

fn opened_windows(app: &AppCoordinator) -> Vec<WindowId> {
    app.take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            ShellEffect::OpenBrowserWindow { window, .. } => Some(window),
            _ => None,
        })
        .collect()
}

fn first_engine_window(app: &AppCoordinator) -> EngineWindowId {
    *app.bridge
        .lock()
        .windows
        .iter()
        .next()
        .expect("engine window")
        .1
}

fn downloading(app: &AppCoordinator, id: &str) {
    let row: ardia_state::downloads::Download = serde_json::from_value(serde_json::json!({
        "id": id,
        "url": "https://files.test/big.zip",
        "filename": "big.zip",
        "state": "downloading",
    }))
    .expect("row");
    app.dispatch_action(Action::UpsertDownload {
        download: Box::new(row),
    })
    .expect("listed");
}

fn download_questions(app: &AppCoordinator) -> Vec<(u32, bool)> {
    app.take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            ShellEffect::ConfirmQuitWithDownloads { count, .. } => Some((count, true)),
            ShellEffect::ConfirmCloseWithDownloads {
                count, quitting, ..
            } => Some((count, quitting)),
            _ => None,
        })
        .collect()
}

fn quitting_app() -> (Arc<AppCoordinator>, Arc<MockBrowserEngine>) {
    let (app, mock) = plain_app();
    open_window(&app, WindowKind::Main, None, None);
    app.pump();
    downloading(&app, &format!("{}1", crate::webkit::downloads::ID_PREFIX));
    app.take_effects();
    (app, mock)
}

#[test]
fn an_engine_dialog_belongs_to_the_front_window_and_the_engine_hears_when_it_closes() {
    let (app, mock) = plain_app();
    let parent = || crate::policy::AppPolicy::new(Arc::downgrade(&app), Vec::new()).dialog_parent();
    let settings = gpui::WindowId::from(7);
    assert_eq!(parent(), None);
    app.front_windows.lock().came_forward(settings, 0x7000);
    assert_eq!(parent(), Some(0x7000));
    app.front_window_closed(gpui::WindowId::from(8));
    assert_eq!(parent(), Some(0x7000));
    app.front_window_closed(settings);
    app.front_window_closed(settings);
    assert_eq!(parent(), None);
    let closed: Vec<_> = mock
        .calls()
        .into_iter()
        .filter(|call| matches!(call, MockCall::AppWindowClosed(_)))
        .collect();
    assert_eq!(closed, [MockCall::AppWindowClosed(0x7000)]);
}

fn system_quit() -> EngineEvent {
    EngineEvent::MenuCommand {
        command: "terminateRequested".into(),
        arg: None,
    }
}

fn system_quit_attempt(command: &str, attempt: &str) -> EngineEvent {
    EngineEvent::MenuCommand {
        command: command.into(),
        arg: Some(attempt.into()),
    }
}

fn emit_confirm_downloads(mock: &MockBrowserEngine, window: EngineWindowId, request: u64) {
    mock.emit(EngineEvent::ConfirmCloseWithDownloads {
        window,
        count: 1,
        request,
    });
}

fn emit_overflow(mock: &MockBrowserEngine, base: u64) {
    for n in 0..(ardia_engine::DEFAULT_EVENT_CAPACITY as u64 * 4 + 8) {
        mock.emit(EngineEvent::TabWillClose {
            tab: EngineTabId::from_raw(base + n).expect("tab"),
        });
    }
}

fn holds_terminate(app: &Arc<AppCoordinator>) -> bool {
    crate::policy::AppPolicy::new(Arc::downgrade(app), Vec::new()).holds_terminate()
}

fn terminate_attempts(mock: &MockBrowserEngine) -> Vec<(bool, Option<String>)> {
    mock.calls()
        .into_iter()
        .filter_map(|call| match call {
            MockCall::Global(GlobalCommand::AnswerTerminate { quit, attempt }) => {
                Some((quit, attempt))
            }
            _ => None,
        })
        .collect()
}

fn terminate_answers(mock: &MockBrowserEngine) -> Vec<bool> {
    terminate_attempts(mock)
        .into_iter()
        .map(|(quit, _)| quit)
        .collect()
}

fn has_resolved_downloads(mock: &MockBrowserEngine, request: u64) -> bool {
    mock.calls().contains(&MockCall::Global(
        GlobalCommand::ResolveCloseWithDownloads {
            request,
            close_anyway: true,
        },
    ))
}

fn current_attempt(app: &AppCoordinator) -> u64 {
    app.quit_attempt.lock().map_or(0, |attempt| attempt.id)
}

fn quits(app: &AppCoordinator) -> bool {
    app.take_effects().contains(&ShellEffect::Quit)
}

fn background_tab(app: &AppCoordinator, window: &WindowId, url: &str) -> TabId {
    app.dispatch_action(Action::NewTab {
        window: window.clone(),
        tab: ardia_state::NewTab {
            url: Some(url.into()),
            background: true,
            ..ardia_state::NewTab::default()
        },
    })
    .unwrap()
    .tab
    .unwrap()
}

fn setup_rejected_update(with_copy: bool) -> tempfile::TempDir {
    let caches = tempfile::tempdir().unwrap();
    if with_copy {
        let copy = caches.path().join("abc").join("Ardia.app");
        std::fs::create_dir_all(copy.join("Contents")).unwrap();
        std::fs::write(
            copy.join("Contents/Info.plist"),
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
             <plist version=\"1.0\"><dict>\
             <key>CFBundleVersion</key><string>100</string>\
             </dict></plist>",
        )
        .unwrap();
    }
    crate::updater::staged_copies::under_for_test(caches.path().to_path_buf());
    crate::updater::reject_staged_for_test("100");
    caches
}

#[test]
fn action_names_and_replay_tab_equality() {
    assert_eq!(
        action_name(&Action::OpenLastWindowOrNew),
        "OpenLastWindowOrNew"
    );
    assert_eq!(
        action_name(&Action::ActivateTab {
            tab: TabId::new("t")
        }),
        "ActivateTab"
    );
    let tabs = |ids: &[&str]| ids.iter().map(|id| TabId::new(*id)).collect::<Vec<_>>();
    assert!(same_tabs(&tabs(&["a", "b"]), &tabs(&["b", "a"])));
    assert!(!same_tabs(&tabs(&["a", "b"]), &tabs(&["a"])));
    assert!(!same_tabs(&tabs(&["a"]), &tabs(&["c"])));
    let pages = ClosingPages {
        removed: tabs(&["a"]),
        unloaded: tabs(&["p"]),
    };
    assert_eq!(pages.all(), tabs(&["a", "p"]));
}

#[test]
fn launch_ordering_waits_for_focused_window_profile_and_plugin_discovery() {
    let (app, mock) = unstarted_app("unit");
    app.show_windows_before_tabs();
    let ran = Arc::new(AtomicUsize::new(0));
    let tabs_when_ran = Arc::new(Mutex::new(None));
    {
        let (ran, tabs_when_ran, mock) = (ran.clone(), tabs_when_ran.clone(), mock.clone());
        app.after_first_windows(move |_| {
            ran.fetch_add(1, Ordering::SeqCst);
            *tabs_when_ran.lock() = Some(mock.live_tabs().len());
        });
    }
    let restored = open_window(
        &app,
        WindowKind::Main,
        None,
        Some("https://restored.example/"),
    );
    assert!(mock.live_tabs().is_empty());
    app.start();
    assert!(opened_windows(&app).contains(&restored));
    assert_eq!(ran.load(Ordering::SeqCst), 0);
    app.pump();
    assert_eq!(ran.load(Ordering::SeqCst), 1);
    assert!(tabs_when_ran.lock().is_some_and(|tabs| tabs > 0));
    app.pump();
    app.pump();
    assert_eq!(ran.load(Ordering::SeqCst), 1);

    let (app, mock) = unstarted_app("unit-multi");
    app.show_windows_before_tabs();
    let first = open_window(&app, WindowKind::Main, None, Some("https://first.example/"));
    let second = open_window(
        &app,
        WindowKind::Main,
        None,
        Some("https://second.example/"),
    );
    assert_eq!(app.focused_window().as_ref(), Some(&second));
    assert!(app.should_focus_browser_window(&second));
    assert!(!app.should_focus_browser_window(&first));
    app.start();
    assert_eq!(opened_windows(&app), vec![second]);
    assert!(mock.live_tabs().is_empty());
    app.pump();
    assert_eq!(opened_windows(&app), vec![first]);
    assert_eq!(mock.live_tabs().len(), 1);
    app.pump();
    assert_eq!(mock.live_tabs().len(), 2);

    let (app, _) = unstarted_app("unit-primary-hold");
    app.show_windows_before_tabs();
    let work = app
        .dispatch_action(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .unwrap()
        .profile
        .unwrap();
    let first = open_window(&app, WindowKind::Main, None, Some("https://first.example/"));
    let second = open_window(
        &app,
        WindowKind::Main,
        Some(work.clone()),
        Some("https://second.example/"),
    );
    assert_eq!(app.focused_window().as_ref(), Some(&second));
    app.bridge.lock().profile_waits.insert(work, 1);
    app.start();
    assert_eq!(opened_windows(&app), vec![second]);
    for _ in 0..3 {
        app.mark_dirty();
        app.pump();
        assert!(opened_windows(&app).is_empty());
    }
    assert!(!app.first_window_tabs_shown.load(Ordering::Acquire));
    *app.first_window_hold_since.lock() =
        Some(std::time::Instant::now() - std::time::Duration::from_secs(3));
    app.mark_dirty();
    app.pump();
    assert_eq!(opened_windows(&app), vec![first]);
    assert!(app.first_window_tabs_shown.load(Ordering::Acquire));
}

#[test]
fn launch_warms_a_spare_renderer_for_the_restored_page_once_its_window_shows() {
    let (app, mock) = unstarted_app("unit-launch-spare");
    app.show_windows_before_tabs();
    open_window(
        &app,
        WindowKind::Main,
        None,
        Some("https://restored.example/"),
    );
    mock.take_calls();
    app.start();
    assert!(
        mock.live_tabs().is_empty(),
        "the window shows before its tabs"
    );
    let warms = |calls: &[MockCall]| {
        calls
            .iter()
            .filter(|call| {
                matches!(
                    call,
                    MockCall::Profile(_, ardia_engine::ProfileCommand::WarmSpareRenderer)
                )
            })
            .count()
    };
    assert_eq!(
        warms(&mock.take_calls()),
        0,
        "nothing but the window runs before it shows"
    );
    app.pump();
    assert_eq!(
        warms(&mock.take_calls()),
        1,
        "the pass after the window shows warms one spare renderer"
    );
    assert_eq!(mock.live_tabs().len(), 1);
    app.pump();
    assert_eq!(warms(&mock.take_calls()), 0);
}

#[test]
fn a_window_the_engine_asks_for_after_launch_starts_its_page_in_the_pass_that_opens_it() {
    let (app, mock) = unstarted_app("unit-later-window");
    app.show_windows_before_tabs();
    open_window(&app, WindowKind::Main, None, Some("https://first.example/"));
    app.start();
    for _ in 0..4 {
        app.pump();
    }
    assert!(app.first_window_tabs_shown.load(Ordering::Acquire));
    opened_windows(&app);
    let launched = mock.live_tabs().len();
    let later = app
        .dispatch_quietly(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: Some("https://later.example/".into()),
            frame: None,
        })
        .and_then(|outcome| outcome.window)
        .expect("a later window");
    app.pump();
    assert_eq!(opened_windows(&app), vec![later]);
    assert_eq!(mock.live_tabs().len(), launched + 1);
}

#[test]
fn external_activation_follows_the_routed_window_unless_focus_is_suppressed() {
    use ardia_engine::LinkActivation;

    for (hidden, background, little) in [
        (false, false, false),
        (false, false, true),
        (true, false, false),
        (false, true, false),
        (false, true, true),
        (true, false, true),
    ] {
        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, mock) = unstarted_app_with(
            "external-focus",
            CoordinatorConfig {
                background: hidden,
                ..Default::default()
            },
        );
        app.start();
        app.pump();
        app.dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set("openLinksInLittleArdia", little),
            from_sync: false,
        })
        .unwrap();
        let original = app.focused_window().unwrap();
        app.take_effects();
        let url = "https://link.example/";
        mock.emit(EngineEvent::OpenUrls {
            urls: vec![url.into()],
            sender: None,
            activation: if background {
                LinkActivation::Background
            } else {
                LinkActivation::Token("external".into())
            },
        });
        app.pump();
        let state = app.store.snapshot();
        let tab = state.tabs.values().find(|t| t.url == url).unwrap();
        assert_eq!(tab.window_id != original, little);
        if background {
            assert_eq!(state.focus_order.first(), Some(&original));
        }
        if little {
            assert_eq!(
                app.should_focus_browser_window(&tab.window_id),
                !hidden && !background
            );
            assert_eq!(
                app.window_presentation(&tab.window_id),
                if hidden || background {
                    super::Presentation::ShowInactive
                } else {
                    super::Presentation::Activate
                }
            );
        }
        let effects = app.take_effects();
        assert!(
            !effects
                .iter()
                .any(|e| matches!(e, ShellEffect::FocusWindow { .. }))
        );
        let activated: Vec<_> = effects
            .into_iter()
            .filter_map(|e| match e {
                ShellEffect::FocusWindowWithToken { window, token } => Some((window, token)),
                _ => None,
            })
            .collect();
        if hidden || background {
            assert!(activated.is_empty());
        } else {
            assert_eq!(activated, [(tab.window_id.clone(), "external".to_owned())]);
        }
    }
}

#[test]
fn a_background_launch_with_no_windows_shows_the_first_main_window_inactive() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, _) = unstarted_app("background-launch");
    app.open_launch_urls(
        &serde_json::json!({"urls": ["https://first.example/", "https://second.example/"]}),
        ardia_engine::LinkActivation::Background,
    )
    .unwrap();
    let state = app.store.snapshot();
    assert_eq!(state.windows.len(), 1);
    let window = state.main_window_for(None).unwrap();
    assert_eq!(state.windows[window].tab_ids.len(), 2);
    assert!(state.focus_order.is_empty());
    assert!(!app.should_focus_browser_window(window));
    assert_eq!(
        app.window_presentation(window),
        super::Presentation::ShowInactive
    );
}

#[test]
fn switching_to_a_tab_in_another_window_and_closing_after_asking() {
    let (app, _) = plain_app();
    let here = open_window(&app, WindowKind::Main, None, Some("https://here.example/"));
    let there = open_window(&app, WindowKind::Main, None, Some("https://x.example/"));
    app.dispatch_action(Action::FocusWindow { window: here })
        .unwrap();
    let x = app
        .store
        .snapshot()
        .active_tab(there.as_str())
        .map(|t| t.id.clone())
        .unwrap();
    app.take_effects();
    ardia_ui::switch_tab::switch_to_tab(app.as_ref(), x);
    assert_eq!(app.store.snapshot().focus_order.first(), Some(&there));
    assert!(
        app.take_effects()
            .iter()
            .any(|e| matches!(e, ShellEffect::FocusWindow { window } if *window == there))
    );

    let (app, _) = plain_app();
    let window = app.focused_window().unwrap();
    let source = background_tab(&app, &window, "https://source.example/");
    let other = background_tab(&app, &window, "https://other.example/");
    let peek = app
        .dispatch_action(Action::OpenPeek {
            window: window.clone(),
            url: "https://peek.example/".into(),
            source: Some(source.clone()),
        })
        .unwrap()
        .tab
        .unwrap();
    assert!(
        app.pages_closed_by(&Action::CloseTabs {
            tabs: vec![source.clone()],
            last_closes_window: false,
        })
        .all()
        .contains(&peek)
    );
    let chosen = app
        .closing_after_asking(
            Action::CloseTabs {
                tabs: vec![source.clone(), other.clone(), peek.clone()],
                last_closes_window: false,
            },
            &[source.clone(), other.clone()],
            std::slice::from_ref(&peek),
            false,
        )
        .expect("other tab can close");
    let closes = app.pages_closed_by(&chosen).all();
    assert!(!closes.contains(&peek) && !closes.contains(&source) && closes.contains(&other));

    let first = background_tab(&app, &window, "https://first.example/");
    let second = background_tab(&app, &window, "https://second.example/");
    let group = app
        .dispatch_action(Action::CreateGroup {
            tabs: vec![first.clone(), second.clone()],
            name: "Pair".into(),
        })
        .unwrap()
        .group
        .unwrap();
    let chosen = app
        .closing_after_asking(
            Action::CloseGroup {
                group: group.clone(),
            },
            std::slice::from_ref(&first),
            std::slice::from_ref(&second),
            false,
        )
        .expect("rest of group closes");
    assert_eq!(chosen, Action::CloseGroup { group });
    assert_eq!(app.pages_closed_by(&chosen).all(), vec![first]);
    assert!(app.store().snapshot().group_of(second.as_str()).is_none());

    let little = open_window(
        &app,
        WindowKind::LittleArdia,
        None,
        Some("https://form.example/"),
    );
    let page = app
        .store()
        .snapshot()
        .active_tab(little.as_str())
        .unwrap()
        .id
        .clone();
    let gone = Action::SwitchProfile {
        window: little,
        profile: ProfileId::new("deleted-while-asking"),
    };
    assert_eq!(
        app.closing_after_asking(gone, std::slice::from_ref(&page), &[], false),
        None
    );
}

#[test]
fn a_page_that_stays_cancels_a_container_change_instead_of_closing_its_siblings() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, _) = plain_app();
    let window = app.focused_window().unwrap();
    let home = app.store().snapshot().profile_order[0].clone();
    let work = app.store().snapshot().profiles[&home].containers[1]
        .id
        .clone();
    let asks = background_tab(&app, &window, "https://form.example/");
    let quiet = background_tab(&app, &window, "https://quiet.example/");
    for tab in [&asks, &quiet] {
        app.dispatch_action(Action::MoveTabToContainer {
            tab: tab.clone(),
            container: Some(work.clone()),
        })
        .unwrap();
    }
    let delete = Action::DeleteContainer {
        profile: home,
        container: work.clone(),
    };
    let mut both = vec![asks.clone(), quiet.clone()];
    both.sort();
    assert_eq!(app.pages_closed_by(&delete).unloaded, both);
    assert_eq!(
        app.closing_after_asking(
            delete.clone(),
            std::slice::from_ref(&quiet),
            std::slice::from_ref(&asks),
            false
        ),
        None
    );
    assert_eq!(
        app.closing_after_asking(delete.clone(), &both, &[], false),
        Some(delete.clone())
    );
    app.finish_closing(
        delete,
        both,
        std::slice::from_ref(&asks),
        Vec::new(),
        &HashSet::new(),
    );
    let snapshot = app.store().snapshot();
    assert!(
        snapshot.tab(quiet.as_str()).is_some(),
        "staying closes nothing"
    );
    assert_eq!(snapshot.tabs[&quiet].container_id, Some(work.clone()));
    assert!(
        snapshot.profiles[&snapshot.tabs[&quiet].profile_id]
            .container(&work)
            .is_some(),
        "and deletes nothing"
    );
}

#[test]
fn user_and_system_quit_download_prompts_and_plugin_shutdown() {
    let (app, _) = quitting_app();
    app.request_quit_from_user();
    app.request_quit_from_user();
    app.request_quit();
    assert_eq!(download_questions(&app), [(1, true)]);

    let (app, _) = quitting_app();
    app.dispatch_action(Action::UpdateSettings {
        patch: SettingsPatch::new().set("warnBeforeQuitting", true),
        from_sync: false,
    })
    .unwrap();
    app.take_effects();
    app.request_quit_from_user();
    assert_eq!(download_questions(&app), [(1, true)]);

    let (app, mock) = quitting_app();
    mock.emit(system_quit());
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    assert!(!app.is_shutting_down() && terminate_answers(&mock).is_empty());
    app.quit_with_downloads_confirmed(current_attempt(&app));
    assert_eq!(terminate_answers(&mock), [true]);
    assert!(!mock.calls().contains(&MockCall::Quit));

    let (app, mock) = quitting_app();
    mock.emit(system_quit());
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    app.quit_with_downloads_declined(current_attempt(&app));
    assert_eq!(terminate_answers(&mock), [false]);
    app.request_quit_from_user();
    assert_eq!(download_questions(&app), [(1, true)]);
    app.quit_with_downloads_declined(current_attempt(&app));
    app.hold_for_quit();
    emit_confirm_downloads(&mock, first_engine_window(&app), 9);
    app.pump();
    assert_eq!(download_questions(&app), [(2, true)]);

    let (app, mock) = quitting_app();
    assert!(!app.bridge.lock().windows.is_empty());
    downloading(&app, "chromium-download-1");
    app.take_effects();
    app.request_quit();
    assert_eq!(download_questions(&app), [(2, true)]);
    assert!(!app.is_shutting_down());
    app.quit_with_downloads_confirmed(current_attempt(&app));
    assert!(app.is_shutting_down());
    let window = first_engine_window(&app);
    emit_confirm_downloads(&mock, window, 7);
    app.pump();
    assert_eq!(download_questions(&app), []);
    mock.emit(EngineEvent::QuitCancelled);
    app.pump();
    app.hold_for_quit();
    emit_confirm_downloads(&mock, window, 8);
    app.pump();
    assert_eq!(download_questions(&app), [(2, true)]);
}

#[test]
fn a_relaunch_belongs_to_the_quit_that_asked_for_it() {
    let (app, _) = plain_app();
    app.request_quit_to_relaunch();
    assert!(quits(&app));
    assert!(app.quit_relaunches(), "a quit nothing held up relaunches");

    let (app, _) = quitting_app();
    app.request_quit_to_relaunch();
    assert_eq!(download_questions(&app), [(1, true)]);
    assert!(
        !app.quit_relaunches(),
        "nothing relaunches while it still asks"
    );
    app.quit_with_downloads_declined(current_attempt(&app));
    assert!(!app.quit_relaunches());
    app.request_quit_from_user();
    assert_eq!(download_questions(&app), [(1, true)]);
    app.quit_with_downloads_confirmed(current_attempt(&app));
    assert!(app.is_shutting_down());
    assert!(
        !app.quit_relaunches(),
        "a later ordinary quit doesn't relaunch after the relaunch was declined"
    );

    let (app, _) = quitting_app();
    app.request_quit_to_relaunch();
    assert_eq!(download_questions(&app), [(1, true)]);
    app.quit_with_downloads_confirmed(current_attempt(&app));
    assert!(
        app.quit_relaunches(),
        "confirming however late still relaunches"
    );

    let (app, mock) = plain_app();
    app.request_quit_to_relaunch();
    assert!(app.quit_relaunches());
    mock.emit(EngineEvent::QuitCancelled);
    app.pump();
    assert!(!app.is_shutting_down());
    assert!(
        !app.quit_relaunches(),
        "a quit the engine cancelled doesn't relaunch"
    );
    app.request_quit_from_user();
    assert!(quits(&app));
    assert!(!app.quit_relaunches());
}

#[test]
fn system_quit_overflows_resyncs_and_in_flight_cancel_ordering() {
    let (app, mock) = quitting_app();
    mock.emit(system_quit());
    emit_overflow(&mock, 1_000_000);
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    assert!(holds_terminate(&app));
    app.quit_with_downloads_declined(current_attempt(&app));
    assert_eq!(terminate_answers(&mock), [false]);
    assert!(mock.events().open_prompts().is_empty());

    let (app, mock) = quitting_app();
    mock.emit(system_quit_attempt("terminateRequested", "1"));
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    app.quit_with_downloads_confirmed(current_attempt(&app));
    assert!(app.is_shutting_down());
    mock.emit(EngineEvent::QuitCancelled);
    emit_overflow(&mock, 2_000_000);
    app.pump();
    assert!(!app.is_shutting_down() && current_attempt(&app) == 0);
    mock.emit(system_quit_attempt("terminateRequested", "2"));
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);

    let (app, mock) = quitting_app();
    mock.emit(system_quit_attempt("terminateRequested", "1"));
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    mock.emit(system_quit_attempt("terminateUnanswered", "1"));
    emit_overflow(&mock, 3_000_000);
    app.pump();
    assert_eq!(current_attempt(&app), 0);
    assert!(!app.holds_system_quit());
    app.request_quit_from_user();
    assert_eq!(download_questions(&app), [(1, true)]);

    let (app, mock) = quitting_app();
    mock.emit(system_quit_attempt("terminateRequested", "1"));
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    emit_overflow(&mock, 4_000_000);
    mock.emit(EngineEvent::QuitCancelled);
    mock.emit(system_quit_attempt("terminateRequested", "2"));
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    assert!(app.holds_system_quit());
    app.quit_with_downloads_confirmed(current_attempt(&app));
    assert_eq!(terminate_attempts(&mock), [(true, Some("2".into()))]);

    let (app, mock) = quitting_app();
    mock.emit(EngineEvent::WillShutDown);
    emit_overflow(&mock, 5_000_000);
    app.pump();
    assert_eq!(
        *app.system_quit.lock(),
        crate::system_quit::SystemQuit::ShuttingDown { attempt: None }
    );
    mock.emit(system_quit_attempt("terminateRequested", "2"));
    app.pump();
    assert!(download_questions(&app).is_empty());
    assert_eq!(terminate_attempts(&mock), [(true, Some("2".into()))]);

    let (app, mock) = quitting_app();
    mock.emit(system_quit_attempt("terminateRequested", "1"));
    app.pump();
    app.quit_with_downloads_confirmed(current_attempt(&app));
    download_questions(&app);
    mock.emit(EngineEvent::QuitCancelled);
    mock.emit(system_quit_attempt("terminateRequested", "2"));
    drop(app.feed.take_counted());
    *app.events_ahead.lock() = VecDeque::from([EngineEvent::QuitCancelled]);
    app.resync();
    assert_eq!(terminate_attempts(&mock), [(true, Some("1".into()))]);
    app.events_ahead.lock().clear();
    app.quit_cancelled_by_engine();
    assert_eq!(download_questions(&app), [(1, true)]);

    let (app, mock) = quitting_app();
    mock.emit(EngineEvent::WillShutDown);
    mock.emit(EngineEvent::QuitCancelled);
    drop(app.feed.take_counted());
    *app.events_ahead.lock() = VecDeque::from([EngineEvent::WillShutDown]);
    app.resync();
    app.apply_counted_events(vec![crate::counted::Counted::new(
        EngineEvent::WillShutDown,
    )]);
    assert!(!app.is_shutting_down());
    mock.emit(system_quit_attempt("terminateRequested", "2"));
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);

    let (app, mock) = quitting_app();
    mock.emit(EngineEvent::QuitCancelled);
    mock.emit(EngineEvent::QuitCancelled);
    mock.emit(system_quit_attempt("terminateRequested", "2"));
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);

    let (app, mock) = quitting_app();
    mock.emit(EngineEvent::QuitCancelled);
    mock.emit(EngineEvent::QuitCancelled);
    mock.emit(system_quit_attempt("terminateRequested", "2"));
    drop(app.feed.take_counted());
    *app.events_ahead.lock() = VecDeque::from([EngineEvent::QuitCancelled]);
    app.quit_cancelled_by_engine();
    assert!(download_questions(&app).is_empty());
    app.events_ahead.lock().clear();
    app.quit_cancelled_by_engine();
    assert_eq!(download_questions(&app), [(1, true)]);
}

#[test]
fn system_quit_refused_answers_and_superseded_attempts() {
    let (app, mock) = quitting_app();
    assert!(!holds_terminate(&app));
    mock.emit(system_quit());
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    assert!(holds_terminate(&app));
    mock.refuse_terminate_answers(true);
    app.quit_with_downloads_confirmed(current_attempt(&app));
    assert!(!holds_terminate(&app));
    mock.refuse_terminate_answers(false);
    mock.emit(EngineEvent::QuitCancelled);
    app.pump();
    mock.emit(system_quit());
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    assert!(holds_terminate(&app));
    app.quit_with_downloads_declined(current_attempt(&app));
    assert!(!holds_terminate(&app));

    let (app, mock) = quitting_app();
    mock.emit(system_quit());
    mock.emit(EngineEvent::QuitCancelled);
    app.pump();
    assert!(
        download_questions(&app).is_empty()
            && !app.is_shutting_down()
            && terminate_answers(&mock).is_empty()
    );
    mock.emit(system_quit_attempt("terminateRequested", "4"));
    mock.emit(system_quit_attempt("terminateUnanswered", "4"));
    app.pump();
    assert!(
        download_questions(&app).is_empty()
            && !app.is_shutting_down()
            && terminate_answers(&mock).is_empty()
    );

    let (app, mock) = quitting_app();
    mock.emit(system_quit_attempt("terminateRequested", "1"));
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    let first = current_attempt(&app);
    mock.emit(system_quit_attempt("terminateUnanswered", "1"));
    app.pump();
    assert_eq!(current_attempt(&app), 0);
    assert!(
        app.take_effects()
            .contains(&ShellEffect::DismissQuitQuestion { attempt: first })
    );
    mock.emit(system_quit_attempt("terminateRequested", "2"));
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    app.quit_with_downloads_confirmed(first);
    assert!(terminate_attempts(&mock).is_empty());
    app.quit_with_downloads_confirmed(current_attempt(&app));
    assert_eq!(terminate_attempts(&mock), [(true, Some("2".into()))]);

    let (app, mock) = quitting_app();
    mock.emit(system_quit_attempt("terminateRequested", "1"));
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    mock.emit(system_quit_attempt("terminateUnanswered", "1"));
    app.quit_with_downloads_confirmed(current_attempt(&app));
    assert!(!app.is_shutting_down() && terminate_attempts(&mock).is_empty());
    app.pump();
    mock.emit(system_quit_attempt("terminateRequested", "2"));
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    assert!(terminate_attempts(&mock).is_empty());

    let (app, mock) = quitting_app();
    mock.emit(system_quit_attempt("terminateRequested", "1"));
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    let first = current_attempt(&app);
    mock.events().settle_prompt(&PromptKey::Terminate);
    mock.emit(system_quit_attempt("terminateRequested", "2"));
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    assert_ne!(current_attempt(&app), first);
    app.quit_with_downloads_confirmed(current_attempt(&app));
    assert_eq!(terminate_attempts(&mock), [(true, Some("2".into()))]);

    let (app, mock) = quitting_app();
    mock.emit(system_quit_attempt("terminateRequested", "1"));
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    mock.refuse_terminate_answers(true);
    app.quit_with_downloads_confirmed(current_attempt(&app));
    mock.refuse_terminate_answers(false);
    assert!(!app.is_shutting_down() && current_attempt(&app) == 0);
    mock.emit(system_quit_attempt("terminateUnanswered", "1"));
    mock.emit(system_quit_attempt("terminateRequested", "2"));
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    assert!(
        terminate_attempts(&mock)
            .iter()
            .all(|(_, a)| a.as_deref() != Some("2"))
    );

    let (app, mock) = quitting_app();
    mock.emit(system_quit());
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    let first = current_attempt(&app);
    mock.emit(EngineEvent::MenuCommand {
        command: "terminateUnanswered".into(),
        arg: None,
    });
    app.pump();
    assert_eq!(current_attempt(&app), 0);
    mock.emit(system_quit());
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    app.quit_with_downloads_confirmed(first);
    assert!(terminate_answers(&mock).is_empty());

    let (app, mock) = quitting_app();
    mock.emit(EngineEvent::WillShutDown);
    mock.emit(EngineEvent::QuitCancelled);
    mock.emit(system_quit_attempt("terminateRequested", "2"));
    app.pump();
    assert!(!app.is_shutting_down());
    assert_eq!(download_questions(&app), [(1, true)]);
    assert!(terminate_attempts(&mock).is_empty());
}

#[test]
fn unnumbered_automatic_joined_and_cancelled_system_quits() {
    for confirm_old in [true, false] {
        let (app, mock) = quitting_app();
        mock.emit(system_quit());
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        let first = current_attempt(&app);
        mock.emit(EngineEvent::QuitCancelled);
        mock.emit(system_quit());
        if confirm_old {
            app.quit_with_downloads_confirmed(first);
            assert!(!app.is_shutting_down());
        } else {
            app.quit_with_downloads_declined(first);
        }
        assert!(terminate_attempts(&mock).is_empty());
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        if confirm_old {
            app.quit_with_downloads_confirmed(current_attempt(&app));
            assert_eq!(terminate_attempts(&mock), [(true, Some("~2".into()))]);
        }
    }

    let (app, mock) = quitting_app();
    mock.emit(system_quit());
    app.pump();
    app.quit_with_downloads_confirmed(current_attempt(&app));
    assert_eq!(terminate_attempts(&mock), [(true, Some("~1".into()))]);
    download_questions(&app);
    mock.emit(system_quit());
    mock.emit(EngineEvent::QuitCancelled);
    mock.emit(system_quit());
    app.pump();
    assert_eq!(terminate_attempts(&mock), [(true, Some("~1".into()))]);
    assert_eq!(download_questions(&app), [(1, true)]);

    let (app, mock) = quitting_app();
    mock.emit(system_quit_attempt("terminateRequested", "1"));
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    let first = current_attempt(&app);
    mock.emit(EngineEvent::WillShutDown);
    mock.emit(EngineEvent::QuitCancelled);
    mock.emit(system_quit_attempt("terminateRequested", "2"));
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    assert_ne!(current_attempt(&app), first);
    app.quit_with_downloads_confirmed(first);
    app.quit_with_downloads_declined(first);
    assert!(terminate_attempts(&mock).is_empty());
    app.quit_with_downloads_confirmed(current_attempt(&app));
    assert_eq!(terminate_attempts(&mock), [(true, Some("2".into()))]);

    let (app, mock) = quitting_app();
    mock.emit(system_quit_attempt("terminateRequested", "1"));
    app.pump();
    app.quit_with_downloads_confirmed(current_attempt(&app));
    mock.refuse_terminate_answers(true);
    mock.emit(system_quit_attempt("terminateRequested", "2"));
    app.pump();
    mock.refuse_terminate_answers(false);
    assert!(!app.is_shutting_down());
    app.take_effects();
    mock.emit(system_quit_attempt("terminateUnanswered", "2"));
    mock.emit(system_quit_attempt("terminateRequested", "3"));
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);

    let (app, mock) = quitting_app();
    mock.emit(system_quit_attempt("terminateRequested", "1"));
    app.pump();
    app.quit_with_downloads_confirmed(current_attempt(&app));
    mock.emit(EngineEvent::WillShutDown);
    app.pump();
    mock.refuse_terminate_answers(true);
    mock.emit(system_quit_attempt("terminateRequested", "2"));
    app.pump();
    mock.refuse_terminate_answers(false);
    assert!(app.is_shutting_down());
    let count_2 = |only_yes: bool| {
        terminate_attempts(&mock)
            .iter()
            .filter(|(q, a)| (!only_yes || *q) && a.as_deref() == Some("2"))
            .count()
    };
    let before = count_2(false);
    mock.emit(EngineEvent::EventsDropped {
        count: 1,
        resync: true,
    });
    app.pump();
    assert!(count_2(true) > before);

    let (app, mock) = quitting_app();
    mock.emit(system_quit_attempt("terminateRequested", "1"));
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    let first = current_attempt(&app);
    app.request_quit_from_user();
    assert!(download_questions(&app).is_empty());
    mock.emit(system_quit_attempt("terminateRequested", "2"));
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    assert_ne!(current_attempt(&app), first);
    app.quit_with_downloads_confirmed(first);
    app.quit_with_downloads_declined(first);
    assert!(terminate_attempts(&mock).is_empty());

    let (app, mock) = quitting_app();
    mock.emit(system_quit());
    app.pump();
    assert_eq!(download_questions(&app), [(1, true)]);
    let first = current_attempt(&app);
    app.quit_with_downloads_declined(first);
    assert_eq!(terminate_answers(&mock), [false]);
    app.request_quit_from_user();
    assert_eq!(download_questions(&app), [(1, true)]);
    let second = current_attempt(&app);
    assert_ne!(first, second);
    mock.emit(EngineEvent::QuitCancelled);
    app.pump();
    app.quit_with_downloads_declined(first);
    app.quit_with_downloads_confirmed(first);
    app.request_quit_from_user();
    assert_eq!(download_questions(&app), []);
    assert!(!app.is_shutting_down());
    app.quit_with_downloads_confirmed(second);
    assert!(quits(&app));

    let (app, mock) = quitting_app();
    app.request_quit_from_user();
    assert_eq!(download_questions(&app), [(1, true)]);
    let own = current_attempt(&app);
    mock.emit(system_quit_attempt("terminateRequested", "1"));
    app.pump();
    assert!(download_questions(&app).is_empty());
    mock.emit(EngineEvent::QuitCancelled);
    app.pump();
    assert_eq!(current_attempt(&app), own);
    app.quit_with_downloads_confirmed(own);
    assert!(quits(&app) && terminate_answers(&mock).is_empty());

    let (app, mock) = quitting_app();
    app.request_quit_from_user();
    assert_eq!(download_questions(&app), [(1, true)]);
    let own = current_attempt(&app);
    mock.emit(system_quit_attempt("terminateRequested", "1"));
    app.pump();
    mock.emit(EngineEvent::QuitCancelled);
    mock.emit(EngineEvent::WillShutDown);
    app.pump();
    app.quit_with_downloads_confirmed(own);
    assert!(!quits(&app));

    for end_via_unanswered in [false, true] {
        let (app, mock) = quitting_app();
        let id = if end_via_unanswered { "11" } else { "9" };
        mock.emit(system_quit_attempt("terminateRequested", id));
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        let answered = current_attempt(&app);
        app.quit_with_downloads_confirmed(answered);
        assert_eq!(terminate_attempts(&mock), [(true, Some(id.into()))]);
        assert!(app.is_shutting_down());
        if end_via_unanswered {
            mock.emit(system_quit_attempt("terminateUnanswered", id));
        } else {
            mock.emit(EngineEvent::QuitCancelled);
        }
        app.pump();
        assert!(!app.is_shutting_down());
        app.request_quit_from_user();
        assert_ne!(current_attempt(&app), answered);
        assert_eq!(download_questions(&app), [(1, true)]);
    }
}

#[test]
fn rejected_update_holds_quits_and_download_confirmations() {
    let caches = setup_rejected_update(true);
    let (app, _) = plain_app();
    let asked = std::time::Instant::now();
    app.request_quit_from_user();
    assert!(!quits(&app));
    let attempt = current_attempt(&app);
    assert!(matches!(
        crate::updater::answer_for_staged("100", "1.0", None, false),
        crate::updater::StagedAnswer::Skip
    ));
    crate::updater::wait_for_skip_probe_for_test();
    app.check_update_hold(attempt, asked);
    assert!(!quits(&app));
    std::fs::remove_dir_all(caches.path().join("abc")).unwrap();
    crate::updater::recheck_skip_probe_for_test();
    app.check_update_hold(attempt, asked);
    assert!(quits(&app));
    assert!(!crate::updater::rejected_update_outstanding());

    let _caches = setup_rejected_update(false);
    let (app, _) = plain_app();
    app.request_quit_from_user();
    let attempt = current_attempt(&app);
    app.check_update_hold(attempt, std::time::Instant::now());
    assert!(!quits(&app));
    let past = std::time::Instant::now() + crate::updater::REJECTED_UPDATE_HOLD;
    app.check_update_hold(attempt, past);
    assert!(quits(&app));
    app.check_update_hold(attempt, past);
    assert!(!quits(&app));

    let _caches = setup_rejected_update(false);
    let (app, _) = plain_app();
    app.request_quit_from_user();
    let ended = current_attempt(&app);
    app.end_quit_attempt(ended);
    app.request_quit_from_user();
    let next = current_attempt(&app);
    assert_ne!(next, ended);
    crate::updater::answer_for_staged("100", "1.0", None, false);
    crate::updater::wait_for_skip_probe_for_test();
    app.check_update_hold(ended, std::time::Instant::now());
    assert!(!quits(&app));
    app.check_update_hold(next, std::time::Instant::now());
    assert!(quits(&app));

    let caches = setup_rejected_update(true);
    let (app, mock) = plain_app();
    let asked = std::time::Instant::now();
    mock.emit(system_quit_attempt("terminateRequested", "7"));
    app.pump();
    assert!(app.holds_system_quit() && terminate_attempts(&mock).is_empty());
    let attempt = current_attempt(&app);
    assert!(matches!(
        crate::updater::answer_for_staged("100", "1.0", None, false),
        crate::updater::StagedAnswer::Skip
    ));
    crate::updater::wait_for_skip_probe_for_test();
    app.check_update_hold(attempt, asked);
    assert!(terminate_attempts(&mock).is_empty());
    std::fs::remove_dir_all(caches.path().join("abc")).unwrap();
    crate::updater::recheck_skip_probe_for_test();
    app.check_update_hold(attempt, asked);
    assert_eq!(terminate_attempts(&mock), [(true, Some("7".into()))]);

    let caches = setup_rejected_update(true);
    let (app, mock) = quitting_app();
    let window = first_engine_window(&app);
    emit_confirm_downloads(&mock, window, 41);
    app.pump();
    app.answer_close_with_downloads(41, true);
    assert!(has_resolved_downloads(&mock, 41));
    app.hold_for_quit();
    emit_confirm_downloads(&mock, window, 42);
    app.pump();
    let asked = std::time::Instant::now();
    app.answer_close_with_downloads(42, true);
    assert!(!has_resolved_downloads(&mock, 42));
    assert!(matches!(
        crate::updater::answer_for_staged("100", "1.0", None, false),
        crate::updater::StagedAnswer::Skip
    ));
    crate::updater::wait_for_skip_probe_for_test();
    app.check_download_quit_hold(42, asked);
    assert!(!has_resolved_downloads(&mock, 42));
    std::fs::remove_dir_all(caches.path().join("abc")).unwrap();
    crate::updater::recheck_skip_probe_for_test();
    app.check_download_quit_hold(42, asked);
    assert!(has_resolved_downloads(&mock, 42));

    let _caches = setup_rejected_update(false);
    let (app, mock) = quitting_app();
    let window = first_engine_window(&app);
    app.hold_for_quit();
    emit_confirm_downloads(&mock, window, 55);
    app.pump();
    app.answer_close_with_downloads(55, true);
    mock.emit(EngineEvent::QuitCancelled);
    app.pump();
    crate::updater::answer_for_staged("100", "1.0", None, false);
    crate::updater::wait_for_skip_probe_for_test();
    app.check_download_quit_hold(55, std::time::Instant::now());
    assert!(!has_resolved_downloads(&mock, 55));

    let _caches = setup_rejected_update(false);
    let (app, mock) = quitting_app();
    let window = first_engine_window(&app);
    app.hold_for_quit();
    emit_confirm_downloads(&mock, window, 56);
    app.pump();
    assert_eq!(download_questions(&app), [(2, true)]);
    app.answer_close_with_downloads(56, true);
    app.resync();
    assert!(download_questions(&app).is_empty());

    let _caches = setup_rejected_update(false);
    let (app, mock) = quitting_app();
    let window = first_engine_window(&app);
    emit_confirm_downloads(&mock, window, 57);
    app.pump();
    assert_eq!(download_questions(&app), [(1, false)]);
    app.hold_for_quit();
    app.answer_close_with_downloads(57, true);
    assert!(has_resolved_downloads(&mock, 57));

    let _caches = setup_rejected_update(true);
    assert!(matches!(
        crate::updater::answer_for_staged("100", "1.0", None, false),
        crate::updater::StagedAnswer::Skip
    ));
    crate::updater::wait_for_skip_probe_for_test();
    assert!(crate::updater::rejected_update_outstanding());
    crate::updater::on_staged("101", "1.1", None);
    assert!(!crate::updater::rejected_update_outstanding());
}

#[test]
fn answering_an_ordinary_quit_warning_after_a_joined_system_quit_ended_frees_subsequent_quits() {
    let warnings = crate::close_warnings::WarningCaptureGuard::new();
    let (app, mock) = plain_app();
    app.dispatch_action(Action::UpdateSettings {
        patch: SettingsPatch::new().set("warnBeforeQuitting", true),
        from_sync: false,
    })
    .unwrap();
    app.take_effects();

    app.request_quit_from_user();
    let first_attempt = current_attempt(&app);
    assert_ne!(first_attempt, 0);
    let first_reply = warnings.take_reply().expect("quit warning");
    mock.emit(system_quit_attempt("terminateRequested", "1"));
    app.pump();
    assert!(warnings.take_reply().is_none() && current_attempt(&app) == first_attempt);

    let confirm = || crate::close_warnings::WarningAnswer {
        confirmed: true,
        suppressed: false,
        dismissed: false,
    };
    mock.emit(EngineEvent::QuitCancelled);
    first_reply.send(confirm()).unwrap();
    app.poll_parked();
    assert!(!quits(&app) && terminate_attempts(&mock).is_empty() && current_attempt(&app) == 0);
    app.pump();
    assert_eq!(current_attempt(&app), 0);

    app.request_quit_from_user();
    let second_attempt = current_attempt(&app);
    assert!(second_attempt != 0 && second_attempt != first_attempt);
    warnings.take_reply().unwrap().send(confirm()).unwrap();
    app.poll_parked();
    assert!(quits(&app));
}

#[test]
fn pump_skips_reconcile_and_profile_info_on_scroll_and_progress_events() {
    use ardia_engine::{EngineError, EngineEvent, PageMessage, PageScrollAck, ViewToken};

    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, mock) = plain_app();
    app.start();
    app.pump();
    let tab = app.active_tab().expect("active tab");
    let engine_tab = app.engine_tab(&tab).expect("bound engine tab");
    let profile = app.store().snapshot().profile_order[0].clone();
    let engine_profile = app.engine_profile(&profile).expect("bound engine profile");
    let _cached_dir = app
        .service_profile_dir(&profile)
        .expect("cached profile dir");

    mock.fail_profile_info(
        engine_profile,
        Some(EngineError::UnknownProfile(engine_profile)),
    );

    let extension_action = |kind: &str| {
        mock.emit(EngineEvent::Service(ardia_engine::ServiceEvent {
            topic: "extensions.action".into(),
            profile: None,
            off_the_record: false,
            payload: serde_json::json!({ "kind": kind }),
        }));
    };
    let settled_page = || {
        mock.emit(EngineEvent::LoadingChanged {
            tab: engine_tab,
            loading: false,
        });
        mock.emit(EngineEvent::NavigationStateChanged {
            tab: engine_tab,
            can_go_back: true,
            can_go_forward: false,
        });
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_tab,
            title: "Settled".into(),
        });
    };
    settled_page();
    app.pump();
    let reconciles_before = app.reconcile_runs.load(Ordering::Relaxed);
    let view = ViewToken::from_raw(1).expect("view token");
    for i in 0..100 {
        mock.emit(EngineEvent::PageScroll {
            view,
            ack: PageScrollAck::Update,
            consumed: true,
        });
        mock.emit(EngineEvent::PageOverscroll {
            view,
            allows_horizontal: true,
        });
        mock.emit(EngineEvent::StatusText {
            tab: engine_tab,
            text: format!("https://link-{i}.example/"),
        });
        mock.emit(EngineEvent::ProgressChanged {
            tab: engine_tab,
            progress: f64::from(i) / 100.0,
        });
        mock.emit(EngineEvent::PageMessage {
            tab: engine_tab,
            message: PageMessage {
                kind: "scroll".into(),
                json: r#"{"y":120}"#.into(),
                frame_id: String::new(),
                origin: Some("https://example.com".into()),
                main_frame: true,
            },
        });
        settled_page();
        extension_action("action");
        let report = app.pump();
        assert_eq!(report.events, 9);
    }
    assert_eq!(
        app.reconcile_runs.load(Ordering::Relaxed),
        reconciles_before,
        "scroll, status, progress, page messages, load, navigation, title, and extension action ticks must not trigger reconcile"
    );
    assert_eq!(
        app.engine_profile(&profile),
        Some(engine_profile),
        "pump must not call profile_info on already-watched profiles during scroll and progress ticks"
    );

    mock.fail_profile_info(engine_profile, None);
    extension_action("registry");
    app.pump();
    let after_registry = app.reconcile_runs();
    assert!(
        after_registry > reconciles_before,
        "registry refresh must reconcile"
    );
    mock.emit(EngineEvent::UrlChanged {
        tab: engine_tab,
        url: "https://structural.example/".into(),
    });
    app.pump();
    assert!(
        app.reconcile_runs() > after_registry,
        "structural engine events must still trigger reconcile"
    );
}

#[test]
fn a_page_activation_of_a_background_tab_switches_to_it_and_counts_once() {
    let _started = crate::telemetry::test_client::start_isolated(true);
    let _scope = crate::control_scope::ControlScope::isolated();
    let world = crate::tab_lifecycle::tests::World::new(2);
    let app = &world.app;
    let wanted = world.hidden[1].clone();
    let period = crate::counted::current_period();
    ardia_telemetry::counts::take(period.as_ref());
    assert_eq!(app.active_tab(), Some(world.front.clone()));

    world.engine.emit(EngineEvent::ActivationRequested {
        tab: world.engine_tab(&wanted),
        reason: "page".into(),
        from_other_app: false,
    });
    world.pump();
    assert_eq!(app.active_tab(), Some(wanted.clone()));
    assert_eq!(
        world.engine.active_tab(first_engine_window(app)),
        Some(world.engine_tab(&wanted)),
        "the engine is told to show the tab the page asked for"
    );

    world.engine.emit(EngineEvent::ActivationRequested {
        tab: world.engine_tab(&wanted),
        reason: "page".into(),
        from_other_app: false,
    });
    world.pump();
    assert_eq!(app.active_tab(), Some(wanted));

    world.engine.emit(EngineEvent::ActivationRequested {
        tab: world.engine_tab(&world.hidden[0]),
        reason: "pictureInPicture".into(),
        from_other_app: false,
    });
    world.pump();
    assert_eq!(app.active_tab(), Some(world.hidden[0].clone()));
    let counts = ardia_telemetry::counts::take(period.as_ref());
    assert_eq!(
        counts
            .get("engine_page_activations")
            .and_then(serde_json::Value::as_u64),
        Some(1),
        "only page activations that switch tabs count; an active tab asked again and picture in picture do not"
    );
}

#[test]
fn a_tab_switch_reconciles_once_however_it_is_asked() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let world = crate::tab_lifecycle::tests::World::new(1);
    let app = &world.app;
    let first = world.hidden[0].clone();
    let second = world.front.clone();
    let before = app.reconcile_runs();
    app.dispatch(Action::ActivateTab { tab: first.clone() });
    world.pump();
    assert_eq!(app.active_tab(), Some(first.clone()));
    assert_eq!(app.reconcile_runs(), before + 1, "UI switch and its echo");

    world.engine.emit(EngineEvent::ActivationRequested {
        tab: world.engine_tab(&first),
        reason: "focus".into(),
        from_other_app: false,
    });
    app.post(move |app| {
        app.dispatch_action(Action::ActivateTab { tab: second })
            .unwrap();
    });
    world.pump();
    assert_eq!(app.active_tab(), Some(world.front.clone()));
    assert_eq!(
        app.reconcile_runs(),
        before + 2,
        "queued switch after events"
    );

    app.post(|_| {});
    world.pump();
    assert_eq!(app.reconcile_runs(), before + 3, "a job that ran no pass");

    app.post(|app| {
        app.reconcile();
        app.mark_dirty();
    });
    world.pump();
    assert_eq!(app.reconcile_runs(), before + 5, "work after a pass began");
    assert!(!app.has_pending_work());
}

#[test]
fn a_peek_that_learns_its_first_url_still_closes_on_back_once_expanded() {
    use ardia_engine::EngineEvent;

    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, mock) = plain_app();
    let source = app.active_tab().expect("active tab");
    let window = app
        .store()
        .snapshot()
        .tab(source.as_str())
        .expect("source")
        .window_id
        .clone();
    let peek = app
        .dispatch_action(Action::OpenPeek {
            window: window.clone(),
            url: "https://peek.example/article".into(),
            source: Some(source),
        })
        .unwrap()
        .tab
        .expect("peek tab");
    app.pump();
    app.dispatch_action(Action::UpdatePage {
        tab: peek.clone(),
        update: PageUpdate {
            url: Some(String::new()),
            ..PageUpdate::default()
        },
    })
    .unwrap();
    let engine_peek = app.engine_tab(&peek).expect("bound peek");
    mock.emit(EngineEvent::UrlChanged {
        tab: engine_peek,
        url: "https://peek.example/article".into(),
    });
    app.pump();
    assert!(!UiHost::back_to_new_tab(&*app, &peek));
    app.dispatch_action(Action::PromotePeek { window }).unwrap();
    app.pump();
    let state = app.store().snapshot();
    let expanded = state.tab(peek.as_str()).expect("expanded peek");
    assert!(!expanded.live.peek);
    let history = ardia_ui::content::nav_buttons::history_of(&state, expanded, &*app);
    assert!(history.back && history.back_closes);
}

#[test]
fn same_url_title_updates_keep_history_searchable_without_duplicating_visits_or_chasing_churn() {
    use ardia_engine::EngineEvent;

    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, mock) = plain_app();
    let tab = app.active_tab().expect("active tab");
    let engine_tab = app.engine_tab(&tab).expect("bound tab");
    let profile = app
        .store()
        .snapshot()
        .tab(tab.as_str())
        .expect("tab")
        .profile_id
        .clone();
    let url = "https://stream.example/live";
    mock.emit(EngineEvent::UrlChanged {
        tab: engine_tab,
        url: url.into(),
    });
    mock.emit(EngineEvent::TitleChanged {
        tab: engine_tab,
        title: "Loading channel...".into(),
    });
    app.pump();

    let state = app.store().snapshot();
    let engine_profile = state.engine_profile(&profile);
    let initial_entry = state
        .history
        .get(&engine_profile)
        .expect("history")
        .get(url)
        .expect("visit");
    assert_eq!(initial_entry.visits, 1);
    assert_eq!(initial_entry.title, "Loading channel...");
    assert_eq!(initial_entry.favicon, None);

    let rev_before_dup = app.store().current().0;
    mock.emit(EngineEvent::TitleChanged {
        tab: engine_tab,
        title: "Loading channel...".into(),
    });
    app.pump();
    assert_eq!(app.store().current().0, rev_before_dup);

    let icon = "https://stream.example/favicon.ico";
    mock.emit(EngineEvent::FaviconChanged {
        tab: engine_tab,
        url: Some(icon.into()),
    });
    mock.emit(EngineEvent::TitleChanged {
        tab: engine_tab,
        title: "Streamer - Live".into(),
    });
    app.pump();
    let after_hydrate = app.store().snapshot();
    let hydrated_history = Arc::clone(after_hydrate.history.get(&engine_profile).expect("history"));
    let hydrated = hydrated_history.get(url).expect("visit");
    assert_eq!(hydrated.visits, 1);
    assert_eq!(hydrated.title, "Streamer - Live");
    assert_eq!(hydrated.favicon.as_deref(), Some(icon));

    mock.emit(EngineEvent::TitleChanged {
        tab: engine_tab,
        title: "(1) Streamer - Live".into(),
    });
    mock.emit(EngineEvent::TitleChanged {
        tab: engine_tab,
        title: "(2) Streamer - Live".into(),
    });
    app.pump();
    let during_churn = app.store().snapshot();
    assert_eq!(
        during_churn.tab(tab.as_str()).expect("tab").title,
        "(2) Streamer - Live"
    );
    assert!(Arc::ptr_eq(
        &hydrated_history,
        during_churn.history.get(&engine_profile).expect("history")
    ));
    assert_eq!(
        during_churn
            .history
            .get(&engine_profile)
            .expect("history")
            .get(url)
            .expect("visit")
            .visits,
        1
    );

    mock.emit(EngineEvent::LoadingChanged {
        tab: engine_tab,
        loading: false,
    });
    app.pump();
    let after_settle = app.store().snapshot();
    let settled = after_settle
        .history
        .get(&engine_profile)
        .expect("history")
        .get(url)
        .expect("visit");
    assert_eq!(settled.visits, 1);
    assert_eq!(settled.title, "(2) Streamer - Live");

    mock.emit(EngineEvent::DocumentCommitted { tab: engine_tab });
    mock.emit(EngineEvent::TitleChanged {
        tab: engine_tab,
        title: "(2) Streamer - Live".into(),
    });
    app.pump();
    let after_reload = app.store().snapshot();
    assert_eq!(
        after_reload
            .history
            .get(&engine_profile)
            .expect("history")
            .get(url)
            .expect("visit")
            .visits,
        2
    );

    let next_url = "https://stream.example/other";
    mock.emit(EngineEvent::UrlChanged {
        tab: engine_tab,
        url: next_url.into(),
    });
    mock.emit(EngineEvent::TitleChanged {
        tab: engine_tab,
        title: "Other - Live".into(),
    });
    app.pump();
    let after_nav = app.store().snapshot();
    assert_eq!(
        after_nav
            .history
            .get(&engine_profile)
            .expect("history")
            .get(next_url)
            .expect("visit")
            .visits,
        1
    );
}

#[test]
fn deferred_title_from_an_older_tab_never_overwrites_a_newer_visit_to_the_same_url() {
    use ardia_engine::EngineEvent;

    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, mock) = plain_app();
    let tab_a = app.active_tab().expect("active tab");
    let engine_a = app.engine_tab(&tab_a).expect("bound tab a");
    let state = app.store().snapshot();
    let window = state.tab(tab_a.as_str()).expect("tab a").window_id.clone();
    let profile = state.tab(tab_a.as_str()).expect("tab a").profile_id.clone();
    let engine_profile = state.engine_profile(&profile);
    let tab_b = app
        .store()
        .dispatch(Action::NewTab {
            window,
            tab: ardia_state::actions::NewTab::default(),
        })
        .expect("new tab b")
        .tab
        .expect("tab b id");
    app.reconcile();
    let engine_b = app.engine_tab(&tab_b).expect("bound tab b");
    let url = "https://stream.example/room/42";

    mock.emit(EngineEvent::UrlChanged {
        tab: engine_a,
        url: url.into(),
    });
    mock.emit(EngineEvent::TitleChanged {
        tab: engine_a,
        title: "Initial A".into(),
    });
    app.pump();
    mock.emit(EngineEvent::TitleChanged {
        tab: engine_a,
        title: "Hydrated A".into(),
    });
    app.pump();
    mock.emit(EngineEvent::TitleChanged {
        tab: engine_a,
        title: "(5) Stale A".into(),
    });
    app.pump();
    assert!(
        app.bridge
            .lock()
            .recorded_visit_pages
            .get(&tab_a)
            .and_then(|r| r.deferred.as_ref())
            .is_some()
    );

    mock.emit(EngineEvent::UrlChanged {
        tab: engine_b,
        url: url.into(),
    });
    mock.emit(EngineEvent::TitleChanged {
        tab: engine_b,
        title: "Fresh Title B".into(),
    });
    app.pump();

    app.clear_recorded_visit(&tab_a);
    let after = app.store().snapshot();
    let entry = after
        .history
        .get(&engine_profile)
        .expect("history")
        .get(url)
        .expect("visit");
    assert_eq!(entry.visits, 2);
    assert_eq!(entry.title, "Fresh Title B");
}

#[test]
fn title_updates_from_an_older_tab_after_a_newer_visit_never_replace_saved_title() {
    use ardia_engine::EngineEvent;

    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, mock) = plain_app();
    let tab_a = app.active_tab().expect("active tab");
    let engine_a = app.engine_tab(&tab_a).expect("bound tab a");
    let state = app.store().snapshot();
    let window = state.tab(tab_a.as_str()).expect("tab a").window_id.clone();
    let profile = state.tab(tab_a.as_str()).expect("tab a").profile_id.clone();
    let engine_profile = state.engine_profile(&profile);
    let tab_b = app
        .store()
        .dispatch(Action::NewTab {
            window,
            tab: ardia_state::actions::NewTab::default(),
        })
        .expect("new tab b")
        .tab
        .expect("tab b id");
    app.reconcile();
    let engine_b = app.engine_tab(&tab_b).expect("bound tab b");
    let url = "https://stream.example/room/99";

    mock.emit(EngineEvent::UrlChanged {
        tab: engine_a,
        url: url.into(),
    });
    mock.emit(EngineEvent::TitleChanged {
        tab: engine_a,
        title: "Initial A".into(),
    });
    app.pump();
    mock.emit(EngineEvent::TitleChanged {
        tab: engine_a,
        title: "Hydrated A".into(),
    });
    app.pump();

    mock.emit(EngineEvent::UrlChanged {
        tab: engine_b,
        url: url.into(),
    });
    mock.emit(EngineEvent::TitleChanged {
        tab: engine_b,
        title: "Fresh Title B".into(),
    });
    app.pump();

    mock.emit(EngineEvent::TitleChanged {
        tab: engine_a,
        title: "(12) Late Deferred A".into(),
    });
    app.pump();
    assert!(
        app.bridge
            .lock()
            .recorded_visit_pages
            .get(&tab_a)
            .and_then(|r| r.deferred.as_ref())
            .is_none()
    );
    app.flush_deferred_visit(&tab_a, None);

    if let Some(recorded) = app.bridge.lock().recorded_visit_pages.get_mut(&tab_a) {
        recorded.last_meta_at = None;
    }
    mock.emit(EngineEvent::TitleChanged {
        tab: engine_a,
        title: "(13) Late Immediate A".into(),
    });
    app.pump();

    let after = app.store().snapshot();
    let entry = after
        .history
        .get(&engine_profile)
        .expect("history")
        .get(url)
        .expect("visit");
    assert_eq!(entry.visits, 2);
    assert_eq!(entry.title, "Fresh Title B");
}

#[test]
fn deferred_visit_timer_generation_ignores_stale_arms_and_flushes_on_quit() {
    use ardia_engine::EngineEvent;

    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, mock) = plain_app();
    let tab = app.active_tab().expect("active tab");
    let engine_tab = app.engine_tab(&tab).expect("bound tab");
    let state = app.store().snapshot();
    let profile = state.tab(tab.as_str()).expect("tab").profile_id.clone();
    let engine_profile = state.engine_profile(&profile);
    let url_a = "https://stream.example/a";
    let url_b = "https://stream.example/b";

    mock.emit(EngineEvent::UrlChanged {
        tab: engine_tab,
        url: url_a.into(),
    });
    mock.emit(EngineEvent::TitleChanged {
        tab: engine_tab,
        title: "A1".into(),
    });
    app.pump();
    mock.emit(EngineEvent::TitleChanged {
        tab: engine_tab,
        title: "A2".into(),
    });
    app.pump();
    mock.emit(EngineEvent::TitleChanged {
        tab: engine_tab,
        title: "A3".into(),
    });
    app.pump();
    let gen_a = app
        .bridge
        .lock()
        .recorded_visit_pages
        .get(&tab)
        .and_then(|r| r.timer_gen)
        .expect("page A armed a timer");

    mock.emit(EngineEvent::UrlChanged {
        tab: engine_tab,
        url: url_b.into(),
    });
    mock.emit(EngineEvent::TitleChanged {
        tab: engine_tab,
        title: "B1".into(),
    });
    app.pump();
    mock.emit(EngineEvent::TitleChanged {
        tab: engine_tab,
        title: "B2".into(),
    });
    app.pump();
    mock.emit(EngineEvent::TitleChanged {
        tab: engine_tab,
        title: "B3".into(),
    });
    app.pump();
    let gen_b = app
        .bridge
        .lock()
        .recorded_visit_pages
        .get(&tab)
        .and_then(|r| r.timer_gen)
        .expect("page B armed a timer");
    assert_ne!(gen_a, gen_b);

    app.flush_deferred_visit(&tab, Some(gen_a));
    {
        let bridge = app.bridge.lock();
        let recorded = bridge.recorded_visit_pages.get(&tab).expect("recorded B");
        assert_eq!(recorded.timer_gen, Some(gen_b));
        assert!(recorded.deferred.is_some());
    }
    assert_eq!(
        app.store()
            .snapshot()
            .history
            .get(&engine_profile)
            .expect("history")
            .get(url_b)
            .expect("visit B")
            .title,
        "B2"
    );

    app.hold_for_quit();
    assert_eq!(
        app.store()
            .snapshot()
            .history
            .get(&engine_profile)
            .expect("history")
            .get(url_b)
            .expect("visit B")
            .title,
        "B3"
    );
}

#[test]
fn a_tab_keeps_retitling_its_history_entry_after_a_merged_visit_lands_for_the_same_page() {
    use ardia_engine::EngineEvent;

    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, mock) = plain_app();
    let tab = app.active_tab().expect("active tab");
    let engine_tab = app.engine_tab(&tab).expect("bound tab");
    let state = app.store().snapshot();
    let profile = state.tab(tab.as_str()).expect("tab").profile_id.clone();
    let engine_profile = state.engine_profile(&profile);
    let url = "https://stream.example/live";
    let entry = |app: &AppCoordinator| {
        app.store()
            .snapshot()
            .history
            .get(&engine_profile)
            .and_then(|history| history.get(url).cloned())
            .expect("visit")
    };

    mock.emit(EngineEvent::UrlChanged {
        tab: engine_tab,
        url: url.into(),
    });
    mock.emit(EngineEvent::TitleChanged {
        tab: engine_tab,
        title: "Loading channel...".into(),
    });
    app.pump();
    app.store()
        .dispatch(Action::RecordVisit {
            profile,
            url: url.into(),
            title: String::new(),
            favicon: None,
        })
        .expect("merged visit");
    assert_eq!(entry(&app).visits, 2);

    mock.emit(EngineEvent::TitleChanged {
        tab: engine_tab,
        title: "Streamer - Live".into(),
    });
    app.pump();
    assert_eq!(
        entry(&app).title,
        "Streamer - Live",
        "a visit merged in from the engine or sync doesn't freeze the tab's title"
    );
    assert_eq!(entry(&app).visits, 2);
}

#[test]
fn an_older_tab_writes_titles_again_once_the_newer_tab_on_its_page_closes() {
    use ardia_engine::EngineEvent;

    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, mock) = plain_app();
    let tab_a = app.active_tab().expect("active tab");
    let engine_a = app.engine_tab(&tab_a).expect("bound tab a");
    let state = app.store().snapshot();
    let window = state.tab(tab_a.as_str()).expect("tab a").window_id.clone();
    let profile = state.tab(tab_a.as_str()).expect("tab a").profile_id.clone();
    let engine_profile = state.engine_profile(&profile);
    let tab_b = app
        .store()
        .dispatch(Action::NewTab {
            window,
            tab: ardia_state::actions::NewTab::default(),
        })
        .expect("new tab b")
        .tab
        .expect("tab b id");
    app.reconcile();
    let engine_b = app.engine_tab(&tab_b).expect("bound tab b");
    let url = "https://mail.example/inbox";
    let title_of = |app: &AppCoordinator| {
        app.store()
            .snapshot()
            .history
            .get(&engine_profile)
            .and_then(|history| history.get(url).map(|entry| entry.title.clone()))
            .expect("visit")
    };
    let title = |engine_tab, text: &str| {
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_tab,
            title: text.into(),
        });
        app.pump();
    };

    mock.emit(EngineEvent::UrlChanged {
        tab: engine_a,
        url: url.into(),
    });
    title(engine_a, "Inbox");
    mock.emit(EngineEvent::UrlChanged {
        tab: engine_b,
        url: url.into(),
    });
    title(engine_b, "Inbox (B)");
    title(engine_a, "(1) Inbox");
    assert_eq!(title_of(&app), "Inbox (B)");

    app.clear_recorded_visit(&tab_b);
    title(engine_a, "(2) Inbox");
    assert_eq!(
        title_of(&app),
        "(2) Inbox",
        "with the newer tab gone the older tab's titles reach History again"
    );
}

#[test]
fn closing_the_newest_of_three_tabs_only_releases_the_next_newest_tab() {
    use ardia_engine::EngineEvent;

    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, mock) = plain_app();
    let tab_a = app.active_tab().expect("active tab");
    let engine_a = app.engine_tab(&tab_a).expect("bound tab a");
    let state = app.store().snapshot();
    let window = state.tab(tab_a.as_str()).expect("tab a").window_id.clone();
    let profile = state.tab(tab_a.as_str()).expect("tab a").profile_id.clone();
    let engine_profile = state.engine_profile(&profile);
    let new_tab = |app: &AppCoordinator| {
        let tab = app
            .store()
            .dispatch(Action::NewTab {
                window: window.clone(),
                tab: ardia_state::actions::NewTab::default(),
            })
            .expect("new tab")
            .tab
            .expect("tab id");
        app.reconcile();
        let engine = app.engine_tab(&tab).expect("bound tab");
        (tab, engine)
    };
    let (tab_b, engine_b) = new_tab(&app);
    let (tab_c, engine_c) = new_tab(&app);
    let url = "https://mail.example/inbox/three";
    let title_of = |app: &AppCoordinator| {
        app.store()
            .snapshot()
            .history
            .get(&engine_profile)
            .and_then(|history| history.get(url).map(|entry| entry.title.clone()))
            .expect("visit")
    };
    let visit = |engine_tab, text: &str| {
        mock.emit(EngineEvent::UrlChanged {
            tab: engine_tab,
            url: url.into(),
        });
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_tab,
            title: text.into(),
        });
        app.pump();
    };
    let title = |engine_tab, text: &str| {
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_tab,
            title: text.into(),
        });
        app.pump();
    };

    visit(engine_a, "Title A");
    visit(engine_b, "Title B");
    visit(engine_c, "Title C");
    assert_eq!(title_of(&app), "Title C");

    app.clear_recorded_visit(&tab_c);
    title(engine_a, "Stale A");
    assert_eq!(
        title_of(&app),
        "Title C",
        "closing C keeps A superseded while B is still open"
    );
    title(engine_b, "Title B2");
    assert_eq!(
        title_of(&app),
        "Title B2",
        "closing C releases only the next newest tab B"
    );
    title(engine_a, "Still Stale A");
    assert_eq!(title_of(&app), "Title B2");

    app.clear_recorded_visit(&tab_b);
    title(engine_a, "Title A2");
    assert_eq!(
        title_of(&app),
        "Title A2",
        "closing B releases the remaining tab A"
    );
}

fn missing_page_icon(app: &AppCoordinator, profile: &ProfileId, page: &str) -> bool {
    matches!(
        app.bridge
            .lock()
            .page_icons
            .get(&crate::page_icons::page_icon_key(profile, page)),
        Some(None)
    )
}

fn remember_missing_page_icon(app: &AppCoordinator, profile: &ProfileId, page: &str) {
    app.bridge
        .lock()
        .page_icons
        .insert(crate::page_icons::page_icon_key(profile, page), None);
}

#[test]
fn a_load_that_stops_with_its_new_url_still_buffered_rechecks_that_page_icon() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, mock) = plain_app();
    let tab = app.active_tab().expect("active tab");
    let engine_tab = app.engine_tab(&tab).expect("bound tab");
    let profile = app
        .store()
        .snapshot()
        .tab(tab.as_str())
        .expect("tab")
        .profile_id
        .clone();
    let first = "https://first.example/";
    let next = "https://late-icon.example/next";
    mock.emit(EngineEvent::UrlChanged {
        tab: engine_tab,
        url: first.into(),
    });
    mock.emit(EngineEvent::LoadingChanged {
        tab: engine_tab,
        loading: false,
    });
    app.pump();
    remember_missing_page_icon(&app, &profile, next);

    mock.emit(EngineEvent::UrlChanged {
        tab: engine_tab,
        url: next.into(),
    });
    mock.emit(EngineEvent::LoadingChanged {
        tab: engine_tab,
        loading: false,
    });
    app.pump();

    assert_eq!(
        app.store().snapshot().tab(tab.as_str()).expect("tab").url,
        next
    );
    assert!(
        !missing_page_icon(&app, &profile, next),
        "the load stop asks again for the page it landed on, not the one the store held mid-batch"
    );
}

#[test]
fn a_repeated_favicon_report_redraws_the_row_whose_missing_page_icon_it_cleared() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, mock) = plain_app();
    let tab = app.active_tab().expect("active tab");
    let engine_tab = app.engine_tab(&tab).expect("bound tab");
    let (profile, window) = {
        let snapshot = app.store().snapshot();
        let listed = snapshot.tab(tab.as_str()).expect("tab");
        (listed.profile_id.clone(), listed.window_id.clone())
    };
    let page = "https://late-icon.example/";
    let icon = "https://late-icon.example/favicon.png";
    mock.emit(EngineEvent::UrlChanged {
        tab: engine_tab,
        url: page.into(),
    });
    app.pump();
    let entry = crate::favicons::prepare(&crate::favicons::tests::png(32, 32, |x, _| {
        if x < 16 {
            [240, 40, 40, 255]
        } else {
            [40, 80, 240, 255]
        }
    }))
    .expect("icon");
    app.bridge
        .lock()
        .icons
        .settle(icon, Some(entry), std::time::Instant::now());
    app.favicon_for_tab(tab.clone(), Some(icon.into()));
    app.pump();
    app.pump();
    remember_missing_page_icon(&app, &profile, page);
    assert!(
        !app.pump().refresh.contains(&window),
        "nothing else asks the window to redraw"
    );

    app.favicon_for_tab(tab, Some(icon.into()));

    assert!(!missing_page_icon(&app, &profile, page));
    assert!(
        app.pump().refresh.contains(&window),
        "the row redraws, so it asks for the page icon right away"
    );
}

#[test]
fn a_pinned_tab_keeps_its_home_over_a_blank_address_only_until_a_document_commits() {
    use ardia_engine::EngineEvent;
    use ardia_state::model::TabPin;

    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, mock) = plain_app();
    let tab = app.active_tab().expect("active tab");
    let page = app.engine_tab(&tab).expect("bound tab");
    let home = "https://chat.example/channels/@me";
    let report = |url: &str| {
        mock.emit(EngineEvent::UrlChanged {
            tab: page,
            url: url.into(),
        });
        app.pump();
        app.store()
            .snapshot()
            .tab(tab.as_str())
            .expect("tab")
            .url
            .clone()
    };
    assert_eq!(report(home), home);
    app.dispatch_action(Action::SetPin {
        tab: tab.clone(),
        pin: Some(TabPin::TILE),
    })
    .unwrap();
    app.pump();

    mock.set_awaiting_first_document(page, true);
    for blank in ["about:blank", ""] {
        assert_eq!(
            report(blank),
            home,
            "a pin still loading its first document keeps its home over {blank:?}"
        );
    }

    mock.set_awaiting_first_document(page, false);
    assert_eq!(
        report("https://trusted.example/"),
        "https://trusted.example/"
    );
    assert_eq!(
        report("about:blank"),
        "about:blank",
        "a committed about:blank replaces the trusted address it navigated away from"
    );
}
