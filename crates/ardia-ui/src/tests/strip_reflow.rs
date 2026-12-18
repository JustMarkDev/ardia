use std::time::Duration;

use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, TabId};
use gpui::{Modifiers, MouseButton, Pixels, Point, TestAppContext, point, px};

use super::support::{Browser, SteppedClock, tab_selector as selector, top_strip};
use crate::sidebar::motion_clock;

const FRAME: Duration = Duration::from_millis(8);
const NEW_TAB: &str = "~new";

fn tick(browser: &Browser, cx: &mut TestAppContext) {
    motion_clock::advance(FRAME);
    cx.executor().advance_clock(FRAME);
    browser.redraw(cx);
}

fn strip_of(cx: &mut TestAppContext, mode: &str, count: usize) -> (Browser, Vec<TabId>) {
    let browser = top_strip(cx);
    browser.patch(cx, SettingsPatch::new().set("tabStripMode", mode));
    let mut tabs = vec![browser.active()];
    for i in 1..count {
        tabs.push(browser.new_tab(cx, &format!("https://reflow{i}.test/")));
    }
    browser.settle_strip(cx);
    (browser, tabs)
}

fn order(browser: &Browser) -> Vec<String> {
    let mut keys: Vec<String> = browser
        .state()
        .window(browser.window.as_str())
        .expect("the window")
        .tab_ids
        .iter()
        .map(ToString::to_string)
        .collect();
    keys.push(NEW_TAB.to_owned());
    keys
}

fn edges(browser: &Browser, cx: &mut TestAppContext, keys: &[String]) -> Vec<Option<(f32, f32)>> {
    keys.iter()
        .map(|key| {
            let drawn = if key == NEW_TAB {
                browser.bounds(cx, "strip-new-tab")
            } else {
                browser.bounds(cx, selector("strip-tab", &TabId::new(key)))
            }?;
            let left = f32::from(drawn.origin.x);
            Some((left, left + f32::from(drawn.size.width)))
        })
        .collect()
}

fn film(
    browser: &Browser,
    cx: &mut TestAppContext,
    keys: &[String],
) -> Vec<Vec<Option<(f32, f32)>>> {
    let mut frames = vec![edges(browser, cx, keys)];
    for _ in 0..40 {
        tick(browser, cx);
        frames.push(edges(browser, cx, keys));
    }
    frames
}

fn neighbours_touch_every_frame(
    name: &str,
    before: &[String],
    after: &[String],
    frames: &[Vec<Option<(f32, f32)>>],
) {
    let rest = frames.last().expect("frames");
    let pairs: Vec<(usize, usize)> = (1..after.len())
        .filter(|&i| {
            let (a, b) = (&after[i - 1], &after[i]);
            let was = |k: &String| before.iter().position(|x| x == k);
            match (was(a), was(b)) {
                (Some(x), Some(y)) => y == x + 1,
                _ => true,
            }
        })
        .map(|i| (i - 1, i))
        .collect();
    for (frame, shot) in frames.iter().enumerate() {
        for &(a, b) in &pairs {
            let (Some(left), Some(right), Some(rest_left), Some(rest_right)) =
                (shot[a], shot[b], rest[a], rest[b])
            else {
                continue;
            };
            let gap = right.0 - left.1;
            let rest_gap = rest_right.0 - rest_left.1;
            assert!(
                gap >= -0.5 && gap <= rest_gap + 0.5,
                "{name}: frame {frame}, {} ends at {} and {} starts at {}, a gap of {gap} where the strip rests at {rest_gap}",
                after[a],
                left.1,
                after[b],
                right.0,
            );
        }
    }
}

