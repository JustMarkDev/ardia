use std::sync::Arc;
use std::time::Duration;

use ardia_state::{Action, ProfileId, TabId};
use gpui::{Bounds, Pixels, TestAppContext};

use super::support::leak;
use super::support::{InWindow, MacGlass};
use crate::UiHost;
use crate::media::mini_player::now_ms;
use crate::media::session::NowPlaying;
use crate::media::sidebar_player::{
    CHIP, CHIP_GAP, EXPANDED_HEIGHT, MAX_STACK, MIN_PILL, ROW_HEIGHT, STACK_GAP, STACK_ROW,
    Siblings,
};
use crate::mock::HostCall;
use crate::scale::points;
use crate::tests::support::Browser;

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
    browser.profile()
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
    browser.activate_tab(cx, &first);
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

const ART_TILE: f32 = 28.0;

fn painted_at(browser: &Browser, cx: &mut TestAppContext, bounds: Bounds<Pixels>) -> bool {
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let at = bounds.center().scale(scale);
        window
            .rendered_scene()
            .flatten_groups()
            .polychrome_sprites
            .iter()
            .any(|sprite| {
                sprite.bounds.contains(&at)
                    && (sprite.bounds.size.width.0 / scale - ART_TILE).abs() < 1.0
            })
    })
}

#[gpui::test]
fn only_a_visible_moving_marquee_keeps_requesting_frames(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    let first = browser.active();
    let tab = browser.new_tab(cx, "https://media.example.com/play");
    let long = "A very long media label ".repeat(8);
    let stream = |title, artist| NowPlaying {
        duration: None,
        ..titled(title, artist, None)
    };
    let requested_frame = |cx: &mut TestAppContext, ms| {
        let elapsed = Duration::from_millis(ms);
        crate::sidebar::motion_clock::advance(elapsed);
        cx.executor().advance_clock(elapsed);
        cx.run_until_parked();
        gpui::take_frame_request_sites()
            .iter()
            .any(|site| site.file().ends_with("marquee.rs"))
    };
    browser
        .host
        .set_now_playing(&tab, Some(stream("Song", &long)), now_ms());
    browser.activate_tab(cx, &first);
    browser.drawn(cx, "sidebar-player");
    gpui::take_frame_request_sites();
    assert!(!requested_frame(cx, 1600), "the artist is hidden at rest");
    browser
        .host
        .set_now_playing(&tab, Some(stream(&long, "Band")), now_ms());
    browser.redraw(cx);
    assert!(
        !requested_frame(cx, 1499),
        "the title starts with a stationary pause"
    );
    assert!(
        requested_frame(cx, 16),
        "the timer wakes the idle title when its pause ends"
    );
}

#[gpui::test]
fn one_session_keeps_the_single_full_width_pill(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    playing_in_background(cx, &browser, 1, |_| None);
    let group = browser.drawn(cx, "sidebar-player-group");
    let card = browser.drawn(cx, "sidebar-player");
    assert_eq!(group, card, "with one session the pill is the whole player");
    assert!(near(height(card), ROW_HEIGHT));
    assert!(browser.bounds(cx, "sidebar-player-chip-0").is_none());
    assert!(browser.bounds(cx, "sidebar-player-chips").is_none());
}

#[gpui::test]
fn a_second_session_rests_as_a_chip_beside_the_pill_and_a_click_swaps_them(
    cx: &mut TestAppContext,
) {
    let sharing = super::page_chrome_counts::sharing_on("player-switch");
    let browser = Browser::open(cx);
    let tabs = playing_in_background(cx, &browser, 2, |_| None);
    let order = primary(&browser);
    assert_eq!(order.len(), 2, "both sessions are known");
    assert!(tabs.iter().all(|tab| order.contains(tab)));
    let (older, newer) = (order[1].clone(), order[0].clone());

    let group = browser.drawn(cx, "sidebar-player-group");
    let card = browser.drawn(cx, "sidebar-player");
    let chip = browser.drawn(cx, "sidebar-player-chip-0");
    assert!(near(height(group), ROW_HEIGHT), "resting, it stays one row");
    assert!(near(width(chip), CHIP) && near(height(chip), CHIP));
    assert!(
        near(points(chip.left() - card.right()), CHIP_GAP),
        "the chip sits one gap right of the pill"
    );
    assert!(near(points(group.right() - chip.right()), 0.0));
    assert!(width(card) >= MIN_PILL - 0.5, "the pill is never crushed");
    assert!(near(points(card.bottom() - chip.bottom()), 0.0));

    browser.click(cx, "sidebar-player-chip-0");
    assert!(
        browser
            .host
            .calls()
            .iter()
            .any(|call| matches!(call, HostCall::ChooseSidebarPlayer(tab) if *tab == older)),
        "the chip asks for its own session"
    );
    assert_eq!(primary(&browser), vec![older.clone(), newer.clone()]);
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "sidebar-player-chip-0").is_some(),
        "the one it replaced takes the chip"
    );
    browser.activate_tab(cx, &browser.active());
    browser.redraw(cx);
    assert_eq!(
        primary(&browser)[0],
        older,
        "the choice holds through later updates"
    );

    browser.click(cx, "sidebar-player-row");
    assert_eq!(
        browser.active(),
        older,
        "the pill now goes to the chosen tab"
    );
    browser.redraw(cx);
    assert_eq!(primary(&browser), vec![newer]);
    assert!(browser.bounds(cx, "sidebar-player-chip-0").is_none());

    let taken = super::page_chrome_counts::taken(&sharing);
    assert_eq!(taken("sidebar_player_session_switches"), 1);
}

