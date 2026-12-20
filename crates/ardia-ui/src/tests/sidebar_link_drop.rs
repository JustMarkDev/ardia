use ardia_state::TabId;
use ardia_state::model::TabPin;
use ardia_state::settings::SettingsPatch;
use gpui::{InputEvent as _, Pixels, Point, TestAppContext, point, px};

use super::support::{Browser, InWindow, SteppedClock, peeking, tab_selector as selector};
use crate::msg::Msg;

const DROPPED: &str = "https://dropped.example/saved";

fn file_drop(browser: &Browser, cx: &mut TestAppContext, event: gpui::FileDropEvent) {
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_event(event.to_platform_input(), cx);
    });
    browser.redraw(cx);
}

fn page_link() -> gpui::ExternalItems {
    gpui::ExternalItems {
        urls: vec![DROPPED.into()],
        text: Some(DROPPED.into()),
        ..Default::default()
    }
}

fn enter_link_at(browser: &Browser, cx: &mut TestAppContext, at: Point<Pixels>) {
    enter_items_at(browser, cx, at, page_link());
}

fn enter_items_at(
    browser: &Browser,
    cx: &mut TestAppContext,
    at: Point<Pixels>,
    items: gpui::ExternalItems,
) {
    file_drop(
        browser,
        cx,
        gpui::FileDropEvent::ItemsEntered {
            position: at,
            items,
        },
    );
    assert!(
        cx.update(|cx| cx.has_active_drag()),
        "the link drag is live"
    );
    file_drop(browser, cx, gpui::FileDropEvent::Pending { position: at });
}

fn release_link_at(browser: &Browser, cx: &mut TestAppContext, at: Point<Pixels>) {
    file_drop(browser, cx, gpui::FileDropEvent::Submit { position: at });
    assert!(
        !cx.update(|cx| cx.has_active_drag()),
        "the release ends the link drag"
    );
    cx.run_until_parked();
    browser.redraw(cx);
}

fn drop_link_at(browser: &Browser, cx: &mut TestAppContext, at: Point<Pixels>) {
    enter_link_at(browser, cx, at);
    release_link_at(browser, cx, at);
}

fn row_spot_held(browser: &Browser) -> bool {
    crate::sidebar::drag::live_spot(browser.window.as_str()).is_some()
}

fn two_tabs_first_shown(cx: &mut TestAppContext) -> (Browser, TabId) {
    let browser = Browser::open(cx);
    let first = browser.active();
    browser.new_tab(cx, "https://other.test/");
    browser.activate_tab(cx, &first);
    browser.redraw(cx);
    browser.settle_rows(cx);
    (browser, first)
}

fn dropped_tabs(browser: &Browser) -> Vec<TabId> {
    let state = browser.state();
    state
        .windows
        .get(&browser.window)
        .expect("the window")
        .tab_ids
        .iter()
        .filter(|id| state.tabs.get(*id).is_some_and(|t| t.url == DROPPED))
        .cloned()
        .collect()
}

fn assert_saved_in_background(browser: &Browser, shown: &TabId, tabs_before: usize, at_end: bool) {
    let dropped = dropped_tabs(browser);
    assert_eq!(dropped.len(), 1, "one drop opens exactly one tab");
    assert_eq!(browser.tab_count(), tabs_before + 1);
    assert_eq!(
        &browser.active(),
        shown,
        "the dropped link opens in the background"
    );
    if at_end {
        let state = browser.state();
        let order = &state
            .windows
            .get(&browser.window)
            .expect("the window")
            .tab_ids;
        assert_eq!(
            order.last(),
            dropped.first(),
            "a drop below the rows lands at the end of the list"
        );
    }
}

fn empty_sidebar_point(browser: &Browser, cx: &mut TestAppContext) -> Point<Pixels> {
    let empty = browser.drawn(cx, "sidebar-empty");
    assert!(
        empty.size.height > px(8.),
        "the empty area is tall enough to drop on"
    );
    empty.center()
}

fn set_appearance(browser: &Browser, cx: &mut TestAppContext, appearance: &str) {
    browser.patch(cx, SettingsPatch::new().set("appearance", appearance));
    browser.redraw(cx);
}

#[gpui::test]
fn a_link_dropped_on_the_empty_sidebar_is_saved_in_the_background_at_the_end(
    cx: &mut TestAppContext,
) {
    for appearance in ["light", "dark"] {
        let (browser, first) = two_tabs_first_shown(cx);
        set_appearance(&browser, cx, appearance);
        let before = browser.tab_count();
        let at = empty_sidebar_point(&browser, cx);
        drop_link_at(&browser, cx, at);
        assert_saved_in_background(&browser, &first, before, true);
    }
}