fn edges_share_one_curve(name: &str, keys: &[String], frames: &[Vec<Option<(f32, f32)>>]) {
    let rest = frames.last().expect("frames");
    for (i, key) in keys.iter().enumerate() {
        let shown: Vec<(f32, f32)> = frames.iter().filter_map(|f| f[i]).collect();
        let (Some(first), Some(last)) = (shown.first(), rest[i]) else {
            continue;
        };
        let lefts: Vec<f32> = shown.iter().map(|e| e.0).collect();
        let rights: Vec<f32> = shown.iter().map(|e| e.1).collect();
        for (edge, values, from, to) in [
            ("left", &lefts, first.0, last.0),
            ("right", &rights, first.1, last.1),
        ] {
            let toward = (to - from).signum();
            assert!(
                values
                    .windows(2)
                    .all(|pair| (pair[1] - pair[0]) * toward >= -0.5),
                "{name}: {key}'s {edge} edge turns back or overshoots: {values:?}"
            );
        }
        let (left_travel, right_travel) = (last.0 - first.0, last.1 - first.1);
        if left_travel.abs().min(right_travel.abs()) < 8.0 {
            continue;
        }
        for (frame, edge) in shown.iter().enumerate() {
            let left = (edge.0 - first.0) / left_travel;
            let right = (edge.1 - first.1) / right_travel;
            assert!(
                (left - right).abs() < 0.1,
                "{name}: frame {frame}, {key}'s left edge is {left} of the way and its right edge {right}"
            );
        }
    }
}

fn reflows_in_one_motion(cx: &mut TestAppContext, mode: &str) {
    let _clock = SteppedClock::start();
    let (browser, _) = strip_of(cx, mode, 5);
    let before = order(&browser);
    let resting = edges(&browser, cx, &before);
    browser.keys(cx, "cmd-t");
    let opened = order(&browser);
    let frames = film(&browser, cx, &opened);
    let name = format!("{mode} cmd-t");
    for (key, was) in before.iter().zip(&resting) {
        let at = opened.iter().position(|k| k == key).expect("still open");
        let first = frames[0][at].expect("drawn on the first frame");
        let was = was.expect("drawn before");
        assert!(
            (first.0 - was.0).abs() < 0.5,
            "{name}: {key} starts where it was, {first:?} vs {was:?}"
        );
    }
    neighbours_touch_every_frame(&name, &before, &opened, &frames);
    edges_share_one_curve(&name, &opened, &frames);
    browser.settle_strip(cx);
    assert_eq!(frames.last(), Some(&edges(&browser, cx, &opened)));

    browser.keys(cx, "cmd-w");
    let closed = order(&browser);
    let frames = film(&browser, cx, &closed);
    let name = format!("{mode} cmd-w");
    neighbours_touch_every_frame(&name, &opened, &closed, &frames);
    edges_share_one_curve(&name, &closed, &frames);
    browser.settle_strip(cx);
    assert_eq!(frames.last(), Some(&edges(&browser, cx, &closed)));
}

#[gpui::test]
fn opening_and_closing_a_classic_strip_tab_moves_each_chip_as_one_piece(cx: &mut TestAppContext) {
    reflows_in_one_motion(cx, "classic");
}

#[gpui::test]
fn opening_and_closing_an_even_strip_tab_moves_each_chip_as_one_piece(cx: &mut TestAppContext) {
    reflows_in_one_motion(cx, "simple");
}

#[gpui::test]
fn reduce_motion_lands_a_strip_open_at_once(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, _) = strip_of(cx, "simple", 5);
    cx.update(|cx| cx.set_reduce_motion(true));
    browser.keys(cx, "cmd-t");
    let opened = order(&browser);
    let first = edges(&browser, cx, &opened);
    browser.settle_strip(cx);
    let rest = edges(&browser, cx, &opened);
    cx.update(|cx| cx.set_reduce_motion(false));
    assert_eq!(first, rest);
}

fn scrolled(browser: &Browser) -> f32 {
    -f32::from(
        crate::sidebar::tab_strip::scroll_handle(&browser.window)
            .offset()
            .x,
    )
}

