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

pub(crate) fn step(browser: &Browser, cx: &mut TestAppContext, by: Duration) {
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

type Draw = Box<dyn Fn(&mut gpui::Window, &mut gpui::App) -> gpui::AnyElement>;

struct Host {
    draw: Draw,
    renders: std::rc::Rc<std::cell::Cell<u64>>,
}

impl gpui::Render for Host {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{ParentElement as _, Styled as _};
        self.renders.set(self.renders.get() + 1);
        gpui::div()
            .relative()
            .size(gpui::px(480.))
            .flex()
            .child((self.draw)(window, cx))
    }
}

pub(crate) struct Hosted(gpui::WindowHandle<Host>, std::rc::Rc<std::cell::Cell<u64>>);

impl Hosted {
    pub(crate) fn open(
        cx: &mut TestAppContext,
        draw: impl Fn(&mut gpui::Window, &mut gpui::App) -> gpui::AnyElement + 'static,
    ) -> Hosted {
        let renders = std::rc::Rc::default();
        let counted = std::rc::Rc::clone(&renders);
        let handle = cx.add_window(|_, _| Host {
            draw: Box::new(draw),
            renders: counted,
        });
        cx.run_until_parked();
        Hosted(handle, renders)
    }

    pub(crate) fn renders(&self) -> u64 {
        self.1.get()
    }

    pub(crate) fn step(&self, cx: &mut TestAppContext, gesturing: bool) {
        if gesturing {
            cx.update_window(self.0.into(), |_, window, _| {
                window.hold_interactive_motion();
            })
            .expect("the window is open");
        }
        crate::sidebar::motion_clock::advance(FRAME);
        cx.executor().advance_clock(FRAME);
        cx.update_window(self.0.into(), |_, window, cx| {
            window.simulate_next_frame(cx);
        })
        .expect("the window is open");
        cx.run_until_parked();
    }

    pub(crate) fn views_built(&self, cx: &mut TestAppContext) -> u64 {
        cx.update_window(self.0.into(), |_, window, _| {
            let built = window.layout_stats().views_built;
            window.reset_layout_stats();
            built
        })
        .expect("the window is open")
    }
}

pub(crate) fn asked_from(path: &str) -> bool {
    gpui::take_frame_request_sites()
        .iter()
        .any(|site| site.file().contains(path))
}

pub(crate) fn an_isolated_loop_moves_alone_and_holds_through_gestures(
    cx: &mut TestAppContext,
    file: &str,
    draw: impl Fn(&mut gpui::Window, &mut gpui::App) -> gpui::AnyElement + 'static,
) {
    let _clock = SteppedClock::start();
    let hosted = Hosted::open(cx, draw);
    for _ in 0..SETTLE_FRAMES {
        hosted.step(cx, false);
    }
    gpui::take_frame_request_sites();
    let drawn = hosted.renders();
    let mut asked = 0;
    for _ in 0..FRAMES {
        hosted.step(cx, false);
        asked += usize::from(asked_from(file));
    }
    assert!(
        asked >= FRAMES - 1,
        "{file} keeps moving: {asked} of {FRAMES} frames asked"
    );
    assert_eq!(
        hosted.renders(),
        drawn,
        "{file} redraws only its own view, never the view around it"
    );
    let mut asked_while_held = 0;
    for _ in 0..FRAMES {
        hosted.step(cx, true);
        asked_while_held += usize::from(asked_from(file));
    }
    assert!(
        asked_while_held <= 1,
        "a gesture stops {file} from asking for frames: {asked_while_held}"
    );
    let mut resumed = false;
    for _ in 0..30 {
        hosted.step(cx, false);
        resumed |= asked_from(file);
    }
    assert!(resumed, "{file} moves again once the gesture ends");
    assert_eq!(
        hosted.renders(),
        drawn,
        "neither the gesture nor the resume redraws the view around {file}"
    );
}

pub(crate) fn look() -> crate::look::Look {
    let theme = ardia_theme::Theme::preset(
        ardia_theme::ThemeFamily::Preset(ardia_theme::ProfileColor::Blue),
        false,
    );
    crate::look::Look::gallery(theme, None)
}

fn palette() -> crate::look::Palette {
    look().p
}

