use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{
    Bounds, InputEvent as _, Modifiers, MouseButton, MouseUpEvent, Pixels, Point, TestAppContext,
    VisualTestContext, point, px,
};

use super::support::{Browser, InWindow};
use crate::host::UiHost;
use crate::mock::HostCall;
use crate::window::capture::{CaptureRect, CaptureShown};

pub(super) fn picture() -> Arc<gpui::RenderImage> {
    Arc::new(gpui::RenderImage::new([image::Frame::new(
        image::RgbaImage::new(8, 6),
    )]))
}

pub(super) fn capture_calls(browser: &Browser) -> Vec<HostCall> {
    browser
        .host
        .take_calls()
        .into_iter()
        .filter(|call| {
            matches!(
                call,
                HostCall::StartCapture { .. }
                    | HostCall::EndCapture(_)
                    | HostCall::CaptureArea { .. }
                    | HostCall::CaptureScrolled(_)
                    | HostCall::RefreshCapture(_)
                    | HostCall::CaptureLookup { .. }
                    | HostCall::CaptureBlock { .. }
            )
        })
        .collect()
}

pub(super) fn toggle_capture(browser: &Browser, cx: &mut TestAppContext) {
    cx.update(|cx| crate::platform::set(crate::platform::Platform::Mac, cx));
    browser.run(cx, "capture");
    cx.update(|cx| crate::platform::set(crate::platform::Platform::current(), cx));
}

static NEXT_FRAME: AtomicU64 = AtomicU64::new(1);

pub(super) fn offer(browser: &Browser, picture_points: (f32, f32)) {
    offer_as(browser, picture_points, true);
}

pub(super) fn offer_as(browser: &Browser, picture_points: (f32, f32), current: bool) {
    browser.host.set_capture_shown(Some(CaptureShown {
        tab: browser.active(),
        frame: NEXT_FRAME.fetch_add(1, Ordering::Relaxed),
        current,
        picture: Some(picture()),
        picture_points,
        lookup: None,
    }));
}

pub(super) fn show(browser: &Browser, cx: &mut TestAppContext, picture_points: (f32, f32)) {
    offer(browser, picture_points);
    browser.redraw(cx);
}

pub(super) fn shown_frame(browser: &Browser) -> u64 {
    browser
        .host
        .capture_shown(&browser.window)
        .map_or(0, |shown| shown.frame)
}

pub(super) fn overlay(browser: &Browser, cx: &mut TestAppContext) -> Option<Bounds<Pixels>> {
    browser.redraw(cx);
    browser.bounds(cx, "capture-overlay")
}

pub(super) fn capture_up(browser: &Browser, cx: &mut TestAppContext) -> Bounds<Pixels> {
    show(browser, cx, (1.0, 1.0));
    let pane = overlay(browser, cx).expect("the capture overlay is up");
    show(
        browser,
        cx,
        (f32::from(pane.size.width), f32::from(pane.size.height)),
    );
    capture_calls(browser);
    pane
}

pub(super) fn visual(browser: &Browser, cx: &mut TestAppContext) -> VisualTestContext {
    browser.visual(cx)
}

