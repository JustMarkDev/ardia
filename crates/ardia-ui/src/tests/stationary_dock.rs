use std::time::Duration;

use ardia_state::model::{EffectiveLayout, SidebarSide};
use gpui::{Bounds, Pixels, TestAppContext};

use super::support::{Browser, SteppedClock};
use crate::msg::Msg;
use crate::sidebar::motion_clock;

type Patch = ardia_state::settings::SettingsPatch;

const FRAME: Duration = Duration::from_micros(8_333);
const SETTLE_FRAMES: usize = 48;

fn open(cx: &mut TestAppContext, bar: &str, side: SidebarSide) -> Browser {
    let browser = Browser::open(cx);
    browser.patch(
        cx,
        Patch::new().set("sidebarSide", side).set("addressBar", bar),
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
    browser
}

fn layout_of(browser: &Browser, cx: &mut TestAppContext) -> crate::window::layout::ChromeLayout {
    browser
        .view(cx, |view| view.chrome_layout())
        .expect("the window is laid out")
}

fn frame(browser: &Browser, cx: &mut TestAppContext) -> Option<Bounds<Pixels>> {
    motion_clock::advance(FRAME);
    browser.redraw(cx);
    browser.bounds(cx, "sidebar")
}

#[gpui::test]
fn the_docked_sidebar_holds_still_while_the_card_slides_over_it(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for (bar, side) in [
        ("toolbar", SidebarSide::Left),
        ("toolbar", SidebarSide::Right),
        ("sidebar", SidebarSide::Left),
        ("sidebar", SidebarSide::Right),
    ] {
        let case = format!("{bar} {side:?}");
        let browser = open(cx, bar, side);
        let rest = browser.drawn(cx, "sidebar");
        let trailing = side == SidebarSide::Right;
        for collapsing in [true, false] {
            browser.toggle_sidebar(cx);
            let mut edges = Vec::new();
            for _ in 0..SETTLE_FRAMES {
                let sidebar = frame(&browser, cx);
                let layout = layout_of(&browser, cx);
                let Some(sidebar) = sidebar else {
                    assert!(layout.sidebar.is_none(), "{case}");
                    continue;
                };
                assert_eq!(sidebar, rest, "{case}: the sidebar moved under the card");
                let clip = layout.sidebar_clip.expect("a docked sidebar has a clip");
                let card = layout.card;
                if trailing {
                    assert!(clip.x >= card.right() - 0.5, "{case}: {clip:?} {card:?}");
                    edges.push(card.right());
                } else {
                    assert!(clip.right() <= card.x + 0.5, "{case}: {clip:?} {card:?}");
                    edges.push(card.x);
                }
            }
            let closing_left = collapsing != trailing;
            assert!(
                edges.windows(2).all(|pair| if closing_left {
                    pair[1] <= pair[0]
                } else {
                    pair[1] >= pair[0]
                }),
                "{case}: the card edge turned back mid-slide: {edges:?}"
            );
            let shown = browser.bounds(cx, "sidebar").is_some();
            assert_eq!(shown, !collapsing, "{case}");
            assert!(!browser.view(cx, |view| view.dock.running(motion_clock::now())));
        }
        browser.update(cx, |_, window, _| window.remove_window());
    }
}

#[gpui::test]
fn a_dock_toggled_back_mid_slide_turns_without_a_jump(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = open(cx, "toolbar", SidebarSide::Left);
    let card_x = |cx: &mut TestAppContext| layout_of(&browser, cx).card.x;
    browser.toggle_sidebar(cx);
    let mut xs = vec![card_x(cx)];
    for _ in 0..7 {
        frame(&browser, cx);
        xs.push(card_x(cx));
    }
    browser.toggle_sidebar(cx);
    for _ in 0..SETTLE_FRAMES {
        frame(&browser, cx);
        xs.push(card_x(cx));
    }
    let steps: Vec<f32> = xs.windows(2).map(|pair| pair[1] - pair[0]).collect();
    let largest = steps
        .iter()
        .fold(0.0_f32, |most, step| most.max(step.abs()));
    assert!(largest < 40.0, "the card jumped: {xs:?}");
    let turn = steps
        .windows(2)
        .position(|pair| pair[0] < 0.0 && pair[1] > 0.0)
        .expect("the card turned back");
    assert!(
        steps[turn].abs() < 25.0 && steps[turn + 1].abs() < 25.0,
        "the card stopped dead: {xs:?}"
    );
    assert_eq!(xs.last(), xs.first(), "{xs:?}");
    browser.update(cx, |_, window, _| window.remove_window());
}

fn peek_out(browser: &Browser, cx: &mut TestAppContext) {
    browser.toggle_sidebar(cx);
    browser.update(cx, |view, _, _| view.snap_dock(0.0));
    browser.redraw(cx);
    browser.update(cx, |view, window, cx| {
        view.handle(Msg::EdgeHover(true), window, cx);
        view.handle(Msg::EdgeHover(false), window, cx);
        view.handle(Msg::EdgeHover(true), window, cx);
        view.peek.snap(1.0);
    });
    browser.redraw(cx);
    browser.settle_rows(cx);
    assert!(
        browser.bounds(cx, "peek-sidebar").is_some(),
        "the peek is out"
    );
}

#[gpui::test]
fn a_peeking_sidebar_docks_by_morphing_in_place(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for (bar, side) in [
        ("toolbar", SidebarSide::Left),
        ("sidebar", SidebarSide::Left),
        ("toolbar", SidebarSide::Right),
    ] {
        let case = format!("{bar} {side:?}");
        let browser = open(cx, bar, side);
        peek_out(&browser, cx);
        let peeking = layout_of(&browser, cx);
        let floating = peeking.peek.expect("the peek is laid out");
        let inset = peeking.frame.inset;
        browser.toggle_sidebar(cx);
        browser.redraw(cx);
        let first = layout_of(&browser, cx);
        assert_eq!(
            first.peek,
            Some(floating),
            "{case}: the peek jumped on the toggle"
        );
        assert!(first.sidebar.is_none(), "{case}");
        assert!((first.card.x - peeking.card.x).abs() < 0.01, "{case}");
        let mut morphs = vec![first.float_morph];
        let mut rects = vec![floating];
        let mut docked_at = None;
        for index in 0..SETTLE_FRAMES {
            let _ = frame(&browser, cx);
            let layout = layout_of(&browser, cx);
            match (layout.peek, layout.sidebar) {
                (Some(rect), None) => {
                    assert!(browser.bounds(cx, "peek-sidebar").is_some(), "{case}");
                    assert!(layout.float_morph > 0.0, "{case}");
                    assert_eq!(rect.w, floating.w, "{case}: the peek changed width");
                    rects.push(rect);
                    morphs.push(layout.float_morph);
                }
                (None, Some(docked)) => {
                    docked_at.get_or_insert((index, docked));
                }
                other => panic!("{case}: {other:?}"),
            }
        }
        assert!(
            morphs.windows(2).all(|pair| pair[1] <= pair[0]),
            "{case}: {morphs:?}"
        );
        assert!(rects.len() > 10, "{case}: the morph snapped: {rects:?}");
        let ys: Vec<f32> = rects.iter().map(|rect| rect.y).collect();
        assert!(
            ys.windows(2).all(|pair| pair[1] <= pair[0]),
            "{case}: {ys:?}"
        );
        let last = *rects.last().expect("frames");
        let (_, docked) = docked_at.expect("the sidebar docked");
        assert!(
            (last.x - docked.x).abs() < 0.5,
            "{case}: {last:?} {docked:?}"
        );
        assert!(
            last.y.abs() < 0.5 && (last.h - docked.h).abs() < 1.0,
            "{case}"
        );
        assert!(first.card.x <= inset + 0.01 || side == SidebarSide::Right);
        let settled = layout_of(&browser, cx);
        assert_eq!(settled.float_morph, 0.0);
        assert!(
            settled.peek.is_none() && settled.sidebar.is_some(),
            "{case}"
        );
        browser.update(cx, |_, window, _| window.remove_window());
    }
}

#[gpui::test]
fn a_dock_from_a_peek_toggled_back_floats_away_without_a_jump(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = open(cx, "toolbar", SidebarSide::Left);
    peek_out(&browser, cx);
    browser.toggle_sidebar(cx);
    let mut rects = Vec::new();
    let mut cards = Vec::new();
    for _ in 0..7 {
        frame(&browser, cx);
        let layout = layout_of(&browser, cx);
        rects.push(layout.peek.expect("still morphing"));
        cards.push(layout.card.x);
    }
    browser.toggle_sidebar(cx);
    assert!(!browser.state().sidebar_shown(browser.window.as_str()));
    let mut gone = false;
    for _ in 0..SETTLE_FRAMES {
        frame(&browser, cx);
        let layout = layout_of(&browser, cx);
        assert!(
            layout.sidebar.is_none(),
            "the dock reappeared behind the card"
        );
        cards.push(layout.card.x);
        match layout.peek {
            Some(rect) if !gone => rects.push(rect),
            Some(rect) => panic!("the floating sidebar came back: {rect:?}"),
            None => gone = true,
        }
    }
    assert!(gone, "the floating sidebar never left");
    let xs: Vec<f32> = rects.iter().map(|rect| rect.x).collect();
    let steps: Vec<f32> = xs
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .collect();
    assert!(
        steps.iter().all(|step| *step < 60.0),
        "the sidebar jumped: {xs:?}"
    );
    let card_steps: Vec<f32> = cards
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .collect();
    assert!(
        card_steps.iter().all(|step| *step < 40.0),
        "the card jumped: {cards:?}"
    );
    let settled = layout_of(&browser, cx);
    assert_eq!(settled.card.x, settled.frame.inset);
    assert_eq!(settled.float_morph, 0.0);
    browser.update(cx, |_, window, _| window.remove_window());
}

#[gpui::test]
fn reduced_motion_docks_a_peek_at_once(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = open(cx, "toolbar", SidebarSide::Left);
    cx.update(|cx| cx.set_reduce_motion(true));
    peek_out(&browser, cx);
    browser.toggle_sidebar(cx);
    browser.redraw(cx);
    let layout = layout_of(&browser, cx);
    assert!(layout.sidebar.is_some() && layout.peek.is_none());
    assert_eq!(layout.sidebar_clip, layout.sidebar);
    assert_eq!(layout.layout, EffectiveLayout::Sidebar);
    browser.update(cx, |_, window, _| window.remove_window());
}

#[gpui::test]
fn dock_interior_frames_reuse_the_stationary_pane(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for side in [SidebarSide::Left, SidebarSide::Right] {
        use crate::UiHost as _;
        let browser = open(cx, "toolbar", side);
        for i in 1..200 {
            browser
                .host
                .store()
                .dispatch(ardia_state::Action::NewTab {
                    window: browser.window.clone(),
                    tab: ardia_state::NewTab {
                        url: Some(format!("https://dock-{i}.test/")),
                        background: true,
                        ..Default::default()
                    },
                })
                .unwrap();
        }
        cx.run_until_parked();
        browser.redraw(cx);
        browser.settle_rows(cx);
        let counts = |cx: &mut TestAppContext| {
            browser.update(cx, |view, _, cx| view.pane_render_counts(cx)[0])
        };
        for collapsing in [true, false] {
            browser.toggle_sidebar(cx);
            let mut widths = Vec::new();
            let mut draws = Vec::new();
            for _ in 0..10 {
                motion_clock::advance(FRAME);
                super::support::advance_frames(&browser, cx, 1);
                widths.push(layout_of(&browser, cx).sidebar_clip.unwrap().w);
                draws.push(counts(cx));
            }
            assert!(
                widths.windows(2).all(|pair| if collapsing {
                    pair[0] > pair[1]
                } else {
                    pair[0] < pair[1]
                }),
                "{widths:?}"
            );
            assert_eq!(draws[3], draws[9], "{draws:?}");
            motion_clock::advance(Duration::from_secs(1));
            super::support::advance_frames(&browser, cx, 1);
            assert_eq!(layout_of(&browser, cx).sidebar.is_some(), !collapsing);
        }
        browser.update(cx, |_, window, _| window.remove_window());
    }
}
