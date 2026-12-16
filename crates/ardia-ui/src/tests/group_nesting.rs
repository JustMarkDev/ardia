use ardia_state::{Action, GroupId, TabId};
use gpui::{Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px};

use super::support::{Browser, SteppedClock};
use crate::sidebar::drag::{DropSpot, live_spot, with_drag};

fn row(tab: &TabId) -> &'static str {
    Box::leak(format!("tab-row:{tab}").into_boxed_str())
}

fn group(browser: &Browser, cx: &mut TestAppContext, tabs: &[&TabId], name: &str) -> GroupId {
    browser.act(
        cx,
        Action::GroupTabs {
            tabs: tabs.iter().map(|t| (*t).clone()).collect(),
            name: name.into(),
            pinned: false,
        },
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
    browser
        .state()
        .groups
        .values()
        .find(|g| g.name == name)
        .map(|g| g.id.clone())
        .expect("the group")
}

fn click(visual: &mut VisualTestContext, tab: &TabId, mods: Modifiers) {
    visual.run_until_parked();
    let at = visual
        .debug_bounds(row(tab))
        .unwrap_or_else(|| panic!("row {tab:?} is on screen"))
        .center();
    visual.simulate_mouse_down(at, MouseButton::Left, mods);
    visual.simulate_mouse_up(at, MouseButton::Left, mods);
    visual.run_until_parked();
}

#[gpui::test]
fn grouping_rows_picked_across_a_nested_group_nests_the_new_group(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let a = browser.new_tab(cx, "https://a.test/");
    let b = browser.new_tab(cx, "https://b.test/");
    let c = browser.new_tab(cx, "https://c.test/");
    browser.new_tab(cx, "https://d.test/");
    browser.settle_rows(cx);
    let work = group(&browser, cx, &[&a, &b, &c], "Work");
    let inner = group(&browser, cx, &[&a, &b], "Inner");
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    click(&mut visual, &b, Modifiers::none());
    click(&mut visual, &c, crate::keybindings::primary_modifiers());
    browser.run(cx, "newGroupWithTabs");
    browser.redraw(cx);
    browser.settle_rows(cx);
    let state = browser.state();
    let made = state.group_of(c.as_str()).expect("c is grouped").clone();
    assert_ne!(made.id, work);
    assert_eq!(made.parent_id.as_ref(), Some(&work), "it nests in Work");
    assert_eq!(made.tab_ids, vec![b.clone(), c.clone()]);
    assert_eq!(
        state.groups.get(&work).map(|g| g.tab_ids.clone()),
        Some(vec![a.clone(), b.clone(), c.clone()])
    );
    assert_eq!(
        state.groups.get(&inner).map(|g| g.tab_ids.clone()),
        Some(vec![a])
    );
}

fn fold(browser: &Browser, cx: &mut TestAppContext, group: &GroupId, collapsed: bool) {
    browser.act(
        cx,
        Action::UpdateGroup {
            group: group.clone(),
            patch: ardia_state::actions::GroupPatch {
                collapsed: Some(collapsed),
                ..Default::default()
            },
        },
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
    std::thread::sleep(std::time::Duration::from_millis(
        crate::sidebar::list_motion::SLIDE_MS + 60,
    ));
    browser.redraw(cx);
    browser.settle_rows(cx);
}

fn drag_to(visual: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        from + point(px(0.), px(12.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    for step in 1..=6 {
        let at = from + (to - from) * (step as f32 / 6.);
        visual.simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
    }
    visual.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
}

fn drag(visual: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    drag_to(visual, from, to);
    visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
}

fn nested_world(cx: &mut TestAppContext) -> (Browser, Vec<TabId>, GroupId, GroupId) {
    let browser = Browser::open(cx);
    let t: Vec<TabId> = (0..5)
        .map(|i| browser.new_tab(cx, &format!("https://n{i}.test/")))
        .collect();
    browser.settle_rows(cx);
    let work = group(&browser, cx, &[&t[0], &t[1], &t[2]], "Work");
    let inner = group(&browser, cx, &[&t[0], &t[1]], "Inner");
    (browser, t, work, inner)
}

#[gpui::test]
fn folding_a_parent_keeps_only_the_open_tab_from_its_child_group(cx: &mut TestAppContext) {
    let (browser, t, work, inner) = nested_world(cx);
    browser.act(cx, Action::ActivateTab { tab: t[1].clone() });
    browser.redraw(cx);
    fold(&browser, cx, &work, true);
    let state = browser.state();
    assert!(state.groups[&work].collapsed);
    assert!(!state.groups[&inner].collapsed);
    assert!(
        browser.bounds(cx, row(&t[1])).is_some(),
        "the open tab stays"
    );
    assert!(
        browser.bounds(cx, row(&t[0])).is_none(),
        "the open child group folds away with its other rows"
    );
    assert!(
        browser.bounds(cx, row(&t[2])).is_none(),
        "the parent's other rows fold away"
    );
    fold(&browser, cx, &work, false);
    assert!(browser.bounds(cx, row(&t[0])).is_some());
    assert!(browser.bounds(cx, row(&t[2])).is_some());
}

#[gpui::test]
fn a_loose_tab_dropped_between_a_nested_groups_rows_joins_it(cx: &mut TestAppContext) {
    let (browser, t, work, inner) = nested_world(cx);
    let a = browser.bounds(cx, row(&t[0])).expect("row a");
    let b = browser.bounds(cx, row(&t[1])).expect("row b");
    let e = browser.bounds(cx, row(&t[4])).expect("row e");
    let between = point(a.center().x, (a.origin.y + a.size.height + b.origin.y) / 2.);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    drag(&mut visual, e.center(), between);
    browser.settle_rows(cx);
    let state = browser.state();
    assert_eq!(
        state.group_of(t[4].as_str()).map(|g| g.id.clone()),
        Some(inner.clone()),
        "lands in the nested group"
    );
    assert_eq!(
        state.groups[&inner].tab_ids,
        vec![t[0].clone(), t[4].clone(), t[1].clone()]
    );
    assert_eq!(
        state.groups[&work].tab_ids,
        vec![t[0].clone(), t[4].clone(), t[1].clone(), t[2].clone()]
    );
}

#[gpui::test]
fn a_nested_header_dragged_below_the_list_leaves_its_parent(cx: &mut TestAppContext) {
    let (browser, t, work, inner) = nested_world(cx);
    let a = browser.bounds(cx, row(&t[0])).expect("row a");
    let last = browser.bounds(cx, row(&t[4])).expect("the last row");
    let header = point(a.center().x, a.origin.y - a.size.height / 2. - px(2.));
    let below = point(last.center().x, last.origin.y + last.size.height * 0.9);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    drag(&mut visual, header, below);
    browser.settle_rows(cx);
    let state = browser.state();
    let moved = &state.groups[&inner];
    assert_eq!(moved.parent_id, None, "it is a top-level group now");
    assert_eq!(moved.tab_ids, vec![t[0].clone(), t[1].clone()]);
    assert_eq!(state.groups[&work].tab_ids, vec![t[2].clone()]);
}

#[gpui::test]
fn between_a_nested_groups_tail_and_a_loose_row_a_tab_can_land_in_the_parent(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let t: Vec<TabId> = (0..5)
        .map(|i| browser.new_tab(cx, &format!("https://l{i}.test/")))
        .collect();
    browser.settle_rows(cx);
    let work = group(&browser, cx, &[&t[0], &t[1], &t[2]], "Work");
    let inner = group(&browser, cx, &[&t[1], &t[2]], "Inner");
    let tail = browser.bounds(cx, row(&t[2])).expect("row c").center();
    let next = browser.bounds(cx, row(&t[3])).expect("row d").center();
    let from = browser.bounds(cx, row(&t[4])).expect("row e").center();
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    drag(
        &mut visual,
        from,
        point(tail.x, tail.y + (next.y - tail.y) * 0.45),
    );
    browser.settle_rows(cx);
    let state = browser.state();
    assert_eq!(
        state.group_of(t[4].as_str()).map(|g| g.id.clone()),
        Some(work.clone()),
        "lands in the parent, after the nested group"
    );
    assert_eq!(
        state.groups[&work].tab_ids,
        vec![t[0].clone(), t[1].clone(), t[2].clone(), t[4].clone()]
    );
    assert_eq!(
        state.groups[&inner].tab_ids,
        vec![t[1].clone(), t[2].clone()]
    );
}

#[gpui::test]
fn under_a_folded_nested_group_that_ends_the_list_a_tab_can_land_in_the_parent(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let t: Vec<TabId> = (0..4)
        .map(|i| browser.new_tab(cx, &format!("https://f{i}.test/")))
        .collect();
    browser.settle_rows(cx);
    let work = group(&browser, cx, &[&t[1], &t[2], &t[3]], "Work");
    let inner = group(&browser, cx, &[&t[2], &t[3]], "Inner");
    browser.act(cx, Action::ActivateTab { tab: t[3].clone() });
    browser.redraw(cx);
    fold(&browser, cx, &inner, true);
    assert!(browser.bounds(cx, row(&t[2])).is_none(), "the fold hides b");
    let kept = browser
        .bounds(cx, row(&t[3]))
        .expect("the fold keeps the open tab");
    let from = browser.bounds(cx, row(&t[0])).expect("row x").center();
    let pitch = px(ardia_theme::layout::sidebar::row_pitch());
    let mid = kept.center().y - pitch;
    let reach = kept.origin.y + kept.size.height - pitch + pitch / 2.;
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    drag(
        &mut visual,
        from,
        point(kept.center().x, mid + (reach - mid) * 0.75),
    );
    browser.settle_rows(cx);
    let state = browser.state();
    assert_eq!(
        state.group_of(t[0].as_str()).map(|g| g.id.clone()),
        Some(work.clone()),
        "lands in the parent, after the folded group"
    );
    assert_eq!(
        state.groups[&work].tab_ids,
        vec![t[1].clone(), t[2].clone(), t[3].clone(), t[0].clone()]
    );
}

#[gpui::test]
fn the_primary_modifier_click_adds_a_top_strip_tab_to_the_selection(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let a = browser.new_tab(cx, "https://a.test/");
    let b = browser.new_tab(cx, "https://b.test/");
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("tabLayout", "top"),
            from_sync: false,
        },
    );
    browser.act(cx, Action::ActivateTab { tab: a.clone() });
    browser.redraw(cx);
    let chip: &'static str = Box::leak(format!("strip-tab:{}", b.as_str()).into_boxed_str());
    let at = browser.bounds(cx, chip).expect("the chip").center();
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    let primary = crate::keybindings::primary_modifiers();
    visual.simulate_mouse_down(at, MouseButton::Left, primary);
    visual.simulate_mouse_up(at, MouseButton::Left, primary);
    visual.run_until_parked();
    browser.redraw(cx);
    let state = browser.state();
    let picked = &state
        .window(browser.window.as_str())
        .expect("the window")
        .chrome
        .selection;
    assert!(picked.contains(&a) && picked.contains(&b), "{picked:?}");
    assert_eq!(
        state
            .active_tab(browser.window.as_str())
            .map(|t| t.id.clone()),
        Some(a)
    );
}

#[gpui::test]
fn a_gap_beside_a_flattened_row_targets_the_visible_folder(cx: &mut TestAppContext) {
    use super::nested_fold::set_folded;
    let _clock = SteppedClock::start();
    let (browser, t, work, inner) = nested_world(cx);
    browser.act(cx, Action::ActivateTab { tab: t[0].clone() });
    set_folded(&browser, cx, &work, true);
    browser.redraw(cx);
    crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(200));
    browser.redraw(cx);
    let a = browser.bounds(cx, row(&t[0])).unwrap();
    let e = browser.bounds(cx, row(&t[4])).unwrap();
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    drag(
        &mut visual,
        e.center(),
        point(a.center().x, a.bottom() - px(2.)),
    );
    set_folded(&browser, cx, &work, false);
    let state = browser.state();
    assert_eq!(state.group_of(t[4].as_str()).unwrap().id, work);
    assert_eq!(state.groups[&inner].tab_ids, t[..2]);
    assert_eq!(
        state.groups[&work].tab_ids,
        [t[0].clone(), t[1].clone(), t[4].clone(), t[2].clone()]
    );
}

fn flattened_rows(cx: &mut TestAppContext) -> (Browser, Vec<TabId>, GroupId, GroupId) {
    let browser = Browser::open(cx);
    let tabs: Vec<_> = (0..5)
        .map(|i| browser.new_tab(cx, &format!("https://flat{i}.test/")))
        .collect();
    browser.settle_rows(cx);
    let outer = group(
        &browser,
        cx,
        &[&tabs[0], &tabs[1], &tabs[2], &tabs[3]],
        "Outer",
    );
    let inner = group(&browser, cx, &[&tabs[1], &tabs[2], &tabs[3]], "Inner");
    show_rows(&browser, cx, &outer, &tabs[1..4]);
    (browser, tabs, outer, inner)
}

fn show_rows(browser: &Browser, cx: &mut TestAppContext, outer: &GroupId, tabs: &[TabId]) {
    super::nested_fold::set_folded(browser, cx, outer, true);
    for tab in tabs {
        browser.act(cx, Action::ActivateTab { tab: tab.clone() });
    }
    browser.redraw(cx);
    crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(200));
    browser.redraw(cx);
}

