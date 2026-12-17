use std::time::Duration;

use ardia_state::model::TabPin;
use ardia_state::{Action, ProfileId, TabId};
use gpui::{Bounds, Modifiers, MouseButton, Pixels, Point, TestAppContext, point, px};

use super::support::MacGlass;
use super::support::leak;
use super::support::{Browser, CLICK_REACH};

const PANE_GOES_QUIET: Duration = Duration::from_millis(1100);
const WOBBLE: f32 = 5.0;

fn pinned_folder(browser: &Browser, cx: &mut TestAppContext, urls: &[&str]) -> Vec<TabId> {
    let tabs: Vec<TabId> = urls.iter().map(|url| browser.new_tab(cx, url)).collect();
    for tab in &tabs {
        browser.set_pin(cx, tab, Some(TabPin::TILE));
    }
    browser.act(
        cx,
        Action::AddToTileFolder {
            tabs: tabs[1..].to_vec(),
            onto: tabs[0].clone(),
            before: None,
        },
    );
    tabs
}

fn resting_folder(cx: &mut TestAppContext, urls: &[&str]) -> (Browser, Vec<TabId>, TabId) {
    let browser = Browser::open(cx);
    let outside = browser.active();
    let members = pinned_folder(&browser, cx, urls);
    browser.activate_tab(cx, &outside);
    browser.redraw(cx);
    (browser, members, outside)
}

fn folder_of(browser: &Browser, tab: &TabId) -> Option<String> {
    browser.state().tab(tab.as_str()).and_then(|t| {
        t.pin
            .as_ref()
            .and_then(TabPin::folder)
            .map(|f| f.id.clone())
    })
}

fn tile_at(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) -> Point<Pixels> {
    cx.executor().advance_clock(CLICK_REACH);
    browser.redraw(cx);
    browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"))
        .center()
}

fn rest_on(browser: &Browser, cx: &mut TestAppContext, at: Point<Pixels>) {
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.run_until_parked();
    std::thread::sleep(PANE_GOES_QUIET);
}

fn click_resting(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) {
    let at = tile_at(browser, cx, selector);
    rest_on(browser, cx, at);
    let mut visual = browser.visual(cx);
    visual.simulate_click(at, Modifiers::none());
    visual.run_until_parked();
}

