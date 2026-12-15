use std::sync::Arc;
use std::time::Duration;

use ardia_state::{Action, ProfileId, TabId};
use gpui::AppContext as _;
use gpui::{Bounds, Pixels, TestAppContext};

use super::support::leaked;
use crate::UiHost;
use crate::media::mini_player::now_ms;
use crate::media::session::NowPlaying;
use crate::media::sidebar_player::{MAX_STACK, STACK_GAP, STACK_ROW};
use crate::mock::HostCall;
use crate::scale::points;
use crate::tests::support::Browser;

const ROOMY_SIDEBAR: f32 = 300.0;
const ROOMY_BUTTON: f32 = 24.0;
const CARD_ART: f32 = 36.0;
const STACK_ART_TILE: f32 = 22.0;

fn titled(title: &str, artist: &str, artwork: Option<&str>) -> NowPlaying {
    NowPlaying::sanitized(&serde_json::json!({
        "title": title,
        "artist": artist,
        "artwork": artwork,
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

fn profile(browser: &Browser) -> ProfileId {
    browser
        .state()
        .window(browser.window.as_str())
        .expect("window")
        .profile_id
        .clone()
}

fn primary(browser: &Browser) -> Vec<TabId> {
    browser
        .host
        .sidebar_player_tabs(&browser.window, &profile(browser))
}

fn playing_in_background(
    cx: &mut TestAppContext,
    browser: &Browser,
    count: usize,
    artwork: impl Fn(usize) -> Option<String>,
) -> Vec<TabId> {
    let first = browser.active();
    let now = now_ms();
    let tabs: Vec<TabId> = (0..count)
        .map(|n| {
            let tab = browser.new_tab(cx, &format!("https://media{n}.example.com/play"));
            browser.host.set_now_playing(
                &tab,
                Some(titled(
                    &format!("Song {n}"),
                    &format!("Band {n}"),
                    artwork(n).as_deref(),
                )),
                now + n as f64,
            );
            tab
        })
        .collect();
    browser.act(cx, Action::ActivateTab { tab: first });
    browser.redraw(cx);
    tabs
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.5
}

fn width(bounds: Bounds<Pixels>) -> f32 {
    points(bounds.size.width)
}

fn height(bounds: Bounds<Pixels>) -> f32 {
    points(bounds.size.height)
}

fn hover(browser: &Browser, cx: &mut TestAppContext, at: gpui::Point<Pixels>) {
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(at, None, gpui::Modifiers::none());
    visual.run_until_parked();
    for _ in 0..4 {
        crate::sidebar::motion_clock::advance(Duration::from_millis(200));
        browser.redraw(cx);
    }
}

fn png(rgb: [u8; 3]) -> Arc<gpui::Image> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        64,
        36,
        image::Rgba([rgb[0], rgb[1], rgb[2], 255]),
    ))
    .write_to(&mut out, image::ImageFormat::Png)
    .expect("png");
    Arc::new(gpui::Image::from_bytes(
        gpui::ImageFormat::Png,
        out.into_inner(),
    ))
}

fn painted_at(
    browser: &Browser,
    cx: &mut TestAppContext,
    bounds: Bounds<Pixels>,
    side: f32,
) -> bool {
    cx.update_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let area = bounds.scale(scale);
        window
            .rendered_scene()
            .flatten_groups()
            .polychrome_sprites
            .iter()
            .any(|sprite| {
                area.contains(&sprite.bounds.center())
                    && (sprite.bounds.size.width.0 / scale - side).abs() < 1.0
                    && (sprite.bounds.size.height.0 / scale - side).abs() < 1.0
            })
    })
    .expect("open")
}

fn card_height(browser: &Browser, cx: &mut TestAppContext) -> f32 {
    height(browser.bounds(cx, "sidebar-player").expect("card"))
}

fn set_sidebar_width(browser: &Browser, cx: &mut TestAppContext, width: f32) {
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("sidebarWidth", width),
            from_sync: false,
        },
    );
    browser.redraw(cx);
}

