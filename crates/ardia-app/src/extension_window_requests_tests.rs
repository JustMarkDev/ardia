use std::collections::HashMap;
use std::sync::Arc;

use super::*;
use crate::extension_windows::tests::{
    act, engine_tab, extension_calls, new_tab, new_window, settle, sidebar_engine_tabs, world_on,
};
use ardia_engine::mock::MockCall;
use ardia_engine::{EngineBackend, EngineEvent, MockBrowserEngine, TabOffer, WindowCommand};
use ardia_state::model::TabPin;

fn world(presents: bool) -> (Arc<AppCoordinator>, Arc<MockBrowserEngine>, WindowId) {
    world_on(presents, EngineBackend::Mock)
}

fn ask(app: &AppCoordinator, engine: &MockBrowserEngine, request: ExtensionWindowRequest) {
    engine.emit(EngineEvent::ExtensionWindowRequest(request));
    settle(app);
}

fn snapshots_since(engine: &MockBrowserEngine, since: usize) -> Vec<(EngineWindowId, Vec<String>)> {
    engine.calls()[since..]
        .iter()
        .filter_map(|call| match call {
            MockCall::Window(window, WindowCommand::ExtensionWindow { done, .. }) => {
                Some((*window, done.clone()))
            }
            _ => None,
        })
        .collect()
}

fn done_in(engine: &MockBrowserEngine, since: usize, request: &str) -> Vec<EngineWindowId> {
    snapshots_since(engine, since)
        .into_iter()
        .filter(|(_, done)| done.iter().any(|id| id == request))
        .map(|(window, _)| window)
        .collect()
}

fn failures_since(engine: &MockBrowserEngine, since: usize) -> Vec<(String, String)> {
    engine.calls()[since..]
        .iter()
        .filter_map(|call| match call {
            MockCall::Window(_, WindowCommand::ExtensionRequestFailed { request, error }) => {
                Some((request.clone(), error.clone()))
            }
            _ => None,
        })
        .collect()
}

fn tab_ids(app: &AppCoordinator, window: &WindowId) -> Vec<TabId> {
    app.store()
        .snapshot()
        .window(window.as_str())
        .map(|listed| listed.tab_ids.clone())
        .unwrap_or_default()
}

fn windows(app: &AppCoordinator) -> Vec<WindowId> {
    app.store().snapshot().window_order.to_vec()
}

fn move_tabs(
    request: &str,
    tabs: Vec<EngineTabId>,
    window: EngineWindowId,
    before: Option<EngineTabId>,
) -> ExtensionWindowRequest {
    ExtensionWindowRequest::MoveTabs {
        request: request.into(),
        tabs,
        window,
        before,
    }
}

fn create(
    request: &str,
    tabs: Vec<EngineTabId>,
    urls: &[&str],
    popup: bool,
) -> ExtensionWindowRequest {
    ExtensionWindowRequest::CreateWindow {
        request: request.into(),
        tabs,
        urls: urls.iter().map(|url| (*url).to_owned()).collect(),
        focused: true,
        state: ExtensionWindowState::Normal,
        popup,
        profile: None,
        incognito: false,
    }
}

