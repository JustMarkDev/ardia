use std::time::Duration;

use gpui::{AppContext as _, TestAppContext};

use super::support::{Browser, FRAME, SteppedClock};
use crate::media::mini_player::now_ms;
use crate::media::session::NowPlaying;

const TABS: usize = 120;
const FRAMES: usize = 12;
const SETTLE_FRAMES: usize = 30;

fn long_title() -> String {
    "A very long scrolling media title that never fits ".repeat(4)
}

fn playing(title: &str) -> NowPlaying {
    NowPlaying::sanitized(&serde_json::json!({
        "title": title,
        "artist": "Band",
        "playbackState": "playing",
        "position": 30.0,
        "duration": 240.0,
        "playbackRate": 1.0,
        "timestamp": now_ms(),
        "actions": ["play", "pause"],
        "controllable": true,
    }))
    .expect("a report")
}

fn crowded_with_a_marquee(cx: &mut TestAppContext) -> Browser {
    let browser = Browser::open(cx);
    for i in 0..TABS {
        browser.dispatch_new_tab(&format!("https://ambient{i}.test/"));
    }
    let first = browser.active();
    let tab = browser.new_tab(cx, "https://media.example.com/play");
    browser
        .host
        .set_now_playing(&tab, Some(playing(&long_title())), now_ms());
    browser.activate_tab(cx, &first);
    browser.drawn(cx, "sidebar-player");
    browser
}

fn marquee_asked() -> bool {
    gpui::take_frame_request_sites()
        .iter()
        .any(|site| site.file().ends_with("marquee.rs"))
}

fn step(browser: &Browser, cx: &mut TestAppContext, by: Duration) {
    crate::sidebar::motion_clock::advance(by);
    cx.executor().advance_clock(by);
    cx.update_window(browser.handle.into(), |_, window, cx| {
        window.simulate_next_frame(cx);
    })
    .expect("the window is open");
    cx.run_until_parked();
}

struct Cost {
    rows: u64,
    sidebar_renders: u64,
    views_built: u64,
    nodes_created: u64,
    build: Duration,
    prepaint: Duration,
    paint: Duration,
}

fn marquee_frames(browser: &Browser, cx: &mut TestAppContext) -> Cost {
    let panes =
        |cx: &mut TestAppContext| browser.update(cx, |view, _, cx| view.pane_render_counts(cx));
    step(browser, cx, Duration::from_millis(1_600));
    for _ in 0..SETTLE_FRAMES {
        step(browser, cx, FRAME);
    }
    gpui::take_frame_request_sites();
    let _ = cx.update_window(browser.handle.into(), |_, window, _| {
        window.reset_layout_stats();
    });
    let rows = crate::sidebar::tab_row::rows_built();
    let drawn = panes(cx);
    let mut asked = 0;
    for _ in 0..FRAMES {
        step(browser, cx, FRAME);
        asked += usize::from(marquee_asked());
    }
    assert!(
        asked >= FRAMES - 1,
        "the title keeps scrolling: {asked} of {FRAMES} frames asked"
    );
    let stats = cx
        .update_window(browser.handle.into(), |_, window, _| window.layout_stats())
        .expect("the window is open");
    let after = panes(cx);
    let cost = Cost {
        rows: crate::sidebar::tab_row::rows_built() - rows,
        sidebar_renders: after[0].0 - drawn[0].0,
        views_built: stats.views_built,
        nodes_created: stats.nodes_created,
        build: stats.build_time,
        prepaint: stats.prepaint_time,
        paint: stats.paint_time,
    };
    println!(
        "PERF\tambient_frames\tmarquee\tframes={FRAMES}\trows_built={}\tsidebar_renders={}\tnodes_created={}\tbuild_us={}\tprepaint_us={}\tpaint_us={}\tviews_built={}\tviews_reused={}\tlayers_composited={}\tlayers_repainted={}\tlayers_demoted={}",
        cost.rows,
        cost.sidebar_renders,
        cost.nodes_created,
        cost.build.as_micros(),
        cost.prepaint.as_micros(),
        cost.paint.as_micros(),
        stats.views_built,
        stats.views_reused,
        stats.layer_frames_composited,
        stats.layer_frames_repainted,
        stats.layers_demoted
    );
    cost
}

#[gpui::test]
fn a_scrolling_marquee_redraws_only_itself_beside_a_hundred_tabs(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = crowded_with_a_marquee(cx);
    let cost = marquee_frames(&browser, cx);
    assert_eq!(cost.rows, 0, "a marquee frame rebuilds no tab rows");
    assert_eq!(
        cost.sidebar_renders, 0,
        "a marquee frame leaves the sidebar pane cached"
    );
    assert!(
        cost.views_built <= 2 * FRAMES as u64,
        "a marquee frame builds the marquee and at most the window around it: {} views in {FRAMES} frames",
        cost.views_built
    );
    assert_eq!(
        cost.nodes_created, 0,
        "a marquee frame lays nothing out anew"
    );
}

#[gpui::test]
fn a_marquee_holds_still_through_a_gesture_and_resumes_after_it(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = crowded_with_a_marquee(cx);
    step(&browser, cx, Duration::from_millis(1_600));
    step(&browser, cx, FRAME);
    assert!(marquee_asked(), "the title is scrolling");
    let mut asked_while_held = 0;
    for _ in 0..FRAMES {
        cx.update_window(browser.handle.into(), |_, window, _| {
            window.hold_interactive_motion();
        })
        .expect("the window is open");
        step(&browser, cx, FRAME);
        asked_while_held += usize::from(marquee_asked());
    }
    assert!(
        asked_while_held <= 1,
        "a gesture stops the marquee from asking for frames: {asked_while_held}"
    );
    let mut resumed = false;
    for _ in 0..30 {
        step(&browser, cx, FRAME);
        resumed |= marquee_asked();
    }
    assert!(resumed, "the marquee scrolls again once the gesture ends");
}

#[gpui::test]
fn a_loading_page_fills_its_address_field_without_redrawing_any_pane(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    for i in 0..TABS {
        browser.dispatch_new_tab(&format!("https://ambient{i}.test/"));
    }
    let tab = browser.new_tab(cx, "https://loading.test/page");
    for _ in 0..SETTLE_FRAMES {
        step(&browser, cx, FRAME);
    }
    browser.update_page(
        cx,
        &tab,
        ardia_state::actions::PageUpdate {
            loading: Some(true),
            progress: Some(0.3),
            ..ardia_state::actions::PageUpdate::default()
        },
    );
    for _ in 0..SETTLE_FRAMES {
        step(&browser, cx, FRAME);
    }
    gpui::take_frame_request_sites();
    let panes =
        |cx: &mut TestAppContext| browser.update(cx, |view, _, cx| view.pane_render_counts(cx));
    let drawn = panes(cx);
    let mut filled = 0;
    for _ in 0..FRAMES {
        step(&browser, cx, FRAME);
        filled += usize::from(
            gpui::take_frame_request_sites()
                .iter()
                .any(|site| site.file().ends_with("load_fill.rs")),
        );
    }
    assert!(
        filled >= FRAMES - 1,
        "the fill keeps moving: {filled} of {FRAMES}"
    );
    assert_eq!(
        panes(cx),
        drawn,
        "a load fill frame leaves the sidebar, card and strip panes cached"
    );
}
