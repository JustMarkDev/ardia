use ardia_state::model::TabPin;
use ardia_state::{Action, GroupId, TabId};
use ardia_theme::layout::sidebar;
use gpui::{Modifiers, MouseButton, Pixels, Point, TestAppContext, point, px};

use super::support::{Browser, creep, order, pin_of, release, tab_row};
use crate::sidebar::drag::{DropSpot, with_drag};

fn at(order: &[TabId], tab: &TabId) -> usize {
    order
        .iter()
        .position(|t| t == tab)
        .unwrap_or_else(|| panic!("{tab:?} is listed in {order:?}"))
}

fn make_group(
    browser: &Browser,
    cx: &mut TestAppContext,
    tabs: &[&TabId],
    name: &str,
    pinned: bool,
    collapsed: bool,
) -> GroupId {
    browser.act(
        cx,
        Action::GroupTabs {
            tabs: tabs.iter().map(|t| (*t).clone()).collect(),
            name: name.into(),
            pinned,
        },
    );
    let group = browser
        .state()
        .groups
        .values()
        .find(|g| g.name == name)
        .map(|g| g.id.clone())
        .expect("the created group");
    if collapsed {
        browser.update_group(
            cx,
            &group,
            ardia_state::actions::GroupPatch {
                collapsed: Some(true),
                ..Default::default()
            },
        );
    }
    browser.redraw(cx);
    browser.settle_rows(cx);
    group
}

fn group_frame(browser: &Browser, group: &GroupId) -> (f32, f32, f32) {
    let key = crate::sidebar::drag_motion::group_row_key(group);
    crate::sidebar::list_motion::row_frames(browser.window.as_str())
        .into_iter()
        .find(|(id, ..)| *id == key)
        .map(|(_, top, left, width)| (top, left, width))
        .unwrap_or_else(|| panic!("group {group:?} frame is recorded"))
}

fn group_header_center(browser: &Browser, group: &GroupId) -> Point<Pixels> {
    let (top, left, width) = group_frame(browser, group);
    let scale = crate::scale::current();
    let y = top + (sidebar::GROUP_BORDER + sidebar::row_height() / 2.0) * scale;
    point(Pixels::from(left + width / 2.0), Pixels::from(y))
}

fn group_header_top(browser: &Browser, group: &GroupId) -> Point<Pixels> {
    let (top, left, width) = group_frame(browser, group);
    let scale = crate::scale::current();
    let y = top + (sidebar::GROUP_BORDER + 3.0) * scale;
    point(Pixels::from(left + width / 2.0), Pixels::from(y))
}

fn group_header_bottom(browser: &Browser, group: &GroupId) -> Point<Pixels> {
    let (top, left, width) = group_frame(browser, group);
    let scale = crate::scale::current();
    let y = top + (sidebar::GROUP_BORDER + sidebar::row_height() - 3.0) * scale;
    point(Pixels::from(left + width / 2.0), Pixels::from(y))
}