#[gpui::test]
fn one_session_is_one_card_that_keeps_its_height_when_hovered(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    playing_in_background(cx, &browser, 1, |_| None);
    let group = browser.bounds(cx, "sidebar-player-group").expect("group");
    let card = browser.bounds(cx, "sidebar-player").expect("card");
    assert_eq!(group, card, "with one session the card is the whole player");
    let rest = height(card);
    hover(&browser, cx, card.center());
    assert!(
        near(card_height(&browser, cx), rest),
        "hover never resizes the card"
    );
    assert_eq!(
        browser.bounds(cx, "sidebar-player"),
        Some(card),
        "or moves it"
    );
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn hovering_unfolds_the_other_sessions_above_the_card_and_a_row_switches(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let sharing = super::page_chrome_counts::sharing_on("player-switch");
    let browser = Browser::open(cx);
    let tabs = playing_in_background(cx, &browser, 2, |_| None);
    let rest = browser.bounds(cx, "sidebar-player").expect("card");
    assert!(
        browser.bounds(cx, "sidebar-player-stack-0").is_none(),
        "resting, only the lead session shows"
    );
    hover(&browser, cx, rest.center());

    let group = browser.bounds(cx, "sidebar-player-group").expect("group");
    let card = browser.bounds(cx, "sidebar-player").expect("card");
    let row = browser.bounds(cx, "sidebar-player-stack-0").expect("row");
    assert_eq!(card, rest, "the card holds still while the stack unfolds");
    assert!(near(height(row), STACK_ROW));
    assert!(near(width(row), width(card)));
    assert!(near(points(card.top() - row.bottom()), STACK_GAP));
    assert!(near(height(group), height(card) + STACK_ROW + STACK_GAP));
    assert!(near(points(group.bottom() - rest.bottom()), 0.0));

    let order = primary(&browser);
    assert_eq!(order.len(), tabs.len());
    browser.click(cx, "sidebar-player-stack-0");
    assert_eq!(primary(&browser), vec![order[1].clone(), order[0].clone()]);
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "sidebar-player-stack-0").is_some(),
        "the stack stays open on the chosen session"
    );
    let taken = super::page_chrome_counts::taken(&sharing);
    assert_eq!(taken("sidebar_player_session_switches"), 1);
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn many_sessions_cap_the_stack(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    playing_in_background(cx, &browser, 5, |_| None);
    assert_eq!(primary(&browser).len(), 5);
    let card = browser.bounds(cx, "sidebar-player").expect("card");
    hover(&browser, cx, card.center());
    let rows = (0..5)
        .filter(|n| {
            browser
                .bounds(cx, leaked(format!("sidebar-player-stack-{n}")))
                .is_some()
        })
        .count();
    assert_eq!(rows, MAX_STACK);
    crate::sidebar::motion_clock::run_freely();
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

fn tab_once(browser: &Browser, cx: &mut TestAppContext) {
    browser
        .handle
        .update(cx, |_, window, cx| window.focus_next(cx))
        .expect("the window is open");
    cx.run_until_parked();
    for _ in 0..2 {
        crate::sidebar::motion_clock::advance(Duration::from_millis(150));
        browser.redraw(cx);
    }
}

fn ring_on(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) -> bool {
    let (Some(target), Some(ring)) = (
        browser.bounds(cx, selector),
        browser.bounds(cx, "focus-ring"),
    ) else {
        return false;
    };
    near(points(ring.center().x - target.center().x), 0.0)
        && near(points(ring.center().y - target.center().y), 0.0)
        && width(ring) > width(target)
}

fn tab_to(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) -> bool {
    for _ in 0..200 {
        tab_once(browser, cx);
        if ring_on(browser, cx, selector) {
            return true;
        }
    }
    false
}

fn wait_past_collapse(browser: &Browser, cx: &mut TestAppContext) {
    for _ in 0..4 {
        crate::sidebar::motion_clock::advance(Duration::from_millis(200));
        browser.redraw(cx);
    }
}

fn stays_open(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser.bounds(cx, "sidebar-player-stack-0").is_some()
}

#[gpui::test]
fn a_focused_stack_row_holds_the_stack_open_until_focus_leaves(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    playing_in_background(cx, &browser, 2, |_| None);
    browser
        .handle
        .update(cx, |view, window, cx| window.focus(&view.focus, cx))
        .expect("the window is open");
    cx.run_until_parked();
    let card = browser.bounds(cx, "sidebar-player").expect("card");
    hover(&browser, cx, card.center());
    assert!(
        tab_to(&browser, cx, "sidebar-player-stack-0"),
        "focus order reaches a stack row on the open card"
    );

    press(&browser, cx, "shift");
    wait_past_collapse(&browser, cx);
    assert!(
        stays_open(&browser, cx),
        "keyboard input drops the pointer hover, but the focused row keeps the stack open"
    );

    let order = primary(&browser);
    press(&browser, cx, "enter");
    assert_eq!(
        primary(&browser)[0],
        order[1],
        "Enter on the held row switches"
    );
    wait_past_collapse(&browser, cx);
    assert!(
        stays_open(&browser, cx),
        "the row keeps focus after a switch"
    );
    press(&browser, cx, "space");
    assert_eq!(
        primary(&browser)[0],
        order[0],
        "Space on the held row switches back"
    );

    browser
        .handle
        .update(cx, |view, window, cx| window.focus(&view.focus, cx))
        .expect("the window is open");
    cx.run_until_parked();
    wait_past_collapse(&browser, cx);
    assert!(
        browser.bounds(cx, "sidebar-player-stack-0").is_none(),
        "once focus leaves, the stack folds away"
    );
    assert_eq!(browser.bounds(cx, "sidebar-player"), Some(card));
    crate::sidebar::motion_clock::run_freely();
}

fn narrow_sidebar(browser: &Browser, cx: &mut TestAppContext) {
    let width = ardia_theme::layout::SIDEBAR_MIN_WIDTH;
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(crate::msg::Msg::SidebarWidth(width), window, cx);
            view.handle(crate::msg::Msg::SidebarResized, window, cx)
        })
        .expect("the window is open");
    cx.run_until_parked();
    browser.redraw(cx);
}

#[gpui::test]
fn at_the_narrowest_sidebar_the_keyboard_opens_the_stack_and_promotes_a_session(
    cx: &mut TestAppContext,
) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    narrow_sidebar(&browser, cx);
    playing_in_background(cx, &browser, 1, |_| None);
    assert!(
        browser.bounds(cx, "sidebar-player-opener").is_none(),
        "a single session needs no opener"
    );
    playing_in_background(cx, &browser, 2, |_| None);
    browser
        .handle
        .update(cx, |view, window, cx| window.focus(&view.focus, cx))
        .expect("the window is open");
    cx.run_until_parked();

    assert!(
        tab_to(&browser, cx, "sidebar-player-opener"),
        "focus order reaches the stack opener"
    );
    wait_past_collapse(&browser, cx);
    assert!(
        stays_open(&browser, cx),
        "the focused opener unfolds the stack without a pointer"
    );

    let order = primary(&browser);
    press(&browser, cx, "enter");
    assert_eq!(
        primary(&browser)[0],
        order[1],
        "Enter promotes the next session"
    );
    wait_past_collapse(&browser, cx);
    assert!(
        stays_open(&browser, cx),
        "the stack stays open after a switch"
    );

    let order = primary(&browser);
    assert!(
        tab_to(&browser, cx, "sidebar-player-stack-1"),
        "focus moves on into the open stack"
    );
    wait_past_collapse(&browser, cx);
    press(&browser, cx, "space");
    assert_eq!(
        primary(&browser)[0],
        order[2],
        "Space on a stack row promotes that session"
    );

    browser
        .handle
        .update(cx, |view, window, cx| window.focus(&view.focus, cx))
        .expect("the window is open");
    cx.run_until_parked();
    wait_past_collapse(&browser, cx);
    assert!(
        browser.bounds(cx, "sidebar-player-stack-0").is_none(),
        "once focus leaves, the stack folds away"
    );
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn at_the_narrowest_sidebar_hover_still_opens_and_closes_the_stack(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    narrow_sidebar(&browser, cx);
    playing_in_background(cx, &browser, 2, |_| None);
    let card = browser.bounds(cx, "sidebar-player").expect("card");
    hover(&browser, cx, card.center());
    assert!(stays_open(&browser, cx), "hover opens the stack");
    let order = primary(&browser);
    browser.click(cx, "sidebar-player-stack-0");
    assert_eq!(primary(&browser)[0], order[1], "a click still promotes");
    hover(
        &browser,
        cx,
        gpui::point(card.right() + gpui::px(400.0), card.top()),
    );
    assert!(
        browser.bounds(cx, "sidebar-player-stack-0").is_none(),
        "a click never leaves the stack held open by focus"
    );
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn every_session_can_be_reached_from_the_open_card(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    let tabs = playing_in_background(cx, &browser, MAX_STACK + 2, |_| None);
    let card = browser.bounds(cx, "sidebar-player").expect("card");
    hover(&browser, cx, card.center());
    let mut led = vec![primary(&browser)[0].clone()];
    for _ in 1..tabs.len() {
        browser.click(cx, "sidebar-player-stack-0");
        browser.redraw(cx);
        led.push(primary(&browser)[0].clone());
    }
    led.sort();
    led.dedup();
    assert_eq!(
        led.len(),
        tabs.len(),
        "stepping through the stack reaches every session, not just the first few"
    );
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn closing_the_other_tab_takes_its_stack_row_away(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    let tabs = playing_in_background(cx, &browser, 2, |_| None);
    let card = browser.bounds(cx, "sidebar-player").expect("card");
    hover(&browser, cx, card.center());
    assert!(browser.bounds(cx, "sidebar-player-stack-0").is_some());
    let lead = primary(&browser)[0].clone();
    let other = tabs.iter().find(|tab| **tab != lead).expect("two").clone();
    browser.act(
        cx,
        Action::CloseTabs {
            tabs: vec![other],
            last_closes_window: false,
        },
    );
    browser.redraw(cx);
    assert!(browser.bounds(cx, "sidebar-player-stack-0").is_none());
    let group = browser.bounds(cx, "sidebar-player-group").expect("group");
    assert_eq!(group, browser.bounds(cx, "sidebar-player").expect("card"));
    assert_eq!(primary(&browser), vec![lead.clone()]);
    browser.act(
        cx,
        Action::CloseTabs {
            tabs: vec![lead],
            last_closes_window: false,
        },
    );
    browser.redraw(cx);
    assert!(browser.bounds(cx, "sidebar-player-group").is_none());
    crate::sidebar::motion_clock::run_freely();
}

fn art_side_in(
    browser: &Browser,
    cx: &mut TestAppContext,
    area: Bounds<Pixels>,
    side: f32,
) -> Option<f32> {
    cx.update_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let area = area.scale(scale);
        window
            .painted_quads()
            .iter()
            .filter(|quad| area.contains(&quad.bounds.center()))
            .map(|quad| quad.bounds.size.width.0 / scale)
            .find(|width| (width - side).abs() < 2.0)
    })
    .expect("open")
}

