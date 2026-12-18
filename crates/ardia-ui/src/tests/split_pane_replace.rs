use ardia_state::model::{Orientation, TabPin};
use ardia_state::{Action, TabId};
use gpui::{
    Bounds, InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, TestAppContext, point, px,
};

use super::support::{Browser, InWindow, SteppedClock, order, tab_row};
use crate::sidebar::motion_clock;

struct Split {
    browser: Browser,
    left: TabId,
    right: TabId,
    loose: TabId,
}

fn split_with_a_loose_tab(cx: &mut TestAppContext, panes: usize) -> Split {
    let browser = Browser::open(cx);
    let left = browser.active();
    let right = browser.new_tab(cx, "https://right.test/");
    let mut members = vec![left.clone(), right.clone()];
    for i in 2..panes {
        members.push(browser.new_tab(cx, &format!("https://pane{i}.test/")));
    }
    let loose = browser.new_tab(cx, "https://loose.test/");
    browser.split_tabs(cx, members, Orientation::Horizontal);
    browser.activate_tab(cx, &left);
    browser.redraw(cx);
    browser.settle_rows(cx);
    Split {
        browser,
        left,
        right,
        loose,
    }
}

fn panes(browser: &Browser, tab: &TabId) -> Vec<TabId> {
    browser
        .state()
        .split_of(tab.as_str())
        .map(|split| split.tab_ids())
        .unwrap_or_default()
}

fn pane_middle(
    browser: &Browser,
    cx: &mut TestAppContext,
    slot: usize,
    of: usize,
) -> Point<Pixels> {
    let page = browser.drawn(cx, "split-view");
    let share = page.size.width / of as f32;
    point(
        page.origin.x + share * slot as f32 + share / 2.0,
        page.center().y,
    )
}

fn press(at: Point<Pixels>) -> gpui::PlatformInput {
    MouseDownEvent {
        position: at,
        button: MouseButton::Left,
        modifiers: Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    }
    .to_platform_input()
}

fn drag(at: Point<Pixels>) -> gpui::PlatformInput {
    MouseMoveEvent {
        position: at,
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::none(),
    }
    .to_platform_input()
}

fn release(at: Point<Pixels>) -> gpui::PlatformInput {
    MouseUpEvent {
        position: at,
        button: MouseButton::Left,
        modifiers: Modifiers::none(),
        click_count: 1,
    }
    .to_platform_input()
}

fn hover_row_over(
    browser: &Browser,
    cx: &mut TestAppContext,
    tab: &TabId,
    over: Point<Pixels>,
) -> Option<Bounds<Pixels>> {
    let row = tab_row(browser, cx, tab).center();
    hover_from(browser, cx, row, tab, over)
}

fn chip(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) -> Point<Pixels> {
    browser
        .drawn(cx, Box::leak(format!("split-pane:{tab}").into_boxed_str()))
        .center()
}

fn hover_from(
    browser: &Browser,
    cx: &mut TestAppContext,
    row: Point<Pixels>,
    tab: &TabId,
    over: Point<Pixels>,
) -> Option<Bounds<Pixels>> {
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_event(press(row), cx);
        window.dispatch_event(drag(over), cx);
        assert_eq!(
            cx.active_drag_value::<crate::window::chrome::TabDrag>()
                .map(|drag| drag.tab.clone())
                .as_ref(),
            Some(tab),
            "the press at {row:?} lifts the tab"
        );
        window.draw(cx).clear(cx);
        window.dispatch_event(drag(over + point(px(1.), px(1.))), cx);
        window.draw(cx).clear(cx);
    });
    motion_clock::advance(crate::content::split_view::DROP_PREVIEW_FADE * 2);
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_event(drag(over), cx);
        window.draw(cx).clear(cx);
    });
    browser.bounds(cx, "pane-drop-preview")
}

fn release_at(browser: &Browser, cx: &mut TestAppContext, at: Point<Pixels>) {
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_event(release(at), cx);
        assert!(!cx.has_active_drag(), "the release ends the drag");
    });
    cx.run_until_parked();
}

fn drop_row_on(browser: &Browser, cx: &mut TestAppContext, tab: &TabId, at: Point<Pixels>) {
    hover_row_over(browser, cx, tab, at);
    release_at(browser, cx, at);
}

fn windows(browser: &Browser) -> usize {
    browser.state().windows.len()
}

fn listed(browser: &Browser, tab: &TabId) -> bool {
    browser
        .state()
        .window(browser.window.as_str())
        .is_some_and(|w| w.tab_ids.contains(tab))
}

