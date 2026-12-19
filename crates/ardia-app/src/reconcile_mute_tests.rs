use super::*;
use crate::tab_lifecycle::tests::World;
use ardia_engine::MockBrowserEngine;
use ardia_engine::mock::MockCall;
use ardia_state::BrowserStore;
use ardia_state::actions::{NewTab, PageUpdate};
use ardia_state::ids::IdGen;
use ardia_state::persistence::session::{LoadOptions, session_from_doc};

fn muted_calls(engine: &MockBrowserEngine, engine_tab: EngineTabId) -> Vec<bool> {
    engine
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            MockCall::Tab(tab, TabCommand::SetMuted { muted }) if tab == engine_tab => Some(muted),
            _ => None,
        })
        .collect()
}

fn act(app: &AppCoordinator, action: Action) {
    app.dispatch_action(action).expect("the action applies");
}

fn settle(app: &AppCoordinator) {
    for _ in 0..12 {
        if app.pump().rounds == 0 {
            break;
        }
    }
}

fn rebind_to_a_new_page(world: &World, tab: &TabId) -> EngineTabId {
    let state = world.app.store().snapshot();
    let listed = state.tab(tab.as_str()).expect("the tab");
    let window = listed.window_id.clone();
    let profile = world
        .app
        .engine_profile(&listed.profile_id)
        .expect("a profile");
    let engine_window = world.app.engine_window(&window).expect("an engine window");
    let fresh = world
        .engine
        .open_tab(
            engine_window,
            OpenTab {
                url: listed.url.clone(),
                profile,
                foreground: false,
                container: None,
            },
        )
        .expect("a new page");
    world.app.bind_tab_in(tab, fresh, &window, Some(profile));
    world.pump();
    fresh
}

fn navigate(app: &AppCoordinator, tab: &TabId, url: &str) {
    act(
        app,
        Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                url: Some(url.to_owned()),
                ..PageUpdate::default()
            },
        },
    );
    settle(app);
}

#[test]
fn a_muted_tab_moved_onto_a_new_engine_page_mutes_that_page() {
    let world = World::new(1);
    let tab = world.hidden[0].clone();
    act(
        &world.app,
        Action::SetMuted {
            tab: tab.clone(),
            muted: true,
        },
    );
    world.pump();
    assert_eq!(muted_calls(&world.engine, world.engine_tab(&tab)), [true]);
    let fresh = rebind_to_a_new_page(&world, &tab);
    assert_eq!(muted_calls(&world.engine, fresh), [true]);
}

#[test]
fn a_tab_on_a_muted_site_moved_onto_a_new_engine_page_mutes_that_page() {
    let world = World::new(1);
    let tab = world.hidden[0].clone();
    act(
        &world.app,
        Action::SetSiteMuted {
            tab: tab.clone(),
            muted: true,
        },
    );
    world.pump();
    assert!(!world.app.store().snapshot().tabs[&tab].muted);
    assert_eq!(muted_calls(&world.engine, world.engine_tab(&tab)), [true]);
    let fresh = rebind_to_a_new_page(&world, &tab);
    assert_eq!(muted_calls(&world.engine, fresh), [true]);
}

#[test]
fn site_mute_follows_a_tab_in_and_out_of_the_site_and_leaves_its_own_mute_alone() {
    let world = World::new(1);
    let tab = world.hidden[0].clone();
    let page = world.engine_tab(&tab);
    act(
        &world.app,
        Action::SetSiteMuted {
            tab: world.front.clone(),
            muted: true,
        },
    );
    world.pump();
    assert!(muted_calls(&world.engine, page).is_empty());
    navigate(&world.app, &tab, "https://www.front.example/watch");
    assert_eq!(muted_calls(&world.engine, page), [true]);
    navigate(&world.app, &tab, "https://elsewhere.example/");
    assert_eq!(muted_calls(&world.engine, page), [true, false]);
    act(
        &world.app,
        Action::SetMuted {
            tab: tab.clone(),
            muted: true,
        },
    );
    world.pump();
    navigate(&world.app, &tab, "https://front.example/");
    navigate(&world.app, &tab, "https://elsewhere.example/again");
    assert_eq!(muted_calls(&world.engine, page), [true, false, true]);
    assert!(world.app.store().snapshot().tabs[&tab].muted);
}

fn restart(app: &AppCoordinator) -> (Arc<MockBrowserEngine>, Arc<AppCoordinator>) {
    let doc = app
        .store()
        .snapshot()
        .to_session_value()
        .as_object()
        .expect("a session object")
        .clone();
    let (session, _) = session_from_doc(doc, LoadOptions::default());
    let store = Arc::new(BrowserStore::in_memory(
        BrowserState::from_session(session, ardia_state::store::now_ms()),
        IdGen::with_launch("relaunch"),
    ));
    let engine = Arc::new(MockBrowserEngine::started());
    let shared: Arc<dyn BrowserEngine> = engine.clone();
    let next = AppCoordinator::new(store, shared, crate::CoordinatorConfig::default());
    next.start();
    settle(&next);
    (engine, next)
}

