use ardia_state::{Action, TabId};
use gpui::TestAppContext;

use crate::UiHost;
use crate::media::mini_player::now_ms;
use crate::media::session::{MediaAction, NowPlaying};
use crate::mock::HostCall;
use crate::msg::{MenuTarget, Msg};
use crate::tests::support::Browser;

fn playing_at(rate: f64) -> NowPlaying {
    NowPlaying::sanitized(&serde_json::json!({
        "title": "A Talk",
        "playbackState": "playing",
        "position": 30.0,
        "duration": 3600.0,
        "playbackRate": rate,
        "timestamp": now_ms(),
        "actions": ["play", "pause"],
        "controllable": true,
        "hasVideo": true,
    }))
    .expect("a report")
}

fn rates_sent(browser: &Browser, tab: &TabId) -> Vec<f64> {
    browser
        .host
        .calls()
        .iter()
        .filter_map(|call| match call {
            HostCall::MediaAction {
                tab: at,
                action: MediaAction::SetRate(rate),
            } if at == tab => Some(*rate),
            _ => None,
        })
        .collect()
}

fn video_tab(browser: &Browser, cx: &mut TestAppContext, rate: Option<f64>) -> TabId {
    let tab = browser.new_tab(cx, "https://talks.example.com/watch");
    browser.act(cx, Action::ActivateTab { tab: tab.clone() });
    browser
        .host
        .set_now_playing(&tab, rate.map(playing_at), now_ms());
    browser.redraw(cx);
    tab
}

fn run(browser: &Browser, cx: &mut TestAppContext, command: &str) {
    browser
        .handle
        .update(cx, |view, window, cx| view.run_command(command, window, cx))
        .expect("command");
}

fn open_tab_menu(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) {
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(
                Msg::Menu(Some((
                    MenuTarget::Tab(tab.clone()),
                    gpui::point(gpui::px(400.), gpui::px(60.)),
                ))),
                window,
                cx,
            )
        })
        .expect("open");
    browser.redraw(cx);
}

#[gpui::test]
fn a_playing_tabs_menu_offers_playback_speed_and_a_quiet_tabs_menu_does_not(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let quiet = video_tab(&browser, cx, None);
    open_tab_menu(&browser, cx, &quiet);
    assert!(
        browser.bounds(cx, "menu-playbackSpeed").is_none(),
        "a tab with nothing to play has no speed"
    );
    let talk = video_tab(&browser, cx, Some(1.5));
    open_tab_menu(&browser, cx, &talk);
    assert!(
        browser.bounds(cx, "menu-playbackSpeed").is_some(),
        "a playing tab's menu offers Playback Speed"
    );
}

#[gpui::test]
fn choosing_a_speed_sets_it_on_the_page_and_the_player_follows_at_once(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let talk = video_tab(&browser, cx, Some(1.0));
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(
                Msg::PlaybackSpeed {
                    tab: talk.clone(),
                    rate: 2.0,
                },
                window,
                cx,
            )
        })
        .expect("choose");
    assert_eq!(rates_sent(&browser, &talk), [2.0]);
    let rate = browser.host.media_session(&talk).map(|s| s.now.rate);
    assert_eq!(
        rate,
        Some(2.0),
        "the session shows the new speed before the page reports"
    );
}

#[gpui::test]
fn the_speed_commands_step_the_shown_pages_media_and_do_nothing_without_it(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let quiet = video_tab(&browser, cx, None);
    run(&browser, cx, "playbackSpeed:faster");
    assert!(
        rates_sent(&browser, &quiet).is_empty(),
        "no media, no speed change"
    );
    let talk = video_tab(&browser, cx, Some(1.0));
    run(&browser, cx, "playbackSpeed:faster");
    run(&browser, cx, "playbackSpeed:faster");
    run(&browser, cx, "playbackSpeed:slower");
    run(&browser, cx, "playbackSpeed:normal");
    assert_eq!(rates_sent(&browser, &talk), [1.25, 1.5, 1.25, 1.0]);
}

