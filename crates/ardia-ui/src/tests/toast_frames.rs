use std::time::Duration;

use ardia_state::Action;
use ardia_state::windows::{Toast, ToastKind};
use gpui::TestAppContext;

use super::support::{Browser, SteppedClock};
use crate::UiHost;
use crate::popovers::toast::{copied, open_settings_action, toast};
use crate::popovers::toast_motion::{ARRIVE_DROP, ARRIVE_MS, LEAVE_MS, LEAVE_RISE};
use crate::sidebar::motion_clock;

const FRAME: Duration = Duration::from_millis(8);

fn push(browser: &Browser, cx: &mut TestAppContext, toast: Toast) -> u64 {
    let id = toast.id;
    browser.act(
        cx,
        Action::PushToast {
            window: browser.window.clone(),
            toast,
        },
    );
    browser.redraw(cx);
    id
}

fn step(browser: &Browser, cx: &mut TestAppContext) {
    motion_clock::advance(FRAME);
    cx.executor().advance_clock(FRAME);
    browser.redraw(cx);
}

fn settle(browser: &Browser, cx: &mut TestAppContext, ms: f32) {
    for _ in 0..(ms / FRAME.as_millis() as f32).ceil() as usize {
        step(browser, cx);
    }
}

fn top(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) -> Option<f32> {
    browser
        .bounds(cx, selector)
        .map(|bounds| f32::from(bounds.origin.y))
}

fn shown_ids(browser: &Browser) -> Vec<u64> {
    browser
        .host
        .store()
        .snapshot()
        .window(browser.window.as_str())
        .map(|window| window.chrome.toasts.iter().map(|t| t.id).collect())
        .unwrap_or_default()
}

fn largest_step(values: &[f32]) -> f32 {
    values
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .fold(0.0, f32::max)
}

#[gpui::test]
fn copying_again_keeps_the_shown_toast_in_place_instead_of_dropping_it_in_again(
    cx: &mut TestAppContext,
) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    push(
        &browser,
        cx,
        copied("Copied Current URL", motion_clock::now_ms()),
    );
    settle(&browser, cx, ARRIVE_MS + 100.0);
    let resting = top(&browser, cx, "toast").expect("the toast is drawn");
    let again = push(
        &browser,
        cx,
        copied("Copied Current URL", motion_clock::now_ms()),
    );
    assert_eq!(
        shown_ids(&browser),
        vec![again],
        "the newest copy owns the toast"
    );
    let mut tops = vec![resting, top(&browser, cx, "toast").expect("still drawn")];
    for _ in 0..40 {
        step(&browser, cx);
        tops.extend(top(&browser, cx, "toast"));
    }
    assert!(
        tops.iter().all(|y| (y - resting).abs() < 0.5),
        "the refreshed toast stays put instead of blinking out and dropping {ARRIVE_DROP}pt in again: {tops:?}"
    );
    assert!(
        browser.bounds(cx, "toast-leaving").is_none(),
        "the copy it replaced does not linger"
    );
}