fn drag_to(
    browser: &Browser,
    cx: &mut TestAppContext,
    from: Point<Pixels>,
    to: Point<Pixels>,
) -> Option<DropSpot> {
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    let lift = if to.y < from.y {
        from + point(px(0.), px(-12.))
    } else {
        from + point(px(0.), px(12.))
    };
    visual.simulate_mouse_move(lift, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    creep(&mut visual, lift, to);
    for _ in 0..3 {
        visual.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
    }
    let aimed = with_drag(browser.window.as_str(), |s| s.aim.spot.clone());
    release(&mut visual, to);
    browser.redraw(cx);
    browser.settle_rows(cx);
    aimed
}

fn drag_to_drawn_header_bottom(
    browser: &Browser,
    cx: &mut TestAppContext,
    from: Point<Pixels>,
    near: Point<Pixels>,
) -> Option<DropSpot> {
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    let lift = from + point(px(0.), px(12.));
    visual.simulate_mouse_move(lift, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    creep(&mut visual, lift, near);
    for _ in 0..6 {
        visual.simulate_mouse_move(near, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(16));
    }
    let drawn = visual
        .debug_bounds("group-header")
        .expect("the folder header while dragging");
    let to = point(near.x, drawn.bottom() - px(3.0 * crate::scale::current()));
    creep(&mut visual, near, to);
    for _ in 0..3 {
        visual.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
    }
    let aimed = with_drag(browser.window.as_str(), |s| s.aim.spot.clone());
    release(&mut visual, to);
    browser.redraw(cx);
    browser.settle_rows(cx);
    aimed
}

#[gpui::test]
fn dragging_a_bottom_pinned_folder_above_a_collapsed_pinned_folder_keeps_it_pinned_at_top(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let t: Vec<TabId> = (0..6)
        .map(|i| browser.new_tab(cx, &format!("https://pf{i}.test/")))
        .collect();
    browser.activate_tab(cx, &t[5]);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let top_folder = make_group(&browser, cx, &[&t[0], &t[1]], "Top", true, true);
    let bottom_folder = make_group(&browser, cx, &[&t[2], &t[3]], "Bottom", true, true);
    let from = group_header_center(&browser, &bottom_folder);
    let target = group_header_top(&browser, &top_folder);
    let aimed = drag_to(&browser, cx, from, target);
    let state = browser.state();
    assert!(
        state.groups[&bottom_folder].pinned,
        "bottom folder stays pinned when dragged above top folder; aimed={aimed:?}"
    );
    assert_eq!(state.groups[&bottom_folder].parent_id, None);
    let ord = order(&browser);
    assert!(
        at(&ord, &t[2]) < at(&ord, &t[0]) && at(&ord, &t[3]) < at(&ord, &t[0]),
        "bottom folder moves ahead of top folder: {ord:?}"
    );
}

#[gpui::test]
fn dragging_an_expanded_bottom_pinned_folder_above_a_collapsed_pinned_folder_keeps_it_pinned(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let t: Vec<TabId> = (0..6)
        .map(|i| browser.new_tab(cx, &format!("https://epf{i}.test/")))
        .collect();
    browser.activate_tab(cx, &t[5]);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let top_folder = make_group(&browser, cx, &[&t[0], &t[1]], "Top", true, true);
    let bottom_folder = make_group(&browser, cx, &[&t[2], &t[3]], "Bottom", true, false);
    let from = group_header_center(&browser, &bottom_folder);
    let target = group_header_top(&browser, &top_folder);
    let aimed = drag_to(&browser, cx, from, target);
    let state = browser.state();
    assert!(
        state.groups[&bottom_folder].pinned,
        "expanded bottom folder stays pinned above top folder; aimed={aimed:?}"
    );
    assert_eq!(state.groups[&bottom_folder].parent_id, None);
    let ord = order(&browser);
    assert!(
        at(&ord, &t[2]) < at(&ord, &t[0]) && at(&ord, &t[3]) < at(&ord, &t[0]),
        "expanded bottom folder moves ahead of top folder: {ord:?}"
    );
}

#[gpui::test]
fn dragging_a_pinned_folder_between_two_collapsed_pinned_folders_reorders_without_unpinning(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let t: Vec<TabId> = (0..8)
        .map(|i| browser.new_tab(cx, &format!("https://mid{i}.test/")))
        .collect();
    browser.activate_tab(cx, &t[7]);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let first = make_group(&browser, cx, &[&t[0], &t[1]], "First", true, true);
    let second = make_group(&browser, cx, &[&t[2], &t[3]], "Second", true, true);
    let third = make_group(&browser, cx, &[&t[4], &t[5]], "Third", true, true);
    let from = group_header_center(&browser, &third);
    let target = group_header_top(&browser, &second);
    let aimed = drag_to(&browser, cx, from, target);
    let state = browser.state();
    assert!(
        state.groups[&third].pinned,
        "third folder stays pinned in the middle; aimed={aimed:?}"
    );
    assert_eq!(state.groups[&third].parent_id, None);
    let ord = order(&browser);
    assert!(
        at(&ord, &t[1]) < at(&ord, &t[4]) && at(&ord, &t[5]) < at(&ord, &t[2]),
        "third lands between first and second: {ord:?}"
    );
    let from_top = group_header_center(&browser, &first);
    let target_below = group_header_bottom(&browser, &third);
    let aimed_down = drag_to(&browser, cx, from_top, target_below);
    let state = browser.state();
    assert!(
        state.groups[&first].pinned,
        "first folder stays pinned when dragged downward between pinned folders; aimed={aimed_down:?}"
    );
    assert_eq!(state.groups[&first].parent_id, None);
    let ord = order(&browser);
    assert!(
        at(&ord, &t[5]) < at(&ord, &t[0]) && at(&ord, &t[1]) < at(&ord, &t[2]),
        "first lands between third and second: {ord:?}"
    );
}

#[gpui::test]
fn dragging_a_bottom_pinned_folder_above_a_pinned_tab_keeps_it_pinned_first(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let t: Vec<TabId> = (0..5)
        .map(|i| browser.new_tab(cx, &format!("https://pt{i}.test/")))
        .collect();
    browser.activate_tab(cx, &t[4]);
    browser.pin_tabs(cx, vec![t[0].clone()], Some(TabPin::Row));
    browser.redraw(cx);
    browser.settle_rows(cx);
    let folder = make_group(&browser, cx, &[&t[1], &t[2]], "Bottom", true, true);
    let from = group_header_center(&browser, &folder);
    let pinned_row = tab_row(&browser, cx, &t[0]);
    let target = point(pinned_row.center().x, pinned_row.top() + px(3.));
    let aimed = drag_to(&browser, cx, from, target);
    let state = browser.state();
    assert!(
        state.groups[&folder].pinned,
        "folder stays pinned above a pinned tab; aimed={aimed:?}"
    );
    assert_eq!(state.groups[&folder].parent_id, None);
    assert_eq!(pin_of(&browser, &t[0]), Some(TabPin::Row));
    let ord = order(&browser);
    assert!(
        at(&ord, &t[1]) < at(&ord, &t[0]) && at(&ord, &t[2]) < at(&ord, &t[0]),
        "folder lands ahead of the pinned tab: {ord:?}"
    );
}

#[gpui::test]
fn dragging_a_pinned_tab_between_collapsed_pinned_folders_keeps_it_pinned(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let t: Vec<TabId> = (0..7)
        .map(|i| browser.new_tab(cx, &format!("https://tab{i}.test/")))
        .collect();
    browser.activate_tab(cx, &t[6]);
    browser.pin_tabs(cx, vec![t[0].clone()], Some(TabPin::Row));
    browser.redraw(cx);
    browser.settle_rows(cx);
    let _first = make_group(&browser, cx, &[&t[1], &t[2]], "First", true, true);
    let second = make_group(&browser, cx, &[&t[3], &t[4]], "Second", true, true);
    let from = tab_row(&browser, cx, &t[0]).center();
    let target = group_header_top(&browser, &second);
    let aimed = drag_to(&browser, cx, from, target);
    assert_eq!(
        pin_of(&browser, &t[0]),
        Some(TabPin::Row),
        "pinned tab stays pinned when dropped above a collapsed pinned folder; aimed={aimed:?}"
    );
    assert_eq!(browser.state().group_of(t[0].as_str()), None);
    let ord = order(&browser);
    assert!(
        at(&ord, &t[2]) < at(&ord, &t[0]) && at(&ord, &t[0]) < at(&ord, &t[3]),
        "pinned tab lands between the two pinned folders: {ord:?}"
    );
}

#[gpui::test]
fn dragging_an_unpinned_tab_above_a_collapsed_pinned_folder_pins_it_before_the_folder(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let t: Vec<TabId> = (0..5)
        .map(|i| browser.new_tab(cx, &format!("https://up{i}.test/")))
        .collect();
    browser.activate_tab(cx, &t[4]);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let folder = make_group(&browser, cx, &[&t[0], &t[1]], "Pinned", true, true);
    let from = tab_row(&browser, cx, &t[3]).center();
    let target = group_header_top(&browser, &folder);
    let aimed = drag_to(&browser, cx, from, target);
    assert_eq!(
        pin_of(&browser, &t[3]),
        Some(TabPin::Row),
        "unpinned tab becomes a pinned row before the collapsed pinned folder; aimed={aimed:?}"
    );
    assert_eq!(browser.state().group_of(t[3].as_str()), None);
    let ord = order(&browser);
    assert!(
        at(&ord, &t[3]) < at(&ord, &t[0]),
        "pinned tab lands ahead of the folder: {ord:?}"
    );
}

#[gpui::test]
fn dragging_a_nested_pinned_folder_above_a_collapsed_sibling_keeps_it_pinned_in_parent(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let t: Vec<TabId> = (0..7)
        .map(|i| browser.new_tab(cx, &format!("https://nest{i}.test/")))
        .collect();
    browser.activate_tab(cx, &t[6]);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let outer = make_group(
        &browser,
        cx,
        &[&t[0], &t[1], &t[2], &t[3], &t[4]],
        "Outer",
        true,
        false,
    );
    let inner_a = make_group(&browser, cx, &[&t[0], &t[1]], "InnerA", true, true);
    let inner_b = make_group(&browser, cx, &[&t[2], &t[3]], "InnerB", true, true);
    assert_eq!(
        browser.state().groups[&inner_a].parent_id,
        Some(outer.clone())
    );
    assert_eq!(
        browser.state().groups[&inner_b].parent_id,
        Some(outer.clone())
    );
    let from = group_header_center(&browser, &inner_b);
    let target = group_header_top(&browser, &inner_a);
    let aimed = drag_to(&browser, cx, from, target);
    let state = browser.state();
    assert!(
        state.groups[&inner_b].pinned,
        "nested folder stays pinned; aimed={aimed:?}"
    );
    assert_eq!(
        state.groups[&inner_b].parent_id,
        Some(outer),
        "nested folder stays inside its parent"
    );
    let ord = order(&browser);
    assert!(
        at(&ord, &t[2]) < at(&ord, &t[0])
            && at(&ord, &t[3]) < at(&ord, &t[0])
            && at(&ord, &t[1]) < at(&ord, &t[4]),
        "inner_b moves before inner_a inside outer: {ord:?}"
    );
}

#[gpui::test]
fn dragging_a_pinned_split_row_above_a_collapsed_pinned_folder_keeps_it_pinned(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let t: Vec<TabId> = (0..6)
        .map(|i| browser.new_tab(cx, &format!("https://sp{i}.test/")))
        .collect();
    browser.activate_tab(cx, &t[5]);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let folder = make_group(&browser, cx, &[&t[0], &t[1]], "Pinned", true, true);
    browser.pin_tabs(cx, vec![t[2].clone(), t[3].clone()], Some(TabPin::Row));
    browser.split_tabs(
        cx,
        vec![t[2].clone(), t[3].clone()],
        ardia_state::model::Orientation::Horizontal,
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
    let split_id = browser
        .state()
        .split_of(t[2].as_str())
        .expect("a split")
        .id
        .clone();
    let split_sel: &'static str =
        Box::leak(format!("split-row:{}", split_id.as_str()).into_boxed_str());
    let from = browser.drawn(cx, split_sel).center();
    let target = group_header_top(&browser, &folder);
    let aimed = drag_to(&browser, cx, from, target);
    assert_eq!(
        pin_of(&browser, &t[2]),
        Some(TabPin::Row),
        "split pane 1 stays pinned; aimed={aimed:?}"
    );
    assert_eq!(
        pin_of(&browser, &t[3]),
        Some(TabPin::Row),
        "split pane 2 stays pinned; aimed={aimed:?}"
    );
    let ord = order(&browser);
    assert!(
        at(&ord, &t[2]) < at(&ord, &t[0]) && at(&ord, &t[3]) < at(&ord, &t[0]),
        "pinned split moves ahead of the collapsed pinned folder: {ord:?}"
    );
}

#[gpui::test]
fn dragging_a_folder_into_and_out_of_the_pinned_section_across_collapsed_folders_works(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let t: Vec<TabId> = (0..8)
        .map(|i| browser.new_tab(cx, &format!("https://io{i}.test/")))
        .collect();
    browser.activate_tab(cx, &t[7]);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let pinned_folder = make_group(&browser, cx, &[&t[0], &t[1]], "Pinned", true, true);
    let listed_first = make_group(&browser, cx, &[&t[2], &t[3]], "ListedA", false, true);
    let listed_second = make_group(&browser, cx, &[&t[4], &t[5]], "ListedB", false, true);
    let from_list = group_header_center(&browser, &listed_second);
    let into_pins = group_header_top(&browser, &pinned_folder);
    let aimed_in = drag_to(&browser, cx, from_list, into_pins);
    let state = browser.state();
    assert!(
        state.groups[&listed_second].pinned,
        "unpinned folder dragged above a collapsed pinned folder becomes pinned; aimed={aimed_in:?}"
    );
    let ord = order(&browser);
    assert!(
        at(&ord, &t[4]) < at(&ord, &t[0]),
        "newly pinned folder lands ahead of the existing pinned folder: {ord:?}"
    );
    let from_pins = group_header_center(&browser, &listed_second);
    let out_to_list = group_header_top(&browser, &listed_first);
    let aimed_out = drag_to(&browser, cx, from_pins, out_to_list);
    let state = browser.state();
    assert!(
        !state.groups[&listed_second].pinned,
        "pinned folder dragged above a collapsed unpinned folder unpins; aimed={aimed_out:?}"
    );
    let ord = order(&browser);
    assert!(
        at(&ord, &t[1]) < at(&ord, &t[4]) && at(&ord, &t[5]) < at(&ord, &t[2]),
        "unpinned folder lands right before the target unpinned folder: {ord:?}"
    );
}

fn make_tile_folder(browser: &Browser, cx: &mut TestAppContext, urls: &[&str]) -> Vec<TabId> {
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
    browser.redraw(cx);
    browser.settle_rows(cx);
    tabs
}

#[gpui::test]
fn dragging_a_tile_folder_above_a_collapsed_unpinned_folder_leaves_its_tabs_outside(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let initial = browser.active();
    let members = make_tile_folder(&browser, cx, &["https://tf0.test/", "https://tf1.test/"]);
    let t: Vec<TabId> = (0..3)
        .map(|i| browser.new_tab(cx, &format!("https://tfl{i}.test/")))
        .collect();
    browser.activate_tab(cx, &t[2]);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let folder = make_group(&browser, cx, &[&initial, &t[0]], "Collapsed", false, true);
    let from = browser.drawn(cx, "folder-tile").center();
    let target = group_header_center(&browser, &folder);
    let aimed = drag_to(&browser, cx, from, target);
    assert_eq!(
        aimed,
        Some(DropSpot::BeforeRow(
            crate::sidebar::drag_motion::group_row_key(&folder)
        )),
        "drag aims right before the collapsed unpinned folder"
    );
    let state = browser.state();
    for tab in &members {
        assert_eq!(
            pin_of(&browser, tab),
            None,
            "tile folder member unpins; aimed={aimed:?}"
        );
        assert_eq!(
            state.group_of(tab.as_str()).map(|g| g.id.clone()),
            None,
            "tile folder member stays outside the collapsed folder; aimed={aimed:?}"
        );
    }
    assert_eq!(
        state.groups[&folder].tab_ids,
        vec![initial.clone(), t[0].clone()],
        "collapsed folder members stay unchanged"
    );
    let ord = order(&browser);
    assert!(
        at(&ord, &members[0]) < at(&ord, &initial) && at(&ord, &members[1]) < at(&ord, &initial),
        "tile folder members land ahead of the collapsed folder: {ord:?}"
    );
}

#[gpui::test]
fn dragging_a_tile_folder_above_a_nested_collapsed_folder_places_its_tabs_in_the_parent(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let members = make_tile_folder(&browser, cx, &["https://ntf0.test/", "https://ntf1.test/"]);
    let t: Vec<TabId> = (0..5)
        .map(|i| browser.new_tab(cx, &format!("https://ntfl{i}.test/")))
        .collect();
    browser.activate_tab(cx, &t[4]);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let outer = make_group(&browser, cx, &[&t[0], &t[1], &t[2]], "Outer", false, false);
    let inner = make_group(&browser, cx, &[&t[0], &t[1]], "Inner", false, true);
    let from = browser.drawn(cx, "folder-tile").center();
    let target = group_header_bottom(&browser, &inner);
    let aimed = drag_to(&browser, cx, from, target);
    assert_eq!(
        aimed,
        Some(DropSpot::BeforeRow(
            crate::sidebar::drag_motion::group_row_key(&inner)
        )),
        "drag aims right before the nested collapsed folder"
    );
    let state = browser.state();
    for tab in &members {
        assert_eq!(
            pin_of(&browser, tab),
            None,
            "tile folder member unpins; aimed={aimed:?}"
        );
        assert_eq!(
            state.group_of(tab.as_str()).map(|g| g.id.clone()),
            Some(outer.clone()),
            "tile folder member lands in the outer parent, not the collapsed child; aimed={aimed:?}"
        );
    }
    assert_eq!(
        state.groups[&inner].tab_ids,
        vec![t[0].clone(), t[1].clone()],
        "collapsed inner folder stays unchanged"
    );
    let ord = order(&browser);
    assert!(
        at(&ord, &members[0]) < at(&ord, &t[0]) && at(&ord, &members[1]) < at(&ord, &t[0]),
        "tile folder members land before the nested collapsed folder: {ord:?}"
    );
}

#[gpui::test]
fn dragging_a_bottom_pinned_folder_to_top_edge_of_expanded_pinned_folder_reorders_above_it(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let t: Vec<TabId> = (0..6)
        .map(|i| browser.new_tab(cx, &format!("https://exp{i}.test/")))
        .collect();
    browser.activate_tab(cx, &t[5]);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let top_folder = make_group(&browser, cx, &[&t[0], &t[1]], "Top", true, false);
    let bottom_folder = make_group(&browser, cx, &[&t[2], &t[3]], "Bottom", true, false);
    let from = group_header_center(&browser, &bottom_folder);
    let target = group_header_top(&browser, &top_folder);
    let aimed = drag_to(&browser, cx, from, target);
    let state = browser.state();
    assert!(
        state.groups[&bottom_folder].pinned,
        "bottom folder stays pinned above expanded top folder; aimed={aimed:?}"
    );
    assert_eq!(
        state.groups[&bottom_folder].parent_id, None,
        "bottom folder reorders above expanded top folder instead of nesting; aimed={aimed:?}"
    );
    let ord = order(&browser);
    assert!(
        at(&ord, &t[2]) < at(&ord, &t[0]) && at(&ord, &t[3]) < at(&ord, &t[0]),
        "bottom folder lands ahead of expanded top folder: {ord:?}"
    );
}

#[gpui::test]
fn dragging_a_collapsed_pinned_folder_onto_expanded_folder_top_reorders_and_center_nests(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let t: Vec<TabId> = (0..6)
        .map(|i| browser.new_tab(cx, &format!("https://expc{i}.test/")))
        .collect();
    browser.activate_tab(cx, &t[5]);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let top_folder = make_group(&browser, cx, &[&t[0], &t[1]], "Top", true, false);
    let bottom_folder = make_group(&browser, cx, &[&t[2], &t[3]], "Bottom", true, true);
    let from = group_header_center(&browser, &bottom_folder);
    let target = group_header_top(&browser, &top_folder);
    let aimed = drag_to(&browser, cx, from, target);
    let state = browser.state();
    assert!(
        state.groups[&bottom_folder].pinned,
        "collapsed bottom folder stays pinned above expanded top folder; aimed={aimed:?}"
    );
    assert_eq!(
        state.groups[&bottom_folder].parent_id, None,
        "collapsed bottom folder reorders above expanded top folder; aimed={aimed:?}"
    );
    let ord = order(&browser);
    assert!(
        at(&ord, &t[2]) < at(&ord, &t[0]) && at(&ord, &t[3]) < at(&ord, &t[0]),
        "collapsed bottom folder lands ahead of expanded top folder: {ord:?}"
    );
    let from_top = group_header_center(&browser, &bottom_folder);
    let into_center = group_header_center(&browser, &top_folder);
    let aimed_nest = drag_to(&browser, cx, from_top, into_center);
    let state = browser.state();
    assert_eq!(
        state.groups[&bottom_folder].parent_id,
        Some(top_folder),
        "center of expanded header still nests; aimed={aimed_nest:?}"
    );
}

#[gpui::test]
fn dragging_an_unpinned_split_row_beside_a_collapsed_unpinned_folder_keeps_the_split_outside(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let t: Vec<TabId> = (0..6)
        .map(|i| browser.new_tab(cx, &format!("https://usp{i}.test/")))
        .collect();
    browser.activate_tab(cx, &t[5]);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let folder = make_group(&browser, cx, &[&t[0], &t[1]], "Collapsed", false, true);
    browser.split_tabs(
        cx,
        vec![t[2].clone(), t[3].clone()],
        ardia_state::model::Orientation::Horizontal,
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
    let split_id = browser
        .state()
        .split_of(t[2].as_str())
        .expect("an unpinned split")
        .id
        .clone();
    let split_sel: &'static str =
        Box::leak(format!("split-row:{}", split_id.as_str()).into_boxed_str());
    let from = browser.drawn(cx, split_sel).center();
    let target_above = group_header_top(&browser, &folder);
    let aimed_above = drag_to(&browser, cx, from, target_above);
    let state = browser.state();
    assert_eq!(
        state.split_of(t[2].as_str()).map(|s| s.id.clone()),
        Some(split_id.clone()),
        "pane 1 keeps split id above folder; aimed={aimed_above:?}"
    );
    assert_eq!(
        state.split_of(t[3].as_str()).map(|s| s.id.clone()),
        Some(split_id.clone()),
        "pane 2 keeps split id above folder; aimed={aimed_above:?}"
    );
    assert_eq!(pin_of(&browser, &t[2]), None);
    assert_eq!(pin_of(&browser, &t[3]), None);
    assert_eq!(state.group_of(t[2].as_str()), None);
    assert_eq!(state.group_of(t[3].as_str()), None);
    assert_eq!(
        state.groups[&folder].tab_ids,
        vec![t[0].clone(), t[1].clone()]
    );
    let ord = order(&browser);
    assert!(
        at(&ord, &t[2]) < at(&ord, &t[0]) && at(&ord, &t[3]) < at(&ord, &t[0]),
        "unpinned split lands ahead of collapsed unpinned folder: {ord:?}"
    );
    let from_above = browser.drawn(cx, split_sel).center();
    let target_below = group_header_bottom(&browser, &folder);
    let aimed_below = drag_to_drawn_header_bottom(&browser, cx, from_above, target_below);
    let state = browser.state();
    assert_eq!(
        state.split_of(t[2].as_str()).map(|s| s.id.clone()),
        Some(split_id.clone()),
        "pane 1 keeps split id below folder; aimed={aimed_below:?}"
    );
    assert_eq!(
        state.split_of(t[3].as_str()).map(|s| s.id.clone()),
        Some(split_id),
        "pane 2 keeps split id below folder; aimed={aimed_below:?}"
    );
    assert_eq!(pin_of(&browser, &t[2]), None);
    assert_eq!(pin_of(&browser, &t[3]), None);
    assert_eq!(state.group_of(t[2].as_str()), None);
    assert_eq!(state.group_of(t[3].as_str()), None);
    assert_eq!(
        state.groups[&folder].tab_ids,
        vec![t[0].clone(), t[1].clone()]
    );
    let ord = order(&browser);
    assert!(
        at(&ord, &t[1]) < at(&ord, &t[2]) && at(&ord, &t[1]) < at(&ord, &t[3]),
        "unpinned split lands after collapsed unpinned folder: {ord:?}"
    );
}

#[gpui::test]
fn dragging_a_tile_folder_to_lower_edge_of_collapsed_folder_with_active_tab_keeps_it_outside(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let initial = browser.active();
    let members = make_tile_folder(
        &browser,
        cx,
        &["https://actf0.test/", "https://actf1.test/"],
    );
    let t: Vec<TabId> = (0..3)
        .map(|i| browser.new_tab(cx, &format!("https://actl{i}.test/")))
        .collect();
    browser.activate_tab(cx, &initial);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let folder = make_group(
        &browser,
        cx,
        &[&initial, &t[0]],
        "CollapsedActive",
        false,
        true,
    );
    assert!(
        browser
            .bounds(cx, crate::tests::support::tab_row_selector(&initial))
            .is_some(),
        "active tab remains visible under collapsed folder"
    );
    let from = browser.drawn(cx, "folder-tile").center();
    let below = tab_row(&browser, cx, &t[2]).center();
    let lower_edge = group_header_bottom(&browser, &folder);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    let lift = from + point(px(0.), px(12.));
    visual.simulate_mouse_move(lift, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    creep(&mut visual, lift, below);
    creep(&mut visual, below, lower_edge);
    for _ in 0..3 {
        visual.simulate_mouse_move(lower_edge, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
    }
    let aimed = with_drag(browser.window.as_str(), |s| s.aim.spot.clone());
    release(&mut visual, lower_edge);
    browser.redraw(cx);
    browser.settle_rows(cx);
    assert_eq!(
        aimed,
        Some(DropSpot::AfterRow(
            crate::sidebar::drag_motion::group_row_key(&folder)
        )),
        "lower edge of collapsed header with visible active tab aims after the folder"
    );
    let state = browser.state();
    for tab in &members {
        assert_eq!(
            pin_of(&browser, tab),
            None,
            "tile folder member unpins; aimed={aimed:?}"
        );
        assert_eq!(
            state.group_of(tab.as_str()).map(|g| g.id.clone()),
            None,
            "tile folder member stays outside collapsed folder; aimed={aimed:?}"
        );
    }
    assert_eq!(
        state.groups[&folder].tab_ids,
        vec![initial.clone(), t[0].clone()],
        "collapsed folder stays unchanged"
    );
    let ord = order(&browser);
    assert!(
        at(&ord, &t[0]) < at(&ord, &members[0]) && at(&ord, &t[0]) < at(&ord, &members[1]),
        "tile folder members land after the collapsed folder: {ord:?}"
    );
}

#[gpui::test]
fn dragging_first_nested_folder_to_expanded_parent_top_edge_places_it_above_parent(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let t: Vec<TabId> = (0..5)
        .map(|i| browser.new_tab(cx, &format!("https://fnf{i}.test/")))
        .collect();
    browser.activate_tab(cx, &t[4]);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let outer = make_group(&browser, cx, &[&t[0], &t[1], &t[2]], "Outer", true, false);
    let inner = make_group(&browser, cx, &[&t[0], &t[1]], "Inner", true, true);
    assert_eq!(
        browser.state().groups[&inner].parent_id,
        Some(outer.clone())
    );
    let from = group_header_center(&browser, &inner);
    let target = group_header_top(&browser, &outer);
    let aimed = drag_to(&browser, cx, from, target);
    assert_eq!(
        aimed,
        Some(DropSpot::BeforeRow(
            crate::sidebar::drag_motion::group_row_key(&outer)
        )),
        "drag aims at the expanded parent's top edge"
    );
    let state = browser.state();
    assert!(state.groups[&inner].pinned, "moved folder stays pinned");
    assert_eq!(
        state.groups[&inner].parent_id, None,
        "moved folder leaves its parent"
    );
    assert_eq!(
        state.groups[&outer].tab_ids,
        vec![t[2].clone()],
        "parent keeps its remaining tab"
    );
    let ord = order(&browser);
    assert!(
        at(&ord, &t[0]) < at(&ord, &t[2]) && at(&ord, &t[1]) < at(&ord, &t[2]),
        "first nested folder lands above its parent, not below it: {ord:?}"
    );
}

#[gpui::test]
fn dragging_first_split_in_expanded_folder_to_folder_top_edge_places_it_above_folder(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let t: Vec<TabId> = (0..5)
        .map(|i| browser.new_tab(cx, &format!("https://fsp{i}.test/")))
        .collect();
    browser.activate_tab(cx, &t[4]);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let folder = make_group(
        &browser,
        cx,
        &[&t[0], &t[1], &t[2]],
        "Expanded",
        false,
        false,
    );
    browser.split_tabs(
        cx,
        vec![t[0].clone(), t[1].clone()],
        ardia_state::model::Orientation::Horizontal,
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
    let split_id = browser
        .state()
        .split_of(t[0].as_str())
        .expect("a split inside the expanded folder")
        .id
        .clone();
    let split_sel: &'static str =
        Box::leak(format!("split-row:{}", split_id.as_str()).into_boxed_str());
    let from = browser.drawn(cx, split_sel).center();
    let target = group_header_top(&browser, &folder);
    let aimed = drag_to(&browser, cx, from, target);
    assert_eq!(
        aimed,
        Some(DropSpot::BeforeRow(
            crate::sidebar::drag_motion::group_row_key(&folder)
        )),
        "drag aims at the expanded folder's top edge"
    );
    let state = browser.state();
    assert_eq!(
        state.split_of(t[0].as_str()).map(|s| s.id.clone()),
        Some(split_id.clone()),
        "pane 1 keeps its split id"
    );
    assert_eq!(
        state.split_of(t[1].as_str()).map(|s| s.id.clone()),
        Some(split_id),
        "pane 2 keeps its split id"
    );
    assert_eq!(pin_of(&browser, &t[0]), None);
    assert_eq!(pin_of(&browser, &t[1]), None);
    assert_eq!(state.group_of(t[0].as_str()), None);
    assert_eq!(state.group_of(t[1].as_str()), None);
    assert_eq!(
        state.groups[&folder].tab_ids,
        vec![t[2].clone()],
        "folder keeps its remaining tab"
    );
    let ord = order(&browser);
    assert!(
        at(&ord, &t[0]) < at(&ord, &t[2]) && at(&ord, &t[1]) < at(&ord, &t[2]),
        "first split lands above the expanded folder, not below it: {ord:?}"
    );
}
