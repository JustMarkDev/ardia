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

fn root_renders(browser: &Browser, cx: &mut TestAppContext) -> u64 {
    browser.view(cx, |view| view.root_renders())
}

struct Cost {
    rows: u64,
    root_renders: u64,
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
    let roots = root_renders(browser, cx);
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
        root_renders: root_renders(browser, cx) - roots,
        sidebar_renders: after[0].0 - drawn[0].0,
        views_built: stats.views_built,
        nodes_created: stats.nodes_created,
        build: stats.build_time,
        prepaint: stats.prepaint_time,
        paint: stats.paint_time,
    };
    println!(
        "PERF\tambient_frames\tmarquee\tframes={FRAMES}\trows_built={}\troot_renders={}\tsidebar_renders={}\tnodes_created={}\tbuild_us={}\tprepaint_us={}\tpaint_us={}\tviews_built={}\tviews_reused={}\tlayers_composited={}\tlayers_repainted={}\tlayers_demoted={}",
        cost.rows,
        cost.root_renders,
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
        cost.root_renders, 0,
        "a marquee frame splices the browser window around it instead of rendering it"
    );
    assert_eq!(
        cost.sidebar_renders, 0,
        "a marquee frame leaves the sidebar pane cached"
    );
    assert!(
        cost.views_built <= FRAMES as u64,
        "a marquee frame builds only the marquee: {} views in {FRAMES} frames",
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
    let roots = root_renders(&browser, cx);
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
    assert_eq!(
        root_renders(&browser, cx) - roots,
        0,
        "a load fill frame splices the browser window around it instead of rendering it"
    );
}

#[gpui::test]
fn a_steady_window_render_leaves_full_screen_restore_alone(cx: &mut TestAppContext) {
    use crate::window::full_screen_restore::FullScreenRestore;
    let browser = Browser::open(cx);
    browser.redraw(cx);
    let written = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = std::rc::Rc::clone(&written);
    let _watch =
        cx.update(|cx| cx.observe_global::<FullScreenRestore>(move |_| seen.set(seen.get() + 1)));
    let roots = root_renders(&browser, cx);
    for _ in 0..3 {
        browser.redraw(cx);
    }
    assert!(
        root_renders(&browser, cx) - roots >= 3,
        "each redraw renders the browser window"
    );
    assert_eq!(
        written.get(),
        0,
        "a render that changes no full screen turn leaves FullScreenRestore unwritten, so the window root stays spliceable"
    );
}

#[gpui::test]
fn a_pane_redrawn_on_its_own_still_renders_the_browser_window(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    for _ in 0..SETTLE_FRAMES {
        step(&browser, cx, FRAME);
    }
    let shown = browser.update(cx, |view, _, cx| {
        view.pane_ids()
            .into_iter()
            .zip(view.pane_render_counts(cx))
            .filter(|(_, (renders, _))| *renders > 0)
            .map(|(pane, _)| pane)
            .collect::<Vec<_>>()
    });
    assert!(shown.len() >= 2, "the sidebar and card panes are shown");
    for pane in shown {
        let roots = root_renders(&browser, cx);
        cx.update(|cx| cx.notify(pane));
        step(&browser, cx, FRAME);
        assert!(
            root_renders(&browser, cx) > roots,
            "the window reads state its panes change without notifying it, so only an isolated view is spliced around"
        );
    }
}