#[gpui::test]
fn a_repeated_toast_glides_from_its_slot_to_the_bottom_of_the_stack(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let now = motion_clock::now_ms();
    push(&browser, cx, copied("Copied Current URL", now));
    push(
        &browser,
        cx,
        toast("Saved to Downloads", ToastKind::Info, None, now),
    );
    settle(&browser, cx, ARRIVE_MS + 200.0);
    let upper = top(&browser, cx, "toast-slot:0").expect("upper slot");
    let lower = top(&browser, cx, "toast-slot:1").expect("lower slot");
    push(
        &browser,
        cx,
        copied("Copied Current URL", motion_clock::now_ms()),
    );
    let mut moved = vec![upper, top(&browser, cx, "toast-slot:1").expect("moved")];
    let mut lifted = vec![lower, top(&browser, cx, "toast-slot:0").expect("lifted")];
    for _ in 0..40 {
        step(&browser, cx);
        moved.extend(top(&browser, cx, "toast-slot:1"));
        lifted.extend(top(&browser, cx, "toast-slot:0"));
    }
    assert!(
        (moved[1] - upper).abs() < 0.5,
        "the copy toast starts where it was, not at the bottom: {moved:?}"
    );
    assert!(
        moved.windows(2).all(|pair| pair[1] >= pair[0] - 0.01),
        "{moved:?}"
    );
    assert!(
        (lifted[1] - lower).abs() < 0.5,
        "the other toast starts where it was: {lifted:?}"
    );
    assert!(
        lifted.windows(2).all(|pair| pair[1] <= pair[0] + 0.01),
        "{lifted:?}"
    );
    assert!(
        (moved.last().unwrap() - lower).abs() < 0.5 && (lifted.last().unwrap() - upper).abs() < 0.5,
        "they end swapped: {moved:?} {lifted:?}"
    );
}

#[gpui::test]
fn a_toast_pushed_out_of_a_full_stack_rises_out_instead_of_vanishing(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let now = motion_clock::now_ms();
    let first = push(&browser, cx, toast("One", ToastKind::Info, None, now));
    for message in ["Two", "Three"] {
        push(&browser, cx, toast(message, ToastKind::Info, None, now));
    }
    settle(&browser, cx, ARRIVE_MS + 200.0);
    let oldest = top(&browser, cx, "toast-slot:0").expect("the oldest toast");
    push(
        &browser,
        cx,
        toast("Four", ToastKind::Info, None, motion_clock::now_ms()),
    );
    assert!(!shown_ids(&browser).contains(&first));
    let mut rising = vec![
        top(&browser, cx, "toast-leaving")
            .expect("the pushed-out toast is still drawn as it leaves"),
    ];
    assert!(
        (rising[0] - oldest).abs() < 0.5,
        "it leaves from its own slot: {oldest} vs {rising:?}"
    );
    for _ in 0..(LEAVE_MS as usize / FRAME.as_millis() as usize + 2) {
        step(&browser, cx);
        rising.extend(top(&browser, cx, "toast-leaving"));
    }
    assert!(
        rising.windows(2).all(|pair| pair[1] <= pair[0] + 0.01),
        "{rising:?}"
    );
    assert!(largest_step(&rising) < ARRIVE_DROP * 0.6, "{rising:?}");
    assert!(
        rising[0] - rising.last().unwrap() > LEAVE_RISE * 0.5,
        "it rises as it fades: {rising:?}"
    );
    assert!(
        browser.bounds(cx, "toast-leaving").is_none(),
        "gone once the rise-out ends"
    );
}

#[gpui::test]
fn a_clicked_toast_offers_no_button_while_it_fades_out(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let action = open_settings_action("advanced");
    let now = motion_clock::now_ms();
    push(
        &browser,
        cx,
        toast("One", ToastKind::Info, Some(&action), now),
    );
    settle(&browser, cx, ARRIVE_MS + 100.0);
    browser.click(cx, "toast-action");
    assert!(shown_ids(&browser).is_empty());
    let mut fading = 0;
    while browser.bounds(cx, "toast-leaving").is_some() {
        assert!(
            browser.bounds(cx, "toast-action").is_none(),
            "a click meant for the next toast would aim at the fading one, frame {fading}"
        );
        fading += 1;
        step(&browser, cx);
    }
    assert!(fading > 5, "the clicked toast fades out: {fading} frames");
}

#[gpui::test]
fn under_reduce_motion_a_pushed_out_toast_goes_at_once(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    let now = motion_clock::now_ms();
    for message in ["One", "Two", "Three", "Four"] {
        push(&browser, cx, toast(message, ToastKind::Info, None, now));
    }
    let lingering = browser.bounds(cx, "toast-leaving");
    cx.update(|cx| cx.set_reduce_motion(false));
    assert!(lingering.is_none());
}