fn wobbly_click(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) {
    let at = tile_at(browser, cx, selector);
    rest_on(browser, cx, at);
    let mut visual = browser.visual(cx);
    let moved = at + point(px(WOBBLE), px(0.));
    visual.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(moved, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_up(moved, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
}

fn panel(browser: &Browser, cx: &mut TestAppContext) -> Option<Bounds<Pixels>> {
    browser.bounds(cx, "folder-panel")
}

#[gpui::test]
fn a_press_that_wobbles_inside_the_click_slop_still_opens_the_folder(cx: &mut TestAppContext) {
    let (browser, _, _) = resting_folder(cx, &["https://a.example/", "https://b.example/"]);
    wobbly_click(&browser, cx, "folder-tile");
    assert!(
        panel(&browser, cx).is_some(),
        "a click that drifts {WOBBLE}pt, under the 10pt drag slop, opens the folder"
    );
}

#[gpui::test]
fn clicking_a_resting_folder_opens_closes_and_reopens_its_panel(cx: &mut TestAppContext) {
    let (browser, _, outside) = resting_folder(cx, &["https://a.example/", "https://b.example/"]);
    assert!(panel(&browser, cx).is_none());
    click_resting(&browser, cx, "folder-tile");
    let shown = panel(&browser, cx).expect("the first click opens the panel");
    let tile = browser.drawn(cx, "folder-tile");
    let sidebar = browser.drawn(cx, "sidebar");
    assert_eq!(
        shown.top(),
        tile.bottom() + px(crate::sidebar::folders::PANEL_GAP),
        "the panel opens right under its tile"
    );
    assert_eq!(shown.left(), tile.left());
    assert!(
        shown.bottom() <= sidebar.bottom() && shown.right() <= sidebar.right(),
        "the panel is inside the sidebar: {shown:?} in {sidebar:?}"
    );
    click_resting(&browser, cx, "folder-tile");
    assert!(
        panel(&browser, cx).is_none(),
        "a second click on the tile closes it"
    );
    click_resting(&browser, cx, "folder-tile");
    assert!(
        panel(&browser, cx).is_some(),
        "a third click opens it again"
    );
    assert_eq!(
        browser.active(),
        outside,
        "opening a folder never switches tabs"
    );
}

#[gpui::test]
fn the_open_panel_lists_every_member_and_picking_one_closes_it(cx: &mut TestAppContext) {
    let (browser, members, _) = resting_folder(
        cx,
        &[
            "https://a.example/",
            "https://b.example/",
            "https://c.example/",
            "https://d.example/",
        ],
    );
    click_resting(&browser, cx, "folder-tile");
    let rows: Vec<&'static str> = members
        .iter()
        .map(|t| leak(format!("folder-member:{}", t.as_str())))
        .collect();
    for row in &rows {
        assert!(browser.bounds(cx, row).is_some(), "{row} is listed");
    }
    click_resting(&browser, cx, rows[2]);
    assert_eq!(browser.active(), members[2], "the picked member is shown");
    assert!(panel(&browser, cx).is_none(), "picking a member closes it");
}

#[gpui::test]
fn a_press_outside_the_open_panel_closes_it(cx: &mut TestAppContext) {
    let (browser, _, _) = resting_folder(cx, &["https://a.example/", "https://b.example/"]);
    click_resting(&browser, cx, "folder-tile");
    assert!(panel(&browser, cx).is_some());
    let sidebar = browser.drawn(cx, "sidebar");
    let away = point(
        sidebar.right() + px(200.),
        sidebar.top() + sidebar.size.height / 2.,
    );
    rest_on(&browser, cx, away);
    let mut visual = browser.visual(cx);
    visual.simulate_click(away, Modifiers::none());
    visual.run_until_parked();
    assert!(
        panel(&browser, cx).is_none(),
        "a press on the page closes it"
    );
}

#[gpui::test]
fn escape_closes_the_panel_even_while_the_sidebar_is_cached(cx: &mut TestAppContext) {
    let (browser, _, _) = resting_folder(cx, &["https://a.example/", "https://b.example/"]);
    click_resting(&browser, cx, "folder-tile");
    assert!(panel(&browser, cx).is_some());
    std::thread::sleep(PANE_GOES_QUIET);
    browser.keys(cx, "escape");
    assert!(panel(&browser, cx).is_none());
}

#[gpui::test]
fn clicking_a_folder_showing_its_active_member_opens_the_panel(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let members = pinned_folder(&browser, cx, &["https://a.example/", "https://b.example/"]);
    browser.activate_tab(cx, &members[1]);
    let selector = leak(format!("tile:{}", members[1].as_str()));
    click_resting(&browser, cx, selector);
    assert!(
        panel(&browser, cx).is_some(),
        "the folder's tile opens its panel while one of its tabs is showing"
    );
    assert_eq!(browser.active(), members[1]);
    click_resting(&browser, cx, selector);
    assert!(
        panel(&browser, cx).is_none(),
        "and a second click closes it"
    );
}

#[gpui::test]
fn a_folder_emptied_while_open_closes_its_panel(cx: &mut TestAppContext) {
    let (browser, members, _) = resting_folder(cx, &["https://a.example/", "https://b.example/"]);
    click_resting(&browser, cx, "folder-tile");
    assert!(panel(&browser, cx).is_some());
    for tab in &members {
        browser.set_pin(cx, tab, None);
    }
    browser.redraw(cx);
    assert!(panel(&browser, cx).is_none());
    assert!(browser.bounds(cx, "folder-tile").is_none());
}

#[gpui::test]
fn the_open_state_is_not_saved_and_ends_when_the_shown_tab_changes(cx: &mut TestAppContext) {
    let (browser, members, outside) =
        resting_folder(cx, &["https://a.example/", "https://b.example/"]);
    let before = browser.state();
    click_resting(&browser, cx, "folder-tile");
    assert!(panel(&browser, cx).is_some());
    let after = browser.state();
    assert!(
        std::sync::Arc::ptr_eq(&before, &after),
        "opening a folder writes nothing to the saved state, so a restart starts closed"
    );
    let other = browser.new_tab(cx, "https://elsewhere.example/");
    browser.activate_tab(cx, &other);
    browser.redraw(cx);
    assert!(panel(&browser, cx).is_none());
    browser.activate_tab(cx, &outside);
    browser.redraw(cx);
    assert!(
        panel(&browser, cx).is_none(),
        "coming back doesn't reopen it"
    );
    assert!(folder_of(&browser, &members[0]).is_some());
}

#[gpui::test]
fn a_folder_opens_in_a_second_profile_and_closes_when_the_window_switches_profile(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let home = browser.profile();
    browser.create_profile(cx, "Work", Some(ardia_theme::ProfileColor::Green));
    let work: ProfileId = browser
        .state()
        .profile_order
        .iter()
        .find(|p| **p != home)
        .cloned()
        .expect("the work profile");
    browser.switch_profile(cx, &work);
    browser.settle_rows(cx);
    let outside = browser.new_tab(cx, "https://work-row.test/");
    let members = pinned_folder(
        &browser,
        cx,
        &["https://work-a.test/", "https://work-b.test/"],
    );
    browser.activate_tab(cx, &outside);
    browser.redraw(cx);
    click_resting(&browser, cx, "folder-tile");
    assert!(
        panel(&browser, cx).is_some(),
        "the work profile's folder opens"
    );
    assert_eq!(
        browser
            .state()
            .tab(members[0].as_str())
            .map(|t| t.profile_id.clone()),
        Some(work)
    );
    browser.switch_profile(cx, &home);
    browser.redraw(cx);
    assert!(
        panel(&browser, cx).is_none(),
        "switching profile closes the panel"
    );
}

#[gpui::test]
fn a_tab_held_over_a_closed_folder_drops_in_without_opening_it(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let (browser, members, _) = resting_folder(cx, &["https://a.example/", "https://b.example/"]);
    let row_tab = browser.new_tab(cx, "https://row.example/");
    browser.settle_rows(cx);
    let row = browser.drawn(cx, leak(format!("tab-row:{}", row_tab.as_str())));
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(row.center(), MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        row.center() + point(px(0.), px(-12.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let entry = visual.debug_bounds("folder-tile").expect("the folder");
    for _ in 0..3 {
        visual.simulate_mouse_move(
            point(entry.right() - px(3.), entry.center().y),
            MouseButton::Left,
            Modifiers::none(),
        );
        visual.run_until_parked();
    }
    super::support::settle_motion(&mut visual);
    let tile = visual.debug_bounds("folder-tile").expect("the folder");
    for _ in 0..3 {
        visual.simulate_mouse_move(tile.center(), MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
    }
    let hold = Duration::from_millis(crate::sidebar::drag::FOLDER_HOLD_DEBOUNCE_MS + 50);
    crate::sidebar::motion_clock::advance(hold);
    visual.executor().advance_clock(hold);
    visual.run_until_parked();
    let held = tile.center() + point(px(1.), px(0.));
    visual.simulate_mouse_move(held, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("folder-panel").is_none(),
        "a closed folder doesn't spring open under a drag"
    );
    visual.simulate_mouse_up(held, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(
        folder_of(&browser, &row_tab),
        folder_of(&browser, &members[0])
    );
    assert_eq!(browser.active(), row_tab, "the dropped tab stays shown");
    click_resting(&browser, cx, leak(format!("tile:{}", row_tab.as_str())));
    assert!(
        browser
            .bounds(cx, leak(format!("folder-member:{}", row_tab.as_str())))
            .is_some(),
        "the dropped tab is listed when the folder opens"
    );
}

#[gpui::test]
fn a_folder_pressed_into_a_drag_closes_its_panel_once_it_lifts(cx: &mut TestAppContext) {
    let (browser, _, _) = resting_folder(cx, &["https://a.example/", "https://b.example/"]);
    let at = tile_at(&browser, cx, "folder-tile");
    rest_on(&browser, cx, at);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("folder-panel").is_some(),
        "the panel answers on the press"
    );
    for step in 1..=4 {
        visual.simulate_mouse_move(
            at + point(px(0.), px(8. * step as f32)),
            MouseButton::Left,
            Modifiers::none(),
        );
        visual.run_until_parked();
    }
    assert!(
        visual.debug_bounds("folder-panel").is_none(),
        "the panel closes once the folder lifts into a drag"
    );
    visual.simulate_mouse_up(
        at + point(px(0.), px(32.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
}

#[gpui::test]
fn the_panel_sits_under_its_tile_with_the_address_bar_in_the_sidebar_and_glass_on(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let outside = browser.active();
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("addressBar", "sidebar"),
    );
    browser.visual(cx).composite_mac_glass(true);
    crate::look::note_liquid_glass_available(true);
    pinned_folder(
        &browser,
        cx,
        &[
            "https://a.example/",
            "https://b.example/",
            "https://c.example/",
            "https://d.example/",
        ],
    );
    browser.activate_tab(cx, &outside);
    wobbly_click(&browser, cx, "folder-tile");
    let shown = panel(&browser, cx).expect("the panel opens");
    let tile = browser.drawn(cx, "folder-tile");
    let sidebar = browser.drawn(cx, "sidebar");
    assert_eq!(
        shown.top(),
        tile.bottom() + px(crate::sidebar::folders::PANEL_GAP)
    );
    assert_eq!(shown.left(), tile.left());
    assert!(shown.bottom() <= sidebar.bottom());
}
