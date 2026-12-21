use std::time::Duration;

use ardia_state::windows::Popover;
use ardia_state::{Action, NewTab};
use gpui::{Modifiers, MouseButton, TestAppContext, point, px};

use super::support::{Browser, InWindow, SteppedClock, peeking};
use super::usage_sharing::sharing_on;
use crate::UiHost;
use crate::msg::Msg;

pub(super) fn hide_sidebar(browser: &Browser, cx: &mut TestAppContext) {
    browser.keys(cx, "cmd-s");
    browser.update(cx, |view, _, _| view.snap_dock(0.0));
    browser.redraw(cx);
}

fn peek_then_leave(
    browser: &Browser,
    cx: &mut TestAppContext,
    while_out: impl FnOnce(&Browser, &mut TestAppContext),
) {
    browser.update(cx, |view, window, cx| {
        view.handle(Msg::EdgeHover(false), window, cx);
        view.handle(Msg::EdgeHover(true), window, cx);
    });
    cx.run_until_parked();
    assert!(peeking(browser));
    while_out(browser, cx);
    browser.update(cx, |view, window, cx| {
        view.handle(Msg::EdgeHover(false), window, cx);
    });
    both_clocks_pass(cx, Duration::from_millis(400));
    browser.redraw(cx);
}

fn both_clocks_pass(cx: &mut TestAppContext, by: Duration) {
    assert!(
        crate::sidebar::motion_clock::stepped(),
        "the peek closes on the motion clock; hold a SteppedClock first"
    );
    crate::sidebar::motion_clock::advance(by);
    cx.executor().advance_clock(by);
    cx.run_until_parked();
}

fn settles(browser: &Browser, cx: &mut TestAppContext) {
    browser.redraw(cx);
    both_clocks_pass(cx, Duration::from_millis(400));
    browser.redraw(cx);
}

pub(super) fn peek_out(browser: &Browser, cx: &mut TestAppContext) {
    browser.update(cx, |view, window, cx| {
        view.handle(Msg::EdgeHover(false), window, cx);
        view.handle(Msg::EdgeHover(true), window, cx);
        view.peek.snap(1.0);
    });
    browser.redraw(cx);
    assert!(peeking(browser));
}

fn put_sidebar_on(browser: &Browser, cx: &mut TestAppContext, side: &str) {
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("sidebarSide", side),
    );
}

fn drag_the_edge_of(
    browser: &Browser,
    cx: &mut TestAppContext,
    panel: &'static str,
    trailing: bool,
    press_outside: bool,
    by: f32,
) {
    let bounds = browser.drawn(cx, panel);
    let handle = browser.drawn(cx, "sidebar-resize");
    let edge = if trailing {
        bounds.origin.x
    } else {
        bounds.origin.x + bounds.size.width
    };
    assert!(
        handle.origin.x < edge && handle.origin.x + handle.size.width > edge,
        "the resize edge straddles the sidebar's edge"
    );
    let before = browser.state().settings.sidebar_width;
    let inward = if trailing { 2.0 } else { -2.0 };
    let offset = if press_outside { -inward } else { inward };
    let from = point(edge + px(offset), handle.center().y);
    let to = point(from.x + px(by), from.y);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(from, None, Modifiers::none());
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        point(from.x + px(by / 2.0), from.y),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    let after = browser.state().settings.sidebar_width;
    let grew = if trailing { -by } else { by };
    assert!(
        (after - before - f64::from(grew)).abs() < 1.0,
        "dragging the edge by {by} took the width from {before} to {after}"
    );
    let resized = browser.drawn(cx, panel);
    assert!((f32::from(resized.size.width) - after as f32).abs() < 1.0);
}