#[gpui::test]
fn hovering_unfolds_the_other_sessions_above_the_card_and_a_row_switches(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    let tabs = playing_in_background(cx, &browser, 2, |_| None);
    let rest = browser.drawn(cx, "sidebar-player");
    hover(&browser, cx, rest.center());

    let group = browser.drawn(cx, "sidebar-player-group");
    let card = browser.drawn(cx, "sidebar-player");
    let row = browser.drawn(cx, "sidebar-player-stack-0");
    assert!(near(height(card), EXPANDED_HEIGHT));
    assert!(
        near(width(card), width(group)),
        "open, the card takes the chips' room"
    );
    assert!(
        browser.bounds(cx, "sidebar-player-chip-0").is_none(),
        "the chip folds into the stack"
    );
    assert!(near(height(row), STACK_ROW));
    assert!(near(width(row), width(card)));
    assert!(near(points(card.top() - row.bottom()), STACK_GAP));
    assert!(near(height(group), EXPANDED_HEIGHT + STACK_ROW + STACK_GAP));
    assert!(near(points(group.bottom() - rest.bottom()), 0.0));

    let order = primary(&browser);
    assert_eq!(order.len(), tabs.len());
    browser.click(cx, "sidebar-player-stack-0");
    assert_eq!(primary(&browser), vec![order[1].clone(), order[0].clone()]);
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "sidebar-player-stack-0").is_some(),
        "the card stays open on the chosen session"
    );
    assert!(near(
        height(browser.bounds(cx, "sidebar-player").expect("card")),
        EXPANDED_HEIGHT
    ));
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn a_chip_hover_never_opens_the_card(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    playing_in_background(cx, &browser, 2, |_| None);
    let chip = browser.drawn(cx, "sidebar-player-chip-0");
    hover(&browser, cx, chip.center());
    let card = browser.drawn(cx, "sidebar-player");
    assert!(near(height(card), ROW_HEIGHT));
    assert!(browser.bounds(cx, "sidebar-player-stack-0").is_none());
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn many_sessions_cap_the_chips_and_the_stack(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    playing_in_background(cx, &browser, 5, |_| None);
    assert_eq!(primary(&browser).len(), 5);
    let group = browser.drawn(cx, "sidebar-player-group");
    let expected = Siblings::of(4, width(group));
    let shown = (0..4)
        .filter(|n| {
            browser
                .bounds(cx, leak(format!("sidebar-player-chip-{n}")))
                .is_some()
        })
        .count();
    assert_eq!(shown, expected.chips);
    assert_eq!(
        browser.bounds(cx, "sidebar-player-chip-more").is_some(),
        expected.overflow > 0
    );
    let card = browser.drawn(cx, "sidebar-player");
    assert!(width(card) >= MIN_PILL - 0.5);
    let chips = browser.bounds(cx, "sidebar-player-chips");
    if let Some(chips) = chips {
        assert!(
            chips.right() <= group.right() + gpui::px(0.5),
            "no clipping"
        );
        assert!(chips.left() > card.right());
    }

    if expected.overflow > 0 {
        let order = primary(&browser);
        browser.click(cx, "sidebar-player-chip-more");
        assert_eq!(
            primary(&browser)[0],
            order[1 + expected.chips],
            "the +N chip brings up the first session not shown as a chip"
        );
        browser.redraw(cx);
    }

    let card = browser.drawn(cx, "sidebar-player");
    hover(&browser, cx, card.center());
    let rows = (0..5)
        .filter(|n| {
            browser
                .bounds(cx, leak(format!("sidebar-player-stack-{n}")))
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
    browser.update(cx, |_, window, cx| window.focus_next(cx));
    cx.run_until_parked();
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

#[gpui::test]
fn the_keyboard_reaches_every_chip_and_stack_row_and_enter_or_space_switches(
    cx: &mut TestAppContext,
) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    playing_in_background(cx, &browser, 2, |_| None);
    browser.update(cx, |view, window, cx| window.focus(&view.focus, cx));
    cx.run_until_parked();

    let order = primary(&browser);
    assert!(
        tab_to(&browser, cx, "sidebar-player-chip-0"),
        "focus order reaches the chip"
    );
    press(&browser, cx, "space");
    assert_eq!(
        primary(&browser)[0],
        order[1],
        "Space switches to the chip's session"
    );
    browser.redraw(cx);
    leave_the_player(&browser, cx);

    let order = primary(&browser);
    assert!(
        tab_to(&browser, cx, "sidebar-player-chip-0"),
        "the chip stays reachable after a switch"
    );
    press(&browser, cx, "enter");
    assert_eq!(
        primary(&browser)[0],
        order[1],
        "Enter switches to the chip's session"
    );
    browser.redraw(cx);

    playing_in_background(cx, &browser, 3, |_| None);
    let group = browser.drawn(cx, "sidebar-player-group");
    let expected = Siblings::of(primary(&browser).len() - 1, width(group));
    assert!(expected.overflow > 0, "five sessions overflow into a count");
    let order = primary(&browser);
    assert!(
        tab_to(&browser, cx, "sidebar-player-chip-more"),
        "focus order reaches the +N chip"
    );
    press(&browser, cx, "enter");
    assert_eq!(primary(&browser)[0], order[1 + expected.chips]);
    browser.redraw(cx);

    let card = browser.drawn(cx, "sidebar-player");
    hover(&browser, cx, card.center());
    assert!(browser.bounds(cx, "sidebar-player-chip-more").is_none());
    let order = primary(&browser);
    assert!(
        tab_to(&browser, cx, "sidebar-player-stack-0"),
        "focus order reaches a stack row on the open card"
    );
    press(&browser, cx, "enter");
    assert_eq!(
        primary(&browser)[0],
        order[1],
        "Enter switches to the row's session"
    );
    crate::sidebar::motion_clock::run_freely();
}

fn leave_the_player(browser: &Browser, cx: &mut TestAppContext) {
    browser.update(cx, |view, window, cx| window.focus(&view.focus, cx));
    cx.run_until_parked();
    wait_past_collapse(browser, cx);
}

fn wait_past_collapse(browser: &Browser, cx: &mut TestAppContext) {
    for _ in 0..4 {
        crate::sidebar::motion_clock::advance(Duration::from_millis(200));
        browser.redraw(cx);
    }
}

fn stays_open(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser.bounds(cx, "sidebar-player-stack-0").is_some()
        && near(height(browser.drawn(cx, "sidebar-player")), EXPANDED_HEIGHT)
}

#[gpui::test]
fn a_focused_stack_row_holds_the_card_open_until_focus_leaves(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    playing_in_background(cx, &browser, 2, |_| None);
    browser.update(cx, |view, window, cx| window.focus(&view.focus, cx));
    cx.run_until_parked();
    let card = browser.drawn(cx, "sidebar-player");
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

    browser.update(cx, |view, window, cx| window.focus(&view.focus, cx));
    cx.run_until_parked();
    wait_past_collapse(&browser, cx);
    assert!(
        browser.bounds(cx, "sidebar-player-stack-0").is_none(),
        "once focus leaves, the stack folds away"
    );
    assert!(near(
        height(browser.bounds(cx, "sidebar-player").expect("card")),
        ROW_HEIGHT
    ));
    crate::sidebar::motion_clock::run_freely();
}

fn narrow_sidebar(browser: &Browser, cx: &mut TestAppContext) {
    let width = ardia_theme::layout::SIDEBAR_MIN_WIDTH;
    browser.update(cx, |view, window, cx| {
        view.handle(crate::msg::Msg::SidebarWidth(width), window, cx);
        view.handle(crate::msg::Msg::SidebarResized, window, cx)
    });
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
    let group = browser.drawn(cx, "sidebar-player-group");
    let siblings = Siblings::of(primary(&browser).len() - 1, width(group));
    assert_eq!(
        siblings.slots(),
        0,
        "no chip fits beside the pill at 160 pt"
    );
    assert!(browser.bounds(cx, "sidebar-player-chip-0").is_none());
    assert!(browser.bounds(cx, "sidebar-player-chip-more").is_none());
    browser.update(cx, |view, window, cx| window.focus(&view.focus, cx));
    cx.run_until_parked();

    assert!(
        tab_to(&browser, cx, "sidebar-player-opener"),
        "focus order reaches the card when no chip fits"
    );
    wait_past_collapse(&browser, cx);
    assert!(
        stays_open(&browser, cx),
        "the focused card opens its stack without a pointer"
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
        "the card stays open after a switch"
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

    browser.update(cx, |view, window, cx| window.focus(&view.focus, cx));
    cx.run_until_parked();
    wait_past_collapse(&browser, cx);
    assert!(
        browser.bounds(cx, "sidebar-player-stack-0").is_none(),
        "once focus leaves, the stack folds away"
    );
    assert!(near(
        height(browser.bounds(cx, "sidebar-player").expect("card")),
        ROW_HEIGHT
    ));
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn at_the_narrowest_sidebar_hover_still_opens_and_closes_the_card(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    narrow_sidebar(&browser, cx);
    playing_in_background(cx, &browser, 2, |_| None);
    let card = browser.drawn(cx, "sidebar-player");
    hover(&browser, cx, card.center());
    assert!(stays_open(&browser, cx), "hover opens the card");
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
        "a click never leaves the card held open by focus"
    );
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn every_session_can_be_reached_from_the_open_card(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    let tabs = playing_in_background(cx, &browser, MAX_STACK + 2, |_| None);
    let card = browser.drawn(cx, "sidebar-player");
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
fn closing_the_other_tab_takes_its_chip_away(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tabs = playing_in_background(cx, &browser, 2, |_| None);
    assert!(browser.bounds(cx, "sidebar-player-chip-0").is_some());
    browser.close_tabs(cx, vec![tabs[0].clone()]);
    browser.redraw(cx);
    assert!(browser.bounds(cx, "sidebar-player-chip-0").is_none());
    let group = browser.drawn(cx, "sidebar-player-group");
    let card = browser.drawn(cx, "sidebar-player");
    assert_eq!(group, card);
    assert_eq!(primary(&browser), vec![tabs[1].clone()]);
    browser.close_tabs(cx, vec![tabs[1].clone()]);
    browser.redraw(cx);
    assert!(browser.bounds(cx, "sidebar-player-group").is_none());
}

const STACK_ART_TILE: f32 = 22.0;

fn art_side_in(
    browser: &Browser,
    cx: &mut TestAppContext,
    area: Bounds<Pixels>,
    side: f32,
) -> Option<f32> {
    cx.in_window(browser.handle.into(), |_, window, cx| {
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
}

fn held_art_side(
    browser: &Browser,
    cx: &mut TestAppContext,
    target: &'static str,
    side: f32,
) -> (f32, f32) {
    let area = browser.drawn(cx, target);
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
fn under_reduce_motion_a_pressed_chip_or_stack_row_keeps_its_size(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    playing_in_background(cx, &browser, 2, |_| None);
    let away = |card: Bounds<Pixels>| gpui::point(card.right() + gpui::px(400.0), card.top());

    let (rest, held) = held_art_side(&browser, cx, "sidebar-player-chip-0", ART_TILE);
    assert!(
        held < rest - 0.2,
        "with motion on, a held chip shrinks: {rest} -> {held}"
    );
    let card = browser.drawn(cx, "sidebar-player");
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
    hover(&browser, cx, away(card));
    let (rest, held) = held_art_side(&browser, cx, "sidebar-player-chip-0", ART_TILE);
    assert!(
        (held - rest).abs() < 0.05,
        "under Reduce Motion a held chip keeps its size: {rest} -> {held}"
    );
    cx.update(|cx| cx.set_reduce_motion(false));
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn the_pill_and_chip_show_media_artwork_and_fall_back_to_the_site_icon_without_it(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let address = |n: usize| format!("https://i.ytimg.com/vi/{n}/hqdefault.jpg");
    let tabs = playing_in_background(cx, &browser, 2, |n| Some(address(n)));
    let order = primary(&browser);
    let follower = tabs
        .iter()
        .position(|tab| *tab == order[1])
        .expect("the following session");
    let art = address(follower);
    let pill_art = browser.drawn(cx, "sidebar-player-art");
    let chip = browser.drawn(cx, "sidebar-player-chip-0");
    assert!(
        !painted_at(&browser, cx, pill_art),
        "artwork not loaded yet: the pill shows the site's icon, not an image"
    );
    assert!(!painted_at(&browser, cx, chip));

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
        !painted_at(&browser, cx, chip),
        "artwork never comes from the favicon cache, which rasters to icon size"
    );

    browser.host.set_media_artwork(&art, png([20, 40, 200]));
    browser.redraw(cx);
    assert!(
        painted_at(&browser, cx, chip),
        "the chip shows its session's artwork"
    );
    assert!(
        !painted_at(&browser, cx, pill_art),
        "a session whose artwork hasn't loaded keeps its site icon"
    );

    browser.click(cx, "sidebar-player-chip-0");
    browser.redraw(cx);
    let pill_art = browser.drawn(cx, "sidebar-player-art");
    assert!(
        painted_at(&browser, cx, pill_art),
        "promoted, the artwork moves into the pill"
    );
}

#[gpui::test]
fn in_glass_the_chip_is_its_own_round_glass(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    gpui::VisualTestContext::from_window(browser.handle.into(), cx).composite_mac_glass(true);
    crate::look::note_liquid_glass_available(true);
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("interfaceStyle", "glass"),
    );
    playing_in_background(cx, &browser, 2, |_| None);
    let chip = browser.drawn(cx, "sidebar-player-chip-0");
    let rounds = cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        window
            .rendered_scene()
            .liquid_glass_regions
            .iter()
            .filter(|region| {
                (region.corner_radius.0 - CHIP / 2.0 * scale).abs() < 0.5
                    && (region.bounds.size.width.0 / scale - CHIP).abs() < 0.5
            })
            .count()
    });
    assert_eq!(rounds, 1, "one round glass for the one chip");
    assert!(near(width(chip), CHIP));
}

#[gpui::test]
fn dark_classic_and_across_profiles_still_show_every_session(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new()
            .set("appearance", "dark")
            .set("playingNowAcrossProfiles", true),
    );
    let tabs = playing_in_background(cx, &browser, 2, |_| None);
    browser.create_profile(cx, "Work", Some(ardia_theme::ProfileColor::Green));
    browser.redraw(cx);
    browser.settle_rows(cx);
    assert!(browser.bounds(cx, "sidebar-player").is_some());
    assert!(browser.bounds(cx, "sidebar-player-chip-0").is_some());
    let order = primary(&browser);
    assert_eq!(order.len(), tabs.len());
    browser.click(cx, "sidebar-player-chip-0");
    assert_eq!(primary(&browser)[0], order[1]);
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
    let track = browser.drawn(cx, "sidebar-player-volume-track");
    let fill = browser
        .bounds(cx, "sidebar-player-volume-fill")
        .map_or(0.0, width);
    fill / width(track)
}

fn at_level(track: Bounds<Pixels>, level: f32) -> gpui::Point<Pixels> {
    gpui::point(track.left() + track.size.width * level, track.center().y)
}

fn volume_pill(browser: &Browser, cx: &mut TestAppContext) -> Bounds<Pixels> {
    browser.drawn(cx, "sidebar-player-volume-pill")
}

fn open_volume(browser: &Browser, cx: &mut TestAppContext) {
    let speaker = volume_pill(browser, cx);
    let at = gpui::point(speaker.left() + gpui::px(12.0), speaker.center().y);
    hover(browser, cx, at);
}

#[gpui::test]
fn the_open_card_drags_the_page_volume_live_and_zero_mutes_then_unmute_restores(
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
    let rest = browser.drawn(cx, "sidebar-player");
    assert!(
        near(height(rest), ROW_HEIGHT),
        "the resting pill stays one row"
    );
    hover(&browser, cx, rest.center());
    open_volume(&browser, cx);

    let card = browser.drawn(cx, "sidebar-player");
    let slider = browser.drawn(cx, "sidebar-player-volume");
    assert!(near(height(card), EXPANDED_HEIGHT));
    assert!(slider.top() >= card.top() && slider.bottom() <= card.bottom());
    assert!(
        (filled(&browser, cx) - 0.8).abs() < 0.02,
        "the slider shows the page's volume"
    );

    let track = browser.drawn(cx, "sidebar-player-volume-track");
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
    assert!(
        near(
            height(browser.bounds(cx, "sidebar-player").expect("card")),
            EXPANDED_HEIGHT
        ),
        "the card stays open through the drag"
    );

    let mute = format!(
        "sidebar-player:{}:{}:mute",
        browser.window.as_str(),
        profile(&browser)
    );
    browser.click(cx, leak(mute));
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
    let rest = browser.drawn(cx, "sidebar-player");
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
    let track = browser.drawn(cx, "sidebar-player-volume-track");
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
fn the_keyboard_reaches_the_volume_slider_which_holds_the_card_open_and_steps_it(
    cx: &mut TestAppContext,
) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    let tab = playing_in_background(cx, &browser, 1, |_| None).remove(0);
    browser
        .host
        .set_now_playing(&tab, Some(voiced(0.5)), now_ms());
    browser.redraw(cx);
    browser.update(cx, |view, window, cx| window.focus(&view.focus, cx));
    cx.run_until_parked();
    assert!(
        tab_to(&browser, cx, "sidebar-player-volume"),
        "focus order reaches the volume slider"
    );
    for _ in 0..4 {
        crate::sidebar::motion_clock::advance(Duration::from_millis(200));
        browser.redraw(cx);
    }
    assert!(
        near(
            height(browser.bounds(cx, "sidebar-player").expect("card")),
            EXPANDED_HEIGHT
        ),
        "a focused slider opens and holds the card"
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
fn pressing_the_resting_pill_never_puts_focus_on_the_hidden_volume_slider(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    let tab = playing_in_background(cx, &browser, 1, |_| None).remove(0);
    browser
        .host
        .set_now_playing(&tab, Some(voiced(0.5)), now_ms());
    browser.redraw(cx);
    let card = browser.drawn(cx, "sidebar-player");
    let lower_trailing = gpui::point(card.right() - gpui::px(20.0), card.bottom() - gpui::px(8.0));
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(
        lower_trailing,
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    visual.simulate_mouse_up(
        lower_trailing,
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    visual.simulate_mouse_move(
        gpui::point(gpui::px(700.0), gpui::px(80.0)),
        None,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
    wait_past_collapse(&browser, cx);
    assert!(
        browser.bounds(cx, "focus-ring").is_none(),
        "a mouse press never focuses the slider"
    );
    assert!(
        near(
            height(browser.bounds(cx, "sidebar-player").expect("card")),
            ROW_HEIGHT
        ),
        "the card closes once the pointer leaves"
    );
    assert!(volumes_sent(&browser, &tab).is_empty());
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
    let rest = browser.drawn(cx, "sidebar-player");
    hover(&browser, cx, rest.center());
    open_volume(&browser, cx);
    let track = browser.drawn(cx, "sidebar-player-volume-track");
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
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("playingNowAcrossProfiles", true),
    );
    let tab = playing_in_background(cx, &browser, 1, |_| None).remove(0);
    browser.create_profile(cx, "Work", Some(ardia_theme::ProfileColor::Green));
    browser.redraw(cx);
    browser.settle_rows(cx);
    browser
        .host
        .set_now_playing(&tab, Some(voiced(0.6)), now_ms());
    let rest = browser.drawn(cx, "sidebar-player");
    hover(&browser, cx, rest.center());
    open_volume(&browser, cx);
    let track = browser.drawn(cx, "sidebar-player-volume-track");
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

#[gpui::test]
fn the_cards_speaker_grows_into_a_volume_pill_over_the_transport_and_folds_back(
    cx: &mut TestAppContext,
) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = playing_in_background(cx, &browser, 1, |_| None).remove(0);
    browser
        .host
        .set_now_playing(&tab, Some(voiced(0.5)), now_ms());
    let rest = browser.drawn(cx, "sidebar-player");
    hover(&browser, cx, rest.center());
    let card = browser.drawn(cx, "sidebar-player");
    assert!(
        near(height(card), EXPANDED_HEIGHT),
        "no volume row below the controls"
    );
    let key = player_key(&browser);
    let play = leak(format!("{key}:play:true"));
    let play_at = browser.drawn(cx, play);
    let speaker = volume_pill(&browser, cx);
    assert!(near(width(speaker), 24.0), "a lone speaker at rest");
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
        midway > 24.0 && midway < width(open),
        "the pill grows over frames: {midway} then {}",
        width(open)
    );
    assert!(
        open.right() <= card.right(),
        "the pill stays inside the card"
    );
    let track = browser.drawn(cx, "sidebar-player-volume-track");
    assert!(width(track) > 40.0, "the slider shows in the pill");
    assert!(track.right() <= open.right());
    assert_eq!(
        browser.bounds(cx, play),
        Some(play_at),
        "the transport never moves under the pill"
    );
    assert!(
        (filled(&browser, cx) - 0.5).abs() < 0.02,
        "the pill shows the page's volume"
    );

    move_pointer(
        &browser,
        cx,
        gpui::point(card.center().x, card.top() + gpui::px(12.0)),
    );
    step_frames(&browser, cx, 3);
    let closing = width(volume_pill(&browser, cx));
    assert!(
        closing < width(open) && closing > 24.0,
        "it folds back smoothly"
    );
    step_frames(&browser, cx, 12);
    assert!(
        near(width(volume_pill(&browser, cx)), 24.0),
        "back to the speaker"
    );
    assert!(
        near(
            height(browser.bounds(cx, "sidebar-player").expect("card")),
            EXPANDED_HEIGHT
        ),
        "folding the pill keeps the card open"
    );
}

#[gpui::test]
fn dragging_the_pills_slider_keeps_it_open_past_its_edge_and_the_speaker_mutes_in_place(
    cx: &mut TestAppContext,
) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = playing_in_background(cx, &browser, 1, |_| None).remove(0);
    browser
        .host
        .set_now_playing(&tab, Some(voiced(0.5)), now_ms());
    let rest = browser.drawn(cx, "sidebar-player");
    hover(&browser, cx, rest.center());
    open_volume(&browser, cx);
    let open = volume_pill(&browser, cx);
    let track = browser.drawn(cx, "sidebar-player-volume-track");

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
        "a drag holds the pill open off its edge"
    );
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_up(above, gpui::MouseButton::Left, gpui::Modifiers::none());
    visual.run_until_parked();
    step_frames(&browser, cx, 16);
    assert!(
        near(width(volume_pill(&browser, cx)), 24.0),
        "letting go off the pill folds it"
    );

    open_volume(&browser, cx);
    let key = player_key(&browser);
    let mute = leak(format!("{key}:mute"));
    browser.click(cx, mute);
    assert!(
        tab_muted(&browser, &tab),
        "the speaker mutes while the pill is open"
    );
    step_frames(&browser, cx, 4);
    assert!(
        near(width(volume_pill(&browser, cx)), width(open)),
        "and the pill stays"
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
    let rest = browser.drawn(cx, "sidebar-player");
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
    assert!(near(width(volume_pill(&browser, cx)), 24.0));

    open_volume(&browser, cx);
    assert_eq!(
        crate::media::volume::pill_openness(&key, &other, now()),
        1.0
    );
    assert_eq!(crate::media::volume::pill_openness(&key, &lead, now()), 0.0);
    assert_eq!(crate::media::volume::kept_pills(&key), 2);

    browser.close_tabs(cx, vec![lead]);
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
fn a_pointer_resting_where_the_hidden_pill_sits_never_opens_it_as_the_card_grows(
    cx: &mut TestAppContext,
) {
    let _clock = super::support::SteppedClock::start();
    let sharing = super::page_chrome_counts::sharing_on("pill-rest");
    let browser = Browser::open(cx);
    let tab = playing_in_background(cx, &browser, 1, |_| None).remove(0);
    browser
        .host
        .set_now_playing(&tab, Some(voiced(0.5)), now_ms());
    browser.redraw(cx);
    let hidden = volume_pill(&browser, cx);
    let card = browser.drawn(cx, "sidebar-player");
    assert!(
        hidden.top() >= card.top() && hidden.bottom() <= card.bottom(),
        "the resting pill sits under the resting card"
    );
    hover(&browser, cx, hidden.center());
    step_frames(&browser, cx, 20);
    assert!(
        near(
            height(browser.bounds(cx, "sidebar-player").expect("card")),
            EXPANDED_HEIGHT
        ),
        "the card opens under the pointer"
    );
    let key = player_key(&browser);
    assert_eq!(
        crate::media::volume::pill_openness(&key, &tab, crate::sidebar::motion_clock::now()),
        0.0,
        "a hover that began on the closed card never opens the pill"
    );
    assert!(near(width(volume_pill(&browser, cx)), 24.0));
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
fn the_transport_takes_presses_again_as_soon_as_the_pill_starts_folding(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = playing_in_background(cx, &browser, 1, |_| None).remove(0);
    browser
        .host
        .set_now_playing(&tab, Some(voiced(0.5)), now_ms());
    let rest = browser.drawn(cx, "sidebar-player");
    hover(&browser, cx, rest.center());
    open_volume(&browser, cx);
    let key = player_key(&browser);
    let play = browser.drawn(cx, leak(format!("{key}:play:true")));
    let card = browser.drawn(cx, "sidebar-player");
    move_pointer(
        &browser,
        cx,
        gpui::point(card.center().x, card.top() + gpui::px(12.0)),
    );
    let mut frames = 0;
    while volume_pill(&browser, cx).right() > play.left() {
        step_frames(&browser, cx, 1);
        frames += 1;
        assert!(frames < 20, "the pill folds off the play button");
    }
    assert!(
        crate::media::volume::pill_openness(&key, &tab, crate::sidebar::motion_clock::now()) > 0.0,
        "still folding"
    );
    browser.click_at(cx, play.center());
    assert!(
        browser.host.calls().iter().any(|call| matches!(
            call,
            HostCall::MediaAction {
                action: crate::media::session::MediaAction::Toggle,
                ..
            }
        )),
        "an uncovered play button works while the pill is still folding"
    );
}

#[gpui::test]
fn a_keyboard_opened_pill_leaves_the_transport_enabled_for_assistive_tech(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = playing_in_background(cx, &browser, 1, |_| None).remove(0);
    browser
        .host
        .set_now_playing(&tab, Some(voiced(0.5)), now_ms());
    browser.redraw(cx);
    browser.update(cx, |view, window, cx| window.focus(&view.focus, cx));
    cx.run_until_parked();
    assert!(tab_to(&browser, cx, "sidebar-player-volume"));
    step_frames(&browser, cx, 40);
    let key = player_key(&browser);
    assert_eq!(
        crate::media::volume::pill_openness(&key, &tab, crate::sidebar::motion_clock::now()),
        1.0,
        "focus opens the pill"
    );
    assert!(
        !crate::media::volume::pill_held(&key, &tab),
        "only a pointer on the pill or a drag holds the transport"
    );
    let nodes = super::a11y_scenes::tree(cx, browser.handle.into());
    assert!(
        nodes
            .iter()
            .any(|node| node.label == "Pause" && node.presses),
        "Pause stays pressable for assistive tech while the slider has focus"
    );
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

fn set_sidebar_width(browser: &Browser, cx: &mut TestAppContext, width: f32) {
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("sidebarWidth", width),
    );
    browser.redraw(cx);
}

#[gpui::test]
fn hovering_remaining_time_on_a_pip_video_never_overlaps_or_blocks_exit_pip(
    cx: &mut TestAppContext,
) {
    for sidebar_width in [
        ardia_theme::layout::DEFAULT_SIDEBAR_WIDTH,
        ardia_theme::layout::SIDEBAR_MIN_WIDTH,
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

        let key = player_key(&browser);
        let rest = browser.drawn(cx, "sidebar-player");
        assert!(near(height(rest), ROW_HEIGHT));
        let rest_nodes = super::a11y_scenes::tree(cx, browser.handle.into());
        assert!(
            rest_nodes
                .iter()
                .any(|node| node.label.ends_with(" left") && node.presses),
            "width {sidebar_width}: resting card shows remaining time"
        );

        let remaining_area = gpui::point(rest.right() - gpui::px(16.0), rest.center().y);
        move_pointer(&browser, cx, remaining_area);
        step_frames(&browser, cx, 25);

        let expanded = browser.drawn(cx, "sidebar-player");
        assert!(near(height(expanded), EXPANDED_HEIGHT));
        let hovered_nodes = super::a11y_scenes::tree(cx, browser.handle.into());
        assert!(
            !hovered_nodes
                .iter()
                .any(|node| node.label.ends_with(" left")),
            "width {sidebar_width}: remaining time must not stay mounted over the expanded controls"
        );

        let pip = browser.drawn(cx, leak(format!("{key}:pip")));
        let ahead = browser.drawn(cx, leak(format!("{key}:ahead")));
        assert!(
            ahead.right() <= pip.left() + gpui::px(0.5),
            "width {sidebar_width}: ahead {ahead:?} overlaps Exit PiP {pip:?}"
        );
        assert!(
            pip.right() <= expanded.right() - gpui::px(6.0),
            "width {sidebar_width}: Exit PiP {pip:?} loses right inset inside card {expanded:?}"
        );

        let before_clicks = pip_calls(&browser, &tab);
        browser.click_at(cx, pip.center());
        assert_eq!(
            pip_calls(&browser, &tab),
            before_clicks + 1,
            "width {sidebar_width}: clicking Exit PiP after hovering remaining time must toggle PiP"
        );

        move_pointer(&browser, cx, gpui::point(gpui::px(700.0), gpui::px(80.0)));
        wait_past_collapse(&browser, cx);
        let collapsed = browser.drawn(cx, "sidebar-player");
        assert!(near(height(collapsed), ROW_HEIGHT));
        let collapsed_nodes = super::a11y_scenes::tree(cx, browser.handle.into());
        assert!(
            collapsed_nodes
                .iter()
                .any(|node| node.label.ends_with(" left") && node.presses),
            "width {sidebar_width}: remaining time returns at rest"
        );

        move_pointer(&browser, cx, collapsed.center());
        step_frames(&browser, cx, 9);
        let mid_pip = browser.drawn(cx, leak(format!("{key}:pip")));
        move_pointer(&browser, cx, mid_pip.center());
        step_frames(&browser, cx, 16);
        let mid_nodes = super::a11y_scenes::tree(cx, browser.handle.into());
        assert!(
            !mid_nodes.iter().any(|node| node.label.ends_with(" left")),
            "width {sidebar_width}: moving onto Exit PiP mid-expand must never snap remaining time back"
        );
        let before_mid_click = pip_calls(&browser, &tab);
        let settled_pip = browser.drawn(cx, leak(format!("{key}:pip")));
        browser.click_at(cx, settled_pip.center());
        assert_eq!(
            pip_calls(&browser, &tab),
            before_mid_click + 1,
            "width {sidebar_width}: Exit PiP stays clickable after moving onto it mid-expand"
        );
    }
}

#[gpui::test]
fn narrow_sidebar_media_controls_fit_without_overlapping_exit_pip(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    set_sidebar_width(&browser, cx, ardia_theme::layout::SIDEBAR_MIN_WIDTH);
    let tab = playing_in_background(cx, &browser, 1, |_| None).remove(0);
    browser
        .host
        .set_now_playing(&tab, Some(pip_video()), now_ms());
    browser.host.set_media_pip_open(&tab, true);
    browser.redraw(cx);

    let rest = browser.drawn(cx, "sidebar-player");
    hover(&browser, cx, rest.center());
    let card = browser.drawn(cx, "sidebar-player");
    let key = player_key(&browser);
    let vol = volume_pill(&browser, cx);
    let back = browser.drawn(cx, leak(format!("{key}:back")));
    let play = browser.drawn(cx, leak(format!("{key}:play:true")));
    let ahead = browser.drawn(cx, leak(format!("{key}:ahead")));
    let pip = browser.drawn(cx, leak(format!("{key}:pip")));

    assert!(
        vol.left() >= card.left() + gpui::px(6.0),
        "volume {vol:?} loses left inset inside {card:?}"
    );
    assert!(
        vol.right() <= back.left() + gpui::px(0.5),
        "volume {vol:?} overlaps back {back:?}"
    );
    assert!(
        back.right() <= play.left() + gpui::px(0.5),
        "back {back:?} overlaps play {play:?}"
    );
    assert!(
        play.right() <= ahead.left() + gpui::px(0.5),
        "play {play:?} overlaps ahead {ahead:?}"
    );
    assert!(
        ahead.right() <= pip.left() + gpui::px(0.5),
        "ahead {ahead:?} overlaps pip {pip:?}"
    );
    assert!(
        pip.right() <= card.right() - gpui::px(6.0),
        "pip {pip:?} loses right inset inside {card:?}"
    );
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
    leak(format!("{}:{name}", player_key(browser)))
}

fn card_open(browser: &Browser, cx: &mut TestAppContext) -> bool {
    near(height(browser.drawn(cx, "sidebar-player")), EXPANDED_HEIGHT)
}

#[gpui::test]
fn the_keyboard_reaches_the_card_controls_in_order_and_enter_or_space_presses_them(
    cx: &mut TestAppContext,
) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = playing_in_background(cx, &browser, 1, |_| None).remove(0);
    browser
        .host
        .set_now_playing(&tab, Some(pip_video()), now_ms());
    browser.redraw(cx);
    browser.update(cx, |view, window, cx| window.focus(&view.focus, cx));
    cx.run_until_parked();
    assert!(
        tab_to(&browser, cx, "sidebar-player-left"),
        "focus order reaches the resting time left"
    );
    press(&browser, cx, "space");
    assert_eq!(
        toggles_sent(&browser, &tab),
        1,
        "Space on the time left pauses"
    );
    leave_the_player(&browser, cx);

    assert!(tab_to(&browser, cx, "sidebar-player-volume"));
    wait_past_collapse(&browser, cx);
    assert!(
        card_open(&browser, cx),
        "the slider opens the card without a pointer"
    );
    for target in [
        card_control(&browser, "close"),
        "sidebar-player-row",
        card_control(&browser, "pip"),
        card_control(&browser, "ahead"),
        card_control(&browser, "play:true"),
        card_control(&browser, "back"),
    ] {
        browser.update(cx, |_, window, cx| window.focus_prev(cx));
        cx.run_until_parked();
        assert!(ring_on(&browser, cx, target), "Shift-Tab reaches {target}");
    }
    wait_past_collapse(&browser, cx);
    assert!(
        card_open(&browser, cx),
        "the focused control keeps the card open without pointer hover"
    );
    tab_once(&browser, cx);
    assert!(
        ring_on(&browser, cx, card_control(&browser, "play:true")),
        "play/pause follows skip back"
    );
    wait_past_collapse(&browser, cx);
    assert!(
        card_open(&browser, cx),
        "moving focus between controls keeps the card open"
    );
    press(&browser, cx, "enter");
    assert_eq!(
        toggles_sent(&browser, &tab),
        2,
        "Enter on play/pause toggles"
    );
    press(&browser, cx, "space");
    assert_eq!(
        toggles_sent(&browser, &tab),
        3,
        "Space on play/pause toggles"
    );

    tab_once(&browser, cx);
    assert!(ring_on(&browser, cx, card_control(&browser, "ahead")));
    tab_once(&browser, cx);
    assert!(ring_on(&browser, cx, card_control(&browser, "pip")));
    press(&browser, cx, "enter");
    assert_eq!(pip_calls(&browser, &tab), 1);
    tab_once(&browser, cx);
    assert!(ring_on(&browser, cx, "sidebar-player-row"));
    wait_past_collapse(&browser, cx);
    assert!(
        card_open(&browser, cx),
        "a focused pill keeps the card open"
    );
    tab_once(&browser, cx);
    assert!(
        ring_on(&browser, cx, card_control(&browser, "close")),
        "close follows the pill"
    );
    wait_past_collapse(&browser, cx);
    assert!(
        card_open(&browser, cx),
        "a focused close button keeps the card open"
    );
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
fn the_keyboard_takes_the_pill_back_to_its_tab(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = playing_in_background(cx, &browser, 1, |_| None).remove(0);
    browser.update(cx, |view, window, cx| window.focus(&view.focus, cx));
    cx.run_until_parked();
    assert!(
        tab_to(&browser, cx, "sidebar-player-row"),
        "focus order reaches the resting pill"
    );
    press(&browser, cx, "enter");
    assert_eq!(
        browser.active(),
        tab,
        "Enter on the pill goes back to its tab"
    );
}

#[gpui::test]
fn a_pointer_press_on_a_card_control_never_shows_the_focus_ring(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    let tab = playing_in_background(cx, &browser, 1, |_| None).remove(0);
    let card = browser.drawn(cx, "sidebar-player");
    hover(&browser, cx, card.center());
    browser.click(cx, card_control(&browser, "play:true"));
    assert_eq!(toggles_sent(&browser, &tab), 1);
    browser.click(cx, card_control(&browser, "mute"));
    assert!(tab_muted(&browser, &tab));
    browser.click(cx, "sidebar-player-row");
    assert_eq!(browser.active(), tab);
    assert!(
        browser.bounds(cx, "focus-ring").is_none(),
        "pointer presses never draw the keyboard focus ring"
    );
}

fn resize_for_sidebar_slack(browser: &Browser, cx: &mut TestAppContext, target_slack: f32) {
    let profile = profile(browser);
    let handle = crate::sidebar::scroll_edge::handle(&format!("{}:{profile}", browser.window));
    let resize = |cx: &mut TestAppContext, height: f32| {
        cx.simulate_window_resize(
            browser.handle.into(),
            gpui::size(gpui::px(1000.0), gpui::px(height)),
        );
        cx.run_until_parked();
        browser.redraw(cx);
        browser.settle_rows(cx);
        browser.redraw(cx);
    };
    let start = 900.0;
    resize(cx, start);
    let list = browser.drawn(cx, "sidebar-list");
    let rows = handle.bounds_for_item(0).expect("the rows");
    let spare = points(list.bottom() - rows.bottom());
    resize(cx, start - spare + target_slack);
}

#[gpui::test]
fn hovering_the_sidebar_player_never_docks_new_tab_or_oscillates(cx: &mut TestAppContext) {
    for shared_profiles in [false, true] {
        for (sessions, target_slack) in [(1usize, 24.0), (2, 24.0), (2, 70.0)] {
            let _clock = super::support::SteppedClock::start();
            let browser = Browser::open(cx);
            if shared_profiles {
                browser.patch(
                    cx,
                    ardia_state::settings::SettingsPatch::new()
                        .set("playingNowAcrossProfiles", true),
                );
                browser.create_profile(cx, "Work", Some(ardia_theme::ProfileColor::Green));
                browser.redraw(cx);
                browser.settle_rows(cx);
            }
            for n in 0..8 {
                browser.new_tab(cx, &format!("https://tab{n}.example.com/"));
            }
            playing_in_background(cx, &browser, sessions, |_| None);
            resize_for_sidebar_slack(&browser, cx, target_slack);

            let rest = browser.drawn(cx, "sidebar-player");
            let rest_new_tab = browser.drawn(cx, "new-tab-row");
            assert!(
                rest_new_tab.bottom() < rest.top(),
                "shared={shared_profiles} sessions={sessions} slack={target_slack}: New Tab starts undocked above the player"
            );

            move_pointer(&browser, cx, rest.center());
            for frame in 0..45 {
                crate::sidebar::motion_clock::advance(Duration::from_millis(16));
                browser.redraw(cx);
                let card = browser.drawn(cx, "sidebar-player");
                assert!(
                    near(points(card.bottom() - rest.bottom()), 0.0),
                    "shared={shared_profiles} sessions={sessions} slack={target_slack} frame={frame}: player bottom jumped from {:?} to {:?}",
                    rest.bottom(),
                    card.bottom()
                );
                if let Some(new_tab) = browser.bounds(cx, "new-tab-row") {
                    assert!(
                        new_tab.top() < card.bottom() - gpui::px(1.0),
                        "shared={shared_profiles} sessions={sessions} slack={target_slack} frame={frame}: New Tab docked below the player ({new_tab:?} vs {card:?})"
                    );
                }
                if frame >= 20 {
                    assert!(
                        near(height(card), EXPANDED_HEIGHT),
                        "shared={shared_profiles} sessions={sessions} slack={target_slack} frame={frame}: player collapsed under a stationary cursor (height={})",
                        height(card)
                    );
                }
            }

            move_pointer(&browser, cx, gpui::point(gpui::px(700.0), gpui::px(80.0)));
            wait_past_collapse(&browser, cx);
            let after = browser.drawn(cx, "sidebar-player");
            assert!(near(height(after), ROW_HEIGHT));
            assert!(near(points(after.bottom() - rest.bottom()), 0.0));
            let after_new_tab = browser.drawn(cx, "new-tab-row");
            assert!(after_new_tab.bottom() < after.top());
        }
    }
}

#[gpui::test]
fn hovering_the_sidebar_player_while_docked_never_undocks_under_reduce_motion(
    cx: &mut TestAppContext,
) {
    for shared_profiles in [false, true] {
        let _clock = super::support::SteppedClock::start();
        let browser = Browser::open(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        if shared_profiles {
            browser.patch(
                cx,
                ardia_state::settings::SettingsPatch::new().set("playingNowAcrossProfiles", true),
            );
            browser.create_profile(cx, "Work", Some(ardia_theme::ProfileColor::Green));
            browser.redraw(cx);
            browser.settle_rows(cx);
        }
        for n in 0..10 {
            browser.new_tab(cx, &format!("https://docked{n}.example.com/"));
        }
        playing_in_background(cx, &browser, 2, |_| None);
        resize_for_sidebar_slack(&browser, cx, -12.0);

        let rest = browser.drawn(cx, "sidebar-player");
        let rest_new_tab = browser.drawn(cx, "new-tab-row");
        assert!(
            rest_new_tab.top() >= rest.bottom() - gpui::px(1.0),
            "shared={shared_profiles}: New Tab starts docked below the player ({rest_new_tab:?} vs {rest:?})"
        );

        move_pointer(&browser, cx, rest.center());
        for frame in 0..10 {
            crate::sidebar::motion_clock::advance(Duration::from_millis(16));
            browser.redraw(cx);
            let card = browser.drawn(cx, "sidebar-player");
            let new_tab = browser.drawn(cx, "new-tab-row");
            assert!(
                near(points(card.bottom() - rest.bottom()), 0.0),
                "shared={shared_profiles} frame={frame}: docked player bottom shifted ({:?} vs {:?})",
                rest.bottom(),
                card.bottom()
            );
            assert!(
                new_tab.top() >= card.bottom() - gpui::px(1.0),
                "shared={shared_profiles} frame={frame}: New Tab transiently undocked ({new_tab:?} vs {card:?})"
            );
            assert!(near(height(card), EXPANDED_HEIGHT));
        }

        move_pointer(&browser, cx, gpui::point(gpui::px(700.0), gpui::px(80.0)));
        wait_past_collapse(&browser, cx);
        let after = browser.drawn(cx, "sidebar-player");
        let after_new_tab = browser.drawn(cx, "new-tab-row");
        assert!(near(height(after), ROW_HEIGHT));
        assert!(near(points(after.bottom() - rest.bottom()), 0.0));
        assert!(after_new_tab.top() >= after.bottom() - gpui::px(1.0));
        cx.update(|cx| cx.set_reduce_motion(false));
    }
}