#[gpui::test]
fn the_split_drop_preview_paints_above_the_new_tab_search_box(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new()
            .set("interfaceStyle", "classic")
            .set("addressBar", "sidebar"),
    );
    browser.keys(cx, "cmd-t");
    let source = browser.active();
    browser.keys(cx, "cmd-t");
    browser.redraw(cx);
    motion_clock::advance(std::time::Duration::from_millis(500));
    browser.settle_rows(cx);
    let page = browser.drawn(cx, "page");
    let edge = point(page.left() + px(24.), page.center().y);
    let preview = hover_row_over(&browser, cx, &source, edge).expect("a split preview");
    let search = browser.drawn(cx, "ntp-bar");
    assert!(preview.intersects(&search));
    let label = browser.drawn(cx, "pane-drop-label");
    assert!((label.center().x - preview.center().x).abs() <= px(1.));
    assert!((label.center().y - preview.center().y).abs() <= px(1.));
    cx.in_window(browser.handle.into(), |_, window, _| {
        let scene = window.rendered_scene().flatten_groups();
        let surface = |bounds: Bounds<Pixels>, minimum_alpha: f32| {
            let expected = bounds.scale(window.scale_factor());
            scene
                .quads
                .iter()
                .filter(|quad| {
                    (minimum_alpha == 0.
                        || quad
                            .background
                            .as_solid()
                            .is_some_and(|fill| fill.a >= minimum_alpha))
                        && (quad.bounds.left() - expected.left()).0.abs() <= 1.
                        && (quad.bounds.top() - expected.top()).0.abs() <= 1.
                        && (quad.bounds.size.width - expected.size.width).0.abs() <= 1.
                        && (quad.bounds.size.height - expected.size.height).0.abs() <= 2.
                })
                .map(|quad| quad.order)
                .max()
                .unwrap_or_else(|| {
                    let nearby: Vec<_> = scene
                        .quads
                        .iter()
                        .filter(|quad| quad.bounds.intersects(&expected))
                        .map(|quad| (quad.bounds, quad.order))
                        .collect();
                    panic!("missing surface at {bounds:?}, overlapping quads {nearby:?}")
                })
        };
        let search_order = surface(search, 0.);
        assert!(surface(preview, 0.) > search_order);
        assert!(surface(label, 0.9) > search_order);
    });
    release_at(&browser, cx, edge);
    assert_eq!(panes(&browser, &source).len(), 2);
}

fn assert_whole_pane_preview(
    browser: &Browser,
    cx: &mut TestAppContext,
    tab: &TabId,
    preview: Bounds<Pixels>,
) {
    let layout = browser.view(cx, |view| view.layout.unwrap());
    let pane = browser.drawn(cx, super::support::tab_selector("pane", tab));
    assert!(
        browser.bounds(cx, "split-focus-ring").is_none(),
        "only the drop outline should be visible"
    );
    assert_eq!(preview.left(), pane.left());
    assert_eq!(preview.right(), pane.right());
    assert_eq!(preview.top(), pane.top() - px(layout.toolbar));
    assert_eq!(preview.bottom(), pane.bottom());
    let card = crate::window::layout::Rect::new(
        f32::from(preview.left()),
        f32::from(preview.top()),
        f32::from(preview.size.width),
        f32::from(preview.size.height),
    );
    let expected = crate::primitives::pane_frame::pane_corners(
        card,
        [layout.width, layout.height],
        layout.window_edge_radius,
        layout.frame.inset > 0.,
        layout.frame.radius,
        0.,
    );
    cx.in_window(browser.handle.into(), |_, window, _| {
        let scale = window.scale_factor();
        let scene = window.rendered_scene().flatten_groups();
        let painted = scene
            .quads
            .iter()
            .filter(|quad| quad.bounds == preview.scale(scale) && quad.border_widths.left.0 > 0.)
            .max_by_key(|quad| quad.order)
            .expect("the drop highlight paints a border around the pane");
        assert_eq!(painted.corner_radii.map(|r| r.0 / scale), expected);
    });
}