fn drag_the_floating_edge(
    browser: &Browser,
    cx: &mut TestAppContext,
    tag: &str,
    side: &str,
    frame: u32,
    by: f32,
) {
    let sharing = sharing_on(tag);
    browser.host.set_native_views(
        browser.active(),
        Some(ardia_engine::NativeViewHandle(
            0x4200_0200 as *mut std::ffi::c_void,
        )),
        None,
    );
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("pageFrame", frame),
    );
    put_sidebar_on(browser, cx, side);
    hide_sidebar(browser, cx);
    peek_out(browser, cx);
    let trailing = side == "right";
    let panel = browser.drawn(cx, "peek-sidebar");
    let (edge, outward) = if trailing {
        (panel.origin.x, -1.0)
    } else {
        (panel.origin.x + panel.size.width, 1.0)
    };
    let y = panel.center().y;
    assert_eq!(
        cx.hit_test_native_view(browser.handle.into(), point(edge + px(2.0 * outward), y)),
        None,
        "the page doesn't take the pointer on the edge's page-side half, so the resize cursor shows"
    );
    assert!(
        cx.hit_test_native_view(browser.handle.into(), point(edge + px(10.0 * outward), y))
            .is_some(),
        "the page takes the pointer past the edge"
    );
    drag_the_edge_of(browser, cx, "peek-sidebar", trailing, false, by);
    assert!(peeking(browser), "the floating sidebar stayed out");
    drag_the_edge_of(browser, cx, "peek-sidebar", trailing, true, by / 3.0);
    assert!(peeking(browser), "the floating sidebar stayed out");
    assert_eq!(sharing.take_one("sidebar_peek_resizes"), 2);
}

#[gpui::test]
fn dragging_the_floating_left_sidebar_edge_resizes_it(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    drag_the_floating_edge(&browser, cx, "floating-resize-left", "left", 9, 60.0);
}

#[gpui::test]
fn dragging_the_floating_right_sidebar_edge_resizes_it(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    drag_the_floating_edge(&browser, cx, "floating-resize-right", "right", 9, -60.0);
}

#[gpui::test]
fn dragging_the_floating_right_sidebar_edge_resizes_it_without_a_page_frame(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    drag_the_floating_edge(
        &browser,
        cx,
        "floating-resize-right-frameless",
        "right",
        0,
        -60.0,
    );
}

#[gpui::test]
fn dragging_the_docked_sidebar_edge_still_resizes_it_on_either_side(cx: &mut TestAppContext) {
    for (side, by) in [("left", -20.0), ("right", 20.0)] {
        let browser = Browser::open(cx);
        put_sidebar_on(&browser, cx, side);
        browser.redraw(cx);
        drag_the_edge_of(&browser, cx, "sidebar", side == "right", false, by);
    }
}

#[gpui::test]
fn double_clicking_the_floating_sidebar_edge_resets_its_width(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    drag_the_floating_edge(&browser, cx, "floating-resize-reset", "left", 9, 60.0);
    assert!(browser.state().settings.sidebar_width > 240.0);
    double_click_the_edge(&browser, cx);
    assert_eq!(
        browser.state().settings.sidebar_width,
        f64::from(ardia_theme::layout::DEFAULT_SIDEBAR_WIDTH)
    );
}