#[gpui::test]
fn a_link_dropped_on_a_tab_row_is_saved_in_the_background(cx: &mut TestAppContext) {
    let (browser, first) = two_tabs_first_shown(cx);
    let before = browser.tab_count();
    let row = browser.drawn(cx, selector("tab-row", &first));
    drop_link_at(&browser, cx, row.center());
    assert_saved_in_background(&browser, &first, before, false);
}

#[gpui::test]
fn a_link_dropped_on_the_new_tab_row_follows_the_new_tab_position_in_the_background(
    cx: &mut TestAppContext,
) {
    for (button, position) in [("bottom", "bottom"), ("top", "top")] {
        let (browser, first) = two_tabs_first_shown(cx);
        browser.patch(
            cx,
            SettingsPatch::new()
                .set("newTabPosition", position)
                .set("newTabButtonPosition", button),
        );
        browser.redraw(cx);
        browser.settle_rows(cx);
        let before = browser.tab_count();
        let row = browser.drawn(cx, "new-tab-row");
        drop_link_at(&browser, cx, row.center());
        assert_saved_in_background(&browser, &first, before, position == "bottom");
        if position == "top" {
            let state = browser.state();
            let order = &state
                .windows
                .get(&browser.window)
                .expect("the window")
                .tab_ids;
            assert_eq!(
                order.first(),
                dropped_tabs(&browser).first(),
                "the New Tab position setting still places the link"
            );
        }
    }
}

#[gpui::test]
fn a_link_dropped_on_the_floating_sidebar_is_saved_in_the_background(cx: &mut TestAppContext) {
    let (browser, first) = two_tabs_first_shown(cx);
    browser.keys(cx, "cmd-s");
    browser.update(cx, |view, _, _| view.snap_dock(0.0));
    browser.redraw(cx);
    browser.update(cx, |view, window, cx| {
        view.handle(Msg::EdgeHover(false), window, cx);
        view.handle(Msg::EdgeHover(true), window, cx);
        view.peek.snap(1.0);
    });
    browser.redraw(cx);
    assert!(peeking(&browser), "the floating sidebar is out");
    let panel = browser.drawn(cx, "peek-sidebar");
    let before = browser.tab_count();
    let at = empty_sidebar_point(&browser, cx);
    assert!(
        panel.contains(&at),
        "the empty area sits in the floating sidebar"
    );
    drop_link_at(&browser, cx, at);
    assert_saved_in_background(&browser, &first, before, true);
}

#[gpui::test]
fn a_link_dropped_on_the_horizontal_tab_strip_is_saved_in_the_background(cx: &mut TestAppContext) {
    let (browser, first) = two_tabs_first_shown(cx);
    browser.keys(cx, "shift-cmd-s");
    browser.redraw(cx);
    let strip_tab = browser.drawn(cx, selector("strip-tab", &first));
    let before = browser.tab_count();
    drop_link_at(
        &browser,
        cx,
        point(strip_tab.center().x, strip_tab.center().y),
    );
    assert_saved_in_background(&browser, &first, before, false);
}

#[gpui::test]
fn a_link_dropped_right_after_a_keystroke_still_lands(cx: &mut TestAppContext) {
    let (browser, first) = two_tabs_first_shown(cx);
    let at = empty_sidebar_point(&browser, cx);
    browser.keys(cx, "escape");
    browser.redraw(cx);
    let before = browser.tab_count();
    drop_link_at(&browser, cx, at);
    assert_saved_in_background(&browser, &first, before, true);
}

fn pinned_beside_shown(cx: &mut TestAppContext, pin: TabPin) -> (Browser, TabId, TabId) {
    let (browser, first) = two_tabs_first_shown(cx);
    let pinned = browser.new_tab(cx, "https://pinned.test/");
    browser.pin_tabs(cx, vec![pinned.clone()], Some(pin));
    browser.activate_tab(cx, &first);
    browser.redraw(cx);
    browser.settle_rows(cx);
    (browser, first, pinned)
}

fn dropped_pin(browser: &Browser) -> Option<TabPin> {
    let dropped = dropped_tabs(browser);
    let state = browser.state();
    dropped
        .first()
        .and_then(|id| state.tabs.get(id))
        .and_then(|t| t.pin.clone())
}