#[gpui::test]
fn a_toolbar_swap_highlights_the_entire_destination_card(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let Split {
        browser,
        left,
        right,
        ..
    } = split_with_a_loose_tab(cx, 2);
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new()
            .set("addressBar", "toolbar")
            .set("pageFrame", 12),
    );
    browser.redraw(cx);
    assert!(browser.view(cx, |view| view.layout.unwrap().toolbar > 0.));
    let start = browser
        .drawn(
            cx,
            super::support::tab_selector("toolbar-pane-split", &left),
        )
        .center();
    let end = pane_middle(&browser, cx, 1, 2);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    browser.redraw(cx);
    visual.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::none());
    browser.redraw(cx);
    motion_clock::advance(crate::content::split_view::DROP_PREVIEW_FADE * 2);
    browser.redraw(cx);
    let preview = browser.drawn(cx, "pane-drop-preview");
    assert_whole_pane_preview(&browser, cx, &right, preview);
    release_at(&browser, cx, end);
    assert_eq!(panes(&browser, &left), vec![right, left.clone()]);
    browser.redraw(cx);
    assert!(browser.bounds(cx, "split-focus-ring").is_some());
}

#[gpui::test]
fn a_sidebar_tab_dropped_on_the_first_pane_takes_that_pane(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let Split {
        browser,
        left,
        right,
        loose,
    } = split_with_a_loose_tab(cx, 2);
    let (windows_before, tabs_before) = (windows(&browser), browser.tab_count());
    let middle = pane_middle(&browser, cx, 0, 2);
    let preview = hover_row_over(&browser, cx, &loose, middle).expect("a drop highlight");
    assert_whole_pane_preview(&browser, cx, &left, preview);
    release_at(&browser, cx, middle);
    assert_eq!(panes(&browser, &loose), vec![loose.clone(), right]);
    assert!(browser.state().split_of(left.as_str()).is_none());
    assert!(
        listed(&browser, &left),
        "the replaced tab stays in the list"
    );
    assert_eq!(
        browser.tab_count(),
        tabs_before,
        "no tab is closed or added"
    );
    assert_eq!(windows(&browser), windows_before, "no window tears off");
    assert_eq!(browser.active(), loose);
}

#[gpui::test]
fn a_sidebar_tab_dropped_on_the_second_pane_takes_that_pane(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let Split {
        browser,
        left,
        right,
        loose,
    } = split_with_a_loose_tab(cx, 2);
    let (windows_before, tabs_before) = (windows(&browser), browser.tab_count());
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("pageFrame", 0),
    );
    browser.redraw(cx);
    let target = pane_middle(&browser, cx, 1, 2);
    let preview = hover_row_over(&browser, cx, &loose, target).expect("a frameless highlight");
    assert_whole_pane_preview(&browser, cx, &right, preview);
    release_at(&browser, cx, target);
    assert_eq!(panes(&browser, &loose), vec![left, loose]);
    assert!(browser.state().split_of(right.as_str()).is_none());
    assert!(
        listed(&browser, &right),
        "the replaced tab stays in the list"
    );
    assert_eq!(browser.tab_count(), tabs_before);
    assert_eq!(windows(&browser), windows_before, "no window tears off");
}

#[gpui::test]
fn a_full_split_takes_a_sidebar_tab_on_a_pane_and_still_rejects_new_panes(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let Split {
        browser,
        left,
        right,
        loose,
    } = split_with_a_loose_tab(cx, ardia_state::splits::MAX_SPLIT_PANES);
    let full = panes(&browser, &left);
    let windows_before = windows(&browser);
    let page = browser.drawn(cx, "split-view");
    let edge = point(page.origin.x + px(8.), page.center().y);
    let preview = hover_row_over(&browser, cx, &loose, edge).expect("a drop highlight");
    assert!(
        preview.origin.x < page.origin.x + px(16.)
            && preview.size.width > page.size.width / 3.0 - px(40.),
        "a full split offers the whole pane, never a new edge: {preview:?}"
    );
    release_at(&browser, cx, edge);
    let mut expected = full;
    expected[0] = loose.clone();
    assert_eq!(panes(&browser, &loose), expected);
    assert!(listed(&browser, &left));
    assert!(panes(&browser, &right).contains(&right));
    assert_eq!(windows(&browser), windows_before, "no window tears off");
}

#[gpui::test]
fn a_pane_chip_dropped_on_its_own_pane_changes_nothing(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let Split {
        browser,
        left,
        right,
        ..
    } = split_with_a_loose_tab(cx, 2);
    let (windows_before, tabs_before) = (windows(&browser), browser.tab_count());
    let own = pane_middle(&browser, cx, 1, 2);
    let start = chip(&browser, cx, &right);
    assert!(
        hover_from(&browser, cx, start, &right, own).is_none(),
        "its own pane offers no drop"
    );
    release_at(&browser, cx, own);
    assert_eq!(panes(&browser, &left), vec![left.clone(), right.clone()]);
    assert_eq!(windows(&browser), windows_before, "no window tears off");
    assert_eq!(browser.tab_count(), tabs_before);
}

