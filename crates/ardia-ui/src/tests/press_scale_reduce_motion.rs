use std::sync::Arc;
use std::time::Duration;

use ardia_state::model::TabPin;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, PageUpdate, TabId};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Modifiers, MouseButton, Pixels, TestAppContext,
    VisualTestContext,
};

use super::support::{Browser, SteppedClock, leaked};
use crate::media::session::NowPlaying;
use crate::mock::MockUiHost;
use crate::onboarding::parts::PRESS_SCALE;
use crate::onboarding::{OnboardingWindowView, Step};
use crate::primitives::tokens::press_scale;
use crate::sidebar::motion_clock;
use crate::{UiHost, bind_global_keybindings, open_onboarding_window};

const TOLERANCE: f32 = 0.05;

fn settle(cx: &mut TestAppContext, window: AnyWindowHandle) {
    for _ in 0..4 {
        motion_clock::advance(Duration::from_millis(400));
        cx.executor().advance_clock(Duration::from_millis(400));
        cx.update_window(window, |_, window, _| window.refresh())
            .expect("open");
        cx.run_until_parked();
    }
}

fn bounds(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    selector: &'static str,
) -> Bounds<Pixels> {
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.run_until_parked();
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"))
}

fn painted_width(cx: &mut TestAppContext, window: AnyWindowHandle, target: Bounds<Pixels>) -> f32 {
    cx.update_window(window, |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let center = target.center();
        window
            .painted_quads()
            .iter()
            .filter(|quad| {
                let bounds = quad.bounds;
                let x = (bounds.origin.x.0 + bounds.size.width.0 / 2.0) / scale;
                let y = (bounds.origin.y.0 + bounds.size.height.0 / 2.0) / scale;
                (x - f32::from(center.x)).abs() < 0.5
                    && (y - f32::from(center.y)).abs() < 0.5
                    && bounds.size.width.0 / scale <= f32::from(target.size.width) + TOLERANCE
            })
            .map(|quad| quad.bounds.size.width.0 / scale)
            .fold(0.0, f32::max)
    })
    .expect("open")
}

fn held_still_then_shrinks_with_motion(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    selector: &'static str,
    pressed_scale: f32,
) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let at = bounds(cx, window, selector).center();
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    settle(cx, window);
    let target = bounds(cx, window, selector);
    let rest = painted_width(cx, window, target);
    assert!(
        rest > f32::from(target.size.width) / 2.0,
        "{selector} paints a fill to measure, got {rest} for {}",
        f32::from(target.size.width)
    );

    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_mouse_down(target.center(), MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    let still = painted_width(cx, window, target);

    cx.update(|cx| cx.set_reduce_motion(false));
    let moving = painted_width(cx, window, target);

    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_mouse_up(target.center(), MouseButton::Left, Modifiers::none());
    visual.run_until_parked();

    let wanted = rest * pressed_scale;
    assert!(
        (moving - wanted).abs() < TOLERANCE,
        "with motion on, held {selector} shrinks to {wanted}, got {moving} (rest {rest})"
    );
    assert!(
        (still - rest).abs() < TOLERANCE,
        "Reduce Motion keeps held {selector} at {rest}, got {still}"
    );
}

fn playing() -> NowPlaying {
    playing_with_video(false)
}

fn playing_with_video(video: bool) -> NowPlaying {
    NowPlaying::sanitized(&serde_json::json!({
        "title": "A Song",
        "artist": "A Band",
        "playbackState": "playing",
        "position": 30.0,
        "duration": 240.0,
        "playbackRate": 1.0,
        "timestamp": crate::media::mini_player::now_ms(),
        "actions": ["play", "pause"],
        "controllable": true,
        "hasVideo": video,
    }))
    .expect("a report")
}

fn audible(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) {
    browser.act(
        cx,
        Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                audible: Some(true),
                ..PageUpdate::default()
            },
        },
    );
    browser.redraw(cx);
}