pub(super) fn drag(
    browser: &Browser,
    cx: &mut TestAppContext,
    from: Point<Pixels>,
    to: Point<Pixels>,
) {
    let mut visual = visual(browser, cx);
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    let halfway = point((from.x + to.x) / 2.0, (from.y + to.y) / 2.0);
    visual.simulate_mouse_move(halfway, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
}

fn holds_keys(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser.update(cx, |view, window, _| {
        view.capture.focus().is_focused(window)
    })
}

#[gpui::test]
fn the_capture_shortcut_asks_to_start_on_the_active_tab(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    capture_calls(&browser);
    toggle_capture(&browser, cx);
    assert_eq!(
        capture_calls(&browser),
        vec![HostCall::StartCapture {
            window: browser.window.clone(),
            tab,
        }]
    );
}

#[gpui::test]
fn a_drag_over_the_page_copies_that_area_in_page_points(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pane = capture_up(&browser, cx);
    let frame = shown_frame(&browser);
    assert!(browser.bounds(cx, "capture-hint").is_some());
    let from = pane.origin + point(px(100.0), px(80.0));
    let to = from + point(px(200.0), px(100.0));
    let mut visual = visual(&browser, cx);
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    let selection = browser.drawn(cx, "capture-selection");
    assert_eq!(selection.size, gpui::size(px(200.0), px(100.0)));
    assert!(browser.bounds(cx, "capture-size").is_some());
    visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(
        capture_calls(&browser),
        vec![HostCall::CaptureArea {
            window: browser.window.clone(),
            frame,
            area: CaptureRect {
                x: 100.0,
                y: 80.0,
                w: 200.0,
                h: 100.0,
            },
        }]
    );
    assert_eq!(overlay(&browser, cx), None);
}

#[gpui::test]
fn a_drag_that_ends_outside_the_page_is_clamped_to_it(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pane = capture_up(&browser, cx);
    let frame = shown_frame(&browser);
    let from = pane.origin + point(pane.size.width - px(150.0), px(40.0));
    let to = pane.origin + point(pane.size.width + px(60.0), px(140.0));
    drag(&browser, cx, from, to);
    assert_eq!(
        capture_calls(&browser),
        vec![HostCall::CaptureArea {
            window: browser.window.clone(),
            frame,
            area: CaptureRect {
                x: f32::from(pane.size.width) - 150.0,
                y: 40.0,
                w: 150.0,
                h: 100.0,
            },
        }]
    );
}

#[gpui::test]
fn a_short_drag_copies_no_area_and_capture_stays_up(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pane = capture_up(&browser, cx);
    let from = pane.origin + point(px(100.0), px(100.0));
    drag(&browser, cx, from, from + point(px(20.0), px(20.0)));
    assert_eq!(
        capture_calls(&browser),
        vec![HostCall::CaptureLookup {
            window: browser.window.clone(),
            ask: 1,
            point: (120.0, 120.0),
        }]
    );
    assert_eq!(overlay(&browser, cx), Some(pane));
}

#[gpui::test]
fn escape_ends_capture_and_gives_the_keys_back(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    capture_up(&browser, cx);
    assert!(holds_keys(&browser, cx));
    browser.keys(cx, "escape");
    assert_eq!(
        capture_calls(&browser),
        vec![HostCall::EndCapture(browser.window.clone())]
    );
    assert_eq!(overlay(&browser, cx), None);
    assert!(!holds_keys(&browser, cx));
}

#[gpui::test]
fn the_capture_shortcut_again_ends_capture(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    capture_up(&browser, cx);
    toggle_capture(&browser, cx);
    assert_eq!(
        capture_calls(&browser),
        vec![HostCall::EndCapture(browser.window.clone())]
    );
}

#[gpui::test]
fn a_right_click_ends_capture(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pane = capture_up(&browser, cx);
    let mut visual = visual(&browser, cx);
    visual.simulate_mouse_down(pane.center(), MouseButton::Right, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(
        capture_calls(&browser),
        vec![HostCall::EndCapture(browser.window.clone())]
    );
}

#[gpui::test]
fn a_scroll_is_forwarded_and_the_drag_survives_it(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pane = capture_up(&browser, cx);
    let frame = shown_frame(&browser);
    let from = pane.origin + point(px(50.0), px(60.0));
    let to = from + point(px(120.0), px(90.0));
    let mut visual = visual(&browser, cx);
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    visual.simulate_event(gpui::ScrollEvent {
        position: to,
        delta: gpui::ScrollDelta::Lines(point(0.0, -3.0)),
        touch_phase: gpui::TouchPhase::Moved,
        ..gpui::ScrollEvent::default()
    });
    assert_eq!(
        capture_calls(&browser),
        vec![HostCall::CaptureScrolled(browser.window.clone())]
    );
    visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(
        capture_calls(&browser),
        vec![HostCall::CaptureArea {
            window: browser.window.clone(),
            frame,
            area: CaptureRect {
                x: 50.0,
                y: 60.0,
                w: 120.0,
                h: 90.0,
            },
        }]
    );
}

#[gpui::test]
fn switching_tabs_ends_capture(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let second = browser.new_tab(cx, "https://example.com/other");
    browser.activate_tab(cx, &first);
    capture_up(&browser, cx);
    browser.activate_tab(cx, &second);
    browser.redraw(cx);
    assert_eq!(
        capture_calls(&browser),
        vec![HostCall::EndCapture(browser.window.clone())]
    );
    assert_eq!(overlay(&browser, cx), None);
}

#[gpui::test]
fn a_frame_that_no_longer_fits_the_page_is_retaken_once(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pane = capture_up(&browser, cx);
    show(
        &browser,
        cx,
        (
            f32::from(pane.size.width) + 40.0,
            f32::from(pane.size.height),
        ),
    );
    browser.redraw(cx);
    browser.redraw(cx);
    assert_eq!(
        capture_calls(&browser),
        vec![HostCall::RefreshCapture(browser.window.clone())]
    );
    assert_eq!(overlay(&browser, cx), Some(pane));
    let frame = shown_frame(&browser);
    let from = pane.origin + point(px(100.0), px(80.0));
    drag(&browser, cx, from, from + point(px(200.0), px(100.0)));
    let width = f32::from(pane.size.width);
    let across = (width + 40.0) / width;
    assert_eq!(
        capture_calls(&browser),
        vec![HostCall::CaptureArea {
            window: browser.window.clone(),
            frame,
            area: CaptureRect {
                x: 100.0 * across,
                y: 80.0,
                w: 200.0 * across,
                h: 100.0,
            },
        }]
    );
}

#[gpui::test]
fn a_drag_copies_from_the_frame_it_was_drawn_over(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pane = capture_up(&browser, cx);
    let drawn = shown_frame(&browser);
    let from = pane.origin + point(px(100.0), px(80.0));
    let to = from + point(px(200.0), px(100.0));
    let mut visual = visual(&browser, cx);
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.in_window(browser.handle.into(), |_, window, cx| {
        offer(
            &browser,
            (f32::from(pane.size.width), f32::from(pane.size.height)),
        );
        assert_ne!(shown_frame(&browser), drawn);
        window.dispatch_event(
            MouseUpEvent {
                position: to,
                button: MouseButton::Left,
                modifiers: Modifiers::none(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
    });
    cx.run_until_parked();
    assert_eq!(
        capture_calls(&browser),
        vec![HostCall::CaptureArea {
            window: browser.window.clone(),
            frame: drawn,
            area: CaptureRect {
                x: 100.0,
                y: 80.0,
                w: 200.0,
                h: 100.0,
            },
        }]
    );
}
