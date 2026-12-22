use std::time::Duration;

use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, NewTab, TabId};
use gpui::{AppContext as _, Bounds, Pixels, TestAppContext};

use super::support::{Browser, FRAME, SteppedClock, apply_settings_and_redraw as settings};
use crate::UiHost as _;
use crate::mock::HostCall;
use crate::onboarding::tour::{self, Rect, Shown};
use crate::sidebar::motion_clock;

fn open(cx: &mut TestAppContext) -> (SteppedClock, Browser) {
    (SteppedClock::start(), Browser::open(cx))
}

fn wait(browser: &Browser, cx: &mut TestAppContext, by: Duration) {
    motion_clock::advance(by);
    browser.redraw(cx);
    browser.redraw(cx);
}

fn settle(browser: &Browser, cx: &mut TestAppContext) {
    let glide = Duration::from_secs_f64(tour::SMOOTH.settling_time(0.001)).max(tour::TOUR_IN);
    let mut card = browser.bounds(cx, "tour-card");
    let rested = (0..6).any(|_| {
        wait(browser, cx, glide + FRAME);
        let now = browser.bounds(cx, "tour-card");
        std::mem::replace(&mut card, now) == now
    });
    assert!(
        rested,
        "the coach card comes to rest once its anchor stops and the motion clock passes its glide"
    );
}

fn new_tab_page(browser: &Browser, cx: &mut TestAppContext) -> TabId {
    let tab = browser
        .host
        .store()
        .dispatch(Action::NewTab {
            window: browser.window.clone(),
            tab: NewTab::default(),
        })
        .expect("a new tab")
        .tab
        .expect("a tab id");
    cx.run_until_parked();
    browser.redraw(cx);
    tab
}

fn run(browser: &Browser, cx: &mut TestAppContext, id: &str) {
    browser.update(cx, |view, window, cx| view.run_command(id, window, cx));
    cx.run_until_parked();
    browser.redraw(cx);
    browser.redraw(cx);
}

fn shown(cx: &mut TestAppContext) -> Option<Shown> {
    cx.update(|cx| tour::shown(cx))
}

fn take_tour(browser: &Browser, cx: &mut TestAppContext) -> Vec<&'static str> {
    run(browser, cx, "toolTour");
    settle(browser, cx);
    let shown = shown(cx).expect("the tour shows");
    assert_eq!(shown.window, browser.window);
    shown.stops
}

fn fade_out(browser: &Browser, cx: &mut TestAppContext) {
    wait(browser, cx, tour::TOUR_OUT + FRAME);
}

fn end(browser: &Browser, cx: &mut TestAppContext) {
    cx.update(tour::skip);
    fade_out(browser, cx);
}

fn same(rect: Rect, bounds: Bounds<Pixels>) -> bool {
    (rect.x - f32::from(bounds.origin.x)).abs() < 0.5
        && (rect.y - f32::from(bounds.origin.y)).abs() < 0.5
        && (rect.w - f32::from(bounds.size.width)).abs() < 0.5
        && (rect.h - f32::from(bounds.size.height)).abs() < 0.5
}

#[gpui::test]
fn the_tool_tour_command_starts_the_tour_in_its_window(cx: &mut TestAppContext) {
    let (_clock, browser) = open(cx);
    browser.host.take_calls();
    run(&browser, cx, "toolTour");
    let forwarded =
        browser.host.take_calls().into_iter().any(
            |call| matches!(call, HostCall::AppCommand { command, .. } if command == "toolTour"),
        );
    assert!(!forwarded, "the window runs the tour itself");
    let shown = shown(cx).expect("the tour shows");
    assert_eq!(shown.window, browser.window);
    assert_eq!(shown.index, 0);
    end(&browser, cx);
}

#[gpui::test]
fn on_the_new_tab_page_with_the_docked_sidebar_every_stop_shows(cx: &mut TestAppContext) {
    let (_clock, browser) = open(cx);
    new_tab_page(&browser, cx);
    assert_eq!(
        take_tour(&browser, cx),
        ["commandBar", "tabs", "sidebar", "split", "done"]
    );
    end(&browser, cx);
}

#[gpui::test]
fn on_a_site_the_command_bar_and_split_stops_are_left_out_like_the_old_tour(
    cx: &mut TestAppContext,
) {
    let (_clock, browser) = open(cx);
    browser.new_tab(cx, "https://news.example/story");
    browser.redraw(cx);
    assert_eq!(take_tour(&browser, cx), ["tabs", "sidebar", "done"]);
    end(&browser, cx);
}

#[gpui::test]
fn horizontal_tabs_leave_out_the_sidebar_stops(cx: &mut TestAppContext) {
    let (_clock, browser) = open(cx);
    new_tab_page(&browser, cx);
    settings(&browser, cx, SettingsPatch::new().set("tabLayout", "top"));
    assert_eq!(take_tour(&browser, cx), ["commandBar", "split", "done"]);
    end(&browser, cx);
}