#[test]
fn a_move_reorders_or_crosses_windows_and_its_target_snapshot_carries_it_last() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, first) = world(true);
    let a = new_tab(&app, &first, "https://a.test/");
    let b = new_tab(&app, &first, "https://b.test/");
    let c = new_tab(&app, &first, "https://c.test/");
    let second = new_window(&app, "https://d.test/");
    let (first_ew, second_ew) = (
        app.engine_window(&first).unwrap(),
        app.engine_window(&second).unwrap(),
    );

    let since = engine.calls().len();
    ask(
        &app,
        &engine,
        move_tabs(
            "m1",
            vec![engine_tab(&app, &c)],
            first_ew,
            Some(engine_tab(&app, &a)),
        ),
    );
    let order = tab_ids(&app, &first);
    let at = |tab: &TabId| order.iter().position(|id| id == tab).unwrap();
    assert_eq!(at(&c) + 1, at(&a), "{order:?}");
    assert_eq!(done_in(&engine, since, "m1"), vec![first_ew]);

    let b_engine = engine_tab(&app, &b);
    for (request, from, to, to_window) in [
        ("m2", first_ew, second_ew, &second),
        ("m3", second_ew, first_ew, &first),
    ] {
        let since = engine.calls().len();
        ask(&app, &engine, move_tabs(request, vec![b_engine], to, None));
        assert_eq!(tab_ids(&app, to_window).last(), Some(&b));
        let snapshots = snapshots_since(&engine, since);
        let source = snapshots.iter().position(|(window, _)| *window == from);
        let target = snapshots
            .iter()
            .position(|(window, done)| *window == to && done == &vec![request.to_owned()]);
        assert!(
            matches!((source, target), (Some(source), Some(target)) if source < target),
            "the source window's snapshot goes first: {snapshots:?}"
        );
        assert_eq!(
            snapshots
                .iter()
                .filter(|(_, done)| !done.is_empty())
                .count(),
            1
        );
    }
    assert!(failures_since(&engine, 0).is_empty());
}

#[test]
fn a_move_carries_a_whole_group_and_keeps_the_order_across_source_windows() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, first) = world(true);
    let a = new_tab(&app, &first, "https://a.test/");
    let b = new_tab(&app, &first, "https://b.test/");
    act(
        &app,
        Action::CreateGroup {
            tabs: vec![a.clone(), b.clone()],
            name: "Pair".into(),
        },
    );
    let second = new_window(&app, "https://d.test/");
    let d = tab_ids(&app, &second)[0].clone();
    let third = new_window(&app, "https://x.test/");
    let x = new_tab(&app, &third, "https://y.test/");
    let second_ew = app.engine_window(&second).unwrap();

    ask(
        &app,
        &engine,
        move_tabs(
            "g1",
            vec![engine_tab(&app, &a), engine_tab(&app, &b)],
            second_ew,
            None,
        ),
    );
    let state = app.store().snapshot();
    let group = state.group_of(a.as_str()).expect("a stays in its group");
    assert_eq!(group.tab_ids, vec![a.clone(), b.clone()]);
    assert_eq!(
        tab_ids(&app, &second),
        vec![d.clone(), a.clone(), b.clone()]
    );

    ask(
        &app,
        &engine,
        move_tabs(
            "g2",
            vec![
                engine_tab(&app, &x),
                engine_tab(&app, &d),
                engine_tab(&app, &a),
            ],
            second_ew,
            Some(engine_tab(&app, &b)),
        ),
    );
    let order = tab_ids(&app, &second);
    let at = |tab: &TabId| order.iter().position(|id| id == tab).unwrap();
    assert!(
        at(&x) < at(&d) && at(&d) < at(&a) && at(&a) < at(&b),
        "{order:?}"
    );
    assert!(failures_since(&engine, 0).is_empty());
}

#[test]
fn a_move_keeps_pinned_and_unpinned_tabs_apart() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, first) = world(true);
    let pinned = new_tab(&app, &first, "https://pinned.test/");
    act(
        &app,
        Action::PinTabs {
            tabs: vec![pinned.clone()],
            pin: Some(TabPin::Row),
        },
    );
    let loose = new_tab(&app, &first, "https://loose.test/");
    let first_ew = app.engine_window(&first).unwrap();
    let since = engine.calls().len();
    ask(
        &app,
        &engine,
        move_tabs(
            "m1",
            vec![engine_tab(&app, &loose)],
            first_ew,
            Some(engine_tab(&app, &pinned)),
        ),
    );
    let state = app.store().snapshot();
    assert!(!state.tab(loose.as_str()).unwrap().is_pinned());
    let order = sidebar_engine_tabs(&app, &first);
    let at = |tab: &TabId| {
        order
            .iter()
            .position(|id| *id == engine_tab(&app, tab))
            .unwrap()
    };
    assert!(
        at(&pinned) < at(&loose),
        "an unpinned tab stays below the pinned ones"
    );
    assert_eq!(done_in(&engine, since, "m1"), vec![first_ew]);
}

