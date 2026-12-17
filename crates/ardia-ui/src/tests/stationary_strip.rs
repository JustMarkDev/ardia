use std::time::Duration;

use ardia_state::model::TabLayout;
use gpui::TestAppContext;

use super::support::{Browser, InWindow, SteppedClock, id_selector};
use crate::sidebar::motion_clock;
use crate::sidebar::strip_layout::SELECTED_SINK;
use crate::window::layout::ChromeLayout;
use crate::window::layout::STRIP_LANDING_FADE;

const FRAME: Duration = Duration::from_micros(8_333);
const SETTLE_FRAMES: usize = 40;
const SETTLED_BY_FRAMES: usize = 24;

struct Step {
    layout: ChromeLayout,
    tab: Option<gpui::Bounds<gpui::Pixels>>,
    body: Option<gpui::Bounds<gpui::Pixels>>,
    uncovered: Option<gpui::Bounds<gpui::Pixels>>,
    held: Option<gpui::Bounds<gpui::Pixels>>,
    strip_ink: f32,
}

fn strip_ink_above_the_card(browser: &Browser, cx: &mut TestAppContext, card_top: f32) -> f32 {
    cx.in_window(browser.handle.into(), |_, window, _| {
        let scale = window.scale_factor();
        let edge = gpui::ScaledPixels(card_top * scale + 0.5);
        window
            .rendered_scene()
            .flatten_groups()
            .quads
            .iter()
            .filter(|q| {
                let mask = q.content_mask.bounds;
                mask.size.height.0 > 0.0 && mask.origin.y.0 + mask.size.height.0 <= edge.0
            })
            .filter_map(|q| q.background.as_solid().map(|fill| fill.a))
            .fold(0.0, f32::max)
    })
}

fn step(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) -> Step {
    motion_clock::advance(FRAME);
    browser.redraw(cx);
    Step {
        layout: browser
            .view(cx, |view| view.chrome_layout())
            .expect("the window is laid out"),
        tab: browser.bounds(cx, selector),
        body: browser.bounds(cx, "strip-selected-body"),
        uncovered: browser.bounds(cx, "tab-strip-uncovered"),
        held: browser.bounds(cx, "page-held"),
        strip_ink: browser
            .view(cx, |view| view.chrome_layout())
            .map_or(0.0, |layout| {
                strip_ink_above_the_card(browser, cx, layout.card.y)
            }),
    }
}

fn strip_browser(cx: &mut TestAppContext) -> (Browser, &'static str) {
    strip_browser_framed(cx, None)
}

fn strip_browser_framed(cx: &mut TestAppContext, frame: Option<u8>) -> (Browser, &'static str) {
    let browser = Browser::open(cx);
    if let Some(frame) = frame {
        browser.patch(
            cx,
            ardia_state::settings::SettingsPatch::new().set("pageFrame", frame),
        );
    }
    browser.set_tab_layout(cx, TabLayout::Top);
    browser.new_tab(cx, "https://one.test/");
    let active = browser.new_tab(cx, "https://two.test/");
    browser.activate_tab(cx, &active);
    for _ in 0..SETTLE_FRAMES {
        motion_clock::advance(FRAME);
        browser.redraw(cx);
    }
    (browser, id_selector("strip-tab", active.as_str()))
}

fn rising(values: &[f32]) -> bool {
    values.windows(2).all(|pair| pair[1] >= pair[0])
}

#[gpui::test]
fn the_top_strip_holds_still_while_the_card_uncovers_and_covers_it(cx: &mut TestAppContext) {
    for frame in [0, 9, 12] {
        strip_holds_still_under_a_frame_of(cx, frame);
    }
}

