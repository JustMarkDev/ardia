use std::time::Duration;

use ardia_state::settings::SettingsPatch;
use gpui::{Bounds, Pixels, TestAppContext};

use super::support::{Browser, InWindow, SteppedClock, peeking};
use crate::msg::Msg;

#[derive(Clone, Copy, Debug)]
struct Frame {
    sidebar: Option<Bounds<Pixels>>,
    page_edge: f32,
}

fn sidebar_drawn(browser: &Browser, cx: &mut TestAppContext) -> Option<Bounds<Pixels>> {
    browser
        .bounds(cx, "peek-sidebar")
        .or_else(|| browser.bounds(cx, "sidebar"))
}

fn frame(browser: &Browser, cx: &mut TestAppContext, trailing: bool) -> Frame {
    browser.redraw(cx);
    let sidebar = sidebar_drawn(browser, cx);
    let page_edge = cx.in_window(browser.handle.into(), |_, window, _| {
        let scale = window.scale_factor();
        let scene = window.rendered_scene().flatten_groups();
        let page = scene
            .attached_native_views()
            .next()
            .expect("the native page");
        let shown = page.bounds.intersect(&page.content_mask.bounds);
        let edge = if trailing {
            shown.origin.x + shown.size.width
        } else {
            shown.origin.x
        };
        edge.0 / scale
    });
    Frame { sidebar, page_edge }
}

fn tick(browser: &Browser, cx: &mut TestAppContext, trailing: bool) -> Frame {
    let step = Duration::from_millis(8);
    crate::sidebar::motion_clock::advance(step);
    cx.executor().advance_clock(step);
    frame(browser, cx, trailing)
}

fn floating_sidebar_over_a_page(
    cx: &mut TestAppContext,
    arc: bool,
    side: &str,
    shown: f32,
) -> Browser {
    let browser = Browser::open_with(cx, |host| host.enable_page_slots());
    browser.host.set_native_views(
        browser.active(),
        Some(ardia_engine::NativeViewHandle(
            0x4200_0900 as *mut std::ffi::c_void,
        )),
        None,
    );
    browser.patch(
        cx,
        SettingsPatch::new()
            .set("sidebarSide", side)
            .set("addressBar", if arc { "sidebar" } else { "toolbar" }),
    );
    browser.keys(cx, "cmd-s");
    browser.update(cx, |view, _, _| view.dock.snap(0.0));
    browser.redraw(cx);
    browser.update(cx, |view, window, cx| {
        view.handle(Msg::EdgeHover(false), window, cx);
        view.handle(Msg::EdgeHover(true), window, cx);
        view.peek.snap(shown);
    });
    browser.redraw(cx);
    assert!(peeking(&browser), "{side}: the floating sidebar is out");
    browser
}

fn steady(values: &[f32], from: f32, to: f32) -> bool {
    let toward = (to - from).signum();
    values
        .windows(2)
        .all(|pair| (pair[1] - pair[0]) * toward >= -0.01)
}

fn largest_step(values: &[f32]) -> f32 {
    values
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .fold(0.0, f32::max)
}