fn glides_without_a_cut(name: &str, values: &[f32]) {
    let (from, to) = (values[0], *values.last().expect("values"));
    let travel = (to - from).abs();
    assert!(travel > 20.0, "{name}: the strip scrolls, {values:?}");
    let toward = (to - from).signum();
    let largest = values
        .windows(2)
        .map(|pair| (pair[1] - pair[0]) * toward)
        .fold(0.0, f32::max);
    assert!(
        values
            .windows(2)
            .all(|pair| (pair[1] - pair[0]) * toward >= -0.01),
        "{name}: the scroll turns back, {values:?}"
    );
    assert!(
        largest < travel * 0.3,
        "{name}: one frame moves {largest} of {travel}, {values:?}"
    );
}

fn crowded(cx: &mut TestAppContext) -> (Browser, Vec<TabId>) {
    let (browser, tabs) = strip_of(cx, "simple", 40);
    browser.activate_tab(cx, &tabs[0]);
    browser.settle_strip(cx);
    for _ in 0..80 {
        tick(&browser, cx);
    }
    (browser, tabs)
}

#[gpui::test]
fn revealing_the_selected_tab_scrolls_the_strip_instead_of_jumping(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, tabs) = crowded(cx);
    assert!(scrolled(&browser) < 0.5);
    browser.activate_tab(cx, &tabs[39]);
    let mut values = vec![scrolled(&browser)];
    for _ in 0..40 {
        tick(&browser, cx);
        values.push(scrolled(&browser));
    }
    glides_without_a_cut("reveal", &values);
}

#[gpui::test]
fn the_strip_snaps_to_a_whole_tab_by_gliding_after_a_scroll(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, _) = crowded(cx);
    let strip = browser.drawn(cx, "tab-strip-clip");
    let over: Point<Pixels> = strip.center();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(over, None, Modifiers::none());
    visual.simulate_event(gpui::ScrollEvent {
        position: over,
        delta: gpui::ScrollDelta::Pixels(point(px(-190.0), px(0.0))),
        touch_phase: gpui::TouchPhase::Moved,
        source: gpui::ScrollSource::Pointer,
        ..Default::default()
    });
    browser.redraw(cx);
    let mut values = vec![scrolled(&browser)];
    for _ in 0..80 {
        tick(&browser, cx);
        values.push(scrolled(&browser));
    }
    let settled = values[0];
    let snapped = *values.last().expect("values");
    assert!(
        (snapped - settled).abs() > 20.0,
        "the strip snaps to a whole tab, {values:?}"
    );
    let moving: Vec<f32> = values
        .iter()
        .copied()
        .skip_while(|v| (v - settled).abs() < 0.01)
        .collect();
    let mut glide = vec![settled];
    glide.extend(moving);
    glides_without_a_cut("snap", &glide);
}

#[gpui::test]
fn hiding_the_strip_under_the_pointer_does_not_bring_it_straight_back(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, _) = strip_of(cx, "simple", 3);
    let edge = point(px(640.0), px(3.0));
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(edge, None, Modifiers::none());
    browser.redraw(cx);
    browser.act(
        cx,
        Action::ToggleSidebar {
            window: browser.window.clone(),
        },
    );
    for _ in 0..60 {
        tick(&browser, cx);
    }
    assert!(browser.bounds(cx, "strip-peek-edge").is_some());
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(point(px(641.0), px(3.0)), None, Modifiers::none());
    browser.redraw(cx);
    let out = crate::sidebar::tab_strip::with_peek(&browser.window, |p| p.out);
    assert!(
        !out,
        "a pointer still at the top edge does not re-peek the strip it hid"
    );
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(point(px(641.0), px(200.0)), None, Modifiers::none());
    visual.simulate_mouse_move(point(px(642.0), px(3.0)), None, Modifiers::none());
    browser.redraw(cx);
    let out = crate::sidebar::tab_strip::with_peek(&browser.window, |p| p.out);
    assert!(out, "coming back to the edge peeks the strip");
}

