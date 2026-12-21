use super::*;
use ardia_engine::mock::MockCall;
use ardia_engine::{MockBrowserEngine, TabCommand};
use ardia_state::actions::{Action, NewTab};
use ardia_state::model::TabPin;
use ardia_state::windows::WindowKind;

pub(crate) type Sent = (EngineWindowId, Vec<EngineTabId>, bool, ExtensionWindowState);

pub(crate) fn settle(app: &AppCoordinator) {
    for _ in 0..12 {
        if app.pump().rounds == 0 {
            break;
        }
    }
}

fn world(presents: bool) -> (Arc<AppCoordinator>, Arc<MockBrowserEngine>, WindowId) {
    world_on(presents, ardia_engine::EngineBackend::Mock)
}

pub(crate) fn world_on(
    presents: bool,
    backend: ardia_engine::EngineBackend,
) -> (Arc<AppCoordinator>, Arc<MockBrowserEngine>, WindowId) {
    let store = Arc::new(ardia_state::BrowserStore::in_memory(
        BrowserState::from_session(
            ardia_state::persistence::session::SessionData::fresh(Default::default()),
            1_795_000_000_000,
        ),
        ardia_state::ids::IdGen::with_launch("extension-windows"),
    ));
    let engine = Arc::new(MockBrowserEngine::started().reporting(backend));
    engine.set_presents_extension_windows(presents);
    let app = AppCoordinator::new(
        store,
        engine.clone(),
        crate::coordinator::CoordinatorConfig {
            scratch: true,
            ..Default::default()
        },
    );
    app.set_waker(|| {});
    app.start();
    settle(&app);
    let window = app.store().snapshot().window_order[0].clone();
    (app, engine, window)
}

pub(crate) fn act(app: &AppCoordinator, action: Action) {
    crate::close_warnings::without_warnings(|| app.dispatch_action(action))
        .expect("the action applies");
    settle(app);
}

pub(crate) fn new_tab(app: &AppCoordinator, window: &WindowId, url: &str) -> TabId {
    let tab = app
        .dispatch_action(Action::NewTab {
            window: window.clone(),
            tab: NewTab {
                url: Some(url.into()),
                ..Default::default()
            },
        })
        .unwrap()
        .tab
        .unwrap();
    settle(app);
    tab
}

pub(crate) fn new_window(app: &AppCoordinator, url: &str) -> WindowId {
    let window = app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: Some(url.into()),
            frame: None,
        })
        .unwrap()
        .window
        .unwrap();
    settle(app);
    window
}

pub(crate) fn engine_tab(app: &AppCoordinator, tab: &TabId) -> EngineTabId {
    app.bridge
        .lock()
        .tabs
        .by_left(tab)
        .copied()
        .expect("an engine tab")
}

pub(crate) fn sent_since(engine: &MockBrowserEngine, since: usize) -> Vec<Sent> {
    engine.calls()[since..]
        .iter()
        .filter_map(|call| match call {
            MockCall::Window(
                window,
                WindowCommand::ExtensionWindow {
                    tabs,
                    focused,
                    state,
                    ..
                },
            ) => Some((*window, tabs.clone(), *focused, *state)),
            _ => None,
        })
        .collect()
}

pub(crate) fn last_sent(engine: &MockBrowserEngine, window: EngineWindowId) -> Sent {
    sent_since(engine, 0)
        .into_iter()
        .rev()
        .find(|sent| sent.0 == window)
        .expect("the window was described")
}

pub(crate) fn extension_calls(engine: &MockBrowserEngine) -> usize {
    engine
        .calls()
        .iter()
        .filter(|call| {
            matches!(
                call,
                MockCall::Window(
                    _,
                    WindowCommand::ExtensionWindow { .. }
                        | WindowCommand::ExtensionWindowClosing
                        | WindowCommand::ExtensionRequestFailed { .. }
                )
            )
        })
        .count()
}

pub(crate) fn sidebar_engine_tabs(app: &AppCoordinator, window: &WindowId) -> Vec<EngineTabId> {
    let state = app.store().snapshot();
    let bridge = app.bridge.lock();
    let listed = state.window(window.as_str()).unwrap();
    let (pinned, rest): (Vec<&TabId>, Vec<&TabId>) = listed
        .tab_ids
        .iter()
        .partition(|id| state.in_pinned_container(id.as_str()));
    pinned
        .into_iter()
        .chain(rest)
        .filter_map(|id| bridge.tabs.by_left(id).copied())
        .collect()
}

