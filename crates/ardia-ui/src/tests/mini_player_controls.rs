use std::time::Duration;

use ardia_state::model::TabPin;
use ardia_state::{Action, TabId};
use gpui::AppContext as _;
use gpui::{
    Bounds, Modifiers, Pixels, Point, ScaledPixels, TestAppContext, VisualTestContext, point, px,
};

use super::support::{Browser, SteppedClock, leaked};
use crate::media::mini_player::{ART_HOVER_SCRIM, now_ms, pip_control};
use crate::media::session::NowPlaying;
use crate::mock::HostCall;
use crate::scale::points;

const ART: f32 = 48.0;
const BUTTON: f32 = 24.0;

fn report(video: bool, volume: f64) -> NowPlaying {
    NowPlaying::sanitized(&serde_json::json!({
        "title": "A Film",
        "artist": "A Studio",
        "playbackState": "playing",
        "position": 30.0,
        "duration": 240.0,
        "playbackRate": 1.0,
        "timestamp": now_ms(),
        "hasVideo": video,
        "volume": volume,
        "actions": ["play", "pause"],
        "controllable": true,
    }))
    .expect("a report")
}

fn tick(browser: &Browser, cx: &mut TestAppContext, millis: u64) {
    cx.executor().advance_clock(Duration::from_millis(millis));
    crate::sidebar::motion_clock::advance(Duration::from_millis(millis));
    cx.run_until_parked();
    browser.redraw(cx);
}

fn pinned_playing(browser: &Browser, cx: &mut TestAppContext, url: &str, video: bool) -> TabId {
    let tab = browser.new_tab(cx, url);
    browser.act(
        cx,
        Action::SetPin {
            tab: tab.clone(),
            pin: Some(TabPin::TILE),
        },
    );
    browser
        .host
        .set_now_playing(&tab, Some(report(video, 0.6)), now_ms());
    tab
}

fn rest(browser: &Browser, cx: &mut TestAppContext) {
    browser.new_tab(cx, "https://example.org/");
    browser.settle_rows(cx);
}

fn move_to(browser: &Browser, cx: &mut TestAppContext, at: Point<Pixels>) {
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.run_until_parked();
}

fn open_hover_player(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) -> Bounds<Pixels> {
    let tile = browser
        .bounds(cx, leaked(format!("tile:{}", tab.as_str())))
        .expect("the tile");
    move_to(browser, cx, tile.center());
    move_to(browser, cx, tile.center() + point(px(2.), px(0.)));
    let mut waited = 0;
    let player = loop {
        tick(browser, cx, 10);
        waited += 10;
        if let Some(player) = browser.bounds(cx, "mini-player") {
            break player;
        }
        assert!(
            waited < 3000,
            "the hover player shows once the pointer rests"
        );
    };
    for _ in 0..30 {
        tick(browser, cx, 16);
    }
    player
}

fn enter_card(browser: &Browser, cx: &mut TestAppContext) {
    let player = browser.bounds(cx, "mini-player").expect("the player");
    move_to(browser, cx, player.origin + point(px(3.), px(3.)));
    for _ in 0..20 {
        tick(browser, cx, 16);
    }
}

fn open_pill(browser: &Browser, cx: &mut TestAppContext) -> Bounds<Pixels> {
    enter_card(browser, cx);
    let resting = pill(browser, cx);
    move_to(browser, cx, resting.center());
    for _ in 0..16 {
        tick(browser, cx, 16);
    }
    resting
}

fn key(browser: &Browser, tab: &TabId) -> String {
    format!("mini:{}:{}", browser.window, tab)
}

fn scrims(browser: &Browser, cx: &mut TestAppContext) -> (Vec<gpui::Quad>, f32) {
    cx.update_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let scrim = gpui::Hsla::from(gpui::rgba(ART_HOVER_SCRIM));
        let side = ART * scale;
        let quads = window
            .painted_quads()
            .into_iter()
            .filter(|quad| {
                quad.background.as_solid().is_some_and(|fill| {
                    fill.l < 0.01 && (fill.a - scrim.a).abs() < 0.02 && fill.a > 0.0
                }) && (quad.bounds.size.width.0 - side).abs() < 1.0
                    && (quad.bounds.size.height.0 - side).abs() < 1.0
            })
            .collect();
        (quads, scale)
    })
    .expect("open")
}