#[gpui::test]
fn a_link_dropped_on_the_top_apps_grid_is_pinned_there_in_the_background(cx: &mut TestAppContext) {
    let (browser, first, _) = pinned_beside_shown(cx, TabPin::TILE);
    let before = browser.tab_count();
    let row = browser.drawn(cx, selector("tab-row", &first));
    let grid = browser.drawn(cx, "pinned-grid");
    enter_link_at(&browser, cx, row.center());
    assert!(
        row_spot_held(&browser),
        "the rows mark where the link would land"
    );
    file_drop(
        &browser,
        cx,
        gpui::FileDropEvent::Pending {
            position: grid.center(),
        },
    );
    assert!(
        !row_spot_held(&browser),
        "over Top Apps the rows stop marking a landing spot"
    );
    release_link_at(&browser, cx, grid.center());
    assert_saved_in_background(&browser, &first, before, false);
    assert!(
        dropped_pin(&browser).is_some_and(|p| p.is_tile()),
        "a link dropped on Top Apps becomes a Top App"
    );
}

#[gpui::test]
fn a_link_dropped_on_a_pinned_row_is_pinned_in_the_background(cx: &mut TestAppContext) {
    let (browser, first, pinned) = pinned_beside_shown(cx, TabPin::Row);
    let before = browser.tab_count();
    let row = browser.drawn(cx, selector("tab-row", &pinned));
    drop_link_at(&browser, cx, row.center());
    assert_saved_in_background(&browser, &first, before, false);
    assert_eq!(
        dropped_pin(&browser),
        Some(TabPin::Row),
        "a link dropped among pinned rows is pinned there"
    );
}

#[gpui::test]
fn a_dragged_url_opens_one_tab_whatever_else_the_drag_carries(cx: &mut TestAppContext) {
    let payloads = [
        gpui::ExternalItems {
            text: Some(DROPPED.into()),
            ..Default::default()
        },
        gpui::ExternalItems {
            urls: vec![DROPPED.into(), format!(" {DROPPED} ")],
            text: Some(DROPPED.into()),
            ..Default::default()
        },
        gpui::ExternalItems {
            urls: vec![DROPPED.into()],
            text: Some("dropped.example/saved".into()),
            ..Default::default()
        },
    ];
    for items in payloads {
        let (browser, first) = two_tabs_first_shown(cx);
        let before = browser.tab_count();
        let at = empty_sidebar_point(&browser, cx);
        enter_items_at(&browser, cx, at, items);
        release_link_at(&browser, cx, at);
        assert_saved_in_background(&browser, &first, before, true);
    }
}

fn pinned_folder_beside_shown(
    cx: &mut TestAppContext,
) -> (Browser, TabId, Vec<TabId>, ardia_state::GroupId) {
    let (browser, first) = two_tabs_first_shown(cx);
    let members: Vec<TabId> = ["https://a.member.test/", "https://b.member.test/"]
        .iter()
        .map(|url| browser.new_tab(cx, url))
        .collect();
    browser.group_tabs(cx, members.clone(), "Folder", true);
    browser.activate_tab(cx, &first);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let folder = browser
        .state()
        .group_of(members[0].as_str())
        .expect("a pinned folder")
        .id
        .clone();
    (browser, first, members, folder)
}

fn folder_order(browser: &Browser, folder: &ardia_state::GroupId) -> Vec<TabId> {
    let state = browser.state();
    state
        .windows
        .get(&browser.window)
        .expect("the window")
        .tab_ids
        .iter()
        .filter(|id| state.group_of(id.as_str()).is_some_and(|g| g.id == *folder))
        .cloned()
        .collect()
}

#[gpui::test]
fn a_link_dropped_above_a_pinned_folder_row_joins_the_folder_there(cx: &mut TestAppContext) {
    let (browser, first, members, folder) = pinned_folder_beside_shown(cx);
    let before = browser.tab_count();
    let row = browser
        .bounds(cx, selector("tab-row", &members[0]))
        .expect("the folder's first row");
    drop_link_at(&browser, cx, point(row.center().x, row.origin.y + px(3.)));
    assert_saved_in_background(&browser, &first, before, false);
    let dropped = dropped_tabs(&browser);
    assert_eq!(
        folder_order(&browser, &folder),
        [dropped[0].clone(), members[0].clone(), members[1].clone()],
        "a link dropped above the folder's first row joins the folder in that spot"
    );
}