#[test]
fn a_completion_the_host_has_given_up_on_is_dropped() {
    let now = std::time::Instant::now();
    let pending = |age: std::time::Duration| PendingDone {
        request: "u1".into(),
        awaits: None,
        from: None,
        awaits_focus: true,
        noted: now - age,
    };
    assert!(!pending(std::time::Duration::from_secs(1)).expired(now));
    assert!(pending(PENDING_LIFETIME).expired(now));
    assert!(pending(std::time::Duration::from_secs(6)).expired(now));
}

#[test]
fn a_pinned_group_keeps_its_place_among_pinned_tabs() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, window) = world(true);
    let engine_window = app.engine_window(&window).unwrap();
    let grouped = new_tab(&app, &window, "https://grouped.test/");
    let pinned = new_tab(&app, &window, "https://pinned.test/");
    let loose = new_tab(&app, &window, "https://loose.test/");
    act(
        &app,
        Action::GroupTabs {
            tabs: vec![grouped.clone()],
            name: "Kept".into(),
            pinned: true,
        },
    );
    act(
        &app,
        Action::PinTabs {
            tabs: vec![pinned.clone()],
            pin: Some(ardia_state::model::TabPin::Row),
        },
    );
    act(
        &app,
        Action::MoveTab {
            tab: grouped.clone(),
            window: window.clone(),
            index: 0,
        },
    );
    settle(&app);
    let state = app.store().snapshot();
    let listed = state.window(window.as_str()).unwrap();
    let at = |tab: &TabId| listed.tab_ids.iter().position(|id| id == tab).unwrap();
    let sent = engine
        .calls()
        .iter()
        .rev()
        .find_map(|call| match call {
            MockCall::Window(w, WindowCommand::ExtensionWindow { tabs, .. })
                if *w == engine_window =>
            {
                Some(tabs.clone())
            }
            _ => None,
        })
        .expect("a snapshot");
    let sent_at = |tab: &TabId| {
        sent.iter()
            .position(|id| *id == engine_tab(&app, tab))
            .unwrap()
    };
    assert!(sent_at(&grouped) < sent_at(&loose));
    assert!(sent_at(&pinned) < sent_at(&loose));
    assert!(
        at(&grouped) < at(&pinned),
        "the pinned group came first in the sidebar"
    );
    assert!(
        sent_at(&grouped) < sent_at(&pinned),
        "pinned tabs and pinned groups keep the sidebar's order"
    );
}

#[test]
fn each_window_is_described_in_sidebar_order_with_pinned_tabs_first() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, window) = world(true);
    let engine_window = app.engine_window(&window).unwrap();
    let a = new_tab(&app, &window, "https://a.test/");
    let b = new_tab(&app, &window, "https://b.test/");
    let c = new_tab(&app, &window, "https://c.test/");
    act(
        &app,
        Action::PinTabs {
            tabs: vec![c.clone()],
            pin: Some(TabPin::Row),
        },
    );
    let (_, tabs, focused, state) = last_sent(&engine, engine_window);
    assert_eq!(tabs, sidebar_engine_tabs(&app, &window));
    assert_eq!(tabs.first(), Some(&engine_tab(&app, &c)));
    let ab: Vec<EngineTabId> = tabs
        .iter()
        .copied()
        .filter(|tab| [engine_tab(&app, &a), engine_tab(&app, &b)].contains(tab))
        .collect();
    assert_eq!(ab, vec![engine_tab(&app, &a), engine_tab(&app, &b)]);
    assert!(!focused, "the app isn't focused in a test");
    assert_eq!(state, ExtensionWindowState::Normal);
    let b_engine = engine_tab(&app, &b);
    app.unbind_tab(&b);
    app.sync_extension_windows_now();
    let (_, without_b, _, _) = last_sent(&engine, engine_window);
    assert!(
        !without_b.contains(&b_engine),
        "a tab with no engine tab is left out"
    );
    assert_eq!(without_b.len(), tabs.len() - 1);
}