#[test]
fn a_request_that_changes_nothing_is_still_marked_done() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, first) = world(true);
    let a = new_tab(&app, &first, "https://a.test/");
    let b = new_tab(&app, &first, "https://b.test/");
    let first_ew = app.engine_window(&first).unwrap();
    let before = tab_ids(&app, &first);
    let since = engine.calls().len();
    ask(
        &app,
        &engine,
        move_tabs(
            "m1",
            vec![engine_tab(&app, &a)],
            first_ew,
            Some(engine_tab(&app, &b)),
        ),
    );
    assert_eq!(tab_ids(&app, &first), before);
    assert_eq!(done_in(&engine, since, "m1"), vec![first_ew]);

    let since = engine.calls().len();
    ask(
        &app,
        &engine,
        ExtensionWindowRequest::UpdateWindow {
            request: "u1".into(),
            window: first_ew,
            focused: None,
            state: Some(ExtensionWindowState::Normal),
        },
    );
    assert_eq!(done_in(&engine, since, "u1"), vec![first_ew]);
    assert_eq!(snapshots_since(&engine, since).len(), 1);
}

#[test]
fn a_new_window_takes_its_tabs_or_urls_and_its_first_snapshot_carries_the_request() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, first) = world(true);
    let a = new_tab(&app, &first, "https://a.test/");
    let known = windows(&app);
    let since = engine.calls().len();
    ask(
        &app,
        &engine,
        create("c1", vec![engine_tab(&app, &a)], &[], false),
    );
    let made: Vec<WindowId> = windows(&app)
        .into_iter()
        .filter(|w| !known.contains(w))
        .collect();
    assert_eq!(made.len(), 1);
    let made = made[0].clone();
    assert_eq!(tab_ids(&app, &made), vec![a.clone()]);
    let state = app.store().snapshot();
    assert_eq!(
        state.active_tab(made.as_str()).map(|tab| tab.id.clone()),
        Some(a)
    );
    let made_ew = app.engine_window(&made).unwrap();
    assert!(
        done_in(&engine, since, "c1").is_empty(),
        "a focused create waits for focus"
    );
    app.follow_platform_focus(Some(&made));
    assert_eq!(done_in(&engine, since, "c1"), vec![made_ew]);

    let known = windows(&app);
    let since = engine.calls().len();
    ask(
        &app,
        &engine,
        create(
            "c2",
            Vec::new(),
            &["https://x.test/", "https://y.test/"],
            false,
        ),
    );
    let made = windows(&app)
        .into_iter()
        .find(|w| !known.contains(w))
        .unwrap();
    let state = app.store().snapshot();
    let urls: Vec<String> = tab_ids(&app, &made)
        .iter()
        .map(|tab| state.tab(tab.as_str()).unwrap().url.clone())
        .collect();
    assert_eq!(urls.len(), 2, "{urls:?}");
    assert!(urls[0].starts_with("https://x.test"), "{urls:?}");
    assert!(urls[1].starts_with("https://y.test"), "{urls:?}");
    app.follow_platform_focus(Some(&made));
    assert_eq!(
        done_in(&engine, since, "c2"),
        vec![app.engine_window(&made).unwrap()]
    );

    let known = windows(&app);
    ask(&app, &engine, create("c3", Vec::new(), &[], false));
    let made = windows(&app)
        .into_iter()
        .find(|w| !known.contains(w))
        .unwrap();
    assert_eq!(
        tab_ids(&app, &made).len(),
        1,
        "neither tabs nor urls: one New Tab"
    );

    let known = windows(&app);
    ask(
        &app,
        &engine,
        create("c4", Vec::new(), &["https://popup.test/"], true),
    );
    let made = windows(&app)
        .into_iter()
        .find(|w| !known.contains(w))
        .unwrap();
    assert_eq!(
        app.store().snapshot().window(made.as_str()).unwrap().kind,
        WindowKind::LittleArdia
    );

    let one = new_tab(&app, &first, "https://one.test/");
    let other = new_window(&app, "https://other.test/");
    let two = new_tab(&app, &other, "https://two.test/");
    let known = windows(&app);
    let since = engine.calls().len();
    ask(
        &app,
        &engine,
        create(
            "c5",
            vec![engine_tab(&app, &one), engine_tab(&app, &two)],
            &[],
            false,
        ),
    );
    let made = windows(&app)
        .into_iter()
        .find(|w| !known.contains(w))
        .unwrap();
    assert_eq!(
        tab_ids(&app, &made),
        vec![one, two],
        "tabs from two windows"
    );
    app.follow_platform_focus(Some(&made));
    assert_eq!(
        done_in(&engine, since, "c5"),
        vec![app.engine_window(&made).unwrap()]
    );
    assert!(failures_since(&engine, 0).is_empty());
}