#[gpui::test]
fn a_rows_speaker_badge_does_not_shrink_on_press_under_reduce_motion(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let playing = browser.active();
    browser.new_tab(cx, "https://example.net/");
    audible(&browser, cx, &playing);
    settle(cx, browser.handle.into());
    held_still_then_shrinks_with_motion(
        cx,
        browser.handle.into(),
        leaked(format!("row-mute:{}", playing.as_str())),
        press_scale::ICON,
    );
}

#[gpui::test]
fn an_onboarding_button_does_not_shrink_on_press_under_reduce_motion(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    let shared: Arc<dyn UiHost> = host;
    let handle = cx
        .update(|cx| open_onboarding_window(shared, cx))
        .expect("onboarding opens")
        .downcast::<OnboardingWindowView>()
        .expect("an onboarding window");
    cx.run_until_parked();
    handle
        .update(cx, |view, _, _| view.flow.go_to(Step::Layout, 0))
        .expect("open");
    settle(cx, handle.into());
    held_still_then_shrinks_with_motion(cx, handle.into(), "onboarding-next", PRESS_SCALE);
}

fn hover_mini_player(cx: &mut TestAppContext, video: bool) -> (Browser, TabId) {
    let browser = Browser::open(cx);
    let music = browser.new_tab(cx, "https://music.example.com/play");
    browser.new_tab(cx, "https://example.org/");
    browser.act(
        cx,
        Action::SetPin {
            tab: music.clone(),
            pin: Some(TabPin::TILE),
        },
    );
    browser.host.set_now_playing(
        &music,
        Some(playing_with_video(video)),
        crate::media::mini_player::now_ms(),
    );
    settle(cx, browser.handle.into());
    let tile = browser
        .bounds(cx, leaked(format!("tile:{}", music.as_str())))
        .expect("the tile");
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(tile.center(), None, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_move(
        tile.center() + gpui::point(gpui::px(2.), gpui::px(0.)),
        None,
        Modifiers::none(),
    );
    let mut waited = 0;
    while visual.debug_bounds("mini-player").is_none() {
        visual.executor().advance_clock(Duration::from_millis(10));
        motion_clock::advance(Duration::from_millis(10));
        visual.update(|window, _| window.refresh());
        visual.run_until_parked();
        waited += 10;
        assert!(
            waited < 3000,
            "the hover player shows once the pointer rests"
        );
    }
    settle(cx, browser.handle.into());
    (browser, music)
}

#[gpui::test]
fn a_mini_players_art_does_not_shrink_on_press_under_reduce_motion(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, _) = hover_mini_player(cx, false);
    held_still_then_shrinks_with_motion(
        cx,
        browser.handle.into(),
        "mini-player-art",
        press_scale::CONTROL,
    );
}

#[gpui::test]
fn a_mini_players_picture_in_picture_button_does_not_shrink_on_press_under_reduce_motion(
    cx: &mut TestAppContext,
) {
    let _clock = SteppedClock::start();
    let (browser, music) = hover_mini_player(cx, true);
    let pip = leaked(format!(
        "mini:{}:{}:pip",
        browser.window.as_str(),
        music.as_str()
    ));
    held_still_then_shrinks_with_motion(cx, browser.handle.into(), pip, press_scale::ICON);
}

#[gpui::test]
fn a_sidebar_players_art_does_not_shrink_on_press_under_reduce_motion(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let first = browser.active();
    let music = browser.new_tab(cx, "https://music.example.com/play");
    browser.act(cx, Action::ActivateTab { tab: music.clone() });
    browser
        .host
        .set_now_playing(&music, Some(playing()), crate::media::mini_player::now_ms());
    browser.act(cx, Action::ActivateTab { tab: first });
    settle(cx, browser.handle.into());
    held_still_then_shrinks_with_motion(
        cx,
        browser.handle.into(),
        "sidebar-player-art",
        press_scale::CONTROL,
    );
}
