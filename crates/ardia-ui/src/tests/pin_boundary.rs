use ardia_state::model::TabPin;
use ardia_state::{GroupId, TabId};
use gpui::{Bounds, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px};

use super::support::{Browser, hover, order, pin_of, tab_selector as selector};

fn pinned_rows(browser: &Browser) -> Vec<TabId> {
    order(browser)
        .into_iter()
        .filter(|id| pin_of(browser, id).is_some_and(|p| p.is_row()))
        .collect()
}

fn unpinned(browser: &Browser) -> Vec<TabId> {
    let state = browser.state();
    let members = ardia_state::groups::pinned_group_members(&state.groups);
    order(browser)
        .into_iter()
        .filter(|id| pin_of(browser, id).is_none() && !members.contains(id))
        .collect()
}

fn toolbar(browser: &Browser, cx: &mut TestAppContext) {
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("addressBar", "toolbar"),
    );
}

fn scene(browser: &Browser, cx: &mut TestAppContext, pinned: usize) -> (Vec<TabId>, TabId) {
    toolbar(browser, cx);
    let rows: Vec<TabId> = (0..pinned)
        .map(|i| browser.new_tab(cx, &format!("https://p{i}.test/")))
        .collect();
    for tab in &rows {
        browser.set_pin(cx, tab, Some(TabPin::Row));
    }
    browser.new_tab(cx, "https://a.test/");
    browser.new_tab(cx, "https://b.test/");
    let tab = browser.new_tab(cx, "https://row.test/");
    browser.redraw(cx);
    browser.settle_rows(cx);
    (rows, tab)
}

fn line(browser: &Browser, cx: &mut TestAppContext) -> Bounds<Pixels> {
    browser.drawn(cx, "clear-divider")
}

