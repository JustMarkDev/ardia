use super::*;
use crate::tab_lifecycle::tests::World;
use ardia_engine::MockBrowserEngine;
use ardia_engine::mock::MockCall;
use ardia_theme::RgbaColor;

fn zoom_calls(engine: &MockBrowserEngine, engine_tab: EngineTabId) -> Vec<f64> {
    engine
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            MockCall::Tab(tab, TabCommand::SetZoom { factor }) if tab == engine_tab => Some(factor),
            _ => None,
        })
        .collect()
}

fn tab_zoom(world: &World, tab: &TabId) -> f64 {
    world.app.store().snapshot().tabs[tab].zoom
}

fn applied_zoom(world: &World, tab: &TabId) -> Option<f64> {
    world
        .app
        .bridge
        .lock()
        .runtime(tab)
        .engine
        .applied
        .map(|applied| applied.zoom)
}

fn engine_zoom(world: &World, page: EngineTabId) -> f64 {
    world.engine.tab_info(page).expect("the page").zoom_factor
}

fn resync_after_dropped_events(world: &World) {
    world.engine.emit(EngineEvent::EventsDropped {
        count: 8,
        resync: true,
    });
    world.pump();
}

fn hidden_page() -> (World, TabId, EngineTabId) {
    let world = World::new(1);
    let tab = world.hidden[0].clone();
    let page = world.engine_tab(&tab);
    assert_eq!(tab_zoom(&world, &tab), 1.0);
    assert_eq!(applied_zoom(&world, &tab), Some(1.0));
    (world, tab, page)
}

#[test]
fn a_resync_after_dropped_engine_events_adopts_a_zoom_whose_report_was_lost() {
    for zoom in [
        1.5,
        0.75,
        ardia_state::zoom::MIN_PAGE_ZOOM,
        ardia_state::zoom::MAX_PAGE_ZOOM,
    ] {
        let (world, tab, page) = hidden_page();
        world
            .engine
            .lose_page_zoom_report(page, zoom)
            .expect("the page zooms");
        resync_after_dropped_events(&world);
        assert_eq!(tab_zoom(&world, &tab), zoom);
        assert_eq!(applied_zoom(&world, &tab), Some(zoom));
        assert!(zoom_calls(&world.engine, page).is_empty(), "{zoom}");
        assert_eq!(engine_zoom(&world, page), zoom);
    }
}

#[test]
fn a_resync_sends_ardias_zoom_back_over_an_engine_zoom_outside_its_range() {
    for zoom in [0.1, 0.0, 7.0] {
        let (world, tab, page) = hidden_page();
        world
            .engine
            .lose_page_zoom_report(page, zoom)
            .expect("the page zooms");
        resync_after_dropped_events(&world);
        assert_eq!(tab_zoom(&world, &tab), 1.0, "{zoom}");
        assert_eq!(zoom_calls(&world.engine, page), [1.0], "{zoom}");
        assert_eq!(engine_zoom(&world, page), 1.0);
        assert_eq!(applied_zoom(&world, &tab), Some(1.0));
    }
}

#[test]
fn a_resync_keeps_a_zoom_ardia_has_not_sent_yet() {
    let (world, tab, page) = hidden_page();
    world.app.dispatch_quietly(Action::SetZoom {
        tab: tab.clone(),
        zoom: 1.5,
    });
    world.app.resync();
    assert_eq!(tab_zoom(&world, &tab), 1.5);
    world.pump();
    assert_eq!(zoom_calls(&world.engine, page), [1.5]);
    assert_eq!(engine_zoom(&world, page), 1.5);
    resync_after_dropped_events(&world);
    assert_eq!(tab_zoom(&world, &tab), 1.5);
    assert_eq!(zoom_calls(&world.engine, page), [1.5]);
}