#[gpui::test]
fn a_pane_chip_dropped_on_the_other_pane_swaps_them(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let Split {
        browser,
        left,
        right,
        ..
    } = split_with_a_loose_tab(cx, 2);
    let (windows_before, tabs_before) = (windows(&browser), browser.tab_count());
    let other = pane_middle(&browser, cx, 0, 2);
    let start = chip(&browser, cx, &right);
    let preview = hover_from(&browser, cx, start, &right, other).expect("the swap highlight");
    assert_whole_pane_preview(&browser, cx, &left, preview);
    release_at(&browser, cx, other);
    assert_eq!(panes(&browser, &left), vec![right.clone(), left.clone()]);
    assert_eq!(windows(&browser), windows_before);
    assert_eq!(browser.tab_count(), tabs_before);
}

#[gpui::test]
fn a_pinned_tab_dropped_on_a_pane_takes_it_and_stays_pinned(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let Split {
        browser,
        left,
        right,
        loose,
    } = split_with_a_loose_tab(cx, 2);
    browser.pin_tabs(cx, vec![loose.clone()], Some(TabPin::Row));
    browser.redraw(cx);
    browser.settle_rows(cx);
    let windows_before = windows(&browser);
    let target = pane_middle(&browser, cx, 1, 2);
    drop_row_on(&browser, cx, &loose, target);
    assert_eq!(panes(&browser, &loose), vec![left, loose.clone()]);
    assert!(listed(&browser, &right));
    assert_eq!(windows(&browser), windows_before);
}

#[gpui::test]
fn replacing_a_pane_keeps_the_replaced_tab_open(cx: &mut TestAppContext) {
    let Split {
        browser,
        left,
        right,
        loose,
    } = split_with_a_loose_tab(cx, 2);
    let tabs_before = browser.tab_count();
    browser.act(
        cx,
        Action::PutTabInPane {
            pane: left.clone(),
            tab: loose.clone(),
        },
    );
    assert_eq!(panes(&browser, &right), vec![loose.clone(), right.clone()]);
    assert!(browser.state().tab(left.as_str()).is_some());
    assert!(listed(&browser, &left));
    assert_eq!(browser.tab_count(), tabs_before);
    let rejected = crate::UiHost::store(&*browser.host).dispatch(Action::PutTabInPane {
        pane: loose,
        tab: right,
    });
    assert!(rejected.is_err(), "a pane's own split mate can't take it");
}

#[gpui::test]
fn a_top_app_put_in_a_pane_puts_a_copy_and_stays_a_top_app(cx: &mut TestAppContext) {
    let Split {
        browser,
        left,
        right,
        loose,
    } = split_with_a_loose_tab(cx, 2);
    browser.pin_tabs(cx, vec![loose.clone()], Some(TabPin::TILE));
    browser.act(
        cx,
        Action::PutTabInPane {
            pane: right.clone(),
            tab: loose.clone(),
        },
    );
    let held = panes(&browser, &left);
    assert_eq!(held.len(), 2);
    assert_eq!(held[0], left);
    let copy = held[1].clone();
    assert_ne!(copy, loose, "the pane takes a copy, not the Top App itself");
    let state = browser.state();
    assert_eq!(
        state.tab(copy.as_str()).map(|t| t.url.clone()),
        state.tab(loose.as_str()).map(|t| t.url.clone())
    );
    assert!(state.tab(copy.as_str()).is_some_and(|t| t.pin.is_none()));
    assert!(
        state
            .tab(loose.as_str())
            .and_then(|t| t.pin.clone())
            .is_some_and(|pin| pin.is_tile()),
        "the Top App stays in Top Apps"
    );
    assert!(state.split_of(loose.as_str()).is_none());
    assert!(listed(&browser, &right));
}

