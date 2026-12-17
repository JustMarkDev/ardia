use ardia_state::model::TabPin;
use ardia_state::{Action, TabId};
use gpui::{Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px};

use super::support::{Browser, release};

fn tile_selector(tab: &TabId) -> &'static str {
    Box::leak(format!("tile:{}", tab.as_str()).into_boxed_str())
}

struct Scene {
    browser: Browser,
    top_app: TabId,
    page: TabId,
}

fn scene(cx: &mut TestAppContext) -> Scene {
    let browser = Browser::open(cx);
    let top_app = browser.new_tab(cx, "https://mail.test/inbox");
    browser.set_pin(cx, &top_app, Some(TabPin::TILE));
    let page = browser.new_tab(cx, "https://reading.test/");
    browser.activate_tab(cx, &page);
    browser.redraw(cx);
    browser.settle_rows(cx);
    Scene {
        browser,
        top_app,
        page,
    }
}

fn drag_tile_to_page_edge(scene: &Scene, cx: &mut TestAppContext) {
    let tile = scene.browser.drawn(cx, tile_selector(&scene.top_app));
    let page = scene.browser.drawn(cx, "page");
    let edge: Point<Pixels> = point(page.origin.x + page.size.width - px(24.), page.center().y);
    let mut visual = scene.browser.visual(cx);
    visual.simulate_mouse_down(tile.center(), MouseButton::Left, Modifiers::none());
    let steps = 24;
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let at = point(
            tile.center().x + (edge.x - tile.center().x) * t,
            tile.center().y + (edge.y - tile.center().y) * t,
        );
        visual.simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
    }
    release(&mut visual, edge);
    scene.browser.redraw(cx);
}

fn assert_copy_split_beside_page(scene: &Scene, url: &str, tabs_before: usize) {
    let state = scene.browser.state();
    let top_app = state
        .tab(scene.top_app.as_str())
        .expect("the Top App is still open");
    assert!(
        top_app.pin.as_ref().is_some_and(TabPin::is_tile),
        "the Top App stays in the Top Apps grid: {:?}",
        top_app.pin
    );
    assert!(
        state.split_of(scene.top_app.as_str()).is_none(),
        "the Top App itself is not pulled into the split"
    );
    let split = state
        .split_of(scene.page.as_str())
        .cloned()
        .expect("the drop makes a split with the page");
    let panes = split.tab_ids();
    assert_eq!(panes.len(), 2, "{panes:?}");
    assert_eq!(panes[0], scene.page, "the copy docks on the right");
    let copy = state.tab(panes[1].as_str()).expect("the copy is listed");
    assert_ne!(copy.id, scene.top_app);
    assert_eq!(copy.url, url);
    assert_eq!(copy.pin, None, "the copy is a normal tab");
    assert_eq!(copy.profile_id, top_app.profile_id);
    assert_eq!(copy.window_id, top_app.window_id);
    assert_eq!(
        scene.browser.tab_count(),
        tabs_before + 1,
        "only the copy is added"
    );
    assert_eq!(scene.browser.active(), copy.id, "the copy takes focus");
}

#[gpui::test]
fn a_loaded_top_app_dragged_into_split_view_splits_a_copy_and_stays_pinned(
    cx: &mut TestAppContext,
) {
    let scene = scene(cx);
    let url = scene
        .browser
        .state()
        .tab(scene.top_app.as_str())
        .map(|t| t.url.clone())
        .expect("the Top App");
    assert!(
        scene
            .browser
            .state()
            .tab(scene.top_app.as_str())
            .is_some_and(|t| t.page.has_page()),
        "the Top App is loaded"
    );
    let before = scene.browser.tab_count();
    drag_tile_to_page_edge(&scene, cx);
    assert_copy_split_beside_page(&scene, &url, before);
}

#[gpui::test]
fn an_unloaded_top_app_dragged_into_split_view_splits_a_copy_at_its_pinned_url(
    cx: &mut TestAppContext,
) {
    let scene = scene(cx);
    scene.browser.act(
        cx,
        Action::UnloadTopApp {
            tab: scene.top_app.clone(),
        },
    );
    scene.browser.redraw(cx);
    let top_app = scene
        .browser
        .state()
        .tab(scene.top_app.as_str())
        .cloned()
        .expect("the Top App");
    assert!(!top_app.page.has_page(), "the Top App is unloaded");
    let url = top_app.pinned_url.clone().unwrap_or(top_app.url.clone());
    let before = scene.browser.tab_count();
    drag_tile_to_page_edge(&scene, cx);
    assert_copy_split_beside_page(&scene, &url, before);
    assert!(
        !scene
            .browser
            .state()
            .tab(scene.top_app.as_str())
            .is_some_and(|t| t.page.has_page()),
        "the unloaded Top App stays unloaded"
    );
}

