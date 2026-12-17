use std::time::Duration;

use ardia_state::{GroupId, GroupPatch, TabId};
use gpui::{Bounds, InputEvent as _, Modifiers, MouseButton, Pixels, TestAppContext};

use super::support::{Browser, InWindow, OpenWindow, id_selector, order, top_strip};
use crate::msg::MenuTarget;
use crate::popovers::context_menu::{MenuEntry, titles};
use crate::sidebar::motion_clock;
use crate::sidebar::strip_motion::{TOGGLE, toggle_ease};

const FRAME: Duration = Duration::from_micros(8_333);
const SLOP: f32 = 0.5;
const EDGES_ON_THE_GRID: f32 = 0.75;

fn group(browser: &Browser, cx: &mut TestAppContext, tabs: &[&TabId], name: &str) -> GroupId {
    browser.group_tabs(cx, tabs.iter().map(|t| (*t).clone()).collect(), name, false);
    browser
        .state()
        .groups
        .values()
        .find(|g| g.name == name)
        .map(|g| g.id.clone())
        .expect("the group")
}

fn fold(browser: &Browser, cx: &mut TestAppContext, group: &GroupId, collapsed: bool) {
    browser.update_group(
        cx,
        group,
        GroupPatch {
            collapsed: Some(collapsed),
            ..GroupPatch::default()
        },
    );
}

fn frame(browser: &Browser, cx: &mut TestAppContext) {
    motion_clock::advance(FRAME);
    browser.redraw(cx);
}

fn settle(browser: &Browser, cx: &mut TestAppContext) {
    for _ in 0..60 {
        frame(browser, cx);
    }
}

fn hold_still(browser: &Browser, cx: &mut TestAppContext) {
    if !motion_clock::stepped() {
        motion_clock::step_by_hand();
    }
    settle(browser, cx);
}

