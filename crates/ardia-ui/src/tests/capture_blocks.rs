use gpui::{Bounds, Modifiers, MouseButton, Pixels, Point, ScrollDelta, TestAppContext, point, px};

use super::capture::{
    capture_calls, capture_up, drag, offer_as, overlay, show, shown_frame, visual,
};
use super::support::Browser;
use crate::mock::HostCall;
use crate::window::capture::{CaptureLookup, CaptureRect};

const INNER: CaptureRect = CaptureRect {
    x: 100.0,
    y: 80.0,
    w: 50.0,
    h: 40.0,
};
const MIDDLE: CaptureRect = CaptureRect {
    x: 80.0,
    y: 60.0,
    w: 200.0,
    h: 150.0,
};
const OUTER: CaptureRect = CaptureRect {
    x: 20.0,
    y: 20.0,
    w: 500.0,
    h: 400.0,
};

fn at(pane: Bounds<Pixels>, spot: (f32, f32)) -> Point<Pixels> {
    pane.origin + point(px(spot.0), px(spot.1))
}

fn hover(browser: &Browser, cx: &mut TestAppContext, pane: Bounds<Pixels>, spot: (f32, f32)) {
    let mut visual = visual(browser, cx);
    visual.simulate_mouse_move(at(pane, spot), None, Modifiers::none());
    visual.run_until_parked();
}