fn paints(quad: &gpui::Quad, at: Point<ScaledPixels>) -> bool {
    let (b, m) = (quad.bounds, quad.content_mask.bounds);
    let inside = |r: Bounds<ScaledPixels>| {
        at.x.0 >= r.origin.x.0
            && at.y.0 >= r.origin.y.0
            && at.x.0 <= r.origin.x.0 + r.size.width.0
            && at.y.0 <= r.origin.y.0 + r.size.height.0
    };
    if !inside(b) || !inside(m) {
        return false;
    }
    let (left, top) = (b.origin.x.0, b.origin.y.0);
    let (right, bottom) = (left + b.size.width.0, top + b.size.height.0);
    let r = quad.corner_radii;
    [
        (r.top_left.0, left + r.top_left.0, top + r.top_left.0),
        (r.top_right.0, right - r.top_right.0, top + r.top_right.0),
        (
            r.bottom_left.0,
            left + r.bottom_left.0,
            bottom - r.bottom_left.0,
        ),
        (
            r.bottom_right.0,
            right - r.bottom_right.0,
            bottom - r.bottom_right.0,
        ),
    ]
    .into_iter()
    .all(|(radius, cx, cy)| {
        let in_corner = (at.x.0 < left + radius || at.x.0 > right - radius)
            && (at.y.0 < top + radius || at.y.0 > bottom - radius)
            && (at.x.0 - cx).abs() <= radius
            && (at.y.0 - cy).abs() <= radius;
        !in_corner || (at.x.0 - cx).hypot(at.y.0 - cy) <= radius
    })
}

#[gpui::test]
fn the_hovered_artwork_scrim_keeps_the_thumbnails_rounded_corners(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = pinned_playing(&browser, cx, "https://music.example.com/play", false);
    rest(&browser, cx);
    let player = open_hover_player(&browser, cx, &tab);
    let (quads, _) = scrims(&browser, cx);
    assert!(quads.is_empty(), "the scrim waits for the pointer");

    let art = browser.bounds(cx, "mini-player-art").expect("the artwork");
    assert!((points(art.left() - player.left()) - 10.0).abs() < 0.5);
    assert!((points(art.size.width) - ART).abs() < 0.5);
    move_to(&browser, cx, art.center());
    for _ in 0..20 {
        tick(&browser, cx, 16);
    }
    let (quads, scale) = scrims(&browser, cx);
    let scrim = quads
        .first()
        .expect("hovering the card shows the artwork's scrim");
    let tile = ardia_theme::tokens::radius::tile() * scale;
    for corner in [
        &scrim.corner_radii.top_left,
        &scrim.corner_radii.top_right,
        &scrim.corner_radii.bottom_left,
        &scrim.corner_radii.bottom_right,
    ] {
        assert!(
            (corner.0 - tile).abs() < 0.5,
            "the scrim rounds with the tile"
        );
    }
    let b = scrim.bounds;
    let inset = 1.0 * scale;
    let (left, top) = (b.origin.x.0, b.origin.y.0);
    let (right, bottom) = (left + b.size.width.0, top + b.size.height.0);
    for (x, y) in [
        (left + inset, top + inset),
        (right - inset, top + inset),
        (left + inset, bottom - inset),
        (right - inset, bottom - inset),
    ] {
        let at = point(ScaledPixels(x), ScaledPixels(y));
        assert!(
            !quads.iter().any(|quad| paints(quad, at)),
            "no scrim pixel past the rounded corner at ({x}, {y})"
        );
    }
    let center = point(
        ScaledPixels(left + b.size.width.0 / 2.0),
        ScaledPixels(top + b.size.height.0 / 2.0),
    );
    assert!(quads.iter().any(|quad| paints(quad, center)));
}

#[test]
fn the_corner_sampler_sees_a_square_scrim() {
    let square = gpui::Quad {
        order: 0,
        border_style: gpui::BorderStyle::default(),
        bounds: Bounds::new(
            point(ScaledPixels(0.0), ScaledPixels(0.0)),
            gpui::size(ScaledPixels(112.0), ScaledPixels(112.0)),
        ),
        content_mask: gpui::ContentMask {
            bounds: Bounds::new(
                point(ScaledPixels(0.0), ScaledPixels(0.0)),
                gpui::size(ScaledPixels(112.0), ScaledPixels(112.0)),
            ),
        },
        background: gpui::Hsla::from(gpui::rgba(ART_HOVER_SCRIM)).into(),
        border_color: gpui::Hsla::default(),
        corner_radii: gpui::Corners::default(),
        border_widths: gpui::Edges::default(),
    };
    let corner = point(ScaledPixels(2.0), ScaledPixels(2.0));
    assert!(paints(&square, corner), "a square scrim paints its corner");
    let rounded = gpui::Quad {
        corner_radii: gpui::Corners::all(ScaledPixels(16.0)),
        ..square
    };
    assert!(!paints(&rounded, corner));
    assert!(paints(
        &rounded,
        point(ScaledPixels(56.0), ScaledPixels(56.0))
    ));
}