#[test]
fn an_update_is_done_once_the_window_shows_the_state_it_asked_for() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, first) = world(true);
    let first_ew = app.engine_window(&first).unwrap();
    let since = engine.calls().len();
    ask(
        &app,
        &engine,
        ExtensionWindowRequest::UpdateWindow {
            request: "u1".into(),
            window: first_ew,
            focused: Some(true),
            state: Some(ExtensionWindowState::Maximized),
        },
    );
    assert!(
        done_in(&engine, since, "u1").is_empty(),
        "not maximized yet"
    );
    assert_eq!(
        app.take_wanted_looks([first.clone()].iter()),
        vec![(first.clone(), ExtensionWindowState::Maximized)]
    );
    assert!(app.take_effects().iter().any(
        |effect| matches!(effect, crate::coordinator::ShellEffect::FocusWindow { window } if *window == first)
    ));
    app.follow_window_looks(HashMap::from([(
        first.clone(),
        ExtensionWindowState::Maximized,
    )]));
    assert!(
        done_in(&engine, since, "u1").is_empty(),
        "maximized but not focused yet"
    );
    app.follow_platform_focus(Some(&first));
    let done = snapshots_since(&engine, since)
        .into_iter()
        .filter(|(_, done)| done.contains(&"u1".to_owned()))
        .collect::<Vec<_>>();
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].0, first_ew);
}

#[test]
fn an_update_answers_with_the_state_the_window_settles_in() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, first) = world(true);
    let first_ew = app.engine_window(&first).unwrap();
    app.follow_window_looks(HashMap::from([(
        first.clone(),
        ExtensionWindowState::Fullscreen,
    )]));
    let since = engine.calls().len();
    ask(
        &app,
        &engine,
        ExtensionWindowRequest::UpdateWindow {
            request: "u1".into(),
            window: first_ew,
            focused: None,
            state: Some(ExtensionWindowState::Normal),
        },
    );
    assert!(done_in(&engine, since, "u1").is_empty());
    app.follow_window_looks(HashMap::from([(first, ExtensionWindowState::Maximized)]));
    assert_eq!(done_in(&engine, since, "u1"), vec![first_ew]);
    assert!(failures_since(&engine, since).is_empty());
}