fn row_of(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) -> gpui::Bounds<Pixels> {
    browser.drawn(
        cx,
        Box::leak(format!("tab-row:{}", tab.as_str()).into_boxed_str()),
    )
}

fn lift_to(visual: &mut VisualTestContext, from: Point<Pixels>, on: Point<Pixels>) {
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    let steps = 16;
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let at = point(from.x + (on.x - from.x) * t, from.y + (on.y - from.y) * t);
        visual.simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
    }
}

fn offered_split(window: &str) -> Option<TabId> {
    crate::sidebar::drag::with_drag(window, |s| {
        s.aim
            .preview
            .as_ref()
            .filter(|p| p.half == crate::sidebar::drag::SplitHalf::Right)
            .map(|p| p.tab.clone())
    })
}

fn hold_where_offered(
    visual: &mut VisualTestContext,
    window: &str,
    x: Pixels,
    around: Pixels,
    want: Option<&TabId>,
) -> (Point<Pixels>, Vec<Option<TabId>>) {
    let height = ardia_theme::layout::sidebar::row_height();
    let mut seen = Vec::new();
    let mut last = point(x, around);
    for slot in [0.0, 1.0, -1.0, 2.0, -2.0] {
        let at = point(x, around + px(height * slot));
        visual.simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(
            crate::sidebar::drag::SPLIT_HOLD_DEBOUNCE_MS + 40,
        ));
        last = at + point(px(1.), px(0.));
        visual.simulate_mouse_move(last, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
        let offered = offered_split(window);
        if want.is_some() && offered.as_ref() == want {
            return (last, seen);
        }
        seen.push(offered);
    }
    (last, seen)
}

#[gpui::test]
fn a_top_app_held_on_a_sidebar_tab_splits_a_copy_and_stays_pinned(cx: &mut TestAppContext) {
    let scene = scene(cx);
    scene.browser.hold_makes(cx, "split");
    let url = scene
        .browser
        .state()
        .tab(scene.top_app.as_str())
        .map(|t| t.url.clone())
        .expect("the Top App");
    let other = scene.browser.new_tab(cx, "https://other.test/");
    scene.browser.activate_tab(cx, &scene.page);
    scene.browser.redraw(cx);
    scene.browser.settle_rows(cx);
    let before = scene.browser.tab_count();
    let tile = scene
        .browser
        .drawn(cx, tile_selector(&scene.top_app))
        .center();
    let onto = row_of(&scene.browser, cx, &scene.page);
    let x = onto.origin.x + onto.size.width * 0.75;
    let window = scene.browser.window.as_str().to_owned();
    let mut visual = scene.browser.visual(cx);
    lift_to(&mut visual, tile, point(x, onto.center().y));
    let (at, missed) =
        hold_where_offered(&mut visual, &window, x, onto.center().y, Some(&scene.page));
    assert_eq!(
        offered_split(&window).as_ref(),
        Some(&scene.page),
        "a Top App held on a tab's right half offers a split: {missed:?}"
    );
    release(&mut visual, at);
    scene.browser.redraw(cx);
    assert_copy_split_beside_page(&scene, &url, before);
    assert!(scene.browser.state().split_of(other.as_str()).is_none());
}