fn click(browser: &Browser, cx: &mut TestAppContext, pane: Bounds<Pixels>, spot: (f32, f32)) {
    let mut visual = visual(browser, cx);
    visual.simulate_mouse_down(at(pane, spot), MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_up(at(pane, spot), MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
}

fn command_swipe(browser: &Browser, cx: &mut TestAppContext, pane: Bounds<Pixels>, dy: f32) {
    let mut visual = visual(browser, cx);
    visual.simulate_event(gpui::ScrollEvent {
        position: at(pane, (300.0, 300.0)),
        delta: ScrollDelta::Pixels(point(px(0.0), px(dy))),
        modifiers: crate::keybindings::primary_modifiers(),
        touch_phase: gpui::TouchPhase::Moved,
        ..gpui::ScrollEvent::default()
    });
    visual.run_until_parked();
}

fn lookup(browser: &Browser, ask: u64, spot: (f32, f32)) -> HostCall {
    HostCall::CaptureLookup {
        window: browser.window.clone(),
        ask,
        point: spot,
    }
}

fn copied(browser: &Browser, frame: u64, block: CaptureRect) -> HostCall {
    HostCall::CaptureBlock {
        window: browser.window.clone(),
        frame,
        block,
    }
}

fn answer(
    browser: &Browser,
    cx: &mut TestAppContext,
    ask: u64,
    spot: (f32, f32),
    blocks: &[CaptureRect],
    best: Option<usize>,
) {
    browser.host.answer_capture_lookup(CaptureLookup {
        ask,
        point: spot,
        blocks: blocks.to_vec(),
        best,
        timed_out: false,
    });
    browser.redraw(cx);
}

fn still(browser: &Browser, cx: &mut TestAppContext) -> Bounds<Pixels> {
    cx.update(|cx| cx.set_reduce_motion(true));
    capture_up(browser, cx)
}

fn lens(browser: &Browser, cx: &mut TestAppContext) -> Option<Bounds<Pixels>> {
    browser.redraw(cx);
    browser.bounds(cx, "capture-lens")
}

fn outline_of(pane: Bounds<Pixels>, block: CaptureRect) -> Bounds<Pixels> {
    let padded = block.grown(6.0);
    Bounds::new(
        at(pane, (padded.x, padded.y)),
        gpui::size(px(padded.w), px(padded.h)),
    )
}

#[gpui::test]
fn leaving_the_window_in_keyboard_mode_does_not_restore_hover_on_refresh(cx: &mut TestAppContext) {
    let browser = Browser::open_on(cx, ardia_state::platform::Platform::Mac);
    let position = point(px(400.0), px(200.0));
    visual(&browser, cx).simulate_mouse_move(position, None, Modifiers::none());
    browser.keys(cx, "shift-cmd-2");
    let pane = still(&browser, cx);
    let spot = (
        f32::from(position.x - pane.origin.x),
        f32::from(position.y - pane.origin.y),
    );
    answer(&browser, cx, 1, spot, &[INNER], Some(0));
    let size = (f32::from(pane.size.width), f32::from(pane.size.height));
    offer_as(&browser, size, false);
    browser.redraw(cx);
    visual(&browser, cx).simulate_event(gpui::MouseExitEvent {
        position,
        ..Default::default()
    });
    capture_calls(&browser);
    show(&browser, cx, size);
    browser.keys(cx, "enter");
    assert_eq!(capture_calls(&browser), Vec::<HostCall>::new());
}

#[gpui::test]
fn leaving_the_window_before_capture_opens_does_not_hover_its_first_frame(cx: &mut TestAppContext) {
    let browser = Browser::open_on(cx, ardia_state::platform::Platform::Mac);
    let position = point(px(400.0), px(200.0));
    visual(&browser, cx).simulate_mouse_move(position, None, Modifiers::none());
    visual(&browser, cx).simulate_event(gpui::MouseExitEvent {
        position,
        ..Default::default()
    });
    browser.keys(cx, "shift-cmd-2");
    let pane = still(&browser, cx);
    let spot = (
        f32::from(position.x - pane.origin.x),
        f32::from(position.y - pane.origin.y),
    );
    answer(&browser, cx, 1, spot, &[INNER], Some(0));
    browser.keys(cx, "enter");
    assert_eq!(capture_calls(&browser), Vec::<HostCall>::new());
}

#[gpui::test]
fn a_lost_release_then_a_plain_move_off_the_page_drops_the_outline(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pane = still(&browser, cx);
    hover(&browser, cx, pane, (120.0, 90.0));
    answer(&browser, cx, 1, (120.0, 90.0), &[INNER], Some(0));
    assert_eq!(lens(&browser, cx), Some(outline_of(pane, INNER)));
    let mut visual = visual(&browser, cx);
    visual.simulate_mouse_down(
        at(pane, (120.0, 90.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_move(
        point(pane.origin.x - px(5.0), pane.origin.y + px(90.0)),
        None,
        Modifiers::none(),
    );
    capture_calls(&browser);
    browser.keys(cx, "enter");
    assert_eq!(capture_calls(&browser), Vec::<HostCall>::new());
    assert_eq!(lens(&browser, cx), None);
}

#[gpui::test]
fn hovering_asks_for_the_block_under_the_pointer_one_lookup_at_a_time(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pane = still(&browser, cx);
    hover(&browser, cx, pane, (120.0, 90.0));
    hover(&browser, cx, pane, (130.0, 95.0));
    assert_eq!(
        capture_calls(&browser),
        vec![lookup(&browser, 1, (120.0, 90.0))]
    );
    answer(&browser, cx, 1, (120.0, 90.0), &[], None);
    assert_eq!(
        capture_calls(&browser),
        vec![lookup(&browser, 2, (130.0, 95.0))]
    );
    assert!(browser.bounds(cx, "capture-hint:drag").is_some());
    answer(&browser, cx, 2, (130.0, 95.0), &[INNER, MIDDLE], Some(0));
    assert!(browser.bounds(cx, "capture-hint:blocks").is_some());
    assert_eq!(capture_calls(&browser), Vec::<HostCall>::new());
}

#[gpui::test]
fn an_answer_outlines_the_best_block_and_a_click_inside_copies_it(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pane = still(&browser, cx);
    let frame = shown_frame(&browser);
    hover(&browser, cx, pane, (120.0, 90.0));
    answer(&browser, cx, 1, (120.0, 90.0), &[INNER, MIDDLE], Some(1));
    assert_eq!(lens(&browser, cx), Some(outline_of(pane, MIDDLE)));
    assert!(browser.bounds(cx, "capture-size").is_some());
    capture_calls(&browser);
    click(&browser, cx, pane, (120.0, 90.0));
    assert_eq!(
        capture_calls(&browser),
        vec![copied(&browser, frame, MIDDLE)]
    );
    assert_eq!(overlay(&browser, cx), None);
}

#[gpui::test]
fn a_replacement_frame_drops_a_click_waiting_for_the_previous_frames_answer(
    cx: &mut TestAppContext,
) {
    for painted_before_answer in [false, true] {
        let browser = Browser::open(cx);
        let pane = still(&browser, cx);
        let painted = shown_frame(&browser);
        click(&browser, cx, pane, (150.0, 100.0));
        assert_eq!(
            capture_calls(&browser),
            vec![lookup(&browser, 1, (150.0, 100.0))]
        );
        offer_as(
            &browser,
            (f32::from(pane.size.width), f32::from(pane.size.height)),
            true,
        );
        let replacement = shown_frame(&browser);
        assert_ne!(replacement, painted);
        if painted_before_answer {
            browser.redraw(cx);
        }
        answer(&browser, cx, 1, (150.0, 100.0), &[INNER, MIDDLE], Some(0));
        assert_eq!(
            capture_calls(&browser),
            vec![lookup(&browser, 2, (150.0, 100.0))]
        );
        answer(&browser, cx, 2, (150.0, 100.0), &[OUTER], Some(0));
        assert!(capture_calls(&browser).is_empty());
        browser.keys(cx, "enter");
        assert_eq!(
            capture_calls(&browser),
            vec![copied(&browser, replacement, OUTER)]
        );
        assert_eq!(overlay(&browser, cx), None);
    }
}

#[gpui::test]
fn a_click_without_a_hover_waits_for_the_lookup_at_its_spot(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pane = still(&browser, cx);
    let frame = shown_frame(&browser);
    click(&browser, cx, pane, (150.0, 100.0));
    assert_eq!(
        capture_calls(&browser),
        vec![lookup(&browser, 1, (150.0, 100.0))]
    );
    answer(&browser, cx, 1, (150.0, 100.0), &[INNER, MIDDLE], Some(0));
    assert_eq!(
        capture_calls(&browser),
        vec![copied(&browser, frame, INNER)]
    );
}

#[gpui::test]
fn a_quick_click_elsewhere_copies_the_block_at_the_click(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pane = still(&browser, cx);
    let frame = shown_frame(&browser);
    hover(&browser, cx, pane, (120.0, 90.0));
    click(&browser, cx, pane, (400.0, 300.0));
    assert_eq!(
        capture_calls(&browser),
        vec![lookup(&browser, 1, (120.0, 90.0))]
    );
    answer(&browser, cx, 1, (120.0, 90.0), &[INNER, MIDDLE], Some(0));
    assert_eq!(
        capture_calls(&browser),
        vec![lookup(&browser, 2, (400.0, 300.0))]
    );
    answer(&browser, cx, 2, (400.0, 300.0), &[OUTER], Some(0));
    assert_eq!(
        capture_calls(&browser),
        vec![copied(&browser, frame, OUTER)]
    );
}

#[gpui::test]
fn up_then_return_copies_the_block_around_the_outlined_one(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pane = still(&browser, cx);
    let frame = shown_frame(&browser);
    hover(&browser, cx, pane, (120.0, 90.0));
    answer(
        &browser,
        cx,
        1,
        (120.0, 90.0),
        &[INNER, MIDDLE, OUTER],
        Some(0),
    );
    capture_calls(&browser);
    browser.keys(cx, "up");
    assert_eq!(lens(&browser, cx), Some(outline_of(pane, MIDDLE)));
    browser.keys(cx, "enter");
    assert_eq!(
        capture_calls(&browser),
        vec![copied(&browser, frame, MIDDLE)]
    );
}

#[gpui::test]
fn a_short_command_swipe_keeps_the_depth_and_a_fuller_one_steps_out(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pane = still(&browser, cx);
    let frame = shown_frame(&browser);
    hover(&browser, cx, pane, (120.0, 90.0));
    answer(
        &browser,
        cx,
        1,
        (120.0, 90.0),
        &[INNER, MIDDLE, OUTER],
        Some(0),
    );
    capture_calls(&browser);
    command_swipe(&browser, cx, pane, 20.0);
    assert_eq!(lens(&browser, cx), Some(outline_of(pane, INNER)));
    command_swipe(&browser, cx, pane, 20.0);
    assert_eq!(lens(&browser, cx), Some(outline_of(pane, MIDDLE)));
    assert_eq!(capture_calls(&browser), Vec::<HostCall>::new());
    browser.keys(cx, "enter");
    assert_eq!(
        capture_calls(&browser),
        vec![copied(&browser, frame, MIDDLE)]
    );
}

#[gpui::test]
fn moving_inside_the_chosen_block_keeps_the_depth(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pane = still(&browser, cx);
    hover(&browser, cx, pane, (120.0, 90.0));
    answer(
        &browser,
        cx,
        1,
        (120.0, 90.0),
        &[INNER, MIDDLE, OUTER],
        Some(0),
    );
    browser.keys(cx, "up");
    hover(&browser, cx, pane, (250.0, 180.0));
    answer(&browser, cx, 2, (250.0, 180.0), &[MIDDLE, OUTER], Some(1));
    assert_eq!(lens(&browser, cx), Some(outline_of(pane, MIDDLE)));
    hover(&browser, cx, pane, (450.0, 350.0));
    answer(&browser, cx, 3, (450.0, 350.0), &[MIDDLE, OUTER], Some(1));
    assert_eq!(lens(&browser, cx), Some(outline_of(pane, OUTER)));
}

#[gpui::test]
fn a_plain_scroll_drops_the_blocks_until_the_new_frame_is_in(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pane = still(&browser, cx);
    hover(&browser, cx, pane, (120.0, 90.0));
    answer(&browser, cx, 1, (120.0, 90.0), &[INNER, MIDDLE], Some(0));
    capture_calls(&browser);
    let mut visual = visual(&browser, cx);
    visual.simulate_event(gpui::ScrollEvent {
        position: at(pane, (120.0, 90.0)),
        delta: ScrollDelta::Lines(point(0.0, -3.0)),
        touch_phase: gpui::TouchPhase::Moved,
        ..gpui::ScrollEvent::default()
    });
    browser.keys(cx, "up");
    browser.keys(cx, "enter");
    assert_eq!(
        capture_calls(&browser),
        vec![HostCall::CaptureScrolled(browser.window.clone())]
    );
    show(
        &browser,
        cx,
        (f32::from(pane.size.width), f32::from(pane.size.height)),
    );
    let frame = shown_frame(&browser);
    assert_eq!(
        capture_calls(&browser),
        vec![lookup(&browser, 2, (120.0, 90.0))]
    );
    let moved = CaptureRect { y: 20.0, ..INNER };
    answer(&browser, cx, 2, (120.0, 90.0), &[moved, MIDDLE], Some(0));
    assert_eq!(
        capture_calls(&browser),
        vec![copied(&browser, frame, moved)]
    );
}

#[gpui::test]
fn a_resize_drops_the_blocks_until_a_fitting_frame_is_in(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pane = still(&browser, cx);
    hover(&browser, cx, pane, (120.0, 90.0));
    answer(&browser, cx, 1, (120.0, 90.0), &[INNER, MIDDLE], Some(0));
    capture_calls(&browser);
    let size = (f32::from(pane.size.width), f32::from(pane.size.height));
    show(&browser, cx, (size.0 + 40.0, size.1));
    browser.keys(cx, "enter");
    assert_eq!(
        capture_calls(&browser),
        vec![HostCall::RefreshCapture(browser.window.clone())]
    );
    show(&browser, cx, size);
    assert_eq!(
        capture_calls(&browser),
        vec![lookup(&browser, 2, (120.0, 90.0))]
    );
}

#[gpui::test]
fn a_frame_taken_before_the_scroll_keeps_the_blocks_closed(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pane = still(&browser, cx);
    hover(&browser, cx, pane, (120.0, 90.0));
    answer(&browser, cx, 1, (120.0, 90.0), &[INNER, MIDDLE], Some(0));
    capture_calls(&browser);
    let mut visual = visual(&browser, cx);
    visual.simulate_event(gpui::ScrollEvent {
        position: at(pane, (120.0, 90.0)),
        delta: ScrollDelta::Lines(point(0.0, -3.0)),
        touch_phase: gpui::TouchPhase::Moved,
        ..gpui::ScrollEvent::default()
    });
    let size = (f32::from(pane.size.width), f32::from(pane.size.height));
    offer_as(&browser, size, false);
    browser.redraw(cx);
    browser.keys(cx, "enter");
    assert_eq!(
        capture_calls(&browser),
        vec![HostCall::CaptureScrolled(browser.window.clone())]
    );
    show(&browser, cx, size);
    assert_eq!(
        capture_calls(&browser),
        vec![lookup(&browser, 2, (120.0, 90.0))]
    );
}

#[gpui::test]
fn a_waiting_click_takes_the_outlined_block_when_the_lookup_times_out(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pane = still(&browser, cx);
    let frame = shown_frame(&browser);
    hover(&browser, cx, pane, (120.0, 90.0));
    answer(&browser, cx, 1, (120.0, 90.0), &[INNER, MIDDLE], Some(1));
    capture_calls(&browser);
    hover(&browser, cx, pane, (200.0, 150.0));
    click(&browser, cx, pane, (200.0, 150.0));
    assert_eq!(
        capture_calls(&browser),
        vec![lookup(&browser, 2, (200.0, 150.0))]
    );
    browser.host.answer_capture_lookup(CaptureLookup {
        ask: 2,
        point: (200.0, 150.0),
        timed_out: true,
        ..CaptureLookup::default()
    });
    browser.redraw(cx);
    assert_eq!(
        capture_calls(&browser),
        vec![copied(&browser, frame, MIDDLE)]
    );
}

#[gpui::test]
fn a_waiting_click_gives_up_after_a_second(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pane = still(&browser, cx);
    let frame = shown_frame(&browser);
    hover(&browser, cx, pane, (120.0, 90.0));
    answer(&browser, cx, 1, (120.0, 90.0), &[INNER, MIDDLE], Some(1));
    capture_calls(&browser);
    hover(&browser, cx, pane, (200.0, 150.0));
    click(&browser, cx, pane, (200.0, 150.0));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(900));
    browser.redraw(cx);
    assert_eq!(
        capture_calls(&browser),
        vec![lookup(&browser, 2, (200.0, 150.0))]
    );
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    browser.redraw(cx);
    assert_eq!(
        capture_calls(&browser),
        vec![copied(&browser, frame, MIDDLE)]
    );
}

#[gpui::test]
fn a_drag_of_thirty_points_or_less_counts_as_a_click(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pane = still(&browser, cx);
    let frame = shown_frame(&browser);
    hover(&browser, cx, pane, (110.0, 90.0));
    answer(&browser, cx, 1, (110.0, 90.0), &[INNER, MIDDLE], Some(0));
    capture_calls(&browser);
    drag(
        &browser,
        cx,
        at(pane, (110.0, 90.0)),
        at(pane, (140.0, 110.0)),
    );
    assert_eq!(
        capture_calls(&browser),
        vec![lookup(&browser, 2, (140.0, 110.0))]
    );
    answer(&browser, cx, 2, (140.0, 110.0), &[INNER, MIDDLE], Some(0));
    assert_eq!(
        capture_calls(&browser),
        vec![copied(&browser, frame, INNER)]
    );
}

#[gpui::test]
fn the_outline_springs_to_the_block_unless_motion_is_reduced(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pane = capture_up(&browser, cx);
    hover(&browser, cx, pane, (120.0, 90.0));
    answer(&browser, cx, 1, (120.0, 90.0), &[INNER, MIDDLE], Some(1));
    let first = lens(&browser, cx);
    assert_ne!(first, Some(outline_of(pane, MIDDLE)));
    for _ in 0..40 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(33));
        browser.redraw(cx);
    }
    assert_eq!(lens(&browser, cx), Some(outline_of(pane, MIDDLE)));
    cx.update(|cx| cx.set_reduce_motion(true));
    hover(&browser, cx, pane, (40.0, 30.0));
    answer(&browser, cx, 2, (40.0, 30.0), &[OUTER], Some(0));
    assert_eq!(lens(&browser, cx), Some(outline_of(pane, OUTER)));
}

#[test]
fn the_block_hint_names_the_key_that_resizes_the_block() {
    use crate::window::capture::capture_block_hint_on;
    use ardia_state::shortcuts::Platform;
    assert!(capture_block_hint_on(Platform::Mac).contains("\u{2318}-scroll"));
    for platform in [Platform::Linux, Platform::Windows] {
        let hint = capture_block_hint_on(platform);
        assert!(
            hint.contains("Ctrl-scroll") && !hint.contains('\u{2318}'),
            "{platform:?}"
        );
    }
}
