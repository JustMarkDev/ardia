use gpui::{Bounds, Pixels, TestAppContext};

use super::motion_check_search::{GROW_TEXT, Opener, stage};
use super::support::{Browser, FRAME, InWindow, SteppedClock};
use crate::omnibox::motion::MORPH;
use crate::sidebar::motion_clock;

const PT: f32 = 0.5;

#[derive(Clone, Copy, Debug)]
struct Outline {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    radius: f32,
    alpha: f32,
}

impl Outline {
    fn edges(&self) -> [f32; 5] {
        [self.left, self.top, self.right, self.bottom, self.radius]
    }
}

fn outline(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) -> Option<Outline> {
    let (quads, scale) = cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        (window.painted_quads(), window.scale_factor())
    });
    let drawn: Bounds<Pixels> = browser.visual(cx).debug_bounds(selector)?;
    let (left, top) = (f32::from(drawn.left()), f32::from(drawn.top()));
    let (right, bottom) = (f32::from(drawn.right()), f32::from(drawn.bottom()));
    let shell = quads.iter().filter(|quad| {
        let at = |v: gpui::ScaledPixels, want: f32| (v.0 / scale - want).abs() < PT;
        at(quad.bounds.origin.x, left)
            && at(quad.bounds.origin.y, top)
            && at(quad.bounds.origin.x + quad.bounds.size.width, right)
            && at(quad.bounds.origin.y + quad.bounds.size.height, bottom)
            && quad.background.as_solid().is_some_and(|fill| fill.a > 0.0)
    });
    let shell = shell.max_by(|a, b| {
        a.corner_radii
            .top_left
            .0
            .total_cmp(&b.corner_radii.top_left.0)
    })?;
    Some(Outline {
        left,
        top,
        right,
        bottom,
        radius: shell.corner_radii.top_left.0 / scale,
        alpha: shell.background.as_solid().map_or(0.0, |fill| fill.a),
    })
}

fn step(cx: &mut TestAppContext) {
    motion_clock::advance(FRAME);
    cx.executor().advance_clock(FRAME);
    cx.run_until_parked();
}

fn film(
    browser: &Browser,
    cx: &mut TestAppContext,
    selector: &'static str,
    frames: usize,
) -> Vec<Option<Outline>> {
    let mut shots = vec![outline(browser, cx, selector)];
    for _ in 0..frames {
        step(cx);
        shots.push(outline(browser, cx, selector));
    }
    shots
}

fn field(browser: &Browser, cx: &mut TestAppContext) -> Outline {
    let drawn = browser.drawn(cx, "url-field");
    Outline {
        left: f32::from(drawn.left()),
        top: f32::from(drawn.top()),
        right: f32::from(drawn.right()),
        bottom: f32::from(drawn.bottom()),
        radius: ardia_theme::layout::toolbar::REGULAR.field_radius,
        alpha: 1.0,
    }
}

fn near(a: &Outline, b: &Outline) -> bool {
    a.edges()
        .iter()
        .zip(b.edges())
        .all(|(x, y)| (x - y).abs() <= PT)
}

fn frames_of(ms: u64) -> usize {
    (ms as f32 / (FRAME.as_secs_f32() * 1000.0)).ceil() as usize
}

fn moves_as_one(name: &str, shots: &[Outline], from: &Outline, to: &Outline) {
    let travel: Vec<(usize, f32)> = from
        .edges()
        .iter()
        .zip(to.edges())
        .map(|(a, b)| b - a)
        .enumerate()
        .filter(|(_, d)| d.abs() > 2.0)
        .collect();
    assert!(
        travel.len() >= 4,
        "{name}: the left, top, right and bottom edges all travel, got {travel:?} from {from:?} to {to:?}"
    );
    let &(lead, lead_travel) = travel
        .iter()
        .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        .expect("an edge travels");
    let mut last = from.edges();
    for (n, shot) in shots.iter().enumerate() {
        let progress = (shot.edges()[lead] - from.edges()[lead]) / lead_travel;
        for &(edge, d) in &travel {
            let at = shot.edges()[edge];
            let linked = from.edges()[edge] + progress * d;
            assert!(
                (at - linked).abs() <= 0.75,
                "{name}: frame {n} edge {edge} is at {at}, the shared progress {progress:.3} puts it at {linked} ({shot:?})"
            );
            assert!(
                (at - last[edge]) * d.signum() >= -PT && (at - to.edges()[edge]) * d.signum() <= PT,
                "{name}: frame {n} edge {edge} goes back or past its end ({at} after {})",
                last[edge]
            );
            last[edge] = at;
        }
    }
}