#[gpui::test]
fn a_tab_from_another_profile_offers_no_pane(cx: &mut TestAppContext) {
    let Split {
        browser,
        left,
        right,
        loose,
    } = split_with_a_loose_tab(cx, 2);
    let home = browser.profile();
    browser.create_profile(cx, "Work", None);
    let work = browser
        .state()
        .profile_order
        .iter()
        .find(|p| **p != home)
        .cloned()
        .expect("the work profile");
    browser.switch_profile(cx, &work);
    let stranger = browser.new_tab(cx, "https://work.test/");
    browser.switch_profile(cx, &home);
    let state = browser.state();
    let window = state
        .window(browser.window.as_str())
        .expect("window")
        .clone();
    assert!(window.tab_ids.contains(&stranger), "the window holds it");
    assert_eq!(
        state.tab(stranger.as_str()).map(|t| t.profile_id.clone()),
        Some(work)
    );
    let ctx = crate::content::split_view::DropContext::new(&state, &window);
    let page = crate::window::layout::Rect::new(0.0, 0.0, 1000.0, 600.0);
    let panes = vec![
        (
            left.clone(),
            crate::window::layout::Rect::new(0.0, 0.0, 496.0, page.h),
        ),
        (
            right,
            crate::window::layout::Rect::new(504.0, 0.0, 496.0, page.h),
        ),
    ];
    assert!(
        crate::content::split_view::drop_rules(&ctx, &panes, &loose).is_some(),
        "a tab of the window's own profile is offered the panes"
    );
    assert!(crate::content::split_view::drop_rules(&ctx, &panes, &stranger).is_none());
    let refused = crate::UiHost::store(&*browser.host).dispatch(Action::PutTabInPane {
        pane: left,
        tab: stranger,
    });
    assert!(
        refused.is_err(),
        "the store refuses a pane from another profile"
    );
}

fn two_splits(cx: &mut TestAppContext, source: usize) -> (Browser, Vec<TabId>, Vec<TabId>) {
    let browser = Browser::open(cx);
    let shown = vec![browser.active(), browser.new_tab(cx, "https://a2.test/")];
    let other: Vec<TabId> = (0..source)
        .map(|i| browser.new_tab(cx, &format!("https://b{i}.test/")))
        .collect();
    for tabs in [&shown, &other] {
        browser.split_tabs(cx, tabs.clone(), Orientation::Horizontal);
    }
    browser.activate_tab(cx, &shown[0]);
    browser.redraw(cx);
    browser.settle_rows(cx);
    (browser, shown, other)
}

fn a_pane_from_another_split_takes_a_pane(cx: &mut TestAppContext, source: usize) {
    let _clock = SteppedClock::start();
    let (browser, shown, other) = two_splits(cx, source);
    let windows_before = windows(&browser);
    let target = pane_middle(&browser, cx, 1, 2);
    let start = chip(&browser, cx, &other[0]);
    hover_from(&browser, cx, start, &other[0], target).expect("the replace highlight");
    release_at(&browser, cx, target);
    assert_eq!(
        panes(&browser, &shown[0]),
        vec![shown[0].clone(), other[0].clone()]
    );
    assert!(listed(&browser, &shown[1]));
    assert!(browser.state().split_of(shown[1].as_str()).is_none());
    let rest = if source > 2 {
        other[1..].to_vec()
    } else {
        Vec::new()
    };
    assert_eq!(
        panes(&browser, &other[1]),
        rest,
        "the source split keeps the rest"
    );
    assert!(listed(&browser, &other[1]));
    assert_eq!(windows(&browser), windows_before, "no window tears off");
}

#[gpui::test]
fn a_pane_from_another_two_pane_split_takes_a_pane(cx: &mut TestAppContext) {
    a_pane_from_another_split_takes_a_pane(cx, 2);
}

#[gpui::test]
fn a_pane_from_another_three_pane_split_takes_a_pane(cx: &mut TestAppContext) {
    a_pane_from_another_split_takes_a_pane(cx, 3);
}

#[gpui::test]
fn a_release_on_a_full_split_divider_neither_replaces_nor_tears_off(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let Split {
        browser,
        left,
        loose,
        ..
    } = split_with_a_loose_tab(cx, ardia_state::splits::MAX_SPLIT_PANES);
    let full = panes(&browser, &left);
    let (windows_before, tabs_before) = (windows(&browser), browser.tab_count());
    let handle = browser.drawn(cx, "split-handle-0");
    let page = browser.drawn(cx, "split-view");
    let divider = point(handle.center().x, page.center().y);
    hover_row_over(&browser, cx, &loose, divider);
    release_at(&browser, cx, divider);
    assert_eq!(panes(&browser, &left), full);
    assert!(browser.state().split_of(loose.as_str()).is_none());
    assert_eq!(windows(&browser), windows_before, "no window tears off");
    assert_eq!(browser.tab_count(), tabs_before);
}

