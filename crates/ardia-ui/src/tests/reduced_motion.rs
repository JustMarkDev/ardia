use ardia_state::Action;
use gpui::TestAppContext;

use super::support::Browser;
use crate::sidebar::{list_motion, motion_clock};

fn move_to_top(browser: &Browser, cx: &mut TestAppContext, tab: &ardia_state::TabId) {
    browser.act(
        cx,
        Action::MoveTab {
            tab: tab.clone(),
            window: browser.window.clone(),
            index: 0,
        },
    );
    browser.redraw(cx);
    browser.redraw(cx);
}

#[gpui::test]
fn reduced_motion_moves_sidebar_rows_without_sliding_them(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tabs: Vec<_> = ["https://a.test/", "https://b.test/", "https://c.test/"]
        .into_iter()
        .map(|url| browser.new_tab(cx, url))
        .collect();
    motion_clock::step_by_hand();
    browser.settle_rows(cx);
    move_to_top(&browser, cx, &tabs[2]);
    let window = browser.window.as_str().to_owned();
    let slid = list_motion::in_motion(&window);
    cx.update(|cx| cx.set_reduce_motion(true));
    browser.redraw(cx);
    let stopped_mid_slide = !list_motion::in_motion(&window);
    browser.settle_rows(cx);
    move_to_top(&browser, cx, &tabs[1]);
    let slid_reduced = list_motion::in_motion(&window);
    motion_clock::run_freely();
    assert!(slid, "rows slide to their new place with motion on");
    assert!(
        stopped_mid_slide,
        "turning Reduce Motion on stops a slide already running"
    );
    assert!(
        !slid_reduced,
        "with Reduce Motion on, rows jump to their new place as in the old app"
    );
}

#[gpui::test]
fn reduced_motion_is_noted_for_renders_without_an_app_context(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    browser.redraw(cx);
    assert!(motion_clock::still());
    cx.update(|cx| cx.set_reduce_motion(false));
    browser.redraw(cx);
    assert!(!motion_clock::still());
}

#[gpui::test]
fn reduced_motion_shows_a_toast_in_its_slot_at_once(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    browser.redraw(cx);
    browser.keys(cx, "shift-cmd-c");
    browser.redraw(cx);
    let slot = browser.drawn(cx, "toast-slot:0");
    let card = browser.drawn(cx, "toast");
    cx.update(|cx| cx.set_reduce_motion(false));
    assert_eq!(
        card.origin, slot.origin,
        "with Reduce Motion the toast doesn't drop in: it is in its slot on its first frame"
    );
}

#[gpui::test]
fn reduced_motion_opens_find_bar_at_resting_position_and_never_replays_when_turned_off(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    browser.redraw(cx);
    assert!(motion_clock::still());
    browser.keys(cx, "cmd-f");
    browser.redraw(cx);
    let first_frame = browser.drawn(cx, "find-bar");
    cx.update(|cx| cx.set_reduce_motion(false));
    browser.redraw(cx);
    let after_toggle = browser.drawn(cx, "find-bar");
    assert_eq!(
        first_frame.origin.y, after_toggle.origin.y,
        "find bar starts at its resting top under Reduce Motion and does not replay its entrance when Reduce Motion is turned off"
    );
}