#[gpui::test]
fn the_toolbar_command_panel_grows_out_of_the_url_field_as_one_shape(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = stage(cx, Opener::ToolbarField);
    film(&browser, cx, "command-panel", 4);
    let from = field(&browser, cx);
    browser.keys(cx, "cmd-l");
    let shots: Vec<Outline> = film(&browser, cx, "command-panel", 20)
        .into_iter()
        .map(|shot| shot.expect("the panel is drawn every frame it is open"))
        .collect();
    let first = shots[0];
    let rest = *shots.last().expect("frames");
    assert!(
        near(&first, &from),
        "the first frame is the URL field itself: {first:?} vs the field {from:?}"
    );
    assert!(
        (rest.radius - crate::omnibox::view::HERO_RADIUS).abs() < PT,
        "the panel rests with its own corners: {rest:?}"
    );
    moves_as_one("open", &shots, &from, &rest);
    let settled = shots
        .iter()
        .position(|shot| near(shot, &rest))
        .expect("the panel settles");
    let crisp = shots
        .iter()
        .position(|shot| (shot.bottom - from.bottom) >= 0.9 * (rest.bottom - from.bottom))
        .expect("the panel opens");
    eprintln!(
        "open latency: 90% at frame {crisp} ({:.0} ms), settled at frame {settled} ({:.0} ms)",
        crisp as f32 * FRAME.as_secs_f32() * 1000.0,
        settled as f32 * FRAME.as_secs_f32() * 1000.0
    );
    assert!(
        settled <= frames_of(MORPH.open.ms) + 1,
        "the panel settles within its {} ms open, at frame {settled}",
        MORPH.open.ms
    );
    assert!(
        crisp <= frames_of(MORPH.open.ms / 2),
        "the panel is most of the way open in the first half of its open, at frame {crisp}"
    );

    browser.keys(cx, "escape");
    let closing: Vec<Outline> = film(&browser, cx, "command-panel", 12)
        .into_iter()
        .flatten()
        .collect();
    assert!(
        closing.len() >= 3,
        "the panel closes over a few frames: {closing:?}"
    );
    moves_as_one("close", &closing, &rest, &from);
    let last = closing.last().expect("frames");
    assert!(
        (last.left - from.left).abs() < 6.0 && (last.right - from.right).abs() < 12.0,
        "the panel folds back into the URL field: {last:?} vs {from:?}"
    );
}

#[gpui::test]
fn reversing_the_toolbar_panel_mid_fade_keeps_its_opacity_and_outline(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = stage(cx, Opener::ToolbarField);
    browser.keys(cx, "cmd-l");
    let rest = film(&browser, cx, "command-panel", 20)
        .pop()
        .flatten()
        .expect("open panel");
    browser.keys(cx, "escape");
    let turning = (0..frames_of(MORPH.close.ms))
        .find_map(|_| {
            step(cx);
            outline(&browser, cx, "command-panel").filter(|shot| shot.alpha < rest.alpha - 0.01)
        })
        .expect("the panel fades back into the field");
    browser.keys(cx, "cmd-l");
    let resumed = outline(&browser, cx, "command-panel").expect("reopened panel");
    assert!(near(&turning, &resumed), "{turning:?} vs {resumed:?}");
    assert!(
        (turning.alpha - resumed.alpha).abs() < 0.001,
        "{turning:?} vs {resumed:?}"
    );
}