fn double_click_the_edge(browser: &Browser, cx: &mut TestAppContext) {
    let handle = browser.drawn(cx, "sidebar-resize");
    let mut visual = browser.visual(cx);
    visual.simulate_click(handle.center(), Modifiers::none());
    visual.simulate_event(gpui::MouseDownEvent {
        button: MouseButton::Left,
        position: handle.center(),
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    visual.simulate_event(gpui::MouseUpEvent {
        button: MouseButton::Left,
        position: handle.center(),
        modifiers: Modifiers::none(),
        click_count: 2,
    });
    visual.run_until_parked();
    browser.redraw(cx);
}

fn returns_home_to(browser: &Browser, cx: &mut TestAppContext, panel: &'static str, home: f32) {
    assert_ne!(browser.state().settings.sidebar_width, f64::from(home));
    double_click_the_edge(browser, cx);
    assert_eq!(browser.state().settings.sidebar_width, f64::from(home));
    let shown = browser.drawn(cx, panel);
    assert!(
        (f32::from(shown.size.width) - home).abs() < 1.0,
        "the sidebar shows {:?} wide after a double-click, not {home}",
        shown.size.width
    );
}

const THEMED_WIDTH: f32 = 236.0;

fn wear_a_sidebar_width() -> super::theme_layout::ThreadLook {
    super::theme_layout::wear(serde_json::json!({"metrics": {"sidebarWidth": THEMED_WIDTH}}))
}

#[gpui::test]
fn double_clicking_the_docked_sidebar_edge_returns_to_the_themes_width(cx: &mut TestAppContext) {
    let _look = wear_a_sidebar_width();
    for (side, by) in [("left", 80.0), ("right", -80.0)] {
        let browser = Browser::open(cx);
        put_sidebar_on(&browser, cx, side);
        browser.redraw(cx);
        drag_the_edge_of(&browser, cx, "sidebar", side == "right", false, by);
        returns_home_to(&browser, cx, "sidebar", THEMED_WIDTH);
    }
}

#[gpui::test]
fn double_clicking_the_floating_sidebar_edge_returns_to_the_themes_width(cx: &mut TestAppContext) {
    let _look = wear_a_sidebar_width();
    for (side, tag, by) in [
        ("left", "floating-resize-themed-reset-left", 60.0),
        ("right", "floating-resize-themed-reset-right", -60.0),
    ] {
        let browser = Browser::open(cx);
        drag_the_floating_edge(&browser, cx, tag, side, 9, by);
        returns_home_to(&browser, cx, "peek-sidebar", THEMED_WIDTH);
        assert!(peeking(&browser), "the floating sidebar stayed out");
    }
}

#[gpui::test]
fn double_clicking_the_sidebar_edge_without_a_theme_width_returns_to_ardias_default(
    cx: &mut TestAppContext,
) {
    let _look = super::theme_layout::wear(serde_json::json!({"metrics": {"rowHeight": 30}}));
    for (side, by) in [("left", 80.0), ("right", -80.0)] {
        let browser = Browser::open(cx);
        put_sidebar_on(&browser, cx, side);
        browser.redraw(cx);
        drag_the_edge_of(&browser, cx, "sidebar", side == "right", false, by);
        returns_home_to(
            &browser,
            cx,
            "sidebar",
            ardia_theme::layout::DEFAULT_SIDEBAR_WIDTH,
        );
    }
}

#[gpui::test]
fn resizing_the_floating_sidebar_past_its_edge_keeps_it_out(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    hide_sidebar(&browser, cx);
    peek_then_leave(&browser, cx, |browser, cx| {
        browser.update(cx, |view, window, cx| {
            view.handle(Msg::SidebarWidth(420.0), window, cx);
        });
        cx.run_until_parked();
    });
    assert!(peeking(&browser), "the peek closed mid-resize");
    browser.update(cx, |view, window, cx| {
        view.handle(Msg::SidebarResized, window, cx);
    });
    settles(&browser, cx);
    assert!(!peeking(&browser));
}

#[gpui::test]
fn the_downloads_popover_keeps_the_floating_sidebar_out(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    hide_sidebar(&browser, cx);
    peek_then_leave(&browser, cx, |browser, cx| {
        browser.set_popover(cx, Some(Popover::Downloads));
    });
    assert!(peeking(&browser), "the peek closed under Downloads");
    browser.set_popover(cx, None);
    settles(&browser, cx);
    assert!(!peeking(&browser));
}

#[gpui::test]
fn site_controls_hold_the_peek_only_with_the_address_field_in_the_sidebar(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.set_popover(cx, Some(Popover::SiteControls));
    assert!(!browser.view(cx, |view| view.peek_holders().popover));
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("addressBar", "sidebar"),
    );
    browser.redraw(cx);
    assert!(browser.view(cx, |view| view.peek_holders().popover));
}

#[gpui::test]
fn an_empty_window_floats_the_hidden_sidebar_out_and_holds_it(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    hide_sidebar(&browser, cx);
    assert!(!peeking(&browser));
    let blank = browser
        .host
        .store()
        .dispatch(Action::NewTab {
            window: browser.window.clone(),
            tab: NewTab::default(),
        })
        .expect("a new tab")
        .tab
        .expect("a tab id");
    let first = browser
        .state()
        .view_tabs(browser.window.as_str(), None)
        .iter()
        .find(|t| t.id != blank)
        .map(|t| t.id.clone())
        .expect("the first tab");
    browser.close_tabs(cx, vec![first]);
    settles(&browser, cx);
    assert!(
        peeking(&browser),
        "an empty window did not show the sidebar"
    );
    browser.update(cx, |view, window, cx| {
        view.handle(Msg::EdgeHover(true), window, cx);
        view.handle(Msg::EdgeHover(false), window, cx);
    });
    settles(&browser, cx);
    assert!(peeking(&browser), "the empty window's peek closed");
    browser.act(
        cx,
        Action::Navigate {
            tab: blank,
            input: "https://example.com/next".into(),
        },
    );
    settles(&browser, cx);
    assert!(
        !peeking(&browser),
        "the peek stayed after the window got a page"
    );
}

#[gpui::test]
fn the_revealed_sidebar_sits_above_an_open_peek(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let other = browser.active();
    let front = browser.new_tab(cx, "https://under-peek.test/");
    browser.activate_tab(cx, &front);
    hide_sidebar(&browser, cx);
    browser.open_peek(cx, "https://peek-under-sidebar.test", None);
    browser.open_peek_fully(cx);
    browser.update(cx, |view, window, cx| {
        view.handle(Msg::EdgeHover(false), window, cx);
        view.handle(Msg::EdgeHover(true), window, cx);
        view.peek.snap(1.0);
    });
    browser.redraw(cx);
    assert!(peeking(&browser));
    let row_selector: &'static str = format!("tab-row:{}", other.as_str()).leak();
    let row = browser.drawn(cx, row_selector);
    let overlay = browser.drawn(cx, "peek-overlay");
    let inside = gpui::point(row.right() - crate::scale::px(12.), row.center().y);
    assert!(
        overlay.contains(&inside),
        "the row lies over the Peek there: {row:?} {overlay:?}"
    );
    cx.executor().advance_clock(super::support::CLICK_REACH);
    browser.redraw(cx);
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_click(inside, gpui::Modifiers::none());
    visual.run_until_parked();
    assert_eq!(
        browser
            .state()
            .active_tab(browser.window.as_str())
            .map(|t| t.id.clone()),
        Some(other),
        "a click on the revealed sidebar's row reaches the row, not the Peek under it"
    );
}

fn peek_hovered(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser.update(cx, |view, _, _| view.ui.peek_hover)
}

fn move_to(browser: &Browser, cx: &mut TestAppContext, at: gpui::Point<gpui::Pixels>) {
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.run_until_parked();
}

#[gpui::test]
fn leaving_the_window_from_the_floating_sidebar_lets_it_close(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let page = browser.drawn(cx, "page").center();
    hide_sidebar(&browser, cx);
    assert!(browser.bounds(cx, "sidebar").is_none());
    move_to(&browser, cx, page);
    move_to(&browser, cx, point(px(1.), page.y));
    assert!(
        peeking(&browser),
        "moving to the edge floats the sidebar out"
    );
    browser.update(cx, |view, window, cx| {
        view.peek.snap(1.0);
        window.refresh();
        cx.notify();
    });
    browser.redraw(cx);
    let inside = browser.drawn(cx, "peek-sidebar").center();
    move_to(&browser, cx, inside);
    browser.redraw(cx);
    assert!(
        peek_hovered(&browser, cx),
        "the pointer rests on the sidebar"
    );

    crate::sidebar::motion_clock::step_by_hand();
    browser.visual(cx).simulate_event(gpui::MouseExitEvent {
        position: inside,
        ..Default::default()
    });
    let mut rehovered = false;
    let step = Duration::from_millis(20);
    for _ in 0..60 {
        crate::sidebar::motion_clock::advance(step);
        cx.executor().advance_clock(step);
        browser.redraw(cx);
        rehovered |= peek_hovered(&browser, cx);
    }
    let closed = !peeking(&browser) && browser.bounds(cx, "peek-sidebar").is_none();
    crate::sidebar::motion_clock::run_freely();
    assert!(
        !rehovered,
        "a repaint after the pointer left the window hovered the floating sidebar again"
    );
    assert!(
        closed,
        "the floating sidebar closes once the pointer leaves the window"
    );
}
type PageSlotFrames = Vec<(ardia_state::TabId, ardia_engine::Rect)>;

fn split_slots_as_the_floating_sidebar_covers_a_pane(
    cx: &mut TestAppContext,
    side: &str,
) -> (
    PageSlotFrames,
    PageSlotFrames,
    gpui::Bounds<gpui::Pixels>,
    gpui::Bounds<gpui::Pixels>,
) {
    let browser = Browser::open(cx);
    browser.host.enable_page_slots();
    browser
        .visual(cx)
        .simulate_resize(gpui::size(px(700.0), px(600.0)));
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new()
            .set("pageFrame", 9u8)
            .set("sidebarWidth", 390)
            .set("sidebarSide", side),
    );
    let first = browser.active();
    let second = browser.new_tab(cx, "https://second-pane.test/");
    for (tab, view) in [(&first, 0x4200_0400usize), (&second, 0x4200_0500usize)] {
        browser.host.set_native_views(
            tab.clone(),
            Some(ardia_engine::NativeViewHandle(
                view as *mut std::ffi::c_void,
            )),
            None,
        );
    }
    browser.split_tabs(
        cx,
        vec![first.clone(), second.clone()],
        ardia_state::model::Orientation::Horizontal,
    );
    browser.settle_split_motion(cx);
    let covered = if side == "left" { first } else { second };
    browser.activate_tab(cx, &covered);
    hide_sidebar(&browser, cx);
    browser.redraw(cx);
    let before = browser.host.measured_page_slots();
    peek_out(&browser, cx);
    let sidebar = browser.drawn(cx, "peek-sidebar");
    let split = browser.drawn(cx, "split-view");
    (before, browser.host.measured_page_slots(), sidebar, split)
}