#[gpui::test]
fn a_floating_sidebar_leaves_out_the_tabs_stop_even_while_it_peeks(cx: &mut TestAppContext) {
    let (_clock, browser) = open(cx);
    new_tab_page(&browser, cx);
    settings(&browser, cx, SettingsPatch::new().set("autoHideTabs", true));
    browser.open_peek_fully(cx);
    assert_eq!(
        take_tour(&browser, cx),
        ["commandBar", "sidebar", "split", "done"]
    );
    end(&browser, cx);
}

#[gpui::test]
fn the_address_bar_in_the_sidebar_leaves_out_the_sidebar_button_stop(cx: &mut TestAppContext) {
    let (_clock, browser) = open(cx);
    new_tab_page(&browser, cx);
    settings(
        &browser,
        cx,
        SettingsPatch::new().set("addressBar", "sidebar"),
    );
    assert_eq!(
        take_tour(&browser, cx),
        ["commandBar", "tabs", "split", "done"]
    );
    end(&browser, cx);
}

#[gpui::test]
fn each_stop_spotlights_the_element_it_names(cx: &mut TestAppContext) {
    let (_clock, browser) = open(cx);
    let tab = new_tab_page(&browser, cx);
    let stops = take_tour(&browser, cx);
    let row = format!("tab-row:{}", tab.as_str());
    let row: &'static str = Box::leak(row.into_boxed_str());
    for (index, id) in stops.iter().enumerate() {
        let now = shown(cx).expect("the tour shows");
        assert_eq!(now.index, index);
        let selector = match *id {
            "commandBar" => Some("ntp-bar"),
            "tabs" => Some(row),
            "sidebar" => Some("toolbar-sidebar"),
            "split" => Some("new-tab-page"),
            _ => None,
        };
        match selector {
            Some(selector) => {
                let bounds = browser
                    .bounds(cx, selector)
                    .unwrap_or_else(|| panic!("{selector} is on screen"));
                let target = now.target.unwrap_or_else(|| panic!("{id} has a target"));
                assert!(same(target, bounds), "{id}: {target:?} vs {bounds:?}");
            }
            None => assert_eq!(now.target, None, "{id}"),
        }
        browser.click(cx, "tour-next");
        settle(&browser, cx);
    }
    fade_out(&browser, cx);
    assert_eq!(shown(cx), None, "Done ends the tour");
}

#[gpui::test]
fn the_coach_card_moves_only_when_the_motion_clock_does(cx: &mut TestAppContext) {
    let (_clock, browser) = open(cx);
    new_tab_page(&browser, cx);
    take_tour(&browser, cx);
    cx.update(|cx| tour::step(1, cx));
    browser.redraw(cx);
    let aimed = browser.drawn(cx, "tour-next");
    for _ in 0..8 {
        browser.redraw(cx);
    }
    assert_eq!(
        browser.bounds(cx, "tour-next"),
        Some(aimed),
        "Next stays under a click aimed at it while the motion clock holds still"
    );
    wait(&browser, cx, Duration::from_millis(100));
    assert_ne!(
        browser.bounds(cx, "tour-next"),
        Some(aimed),
        "the card glides toward the next stop only as the motion clock advances"
    );
    settle(&browser, cx);
    browser.click(cx, "tour-next");
    assert_eq!(shown(cx).map(|s| s.index), Some(2));
    end(&browser, cx);
}

#[gpui::test]
fn skip_and_back_work_like_the_old_coach_mark(cx: &mut TestAppContext) {
    let (_clock, browser) = open(cx);
    new_tab_page(&browser, cx);
    take_tour(&browser, cx);
    assert!(browser.bounds(cx, "tour-skip").is_some());
    browser.click(cx, "tour-next");
    settle(&browser, cx);
    assert_eq!(shown(cx).map(|s| s.index), Some(1));
    run(&browser, cx, "toolTour");
    settle(&browser, cx);
    assert_eq!(
        shown(cx).map(|s| s.index),
        Some(0),
        "starting again begins at the first stop"
    );
    browser.click(cx, "tour-skip");
    fade_out(&browser, cx);
    assert_eq!(shown(cx), None);
}