#[gpui::test]
fn reduce_motion_opens_the_toolbar_command_panel_at_rest(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = stage(cx, Opener::ToolbarField);
    browser.keys(cx, "cmd-l");
    let rest = film(&browser, cx, "command-panel", 20)
        .pop()
        .flatten()
        .expect("the panel is open");
    browser.keys(cx, "escape");
    film(&browser, cx, "command-panel", 20);
    cx.update(|cx| cx.set_reduce_motion(true));
    browser.redraw(cx);
    browser.keys(cx, "cmd-l");
    let first = outline(&browser, cx, "command-panel").expect("the panel is open");
    browser.keys(cx, "escape");
    let gone = outline(&browser, cx, "command-panel");
    cx.update(|cx| cx.set_reduce_motion(false));
    assert!(
        near(&first, &rest),
        "with Reduce Motion the panel is at rest on its first frame: {first:?} vs {rest:?}"
    );
    assert!(
        gone.is_none(),
        "with Reduce Motion Escape closes the panel at once"
    );
}

#[gpui::test]
fn the_command_panel_list_glides_to_its_new_height_when_rows_arrive(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = stage(cx, Opener::ToolbarField);
    browser.keys(cx, "cmd-l");
    film(&browser, cx, "command-panel", 20);
    browser.typed(cx, GROW_TEXT);
    let bottoms: Vec<f32> = film(&browser, cx, "command-panel", 20)
        .into_iter()
        .map(|shot| shot.expect("the panel stays open").bottom)
        .collect();
    let (from, to) = (bottoms[0], *bottoms.last().expect("frames"));
    let travel = to - from;
    assert!(
        travel > 20.0,
        "typing adds rows and the panel grows: {bottoms:?}"
    );
    let largest = bottoms
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max);
    let moving = bottoms
        .windows(2)
        .filter(|w| (w[1] - w[0]).abs() > 0.05)
        .count();
    assert!(
        moving >= 3 && largest < 0.75 * travel,
        "the footer glides over a few frames instead of jumping {travel:.1}pt at once: {bottoms:?}"
    );
    assert!(
        bottoms.windows(2).all(|w| w[1] >= w[0] - 0.01),
        "the panel only grows on its way to the new height: {bottoms:?}"
    );
}

fn find_stage(cx: &mut TestAppContext) -> Browser {
    let browser = stage(cx, Opener::ToolbarField);
    browser.keys(cx, "cmd-f");
    browser.typed(cx, "docs");
    browser
}

#[gpui::test]
fn the_find_bar_eases_out_when_it_closes(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = find_stage(cx);
    let rest = film(&browser, cx, "find-bar", 20)
        .pop()
        .flatten()
        .expect("the find bar is open");
    browser.keys(cx, "escape");
    let leaving: Vec<Option<Outline>> = film(&browser, cx, "find-bar-leaving", 12);
    let drawn: Vec<Outline> = leaving.iter().flatten().copied().collect();
    assert!(
        drawn.len() >= 3,
        "the closed bar stays on screen for a few frames while it fades: {leaving:?}"
    );
    assert!(
        (drawn[0].alpha - rest.alpha).abs() < 0.05 && (drawn[0].top - rest.top).abs() < PT,
        "the fade starts from the open bar: {:?} vs {rest:?}",
        drawn[0]
    );
    for pair in drawn.windows(2) {
        assert!(
            pair[1].alpha <= pair[0].alpha + 0.01 && pair[1].top <= pair[0].top + 0.01,
            "the bar fades and lifts steadily: {drawn:?}"
        );
    }
    assert!(
        leaving.last().is_some_and(Option::is_none),
        "the bar is gone within the fast exit: {leaving:?}"
    );
    assert!(
        drawn.len() <= frames_of(ardia_theme::motion::FAST_MS) + 1,
        "the exit is the fast token: {} frames",
        drawn.len()
    );
}

#[gpui::test]
fn the_find_bar_does_not_replay_its_entrance_when_its_tab_returns(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = find_stage(cx);
    let tab = browser.active();
    let rest = film(&browser, cx, "find-bar", 20)
        .pop()
        .flatten()
        .expect("the find bar is open");
    browser.new_tab(cx, "https://other.test/page");
    film(&browser, cx, "find-bar", 4);
    browser.activate_tab(cx, &tab);
    let back = outline(&browser, cx, "find-bar").expect("the find bar is back");
    assert!(
        (back.alpha - rest.alpha).abs() < 0.01 && (back.top - rest.top).abs() < PT,
        "back on its tab the find bar is at rest on the first frame: {back:?} vs {rest:?}"
    );
}