fn assert_split_slots_hold(side: &str, cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (before, during, sidebar, split) =
        split_slots_as_the_floating_sidebar_covers_a_pane(cx, side);
    assert_eq!(
        before.len(),
        2,
        "{side}: both panes are measured: {before:?}"
    );
    let half = split.size.width / 2.0;
    let covers_a_pane = if side == "left" {
        sidebar.right() >= split.left() + half
    } else {
        sidebar.left() <= split.right() - half
    };
    assert!(
        covers_a_pane,
        "{side}: the floating sidebar covers a whole pane: {sidebar:?} {split:?}"
    );
    assert_eq!(
        during, before,
        "{side}: the floating sidebar only changes what is drawn, never a page's slot"
    );
}

#[gpui::test]
fn a_split_pane_under_the_floating_left_sidebar_keeps_its_slot(cx: &mut TestAppContext) {
    assert_split_slots_hold("left", cx);
}

#[gpui::test]
fn a_split_pane_under_the_floating_right_sidebar_keeps_its_slot(cx: &mut TestAppContext) {
    assert_split_slots_hold("right", cx);
}

fn peek_pages_before_and_beside_the_floating_sidebar(
    cx: &mut TestAppContext,
    side: &str,
) -> (Vec<NativeFrame>, Vec<NativeFrame>) {
    let browser = Browser::open(cx);
    browser
        .visual(cx)
        .simulate_resize(gpui::size(px(700.0), px(600.0)));
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new()
            .set("sidebarWidth", 390)
            .set("sidebarSide", side),
    );
    let front = browser.new_tab(cx, "https://under-peek.test/");
    browser.activate_tab(cx, &front);
    hide_sidebar(&browser, cx);
    browser.open_peek(cx, "https://peek.example/article", None);
    let peek = browser
        .state()
        .shown_peek(browser.window.as_str())
        .expect("a shown peek")
        .tab_id
        .clone();
    browser.host.set_native_views(
        peek.clone(),
        Some(ardia_engine::NativeViewHandle(
            0x4200_0700 as *mut std::ffi::c_void,
        )),
        None,
    );
    browser.host.set_retiring_page(
        peek,
        ardia_engine::NativeViewHandle(0x4200_0800 as *mut std::ffi::c_void),
        true,
    );
    browser.open_peek_fully(cx);
    let before = native_frames(&browser, cx);
    peek_out(&browser, cx);
    (before, native_frames(&browser, cx))
}