fn last_pinned(engine: &MockBrowserEngine, window: EngineWindowId) -> usize {
    engine
        .calls()
        .iter()
        .rev()
        .find_map(|call| match call {
            MockCall::Window(sent_to, WindowCommand::ExtensionWindow { pinned, .. })
                if *sent_to == window =>
            {
                Some(*pinned)
            }
            _ => None,
        })
        .expect("the window was described")
}

#[test]
fn each_description_counts_the_pinned_tabs_it_leads_with() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, window) = world(true);
    let engine_window = app.engine_window(&window).unwrap();
    let a = new_tab(&app, &window, "https://a.test/");
    new_tab(&app, &window, "https://b.test/");
    assert_eq!(last_pinned(&engine, engine_window), 0);
    act(
        &app,
        Action::PinTabs {
            tabs: vec![a.clone()],
            pin: Some(TabPin::Row),
        },
    );
    assert_eq!(last_pinned(&engine, engine_window), 1);
    app.unbind_tab(&a);
    app.sync_extension_windows_now();
    assert_eq!(
        last_pinned(&engine, engine_window),
        0,
        "a pinned tab with no engine tab isn't counted"
    );
}

pub(crate) fn last_active(
    engine: &MockBrowserEngine,
    window: EngineWindowId,
) -> Option<EngineTabId> {
    engine
        .calls()
        .iter()
        .rev()
        .find_map(|call| match call {
            MockCall::Window(sent_to, WindowCommand::ExtensionWindow { active, .. })
                if *sent_to == window =>
            {
                Some(*active)
            }
            _ => None,
        })
        .expect("the window was described")
}

fn new_blank_tab(app: &AppCoordinator, window: &WindowId) -> TabId {
    let tab = app
        .dispatch_action(Action::NewTab {
            window: window.clone(),
            tab: NewTab::default(),
        })
        .unwrap()
        .tab
        .unwrap();
    settle(app);
    tab
}

#[test]
fn selecting_a_native_new_tab_sends_it_as_active() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, window) = world(true);
    let engine_window = app.engine_window(&window).unwrap();
    let page = new_tab(&app, &window, "https://a.test/");
    act(&app, Action::ActivateTab { tab: page.clone() });
    assert_eq!(
        last_active(&engine, engine_window),
        Some(engine_tab(&app, &page))
    );
    let blank = new_blank_tab(&app, &window);
    act(&app, Action::ActivateTab { tab: blank.clone() });
    let state = app.store().snapshot();
    assert!(
        ardia_state::tabs::is_new_tab_url(&state.tab(blank.as_str()).unwrap().url),
        "the tab is a New Tab"
    );
    assert_eq!(
        state.window(window.as_str()).unwrap().active_tab(),
        Some(&blank)
    );
    assert_eq!(
        last_active(&engine, engine_window),
        Some(engine_tab(&app, &blank))
    );
}

#[test]
fn switching_away_sends_the_newly_selected_tab() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, window) = world(true);
    let engine_window = app.engine_window(&window).unwrap();
    let blank = new_blank_tab(&app, &window);
    let page = new_tab(&app, &window, "https://a.test/");
    act(&app, Action::ActivateTab { tab: blank.clone() });
    assert_eq!(
        last_active(&engine, engine_window),
        Some(engine_tab(&app, &blank))
    );
    let since = engine.calls().len();
    act(&app, Action::ActivateTab { tab: page.clone() });
    let sent = sent_since(&engine, since);
    assert_eq!(sent.len(), 1, "only the selection changed: {sent:?}");
    assert_eq!(sent[0].1, sidebar_engine_tabs(&app, &window));
    assert_eq!(
        last_active(&engine, engine_window),
        Some(engine_tab(&app, &page))
    );
}

#[test]
fn a_selected_tab_with_no_engine_tab_sends_null() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, window) = world(true);
    let engine_window = app.engine_window(&window).unwrap();
    let page = new_tab(&app, &window, "https://a.test/");
    act(&app, Action::ActivateTab { tab: page.clone() });
    assert_eq!(
        last_active(&engine, engine_window),
        Some(engine_tab(&app, &page))
    );
    app.unbind_tab(&page);
    app.sync_extension_windows_now();
    assert_eq!(last_active(&engine, engine_window), None);
}