fn held_art_side(
    browser: &Browser,
    cx: &mut TestAppContext,
    target: &'static str,
    side: f32,
) -> (f32, f32) {
    let area = browser.bounds(cx, target).expect(target);
    let rest = art_side_in(browser, cx, area, side).expect("the artwork paints");
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(area.center(), None, gpui::Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_down(
        area.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
    let held = art_side_in(browser, cx, area, side).expect("the held artwork paints");
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_up(
        area.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
    browser.redraw(cx);
    (rest, held)
}

#[gpui::test]
fn under_reduce_motion_a_pressed_stack_row_keeps_its_size(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    playing_in_background(cx, &browser, 2, |_| None);
    let card = browser.bounds(cx, "sidebar-player").expect("card");
    hover(&browser, cx, card.center());
    let (rest, held) = held_art_side(&browser, cx, "sidebar-player-stack-0", STACK_ART_TILE);
    assert!(
        held < rest - 0.2,
        "with motion on, a held stack row shrinks: {rest} -> {held}"
    );

    cx.update(|cx| cx.set_reduce_motion(true));
    browser.redraw(cx);
    let (rest, held) = held_art_side(&browser, cx, "sidebar-player-stack-0", STACK_ART_TILE);
    assert!(
        (held - rest).abs() < 0.05,
        "under Reduce Motion a held stack row keeps its size: {rest} -> {held}"
    );
    cx.update(|cx| cx.set_reduce_motion(false));
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn the_card_and_stack_show_media_artwork_and_fall_back_to_the_site_icon_without_it(
    cx: &mut TestAppContext,
) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    let address = |n: usize| format!("https://i.ytimg.com/vi/{n}/hqdefault.jpg");
    let tabs = playing_in_background(cx, &browser, 2, |n| Some(address(n)));
    let order = primary(&browser);
    let follower = tabs
        .iter()
        .position(|tab| *tab == order[1])
        .expect("the following session");
    let art = address(follower);
    let card = browser.bounds(cx, "sidebar-player").expect("card");
    hover(&browser, cx, card.center());
    let card_art = browser.bounds(cx, "sidebar-player-art").expect("card art");
    let row = browser.bounds(cx, "sidebar-player-stack-0").expect("row");
    assert!(
        !painted_at(&browser, cx, card_art, CARD_ART),
        "artwork not loaded yet: the card shows the site's icon, not an image"
    );
    assert!(!painted_at(&browser, cx, row, STACK_ART_TILE));

    browser.host.set_favicon_image(
        &art,
        crate::primitives::favicon::favicon_from_rgba(image::RgbaImage::from_pixel(
            64,
            36,
            image::Rgba([255, 0, 0, 255]),
        )),
    );
    browser.redraw(cx);
    assert!(
        !painted_at(&browser, cx, row, STACK_ART_TILE),
        "artwork never comes from the favicon cache, which rasters to icon size"
    );

    browser.host.set_media_artwork(&art, png([20, 40, 200]));
    browser.redraw(cx);
    assert!(
        painted_at(&browser, cx, row, STACK_ART_TILE),
        "the row shows its session's artwork"
    );
    assert!(
        !painted_at(&browser, cx, card_art, CARD_ART),
        "a session whose artwork hasn't loaded keeps its site icon"
    );

    browser.click(cx, "sidebar-player-stack-0");
    browser.redraw(cx);
    hover(
        &browser,
        cx,
        gpui::point(card.right() + gpui::px(400.0), card.top()),
    );
    let card_art = browser.bounds(cx, "sidebar-player-art").expect("card art");
    assert!(
        near(width(card_art), CARD_ART) && near(height(card_art), CARD_ART),
        "the card's artwork tile is {CARD_ART}pt square"
    );
    assert!(
        painted_at(&browser, cx, card_art, CARD_ART),
        "promoted, the artwork moves into the card"
    );
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn dark_classic_and_across_profiles_still_show_every_session(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new()
                .set("appearance", "dark")
                .set("playingNowAcrossProfiles", true),
            from_sync: false,
        },
    );
    let tabs = playing_in_background(cx, &browser, 2, |_| None);
    browser.act(
        cx,
        Action::CreateProfile {
            name: "Work".into(),
            color: Some(ardia_theme::ProfileColor::Green),
            icon: None,
        },
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
    let card = browser.bounds(cx, "sidebar-player").expect("card");
    hover(&browser, cx, card.center());
    let order = primary(&browser);
    assert_eq!(order.len(), tabs.len());
    browser.click(cx, "sidebar-player-stack-0");
    assert_eq!(primary(&browser)[0], order[1]);
    crate::sidebar::motion_clock::run_freely();
}

fn voiced(volume: f64) -> NowPlaying {
    NowPlaying {
        volume: Some(volume),
        ..titled("Song", "Band", None)
    }
}

fn volumes_sent(browser: &Browser, tab: &TabId) -> Vec<f64> {
    browser
        .host
        .calls()
        .iter()
        .filter_map(|call| match call {
            HostCall::MediaAction {
                tab: at,
                action: crate::media::session::MediaAction::SetVolume(level),
            } if at == tab => Some(*level),
            _ => None,
        })
        .collect()
}

fn tab_muted(browser: &Browser, tab: &TabId) -> bool {
    browser
        .state()
        .tab(tab.as_str())
        .is_some_and(|t| ardia_state::mute::silenced(&browser.state(), t))
}

fn filled(browser: &Browser, cx: &mut TestAppContext) -> f32 {
    let track = browser
        .bounds(cx, "sidebar-player-volume-track")
        .expect("track");
    let fill = browser
        .bounds(cx, "sidebar-player-volume-fill")
        .map_or(0.0, width);
    fill / width(track)
}

fn at_level(track: Bounds<Pixels>, level: f32) -> gpui::Point<Pixels> {
    gpui::point(track.left() + track.size.width * level, track.center().y)
}

fn volume_pill(browser: &Browser, cx: &mut TestAppContext) -> Bounds<Pixels> {
    browser
        .bounds(cx, "sidebar-player-volume-pill")
        .expect("the volume pill")
}

fn open_volume(browser: &Browser, cx: &mut TestAppContext) {
    let speaker = volume_pill(browser, cx);
    let at = gpui::point(speaker.left() + gpui::px(12.0), speaker.center().y);
    hover(browser, cx, at);
}

#[gpui::test]
fn the_card_drags_the_page_volume_live_and_zero_mutes_then_unmute_restores(
    cx: &mut TestAppContext,
) {
    crate::sidebar::motion_clock::step_by_hand();
    let sharing = super::page_chrome_counts::sharing_on("player-volume");
    let browser = Browser::open(cx);
    let tab = playing_in_background(cx, &browser, 1, |_| None).remove(0);
    browser
        .host
        .set_now_playing(&tab, Some(voiced(0.8)), now_ms());
    browser.redraw(cx);
    let rest = browser.bounds(cx, "sidebar-player").expect("card");
    hover(&browser, cx, rest.center());
    open_volume(&browser, cx);

    let card = browser.bounds(cx, "sidebar-player").expect("card");
    let slider = browser.bounds(cx, "sidebar-player-volume").expect("slider");
    assert_eq!(card, rest, "the volume opens inside the card");
    assert!(slider.top() >= card.top() && slider.bottom() <= card.bottom());
    assert!(
        (filled(&browser, cx) - 0.8).abs() < 0.02,
        "the slider shows the page's volume"
    );

    let track = browser
        .bounds(cx, "sidebar-player-volume-track")
        .expect("track");
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(
        at_level(track, 0.4),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
    visual.simulate_mouse_move(
        at_level(track, 0.25),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
    assert_eq!(volumes_sent(&browser, &tab), vec![0.4, 0.25]);
    assert!((filled(&browser, cx) - 0.25).abs() < 0.02);
    assert!(!tab_muted(&browser, &tab));

    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    let past_left = gpui::point(track.left() - gpui::px(4.0), track.center().y);
    visual.simulate_mouse_move(past_left, gpui::MouseButton::Left, gpui::Modifiers::none());
    visual.run_until_parked();
    assert!(tab_muted(&browser, &tab), "reaching 0 mutes the tab");
    assert_eq!(
        volumes_sent(&browser, &tab),
        vec![0.4, 0.25],
        "0 is never sent to the page"
    );
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_up(past_left, gpui::MouseButton::Left, gpui::Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    assert_eq!(
        volumes_sent(&browser, &tab),
        vec![0.4, 0.25, 0.8],
        "letting go at 0 puts back the level the drag started from"
    );
    assert!(tab_muted(&browser, &tab));
    assert!(filled(&browser, cx) < 0.02, "muted shows an empty slider");

    let mute = format!(
        "sidebar-player:{}:{}:mute",
        browser.window.as_str(),
        profile(&browser)
    );
    browser.click(cx, leaked(mute));
    browser.redraw(cx);
    assert!(!tab_muted(&browser, &tab));
    assert!(
        (filled(&browser, cx) - 0.8).abs() < 0.02,
        "unmuting brings back the level before the drag"
    );

    let taken = super::page_chrome_counts::taken(&sharing);
    assert_eq!(taken("sidebar_player_volume_changes"), 1);
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn a_page_volume_change_moves_the_slider_and_dragging_up_from_muted_unmutes(
    cx: &mut TestAppContext,
) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    let tab = playing_in_background(cx, &browser, 1, |_| None).remove(0);
    browser
        .host
        .set_now_playing(&tab, Some(voiced(0.8)), now_ms());
    let rest = browser.bounds(cx, "sidebar-player").expect("card");
    hover(&browser, cx, rest.center());
    open_volume(&browser, cx);
    assert!((filled(&browser, cx) - 0.8).abs() < 0.02);

    browser
        .host
        .set_now_playing(&tab, Some(voiced(0.3)), now_ms());
    browser.redraw(cx);
    assert!(
        (filled(&browser, cx) - 0.3).abs() < 0.02,
        "the page's own volume change reaches the slider"
    );

    browser.act(
        cx,
        Action::SetMuted {
            tab: tab.clone(),
            muted: true,
        },
    );
    browser.redraw(cx);
    assert!(filled(&browser, cx) < 0.02);
    let track = browser
        .bounds(cx, "sidebar-player-volume-track")
        .expect("track");
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(
        at_level(track, 0.6),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
    visual.simulate_mouse_up(
        at_level(track, 0.6),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
    browser.redraw(cx);
    assert!(!tab_muted(&browser, &tab), "a level above 0 unmutes");
    assert_eq!(volumes_sent(&browser, &tab), vec![0.6]);
    assert!((filled(&browser, cx) - 0.6).abs() < 0.02);
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn the_keyboard_reaches_the_volume_slider_which_holds_it_open_and_steps_it(
    cx: &mut TestAppContext,
) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    let tab = playing_in_background(cx, &browser, 1, |_| None).remove(0);
    browser
        .host
        .set_now_playing(&tab, Some(voiced(0.5)), now_ms());
    browser.redraw(cx);
    browser
        .handle
        .update(cx, |view, window, cx| window.focus(&view.focus, cx))
        .expect("the window is open");
    cx.run_until_parked();
    assert!(
        tab_to(&browser, cx, "sidebar-player-volume"),
        "focus order reaches the volume slider"
    );
    wait_past_collapse(&browser, cx);
    assert_eq!(
        crate::media::volume::pill_openness(
            &player_key(&browser),
            &tab,
            crate::sidebar::motion_clock::now()
        ),
        1.0,
        "a focused slider opens and stays open"
    );

    press(&browser, cx, "right");
    press(&browser, cx, "up");
    press(&browser, cx, "left");
    assert_eq!(volumes_sent(&browser, &tab), vec![0.55, 0.6, 0.55]);
    press(&browser, cx, "home");
    assert!(tab_muted(&browser, &tab), "Home mutes");
    assert_eq!(
        volumes_sent(&browser, &tab),
        vec![0.55, 0.6, 0.55],
        "the page keeps its last level to come back to"
    );
    browser.redraw(cx);
    press(&browser, cx, "right");
    assert!(!tab_muted(&browser, &tab), "a step up from muted unmutes");
    assert_eq!(
        volumes_sent(&browser, &tab),
        vec![0.55, 0.6, 0.55],
        "unmuting by key brings back the level the page kept"
    );
    browser.redraw(cx);
    assert!((filled(&browser, cx) - 0.55).abs() < 0.02);
    press(&browser, cx, "end");
    assert_eq!(volumes_sent(&browser, &tab).last(), Some(&1.0));
    browser.redraw(cx);
    assert!((filled(&browser, cx) - 1.0).abs() < 0.02);
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn a_drag_to_zero_let_go_outside_the_window_still_keeps_the_level_to_come_back_to(
    cx: &mut TestAppContext,
) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    let tab = playing_in_background(cx, &browser, 1, |_| None).remove(0);
    browser
        .host
        .set_now_playing(&tab, Some(voiced(0.7)), now_ms());
    let rest = browser.bounds(cx, "sidebar-player").expect("card");
    hover(&browser, cx, rest.center());
    open_volume(&browser, cx);
    let track = browser
        .bounds(cx, "sidebar-player-volume-track")
        .expect("track");
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(
        at_level(track, 0.5),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
    let past_left = gpui::point(track.left() - gpui::px(4.0), track.center().y);
    visual.simulate_mouse_move(past_left, gpui::MouseButton::Left, gpui::Modifiers::none());
    visual.run_until_parked();
    assert!(tab_muted(&browser, &tab));
    visual.simulate_mouse_move(past_left, None, gpui::Modifiers::none());
    visual.run_until_parked();
    assert_eq!(
        volumes_sent(&browser, &tab),
        vec![0.5, 0.7],
        "a release the window never saw still puts back the drag-start level"
    );
    assert!(tab_muted(&browser, &tab));
    browser.redraw(cx);
    assert!(
        !crate::media::volume::volume_dragging(&format!(
            "sidebar-player:{}:{}",
            browser.window.as_str(),
            profile(&browser)
        )),
        "the drag is over"
    );
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn a_shared_card_that_goes_away_mid_drag_drops_the_drag(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new()
                .set("playingNowAcrossProfiles", true),
            from_sync: false,
        },
    );
    let tab = playing_in_background(cx, &browser, 1, |_| None).remove(0);
    browser.act(
        cx,
        Action::CreateProfile {
            name: "Work".into(),
            color: Some(ardia_theme::ProfileColor::Green),
            icon: None,
        },
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
    browser
        .host
        .set_now_playing(&tab, Some(voiced(0.6)), now_ms());
    let rest = browser.bounds(cx, "sidebar-player").expect("card");
    hover(&browser, cx, rest.center());
    open_volume(&browser, cx);
    let track = browser
        .bounds(cx, "sidebar-player-volume-track")
        .expect("track");
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(
        at_level(track, 0.4),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
    let shared = format!("sidebar-player:{}", browser.window.as_str());
    assert!(crate::media::volume::volume_dragging(&shared));

    browser.host.set_now_playing(&tab, None, now_ms());
    browser.redraw(cx);
    assert!(browser.bounds(cx, "sidebar-player").is_none());
    assert!(
        !crate::media::volume::volume_dragging(&shared),
        "the drag ends with the card"
    );
    crate::sidebar::motion_clock::run_freely();
}

fn player_key(browser: &Browser) -> String {
    format!(
        "sidebar-player:{}:{}",
        browser.window.as_str(),
        profile(browser)
    )
}

fn step_frames(browser: &Browser, cx: &mut TestAppContext, frames: usize) {
    for _ in 0..frames {
        crate::sidebar::motion_clock::advance(Duration::from_millis(16));
        browser.redraw(cx);
    }
}

fn move_pointer(browser: &Browser, cx: &mut TestAppContext, at: gpui::Point<Pixels>) {
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(at, None, gpui::Modifiers::none());
    visual.run_until_parked();
}

fn roomy_player(browser: &Browser, cx: &mut TestAppContext, report: NowPlaying) -> TabId {
    set_sidebar_width(browser, cx, ROOMY_SIDEBAR);
    let tab = playing_in_background(cx, browser, 1, |_| None).remove(0);
    browser.host.set_now_playing(&tab, Some(report), now_ms());
    browser.redraw(cx);
    tab
}

fn off_the_pill(card: Bounds<Pixels>) -> gpui::Point<Pixels> {
    gpui::point(card.center().x, card.bottom() - gpui::px(3.0))
}

#[gpui::test]
fn the_cards_speaker_grows_into_a_volume_slider_over_the_skips_and_folds_back(
    cx: &mut TestAppContext,
) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = roomy_player(&browser, cx, voiced(0.5));
    let rest = browser.bounds(cx, "sidebar-player").expect("card");
    hover(&browser, cx, rest.center());
    let card = browser.bounds(cx, "sidebar-player").expect("card");
    assert_eq!(card, rest, "the card never changes size");
    let key = player_key(&browser);
    let back = leaked(format!("{key}:back"));
    let back_at = browser.bounds(cx, back).expect("back");
    let speaker = volume_pill(&browser, cx);
    assert!(near(width(speaker), ROOMY_BUTTON), "a lone speaker at rest");
    assert_eq!(
        crate::media::volume::pill_openness(&key, &tab, crate::sidebar::motion_clock::now()),
        0.0
    );

    move_pointer(&browser, cx, speaker.center());
    step_frames(&browser, cx, 4);
    let midway = width(volume_pill(&browser, cx));
    step_frames(&browser, cx, 12);
    let open = volume_pill(&browser, cx);
    assert!(
        midway > ROOMY_BUTTON && midway < width(open),
        "the pill grows over frames: {midway} then {}",
        width(open)
    );
    assert!(
        open.right() <= card.right(),
        "the pill stays inside the card"
    );
    assert!(
        open.right() > back_at.right(),
        "the slider takes the skips' place"
    );
    let track = browser
        .bounds(cx, "sidebar-player-volume-track")
        .expect("track");
    assert!(width(track) > 40.0, "the slider shows in the pill");
    assert!(track.right() <= open.right());
    assert_eq!(
        browser.bounds(cx, back),
        Some(back_at),
        "the skips never move under the slider"
    );
    assert!(
        (filled(&browser, cx) - 0.5).abs() < 0.02,
        "the slider shows the page's volume"
    );

    move_pointer(&browser, cx, off_the_pill(card));
    step_frames(&browser, cx, 3);
    let closing = width(volume_pill(&browser, cx));
    assert!(
        closing < width(open) && closing > ROOMY_BUTTON,
        "it folds back smoothly"
    );
    step_frames(&browser, cx, 12);
    assert!(
        near(width(volume_pill(&browser, cx)), ROOMY_BUTTON),
        "back to the speaker"
    );
}

#[gpui::test]
fn dragging_the_slider_keeps_it_open_past_its_edge_and_the_speaker_mutes_in_place(
    cx: &mut TestAppContext,
) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = roomy_player(&browser, cx, voiced(0.5));
    let rest = browser.bounds(cx, "sidebar-player").expect("card");
    hover(&browser, cx, rest.center());
    open_volume(&browser, cx);
    let open = volume_pill(&browser, cx);
    let track = browser
        .bounds(cx, "sidebar-player-volume-track")
        .expect("track");

    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(
        at_level(track, 0.3),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
    let above = gpui::point(at_level(track, 0.7).x, open.top() - gpui::px(14.0));
    visual.simulate_mouse_move(above, gpui::MouseButton::Left, gpui::Modifiers::none());
    visual.run_until_parked();
    step_frames(&browser, cx, 16);
    assert_eq!(volumes_sent(&browser, &tab), vec![0.3, 0.7]);
    assert!(
        near(width(volume_pill(&browser, cx)), width(open)),
        "a drag holds the slider open off its edge"
    );
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_up(above, gpui::MouseButton::Left, gpui::Modifiers::none());
    visual.run_until_parked();
    step_frames(&browser, cx, 16);
    assert!(
        near(width(volume_pill(&browser, cx)), ROOMY_BUTTON),
        "letting go off the slider folds it"
    );

    open_volume(&browser, cx);
    let key = player_key(&browser);
    let mute = leaked(format!("{key}:mute"));
    browser.click(cx, mute);
    assert!(
        tab_muted(&browser, &tab),
        "the speaker mutes while the slider is open"
    );
    step_frames(&browser, cx, 4);
    assert!(
        near(width(volume_pill(&browser, cx)), width(open)),
        "and the slider stays"
    );
    assert!(filled(&browser, cx) < 0.02);
    browser.click(cx, mute);
    assert!(!tab_muted(&browser, &tab), "a second press unmutes");
    assert!(
        !volumes_sent(&browser, &tab).contains(&0.0),
        "muting never sends 0 to the page"
    );
}

#[gpui::test]
fn each_sessions_pill_opens_alone_and_a_closed_tab_drops_its_pill(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    set_sidebar_width(&browser, cx, ROOMY_SIDEBAR);
    let tabs = playing_in_background(cx, &browser, 2, |_| None);
    for tab in &tabs {
        browser
            .host
            .set_now_playing(tab, Some(voiced(0.5)), now_ms());
    }
    browser.redraw(cx);
    let key = player_key(&browser);
    let lead = primary(&browser)[0].clone();
    let other = tabs.iter().find(|tab| **tab != lead).expect("two").clone();
    let rest = browser.bounds(cx, "sidebar-player").expect("card");
    hover(&browser, cx, rest.center());
    open_volume(&browser, cx);
    let now = crate::sidebar::motion_clock::now;
    assert_eq!(crate::media::volume::pill_openness(&key, &lead, now()), 1.0);
    assert_eq!(
        crate::media::volume::pill_openness(&key, &other, now()),
        0.0,
        "the other session's pill stays shut"
    );

    browser.click(cx, "sidebar-player-stack-0");
    step_frames(&browser, cx, 2);
    assert_eq!(primary(&browser)[0], other, "the row's session leads");
    let leaving = crate::media::volume::pill_openness(&key, &lead, now());
    assert!(
        !crate::media::volume::pill_motion(&key, &lead).hovered(),
        "the old lead lets go of its hover"
    );
    assert!(leaving < 1.0, "the old pill folds");
    assert_eq!(
        crate::media::volume::pill_openness(&key, &other, now()),
        0.0,
        "the new lead opens shut, with nothing carried over"
    );
    step_frames(&browser, cx, 16);
    assert_eq!(crate::media::volume::pill_openness(&key, &lead, now()), 0.0);
    assert!(near(width(volume_pill(&browser, cx)), ROOMY_BUTTON));

    open_volume(&browser, cx);
    assert_eq!(
        crate::media::volume::pill_openness(&key, &other, now()),
        1.0
    );
    assert_eq!(crate::media::volume::pill_openness(&key, &lead, now()), 0.0);
    assert_eq!(crate::media::volume::kept_pills(&key), 2);

    browser.act(
        cx,
        Action::CloseTabs {
            tabs: vec![lead],
            last_closes_window: false,
        },
    );
    step_frames(&browser, cx, 2);
    assert_eq!(
        crate::media::volume::kept_pills(&key),
        1,
        "a closed tab's pill state goes with it"
    );
    browser.host.set_now_playing(&other, None, now_ms());
    step_frames(&browser, cx, 2);
    assert_eq!(crate::media::volume::kept_pills(&key), 0);
}

#[gpui::test]
fn a_pointer_arriving_where_the_hidden_speaker_sits_never_opens_the_slider(
    cx: &mut TestAppContext,
) {
    let _clock = super::support::SteppedClock::start();
    let sharing = super::page_chrome_counts::sharing_on("pill-rest");
    let browser = Browser::open(cx);
    let tab = roomy_player(&browser, cx, voiced(0.5));
    let hidden = volume_pill(&browser, cx);
    let card = browser.bounds(cx, "sidebar-player").expect("card");
    assert!(
        hidden.top() >= card.top() && hidden.bottom() <= card.bottom(),
        "the resting speaker sits inside the card"
    );
    hover(&browser, cx, hidden.center());
    step_frames(&browser, cx, 20);
    let key = player_key(&browser);
    assert_eq!(
        crate::media::volume::pill_openness(&key, &tab, crate::sidebar::motion_clock::now()),
        0.0,
        "a hover that began on the resting card never opens the slider"
    );
    assert!(near(width(volume_pill(&browser, cx)), ROOMY_BUTTON));
    let taken = super::page_chrome_counts::taken(&sharing);
    assert_eq!(taken("media_volume_pill_opens"), 0);
    open_volume(&browser, cx);
    let taken = super::page_chrome_counts::taken(&sharing);
    assert_eq!(
        taken("media_volume_pill_opens"),
        1,
        "a real hover counts once"
    );
}

#[gpui::test]
fn a_skip_takes_presses_again_as_soon_as_the_slider_folds_off_it(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = roomy_player(&browser, cx, voiced(0.5));
    let rest = browser.bounds(cx, "sidebar-player").expect("card");
    hover(&browser, cx, rest.center());
    open_volume(&browser, cx);
    let key = player_key(&browser);
    let back = browser
        .bounds(cx, leaked(format!("{key}:back")))
        .expect("back");
    move_pointer(&browser, cx, off_the_pill(rest));
    let mut frames = 0;
    while volume_pill(&browser, cx).right() > back.left() {
        step_frames(&browser, cx, 1);
        frames += 1;
        assert!(frames < 20, "the slider folds off skip back");
    }
    assert!(
        crate::media::volume::pill_openness(&key, &tab, crate::sidebar::motion_clock::now()) > 0.0,
        "still folding"
    );
    browser.click_at(cx, back.center());
    assert!(
        browser.host.calls().iter().any(|call| matches!(
            call,
            HostCall::MediaAction {
                action: crate::media::session::MediaAction::Back,
                ..
            }
        )),
        "an uncovered skip works while the slider is still folding"
    );
}

#[gpui::test]
fn a_keyboard_opened_slider_leaves_the_transport_enabled_for_assistive_tech(
    cx: &mut TestAppContext,
) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = roomy_player(&browser, cx, voiced(0.5));
    browser
        .handle
        .update(cx, |view, window, cx| window.focus(&view.focus, cx))
        .expect("the window is open");
    cx.run_until_parked();
    assert!(tab_to(&browser, cx, "sidebar-player-volume"));
    step_frames(&browser, cx, 40);
    let key = player_key(&browser);
    assert_eq!(
        crate::media::volume::pill_openness(&key, &tab, crate::sidebar::motion_clock::now()),
        1.0,
        "focus opens the slider"
    );
    assert!(
        !crate::media::volume::pill_held(&key, &tab),
        "only a pointer on the slider or a drag holds the skips"
    );
    let nodes = super::a11y_scenes::tree(cx, browser.handle.into());
    for label in ["Pause", "Skip back 15 seconds", "Skip ahead 15 seconds"] {
        assert!(
            nodes.iter().any(|node| node.label == label && node.presses),
            "{label} stays pressable for assistive tech while the slider has focus"
        );
    }
}

fn pip_video() -> NowPlaying {
    NowPlaying::sanitized(&serde_json::json!({
        "title": "Astra 6.3",
        "artist": "Nerd Snipe",
        "playbackState": "playing",
        "position": 3935.0,
        "duration": 4540.0,
        "playbackRate": 1.0,
        "timestamp": now_ms(),
        "hasVideo": true,
        "volume": 0.7,
        "actions": ["play", "pause"],
        "controllable": true,
    }))
    .expect("a video report")
}

fn pip_calls(browser: &Browser, tab: &TabId) -> usize {
    browser
        .host
        .calls()
        .iter()
        .filter(|call| matches!(call, HostCall::Pip(at) if at == tab))
        .count()
}

#[gpui::test]
fn every_sidebar_width_fits_its_controls_and_exit_pip_inside_the_card_without_overlap(
    cx: &mut TestAppContext,
) {
    for (sidebar_width, expected) in [
        (
            ardia_theme::layout::SIDEBAR_MIN_WIDTH,
            &["play", "pip", "close"][..],
        ),
        (
            ardia_theme::layout::DEFAULT_SIDEBAR_WIDTH,
            &["back", "play", "ahead", "pip", "close"][..],
        ),
        (ROOMY_SIDEBAR, &["back", "ahead", "pip", "close"][..]),
    ] {
        let _clock = super::support::SteppedClock::start();
        let browser = Browser::open(cx);
        set_sidebar_width(&browser, cx, sidebar_width);
        let tab = playing_in_background(cx, &browser, 1, |_| None).remove(0);
        browser
            .host
            .set_now_playing(&tab, Some(pip_video()), now_ms());
        browser.host.set_media_pip_open(&tab, true);
        browser.redraw(cx);
        let rest = browser.bounds(cx, "sidebar-player").expect("card");
        hover(&browser, cx, rest.center());
        let card = browser.bounds(cx, "sidebar-player").expect("card");
        assert_eq!(
            card, rest,
            "width {sidebar_width}: hover keeps the card's size"
        );
        let key = player_key(&browser);
        let mut row = vec![volume_pill(&browser, cx)];
        for name in ["back", "play", "ahead", "pip", "close"] {
            let found = browser.bounds(cx, leaked(format!("{key}:{name}")));
            assert_eq!(
                found.is_some(),
                expected.contains(&name),
                "width {sidebar_width}: {name}"
            );
            row.extend(found);
        }
        row.push(
            browser
                .bounds(cx, leaked(format!("{key}:speed")))
                .expect("speed"),
        );
        for pair in row.windows(2) {
            assert!(
                pair[0].right() <= pair[1].left() + gpui::px(0.5),
                "width {sidebar_width}: {:?} overlaps {:?}",
                pair[0],
                pair[1]
            );
        }
        if !expected.contains(&"play") {
            let art = browser.bounds(cx, "sidebar-player-art").expect("art");
            assert!(art.right() <= row[0].left(), "width {sidebar_width}");
        }
        assert!(row[0].left() >= card.left() + gpui::px(6.0));
        assert!(row[row.len() - 1].right() <= card.right() - gpui::px(6.0));
        assert!(
            row.iter()
                .all(|at| at.top() >= card.top() && at.bottom() <= card.bottom())
        );
        let (_, exit) = crate::media::mini_player::pip_control(true);
        let nodes = super::a11y_scenes::tree(cx, browser.handle.into());
        assert!(
            nodes.iter().any(|node| node.label == exit && node.presses),
            "width {sidebar_width}: Exit PiP stays pressable"
        );
        let pip = browser
            .bounds(cx, leaked(format!("{key}:pip")))
            .expect("Exit PiP");
        let before = pip_calls(&browser, &tab);
        browser.click_at(cx, pip.center());
        assert_eq!(
            pip_calls(&browser, &tab),
            before + 1,
            "width {sidebar_width}: clicking Exit PiP toggles it"
        );
    }
}

fn toggles_sent(browser: &Browser, tab: &TabId) -> usize {
    browser
        .host
        .calls()
        .iter()
        .filter(|call| {
            matches!(
                call,
                HostCall::MediaAction {
                    tab: at,
                    action: crate::media::session::MediaAction::Toggle,
                } if at == tab
            )
        })
        .count()
}

fn card_control(browser: &Browser, name: &str) -> &'static str {
    leaked(format!("{}:{name}", player_key(browser)))
}

#[gpui::test]
fn the_keyboard_reaches_the_card_controls_in_order_and_enter_or_space_presses_them(
    cx: &mut TestAppContext,
) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = roomy_player(&browser, cx, pip_video());
    browser
        .handle
        .update(cx, |view, window, cx| window.focus(&view.focus, cx))
        .expect("the window is open");
    cx.run_until_parked();
    assert!(tab_to(&browser, cx, "sidebar-player-volume"));
    wait_past_collapse(&browser, cx);
    for target in [
        card_control(&browser, "back"),
        card_control(&browser, "ahead"),
        card_control(&browser, "pip"),
        card_control(&browser, "close"),
        card_control(&browser, "speed"),
    ] {
        tab_once(&browser, cx);
        assert!(ring_on(&browser, cx, target), "Tab reaches {target}");
        wait_past_collapse(&browser, cx);
    }
    for target in [
        card_control(&browser, "close"),
        card_control(&browser, "pip"),
        card_control(&browser, "ahead"),
        card_control(&browser, "back"),
        "sidebar-player-volume",
        "sidebar-player-art",
    ] {
        browser
            .handle
            .update(cx, |_, window, cx| window.focus_prev(cx))
            .expect("open");
        cx.run_until_parked();
        assert!(ring_on(&browser, cx, target), "Shift-Tab reaches {target}");
        wait_past_collapse(&browser, cx);
    }
    press(&browser, cx, "enter");
    assert_eq!(
        toggles_sent(&browser, &tab),
        1,
        "Enter on the artwork toggles"
    );
    press(&browser, cx, "space");
    assert_eq!(
        toggles_sent(&browser, &tab),
        2,
        "Space on the artwork toggles"
    );

    for _ in 0..4 {
        tab_once(&browser, cx);
    }
    assert!(ring_on(&browser, cx, card_control(&browser, "pip")));
    press(&browser, cx, "enter");
    assert_eq!(pip_calls(&browser, &tab), 1);
    tab_once(&browser, cx);
    assert!(ring_on(&browser, cx, card_control(&browser, "close")));
    wait_past_collapse(&browser, cx);
    press(&browser, cx, "enter");
    assert!(
        browser
            .host
            .calls()
            .iter()
            .any(|call| matches!(call, HostCall::DismissPlayer(at) if *at == tab)),
        "Enter on close dismisses the player"
    );
}

#[gpui::test]
fn the_keyboard_takes_the_card_back_to_its_tab(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = playing_in_background(cx, &browser, 1, |_| None).remove(0);
    browser
        .handle
        .update(cx, |view, window, cx| window.focus(&view.focus, cx))
        .expect("the window is open");
    cx.run_until_parked();
    assert!(
        tab_to(&browser, cx, "sidebar-player-row"),
        "focus order reaches the resting card"
    );
    press(&browser, cx, "enter");
    assert_eq!(
        browser.active(),
        tab,
        "Enter on the card goes back to its tab"
    );
}

#[gpui::test]
fn a_pointer_press_on_a_card_control_never_shows_the_focus_ring(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = playing_in_background(cx, &browser, 1, |_| None).remove(0);
    let card = browser.bounds(cx, "sidebar-player").expect("card");
    hover(&browser, cx, card.center());
    browser.click(cx, "sidebar-player-art");
    assert_eq!(toggles_sent(&browser, &tab), 1);
    browser.click(cx, card_control(&browser, "mute"));
    assert!(tab_muted(&browser, &tab));
    assert!(
        browser.bounds(cx, "focus-ring").is_none(),
        "pointer presses never draw the keyboard focus ring"
    );
    browser.click_at(
        cx,
        gpui::point(card.left() + gpui::px(3.0), card.top() + gpui::px(3.0)),
    );
    assert_eq!(
        browser.active(),
        tab,
        "the card's own surface goes back to its tab"
    );
}