fn live_page(app: &AppCoordinator, tab: &TabId) -> EngineTabId {
    act(app, Action::ActivateTab { tab: tab.clone() });
    settle(app);
    app.engine_tab(tab).expect("the tab has its page")
}

#[test]
fn tab_and_site_mutes_survive_a_restart_and_reach_the_new_pages() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let world = World::new(1);
    let muted_tab = world.front.clone();
    let site_tab = world.hidden[0].clone();
    act(
        &world.app,
        Action::SetMuted {
            tab: muted_tab.clone(),
            muted: true,
        },
    );
    act(
        &world.app,
        Action::SetSiteMuted {
            tab: site_tab.clone(),
            muted: true,
        },
    );
    world.pump();

    let (engine, app) = restart(&world.app);
    let state = app.store().snapshot();
    assert!(state.tabs[&muted_tab].muted);
    assert!(!state.tabs[&site_tab].muted);
    assert_eq!(state.settings.muted_sites, ["hidden-0.example".to_owned()]);

    let page = live_page(&app, &muted_tab);
    assert_eq!(muted_calls(&engine, page), [true]);
    let page = live_page(&app, &site_tab);
    assert_eq!(muted_calls(&engine, page), [true]);

    let window = state.tabs[&site_tab].window_id.clone();
    let opened = app
        .dispatch_action(Action::NewTab {
            window,
            tab: NewTab {
                url: Some("https://hidden-0.example/next".into()),
                ..NewTab::default()
            },
        })
        .expect("a new tab")
        .tab
        .expect("the new tab");
    settle(&app);
    let page = app.engine_tab(&opened).expect("the new tab has its page");
    assert_eq!(muted_calls(&engine, page), [true]);
}

fn engine_muted(engine: &MockBrowserEngine, page: EngineTabId) -> bool {
    engine.tab_info(page).expect("the page").muted
}

fn muted_world() -> (World, TabId, EngineTabId) {
    let world = World::new(1);
    let tab = world.hidden[0].clone();
    let page = world.engine_tab(&tab);
    act(
        &world.app,
        Action::SetMuted {
            tab: tab.clone(),
            muted: true,
        },
    );
    world.pump();
    assert_eq!(muted_calls(&world.engine, page), [true]);
    assert!(engine_muted(&world.engine, page));
    (world, tab, page)
}

#[test]
fn a_muted_tab_whose_page_unmutes_itself_while_asleep_is_muted_again() {
    let (world, tab, page) = muted_world();
    act(
        &world.app,
        Action::SleepTabs {
            tabs: vec![tab.clone()],
        },
    );
    world.pump();
    assert_eq!(world.app.engine_tab(&tab), Some(page));
    assert_eq!(world.app.engine_media_tab(page), None);
    world
        .engine
        .simulate_page_mute(page, false)
        .expect("the page drops its mute");
    world.pump();
    assert_eq!(muted_calls(&world.engine, page), [true, true]);
    assert!(engine_muted(&world.engine, page));
    assert!(world.app.store().snapshot().tabs[&tab].muted);
}

#[test]
fn muting_an_already_muted_tab_again_mutes_a_page_that_lost_its_mute_unreported() {
    let (world, tab, page) = muted_world();
    world
        .engine
        .lose_page_mute_report(page, false)
        .expect("the page drops its mute");
    let applied = world
        .app
        .control_apply(&json!({ "ops": [{ "op": "tab.mute", "tabs": [tab.as_str()] }] }))
        .expect("the mute applies");
    assert_eq!(applied["ok"], json!(true), "{applied}");
    world.pump();
    assert_eq!(muted_calls(&world.engine, page), [true, true]);
    assert!(engine_muted(&world.engine, page));
    act(&world.app, Action::SetMuted { tab, muted: true });
    world.pump();
    assert_eq!(muted_calls(&world.engine, page), [true, true, true]);
}

#[test]
fn a_resync_after_dropped_engine_events_mutes_a_page_that_lost_its_mute_unreported() {
    let (world, _tab, page) = muted_world();
    world
        .engine
        .lose_page_mute_report(page, false)
        .expect("the page drops its mute");
    world.engine.emit(EngineEvent::EventsDropped {
        count: 8,
        resync: true,
    });
    world.pump();
    assert_eq!(muted_calls(&world.engine, page), [true, true]);
    assert!(engine_muted(&world.engine, page));
}