fn settle(browser: &Browser, cx: &mut TestAppContext) {
    for _ in 0..4 {
        crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(100));
        browser.redraw(cx);
    }
}

fn press(browser: &Browser, cx: &mut TestAppContext, key: &'static str) {
    let keystroke = gpui::Keystroke::parse(key).expect("a key");
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_event(gpui::KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    visual.simulate_event(gpui::KeyUpEvent { keystroke });
    visual.run_until_parked();
}

fn picker_shown(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser.bounds(cx, "media-speed-picker").is_some()
}

fn ringed(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) -> bool {
    browser
        .bounds(cx, "focus-ring")
        .zip(browser.bounds(cx, selector))
        .is_some_and(|(ring, target)| {
            let apart = ring.center() - target.center();
            crate::scale::points(apart.x).abs() <= 0.5 && crate::scale::points(apart.y).abs() <= 0.5
        })
}

fn away(browser: &Browser, cx: &mut TestAppContext) {
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(
        gpui::point(gpui::px(900.), gpui::px(600.)),
        None,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
}

fn focus_the_window(browser: &Browser, cx: &mut TestAppContext) {
    browser
        .handle
        .update(cx, |view, window, cx| window.focus(&view.focus, cx))
        .expect("the window is open");
    cx.run_until_parked();
}

#[gpui::test]
fn the_cards_speed_opens_rate_choices_that_set_one_and_close(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    let first = browser.active();
    let talk = video_tab(&browser, cx, Some(1.0));
    browser.act(cx, Action::ActivateTab { tab: first });
    browser.redraw(cx);
    let profile = browser
        .state()
        .window(browser.window.as_str())
        .expect("window")
        .profile_id
        .clone();
    let speed =
        crate::tests::support::leaked(format!("sidebar-player:{}:{profile}:speed", browser.window));
    let card = browser.bounds(cx, "sidebar-player").expect("card");
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(card.center(), None, gpui::Modifiers::none());
    visual.run_until_parked();
    settle(&browser, cx);
    assert!(!picker_shown(&browser, cx), "the speed rests as a label");

    browser.click(cx, speed);
    settle(&browser, cx);
    assert!(picker_shown(&browser, cx), "a click lays out the rates");
    browser.click(cx, "media-speed-rate-4");
    assert_eq!(rates_sent(&browser, &talk), [1.5]);
    settle(&browser, cx);
    assert!(!picker_shown(&browser, cx), "choosing a rate closes them");

    browser.click(cx, speed);
    settle(&browser, cx);
    focus_the_window(&browser, cx);
    press(&browser, cx, "escape");
    settle(&browser, cx);
    assert!(
        !picker_shown(&browser, cx),
        "Escape closes a pointer-opened picker while focus is elsewhere"
    );

    browser.click(cx, speed);
    settle(&browser, cx);
    away(&browser, cx);
    settle(&browser, cx);
    assert!(!picker_shown(&browser, cx), "leaving the card closes them");

    focus_the_window(&browser, cx);
    let mut steps = 0;
    while !ringed(&browser, cx, speed) {
        browser
            .handle
            .update(cx, |_, window, cx| window.focus_next(cx))
            .expect("open");
        cx.run_until_parked();
        steps += 1;
        assert!(steps < 200, "focus order reaches the speed");
    }
    press(&browser, cx, "enter");
    for _ in 0..4 {
        settle(&browser, cx);
    }
    assert!(
        picker_shown(&browser, cx),
        "Enter lays out the rates and keeps them with the pointer away"
    );
    let rate = (0..8).find(|at| {
        ringed(
            &browser,
            cx,
            crate::tests::support::leaked(format!("media-speed-rate-{at}")),
        )
    });
    assert!(rate.is_some(), "focus moves onto the current rate");
    press(&browser, cx, "escape");
    settle(&browser, cx);
    assert!(!picker_shown(&browser, cx), "Escape closes them");
    assert!(ringed(&browser, cx, speed), "focus returns to the speed");
    assert_eq!(rates_sent(&browser, &talk), [1.5]);
    crate::sidebar::motion_clock::run_freely();
}