#[test]
fn a_resync_leaves_a_sleeping_tabs_zoom_alone() {
    let (world, tab, page) = hidden_page();
    world.app.dispatch_quietly(Action::SetZoom {
        tab: tab.clone(),
        zoom: 1.5,
    });
    world.pump();
    assert_eq!(
        world
            .engine
            .tab_action(page, ardia_engine::TabAction::Discard),
        Ok(true)
    );
    world.pump();
    assert_eq!(world.app.engine_tab(&tab), Some(page));
    assert!(world.engine.tab_info(page).expect("the page").discarded);
    world
        .engine
        .lose_page_zoom_report(page, 1.0)
        .expect("the sleeping page reports no zoom");
    resync_after_dropped_events(&world);
    assert_eq!(tab_zoom(&world, &tab), 1.5);
}

#[test]
fn a_resync_after_dropped_engine_events_refreshes_a_theme_color_whose_report_was_lost() {
    let (world, tab, page) = hidden_page();
    world
        .engine
        .set_page_look(page, None, Some("#12abef"))
        .expect("the page tints");
    resync_after_dropped_events(&world);
    let theme = world.app.store().snapshot().tabs[&tab].live.theme_color;
    let expected = (!AppCoordinator::USES_PAGE_SCRIPT_TINT)
        .then(|| RgbaColor::parse("#12abef"))
        .flatten();
    assert_eq!(theme, expected);
}

const ICON: &str = "https://a.example/new.svg";

#[test]
fn a_resync_after_dropped_engine_events_refreshes_the_icon_devtools_and_full_screen() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (world, tab, page) = hidden_page();
    let listed = |world: &World| world.app.store().snapshot().tabs[&tab].clone();
    world
        .engine
        .set_page_look(page, Some(ICON), None)
        .expect("the page gets an icon");
    world
        .engine
        .set_page_chrome(page, true, Some(true))
        .expect("the page opens DevTools and goes full screen");
    resync_after_dropped_events(&world);
    assert_eq!(listed(&world).favicon.as_deref(), Some(ICON));
    assert!(listed(&world).live.fullscreen);
    assert!(world.app.devtools_open(&tab));

    world
        .engine
        .set_page_chrome(page, false, Some(false))
        .expect("the page closes DevTools and leaves full screen");
    resync_after_dropped_events(&world);
    assert!(!listed(&world).live.fullscreen);
    assert!(!world.app.devtools_open(&tab));
    assert_eq!(listed(&world).favicon.as_deref(), Some(ICON));
}

#[test]
fn a_resync_keeps_what_an_engine_does_not_report() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (world, tab, page) = hidden_page();
    let listed = |world: &World| world.app.store().snapshot().tabs[&tab].clone();
    world.engine.emit(EngineEvent::FaviconChanged {
        tab: page,
        url: Some(ICON.into()),
    });
    world.pump();
    world.app.dispatch_quietly(Action::UpdatePage {
        tab: tab.clone(),
        update: PageUpdate {
            fullscreen: Some(true),
            ..PageUpdate::default()
        },
    });
    world
        .engine
        .set_page_look(page, None, None)
        .expect("the engine knows no icon");
    world
        .engine
        .set_page_chrome(page, false, None)
        .expect("the engine reports no full screen");
    resync_after_dropped_events(&world);
    assert_eq!(listed(&world).favicon.as_deref(), Some(ICON));
    assert!(listed(&world).live.fullscreen);
}

#[test]
fn a_resync_before_a_new_site_commits_does_not_bring_the_old_icon_back() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (world, tab, page) = hidden_page();
    world
        .engine
        .set_committed_page(page, "https://a.example/")
        .expect("the old page");
    world
        .engine
        .set_page_look(page, Some(ICON), None)
        .expect("the old page's icon");
    world
        .engine
        .set_page(page, "https://a.example/", false)
        .expect("the old page shows");
    resync_after_dropped_events(&world);
    let icon = |world: &World| world.app.store().snapshot().tabs[&tab].favicon.clone();
    assert_eq!(icon(&world).as_deref(), Some(ICON));
    world
        .engine
        .set_page(page, "https://b.example/", true)
        .expect("a new site starts loading");
    resync_after_dropped_events(&world);
    assert_eq!(icon(&world), None);
}