fn lift(visual: &mut VisualTestContext, from: Point<Pixels>) {
    visual.simulate_mouse_down(from, MouseButton::Left, gpui::Modifiers::none());
    visual.simulate_mouse_move(
        from + point(px(0.), px(-12.)),
        MouseButton::Left,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
}

fn pins_a_row(browser: &Browser) -> bool {
    let spot = crate::sidebar::drag::with_drag(browser.window.as_str(), |s| s.aim.spot.clone());
    match spot {
        Some(crate::sidebar::drag::DropSpot::BeforeRow(t))
        | Some(crate::sidebar::drag::DropSpot::AfterRow(t)) => {
            pin_of(browser, &t).is_some_and(|p| p.is_row())
        }
        Some(other) => format!("{other:?}") == "PinnedEnd",
        None => false,
    }
}

fn sweep(
    browser: &Browser,
    cx: &mut TestAppContext,
    from: Point<Pixels>,
    path: &[Point<Pixels>],
) -> Vec<bool> {
    let mut visual = browser.visual(cx);
    lift(&mut visual, from);
    let mut seen = Vec::new();
    for at in path {
        hover(&mut visual, *at);
        seen.push(pins_a_row(browser));
    }
    let last = *path.last().expect("a path");
    visual.simulate_mouse_up(last, MouseButton::Left, gpui::Modifiers::none());
    visual.run_until_parked();
    seen
}

fn drag_row(browser: &Browser, cx: &mut TestAppContext, tab: &TabId, path: &[Point<Pixels>]) {
    let from = browser.drawn(cx, selector("tab-row", tab)).center();
    sweep(browser, cx, from, path);
}

fn at_y(line: Bounds<Pixels>, y: Pixels) -> Point<Pixels> {
    point(line.center().x, y)
}

fn dropped_by_the_line(cx: &mut TestAppContext, dy: f32) -> (Browser, TabId) {
    let browser = Browser::open(cx);
    let (_, tab) = scene(&browser, cx, 0);
    let line = line(&browser, cx);
    drag_row(&browser, cx, &tab, &[at_y(line, line.center().y + px(dy))]);
    (browser, tab)
}

fn pinned_alone(cx: &mut TestAppContext, dy: f32) {
    let (browser, tab) = dropped_by_the_line(cx, dy);
    assert_eq!(
        pin_of(&browser, &tab),
        Some(TabPin::Row),
        "{dy} pt from the line"
    );
    assert_eq!(pinned_rows(&browser), vec![tab]);
}

#[gpui::test]
fn an_empty_pinned_section_pins_a_row_dropped_five_points_above_the_line(cx: &mut TestAppContext) {
    pinned_alone(cx, -5.);
}

#[gpui::test]
fn an_empty_pinned_section_pins_a_row_dropped_two_points_above_the_line(cx: &mut TestAppContext) {
    pinned_alone(cx, -2.);
}

#[gpui::test]
fn an_empty_pinned_section_pins_a_row_dropped_on_the_line(cx: &mut TestAppContext) {
    pinned_alone(cx, 0.);
}

#[gpui::test]
fn an_empty_pinned_section_pins_a_row_dropped_one_point_under_the_line(cx: &mut TestAppContext) {
    pinned_alone(cx, 1.);
}

#[gpui::test]
fn an_empty_pinned_section_leaves_a_row_dropped_five_points_under_the_line_first_in_the_list(
    cx: &mut TestAppContext,
) {
    let (browser, tab) = dropped_by_the_line(cx, 5.);
    assert_eq!(pin_of(&browser, &tab), None);
    assert_eq!(pinned_rows(&browser), Vec::<TabId>::new());
    assert_eq!(unpinned(&browser).first(), Some(&tab));
}

#[gpui::test]
fn the_empty_top_apps_slot_takes_a_row_dropped_nine_points_above_the_line(cx: &mut TestAppContext) {
    let (browser, tab) = dropped_by_the_line(cx, -9.);
    assert_eq!(pin_of(&browser, &tab), Some(TabPin::TILE));
    assert_eq!(pinned_rows(&browser), Vec::<TabId>::new());
}

#[gpui::test]
fn an_empty_pinned_section_leaves_a_row_dropped_just_below_the_line_at_the_top_of_the_list(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let (_, tab) = scene(&browser, cx, 0);
    let line = line(&browser, cx);
    drag_row(&browser, cx, &tab, &[at_y(line, line.bottom() + px(1.))]);
    assert_eq!(pin_of(&browser, &tab), None);
    assert_eq!(pinned_rows(&browser), Vec::<TabId>::new());
    assert_eq!(unpinned(&browser).first(), Some(&tab));
}

#[gpui::test]
fn an_empty_pinned_section_under_top_apps_pins_a_row_dropped_on_the_line(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (_, tab) = scene(&browser, cx, 0);
    let tile = browser.new_tab(cx, "https://tile.test/");
    browser.set_pin(cx, &tile, Some(TabPin::TILE));
    browser.redraw(cx);
    browser.settle_rows(cx);
    let line = line(&browser, cx);
    drag_row(&browser, cx, &tab, &[line.center()]);
    assert_eq!(pin_of(&browser, &tab), Some(TabPin::Row));
    assert_eq!(pinned_rows(&browser), vec![tab]);
    assert_eq!(pin_of(&browser, &tile), Some(TabPin::TILE));
}

fn list_top_hysteresis(cx: &mut TestAppContext, pinned: usize) {
    let browser = Browser::open(cx);
    let (rows, tab) = scene(&browser, cx, pinned);
    let line = line(&browser, cx);
    let edge = line.bottom();
    let from = browser.drawn(cx, selector("tab-row", &tab)).center();
    let around: Vec<Point<Pixels>> = [8., 5., 1., -1., -5., -7., -5., 1., 5., 7.]
        .iter()
        .map(|dy| at_y(line, edge + px(*dy)))
        .collect();
    let seen = sweep(&browser, cx, from, &around);
    assert_eq!(
        seen,
        [
            false, false, false, false, false, true, true, true, true, false
        ],
        "tabs keep 6 pt of hysteresis over the list's top edge with {pinned} pinned rows"
    );
    assert_eq!(pin_of(&browser, &tab), None);
    assert_eq!(pinned_rows(&browser), rows);
    assert_eq!(unpinned(&browser).first(), Some(&tab));
}

#[gpui::test]
fn with_one_pinned_row_the_boundary_is_the_lists_top_edge_with_hysteresis(cx: &mut TestAppContext) {
    list_top_hysteresis(cx, 1);
}

#[gpui::test]
fn with_several_pinned_rows_the_boundary_is_the_lists_top_edge_with_hysteresis(
    cx: &mut TestAppContext,
) {
    list_top_hysteresis(cx, 3);
}

#[gpui::test]
fn with_an_empty_pinned_section_the_boundary_is_the_lists_top_edge_with_hysteresis(
    cx: &mut TestAppContext,
) {
    list_top_hysteresis(cx, 0);
}

fn released_at(
    cx: &mut TestAppContext,
    pinned: usize,
    from_pins: bool,
    dy: f32,
) -> (Browser, Vec<TabId>, TabId) {
    let browser = Browser::open(cx);
    let (rows, tab) = scene(&browser, cx, pinned);
    let line = line(&browser, cx);
    let mut path = Vec::new();
    if from_pins {
        let pins = rows.last().map_or(line.center().y - px(2.), |last| {
            browser.drawn(cx, selector("tab-row", last)).bottom() - px(3.)
        });
        path.push(at_y(line, pins));
    }
    path.push(at_y(line, line.bottom() + px(dy)));
    drag_row(&browser, cx, &tab, &path);
    (browser, rows, tab)
}

fn stays_in_the_list(cx: &mut TestAppContext, pinned: usize, from_pins: bool, dy: f32) {
    let (browser, rows, tab) = released_at(cx, pinned, from_pins, dy);
    assert_eq!(pin_of(&browser, &tab), None, "{pinned} pinned rows");
    assert_eq!(pinned_rows(&browser), rows);
    assert_eq!(unpinned(&browser).first(), Some(&tab));
}

fn pins_last(cx: &mut TestAppContext, pinned: usize, from_pins: bool, dy: f32) {
    let (browser, mut rows, tab) = released_at(cx, pinned, from_pins, dy);
    assert_eq!(
        pin_of(&browser, &tab),
        Some(TabPin::Row),
        "{pinned} pinned rows"
    );
    rows.push(tab);
    assert_eq!(pinned_rows(&browser), rows);
}

#[gpui::test]
fn one_pinned_row_up_from_the_list_five_points_over_the_edge_lands_in_the_list(
    cx: &mut TestAppContext,
) {
    stays_in_the_list(cx, 1, false, -5.);
}

#[gpui::test]
fn several_pinned_rows_up_from_the_list_five_points_over_the_edge_lands_in_the_list(
    cx: &mut TestAppContext,
) {
    stays_in_the_list(cx, 3, false, -5.);
}

#[gpui::test]
fn one_pinned_row_up_from_the_list_seven_points_over_the_edge_pins_it_last(
    cx: &mut TestAppContext,
) {
    pins_last(cx, 1, false, -7.);
}

#[gpui::test]
fn several_pinned_rows_up_from_the_list_seven_points_over_the_edge_pins_it_last(
    cx: &mut TestAppContext,
) {
    pins_last(cx, 3, false, -7.);
}

#[gpui::test]
fn one_pinned_row_down_from_the_pins_five_points_into_the_list_pins_it_last(
    cx: &mut TestAppContext,
) {
    pins_last(cx, 1, true, 5.);
}

#[gpui::test]
fn several_pinned_rows_down_from_the_pins_five_points_into_the_list_pins_it_last(
    cx: &mut TestAppContext,
) {
    pins_last(cx, 3, true, 5.);
}

#[gpui::test]
fn one_pinned_row_down_from_the_pins_seven_points_into_the_list_lands_first_in_the_list(
    cx: &mut TestAppContext,
) {
    stays_in_the_list(cx, 1, true, 7.);
}

#[gpui::test]
fn several_pinned_rows_down_from_the_pins_seven_points_into_the_list_lands_first_in_the_list(
    cx: &mut TestAppContext,
) {
    stays_in_the_list(cx, 3, true, 7.);
}

#[gpui::test]
fn an_empty_pinned_section_down_from_the_line_five_points_into_the_list_pins_it(
    cx: &mut TestAppContext,
) {
    pins_last(cx, 0, true, 5.);
}

fn group_scene(browser: &Browser, cx: &mut TestAppContext) -> GroupId {
    let (_, _) = scene(browser, cx, 1);
    let g1 = browser.new_tab(cx, "https://g1.test/");
    let g2 = browser.new_tab(cx, "https://g2.test/");
    browser.group_tabs(cx, vec![g1.clone(), g2], "G", false);
    browser.redraw(cx);
    browser.settle_rows(cx);
    browser
        .state()
        .group_of(g1.as_str())
        .expect("a group")
        .id
        .clone()
}

fn group_pinned(browser: &Browser, group: &GroupId) -> bool {
    browser.state().groups.get(group).is_some_and(|g| g.pinned)
}

fn group_released(cx: &mut TestAppContext, dy: f32) -> bool {
    let browser = Browser::open(cx);
    let group = group_scene(&browser, cx);
    let line = line(&browser, cx);
    let header = browser.drawn(cx, "group-header");
    sweep(
        &browser,
        cx,
        header.center(),
        &[at_y(line, line.bottom() + px(dy))],
    );
    group_pinned(&browser, &group)
}

#[gpui::test]
fn a_group_one_point_over_the_lists_top_edge_moves_into_the_pins(cx: &mut TestAppContext) {
    assert!(group_released(cx, -1.));
}

#[gpui::test]
fn a_group_one_point_under_the_lists_top_edge_stays_in_the_list(cx: &mut TestAppContext) {
    assert!(!group_released(cx, 1.));
}
