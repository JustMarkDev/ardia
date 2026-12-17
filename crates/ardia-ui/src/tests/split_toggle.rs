use std::time::Duration;

use ardia_state::Action;
use ardia_state::model::Orientation;
use gpui::TestAppContext;

use super::support::{Browser, SteppedClock};
use crate::content::split_view::split_moving;

const STEP: Duration = Duration::from_millis(8);

#[gpui::test]
fn swapping_split_panes_leaves_the_sidebar_toggle_in_place(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let first = browser.active();
    let second = browser.new_tab(cx, "https://second.example");
    browser.split_tabs(
        cx,
        vec![first.clone(), second.clone()],
        Orientation::Horizontal,
    );
    browser.activate_tab(cx, &first);
    browser.settle_split_motion(cx);
    let rest = f32::from(browser.drawn(cx, "toolbar-sidebar").origin.x);
    browser.act(
        cx,
        Action::SwapPanes {
            a: first,
            b: second,
        },
    );
    browser.redraw(cx);
    let mut moving = 0;
    for frame in 0..90 {
        let toggle = browser
            .bounds(cx, "toolbar-sidebar")
            .map(|bounds| f32::from(bounds.origin.x));
        assert!(
            toggle.is_some_and(|x| (x - rest).abs() < 0.5),
            "frame {frame}: the sidebar toggle stays at {rest}, got {toggle:?}"
        );
        moving += usize::from(split_moving(&browser.window));
        crate::sidebar::motion_clock::advance(STEP);
        cx.executor().advance_clock(STEP);
        browser.redraw(cx);
    }
    assert!(
        moving >= 4,
        "the panes slide while they swap, {moving} frames"
    );
}