fn docks_in_one_motion(cx: &mut TestAppContext, arc: bool, side: &str, shown: f32) {
    let _clock = SteppedClock::start();
    let trailing = side == "right";
    let name = format!(
        "{} sidebar on the {side} shown {shown}",
        if arc { "arc" } else { "dia" }
    );
    let browser = floating_sidebar_over_a_page(cx, arc, side, shown);
    let start = frame(&browser, cx, trailing);
    let floating = start.sidebar.expect("the floating sidebar is drawn");
    browser.keys(cx, "cmd-s");
    let mut frames = vec![frame(&browser, cx, trailing)];
    let first = frames[0]
        .sidebar
        .unwrap_or_else(|| panic!("{name}: the sidebar is drawn the frame the dock starts"));
    assert!(
        (first.origin.x - floating.origin.x).abs() < px(0.5)
            && (first.origin.y - floating.origin.y).abs() < px(0.5),
        "{name}: the dock starts where the floating sidebar is, {first:?} vs {floating:?}"
    );
    assert!(
        (frames[0].page_edge - start.page_edge).abs() < 0.5,
        "{name}: the page edge starts where it was"
    );
    for _ in 0..60 {
        frames.push(tick(&browser, cx, trailing));
    }
    let docked = frames.last().copied().expect("frames");
    let landed = docked.sidebar.expect("the docked sidebar is drawn");
    assert!(
        browser.bounds(cx, "peek-sidebar").is_none(),
        "{name}: the sidebar lands docked"
    );
    assert_eq!(
        landed.origin.y,
        px(0.0),
        "{name}: the docked sidebar is full height"
    );
    let xs: Vec<f32> = frames
        .iter()
        .map(|f| {
            f.sidebar
                .expect("the sidebar is drawn every frame")
                .origin
                .x
                .as_f32()
        })
        .collect();
    let ys: Vec<f32> = frames
        .iter()
        .map(|f| {
            f.sidebar
                .expect("the sidebar is drawn every frame")
                .origin
                .y
                .as_f32()
        })
        .collect();
    let edges: Vec<f32> = frames.iter().map(|f| f.page_edge).collect();
    let (x0, x1) = (floating.origin.x.as_f32(), landed.origin.x.as_f32());
    let (y0, y1) = (floating.origin.y.as_f32(), landed.origin.y.as_f32());
    let (e0, e1) = (start.page_edge, docked.page_edge);
    assert!(
        (x1 - x0).abs() > 1.0,
        "{name}: the sidebar moves to the edge"
    );
    assert!((e1 - e0).abs() > 100.0, "{name}: the page makes room");
    assert!(
        steady(&xs, x0, x1),
        "{name}: the sidebar's x never turns back: {xs:?}"
    );
    assert!(
        steady(&ys, y0, y1),
        "{name}: the sidebar's y never turns back: {ys:?}"
    );
    assert!(
        steady(&edges, e0, e1),
        "{name}: the page edge never turns back: {edges:?}"
    );
    let between = |values: &[f32], from: f32, to: f32| {
        values
            .iter()
            .filter(|v| (**v - from).abs() > 0.5 && (**v - to).abs() > 0.5)
            .count()
    };
    assert!(
        between(&edges, e0, e1) >= 4,
        "{name}: the page edge passes through frames between, not a cut: {edges:?}"
    );
    assert!(
        between(&xs, x0, x1) >= 4,
        "{name}: the sidebar passes through frames between, not a cut: {xs:?}"
    );
    assert!(
        largest_step(&edges) < 0.4 * (e1 - e0).abs(),
        "{name}: no single frame carries the page most of the way: {edges:?}"
    );
    assert!(
        largest_step(&xs) < 0.6 * (x1 - x0).abs(),
        "{name}: no single frame carries the sidebar most of the way: {xs:?}"
    );
}

#[gpui::test]
fn docking_the_floating_arc_sidebar_on_the_left_moves_it_and_the_page_in_one_motion(
    cx: &mut TestAppContext,
) {
    docks_in_one_motion(cx, true, "left", 1.0);
}

#[gpui::test]
fn docking_the_floating_arc_sidebar_on_the_right_moves_it_and_the_page_in_one_motion(
    cx: &mut TestAppContext,
) {
    docks_in_one_motion(cx, true, "right", 1.0);
}

#[gpui::test]
fn docking_the_floating_dia_sidebar_on_the_left_moves_it_and_the_page_in_one_motion(
    cx: &mut TestAppContext,
) {
    docks_in_one_motion(cx, false, "left", 1.0);
}

#[gpui::test]
fn docking_the_floating_dia_sidebar_on_the_right_moves_it_and_the_page_in_one_motion(
    cx: &mut TestAppContext,
) {
    docks_in_one_motion(cx, false, "right", 1.0);
}

#[gpui::test]
fn docking_a_half_open_arc_peek_on_the_left_carries_it_from_where_it_is(cx: &mut TestAppContext) {
    docks_in_one_motion(cx, true, "left", 0.5);
}

#[gpui::test]
fn docking_a_half_open_dia_peek_on_the_right_carries_it_from_where_it_is(cx: &mut TestAppContext) {
    docks_in_one_motion(cx, false, "right", 0.5);
}

fn lands_at_once_with_reduce_motion(cx: &mut TestAppContext, side: &str) {
    let _clock = SteppedClock::start();
    let trailing = side == "right";
    let browser = floating_sidebar_over_a_page(cx, true, side, 1.0);
    cx.update(|cx| cx.set_reduce_motion(true));
    browser.keys(cx, "cmd-s");
    let first = frame(&browser, cx, trailing);
    assert!(
        browser.bounds(cx, "peek-sidebar").is_none(),
        "{side}: the floating card is gone the frame the dock starts"
    );
    let landed = first.sidebar.expect("the docked sidebar is drawn at once");
    assert_eq!(landed.origin.y, px(0.0), "{side}: docked at full height");
    let mut last = first;
    for _ in 0..60 {
        last = tick(&browser, cx, trailing);
    }
    assert_eq!(
        last.sidebar,
        Some(landed),
        "{side}: the sidebar does not move"
    );
    assert!(
        (last.page_edge - first.page_edge).abs() < 0.5,
        "{side}: the page lands with the sidebar"
    );
}

#[gpui::test]
fn with_reduce_motion_docking_the_floating_sidebar_on_the_left_lands_at_once(
    cx: &mut TestAppContext,
) {
    lands_at_once_with_reduce_motion(cx, "left");
}

#[gpui::test]
fn with_reduce_motion_docking_the_floating_sidebar_on_the_right_lands_at_once(
    cx: &mut TestAppContext,
) {
    lands_at_once_with_reduce_motion(cx, "right");
}

fn px(value: f32) -> Pixels {
    gpui::px(value)
}