#[gpui::test]
fn the_live_folder_spinner_turns_without_redrawing_the_sidebar(cx: &mut TestAppContext) {
    an_isolated_loop_moves_alone_and_holds_through_gestures(cx, "glyphs.rs", |_, _| {
        crate::sidebar::live_folders::glyphs::refresh_arrow_spinner(palette().text_secondary)
    });
}

#[gpui::test]
fn the_ci_pending_pulse_breathes_without_redrawing_its_card(cx: &mut TestAppContext) {
    an_isolated_loop_moves_alone_and_holds_through_gestures(cx, "live/card.rs", |_, _| {
        use gpui::IntoElement as _;
        crate::live::card::ci_pulse(crate::live::card::PendingPart {
            count: 2,
            color: palette().text_secondary,
            first: true,
            last: true,
        })
        .into_any_element()
    });
}

#[gpui::test]
fn the_calendar_refresh_pulse_breathes_without_redrawing_its_card(cx: &mut TestAppContext) {
    an_isolated_loop_moves_alone_and_holds_through_gestures(cx, "live/views.rs", |_, _| {
        use gpui::IntoElement as _;
        crate::live::views::calendar_refresh(crate::live::views::CalendarRefresh {
            p: palette(),
            emit: crate::msg::Emit::inert(),
            loading: true,
        })
        .into_any_element()
    });
}

#[gpui::test]
fn a_settled_calendar_refresh_asks_for_no_frames(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let emit = crate::msg::Emit::inert();
    let hosted = Hosted::open(cx, move |_, _| {
        use gpui::IntoElement as _;
        crate::live::views::calendar_refresh(crate::live::views::CalendarRefresh {
            p: palette(),
            emit: emit.clone(),
            loading: false,
        })
        .into_any_element()
    });
    gpui::take_frame_request_sites();
    for _ in 0..FRAMES {
        hosted.step(cx, false);
        assert!(!asked_from("live/views.rs"), "an idle refresh button rests");
    }
}

#[gpui::test]
fn the_genius_strip_preview_plays_without_redrawing_settings(cx: &mut TestAppContext) {
    an_isolated_loop_moves_alone_and_holds_through_gestures(
        cx,
        "strip_mode_previews.rs",
        |_, _| crate::settings::strip_mode_previews::preview(&palette(), "genius"),
    );
}

#[gpui::test]
fn the_simple_strip_preview_wakes_only_to_switch_tabs(cx: &mut TestAppContext) {
    use crate::settings::strip_mode_previews::SWITCH;
    let _clock = SteppedClock::start();
    let hosted = Hosted::open(cx, |_, _| {
        crate::settings::strip_mode_previews::preview(&palette(), "simple")
    });
    let drawn = hosted.renders();
    gpui::take_frame_request_sites();
    hosted.views_built(cx);
    let per_switch = (SWITCH.as_micros() / FRAME.as_micros()) as usize;
    let mut built = 0;
    for _ in 0..per_switch * 3 {
        hosted.step(cx, false);
        assert!(
            !asked_from("strip_mode_previews.rs"),
            "the simple preview never asks for a frame of its own"
        );
        built += hosted.views_built(cx);
    }
    assert!(
        (2..=4).contains(&built),
        "the preview draws once per tab switch: {built} views over 3 switches"
    );
    assert_eq!(
        hosted.renders(),
        drawn,
        "switching the preview's tab leaves Settings undrawn"
    );
}

#[gpui::test]
fn the_tour_ring_pulses_alone_and_holds_through_gestures(cx: &mut TestAppContext) {
    let origin = std::cell::OnceCell::new();
    an_isolated_loop_moves_alone_and_holds_through_gestures(
        cx,
        "onboarding/tour/ring.rs",
        move |_, _| {
            use gpui::IntoElement as _;
            let hole = crate::onboarding::tour::Rect {
                x: 40.,
                y: 40.,
                w: 120.,
                h: 32.,
            };
            crate::onboarding::tour::pulse_ring(
                hole,
                8.,
                palette().text_secondary,
                *origin.get_or_init(crate::sidebar::motion_clock::now),
            )
            .into_any_element()
        },
    );
}