#[gpui::test]
fn a_video_hover_player_offers_picture_in_picture_and_switches_to_exit(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = pinned_playing(&browser, cx, "https://video.example.com/watch", true);
    rest(&browser, cx);
    let player = open_hover_player(&browser, cx, &tab);
    let key = key(&browser, &tab);
    let pip = browser
        .bounds(cx, leaked(format!("{key}:pip")))
        .expect("a video's hover player offers Picture in Picture");
    assert!(pip.left() >= player.left() && pip.right() <= player.right());
    assert!(pip.top() >= player.top() && pip.bottom() <= player.bottom());
    let (_, enter) = pip_control(false);
    let labels = |cx: &mut TestAppContext| -> Vec<String> {
        super::a11y_scenes::tree(cx, browser.handle.into())
            .into_iter()
            .map(|node| node.label)
            .collect()
    };
    assert!(labels(cx).iter().any(|label| label == enter));
    for transport in ["back", "ahead"] {
        let button = browser
            .bounds(cx, leaked(format!("{key}:{transport}")))
            .expect("the transport stays");
        assert!(
            button.right() <= pip.left() + px(1.),
            "{transport} sits clear of the PiP button"
        );
        assert!((points(button.top() - pip.top())).abs() < 0.5, "one row");
    }

    enter_card(&browser, cx);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_click(pip.center(), Modifiers::none());
    visual.run_until_parked();
    assert!(
        browser
            .host
            .calls()
            .iter()
            .any(|call| matches!(call, HostCall::Pip(at) if *at == tab)),
        "the button toggles the tab's PiP"
    );

    browser.host.set_media_pip_open(&tab, true);
    tick(&browser, cx, 16);
    let (_, exit) = pip_control(true);
    assert_eq!(exit, "Exit Picture in Picture");
    let shown = labels(cx);
    assert!(
        shown.iter().any(|label| label == exit),
        "an open PiP offers to exit"
    );
    assert!(!shown.iter().any(|label| label == enter));
}

#[gpui::test]
fn an_audio_hover_player_has_no_picture_in_picture_until_one_is_open(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = pinned_playing(&browser, cx, "https://music.example.com/play", false);
    rest(&browser, cx);
    open_hover_player(&browser, cx, &tab);
    let key = key(&browser, &tab);
    assert!(
        browser.bounds(cx, leaked(format!("{key}:pip"))).is_none(),
        "audio has nothing to show in PiP"
    );
    browser.host.set_media_pip_open(&tab, true);
    tick(&browser, cx, 16);
    assert!(
        browser.bounds(cx, leaked(format!("{key}:pip"))).is_some(),
        "an open PiP can always be closed"
    );
}

fn pill(browser: &Browser, cx: &mut TestAppContext) -> Bounds<Pixels> {
    browser
        .bounds(cx, "mini-player-volume-pill")
        .expect("the volume pill")
}

fn tab_muted(browser: &Browser, tab: &TabId) -> bool {
    let state = browser.state();
    state
        .tab(tab.as_str())
        .is_some_and(|t| ardia_state::mute::silenced(&state, t))
}