fn download() -> ardia_state::downloads::Download {
    ardia_state::downloads::Download {
        id: ardia_state::DownloadId::new("strip-1"),
        url: "https://files.example/a.zip".into(),
        filename: "a.zip".into(),
        path: "/tmp/a.zip".into(),
        state: ardia_state::downloads::DownloadState::Finished,
        failure_reason: None,
        paused: false,
        dangerous: None,
        received: 10.0,
        total: 10.0,
        speed: 0.0,
        mime_type: "application/zip".into(),
        profile: None,
        off_the_record: None,
        staging: None,
        start_time: None,
        file: None,
        extra: Default::default(),
    }
}

fn controls_left(browser: &Browser, cx: &mut TestAppContext) -> f32 {
    f32::from(browser.drawn(cx, "tab-strip-controls").origin.x)
}

#[gpui::test]
fn the_downloads_button_eases_the_strip_controls_aside(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, _) = strip_of(cx, "simple", 4);
    for (name, change) in [
        (
            "appear",
            Action::UpsertDownload {
                download: Box::new(download()),
            },
        ),
        ("clear", Action::ClearDownloads { window: None }),
    ] {
        let start = controls_left(&browser, cx);
        browser.act(cx, change);
        let mut values = vec![start];
        browser.redraw(cx);
        values.push(controls_left(&browser, cx));
        for _ in 0..40 {
            tick(&browser, cx);
            values.push(controls_left(&browser, cx));
        }
        glides_without_a_cut(name, &values);
    }
}

#[gpui::test]
fn a_dropped_strip_tab_travels_from_the_ghost_to_its_slot(cx: &mut TestAppContext) {
    assert_drop_glides(cx);
}

#[gpui::test]
fn a_dropped_strip_tab_glides_with_linux_caption_buttons(cx: &mut TestAppContext) {
    let _linux = super::support::DrawnPlatform::on(cx, ardia_state::platform::Platform::Linux);
    assert_drop_glides(cx);
}

fn assert_drop_glides(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, tabs) = strip_of(cx, "simple", 5);
    let dragged = tabs[1].clone();
    let chip = browser.drawn(cx, selector("strip-tab", &dragged));
    let press = chip.center();
    let grab = f32::from(press.x + px(10.0) - chip.origin.x);
    let fourth = browser.drawn(cx, selector("strip-tab", &tabs[3]));
    let release = point(fourth.left(), press.y);
    browser
        .visual(cx)
        .simulate_mouse_down(press, MouseButton::Left, Modifiers::none());
    let mut at = press;
    while at.x < release.x {
        at.x = (at.x + px(10.0)).min(release.x);
        browser
            .visual(cx)
            .simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
        tick(&browser, cx);
    }
    for _ in 0..40 {
        tick(&browser, cx);
    }
    browser
        .visual(cx)
        .simulate_mouse_up(release, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    browser.redraw(cx);
    let ghost = f32::from(release.x) - grab;
    let mut lefts = vec![f32::from(
        browser.drawn(cx, selector("strip-tab", &dragged)).origin.x,
    )];
    for _ in 0..40 {
        tick(&browser, cx);
        lefts.push(f32::from(
            browser.drawn(cx, selector("strip-tab", &dragged)).origin.x,
        ));
    }
    let order = order(&browser);
    assert_eq!(
        order.iter().position(|k| k == dragged.as_str()),
        Some(2),
        "the tab moved into the gap before the fourth tab"
    );
    assert!(browser.state().group_of(dragged.as_str()).is_none());
    assert!(browser.state().split_of(dragged.as_str()).is_none());
    assert!(
        (lefts[0] - ghost).abs() < 1.0,
        "the chip lands from the ghost at {ghost}, not its slot: {lefts:?}"
    );
    let mut travel = vec![ghost];
    travel.extend(lefts);
    glides_without_a_cut("drop", &travel);
}