fn strip_holds_still_under_a_frame_of(cx: &mut TestAppContext, frame: u8) {
    let _clock = SteppedClock::start();
    let (browser, selector) = strip_browser_framed(cx, Some(frame));
    let rest = browser
        .bounds(cx, selector)
        .expect("the selected tab is drawn");
    let body_rest = browser
        .bounds(cx, "strip-selected-body")
        .expect("the selected tab's shape is drawn")
        .top();
    for hiding in [true, false] {
        browser.toggle_sidebar(cx);
        let steps: Vec<Step> = (0..SETTLE_FRAMES)
            .map(|_| step(&browser, cx, selector))
            .collect();
        let mut tops = Vec::new();
        let mut alphas = Vec::new();
        let mut inks = Vec::new();
        let mut sinks = Vec::new();
        for (at, step) in steps.iter().enumerate() {
            if step.layout.strip.is_some() {
                sinks.extend(step.body.map(|body| f32::from(body.top() - body_rest)));
                assert_eq!(
                    step.tab,
                    Some(rest),
                    "frame {frame} hiding={hiding} frame {at}: the selected tab moved under the card"
                );
                assert_eq!(
                    step.layout.controls,
                    Some(ardia_theme::layout::lights::TOP_STRIP_CENTER),
                    "hiding={hiding} frame {at}: the window controls moved"
                );
                let covered = step.layout.card.y < ardia_theme::layout::tab_strip::CARD_TOP;
                assert_eq!(
                    step.uncovered.map(|band| band.bottom()),
                    covered.then(|| gpui::px(step.layout.card.y)),
                    "hiding={hiding} frame {at}: the strip shows through the card instead of ending at its edge"
                );
                let above_rest = step.layout.card.y - step.layout.frame.inset;
                if covered && above_rest >= STRIP_LANDING_FADE {
                    inks.push(step.strip_ink);
                }
                if above_rest <= 1.0 {
                    assert!(
                        step.strip_ink <= 0.2,
                        "hiding={hiding} frame {at}: the tops of the tabs peek out above the landed card at {}",
                        step.strip_ink
                    );
                }
            }
            tops.push(step.layout.card.y);
            alphas.push(step.layout.lights_alpha(step.layout.strip_cover(0.0)));
        }
        assert!(
            inks.len() > 1 && inks.iter().all(|ink| (ink - inks[0]).abs() < 1e-3),
            "hiding={hiding}: the card covers the tabs from below instead of fading them: {inks:?}"
        );
        let deepest = sinks.iter().fold(0.0_f32, |most, sink| most.max(*sink));
        assert!(
            deepest >= SELECTED_SINK - 0.5,
            "hiding={hiding}: the selected tab stayed tall instead of sinking toward the card: {sinks:?}"
        );
        if hiding {
            tops.reverse();
            alphas.reverse();
        } else {
            sinks.reverse();
        }
        assert!(
            rising(&sinks) && (hiding || sinks.first().is_some_and(|sink| sink.abs() < 0.5)),
            "hiding={hiding}: the selected tab sank out of step with the card: {sinks:?}"
        );
        assert!(
            rising(&tops),
            "hiding={hiding}: the card edge turned back: {tops:?}"
        );
        assert!(
            rising(&alphas),
            "hiding={hiding}: the lights flickered instead of fading with the cover: {alphas:?}"
        );
        let travel = (tops[SETTLE_FRAMES - 1] - tops[0]).abs();
        assert!(
            travel > 20.0,
            "hiding={hiding}: the card barely moved: {tops:?}"
        );
        let ordered: Vec<f32> = steps.iter().map(|step| step.layout.card.y).collect();
        let settled = ordered[SETTLE_FRAMES - 1];
        let landed = ordered
            .iter()
            .position(|top| (top - settled).abs() < 0.5)
            .expect("the card lands");
        assert!(
            landed <= SETTLED_BY_FRAMES,
            "hiding={hiding}: the card took {landed} frames to land: {ordered:?}"
        );
        let first_move = (ordered[1] - ordered[0]).abs();
        assert!(
            first_move > 0.0,
            "hiding={hiding}: the card waited before moving: {ordered:?}"
        );
    }
}

#[gpui::test]
fn a_second_press_mid_slide_turns_the_card_back_without_a_jump(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, selector) = strip_browser(cx);
    let rest = browser
        .view(cx, |view| view.chrome_layout())
        .expect("the window is laid out")
        .card
        .y;
    browser.toggle_sidebar(cx);
    let mut tops: Vec<f32> = std::iter::once(rest)
        .chain((0..4).map(|_| step(&browser, cx, selector).layout.card.y))
        .collect();
    browser.toggle_sidebar(cx);
    tops.extend((0..SETTLE_FRAMES).map(|_| step(&browser, cx, selector).layout.card.y));
    let deltas: Vec<f32> = tops.windows(2).map(|pair| pair[1] - pair[0]).collect();
    let largest = deltas.iter().fold(0.0_f32, |most, d| most.max(d.abs()));
    let turns = deltas
        .windows(2)
        .filter(|pair| pair[0] * pair[1] < 0.0)
        .count();
    assert!(
        turns <= 1,
        "the card wobbled instead of turning once: {tops:?}"
    );
    let deepest = tops.iter().fold(rest, |low, top| low.min(*top));
    assert!(
        largest < (rest - deepest) * 0.5,
        "the card jumped on the second press: {tops:?}"
    );
    assert!(
        (tops[tops.len() - 1] - rest).abs() < 0.5,
        "the card went back to where it began: {tops:?}"
    );
}

#[gpui::test]
fn a_web_page_rides_the_card_at_one_height_instead_of_resizing_every_frame(
    cx: &mut TestAppContext,
) {
    let _clock = SteppedClock::start();
    let (browser, selector) = strip_browser(cx);
    browser.toggle_sidebar(cx);
    let hiding: Vec<Step> = (0..SETTLE_FRAMES)
        .map(|_| step(&browser, cx, selector))
        .collect();
    let hidden = hiding[SETTLE_FRAMES - 1]
        .held
        .expect("the page is drawn with the strip hidden");
    browser.toggle_sidebar(cx);
    let showing: Vec<Step> = (0..SETTLE_FRAMES)
        .map(|_| step(&browser, cx, selector))
        .collect();
    for (name, steps) in [("hiding", &hiding), ("showing", &showing)] {
        let settled = steps[SETTLE_FRAMES - 1].layout.card.y;
        let moving: Vec<&Step> = steps
            .iter()
            .filter(|step| (step.layout.card.y - settled).abs() >= 0.5)
            .collect();
        assert!(moving.len() > 2, "{name}: the card did not slide");
        for step in moving {
            let held = step.held.expect("the page is drawn mid-slide");
            assert_eq!(
                held.size.height, hidden.size.height,
                "{name}: the page resized mid-slide instead of riding the card"
            );
            assert_eq!(
                held.top(),
                gpui::px(step.layout.page().y),
                "{name}: the page fell out of step with the toolbar"
            );
        }
    }
}