#[gpui::test]
fn the_hover_players_speaker_grows_into_a_volume_pill_that_mutes_in_place(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = pinned_playing(&browser, cx, "https://video.example.com/watch", true);
    rest(&browser, cx);
    open_hover_player(&browser, cx, &tab);
    let key = key(&browser, &tab);
    enter_card(&browser, cx);
    let resting = pill(&browser, cx);
    assert!(
        (points(resting.size.width) - BUTTON).abs() < 0.5,
        "a lone speaker at rest"
    );
    assert!(
        browser
            .bounds(cx, "mini-player-volume-track")
            .is_none_or(|track| points(track.size.width) < 1.0)
    );

    move_to(&browser, cx, resting.center());
    tick(&browser, cx, 60);
    let midway = points(pill(&browser, cx).size.width);
    for _ in 0..12 {
        tick(&browser, cx, 16);
    }
    let open = pill(&browser, cx);
    assert!(
        midway > BUTTON && midway < points(open.size.width),
        "the pill grows over frames, not in one jump"
    );
    assert!(points(open.size.width) > 120.0);
    let pip = browser
        .bounds(cx, leaked(format!("{key}:pip")))
        .expect("PiP");
    assert!(open.right() <= pip.left(), "the pill stops short of PiP");
    let track = browser
        .bounds(cx, "mini-player-volume-track")
        .expect("the slider shows");
    assert!(points(track.size.width) > 60.0);

    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_click(resting.center(), Modifiers::none());
    visual.run_until_parked();
    assert!(tab_muted(&browser, &tab), "the speaker mutes while open");
    tick(&browser, cx, 16);
    assert!(
        points(pill(&browser, cx).size.width) > 120.0,
        "and stays open"
    );
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_click(resting.center(), Modifiers::none());
    visual.run_until_parked();
    assert!(!tab_muted(&browser, &tab), "a second press unmutes");

    let player = browser.bounds(cx, "mini-player").expect("player");
    move_to(
        &browser,
        cx,
        point(player.center().x, player.bottom() - px(3.)),
    );
    for _ in 0..16 {
        tick(&browser, cx, 16);
    }
    assert!(
        (points(pill(&browser, cx).size.width) - BUTTON).abs() < 0.5,
        "leaving folds it back to the speaker"
    );
}

#[gpui::test]
fn a_press_on_the_open_pills_edge_never_seeks_the_bar_beneath_it(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = pinned_playing(&browser, cx, "https://video.example.com/watch", true);
    rest(&browser, cx);
    open_hover_player(&browser, cx, &tab);
    open_pill(&browser, cx);
    let open = pill(&browser, cx);
    let edge = point(open.right() - px(3.), open.center().y);
    move_to(&browser, cx, edge);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_click(edge, Modifiers::none());
    visual.run_until_parked();
    assert!(
        !browser.host.calls().iter().any(|call| matches!(
            call,
            HostCall::MediaAction {
                action: crate::media::session::MediaAction::SeekTo(_),
                ..
            }
        )),
        "the pill takes the press, so the hidden seek bar never seeks"
    );
    assert!(!tab_muted(&browser, &tab));
}

