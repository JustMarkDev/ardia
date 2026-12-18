use std::time::Duration;

use ardia_state::model::EffectiveLayout;
use ardia_state::settings::SettingsPatch;
use gpui::TestAppContext;

use super::support::{Browser, SteppedClock};
use crate::msg::Msg;
use crate::sidebar::edge_peek::PEEK_CLOSE_DEBOUNCE;
use crate::sidebar::motion_clock;
use crate::window::motion::PEEK_IN;

const STEP: Duration = Duration::from_millis(10);
const STEPS: u32 = 15;

fn tick(cx: &mut TestAppContext) {
    motion_clock::advance(STEP);
    cx.executor().advance_clock(STEP);
}

fn peek(browser: &Browser, cx: &mut TestAppContext) -> (f32, f32) {
    browser.update(cx, |view, _, _| {
        (view.peek.value(motion_clock::now()), view.peek.target())
    })
}

fn hover_edge(browser: &Browser, cx: &mut TestAppContext, over: bool) {
    browser.update(cx, |view, window, cx| {
        if over {
            view.handle(Msg::EdgeHover(false), window, cx);
        }
        view.handle(Msg::EdgeHover(over), window, cx);
    });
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
            waited < PEEK_CLOSE_DEBOUNCE * 2,
            "the peek never starts hiding"
        );
        tick(cx);
        waited += STEP;
    }
    waited
}

fn hidden_arc_sidebar(cx: &mut TestAppContext) -> Browser {
    let browser = Browser::open(cx);
    browser.patch(cx, SettingsPatch::new().set("addressBar", "sidebar"));
    browser.keys(cx, "cmd-s");
    browser.update(cx, |view, _, _| view.snap_dock(0.0));
    browser.redraw(cx);
    assert_eq!(
        browser.state().effective_layout(browser.window.as_str()),
        EffectiveLayout::ArcSidebar
    );
    browser
}

#[gpui::test]
fn arc_peek_keeps_native_chrome_with_the_toggle_on_every_frame(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let _platform = super::support::DrawnPlatform::on(cx, ardia_state::platform::Platform::Mac);
    for side in ["left", "right"] {
        check_arc_peek(cx, side);
    }
}

fn check_arc_peek(cx: &mut TestAppContext, side: &str) {
    use super::support::{InWindow, MacGlass, near};
    use crate::window::caption_buttons::{LIGHT, LIGHT_PITCH};
    use ardia_theme::layout::lights;

    let browser = hidden_arc_sidebar(cx);
    browser.visual(cx).composite_mac_glass(true);
    crate::look::note_liquid_glass_available(true);
    browser.patch(
        cx,
        SettingsPatch::new()
            .set("glassTintAmount", 0.5)
            .set("sidebarSide", side)
            .set("sidebarWidth", 240)
            .set("showSidebarButton", true)
            .set("interfaceScale", 1.0),
    );
    hover_edge(&browser, cx, true);
    let mut gaps = Vec::new();
    for _ in 0..STEPS {
        tick(cx);
        browser.redraw(cx);
        cx.in_window(browser.handle.into(), |_, window, _| {
            let scene = window.rendered_scene();
            let panel = window.debug_bounds("peek-sidebar").expect("moving panel");
            let scale = window.scale_factor();
            let x = f32::from(panel.left());
            assert!(
                scene.visual_effect_regions.iter().any(|effect| {
                    near(effect.bounds.left().0 / scale, x)
                        && near(effect.bounds.size.width.0 / scale, 240.)
                        && near(effect.bounds.top().0 / scale, f32::from(panel.top()))
                }),
                "missing native panel at {x}"
            );
            let (origin, alpha) = scene.traffic_lights.expect("lights belong to this scene");
            let center = x + lights::ARC_CENTER[0];
            let width = f32::from(window.viewport_size().width);
            if center <= -lights::REACH || center >= width + lights::REACH {
                assert!(f32::from(origin.x) < -lights::REACH);
                return;
            }
            assert_eq!(alpha, 1.);
            assert!(near(f32::from(origin.x) + LIGHT / 2., center));
            if x + crate::sidebar::header::TOOLS_TOGGLE_X >= width {
                return;
            }
            let toggle = window.debug_bounds("arc-sidebar-toggle").expect("toggle");
            let green_end = f32::from(origin.x) + 2. * LIGHT_PITCH + LIGHT;
            let gap = f32::from(toggle.left()) - green_end;
            assert!(gap > 0., "green overlaps the toggle at {x}");
            gaps.push((x, gap));
        });
    }
    let &(end, rest) = gaps.last().expect("the lights became visible");
    assert!(gaps.len() >= 3 && (end - gaps[0].0).abs() > 20., "{gaps:?}");
    assert!(gaps.iter().all(|(_, gap)| near(*gap, rest)), "{gaps:?}");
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