#[gpui::test]
fn tours_are_counted_when_started_finished_and_skipped(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("ardia-ui-tool-tour-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(
        dir.join("telemetry.json"),
        serde_json::json!({"version": 2, "sharing": true, "installId": "11111111-2222-4333-8444-555555555557", "decidedAt": 1, "askDoneAt": 1, "epoch": "tool-tour-on"}).to_string(),
    )
    .expect("doc");
    let _telemetry = ardia_telemetry::scope::isolated();
    let _ = ardia_telemetry::client::start(ardia_telemetry::Config {
        data_dir: dir.clone(),
        info: ardia_telemetry::AppInfo {
            isolated: true,
            ..ardia_telemetry::AppInfo::default()
        },
        url: None,
        poster: None,
        continuing: true,
        launch_props: serde_json::Map::new(),
    });
    let on = ardia_telemetry::consent_now();
    assert!(on.is_some(), "sharing is on for this test");
    let (_clock, browser) = open(cx);
    let stops = take_tour(&browser, cx);
    for _ in 0..stops.len() {
        browser.click(cx, "tour-next");
        settle(&browser, cx);
    }
    fade_out(&browser, cx);
    take_tour(&browser, cx);
    browser.click(cx, "tour-skip");
    cx.update(tour::skip);
    let fields = ardia_telemetry::counts::take(on.as_ref());
    ardia_telemetry::client::stop();
    let _ = std::fs::remove_dir_all(&dir);
    let field = |name: &str| fields.get(name).and_then(|v| v.as_u64()).unwrap_or(0);
    assert_eq!(field("tool_tours_started_from_command"), 2, "{fields:?}");
    assert_eq!(field("tool_tours_finished"), 1, "{fields:?}");
    assert_eq!(field("tool_tours_skipped"), 1, "{fields:?}");
}

#[gpui::test]
fn a_minimalism_blank_tab_is_an_empty_card_with_no_new_tab_stops(cx: &mut TestAppContext) {
    let (_clock, browser) = open(cx);
    new_tab_page(&browser, cx);
    settings(
        &browser,
        cx,
        SettingsPatch::new().set("minimalismMode", true),
    );
    assert_eq!(take_tour(&browser, cx), ["tabs", "done"]);
    end(&browser, cx);
}

#[gpui::test]
fn closing_a_window_drops_its_anchors_and_its_tour(cx: &mut TestAppContext) {
    let (_clock, browser) = open(cx);
    new_tab_page(&browser, cx);
    take_tour(&browser, cx);
    assert!(
        tour::anchored(&browser.window) > 0,
        "the window drew its anchors"
    );
    browser.update(cx, |_, window, _| window.remove_window());
    cx.run_until_parked();
    assert_eq!(
        tour::anchored(&browser.window),
        0,
        "a closed window keeps no anchors"
    );
    assert_eq!(shown(cx), None, "a closed window keeps no tour");
}

fn to_last_stop(browser: &Browser, cx: &mut TestAppContext) {
    new_tab_page(browser, cx);
    let stops = take_tour(browser, cx);
    for _ in 1..stops.len() {
        cx.update(|cx| tour::step(1, cx));
        browser.redraw(cx);
    }
    settle(browser, cx);
    assert_eq!(shown(cx).map(|s| s.index), Some(stops.len() - 1));
}

#[gpui::test]
fn the_last_stop_offers_the_video_tour_only_when_the_build_has_one(cx: &mut TestAppContext) {
    let (_clock, browser) = open(cx);
    to_last_stop(&browser, cx);
    assert!(browser.bounds(cx, "tour-video").is_none());
    end(&browser, cx);

    browser.host.stage(|staged| staged.video_tour = true);
    to_last_stop(&browser, cx);
    browser.click(cx, "tour-video");
    fade_out(&browser, cx);
    assert_eq!(shown(cx), None, "watching the video ends the tour");
    let asked =
        browser.host.calls().iter().any(
            |call| matches!(call, HostCall::AppCommand { command, .. } if command == "videoTour"),
        );
    assert_eq!(
        asked,
        ardia_state::commands::offers_video_tour(),
        "and opens the video tour once there is one"
    );
}

#[gpui::test]
fn a_resting_tour_asks_the_window_for_no_frames_through_a_gesture(cx: &mut TestAppContext) {
    let (_clock, browser) = open(cx);
    take_tour(&browser, cx);
    for _ in 0..30 {
        super::ambient_frames::step(&browser, cx, FRAME);
    }
    gpui::take_frame_request_sites();
    let panes = browser.update(cx, |view, _, cx| view.pane_render_counts(cx));
    let mut asked_while_held = 0;
    for _ in 0..12 {
        cx.update_window(browser.handle.into(), |_, window, _| {
            window.hold_interactive_motion();
        })
        .expect("the window is open");
        super::ambient_frames::step(&browser, cx, FRAME);
        asked_while_held += usize::from(super::ambient_frames::asked_from("onboarding/tour"));
    }
    assert!(
        asked_while_held <= 1,
        "a resting tour asks for no frames during a gesture: {asked_while_held} of 12"
    );
    assert_eq!(
        browser.update(cx, |view, _, cx| view.pane_render_counts(cx)),
        panes,
        "the tour leaves the sidebar, card and strip panes cached"
    );
    let mut pulsing = false;
    for _ in 0..30 {
        super::ambient_frames::step(&browser, cx, FRAME);
        pulsing |= super::ambient_frames::asked_from("onboarding/tour/ring.rs");
    }
    assert!(
        pulsing,
        "the spotlight ring keeps pulsing once the gesture ends"
    );
    end(&browser, cx);
}