#[gpui::test]
fn the_floating_sidebar_leaves_a_peek_page_and_the_page_it_replaces_where_they_were(
    cx: &mut TestAppContext,
) {
    for side in ["left", "right"] {
        let (before, beside) = peek_pages_before_and_beside_the_floating_sidebar(cx, side);
        assert!(
            before.len() >= 2,
            "{side}: the arriving and the retiring Peek page are both drawn: {before:?}"
        );
        assert_eq!(
            beside, before,
            "{side}: the floating sidebar draws over the Peek pages and never moves or crops them"
        );
    }
}

type NativeFrame = (
    gpui::Bounds<gpui::ScaledPixels>,
    gpui::Bounds<gpui::ScaledPixels>,
);

fn native_frames(browser: &Browser, cx: &mut TestAppContext) -> Vec<NativeFrame> {
    cx.in_window(browser.handle.into(), |_, window, _| {
        window
            .rendered_scene()
            .flatten_groups()
            .attached_native_views()
            .map(|page| (page.bounds, page.content_mask.bounds))
            .collect()
    })
}

fn engine_slots(browser: &Browser) -> PageSlotFrames {
    browser.host.measured_page_slots()
}

#[derive(Clone, Copy, Debug)]
struct Drawn {
    page: gpui::Bounds<gpui::ScaledPixels>,
    sidebar: Option<gpui::Bounds<gpui::ScaledPixels>>,
    rendered_sidebar: Option<gpui::Bounds<gpui::Pixels>>,
}