#[test]
fn nothing_is_sent_again_while_nothing_changed() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, window) = world(true);
    new_tab(&app, &window, "https://a.test/");
    new_window(&app, "https://b.test/");
    let since = engine.calls().len();
    app.reconcile();
    settle(&app);
    app.sync_extension_windows_now();
    app.follow_platform_focus(None);
    assert_eq!(sent_since(&engine, since), Vec::new());
}

#[test]
fn a_reorder_or_a_move_describes_only_the_windows_it_touched() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, first) = world(true);
    let a = new_tab(&app, &first, "https://a.test/");
    new_tab(&app, &first, "https://b.test/");
    let second = new_window(&app, "https://c.test/");
    let third = new_window(&app, "https://d.test/");
    let (first_ew, second_ew) = (
        app.engine_window(&first).unwrap(),
        app.engine_window(&second).unwrap(),
    );
    assert!(app.engine_window(&third).is_some());
    let leading = app
        .store()
        .snapshot()
        .window(first.as_str())
        .unwrap()
        .tab_ids[0]
        .clone();
    let since = engine.calls().len();
    act(
        &app,
        Action::MoveTabs {
            tabs: vec![a.clone()],
            window: first.clone(),
            before: Some(leading),
        },
    );
    let reordered = sent_since(&engine, since);
    assert_eq!(reordered.len(), 1, "{reordered:?}");
    assert_eq!(reordered[0].0, first_ew);
    assert_eq!(reordered[0].1, sidebar_engine_tabs(&app, &first));
    assert_eq!(reordered[0].1.first(), Some(&engine_tab(&app, &a)));

    let since = engine.calls().len();
    act(
        &app,
        Action::MoveTab {
            tab: a.clone(),
            window: second.clone(),
            index: 0,
        },
    );
    let moved = sent_since(&engine, since);
    let mut windows: Vec<EngineWindowId> = moved.iter().map(|sent| sent.0).collect();
    windows.sort();
    let mut expected = vec![first_ew, second_ew];
    expected.sort();
    assert_eq!(windows, expected, "{moved:?}");
    assert_eq!(
        last_sent(&engine, first_ew).1,
        sidebar_engine_tabs(&app, &first)
    );
    assert_eq!(
        last_sent(&engine, second_ew).1,
        sidebar_engine_tabs(&app, &second)
    );
    assert!(
        !last_sent(&engine, first_ew)
            .1
            .contains(&engine_tab(&app, &a))
    );
}

#[test]
fn one_window_is_focused_while_the_app_is_and_none_once_it_isnt() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, first) = world(true);
    let second = new_window(&app, "https://b.test/");
    let (first_ew, second_ew) = (
        app.engine_window(&first).unwrap(),
        app.engine_window(&second).unwrap(),
    );
    let focus_since = |since: usize| -> Vec<(EngineWindowId, bool)> {
        sent_since(&engine, since)
            .into_iter()
            .map(|sent| (sent.0, sent.2))
            .collect()
    };
    let since = engine.calls().len();
    app.follow_platform_focus(Some(&first));
    settle(&app);
    assert_eq!(focus_since(since), vec![(first_ew, true)]);
    let since = engine.calls().len();
    app.follow_platform_focus(Some(&second));
    settle(&app);
    assert_eq!(
        focus_since(since),
        vec![(second_ew, true), (first_ew, false)],
        "the new window takes focus before the old one lets go"
    );
    let since = engine.calls().len();
    app.follow_platform_focus(Some(&first));
    settle(&app);
    assert_eq!(
        focus_since(since),
        vec![(first_ew, true), (second_ew, false)]
    );
    app.follow_platform_focus(Some(&second));
    settle(&app);
    let since = engine.calls().len();
    app.follow_platform_focus(None);
    settle(&app);
    assert_eq!(focus_since(since), vec![(second_ew, false)]);
    let since = engine.calls().len();
    app.follow_key_utility(Some(ardia_ui::UtilityWindowKind::Settings));
    settle(&app);
    assert_eq!(
        focus_since(since),
        vec![(second_ew, true)],
        "with Settings in front the last browser window stays the focused one"
    );
    let since = engine.calls().len();
    app.follow_key_utility(None);
    assert_eq!(focus_since(since), vec![(second_ew, false)]);
}