#[gpui::test]
fn a_volume_drag_past_the_hover_players_edge_keeps_it_until_release(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = pinned_playing(&browser, cx, "https://video.example.com/watch", true);
    rest(&browser, cx);
    let player = open_hover_player(&browser, cx, &tab);
    open_pill(&browser, cx);
    let track = browser
        .bounds(cx, "mini-player-volume-track")
        .expect("the slider shows");
    let start = point(track.left() + track.size.width * 0.4, track.center().y);
    let outside = point(player.right() + px(80.), track.center().y);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(start, gpui::MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_move(outside, gpui::MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    for _ in 0..10 {
        tick(&browser, cx, 16);
    }
    assert!(
        browser.bounds(cx, "mini-player").is_some(),
        "a drag that runs past the card keeps it up"
    );
    let sent: Vec<f64> = browser
        .host
        .calls()
        .iter()
        .filter_map(|call| match call {
            HostCall::MediaAction {
                action: crate::media::session::MediaAction::SetVolume(level),
                ..
            } => Some(*level),
            _ => None,
        })
        .collect();
    assert_eq!(sent.last(), Some(&1.0), "the drag reached full volume");

    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_up(outside, gpui::MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    let mut waited = 0;
    while browser.bounds(cx, "mini-player").is_some() {
        tick(&browser, cx, 16);
        waited += 16;
        assert!(waited < 1500, "letting go off the card dismisses it");
    }
    assert!(!crate::media::volume::held_under(&format!(
        "mini:{}",
        browser.window
    )));
}

fn mini_held(browser: &Browser) -> bool {
    crate::media::volume::held_under(&format!("mini:{}", browser.window))
}

fn slider_focused(browser: &Browser, cx: &mut TestAppContext) -> bool {
    let (Some(slider), Some(ring)) = (
        browser.bounds(cx, "mini-player-volume"),
        browser.bounds(cx, "focus-ring"),
    ) else {
        return false;
    };
    (points(ring.center().x - slider.center().x)).abs() < 0.5
        && (points(ring.center().y - slider.center().y)).abs() < 0.5
}

fn card_goes(browser: &Browser, cx: &mut TestAppContext, why: &str) {
    let mut waited = 0;
    while browser.bounds(cx, "tab-hover-card").is_some() {
        tick(browser, cx, 16);
        waited += 16;
        assert!(waited < 1500, "{why}");
    }
}

#[gpui::test]
fn a_session_ending_mid_drag_lets_the_next_leave_dismiss_the_card(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = pinned_playing(&browser, cx, "https://video.example.com/watch", true);
    rest(&browser, cx);
    open_hover_player(&browser, cx, &tab);
    open_pill(&browser, cx);
    let track = browser
        .bounds(cx, "mini-player-volume-track")
        .expect("the slider shows");
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(track.center(), gpui::MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert!(mini_held(&browser), "the drag holds the card");

    browser.host.set_now_playing(&tab, None, now_ms());
    for _ in 0..4 {
        tick(&browser, cx, 16);
    }
    assert!(browser.bounds(cx, "mini-player").is_none());
    assert!(
        !mini_held(&browser),
        "a drag whose player went away no longer holds the card"
    );
    move_to(&browser, cx, point(px(900.), px(600.)));
    card_goes(&browser, cx, "the next leave dismisses the card");
}

#[gpui::test]
fn a_keyboard_focused_slider_keeps_the_card_until_focus_leaves(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = pinned_playing(&browser, cx, "https://video.example.com/watch", true);
    rest(&browser, cx);
    open_hover_player(&browser, cx, &tab);
    browser
        .handle
        .update(cx, |view, window, cx| window.focus(&view.focus, cx))
        .expect("the window is open");
    cx.run_until_parked();
    let mut steps = 0;
    while !slider_focused(&browser, cx) {
        browser
            .handle
            .update(cx, |_, window, cx| window.focus_next(cx))
            .expect("the window is open");
        tick(&browser, cx, 16);
        steps += 1;
        assert!(steps < 300, "focus order reaches the hover player's slider");
    }
    for _ in 0..16 {
        tick(&browser, cx, 16);
    }
    assert!(
        points(pill(&browser, cx).size.width) > 120.0,
        "focus opens the pill"
    );

    move_to(&browser, cx, point(px(900.), px(600.)));
    for _ in 0..40 {
        tick(&browser, cx, 16);
    }
    assert!(
        browser.bounds(cx, "mini-player").is_some(),
        "the card stays while its slider has keyboard focus"
    );

    browser
        .handle
        .update(cx, |view, window, cx| window.focus(&view.focus, cx))
        .expect("the window is open");
    tick(&browser, cx, 16);
    assert!(!mini_held(&browser));
    card_goes(
        &browser,
        cx,
        "focus leaving with the pointer away dismisses the card",
    );
}

#[gpui::test]
fn a_focused_slider_dragged_off_the_card_leaves_no_hold_after_the_card_fades(
    cx: &mut TestAppContext,
) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = pinned_playing(&browser, cx, "https://video.example.com/watch", true);
    rest(&browser, cx);
    let player = open_hover_player(&browser, cx, &tab);
    browser
        .handle
        .update(cx, |view, window, cx| window.focus(&view.focus, cx))
        .expect("the window is open");
    cx.run_until_parked();
    let mut steps = 0;
    while !slider_focused(&browser, cx) {
        browser
            .handle
            .update(cx, |_, window, cx| window.focus_next(cx))
            .expect("the window is open");
        tick(&browser, cx, 16);
        steps += 1;
        assert!(steps < 300, "focus order reaches the hover player's slider");
    }
    for _ in 0..16 {
        tick(&browser, cx, 16);
    }
    let track = browser
        .bounds(cx, "mini-player-volume-track")
        .expect("the slider shows");
    let outside = point(player.right() + px(80.), track.center().y);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(track.center(), gpui::MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_move(outside, gpui::MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_up(outside, gpui::MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    card_goes(&browser, cx, "letting go off the card dismisses it");
    for _ in 0..30 {
        tick(&browser, cx, 16);
    }
    assert!(
        !mini_held(&browser),
        "the fading card's focused slider never takes the hold back"
    );
    let reopened = open_hover_player(&browser, cx, &tab);
    assert!(
        reopened.size.width > px(0.),
        "a later hover still opens the card"
    );
}

fn press_slider(browser: &Browser, cx: &mut TestAppContext, level: f32) -> Bounds<Pixels> {
    open_pill(browser, cx);
    let track = browser
        .bounds(cx, "mini-player-volume-track")
        .expect("the slider shows");
    let at = point(track.left() + track.size.width * level, track.center().y);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(at, gpui::MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    track
}

fn volumes_sent(browser: &Browser) -> Vec<f64> {
    browser
        .host
        .calls()
        .iter()
        .filter_map(|call| match call {
            HostCall::MediaAction {
                action: crate::media::session::MediaAction::SetVolume(level),
                ..
            } => Some(*level),
            _ => None,
        })
        .collect()
}

#[gpui::test]
fn turning_into_a_call_releases_the_hover_players_pill(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = pinned_playing(&browser, cx, "https://video.example.com/watch", true);
    rest(&browser, cx);
    open_hover_player(&browser, cx, &tab);
    press_slider(&browser, cx, 0.5);
    assert!(mini_held(&browser));
    let key = key(&browser, &tab);
    assert_eq!(crate::media::volume::kept_pills(&key), 1);

    let mut call = report(true, 0.6);
    call.actions.push("togglemicrophone".into());
    browser.host.set_now_playing(&tab, Some(call), now_ms());
    tick(&browser, cx, 16);
    assert!(
        browser
            .bounds(cx, leaked(format!("{key}:call-mute")))
            .is_some(),
        "the player switched to call controls"
    );
    assert!(!mini_held(&browser), "call controls drop the pill's hold");
    assert_eq!(
        crate::media::volume::kept_pills(&key),
        0,
        "and its motion, so nothing stays dimmed"
    );
}

#[gpui::test]
fn interrupting_the_card_mid_drag_at_zero_keeps_the_level_to_come_back_to(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = pinned_playing(&browser, cx, "https://video.example.com/watch", true);
    browser
        .host
        .set_now_playing(&tab, Some(report(true, 0.8)), now_ms());
    rest(&browser, cx);
    open_hover_player(&browser, cx, &tab);
    let track = press_slider(&browser, cx, 0.3);
    let past_left = point(track.left() - px(4.), track.center().y);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(past_left, gpui::MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert!(tab_muted(&browser, &tab), "reaching 0 mutes the tab");
    assert_eq!(volumes_sent(&browser), vec![0.3]);

    let window = browser.window.as_str().to_owned();
    browser
        .handle
        .update(cx, |_, window_ref, cx| {
            crate::sidebar::hover_card::interrupt(&window, window_ref, cx)
        })
        .expect("the window is open");
    tick(&browser, cx, 16);
    assert_eq!(
        volumes_sent(&browser),
        vec![0.3, 0.8],
        "the interrupted drag puts back the level it started from"
    );
    assert!(tab_muted(&browser, &tab));
    assert!(!mini_held(&browser));
}

#[gpui::test]
fn a_session_ending_under_a_shown_card_drops_its_pill_motion(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = pinned_playing(&browser, cx, "https://video.example.com/watch", true);
    rest(&browser, cx);
    open_hover_player(&browser, cx, &tab);
    let resting = pill(&browser, cx);
    move_to(&browser, cx, resting.center());
    tick(&browser, cx, 16);
    let owner = format!("mini:{}", browser.window);
    assert_eq!(crate::media::volume::kept_pills(&owner), 1);
    browser.host.set_now_playing(&tab, None, now_ms());
    for _ in 0..4 {
        tick(&browser, cx, 16);
    }
    assert_eq!(
        crate::media::volume::kept_pills(&owner),
        0,
        "an ended session keeps no pill record"
    );
}

#[gpui::test]
fn a_leave_timer_started_before_the_slider_took_focus_never_dismisses_it(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = pinned_playing(&browser, cx, "https://video.example.com/watch", true);
    rest(&browser, cx);
    open_hover_player(&browser, cx, &tab);
    let tile = browser
        .bounds(cx, leaked(format!("tile:{}", tab.as_str())))
        .expect("the tile");
    browser
        .handle
        .update(cx, |view, window, cx| window.focus(&view.focus, cx))
        .expect("the window is open");
    cx.run_until_parked();
    move_to(&browser, cx, point(tile.right() + px(2.), tile.center().y));
    let mut steps = 0;
    while !slider_focused(&browser, cx) {
        browser
            .handle
            .update(cx, |_, window, cx| window.focus_next(cx))
            .expect("the window is open");
        cx.run_until_parked();
        browser.redraw(cx);
        steps += 1;
        assert!(steps < 300, "focus order reaches the hover player's slider");
    }
    browser.redraw(cx);
    assert!(mini_held(&browser), "the focused slider holds the card");
    for _ in 0..30 {
        tick(&browser, cx, 16);
    }
    assert!(
        browser.bounds(cx, "mini-player").is_some(),
        "the leave timer that started before focus arrived leaves the card up"
    );
}