#[gpui::test]
fn a_link_dropped_in_a_nested_folder_joins_the_inner_folder(cx: &mut TestAppContext) {
    let (browser, first, _, folder) = pinned_folder_beside_shown(cx);
    browser.act(
        cx,
        ardia_state::Action::NewNestedGroup {
            parent: folder.clone(),
        },
    );
    browser.activate_tab(cx, &first);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let state = browser.state();
    let inner = state
        .groups
        .values()
        .find(|g| g.parent_id.as_ref() == Some(&folder))
        .expect("a nested folder")
        .clone();
    let member = inner.tab_ids[0].clone();
    let before = browser.tab_count();
    let row = browser
        .bounds(cx, selector("tab-row", &member))
        .expect("the nested folder's row");
    drop_link_at(&browser, cx, point(row.center().x, row.origin.y + px(3.)));
    assert_saved_in_background(&browser, &first, before, false);
    assert_eq!(
        folder_order(&browser, &inner.id),
        [dropped_tabs(&browser)[0].clone(), member],
        "a link dropped above a nested folder's row joins that inner folder in that spot"
    );
}

#[gpui::test]
fn a_link_dropped_on_a_pinned_folder_header_joins_the_folder(cx: &mut TestAppContext) {
    let (browser, first, _, folder) = pinned_folder_beside_shown(cx);
    let before = browser.tab_count();
    let header = browser
        .bounds(cx, "group-header")
        .expect("the folder header");
    drop_link_at(&browser, cx, header.center());
    assert_saved_in_background(&browser, &first, before, false);
    assert!(
        folder_order(&browser, &folder).contains(&dropped_tabs(&browser)[0]),
        "a link dropped on the folder header joins the folder"
    );
}

#[gpui::test]
fn a_link_released_over_the_divider_or_header_forgets_the_row_it_crossed(cx: &mut TestAppContext) {
    for (area, minimal) in [
        ("clear-divider", false),
        ("sidebar-header", false),
        ("clear-divider", true),
        ("sidebar-header", true),
    ] {
        let (browser, first, _) = pinned_beside_shown(cx, TabPin::Row);
        browser.patch(cx, SettingsPatch::new().set("minimalismMode", minimal));
        browser.redraw(cx);
        browser.settle_rows(cx);
        let before = browser.tab_count();
        let row = browser
            .bounds(cx, selector("tab-row", &first))
            .expect("the shown tab's row");
        let release = browser.bounds(cx, area).expect("the area").center();
        let _frozen = SteppedClock::start();
        enter_link_at(&browser, cx, row.center());
        assert!(
            row_spot_held(&browser),
            "the row marks where the link would land"
        );
        file_drop(
            &browser,
            cx,
            gpui::FileDropEvent::Pending { position: release },
        );
        assert!(
            !row_spot_held(&browser),
            "over {area} the rows stop marking a landing spot (minimalism: {minimal})"
        );
        release_link_at(&browser, cx, release);
        assert_saved_in_background(&browser, &first, before, true);
    }
}

#[gpui::test]
fn links_dropped_on_the_genius_strip_without_an_insert_spot_land_in_order_after_the_shown_tab(
    cx: &mut TestAppContext,
) {
    const SECOND: &str = "https://dropped.example/second";
    for pinned in [false, true] {
        let (browser, first) = two_tabs_first_shown(cx);
        if pinned {
            browser.pin_tabs(cx, vec![first.clone()], Some(TabPin::Row));
        }
        browser.patch(cx, SettingsPatch::new().set("tabStripMode", "genius"));
        browser.keys(cx, "shift-cmd-s");
        browser.redraw(cx);
        let strip = browser.bounds(cx, "tab-strip").expect("the tab strip");
        enter_items_at(
            &browser,
            cx,
            strip.center(),
            gpui::ExternalItems {
                urls: vec![DROPPED.into(), SECOND.into()],
                ..Default::default()
            },
        );
        crate::sidebar::strip_drag::set_insert(&browser.window, None);
        release_link_at(&browser, cx, strip.center());
        assert_eq!(browser.active(), first, "the links open in the background");
        let state = browser.state();
        let urls: Vec<&str> = state
            .windows
            .get(&browser.window)
            .expect("the window")
            .tab_ids
            .iter()
            .filter_map(|id| state.tabs.get(id))
            .map(|t| t.url.as_str())
            .collect();
        assert_eq!(
            urls[1..3],
            [DROPPED, SECOND],
            "the genius strip puts the links next to the shown tab, in order (pinned: {pinned})"
        );
    }
}
