use std::time::Duration;

use ardia_state::model::TabPin;
use ardia_state::{Action, TabId};
use gpui::{Bounds, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px};

use super::support::{
    Browser, SteppedClock, hover, pin_of, settle_motion, tab_selector as selector,
};

fn tiles(browser: &Browser) -> Vec<TabId> {
    let state = browser.state();
    state
        .window(browser.window.as_str())
        .map(|w| {
            w.tab_ids
                .iter()
                .filter(|id| {
                    state
                        .tab(id.as_str())
                        .and_then(|t| t.pin.as_ref())
                        .is_some_and(TabPin::is_tile)
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

fn docked(browser: &Browser, cx: &mut TestAppContext, urls: &[&str]) -> Vec<TabId> {
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("addressBar", "sidebar"),
    );
    let made: Vec<TabId> = urls.iter().map(|url| browser.new_tab(cx, url)).collect();
    for tab in &made {
        browser.set_pin(cx, tab, Some(TabPin::TILE));
    }
    browser.redraw(cx);
    browser.settle_rows(cx);
    made
}

fn bounds_of(
    browser: &Browser,
    cx: &mut TestAppContext,
    prefix: &str,
    tab: &TabId,
) -> Bounds<Pixels> {
    browser
        .bounds(cx, selector(prefix, tab))
        .unwrap_or_else(|| panic!("{prefix} for {tab:?} is on screen"))
}

fn press_and_lift(visual: &mut VisualTestContext, from: Point<Pixels>) {
    visual.simulate_mouse_down(from, MouseButton::Left, gpui::Modifiers::none());
    visual.simulate_mouse_move(
        from + point(px(0.), px(-12.)),
        MouseButton::Left,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
}

fn release(visual: &mut VisualTestContext, at: Point<Pixels>) {
    visual.simulate_mouse_up(at, MouseButton::Left, gpui::Modifiers::none());
    visual.run_until_parked();
}

fn grid(browser: &Browser, visual: &mut VisualTestContext) -> Bounds<Pixels> {
    visual.run_until_parked();
    tiles(browser)
        .iter()
        .filter_map(|t| visual.debug_bounds(selector("tile", t)))
        .reduce(|a, b| a.union(&b))
        .expect("the pinned tiles")
}

#[gpui::test]
fn a_row_dropped_before_the_first_tile_pins_it_first(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pinned = docked(&browser, cx, &["https://one.test/", "https://two.test/"]);
    let tab = browser.new_tab(cx, "https://row.test/");
    browser.settle_rows(cx);
    let row = bounds_of(&browser, cx, "tab-row", &tab);
    let first = bounds_of(&browser, cx, "tile", &pinned[0]);
    let at = point(first.origin.x + px(3.), first.center().y);
    let mut visual = browser.visual(cx);
    press_and_lift(&mut visual, row.center());
    hover(&mut visual, at);
    let spot = crate::sidebar::drag::with_drag(browser.window.as_str(), |s| s.aim.spot.clone());
    assert_eq!(spot, Some(crate::sidebar::drag::DropSpot::Tile(0)));
    release(&mut visual, at);
    assert_eq!(pin_of(&browser, &tab), Some(TabPin::TILE));
    assert_eq!(
        tiles(&browser),
        vec![tab, pinned[0].clone(), pinned[1].clone()]
    );
}

#[gpui::test]
fn pin_drops_keep_the_original_tab_in_its_own_window(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let favorite = docked(
        &browser,
        cx,
        &[
            "https://app1.test/",
            "https://app2.test/",
            "https://app3.test/",
            "https://app4.test/",
            "https://app5.test/",
        ],
    )[0]
    .clone();
    let pinned = browser.new_tab(cx, "https://inbox.test/");
    browser.set_pin(cx, &pinned, Some(TabPin::Row));
    for n in 0..3 {
        let members = [
            browser.new_tab(cx, &format!("https://folder{n}.test/one")),
            browser.new_tab(cx, &format!("https://folder{n}.test/two")),
        ];
        browser.group_tabs(cx, members.to_vec(), format!("Folder {n}"), true);
        let group = browser
            .state()
            .group_of(members[0].as_str())
            .unwrap()
            .id
            .clone();
        browser.act(
            cx,
            Action::UpdateGroup {
                group,
                patch: ardia_state::actions::GroupPatch {
                    collapsed: Some(true),
                    ..Default::default()
                },
            },
        );
    }
    let first = browser.new_tab(cx, "https://landing.test/one");
    let second = browser.new_tab(cx, "https://landing.test/two");
    let third = browser.new_tab(cx, "https://landing.test/three");
    let fourth = browser.new_tab(cx, "https://landing.test/four");
    let mut other_window = None;
    for (tab, pin, with_other_window) in [
        (first, TabPin::Row, false),
        (second, TabPin::TILE, false),
        (third, TabPin::Row, true),
        (fourth, TabPin::TILE, true),
    ] {
        if with_other_window && other_window.is_none() {
            other_window = Some(
                browser
                    .host
                    .open_window(
                        ardia_state::windows::WindowKind::Main,
                        Some("https://other.test/"),
                    )
                    .expect("second window"),
            );
        }
        browser.activate_tab(cx, &tab);
        browser.redraw(cx);
        browser.settle_rows(cx);

        let from = bounds_of(&browser, cx, "tab-row", &tab).center();
        let at = if pin.is_tile() {
            let first_tile = bounds_of(&browser, cx, "tile", &favorite);
            point(first_tile.left() + px(3.), first_tile.center().y)
        } else {
            point(
                from.x,
                bounds_of(&browser, cx, "tab-row", &first_regular(&browser)).top() - px(8.),
            )
        };
        if let Some(other) = &other_window {
            use crate::sidebar::strip_drag;
            strip_drag::with(|drag| {
                let rect = drag.windows[&browser.window];
                drag.windows.insert(other.clone(), rect);
            });
        }
        let mut visual = browser.visual(cx);
        press_and_lift(&mut visual, from);
        hover(&mut visual, at);
        let covered_preview = other_window.as_ref().and_then(|window| {
            crate::sidebar::strip_drag::incoming(window, &browser.state().focus_order)
        });
        release(&mut visual, at);
        let state = browser.state();
        let dropped = state.tab(tab.as_str()).expect("released tab still exists");
        assert_eq!(dropped.window_id, browser.window);
        assert_eq!(dropped.pin.as_ref(), Some(&pin));
        assert_eq!(covered_preview, None);
        assert!(state.group_of(tab.as_str()).is_none());
        assert_eq!(browser.active(), tab);
        assert_eq!(state.windows.len(), if with_other_window { 2 } else { 1 });
        browser.settle_rows(cx);
        bounds_of(
            &browser,
            cx,
            if pin.is_tile() { "tile" } else { "tab-row" },
            &tab,
        );
    }
    crate::sidebar::strip_drag::forget_window(&other_window.expect("tested two windows"));
}

fn first_regular(browser: &Browser) -> TabId {
    let state = browser.state();
    state.windows[&browser.window]
        .tab_ids
        .iter()
        .find(|tab| !state.in_pinned_container(tab.as_str()))
        .expect("a regular tab")
        .clone()
}

#[gpui::test]
fn a_row_dropped_after_the_last_tile_pins_it_last(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pinned = docked(&browser, cx, &["https://one.test/", "https://two.test/"]);
    let tab = browser.new_tab(cx, "https://row.test/");
    browser.settle_rows(cx);
    let row = bounds_of(&browser, cx, "tab-row", &tab);
    let mut visual = browser.visual(cx);
    let area = grid(&browser, &mut visual);
    let at = point(area.right() - px(3.), area.center().y);
    press_and_lift(&mut visual, row.center());
    hover(&mut visual, at);
    release(&mut visual, at);
    assert_eq!(pin_of(&browser, &tab), Some(TabPin::TILE));
    assert_eq!(
        tiles(&browser),
        vec![pinned[0].clone(), pinned[1].clone(), tab]
    );
}

#[gpui::test]
fn a_row_dropped_between_two_tiles_lands_between_them(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let pinned = docked(&browser, cx, &["https://one.test/", "https://two.test/"]);
    let tab = browser.new_tab(cx, "https://row.test/");
    browser.settle_rows(cx);
    let row = bounds_of(&browser, cx, "tab-row", &tab);
    let mut visual = browser.visual(cx);
    press_and_lift(&mut visual, row.center());
    let area = grid(&browser, &mut visual);
    hover(&mut visual, point(area.right() - px(3.), area.center().y));
    settle_motion(&mut visual);
    let second = visual
        .debug_bounds(selector("tile", &pinned[1]))
        .expect("the second tile");
    let at = point(second.origin.x + px(2.), second.center().y);
    hover(&mut visual, at);
    release(&mut visual, at);
    assert_eq!(
        tiles(&browser),
        vec![pinned[0].clone(), tab, pinned[1].clone()]
    );
}

struct HeldOnTile {
    browser: Browser,
    pinned: Vec<TabId>,
    tab: TabId,
}

impl HeldOnTile {
    fn folder_of(&self, t: &TabId) -> Option<String> {
        pin_of(&self.browser, t).and_then(|p| p.folder().map(|f| f.id.clone()))
    }
}

fn hold_a_row_on_a_tile(
    cx: &mut TestAppContext,
    motion: Duration,
    executor: Duration,
) -> HeldOnTile {
    let browser = Browser::open(cx);
    let pinned = docked(&browser, cx, &["https://one.test/", "https://two.test/"]);
    let tab = browser.new_tab(cx, "https://row.test/");
    browser.settle_rows(cx);
    let row = bounds_of(&browser, cx, "tab-row", &tab);
    let mut visual = browser.visual(cx);
    press_and_lift(&mut visual, row.center());
    let area = grid(&browser, &mut visual);
    hover(&mut visual, point(area.right() - px(3.), area.center().y));
    let first = visual
        .debug_bounds(selector("tile", &pinned[0]))
        .expect("the first tile");
    hover(&mut visual, first.center());
    crate::sidebar::motion_clock::advance(motion);
    visual.executor().advance_clock(executor);
    visual.run_until_parked();
    hover(&mut visual, first.center() + point(px(1.), px(0.)));
    release(&mut visual, first.center() + point(px(1.), px(0.)));
    HeldOnTile {
        browser,
        pinned,
        tab,
    }
}

#[gpui::test]
fn a_row_held_on_a_tile_makes_a_folder_with_it(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let hold = Duration::from_millis(crate::sidebar::drag::FOLDER_HOLD_DEBOUNCE_MS);
    let held = hold_a_row_on_a_tile(cx, hold, hold);
    assert!(
        held.folder_of(&held.tab).is_some(),
        "the dropped tab is in a folder: {:?}",
        pin_of(&held.browser, &held.tab)
    );
    assert_eq!(held.folder_of(&held.tab), held.folder_of(&held.pinned[0]));
    assert_eq!(held.folder_of(&held.pinned[1]), None);
}

#[gpui::test]
fn the_folder_hold_waits_for_the_motion_clock_not_the_executor(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let hold = Duration::from_millis(crate::sidebar::drag::FOLDER_HOLD_DEBOUNCE_MS);
    let held = hold_a_row_on_a_tile(cx, hold - Duration::from_millis(1), hold * 3);
    assert_eq!(
        held.folder_of(&held.tab),
        None,
        "the executor passing the hold alone must not arm the folder while the motion clock is short of it: {:?}",
        pin_of(&held.browser, &held.tab)
    );
    assert!(
        tiles(&held.browser).contains(&held.tab),
        "the unarmed drop still pins the row as a tile"
    );
}

#[gpui::test]
fn a_grouped_row_dropped_on_the_tiles_pins_it_out_of_its_group(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pinned = docked(&browser, cx, &["https://one.test/"]);
    let g1 = browser.new_tab(cx, "https://g1.test/");
    let g2 = browser.new_tab(cx, "https://g2.test/");
    browser.create_group(cx, vec![g1.clone(), g2.clone()], "Work");
    browser.redraw(cx);
    browser.settle_rows(cx);
    let row = bounds_of(&browser, cx, "tab-row", &g2);
    let mut visual = browser.visual(cx);
    let area = grid(&browser, &mut visual);
    let at = point(area.right() - px(3.), area.center().y);
    press_and_lift(&mut visual, row.center());
    hover(&mut visual, at);
    release(&mut visual, at);
    assert_eq!(pin_of(&browser, &g2), Some(TabPin::TILE));
    assert_eq!(tiles(&browser), vec![pinned[0].clone(), g2.clone()]);
    assert!(browser.state().group_of(g2.as_str()).is_none());
    assert!(browser.state().group_of(g1.as_str()).is_some());
}

#[gpui::test]
fn a_split_row_dropped_on_the_tiles_is_not_pinned_as_tiles(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pinned = docked(&browser, cx, &["https://one.test/"]);
    let a = browser.new_tab(cx, "https://a.test/");
    let b = browser.new_tab(cx, "https://b.test/");
    browser.split_tabs(
        cx,
        vec![a.clone(), b.clone()],
        ardia_state::model::Orientation::Horizontal,
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
    let split = browser
        .state()
        .split_of(a.as_str())
        .expect("a split")
        .id
        .clone();
    let row = browser.drawn(
        cx,
        Box::leak(format!("split-row:{}", split.as_str()).into_boxed_str()),
    );
    let mut visual = browser.visual(cx);
    let area = grid(&browser, &mut visual);
    let at = point(area.right() - px(3.), area.center().y);
    press_and_lift(&mut visual, row.center());
    hover(&mut visual, at);
    let aimed = crate::sidebar::drag::with_drag(browser.window.as_str(), |s| {
        (s.aim.spot.clone(), s.aim.over_tiles)
    });
    assert!(
        !matches!(
            aimed.0,
            Some(
                crate::sidebar::drag::DropSpot::Tile(_)
                    | crate::sidebar::drag::DropSpot::Folder(..)
            )
        ) && !aimed.1,
        "a split row never aims at the tiles: {aimed:?}"
    );
    release(&mut visual, at);
    assert!(!pin_of(&browser, &a).is_some_and(|p| p.is_tile()));
    assert!(!pin_of(&browser, &b).is_some_and(|p| p.is_tile()));
    assert_eq!(tiles(&browser), pinned);
    assert!(browser.state().split_of(a.as_str()).is_some());
}

#[gpui::test]
fn a_full_tile_row_grows_a_new_row_for_the_dropped_tab(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let urls: Vec<String> = (0..12).map(|i| format!("https://t{i}.test/")).collect();
    let refs: Vec<&str> = urls.iter().map(String::as_str).collect();
    docked(&browser, cx, &refs);
    let tab = browser.new_tab(cx, "https://row.test/");
    browser.settle_rows(cx);
    let row = bounds_of(&browser, cx, "tab-row", &tab);
    let mut visual = browser.visual(cx);
    let before = grid(&browser, &mut visual);
    let columns = (0..12)
        .filter(|i| {
            let t = &tiles(&browser)[*i];
            visual
                .debug_bounds(selector("tile", t))
                .is_some_and(|b| (b.origin.y - before.origin.y).abs() < px(1.))
        })
        .count();
    assert!(
        12 % columns == 0,
        "every tile row is full: {columns} columns"
    );
    let last = tiles(&browser).last().cloned().expect("a last tile");
    press_and_lift(&mut visual, row.center());
    hover(
        &mut visual,
        point(before.right() - px(3.), before.bottom() - px(3.)),
    );
    let kept = visual
        .debug_bounds(selector("tile", &last))
        .expect("the last tile");
    assert!(
        kept.bottom() <= before.bottom() + px(1.),
        "pointing at the right half of the last tile keeps the gap after it, as the old app's pointed() does, so the last tile stays in its row: {kept:?}"
    );
    let at = point(kept.right() - px(3.), kept.center().y);
    hover(&mut visual, at);
    release(&mut visual, at);
    assert_eq!(pin_of(&browser, &tab), Some(TabPin::TILE));
    assert_eq!(tiles(&browser).last(), Some(&tab));
    let landed = visual
        .debug_bounds(selector("tile", &tab))
        .expect("the dropped tile");
    assert!(
        landed.origin.y >= before.bottom(),
        "the dropped tab opens a new row under the full one: {landed:?}"
    );
}

#[gpui::test]
fn the_pressed_row_becomes_active_and_stays_active_as_a_tile(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pinned = docked(&browser, cx, &["https://one.test/"]);
    let tab = browser.new_tab(cx, "https://row.test/");
    let active = browser.new_tab(cx, "https://active.test/");
    browser.activate_tab(cx, &active);
    browser.settle_rows(cx);
    let row = bounds_of(&browser, cx, "tab-row", &tab);
    let mut visual = browser.visual(cx);
    let area = grid(&browser, &mut visual);
    let at = point(area.right() - px(3.), area.center().y);
    press_and_lift(&mut visual, row.center());
    hover(&mut visual, at);
    release(&mut visual, at);
    assert_eq!(tiles(&browser), vec![pinned[0].clone(), tab.clone()]);
    assert_eq!(
        browser.active(),
        tab,
        "a plain press switches to the row, as the old app does"
    );
    browser.activate_tab(cx, &active);
    browser.settle_rows(cx);
    let row = bounds_of(&browser, cx, "tab-row", &active);
    let mut visual = browser.visual(cx);
    let area = grid(&browser, &mut visual);
    let at = point(area.right() - px(3.), area.center().y);
    press_and_lift(&mut visual, row.center());
    hover(&mut visual, at);
    release(&mut visual, at);
    assert_eq!(pin_of(&browser, &active), Some(TabPin::TILE));
    assert_eq!(
        browser.active(),
        active,
        "the dragged active tab stays active as a tile"
    );
}

#[gpui::test]
fn a_split_row_released_on_a_tile_spot_still_pins_nothing(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pinned = docked(&browser, cx, &["https://one.test/"]);
    let a = browser.new_tab(cx, "https://a.test/");
    let b = browser.new_tab(cx, "https://b.test/");
    browser.split_tabs(
        cx,
        vec![a.clone(), b.clone()],
        ardia_state::model::Orientation::Horizontal,
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
    let split = browser
        .state()
        .split_of(a.as_str())
        .expect("a split")
        .id
        .clone();
    let row = browser.drawn(
        cx,
        Box::leak(format!("split-row:{}", split.as_str()).into_boxed_str()),
    );
    let mut visual = browser.visual(cx);
    let area = grid(&browser, &mut visual);
    let at = point(area.right() - px(3.), area.center().y);
    press_and_lift(&mut visual, row.center());
    hover(&mut visual, at);
    crate::sidebar::drag::with_drag(browser.window.as_str(), |s| {
        s.aim.spot = Some(crate::sidebar::drag::DropSpot::Tile(1));
        s.aim.over_tiles = true;
    });
    release(&mut visual, at);
    assert!(!pin_of(&browser, &a).is_some_and(|p| p.is_tile()));
    assert!(!pin_of(&browser, &b).is_some_and(|p| p.is_tile()));
    assert_eq!(tiles(&browser), pinned);
}

fn pinned_rows_scene(browser: &Browser, cx: &mut TestAppContext) -> (Vec<TabId>, TabId) {
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("addressBar", "toolbar"),
    );
    let pinned: Vec<TabId> = ["https://p1.test/", "https://p2.test/"]
        .iter()
        .map(|url| browser.new_tab(cx, url))
        .collect();
    for tab in &pinned {
        browser.set_pin(cx, tab, Some(TabPin::Row));
    }
    browser.new_tab(cx, "https://a.test/");
    let tab = browser.new_tab(cx, "https://row.test/");
    browser.redraw(cx);
    browser.settle_rows(cx);
    (pinned, tab)
}

fn pinned_rows(browser: &Browser) -> Vec<TabId> {
    let state = browser.state();
    state
        .window(browser.window.as_str())
        .map(|w| {
            w.tab_ids
                .iter()
                .filter(|id| {
                    state
                        .tab(id.as_str())
                        .and_then(|t| t.pin.as_ref())
                        .is_some_and(TabPin::is_row)
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

fn drag_row_to(
    browser: &Browser,
    cx: &mut TestAppContext,
    tab: &TabId,
    aim: impl Fn(&mut VisualTestContext) -> Point<Pixels>,
) {
    let row = bounds_of(browser, cx, "tab-row", tab);
    let mut visual = browser.visual(cx);
    press_and_lift(&mut visual, row.center());
    let at = aim(&mut visual);
    hover(&mut visual, at);
    let at = aim(&mut visual);
    hover(&mut visual, at);
    release(&mut visual, at);
}

#[gpui::test]
fn a_row_dropped_at_the_top_of_the_pinned_rows_is_pinned_first(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (pinned, tab) = pinned_rows_scene(&browser, cx);
    let first = pinned[0].clone();
    drag_row_to(&browser, cx, &tab, |v| {
        let b = v.debug_bounds(selector("tab-row", &first)).expect("p1");
        point(b.center().x, b.origin.y + px(4.))
    });
    assert_eq!(pin_of(&browser, &tab), Some(TabPin::Row));
    assert_eq!(
        pinned_rows(&browser),
        vec![tab, pinned[0].clone(), pinned[1].clone()]
    );
}

#[gpui::test]
fn a_row_dropped_between_pinned_rows_is_pinned_between_them(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (pinned, tab) = pinned_rows_scene(&browser, cx);
    let second = pinned[1].clone();
    drag_row_to(&browser, cx, &tab, |v| {
        let b = v.debug_bounds(selector("tab-row", &second)).expect("p2");
        point(b.center().x, b.origin.y + px(4.))
    });
    assert_eq!(pin_of(&browser, &tab), Some(TabPin::Row));
    assert_eq!(
        pinned_rows(&browser),
        vec![pinned[0].clone(), tab, pinned[1].clone()]
    );
}

#[gpui::test]
fn a_row_dropped_at_the_end_of_the_pinned_rows_is_pinned_last(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (pinned, tab) = pinned_rows_scene(&browser, cx);
    let second = pinned[1].clone();
    drag_row_to(&browser, cx, &tab, |v| {
        let b = v.debug_bounds(selector("tab-row", &second)).expect("p2");
        point(b.center().x, b.bottom() - px(4.))
    });
    assert_eq!(pin_of(&browser, &tab), Some(TabPin::Row));
    assert_eq!(
        pinned_rows(&browser),
        vec![pinned[0].clone(), pinned[1].clone(), tab]
    );
}

#[gpui::test]
fn a_row_dropped_into_the_list_under_the_pinned_rows_stays_unpinned(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (pinned, tab) = pinned_rows_scene(&browser, cx);
    let first_unpinned = browser
        .state()
        .window(browser.window.as_str())
        .and_then(|w| {
            w.tab_ids
                .iter()
                .find(|id| {
                    browser
                        .state()
                        .tab(id.as_str())
                        .is_some_and(|t| t.pin.is_none())
                })
                .cloned()
        })
        .expect("an unpinned row");
    let list_row = bounds_of(&browser, cx, "tab-row", &first_unpinned);
    let at = point(list_row.center().x, list_row.bottom() - px(4.));
    drag_row_to(&browser, cx, &tab, |_| at);
    assert_eq!(pin_of(&browser, &tab), None);
    assert_eq!(pinned_rows(&browser), pinned);
}

#[gpui::test]
fn a_row_dropped_on_the_bookmarks_bar_bookmarks_it_and_pins_nothing(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (pinned, tab) = pinned_rows_scene(&browser, cx);
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("bookmarksBar", "always"),
    );
    let profile = browser
        .state()
        .tab(tab.as_str())
        .expect("tab")
        .profile_id
        .clone();
    crate::pages::bookmarks::edits::add_url_to_bar(
        crate::UiHost::store(&*browser.host),
        &profile,
        "Alpha",
        "https://alpha.example/",
    )
    .expect("a bar bookmark");
    browser.redraw(cx);
    browser.settle_rows(cx);
    drag_row_to(&browser, cx, &tab, |v| {
        let bar = v.debug_bounds("bookmarks-bar").expect("the bookmarks bar");
        point(bar.right() - px(30.), bar.center().y)
    });
    let state = browser.state();
    let tree = state.bookmarks_of(&profile).expect("bookmarks");
    let urls: Vec<String> = tree
        .children(tree.bar().as_str())
        .iter()
        .filter_map(|id| match tree.get(id.as_str()) {
            Some(ardia_state::bookmarks::BookmarkNode::Url { url, .. }) => Some(url.clone()),
            _ => None,
        })
        .collect();
    assert!(
        urls.iter().any(|u| u == "https://row.test/"),
        "the tab is bookmarked on the bar: {urls:?}"
    );
    assert_eq!(pin_of(&browser, &tab), None);
    assert_eq!(pinned_rows(&browser), pinned);
    assert!(
        crate::sidebar::drag::live_drag(browser.window.as_str()).is_none(),
        "the sidebar drag ends"
    );
    browser.settle_rows(cx);
    assert!(
        browser.bounds(cx, selector("tab-row", &tab)).is_some(),
        "the row is back in the list"
    );
}

#[gpui::test]
fn a_split_row_dropped_on_the_bookmarks_bar_bookmarks_every_pane(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new()
            .set("addressBar", "toolbar")
            .set("bookmarksBar", "always"),
    );
    let a = browser.new_tab(cx, "https://left.test/");
    let b = browser.new_tab(cx, "https://right.test/");
    let profile = browser
        .state()
        .tab(a.as_str())
        .expect("tab")
        .profile_id
        .clone();
    crate::pages::bookmarks::edits::add_url_to_bar(
        crate::UiHost::store(&*browser.host),
        &profile,
        "Alpha",
        "https://alpha.example/",
    )
    .expect("a bar bookmark");
    browser.split_tabs(
        cx,
        vec![a.clone(), b],
        ardia_state::model::Orientation::Horizontal,
    );
    browser.new_tab(cx, "https://elsewhere.test/");
    browser.redraw(cx);
    browser.settle_rows(cx);
    let split = browser
        .state()
        .split_of(a.as_str())
        .expect("a split")
        .id
        .clone();
    let row = browser.drawn(
        cx,
        Box::leak(format!("split-row:{}", split.as_str()).into_boxed_str()),
    );
    let mut visual = browser.visual(cx);
    press_and_lift(&mut visual, row.center());
    let aim = |v: &mut VisualTestContext| {
        let bar = v.debug_bounds("bookmarks-bar").expect("the bookmarks bar");
        point(bar.right() - px(30.), bar.center().y)
    };
    let at = aim(&mut visual);
    hover(&mut visual, at);
    let at = aim(&mut visual);
    hover(&mut visual, at);
    release(&mut visual, at);
    let state = browser.state();
    let tree = state.bookmarks_of(&profile).expect("bookmarks");
    let urls: Vec<String> = tree
        .children(tree.bar().as_str())
        .iter()
        .filter_map(|id| match tree.get(id.as_str()) {
            Some(ardia_state::bookmarks::BookmarkNode::Url { url, .. }) => Some(url.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        urls,
        [
            "https://alpha.example/",
            "https://left.test/",
            "https://right.test/"
        ],
        "both panes are bookmarked in order"
    );
}

#[gpui::test]
fn a_row_dragged_straight_to_the_right_edge_of_a_middle_tile_lands_after_it(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let pinned = docked(
        &browser,
        cx,
        &[
            "https://one.test/",
            "https://two.test/",
            "https://three.test/",
        ],
    );
    let tab = browser.new_tab(cx, "https://row.test/");
    browser.settle_rows(cx);
    let row = bounds_of(&browser, cx, "tab-row", &tab);
    let second = bounds_of(&browser, cx, "tile", &pinned[1]);
    let target = point(second.right() - px(1.), second.center().y);
    let mut visual = browser.visual(cx);
    press_and_lift(&mut visual, row.center());
    let from = row.center() + point(px(0.), px(-12.));
    for step in 1..=20 {
        let at = from + (target - from) * (step as f32 / 20.0);
        visual.simulate_mouse_move(at, MouseButton::Left, gpui::Modifiers::none());
        visual.run_until_parked();
    }
    hover(&mut visual, target);
    release(&mut visual, target);
    assert_eq!(
        tiles(&browser),
        vec![pinned[0].clone(), pinned[1].clone(), tab, pinned[2].clone()],
        "the old app's grid grows by the dragged tile and the pointer's slot in that grid is where it lands"
    );
}