#[gpui::test]
fn reordering_flattened_siblings_keeps_their_hidden_folder(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, t, outer, inner) = flattened_rows(cx);
    for (source, target) in [(2, 3), (3, 2)] {
        let from = browser.bounds(cx, row(&t[source])).unwrap().center();
        let middle = browser.bounds(cx, row(&t[2])).unwrap();
        let to = point(middle.center().x + px(18.), middle.top() - px(1.));
        let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
        drag_to(&mut visual, from, to);
        assert_eq!(
            live_spot(browser.window.as_str()),
            Some(DropSpot::BeforeRow(t[target].clone()))
        );
        visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
        browser.settle_rows(cx);
        if source == 2 {
            assert_eq!(browser.state().groups[&inner].tab_ids, t[1..4]);
        }
    }
    super::nested_fold::set_folded(&browser, cx, &outer, false);
    assert_eq!(
        browser.state().groups[&inner].tab_ids,
        [t[1].clone(), t[3].clone(), t[2].clone()]
    );
}

#[gpui::test]
fn an_outside_drop_previews_the_edge_of_the_flattened_folder(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, t, outer, inner) = flattened_rows(cx);
    let middle = browser.bounds(cx, row(&t[2])).unwrap();
    let gap = drag_and_preview(&browser, cx, &t[4], point(middle.center().x, middle.top()));
    assert_eq!(gap, Some(DropSpot::BeforeRow(t[1].clone())));
    let state = browser.state();
    assert_eq!(state.groups[&inner].tab_ids, t[1..4]);
    assert_eq!(state.groups[&outer].tab_ids[1], t[4]);
}