#[test]
fn a_new_window_asked_unfocused_leaves_focus_where_it_was() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, first) = world(true);
    act(
        &app,
        Action::FocusWindow {
            window: first.clone(),
        },
    );
    app.follow_platform_focus(Some(&first));
    app.take_effects();
    let before = windows(&app);
    let since = engine.calls().len();
    ask(
        &app,
        &engine,
        ExtensionWindowRequest::CreateWindow {
            request: "c1".into(),
            tabs: Vec::new(),
            urls: vec!["https://quiet.test/".into()],
            focused: false,
            state: ExtensionWindowState::Normal,
            popup: false,
            profile: None,
            incognito: false,
        },
    );
    assert_eq!(windows(&app).len(), before.len() + 1);
    assert_eq!(app.store().snapshot().focus_order.first(), Some(&first));
    assert!(app.take_effects().iter().any(
        |effect| matches!(effect, crate::coordinator::ShellEffect::FocusWindow { window } if *window == first)
    ));
    assert!(failures_since(&engine, since).is_empty());
    app.follow_platform_focus(None);
    ask(
        &app,
        &engine,
        ExtensionWindowRequest::CreateWindow {
            request: "c2".into(),
            tabs: Vec::new(),
            urls: vec!["https://elsewhere.test/".into()],
            focused: false,
            state: ExtensionWindowState::Normal,
            popup: false,
            profile: None,
            incognito: false,
        },
    );
    assert!(
        !app.take_effects()
            .iter()
            .any(|effect| matches!(effect, crate::coordinator::ShellEffect::FocusWindow { .. })),
        "another app keeps focus"
    );
}

#[test]
fn an_unfocused_create_that_empties_the_focused_window_still_answers() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, _) = world(true);
    let lone = new_window(&app, "https://lone.test/");
    let tab = tab_ids(&app, &lone)[0].clone();
    app.follow_platform_focus(Some(&lone));
    let known = windows(&app);
    let since = engine.calls().len();
    ask(
        &app,
        &engine,
        ExtensionWindowRequest::CreateWindow {
            request: "c1".into(),
            tabs: vec![engine_tab(&app, &tab)],
            urls: Vec::new(),
            focused: false,
            state: ExtensionWindowState::Normal,
            popup: false,
            profile: None,
            incognito: false,
        },
    );
    assert!(failures_since(&engine, since).is_empty());
    let made = windows(&app)
        .into_iter()
        .find(|window| !known.contains(window))
        .expect("a new window");
    assert_eq!(tab_ids(&app, &made), vec![tab]);
    assert!(app.store().snapshot().window(lone.as_str()).is_none());
    assert_eq!(
        done_in(&engine, since, "c1"),
        vec![app.engine_window(&made).unwrap()]
    );
}

#[test]
fn a_new_window_asked_maximized_answers_once_it_is() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, _) = world(true);
    let before = windows(&app);
    let since = engine.calls().len();
    ask(
        &app,
        &engine,
        ExtensionWindowRequest::CreateWindow {
            request: "c1".into(),
            tabs: Vec::new(),
            urls: vec!["https://wide.test/".into()],
            focused: true,
            state: ExtensionWindowState::Maximized,
            popup: false,
            profile: None,
            incognito: false,
        },
    );
    let opened = windows(&app)
        .into_iter()
        .find(|window| !before.contains(window))
        .expect("a new window");
    assert!(
        done_in(&engine, since, "c1").is_empty(),
        "not maximized yet"
    );
    assert_eq!(
        app.take_wanted_looks([opened.clone()].iter()),
        vec![(opened.clone(), ExtensionWindowState::Maximized)]
    );
    app.follow_window_looks(HashMap::from([(
        opened.clone(),
        ExtensionWindowState::Maximized,
    )]));
    app.follow_platform_focus(Some(&opened));
    assert_eq!(
        done_in(&engine, since, "c1"),
        vec![app.engine_window(&opened).unwrap()]
    );
}

#[test]
fn an_update_another_update_replaces_before_it_applies_still_answers() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, first) = world(true);
    let first_ew = app.engine_window(&first).unwrap();
    app.follow_window_looks(HashMap::from([(
        first.clone(),
        ExtensionWindowState::Normal,
    )]));
    let since = engine.calls().len();
    for (request, look) in [
        ("u1", ExtensionWindowState::Maximized),
        ("u2", ExtensionWindowState::Normal),
    ] {
        ask(
            &app,
            &engine,
            ExtensionWindowRequest::UpdateWindow {
                request: request.into(),
                window: first_ew,
                focused: None,
                state: Some(look),
            },
        );
    }
    assert_eq!(
        app.take_wanted_looks([first.clone()].iter()),
        vec![(first.clone(), ExtensionWindowState::Normal)]
    );
    app.follow_window_looks(HashMap::from([(first, ExtensionWindowState::Normal)]));
    assert_eq!(done_in(&engine, since, "u1"), vec![first_ew]);
    assert_eq!(done_in(&engine, since, "u2"), vec![first_ew]);
    assert!(failures_since(&engine, since).is_empty());
}