#[gpui::test]
fn a_top_app_held_on_a_sidebar_split_row_adds_a_copy_pane(cx: &mut TestAppContext) {
    let scene = scene(cx);
    scene.browser.hold_makes(cx, "split");
    let other = scene.browser.new_tab(cx, "https://other.test/");
    scene.browser.split_tabs(
        cx,
        vec![scene.page.clone(), other],
        ardia_state::model::Orientation::Horizontal,
    );
    scene.browser.activate_tab(cx, &scene.page);
    scene.browser.redraw(cx);
    scene.browser.settle_rows(cx);
    let before = scene.browser.tab_count();
    let split = scene
        .browser
        .state()
        .split_of(scene.page.as_str())
        .map(|s| s.id.clone())
        .expect("the split");
    let key = crate::sidebar::drag::split_row_key(split.as_str());
    let tile = scene
        .browser
        .drawn(cx, tile_selector(&scene.top_app))
        .center();
    let (top, left, width) = crate::sidebar::list_motion::row_frames(scene.browser.window.as_str())
        .into_iter()
        .find(|(id, ..)| *id == key)
        .map(|(_, top, left, width)| (top, left, width))
        .expect("the split row is placed");
    let height = ardia_theme::layout::sidebar::row_height();
    let x = px(left + width * 0.85);
    let y = px(top + height / 2.0);
    let window = scene.browser.window.as_str().to_owned();
    let mut visual = scene.browser.visual(cx);
    lift_to(&mut visual, tile, point(x, y));
    let (at, missed) = hold_where_offered(&mut visual, &window, x, y, Some(&key));
    assert_eq!(
        offered_split(&window).as_ref(),
        Some(&key),
        "a Top App held on a split row's right half offers a split: {missed:?}"
    );
    release(&mut visual, at);
    scene.browser.redraw(cx);
    let state = scene.browser.state();
    assert!(
        state
            .tab(scene.top_app.as_str())
            .is_some_and(|t| t.pin.as_ref().is_some_and(TabPin::is_tile)),
        "the Top App stays in the Top Apps grid"
    );
    let panes = state
        .split_of(scene.page.as_str())
        .map(|s| s.tab_ids())
        .expect("the split stays");
    assert_eq!(panes.len(), 3, "{panes:?}");
    assert!(!panes.contains(&scene.top_app));
    assert_eq!(scene.browser.tab_count(), before + 1);
}

fn folder_scene(cx: &mut TestAppContext) -> (Browser, Vec<TabId>, TabId) {
    let browser = Browser::open(cx);
    let members: Vec<TabId> = ["https://f0.test/", "https://f1.test/"]
        .iter()
        .map(|url| browser.new_tab(cx, url))
        .collect();
    for tab in &members {
        browser.set_pin(cx, tab, Some(TabPin::TILE));
    }
    browser.act(
        cx,
        Action::AddToTileFolder {
            tabs: members[1..].to_vec(),
            onto: members[0].clone(),
            before: None,
        },
    );
    let page = browser.new_tab(cx, "https://reading.test/");
    browser.activate_tab(cx, &page);
    browser.redraw(cx);
    browser.settle_rows(cx);
    (browser, members, page)
}

fn assert_folder_untouched(browser: &Browser, members: &[TabId], page: &TabId, before: usize) {
    let state = browser.state();
    assert!(state.splits.is_empty(), "no split: {:?}", state.splits);
    assert!(state.split_of(page.as_str()).is_none());
    assert_eq!(browser.tab_count(), before, "no copy is made");
    for tab in members {
        assert!(
            state
                .tab(tab.as_str())
                .is_some_and(|t| t.pin.as_ref().is_some_and(TabPin::is_tile)),
            "folder member {tab:?} stays a Top App"
        );
    }
}

#[gpui::test]
fn a_top_apps_folder_dropped_on_the_page_edge_makes_no_split(cx: &mut TestAppContext) {
    let (browser, members, page) = folder_scene(cx);
    let before = browser.tab_count();
    let folder = browser.drawn(cx, "folder-tile").center();
    let area = browser.drawn(cx, "page");
    let edge = point(area.origin.x + area.size.width - px(24.), area.center().y);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(folder, MouseButton::Left, Modifiers::none());
    let steps = 24;
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let at = point(
            folder.x + (edge.x - folder.x) * t,
            folder.y + (edge.y - folder.y) * t,
        );
        visual.simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
    }
    assert!(
        visual.debug_bounds("pane-drop-preview").is_none(),
        "a folder shows no split preview on the page"
    );
    release(&mut visual, edge);
    browser.redraw(cx);
    assert_folder_untouched(&browser, &members, &page, before);
}

#[gpui::test]
fn a_top_apps_folder_held_on_a_sidebar_tab_makes_no_split(cx: &mut TestAppContext) {
    let (browser, _, page) = folder_scene(cx);
    browser.hold_makes(cx, "split");
    let before = browser.tab_count();
    let folder = browser.drawn(cx, "folder-tile").center();
    let onto = row_of(&browser, cx, &page);
    let x = onto.origin.x + onto.size.width * 0.75;
    let window = browser.window.as_str().to_owned();
    let mut visual = browser.visual(cx);
    lift_to(&mut visual, folder, point(x, onto.center().y));
    let (at, seen) = hold_where_offered(&mut visual, &window, x, onto.center().y, None);
    assert!(
        seen.iter().all(Option::is_none),
        "a folder held on the tab rows offers no split: {seen:?}"
    );
    release(&mut visual, at);
    browser.redraw(cx);
    let state = browser.state();
    assert!(state.splits.is_empty(), "no split: {:?}", state.splits);
    assert_eq!(browser.tab_count(), before, "no copy is made");
}