fn left(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) -> f32 {
    f32::from(
        browser
            .bounds(cx, selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"))
            .origin
            .x,
    )
}

fn width(bounds: Bounds<Pixels>) -> f32 {
    f32::from(bounds.size.width)
}

struct World {
    browser: Browser,
    tabs: Vec<TabId>,
    work: GroupId,
}

fn world(cx: &mut TestAppContext) -> World {
    let browser = top_strip(cx);
    let tabs: Vec<TabId> = (0..5)
        .map(|i| browser.new_tab(cx, &format!("https://g{i}.test/")))
        .collect();
    let work = group(&browser, cx, &[&tabs[0], &tabs[1], &tabs[2]], "Work");
    browser.activate_tab(cx, &tabs[4]);
    motion_clock::step_by_hand();
    settle(&browser, cx);
    World {
        browser,
        tabs,
        work,
    }
}

fn glide(w: &World, cx: &mut TestAppContext, collapsed: bool) -> Vec<String> {
    let after = id_selector("strip-tab", w.tabs[3].as_str());
    let fill = id_selector("strip-group-fill", w.work.as_str());
    let pill = |cx: &mut TestAppContext| {
        let b = w.browser.drawn(cx, fill);
        (f32::from(b.origin.x), width(b))
    };
    let (_, from) = pill(cx);
    let (x0, _) = pill(cx);
    let gap = left(&w.browser, cx, after) - x0 - from;
    fold(&w.browser, cx, &w.work, collapsed);
    w.browser.redraw(cx);
    let frames = (TOGGLE.as_secs_f32() / FRAME.as_secs_f32()).ceil() as usize + 6;
    let mut seen = Vec::new();
    for n in 0..=frames {
        if n > 0 {
            frame(&w.browser, cx);
        }
        let (x, size) = pill(cx);
        seen.push((
            n as f32 * FRAME.as_secs_f32() / TOGGLE.as_secs_f32(),
            size,
            left(&w.browser, cx, after) - x - size,
        ));
    }
    let to = seen.last().expect("frames").1;
    assert!(
        (to - from).abs() > 40.0,
        "the fold changes the group's width ({from} -> {to})"
    );
    let mut wrong = Vec::new();
    for (n, (t, size, trail)) in seen.into_iter().enumerate() {
        let want = from + (to - from) * toggle_ease(t);
        if (size - want).abs() > EDGES_ON_THE_GRID {
            wrong.push(format!(
                "collapsed={collapsed} frame {n}: the group is {size} wide, the old app's 180 ms cubic ease-out makes it {want}"
            ));
        }
        if (trail - gap).abs() > SLOP {
            wrong.push(format!(
                "collapsed={collapsed} frame {n}: the next tab sits {trail} after the group, not {gap}: it moves on its own instead of riding the group's width"
            ));
        }
    }
    wrong
}

#[gpui::test]
fn folding_a_strip_group_carries_the_next_tabs_on_its_width_frame_by_frame(
    cx: &mut TestAppContext,
) {
    let w = world(cx);
    let mut wrong = glide(&w, cx, true);
    wrong.extend(glide(&w, cx, false));
    motion_clock::run_freely();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[gpui::test]
fn a_strip_groups_close_is_a_tab_close_button_centred_where_dia_puts_it(cx: &mut TestAppContext) {
    let w = world(cx);
    let group_close = w
        .browser
        .bounds(cx, "strip-group-close")
        .expect("the expanded group shows Close Group");
    let chip = w
        .browser
        .bounds(cx, id_selector("strip-tab", w.tabs[4].as_str()))
        .expect("the active tab's chip");
    let mut visual = gpui::VisualTestContext::from_window(w.browser.handle.into(), cx);
    visual.simulate_mouse_move(chip.center(), None, Modifiers::none());
    visual.run_until_parked();
    w.browser.redraw(cx);
    let tab_close = w
        .browser
        .bounds(cx, id_selector("strip-close", w.tabs[4].as_str()))
        .expect("the hovered chip shows its close");
    assert_eq!(
        group_close.size, tab_close.size,
        "Close Group is the same size button as a tab's close"
    );
    let fill = w
        .browser
        .bounds(cx, id_selector("strip-group-fill", w.work.as_str()))
        .expect("the group fill");
    let centre_to_end = f32::from(fill.origin.x) + width(fill) - f32::from(group_close.center().x);
    let dia = crate::sidebar::strip_layout::TAIL_EXPANDED
        - 2.25
        - crate::sidebar::strip_layout::GROUP_CLOSE_CENTRE;
    assert!(
        (centre_to_end - dia).abs() <= SLOP,
        "Close Group's centre sits {centre_to_end} before the group's end, Dia's is {dia}"
    );
    motion_clock::run_freely();
}

#[gpui::test]
fn folding_members_clip_at_the_groups_tail_not_its_edge(cx: &mut TestAppContext) {
    let w = world(cx);
    let fill = id_selector("strip-group-fill", w.work.as_str());
    let last = id_selector("strip-member-clip", w.tabs[2].as_str());
    fold(&w.browser, cx, &w.work, true);
    w.browser.redraw(cx);
    let mut clipped = 0;
    for n in 0..8 {
        frame(&w.browser, cx);
        let pill = w.browser.drawn(cx, fill);
        let tail = f32::from(pill.origin.x) + width(pill)
            - (crate::sidebar::strip_layout::TAIL_EXPANDED - 2.25);
        if let Some(clip) = w.browser.bounds(cx, last) {
            clipped += 1;
            let right = f32::from(clip.origin.x) + width(clip);
            assert!(
                width(clip) == 0.0 || right <= tail + SLOP,
                "frame {n}: the last member shows to {right}, past the tail clip at {tail}"
            );
        }
    }
    assert!(
        clipped > 0,
        "the folding members draw inside their tail clip"
    );
    motion_clock::run_freely();
}

fn nested(cx: &mut TestAppContext) -> (Browser, Vec<TabId>, GroupId, GroupId, GroupId) {
    let browser = top_strip(cx);
    let tabs: Vec<TabId> = (0..6)
        .map(|i| browser.new_tab(cx, &format!("https://n{i}.test/")))
        .collect();
    let outer = group(
        &browser,
        cx,
        &[&tabs[0], &tabs[1], &tabs[2], &tabs[3]],
        "Outer",
    );
    let inner = group(&browser, cx, &[&tabs[1], &tabs[2], &tabs[3]], "Inner");
    let deepest = group(&browser, cx, &[&tabs[2], &tabs[3]], "Deepest");
    browser.redraw(cx);
    (browser, tabs, outer, inner, deepest)
}

fn press(browser: &Browser, cx: &mut TestAppContext, selector: &'static str, button: MouseButton) {
    cx.executor().advance_clock(super::support::CLICK_REACH);
    hold_still(browser, cx);
    let at = browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
        .center();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(at, button, Modifiers::none());
    visual.simulate_mouse_up(at, button, Modifiers::none());
    visual.run_until_parked();
}

fn open_menu(browser: &Browser, cx: &mut TestAppContext) -> Option<MenuTarget> {
    browser.view(cx, |v| v.ui.menu.clone().map(|(t, _)| t))
}

#[gpui::test]
fn a_nested_group_shows_as_a_folder_chip_inside_its_root_group(cx: &mut TestAppContext) {
    let (browser, tabs, outer, inner, deepest) = nested(cx);
    browser.activate_tab(cx, &tabs[5]);
    browser.redraw(cx);
    assert!(
        browser
            .bounds(cx, id_selector("strip-group", outer.as_str()))
            .is_some()
    );
    assert!(
        browser
            .bounds(cx, id_selector("strip-folder", inner.as_str()))
            .is_some(),
        "the first nested level is a folder chip in the strip"
    );
    assert!(
        browser
            .bounds(cx, id_selector("strip-folder", deepest.as_str()))
            .is_none(),
        "deeper levels live inside the folder's menu, as in the old app"
    );
    for hidden in &tabs[1..4] {
        assert!(
            browser
                .bounds(cx, id_selector("strip-tab", hidden.as_str()))
                .is_none(),
            "a tab inside the folder stays in the folder"
        );
    }
    browser.activate_tab(cx, &tabs[3]);
    browser.redraw(cx);
    for collapsed in [false, true] {
        fold(&browser, cx, &outer, collapsed);
        motion_clock::step_by_hand();
        settle(&browser, cx);
        motion_clock::run_freely();
        let chip = browser.drawn(cx, id_selector("strip-folder", inner.as_str()));
        let shown = browser.drawn(cx, id_selector("strip-tab", tabs[3].as_str()));
        assert!(
            shown.origin.x > chip.origin.x,
            "collapsed={collapsed}: the open tab sits after its folder chip"
        );
    }
}

#[gpui::test]
fn a_folder_chip_click_lists_its_tabs_with_nested_folders_as_submenus(cx: &mut TestAppContext) {
    let (browser, tabs, _, inner, deepest) = nested(cx);
    browser.activate_tab(cx, &tabs[3]);
    browser.redraw(cx);
    press(
        &browser,
        cx,
        id_selector("strip-folder", inner.as_str()),
        MouseButton::Left,
    );
    let target = open_menu(&browser, cx);
    assert_eq!(
        target,
        Some(MenuTarget::StripFolder(inner.clone())),
        "a left click opens the folder's own list, not the group's actions"
    );
    let entries = browser.view(cx, |v| {
        crate::popovers::context_menu::strip_folder_menu(&v.state, v.window_id.as_str(), &inner)
    });
    let names = titles(&entries);
    assert_eq!(names.len(), 2, "one tab and one nested folder: {names:?}");
    assert!(
        names[0].starts_with("n1.test") || names[0].contains("n1"),
        "{names:?}"
    );
    match &entries[1] {
        MenuEntry::Submenu(sub) => {
            assert_eq!(
                sub.title.as_ref(),
                browser
                    .state()
                    .group(deepest.as_str())
                    .map_or("", |g| g.name.as_str())
            );
            assert_eq!(
                sub.children.len(),
                2,
                "the deepest folder lists its two tabs"
            );
            match &sub.children[1] {
                MenuEntry::Item(item) => assert!(item.checked, "the open tab is checked"),
                other => panic!("a tab item: {other:?}"),
            }
        }
        other => panic!("the nested group is a submenu: {other:?}"),
    }
    browser.keys(cx, "escape");
    assert_eq!(open_menu(&browser, cx), None);
    press(
        &browser,
        cx,
        id_selector("strip-folder", inner.as_str()),
        MouseButton::Right,
    );
    assert_eq!(
        open_menu(&browser, cx),
        Some(MenuTarget::Group(inner)),
        "a right click opens the group's actions"
    );
}

#[gpui::test]
fn a_right_click_on_a_strip_group_opens_its_menu_without_folding_it(cx: &mut TestAppContext) {
    let (browser, _, outer, _, _) = nested(cx);
    press(
        &browser,
        cx,
        id_selector("strip-group", outer.as_str()),
        MouseButton::Right,
    );
    assert_eq!(
        open_menu(&browser, cx),
        Some(MenuTarget::Group(outer.clone()))
    );
    assert!(
        browser
            .state()
            .group(outer.as_str())
            .is_some_and(|g| !g.collapsed),
        "the group stays open"
    );
    browser.keys(cx, "escape");
    press(
        &browser,
        cx,
        id_selector("strip-group", outer.as_str()),
        MouseButton::Left,
    );
    assert!(
        browser
            .state()
            .group(outer.as_str())
            .is_some_and(|g| g.collapsed),
        "a left click folds it"
    );
}

#[gpui::test]
fn a_strip_group_fold_keeps_asking_for_frames_until_it_lands(cx: &mut TestAppContext) {
    let w = world(cx);
    let fill = id_selector("strip-group-fill", w.work.as_str());
    let open = w
        .browser
        .bounds(cx, fill)
        .map(width)
        .expect("the group fill");
    let chip = id_selector("strip-group", w.work.as_str());
    let at = w.browser.drawn(cx, chip).center();
    let mut visual = w.browser.visual(cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.run_until_parked();
    for _ in 0..3 {
        w.browser
            .handle
            .with_view(cx, |_, window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
    }
    let mut visual = w.browser.visual(cx);
    visual.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert!(
        w.browser
            .state()
            .group(w.work.as_str())
            .is_some_and(|g| g.collapsed),
        "the click folds the group"
    );
    let mut asked = 0;
    for _ in 0..40 {
        motion_clock::advance(FRAME);
        asked += w
            .browser
            .handle
            .with_view(cx, |_, window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
    }
    let landed = w
        .browser
        .bounds(cx, fill)
        .map(width)
        .expect("the group fill");
    settle(&w.browser, cx);
    let folded = w
        .browser
        .bounds(cx, fill)
        .map(width)
        .expect("the group fill");
    motion_clock::run_freely();
    assert!(folded < open - 40.0, "the group folds ({open} -> {folded})");
    assert!(
        asked >= 20,
        "the fold asked for only {asked} frames, so it waits for something else to redraw"
    );
    assert!(
        (landed - folded).abs() <= SLOP,
        "driven by its own frame requests alone, the fold stopped at {landed} instead of {folded}"
    );
}

#[gpui::test]
fn a_strip_group_chip_opens_its_folder_while_expanded(cx: &mut TestAppContext) {
    let w = world(cx);
    let art = |open: bool| id_selector("strip-group-folder", &format!("{}:{open}", w.work));
    assert!(
        w.browser.bounds(cx, art(true)).is_some(),
        "an expanded group shows an open folder"
    );
    fold(&w.browser, cx, &w.work, true);
    settle(&w.browser, cx);
    assert!(
        w.browser.bounds(cx, art(false)).is_some(),
        "a collapsed group shows a closed folder"
    );
    assert!(w.browser.bounds(cx, art(true)).is_none());
    motion_clock::run_freely();
}

#[gpui::test]
fn with_native_menus_a_folder_chip_click_shows_the_folders_tabs_natively(cx: &mut TestAppContext) {
    let (browser, tabs, _, inner, _) = nested(cx);
    browser.activate_tab(cx, &tabs[5]);
    browser.host.set_menu_pick(Some(None));
    let calls = browser.host.calls().len();
    press(
        &browser,
        cx,
        id_selector("strip-folder", inner.as_str()),
        MouseButton::Left,
    );
    browser.redraw(cx);
    let shown = browser.host.calls()[calls..]
        .iter()
        .any(|call| matches!(call, crate::mock::HostCall::ShowMenu(items) if items.len() == 2));
    assert!(
        shown,
        "the folder's tab and nested folder come up as a native menu"
    );
}

struct Drops {
    browser: Browser,
    lead: TabId,
    g: Vec<TabId>,
    outer: GroupId,
    inner: GroupId,
}

fn drops(cx: &mut TestAppContext) -> Drops {
    let browser = top_strip(cx);
    let lead = browser.active();
    let g: Vec<TabId> = (0..5)
        .map(|i| browser.new_tab(cx, &format!("https://d{i}.test/")))
        .collect();
    let outer = group(&browser, cx, &[&g[0], &g[1], &g[2], &g[3]], "Outer");
    let inner = group(&browser, cx, &[&g[1], &g[2]], "Inner");
    browser.activate_tab(cx, &g[4]);
    browser.redraw(cx);
    Drops {
        browser,
        lead,
        g,
        outer,
        inner,
    }
}

fn mouse_drag(browser: &Browser, cx: &mut TestAppContext, from: &'static str, to: &'static str) {
    hold_still(browser, cx);
    let start = browser
        .bounds(cx, from)
        .unwrap_or_else(|| panic!("{from} is drawn"))
        .center();
    let end = browser
        .bounds(cx, to)
        .unwrap_or_else(|| panic!("{to} is drawn"))
        .center();
    cx.executor().advance_clock(super::support::CLICK_REACH);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(start, None, Modifiers::none());
    visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    let started = cx.in_window(browser.handle.into(), |_, window, cx| {
        let mut started = false;
        for step in 1..=8 {
            window.dispatch_event(
                gpui::MouseMoveEvent {
                    position: start + (end - start) * (step as f32 / 8.0),
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Modifiers::none(),
                }
                .to_platform_input(),
                cx,
            );
            started |= cx.has_active_drag();
        }
        window.dispatch_event(
            gpui::MouseUpEvent {
                position: end,
                button: MouseButton::Left,
                modifiers: Modifiers::none(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
        started
    });
    assert!(started, "the drag from {from} starts");
    cx.run_until_parked();
    browser.redraw(cx);
}

fn before(browser: &Browser, a: &TabId, b: &TabId) -> bool {
    let order = order(browser);
    let at = |t: &TabId| order.iter().position(|o| o == t);
    at(a) < at(b)
}

fn innermost(browser: &Browser, tab: &TabId) -> Option<GroupId> {
    ardia_state::groups::innermost_group_of(&browser.state().groups, tab.as_str())
}

#[gpui::test]
fn a_member_dropped_on_a_nested_folder_lands_before_it_in_the_outer_group(cx: &mut TestAppContext) {
    let d = drops(cx);
    mouse_drag(
        &d.browser,
        cx,
        id_selector("strip-tab", d.g[3].as_str()),
        id_selector("strip-folder", d.inner.as_str()),
    );
    assert_eq!(
        innermost(&d.browser, &d.g[3]),
        Some(d.outer.clone()),
        "it stays a direct member of the outer group, as the old strip's member lane"
    );
    assert!(
        before(&d.browser, &d.g[0], &d.g[3]) && before(&d.browser, &d.g[3], &d.g[1]),
        "it lands before the folder's first tab: {:?}",
        order(&d.browser)
    );
}

#[gpui::test]
fn a_tab_from_outside_dropped_on_a_group_lands_beside_it_without_joining(cx: &mut TestAppContext) {
    let d = drops(cx);
    mouse_drag(
        &d.browser,
        cx,
        id_selector("strip-tab", d.g[4].as_str()),
        id_selector("strip-tab", d.g[0].as_str()),
    );
    assert_eq!(
        innermost(&d.browser, &d.g[4]),
        None,
        "it never joins the group"
    );
    assert!(
        before(&d.browser, &d.g[4], &d.g[0]),
        "the left half puts it before the group: {:?}",
        order(&d.browser)
    );
    mouse_drag(
        &d.browser,
        cx,
        id_selector("strip-tab", d.lead.as_str()),
        id_selector("strip-tab", d.g[3].as_str()),
    );
    assert_eq!(innermost(&d.browser, &d.lead), None);
    assert!(
        before(&d.browser, &d.g[3], &d.lead),
        "the right half puts it after the group: {:?}",
        order(&d.browser)
    );
}

#[gpui::test]
fn the_tab_shown_beside_a_folder_chip_does_not_drag(cx: &mut TestAppContext) {
    let d = drops(cx);
    d.browser.activate_tab(cx, &d.g[2]);
    d.browser.redraw(cx);
    let start = d
        .browser
        .drawn(cx, id_selector("strip-tab", d.g[2].as_str()))
        .center();
    let mut visual = d.browser.visual(cx);
    visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        start + gpui::point(gpui::px(60.), gpui::px(0.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let dragging = cx.update(|cx| cx.has_active_drag());
    visual.simulate_mouse_up(start, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert!(
        !dragging,
        "the old strip draws it as a plain chip, not a draggable one"
    );
}

#[gpui::test]
fn dropping_on_the_group_chip_leaves_the_group_before_it(cx: &mut TestAppContext) {
    let d = drops(cx);
    mouse_drag(
        &d.browser,
        cx,
        id_selector("strip-tab", d.g[3].as_str()),
        id_selector("strip-group", d.outer.as_str()),
    );
    assert_eq!(innermost(&d.browser, &d.g[3]), None);
    assert!(
        before(&d.browser, &d.g[3], &d.g[0]),
        "it lands before the group: {:?}",
        order(&d.browser)
    );
    mouse_drag(
        &d.browser,
        cx,
        id_selector("strip-tab", d.g[0].as_str()),
        id_selector("strip-group", d.outer.as_str()),
    );
    assert_eq!(innermost(&d.browser, &d.g[0]), None);
    assert!(
        before(&d.browser, &d.g[0], &d.g[1]),
        "the group's first tab lands before the rest of it: {:?}",
        order(&d.browser)
    );
}

#[gpui::test]
fn a_member_dropped_on_a_loose_tab_leaves_every_group(cx: &mut TestAppContext) {
    let d = drops(cx);
    mouse_drag(
        &d.browser,
        cx,
        id_selector("strip-tab", d.g[0].as_str()),
        id_selector("strip-tab", d.lead.as_str()),
    );
    assert_eq!(innermost(&d.browser, &d.g[0]), None);
    assert!(before(&d.browser, &d.g[0], &d.lead));
}

fn crowded(cx: &mut TestAppContext) -> World {
    let browser = top_strip(cx);
    let tabs: Vec<TabId> = (0..8)
        .map(|i| browser.new_tab(cx, &format!("https://c{i}.test/")))
        .collect();
    let work = group(
        &browser,
        cx,
        &[&tabs[0], &tabs[1], &tabs[2], &tabs[3]],
        "Work",
    );
    browser.activate_tab(cx, &tabs[7]);
    motion_clock::step_by_hand();
    settle(&browser, cx);
    World {
        browser,
        tabs,
        work,
    }
}

fn track(w: &World, cx: &mut TestAppContext, selector: &'static str, collapsed: bool) -> Vec<f32> {
    fold(&w.browser, cx, &w.work, collapsed);
    w.browser.redraw(cx);
    let mut seen = vec![left(&w.browser, cx, selector)];
    for _ in 0..40 {
        frame(&w.browser, cx);
        seen.push(left(&w.browser, cx, selector));
    }
    seen
}

#[gpui::test]
fn with_few_tabs_a_fold_moves_every_chip_one_way_as_widths_glide(cx: &mut TestAppContext) {
    let w = crowded(cx);
    let after = id_selector("strip-tab", w.tabs[4].as_str());
    let width_of = |cx: &mut TestAppContext| {
        w.browser
            .bounds(cx, id_selector("strip-tab", w.tabs[5].as_str()))
            .map(width)
            .expect("a loose chip")
    };
    let narrow = width_of(cx);
    let mut wrong = Vec::new();
    for collapsed in [true, false] {
        let seen = track(&w, cx, after, collapsed);
        let (from, to) = (seen[0], *seen.last().expect("frames"));
        for (n, x) in seen.iter().enumerate() {
            if *x > from.max(to) + SLOP || *x < from.min(to) - SLOP {
                wrong.push(format!(
                    "collapsed={collapsed} frame {n}: the chip after the group is at {x}, outside its path {from} -> {to}"
                ));
            }
        }
        for pair in seen.windows(2) {
            if (pair[1] - pair[0]) * (to - from).signum() < -SLOP {
                wrong.push(format!(
                    "collapsed={collapsed}: the chip after the group turns back ({} -> {})",
                    pair[0], pair[1]
                ));
            }
        }
    }
    fold(&w.browser, cx, &w.work, true);
    w.browser.redraw(cx);
    frame(&w.browser, cx);
    let first = width_of(cx);
    settle(&w.browser, cx);
    let wide = width_of(cx);
    motion_clock::run_freely();
    assert!(
        wide > narrow + 4.0,
        "folding frees room, so chips widen ({narrow} -> {wide})"
    );
    assert!(
        first > narrow + SLOP && first < wide - SLOP,
        "a chip's width glides like the old strip's useChipWidth, not snaps: {narrow} -> {first} -> {wide}"
    );
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

struct StripWithoutWindowButtons;

impl StripWithoutWindowButtons {
    fn on() -> StripWithoutWindowButtons {
        crate::window::caption_buttons::draw_as(Some(ardia_state::shortcuts::Platform::Mac));
        StripWithoutWindowButtons
    }
}

impl Drop for StripWithoutWindowButtons {
    fn drop(&mut self) {
        crate::window::caption_buttons::draw_as(None);
    }
}

fn crowded_with(cx: &mut TestAppContext, active: usize) -> World {
    let w = crowded(cx);
    w.browser.activate_tab(cx, &w.tabs[active]);
    settle(&w.browser, cx);
    w
}

#[gpui::test]
fn every_titled_chip_moves_one_way_through_a_fold_wherever_the_active_tab_is(
    cx: &mut TestAppContext,
) {
    let _geometry = StripWithoutWindowButtons::on();
    let mut wrong = Vec::new();
    for active in [7, 1] {
        let w = crowded_with(cx, active);
        for collapsed in [true, false] {
            fold(&w.browser, cx, &w.work, collapsed);
            w.browser.redraw(cx);
            let keys: Vec<&'static str> = w.tabs[4..]
                .iter()
                .map(|t| id_selector("strip-title", t.as_str()))
                .collect();
            let mut seen: Vec<Vec<Option<f32>>> = vec![Vec::new(); keys.len()];
            for n in 0..40 {
                if n > 0 {
                    frame(&w.browser, cx);
                }
                for (k, sel) in keys.iter().enumerate() {
                    seen[k].push(w.browser.bounds(cx, sel).map(|b| f32::from(b.origin.x)));
                }
            }
            for (k, track) in seen.iter().enumerate() {
                let xs: Vec<f32> = track.iter().flatten().copied().collect();
                let (Some(from), Some(to)) = (xs.first(), xs.last()) else {
                    continue;
                };
                for pair in xs.windows(2) {
                    if (pair[1] - pair[0]) * (to - from).signum() < -SLOP
                        || (pair[1] - pair[0]).abs() > (to - from).abs() * 0.6 + SLOP
                    {
                        wrong.push(format!(
                            "active {active}, collapsed={collapsed}: {} goes {} -> {} on its way {from} -> {to}",
                            keys[k], pair[0], pair[1]
                        ));
                        break;
                    }
                }
            }
        }
        motion_clock::run_freely();
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[gpui::test]
fn a_reorder_that_also_changes_widths_moves_each_chip_one_way(cx: &mut TestAppContext) {
    let w = crowded(cx);
    let keys: Vec<&'static str> = w.tabs[4..]
        .iter()
        .map(|t| id_selector("strip-title", t.as_str()))
        .collect();
    let at = |cx: &mut TestAppContext| -> Vec<Option<f32>> {
        keys.iter()
            .map(|sel| w.browser.bounds(cx, sel).map(|b| f32::from(b.origin.x)))
            .collect()
    };
    let start = at(cx);
    mouse_drag(
        &w.browser,
        cx,
        id_selector("strip-tab", w.tabs[5].as_str()),
        id_selector("strip-tab", w.tabs[7].as_str()),
    );
    let mut seen = vec![start, at(cx)];
    for _ in 0..40 {
        frame(&w.browser, cx);
        seen.push(at(cx));
    }
    motion_clock::run_freely();
    let mut wrong = Vec::new();
    let dragged = 1;
    for (k, sel) in keys.iter().enumerate() {
        let from_the_drop = usize::from(k == dragged);
        let xs: Vec<f32> = seen
            .iter()
            .skip(from_the_drop)
            .filter_map(|f| f[k])
            .collect();
        let (Some(&from), Some(&to)) = (xs.first(), xs.last()) else {
            continue;
        };
        for pair in xs.windows(2) {
            if (pair[1] - pair[0]) * (to - from).signum() < -SLOP {
                wrong.push(format!(
                    "{sel} goes {} -> {} on its way {from} -> {to}",
                    pair[0], pair[1]
                ));
                break;
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn rename_from_menu(browser: &Browser, cx: &mut TestAppContext, group: &GroupId) {
    let target = Some(crate::msg::RenameTarget::Group(group.clone()));
    browser.update(cx, |view, window, cx| {
        view.handle(crate::msg::Msg::Rename(target), window, cx)
    });
    cx.run_until_parked();
}

fn prompts(browser: &Browser) -> Vec<crate::host::TextPrompt> {
    browser
        .host
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            crate::mock::HostCall::Prompt(p) => Some(p),
            _ => None,
        })
        .collect()
}

#[gpui::test]
fn renaming_a_group_in_the_top_strip_opens_the_rename_group_sheet(cx: &mut TestAppContext) {
    let browser = top_strip(cx);
    let a = browser.new_tab(cx, "https://a.com/");
    let b = browser.new_tab(cx, "https://b.com/");
    let trip = group(&browser, cx, &[&a, &b], "Trip");
    browser
        .host
        .set_prompt_answer(Some(Some("  Holiday ".into())));
    rename_from_menu(&browser, cx, &trip);
    let asked = prompts(&browser);
    let [asked] = asked.as_slice() else {
        panic!("one sheet, got {asked:?}");
    };
    assert_eq!(
        (
            asked.title.as_str(),
            asked.value.as_str(),
            asked.confirm.as_str()
        ),
        ("Rename Group", "Trip", "Update")
    );
    assert_eq!(
        browser.state().group(trip.as_str()).unwrap().name,
        "Holiday"
    );
    let inline = browser.update(cx, |view, _, _| view.ui.rename.is_some());
    assert!(!inline, "no inline field in the strip");
}

#[gpui::test]
fn a_cancelled_rename_group_sheet_keeps_the_name(cx: &mut TestAppContext) {
    let browser = top_strip(cx);
    let a = browser.new_tab(cx, "https://a.com/");
    let trip = group(&browser, cx, &[&a], "Trip");
    browser.host.set_prompt_answer(Some(None));
    rename_from_menu(&browser, cx, &trip);
    assert_eq!(prompts(&browser).len(), 1);
    assert_eq!(browser.state().group(trip.as_str()).unwrap().name, "Trip");
}

#[gpui::test]
fn the_sidebar_still_renames_a_group_inline(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let a = browser.new_tab(cx, "https://a.com/");
    let trip = group(&browser, cx, &[&a], "Trip");
    rename_from_menu(&browser, cx, &trip);
    assert!(prompts(&browser).is_empty());
    let inline = browser.update(cx, |view, _, _| view.ui.rename.clone());
    assert_eq!(inline, Some(crate::msg::RenameTarget::Group(trip)));
}

#[gpui::test]
fn a_group_with_its_own_icon_shows_that_icon_on_its_strip_chip(cx: &mut TestAppContext) {
    let browser = top_strip(cx);
    let t: Vec<TabId> = (0..4)
        .map(|i| browser.new_tab(cx, &format!("https://own{i}.test/")))
        .collect();
    let symbol = group(&browser, cx, &[&t[0], &t[1]], "Symbol");
    let emoji = group(&browser, cx, &[&t[2], &t[3]], "Emoji");
    for (id, own) in [(&symbol, "symbol:book"), (&emoji, "1\u{FE0F}\u{20E3}")] {
        browser.update_group(
            cx,
            id,
            GroupPatch {
                icon: Some(Some(own.into())),
                ..GroupPatch::default()
            },
        );
    }
    settle(&browser, cx);
    let symbol_face = format!("{}:book", symbol.as_str());
    assert!(
        browser
            .bounds(cx, id_selector("strip-group-symbol", &symbol_face))
            .is_some(),
        "the symbol group's chip draws its book symbol, as the old StripGroupIcon did"
    );
    let emoji_face = format!("{}:true", emoji.as_str());
    assert!(
        browser
            .bounds(cx, id_selector("strip-group-emoji", &emoji_face))
            .is_some(),
        "the emoji group's chip draws its keycap emoji, not the New Tab mark"
    );
    for id in [&symbol, &emoji] {
        for open in [false, true] {
            let folder = format!("{}:{open}", id.as_str());
            assert!(
                browser
                    .bounds(cx, id_selector("strip-group-folder", &folder))
                    .is_none(),
                "no folder art for a group with its own icon"
            );
        }
    }
}
