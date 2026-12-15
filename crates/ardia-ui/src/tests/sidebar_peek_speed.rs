use std::time::Duration;

use ardia_state::Action;
use ardia_state::model::EffectiveLayout;
use ardia_state::settings::SettingsPatch;
use gpui::TestAppContext;

use super::support::{Browser, SteppedClock};
use crate::msg::Msg;
use crate::sidebar::edge_peek::PEEK_CLOSE_DELAY;
use crate::sidebar::motion_clock;
use crate::window::motion::PEEK_IN;

const STEP: Duration = Duration::from_millis(10);
const STEPS: u32 = 15;

fn tick(cx: &mut TestAppContext) {
    motion_clock::advance(STEP);
    cx.executor().advance_clock(STEP);
}

fn peek(browser: &Browser, cx: &mut TestAppContext) -> (f32, f32) {
    browser
        .handle
        .update(cx, |view, _, _| {
            (view.peek.value(motion_clock::now()), view.peek.target())
        })
        .expect("open")
}

fn hover_edge(browser: &Browser, cx: &mut TestAppContext, over: bool) {
    browser
        .handle
        .update(cx, |view, window, cx| {
            if over {
                view.handle(Msg::EdgeHover(false), window, cx);
            }
            view.handle(Msg::EdgeHover(over), window, cx);
        })
        .expect("open");
    cx.run_until_parked();
}

fn samples(browser: &Browser, cx: &mut TestAppContext) -> Vec<f32> {
    let mut seen = vec![peek(browser, cx).0];
    for _ in 0..STEPS {
        tick(cx);
        seen.push(peek(browser, cx).0);
    }
    seen
}

fn wait_for_hide(browser: &Browser, cx: &mut TestAppContext) -> Duration {
    let mut waited = Duration::ZERO;
    while peek(browser, cx).1 > 0.5 {
        assert!(
            waited < PEEK_CLOSE_DELAY * 2,
            "the peek never starts hiding"
        );
        tick(cx);
        waited += STEP;
    }
    waited
}

fn hidden_arc_sidebar(cx: &mut TestAppContext) -> Browser {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("addressBar", "sidebar"),
            from_sync: false,
        },
    );
    browser.keys(cx, "cmd-s");
    browser
        .handle
        .update(cx, |view, _, _| view.dock.snap(0.0))
        .expect("open");
    browser.redraw(cx);
    assert_eq!(
        browser.state().effective_layout(browser.window.as_str()),
        EffectiveLayout::ArcSidebar
    );
    browser
}

#[gpui::test]
fn the_floating_sidebar_hides_at_the_speed_and_curve_it_reveals(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = hidden_arc_sidebar(cx);
    hover_edge(&browser, cx, true);
    assert_eq!(peek(&browser, cx).1, 1.0, "the edge reveals the sidebar");
    let reveal = samples(&browser, cx);
    assert_eq!(reveal[0], 0.0);
    assert_eq!(*reveal.last().expect("samples"), 1.0, "{reveal:?}");
    assert!(reveal[5] > 0.6, "the reveal starts fast: {reveal:?}");

    browser.redraw(cx);
    hover_edge(&browser, cx, false);
    let waited = wait_for_hide(&browser, cx);
    assert_eq!(waited, Duration::ZERO);
    let hide = samples(&browser, cx);
    for (step, (shown, hidden)) in reveal.iter().zip(&hide).enumerate() {
        assert!(
            (shown - (1.0 - hidden)).abs() < 1e-4,
            "{}ms in, the hide has covered {} of the way and the reveal {shown}: reveal {reveal:?} hide {hide:?}",
            step as u32 * STEP.as_millis() as u32,
            1.0 - hidden,
        );
    }
    assert_eq!(STEP * STEPS, PEEK_IN);
}

#[gpui::test]
fn reentering_the_edge_mid_hide_turns_the_sidebar_back_from_where_it_is(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = hidden_arc_sidebar(cx);
    hover_edge(&browser, cx, true);
    samples(&browser, cx);
    hover_edge(&browser, cx, false);
    wait_for_hide(&browser, cx);
    for _ in 0..5 {
        tick(cx);
    }
    let (mid, target) = peek(&browser, cx);
    assert_eq!(target, 0.0);
    assert!(mid > 0.1 && mid < 0.9, "mid-hide at {mid}");

    hover_edge(&browser, cx, true);
    let back = samples(&browser, cx);
    assert_eq!(peek(&browser, cx).1, 1.0);
    assert!(
        (back[0] - mid).abs() < 1e-5,
        "the turn starts where the hide was: {mid} then {back:?}"
    );
    assert!(
        back.windows(2).all(|pair| pair[1] >= pair[0]),
        "the turn never steps back: {back:?}"
    );
    assert!(back.iter().all(|value| *value <= 1.0), "{back:?}");
    assert_eq!(*back.last().expect("samples"), 1.0, "{back:?}");
}