fn drawn(browser: &Browser, cx: &mut TestAppContext) -> Drawn {
    browser.redraw(cx);
    let rendered_sidebar = browser.bounds(cx, "peek-sidebar");
    let sidebar = browser.update(cx, |view, _, _| {
        view.chrome_layout().and_then(|layout| layout.peek)
    });
    cx.in_window(browser.handle.into(), |_, window, _| {
        let scale = window.scale_factor();
        let scene = window.rendered_scene().flatten_groups();
        let page = scene
            .attached_native_views()
            .next()
            .expect("the native page");
        Drawn {
            page: page.bounds.intersect(&page.content_mask.bounds),
            sidebar: sidebar.map(|rect| {
                gpui::Bounds::new(
                    point(px(rect.x), px(rect.y)),
                    gpui::size(px(rect.w), px(rect.h)),
                )
                .scale(scale)
            }),
            rendered_sidebar,
        }
    })
}

fn tick(browser: &Browser, cx: &mut TestAppContext) -> Drawn {
    let frame = Duration::from_millis(16);
    crate::sidebar::motion_clock::advance(frame);
    cx.executor().advance_clock(frame);
    drawn(browser, cx)
}

fn hover_edge(browser: &Browser, cx: &mut TestAppContext, over: bool) {
    browser.update(cx, |view, window, cx| {
        if over {
            view.handle(Msg::EdgeHover(false), window, cx);
        }
        view.handle(Msg::EdgeHover(over), window, cx);
    });
}

fn floating_page(cx: &mut TestAppContext, side: &str) -> (Browser, Drawn) {
    let browser = Browser::open_with(cx, |host| host.enable_page_slots());
    browser.host.set_native_views(
        browser.active(),
        Some(ardia_engine::NativeViewHandle(
            0x4200_0700 as *mut std::ffi::c_void,
        )),
        None,
    );
    put_sidebar_on(&browser, cx, side);
    hide_sidebar(&browser, cx);
    let whole = drawn(&browser, cx);
    assert!(whole.sidebar.is_none(), "{side}: the sidebar starts hidden");
    (browser, whole)
}