#[test]
fn a_remove_closes_the_window_as_the_user_would() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, _) = world(true);
    let second = new_window(&app, "https://b.test/");
    new_tab(&app, &second, "https://c.test/");
    let second_ew = app.engine_window(&second).unwrap();
    let since = engine.calls().len();
    ask(
        &app,
        &engine,
        ExtensionWindowRequest::RemoveWindow {
            request: "r1".into(),
            window: second_ew,
            profile: None,
        },
    );
    assert!(app.store().snapshot().window(second.as_str()).is_none());
    assert!(engine.calls()[since..].contains(&MockCall::Window(
        second_ew,
        WindowCommand::ExtensionWindowClosing
    )));
    assert!(failures_since(&engine, since).is_empty());
    assert!(done_in(&engine, since, "r1").is_empty());
}

#[test]
fn a_remove_for_one_profile_leaves_a_window_that_holds_another() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, _) = world(true);
    let second = new_window(&app, "https://b.test/");
    let second_ew = app.engine_window(&second).unwrap();
    let holder = app
        .store()
        .snapshot()
        .window(second.as_str())
        .unwrap()
        .tab_ids[0]
        .clone();
    let own = app
        .engine_profile_of(&holder)
        .expect("the window's profile");
    let other = EngineProfileId::from_raw(own.get() + 1_000).unwrap();
    let since = engine.calls().len();
    ask(
        &app,
        &engine,
        ExtensionWindowRequest::RemoveWindow {
            request: "r1".into(),
            window: second_ew,
            profile: Some(other),
        },
    );
    assert!(app.store().snapshot().window(second.as_str()).is_some());
    assert_eq!(
        failures_since(&engine, since),
        vec![(
            "r1".to_owned(),
            "that window also holds another profile's tabs".to_owned()
        )]
    );
    ask(
        &app,
        &engine,
        ExtensionWindowRequest::RemoveWindow {
            request: "r2".into(),
            window: second_ew,
            profile: Some(own),
        },
    );
    assert!(app.store().snapshot().window(second.as_str()).is_none());
}

#[test]
fn an_incognito_create_naming_its_own_profile_opens_an_incognito_window() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, first) = world(true);
    let holder = tab_ids(&app, &first)[0].clone();
    let own = app
        .engine_profile_of(&holder)
        .expect("the window's profile");
    let before = windows(&app);
    let since = engine.calls().len();
    ask(
        &app,
        &engine,
        ExtensionWindowRequest::CreateWindow {
            request: "c1".into(),
            tabs: Vec::new(),
            urls: Vec::new(),
            focused: true,
            state: ExtensionWindowState::Normal,
            popup: false,
            profile: Some(own),
            incognito: true,
        },
    );
    let state = app.store().snapshot();
    let opened: Vec<_> = windows(&app)
        .into_iter()
        .filter(|window| !before.contains(window))
        .collect();
    assert_eq!(opened.len(), 1, "{opened:?}");
    assert_eq!(
        state.window(opened[0].as_str()).map(|listed| listed.kind),
        Some(WindowKind::Incognito)
    );
    assert!(failures_since(&engine, since).is_empty());
}

