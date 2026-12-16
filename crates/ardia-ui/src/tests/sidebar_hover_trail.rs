use std::time::Duration;

use ardia_state::TabId;
use gpui::{Bounds, Hsla, Modifiers, Pixels, Point, TestAppContext, VisualTestContext, point, px};

use super::support::Browser;
use crate::sidebar::motion_clock;

struct SteppedClock;

impl SteppedClock {
    fn start() -> Self {
        motion_clock::step_by_hand();
        Self
    }
}

impl Drop for SteppedClock {
    fn drop(&mut self) {
        motion_clock::run_freely();
    }
}

fn row_selector(tab: &TabId) -> &'static str {
    Box::leak(format!("tab-row:{}", tab.as_str()).into_boxed_str())
}

fn hover(v: &mut VisualTestContext, at: Point<Pixels>) {
    v.simulate_mouse_move(at, None, Modifiers::none());
    v.run_until_parked();
    v.simulate_mouse_move(at + point(px(1.), px(0.)), None, Modifiers::none());
    v.run_until_parked();
}

fn repaint(browser: &Browser, cx: &mut TestAppContext) {
    browser
        .handle
        .update(cx, |_, window, _| window.refresh())
        .expect("the window is open");
    cx.run_until_parked();
}

fn fill_on(browser: &Browser, cx: &mut TestAppContext, row: Bounds<Pixels>) -> Option<Hsla> {
    let (quads, scale) = browser
        .handle
        .update(cx, |_, window, _| {
            (window.painted_quads(), window.scale_factor())
        })
        .expect("the window is open");
    quads
        .iter()
        .filter(|quad| {
            (quad.bounds.origin.x.0 / scale - f32::from(row.origin.x)).abs() <= 1.0
                && (quad.bounds.origin.y.0 / scale - f32::from(row.origin.y)).abs() <= 1.0
                && (quad.bounds.size.width.0 / scale - f32::from(row.size.width)).abs() <= 1.0
                && (quad.bounds.size.height.0 / scale - f32::from(row.size.height)).abs() <= 1.0
        })
        .filter_map(|quad| quad.background.as_solid())
        .filter(|colour| colour.a > 0.001)
        .max_by(|a, b| a.a.total_cmp(&b.a))
}

#[gpui::test]
fn a_tab_row_drops_its_hover_fill_on_the_frame_the_pointer_leaves(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let first = browser.new_tab(cx, "https://example.org/");
    let second = browser.new_tab(cx, "https://example.net/");
    browser.new_tab(cx, "https://example.com/");
    browser.settle_rows(cx);
    let first_row = browser
        .bounds(cx, row_selector(&first))
        .expect("the first row");
    let second_row = browser
        .bounds(cx, row_selector(&second))
        .expect("the second row");
    assert_eq!(fill_on(&browser, cx, first_row), None, "rows rest unfilled");

    let mut v = VisualTestContext::from_window(browser.handle.into(), cx);
    hover(&mut v, first_row.center());
    motion_clock::advance(Duration::from_millis(400));
    repaint(&browser, cx);
    let lit = fill_on(&browser, cx, first_row).expect("the hovered row is filled");

    let mut v = VisualTestContext::from_window(browser.handle.into(), cx);
    hover(&mut v, second_row.center());
    assert_eq!(
        fill_on(&browser, cx, first_row),
        None,
        "the row the pointer left keeps no fading hover fill"
    );
    assert_eq!(
        fill_on(&browser, cx, second_row),
        Some(lit),
        "the row under the pointer fills at once"
    );

    let mut v = VisualTestContext::from_window(browser.handle.into(), cx);
    hover(
        &mut v,
        point(second_row.right() + px(400.), second_row.center().y),
    );
    assert_eq!(
        fill_on(&browser, cx, second_row),
        None,
        "leaving the sidebar clears the fill at once"
    );
}