fn drop_back(browser: &Browser, cx: &mut TestAppContext, tab: &TabId, dy: f32) -> Option<DropSpot> {
    let from = browser.bounds(cx, row(tab)).unwrap().center();
    drag_and_preview(browser, cx, tab, from + point(px(18.), px(dy)))
}

fn drag_and_preview(
    browser: &Browser,
    cx: &mut TestAppContext,
    tab: &TabId,
    to: Point<Pixels>,
) -> Option<DropSpot> {
    let from = browser.bounds(cx, row(tab)).unwrap().center();
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    drag_to(&mut visual, from, to);
    let gap = with_drag(browser.window.as_str(), |s| s.aim.gap.clone());
    visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    browser.settle_rows(cx);
    gap
}

#[gpui::test]
fn dropping_back_at_the_end_of_a_hidden_folder(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, t, outer, inner) = nested_world(cx);
    show_rows(&browser, cx, &outer, &t[..3]);
    let gap = drop_back(&browser, cx, &t[1], 1.);
    super::nested_fold::set_folded(&browser, cx, &outer, false);
    let state = browser.state();
    assert_eq!(state.groups[&inner].tab_ids, t[..2], "{gap:?}");
    assert_eq!(state.groups[&outer].tab_ids, t[..3]);
    assert_eq!(gap, Some(DropSpot::BeforeRow(t[2].clone())));
}