#[test]
fn a_remove_naming_another_alias_of_the_same_private_profile_closes_the_window() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, first) = world(true);
    let private = app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::Incognito,
            profile: None,
            url: Some("https://private.test/".into()),
            frame: None,
        })
        .unwrap()
        .window
        .unwrap();
    settle(&app);
    let private_ew = app.engine_window(&private).unwrap();
    let held = app
        .engine_profile_of(&tab_ids(&app, &private)[0])
        .expect("the private window's profile");
    let owner = app.profile_owner(held).expect("a known owner").owner;
    assert!(owner.is_private());
    let alias = EngineProfileId::from_raw(held.get() + 1_000).unwrap();
    let regular_alias = EngineProfileId::from_raw(held.get() + 2_000).unwrap();
    {
        let mut bridge = app.bridge.lock();
        bridge.profiles.note_owner(alias, owner.clone());
        bridge.profiles.note_owner(
            regular_alias,
            crate::maps::ProfileOwner::Regular(owner.original().clone()),
        );
    }
    let since = engine.calls().len();
    ask(
        &app,
        &engine,
        ExtensionWindowRequest::RemoveWindow {
            request: "r1".into(),
            window: private_ew,
            profile: Some(regular_alias),
        },
    );
    assert!(app.store().snapshot().window(private.as_str()).is_some());
    assert_eq!(
        failures_since(&engine, since),
        vec![(
            "r1".to_owned(),
            "that window also holds another profile's tabs".to_owned()
        )]
    );
    ask(
        &app,
        &engine,
        ExtensionWindowRequest::RemoveWindow {
            request: "r2".into(),
            window: private_ew,
            profile: Some(alias),
        },
    );
    assert!(app.store().snapshot().window(private.as_str()).is_none());
    assert!(app.store().snapshot().window(first.as_str()).is_some());
}

#[test]
fn a_new_window_never_opens_for_a_tab_that_cant_leave_its_own() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, first) = world(true);
    let pinned = new_tab(&app, &first, "https://pinned.test/");
    act(
        &app,
        Action::PinTabs {
            tabs: vec![pinned.clone()],
            pin: Some(TabPin::Row),
        },
    );
    let private = app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::Incognito,
            profile: None,
            url: Some("https://private.test/".into()),
            frame: None,
        })
        .unwrap()
        .window
        .unwrap();
    settle(&app);
    let private_tab = tab_ids(&app, &private)[0].clone();
    let before = windows(&app);
    let since = engine.calls().len();
    ask(
        &app,
        &engine,
        create("c1", vec![engine_tab(&app, &private_tab)], &[], false),
    );
    ask(
        &app,
        &engine,
        create("c2", vec![engine_tab(&app, &pinned)], &[], false),
    );
    assert_eq!(windows(&app), before, "no window opened");
    assert_eq!(
        failures_since(&engine, since),
        vec![
            (
                "c1".to_owned(),
                "a private tab stays in its own window".to_owned()
            ),
            (
                "c2".to_owned(),
                "a tab shown in every window can't move to a new one".to_owned()
            ),
        ]
    );
    assert!(tab_ids(&app, &private).contains(&private_tab));
    assert!(tab_ids(&app, &first).contains(&pinned));
}