#[test]
fn a_state_change_describes_only_that_window() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, first) = world(true);
    let second = new_window(&app, "https://b.test/");
    let (first_ew, second_ew) = (
        app.engine_window(&first).unwrap(),
        app.engine_window(&second).unwrap(),
    );
    let state_since = |since: usize| -> Vec<(EngineWindowId, ExtensionWindowState)> {
        sent_since(&engine, since)
            .into_iter()
            .map(|sent| (sent.0, sent.3))
            .collect()
    };
    let since = engine.calls().len();
    app.follow_window_looks(HashMap::from([(first, ExtensionWindowState::Maximized)]));
    assert_eq!(
        state_since(since),
        vec![(first_ew, ExtensionWindowState::Maximized)]
    );
    let since = engine.calls().len();
    act(
        &app,
        Action::SetFullScreen {
            window: second,
            on: true,
            display: None,
        },
    );
    assert_eq!(
        state_since(since),
        vec![(second_ew, ExtensionWindowState::Fullscreen)]
    );
}

fn closing_comes_before_its_tabs(
    engine: &MockBrowserEngine,
    since: usize,
    window: EngineWindowId,
    tabs: &[EngineTabId],
) {
    let calls = engine.calls()[since..].to_vec();
    let announced = calls
        .iter()
        .position(|call| *call == MockCall::Window(window, WindowCommand::ExtensionWindowClosing))
        .unwrap_or_else(|| panic!("no extensionWindowClosing: {calls:?}"));
    let first_close = calls
        .iter()
        .position(|call| match call {
            MockCall::Window(closed, WindowCommand::Close) => *closed == window,
            MockCall::Tab(tab, TabCommand::Close | TabCommand::CloseNow) => tabs.contains(tab),
            _ => false,
        })
        .unwrap_or_else(|| panic!("the window's tabs never closed: {calls:?}"));
    assert!(announced < first_close, "{calls:?}");
    assert_eq!(
        calls
            .iter()
            .filter(|call| **call == MockCall::Window(window, WindowCommand::ExtensionWindowClosing))
            .count(),
        1
    );
    assert!(
        !calls[announced..].iter().any(|call| matches!(
            call,
            MockCall::Window(described, WindowCommand::ExtensionWindow { .. }) if *described == window
        )),
        "a closing window isn't described again: {calls:?}"
    );
}

#[test]
fn closing_a_window_is_announced_before_any_of_its_tabs_close() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, _) = world(true);
    let second = new_window(&app, "https://b.test/");
    let extra = new_tab(&app, &second, "https://c.test/");
    let second_ew = app.engine_window(&second).unwrap();
    let tabs = sidebar_engine_tabs(&app, &second);
    assert!(tabs.contains(&engine_tab(&app, &extra)));
    let since = engine.calls().len();
    act(
        &app,
        Action::CloseWindow {
            window: second.clone(),
        },
    );
    assert!(app.store().snapshot().window(second.as_str()).is_none());
    closing_comes_before_its_tabs(&engine, since, second_ew, &tabs);

    let third = new_window(&app, "https://d.test/");
    let third_ew = app.engine_window(&third).unwrap();
    let tabs = sidebar_engine_tabs(&app, &third);
    let listed = app
        .store()
        .snapshot()
        .window(third.as_str())
        .unwrap()
        .tab_ids
        .clone();
    let since = engine.calls().len();
    act(
        &app,
        Action::CloseTabs {
            tabs: listed,
            last_closes_window: true,
        },
    );
    assert!(app.store().snapshot().window(third.as_str()).is_none());
    closing_comes_before_its_tabs(&engine, since, third_ew, &tabs);
}

#[test]
fn nothing_is_sent_to_a_host_without_extension_windows() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, first) = world(false);
    new_tab(&app, &first, "https://a.test/");
    let second = new_window(&app, "https://b.test/");
    app.follow_platform_focus(Some(&second));
    app.follow_window_looks(HashMap::from([(first, ExtensionWindowState::Maximized)]));
    act(&app, Action::CloseWindow { window: second });
    settle(&app);
    assert_eq!(extension_calls(&engine), 0);
}