#[gpui::test]
fn dropping_back_before_a_deeper_folder(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, t, outer, inner) = flattened_rows(cx);
    let deeper = group(&browser, cx, &[&t[3]], "Deeper");
    assert_eq!(
        browser.state().groups[&deeper].parent_id.as_ref(),
        Some(&inner)
    );
    for dy in [1., -1.] {
        let gap = drop_back(&browser, cx, &t[2], dy);
        let state = browser.state();
        assert_eq!(state.groups[&inner].tab_ids, t[1..4], "{gap:?} {dy}");
        assert_eq!(state.groups[&deeper].tab_ids, t[3..4]);
        assert_eq!(gap, Some(DropSpot::BeforeRow(t[3].clone())));
    }
    super::nested_fold::set_folded(&browser, cx, &outer, false);
    assert_eq!(browser.state().groups[&inner].tab_ids, t[1..4]);
}

#[gpui::test]
fn dropping_back_the_only_tab_of_a_hidden_folder(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, t, outer, inner) = nested_world(cx);
    let only = group(&browser, cx, &[&t[1]], "Only");
    show_rows(&browser, cx, &outer, &t[..3]);
    let gap = drop_back(&browser, cx, &t[1], 1.);
    let state = browser.state();
    assert_eq!(gap, Some(DropSpot::BeforeRow(t[2].clone())));
    assert_eq!(state.group_of(t[1].as_str()).unwrap().id, only);
    assert_eq!(state.groups[&inner].tab_ids, t[..2]);
}

#[gpui::test]
fn moving_to_the_end_of_a_hidden_folder_before_another_folder(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, t, outer, inner) = nested_world(cx);
    let other = group(&browser, cx, &[&t[2]], "Other");
    show_rows(&browser, cx, &outer, &t[..3]);
    let slot = browser.bounds(cx, row(&t[1])).unwrap();
    let to = point(slot.center().x, slot.bottom() - px(1.));
    let gap = drag_and_preview(&browser, cx, &t[0], to);
    super::nested_fold::set_folded(&browser, cx, &outer, false);
    let state = browser.state();
    assert_eq!(gap, Some(DropSpot::AfterRow(t[1].clone())));
    assert_eq!(state.groups[&inner].tab_ids, [t[1].clone(), t[0].clone()]);
    assert_eq!(state.groups[&other].tab_ids, t[2..3]);
}