#[test]
fn requests_ardia_cant_apply_are_answered_with_a_failure() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, first) = world(true);
    let a = new_tab(&app, &first, "https://a.test/");
    let second = new_window(&app, "https://b.test/");
    let first_ew = app.engine_window(&first).unwrap();
    let second_ew = app.engine_window(&second).unwrap();
    let little = app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::LittleArdia,
            profile: None,
            url: Some("https://little.test/".into()),
            frame: None,
        })
        .unwrap()
        .window
        .unwrap();
    settle(&app);
    let little_ew = app.engine_window(&little).unwrap();
    let before = tab_ids(&app, &first);
    let since = engine.calls().len();
    let unknown = EngineTabId::from_raw(987_654).unwrap();
    ask(
        &app,
        &engine,
        move_tabs("f1", vec![unknown], second_ew, None),
    );
    ask(
        &app,
        &engine,
        move_tabs("f2", vec![engine_tab(&app, &a)], little_ew, None),
    );
    ask(
        &app,
        &engine,
        ExtensionWindowRequest::Unresolvable {
            request: "f3".into(),
            error: "no such window".into(),
        },
    );
    app.bridge
        .lock()
        .closing_windows
        .insert(second_ew, crate::counted::token());
    ask(
        &app,
        &engine,
        move_tabs("f4", vec![engine_tab(&app, &a)], second_ew, None),
    );
    ask(
        &app,
        &engine,
        ExtensionWindowRequest::UpdateWindow {
            request: "f5".into(),
            window: second_ew,
            focused: Some(true),
            state: None,
        },
    );
    assert_eq!(
        failures_since(&engine, since),
        vec![
            ("f1".to_owned(), "no such tab".to_owned()),
            (
                "f2".to_owned(),
                "a Little Ardia window holds only its own tab".to_owned()
            ),
            ("f3".to_owned(), "no such window".to_owned()),
            ("f4".to_owned(), "that window is closing".to_owned()),
            ("f5".to_owned(), "that window is closing".to_owned()),
        ]
    );
    assert_eq!(tab_ids(&app, &first), before, "nothing moved");
    for request in ["f1", "f2", "f3", "f4", "f5"] {
        assert!(done_in(&engine, since, request).is_empty());
    }
    assert!(engine.calls()[since..].iter().all(|call| !matches!(
        call,
        MockCall::Window(window, WindowCommand::ExtensionRequestFailed { .. }) if *window == second_ew
    )), "a failure never goes to the closing window");
    let _ = first_ew;
}

#[test]
fn no_request_is_applied_without_extension_windows() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, first) = world(false);
    let a = new_tab(&app, &first, "https://a.test/");
    let second = new_window(&app, "https://b.test/");
    let second_ew = app.engine_window(&second).unwrap();
    let known = windows(&app);
    ask(
        &app,
        &engine,
        move_tabs("m1", vec![engine_tab(&app, &a)], second_ew, None),
    );
    ask(&app, &engine, create("c1", Vec::new(), &[], false));
    ask(
        &app,
        &engine,
        ExtensionWindowRequest::RemoveWindow {
            request: "r1".into(),
            window: second_ew,
            profile: None,
        },
    );
    assert!(tab_ids(&app, &first).contains(&a));
    assert_eq!(windows(&app), known);
    assert_eq!(extension_calls(&engine), 0);
}

#[test]
fn an_extensions_new_tab_lands_where_it_asked() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, engine, first) = world_on(true, EngineBackend::Linux);
    let second = new_window(&app, "https://b.test/");
    let anchor = new_tab(&app, &second, "https://anchor.test/");
    new_tab(&app, &second, "https://after.test/");
    let second_ew = app.engine_window(&second).unwrap();
    let profile = app
        .store()
        .snapshot()
        .window(first.as_str())
        .unwrap()
        .profile_id
        .clone();
    let engine_profile = app.engine_profile(&profile).unwrap();
    for (id, url) in [
        ("ardiacore:70", "https://extension.test/page"),
        ("ardiacore:71", "chrome://newtab/"),
    ] {
        let before = tab_ids(&app, &second);
        engine.offer_tab(
            TabOffer {
                id: id.into(),
                url: url.into(),
                foreground: false,
                profile_id: Some(engine_profile),
                window: app.engine_window(&first),
                target_window: Some(second_ew),
                before: Some(engine_tab(&app, &anchor)),
                ..TabOffer::default()
            },
            engine_profile,
        );
        settle(&app);
        let after = tab_ids(&app, &second);
        assert_eq!(after.len(), before.len() + 1, "{url}: {after:?}");
        let adopted = after
            .iter()
            .find(|tab| !before.contains(tab))
            .unwrap()
            .clone();
        let at = |tab: &TabId| after.iter().position(|id| id == tab).unwrap();
        assert_eq!(at(&adopted) + 1, at(&anchor), "{url}: {after:?}");
        assert!(app.bridge.lock().extension_windows.placements.is_empty());
    }
}