#[gpui::test]
fn a_tab_put_in_a_pane_leaves_the_split_where_it_was(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let incoming = browser.active();
    let unrelated = browser.new_tab(cx, "https://unrelated.test/");
    let a = browser.new_tab(cx, "https://a.test/");
    let b = browser.new_tab(cx, "https://b.test/");
    browser.split_tabs(cx, vec![a.clone(), b.clone()], Orientation::Horizontal);
    assert_eq!(
        order(&browser),
        vec![incoming.clone(), unrelated.clone(), a.clone(), b.clone()]
    );
    browser.act(
        cx,
        Action::PutTabInPane {
            pane: a.clone(),
            tab: incoming.clone(),
        },
    );
    assert_eq!(panes(&browser, &b), vec![incoming.clone(), b.clone()]);
    assert_eq!(order(&browser), vec![unrelated, incoming, b, a]);
}

#[gpui::test]
fn a_tab_put_in_a_pane_of_a_folder_leaves_the_folder_where_it_was(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let incoming = browser.active();
    let unrelated = browser.new_tab(cx, "https://unrelated.test/");
    let a = browser.new_tab(cx, "https://a.test/");
    let b = browser.new_tab(cx, "https://b.test/");
    browser.create_group(cx, vec![a.clone(), b.clone()], "Folder".to_owned());
    browser.split_tabs(cx, vec![a.clone(), b.clone()], Orientation::Horizontal);
    let folder = browser
        .state()
        .group_of(a.as_str())
        .map(|g| g.id.clone())
        .expect("a folder");
    let before = order(&browser);
    assert_eq!(before.first(), Some(&incoming));
    browser.act(
        cx,
        Action::PutTabInPane {
            pane: a.clone(),
            tab: incoming.clone(),
        },
    );
    assert_eq!(panes(&browser, &b), vec![incoming.clone(), b.clone()]);
    let after = order(&browser);
    assert_eq!(
        after[0], unrelated,
        "the folder stays below the unrelated tab"
    );
    let state = browser.state();
    for tab in [&incoming, &b, &a] {
        assert_eq!(
            state.group_of(tab.as_str()).map(|g| g.id.clone()).as_ref(),
            Some(&folder),
            "{tab:?} stays in the folder"
        );
    }
}

fn picks(sharing: &crate::tests::sharing::Sharing) -> u64 {
    ardia_telemetry::counts::take(sharing.on.as_ref())
        .get("tab_strip_picks")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0)
}

fn strip_chip(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) -> Bounds<Pixels> {
    browser.drawn(cx, Box::leak(format!("strip-tab:{tab}").into_boxed_str()))
}

#[gpui::test]
fn a_strip_tab_clicked_beside_a_split_counts_its_pick_and_guards_its_close(
    cx: &mut TestAppContext,
) {
    let _clock = SteppedClock::start();
    let sharing = crate::tests::sharing::on("split-replace-strip-pick");
    let Split {
        browser,
        loose,
        right,
        left,
    } = split_with_a_loose_tab(cx, 2);
    browser.set_tab_layout(cx, ardia_state::model::TabLayout::Top);
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("tabStripMode", "classic"),
    );
    browser.settle_strip(cx);
    let _ = picks(&sharing);
    let dragged = browser.new_tab(cx, "https://dragged.test/");
    browser.activate_tab(cx, &left);
    browser.settle_strip(cx);
    let target = pane_middle(&browser, cx, 1, 2);
    let start = strip_chip(&browser, cx, &dragged).center();
    hover_from(&browser, cx, start, &dragged, target).expect("the replace highlight");
    release_at(&browser, cx, target);
    assert_eq!(panes(&browser, &left), vec![left.clone(), dragged.clone()]);
    assert!(listed(&browser, &right));
    assert_eq!(picks(&sharing), 0, "a drag is not a pick");
    browser.settle_strip(cx);
    let chip = strip_chip(&browser, cx, &loose).center();
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_click(chip, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(browser.active(), loose, "the click picks the tab");
    assert_eq!(picks(&sharing), 1, "the click counts as a strip pick");
    assert!(
        crate::sidebar::tab_strip::switched_by_press_within(
            browser.window.as_str(),
            &loose,
            crate::sidebar::tab_strip::CLOSE_AFTER_SELECT_GUARD,
            chip,
        ),
        "a close click right after the pick is ignored"
    );
}