#[gpui::test]
fn peeking_the_floating_sidebar_never_moves_or_crops_the_page(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for side in ["left", "right"] {
        let (browser, whole) = floating_page(cx, side);
        let whole_frames = native_frames(&browser, cx);
        let whole_slots = engine_slots(&browser);
        assert!(
            !whole_slots.is_empty(),
            "{side}: the engine is told the page's slot"
        );
        hover_edge(&browser, cx, true);
        let mut slid = Vec::new();
        let mut first_shown = None;
        for frame_index in 0..30 {
            let frame = tick(&browser, cx);
            assert_eq!(
                native_frames(&browser, cx),
                whole_frames,
                "{side}: frame {frame_index} of the slide in leaves the page's placement alone"
            );
            assert_eq!(
                engine_slots(&browser),
                whole_slots,
                "{side}: frame {frame_index} of the slide in never resizes, moves or crops the page's slot"
            );
            assert_eq!(frame.page, whole.page, "{side}: the page is never cropped");
            if let Some(sidebar) = frame.rendered_sidebar {
                first_shown.get_or_insert(frame_index);
                slid.push(sidebar.origin.x);
            }
            assert_eq!(
                frame.rendered_sidebar.is_some(),
                frame.sidebar.is_some(),
                "{side}: frame {frame_index} draws the floating sidebar wherever its layout places it"
            );
        }
        assert_eq!(
            first_shown,
            Some(0),
            "{side}: the sidebar starts sliding in on the first frame after the hover"
        );
        assert!(
            slid.windows(2).any(|pair| pair[0] != pair[1]),
            "{side}: the sidebar slid in over frames: {slid:?}"
        );
        hover_edge(&browser, cx, false);
        let mut gone = false;
        let mut leaving = Vec::new();
        for frame_index in 0..60 {
            let frame = tick(&browser, cx);
            assert_eq!(
                native_frames(&browser, cx),
                whole_frames,
                "{side}: frame {frame_index} of the slide out leaves the page's placement alone"
            );
            assert_eq!(
                engine_slots(&browser),
                whole_slots,
                "{side}: frame {frame_index} of the slide out never resizes, moves or crops the page's slot"
            );
            assert_eq!(frame.page, whole.page, "{side}: the page is never cropped");
            match frame.rendered_sidebar {
                Some(sidebar) if !gone => leaving.push(sidebar.origin.x),
                Some(_) => panic!("{side}: the sidebar never comes back after it left"),
                None => gone = true,
            }
        }
        assert!(gone, "{side}: the sidebar slid away");
        let toward_edge = |pair: &[gpui::Pixels]| {
            if side == "left" {
                pair[1] < pair[0]
            } else {
                pair[1] > pair[0]
            }
        };
        assert!(
            leaving.windows(2).any(toward_edge),
            "{side}: the sidebar is drawn moving toward its edge before it is gone, never snapped away: {leaving:?}"
        );
    }
}

#[gpui::test]
fn new_and_torn_off_windows_reveal_their_own_auto_hidden_sidebar(cx: &mut TestAppContext) {
    use crate::sidebar::edge_peek::SidebarEdgeEvent;
    let _clock = SteppedClock::start();
    for tear_off in [false, true] {
        let first = Browser::open(cx);
        if tear_off {
            first.new_tab(cx, "https://second.test/");
            hide_sidebar(&first, cx);
            first.run(cx, "moveTabToWindow:new");
        } else {
            first.patch(
                cx,
                ardia_state::settings::SettingsPatch::new().set("autoHideTabs", true),
            );
            first.keys(cx, "cmd-n");
        }
        let id = first.state().window_order[1].clone();
        let second = Browser::show(cx, first.host.clone(), id);
        if !tear_off {
            second.new_tab(cx, "https://second.test/");
        }
        settles(&second, cx);
        assert!(second.state().auto_hides_tabs(second.window.as_str()));
        assert!(!peeking(&second));
        for over in [true, false] {
            assert!(second.host.native_sidebar_edge(
                &second.window,
                SidebarEdgeEvent {
                    over,
                    point: [if over { -8. } else { 480. }, 300.],
                    ..Default::default()
                }
            ));
            cx.run_until_parked();
            settles(&second, cx);
            assert_eq!(peeking(&second), over);
            assert_eq!(second.bounds(cx, "peek-sidebar").is_some(), over);
            assert!(!peeking(&first));
        }
        second.remove_window(cx);
        first.remove_window(cx);
    }
}
