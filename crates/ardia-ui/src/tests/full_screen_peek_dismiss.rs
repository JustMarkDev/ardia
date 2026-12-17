use ardia_state::model::EffectiveLayout;
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, PageUpdate};
use gpui::{Modifiers, Pixels, Point, TestAppContext, point, px};

use super::support::Browser;
use crate::sidebar::edge_peek::SidebarEdgeEvent;
use crate::window::caption_buttons::draw_as;
use ardia_state::shortcuts::Platform;

fn peeking(browser: &Browser) -> bool {
    browser
        .state()
        .window(browser.window.as_str())
        .expect("window")
        .chrome
        .sidebar_peeking
}

fn auto_hides(browser: &Browser) -> bool {
    browser.state().auto_hides_tabs(browser.window.as_str())
}

fn page_full_screen(browser: &Browser) -> bool {
    browser
        .state()
        .fullscreen_tab(browser.window.as_str())
        .is_some()
}

fn move_to(browser: &Browser, cx: &mut TestAppContext, at: Point<Pixels>) {
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
}

fn hide_sidebar(browser: &Browser, cx: &mut TestAppContext) {
    browser.keys(cx, "cmd-s");
    browser.update(cx, |view, _, _| view.snap_dock(0.0));
    browser.redraw(cx);
    assert!(auto_hides(browser));
}

fn enter_page_full_screen(browser: &Browser, cx: &mut TestAppContext) {
    let tab = browser.active();
    browser.act(
        cx,
        Action::UpdatePage {
            tab,
            update: PageUpdate {
                fullscreen: Some(true),
                ..PageUpdate::default()
            },
        },
    );
    for _ in 0..3 {
        browser.redraw(cx);
        cx.executor()
            .advance_clock(crate::window::page_full_screen::DRAW_TIMEOUT);
    }
    browser.redraw(cx);
    assert!(page_full_screen(browser));
    assert!(browser.bounds(cx, "sidebar").is_none());
}

fn middle(browser: &Browser, cx: &mut TestAppContext) -> Point<Pixels> {
    browser.drawn(cx, "page").center()
}

fn reveal_at_edge(browser: &Browser, cx: &mut TestAppContext) -> Point<Pixels> {
    let page = middle(browser, cx);
    move_to(browser, cx, page);
    let edge = point(px(1.), page.y);
    move_to(browser, cx, edge);
    assert!(
        peeking(browser),
        "the pointer at the edge slides the sidebar out"
    );
    browser.update(cx, |view, _, _| view.peek.snap(1.0));
    browser.redraw(cx);
    assert!(browser.bounds(cx, "peek-sidebar").is_some());
    edge
}

fn put_address_in_sidebar(browser: &Browser, cx: &mut TestAppContext) {
    browser.patch(cx, SettingsPatch::new().set("addressBar", "sidebar"));
    browser.redraw(cx);
    assert_eq!(
        browser.state().effective_layout(browser.window.as_str()),
        EffectiveLayout::ArcSidebar
    );
}

fn full_screen_video_with_peek(
    cx: &mut TestAppContext,
    hidden: bool,
    arc: bool,
) -> (Browser, Point<Pixels>) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://www.youtube.com/watch?v=video");
    browser.redraw(cx);
    if arc {
        put_address_in_sidebar(&browser, cx);
    }
    if hidden {
        hide_sidebar(&browser, cx);
    }
    enter_page_full_screen(&browser, cx);
    let edge = reveal_at_edge(&browser, cx);
    (browser, edge)
}

fn assert_dismissed(browser: &Browser, cx: &mut TestAppContext, hidden: bool, how: &str) {
    assert!(!peeking(browser), "{how} closes the sidebar over the video");
    assert!(
        page_full_screen(browser),
        "{how} keeps the video in full screen"
    );
    assert_eq!(
        auto_hides(browser),
        hidden,
        "{how} leaves the Auto-Hide Tabs choice as it was"
    );
    assert_eq!(
        peek_target(browser, cx),
        0.0,
        "{how} slides the floating sidebar off the video"
    );
}

fn peek_target(browser: &Browser, cx: &mut TestAppContext) -> f32 {
    browser.update(cx, |view, _, _| view.peek.target())
}

fn native_report(browser: &Browser, cx: &mut TestAppContext, at: Point<Pixels>, over: bool) {
    let scale = crate::scale::current();
    assert!(
        browser.host.native_sidebar_edge(
            &browser.window,
            SidebarEdgeEvent {
                over,
                point: [f32::from(at.x) * scale, f32::from(at.y) * scale],
                ..SidebarEdgeEvent::default()
            },
        ),
        "the window watches the screen edge"
    );
    cx.run_until_parked();
    browser.redraw(cx);
}

fn assert_stays_closed_until_the_pointer_returns(
    browser: &Browser,
    cx: &mut TestAppContext,
    edge: Point<Pixels>,
) {
    native_report(browser, cx, edge, true);
    assert!(
        !peeking(browser) && peek_target(browser, cx) == 0.0,
        "the screen-edge watch reporting the pointer still at the edge does not slide the sidebar back out"
    );
    move_to(browser, cx, point(px(2.), edge.y + px(6.)));
    move_to(browser, cx, point(px(0.), edge.y - px(4.)));
    native_report(browser, cx, point(px(0.), edge.y - px(4.)), true);
    assert!(
        !peeking(browser) && peek_target(browser, cx) == 0.0,
        "moving along the edge after a dismiss does not slide the sidebar back out"
    );
    assert_returning_to_the_edge_reveals_again(browser, cx, edge);
}

fn assert_returning_to_the_edge_reveals_again(
    browser: &Browser,
    cx: &mut TestAppContext,
    edge: Point<Pixels>,
) {
    let away = middle(browser, cx);
    move_to(browser, cx, away);
    native_report(browser, cx, away, false);
    assert!(!peeking(browser));
    move_to(browser, cx, edge);
    native_report(browser, cx, edge, true);
    assert!(
        peeking(browser),
        "leaving the edge and coming back slides the sidebar out again"
    );
    assert!(page_full_screen(browser));
}

#[gpui::test]
fn command_s_closes_the_sidebar_slid_out_over_a_full_screen_video(cx: &mut TestAppContext) {
    let (browser, edge) = full_screen_video_with_peek(cx, true, false);
    browser.keys(cx, "cmd-s");
    browser.redraw(cx);
    assert_dismissed(&browser, cx, true, "⌘S");
    assert_stays_closed_until_the_pointer_returns(&browser, cx, edge);
}

fn the_hide_button_closes_the_sidebar_slid_out_over_a_full_screen_video_drawn_as(
    platform: Platform,
    cx: &mut TestAppContext,
) {
    draw_as(Some(platform));
    let (browser, edge) = full_screen_video_with_peek(cx, true, true);
    let button = browser.drawn(cx, "arc-sidebar-toggle");
    let sidebar = browser.drawn(cx, "peek-sidebar");
    assert!(sidebar.contains(&button.center()));
    move_to(&browser, cx, button.center());
    browser.click(cx, "arc-sidebar-toggle");
    browser.redraw(cx);
    assert_dismissed(&browser, cx, true, "the hide button");
    let nudged = button.center() + point(px(3.), px(2.));
    native_report(&browser, cx, nudged, false);
    move_to(&browser, cx, nudged);
    assert!(
        !peeking(&browser) && peek_target(&browser, cx) == 0.0,
        "nudging the pointer where the sidebar was does not bring it back"
    );
    assert_returning_to_the_edge_reveals_again(&browser, cx, edge);
    draw_as(None);
}

#[gpui::test]
fn the_hide_button_closes_the_sidebar_slid_out_over_a_full_screen_video_on_mac(
    cx: &mut TestAppContext,
) {
    the_hide_button_closes_the_sidebar_slid_out_over_a_full_screen_video_drawn_as(
        Platform::Mac,
        cx,
    );
}

#[gpui::test]
fn the_hide_button_closes_the_sidebar_slid_out_over_a_full_screen_video_on_linux(
    cx: &mut TestAppContext,
) {
    the_hide_button_closes_the_sidebar_slid_out_over_a_full_screen_video_drawn_as(
        Platform::Linux,
        cx,
    );
}

#[gpui::test]
fn the_hide_button_closes_the_sidebar_slid_out_over_a_full_screen_video_on_windows(
    cx: &mut TestAppContext,
) {
    the_hide_button_closes_the_sidebar_slid_out_over_a_full_screen_video_drawn_as(
        Platform::Windows,
        cx,
    );
}

#[gpui::test]
fn command_s_closes_the_arc_sidebar_slid_out_over_a_full_screen_video(cx: &mut TestAppContext) {
    let (browser, edge) = full_screen_video_with_peek(cx, true, true);
    browser.keys(cx, "cmd-s");
    browser.redraw(cx);
    assert_dismissed(&browser, cx, true, "⌘S");
    assert_stays_closed_until_the_pointer_returns(&browser, cx, edge);
}

#[gpui::test]
fn command_s_closes_the_edge_sidebar_over_full_screen_video_when_tabs_were_shown(
    cx: &mut TestAppContext,
) {
    let (browser, edge) = full_screen_video_with_peek(cx, false, false);
    browser.keys(cx, "cmd-s");
    browser.redraw(cx);
    assert_dismissed(&browser, cx, false, "⌘S");
    assert_stays_closed_until_the_pointer_returns(&browser, cx, edge);
}

#[gpui::test]
fn command_s_without_a_slid_out_sidebar_in_full_screen_still_toggles_auto_hide(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://www.youtube.com/watch?v=video");
    browser.redraw(cx);
    hide_sidebar(&browser, cx);
    enter_page_full_screen(&browser, cx);
    assert!(!peeking(&browser));
    browser.keys(cx, "cmd-s");
    browser.redraw(cx);
    assert!(!auto_hides(&browser));
    assert!(!peeking(&browser));
    assert!(page_full_screen(&browser));
}

#[gpui::test]
fn command_s_on_a_slid_out_sidebar_outside_full_screen_still_docks_it(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://example.com/");
    browser.redraw(cx);
    hide_sidebar(&browser, cx);
    reveal_at_edge(&browser, cx);
    browser.keys(cx, "cmd-s");
    browser.update(cx, |view, _, _| view.snap_dock(1.0));
    browser.redraw(cx);
    assert!(!auto_hides(&browser));
    assert!(browser.bounds(cx, "sidebar").is_some());
}

#[gpui::test]
fn the_menu_bar_command_closes_the_sidebar_slid_out_over_a_full_screen_video(
    cx: &mut TestAppContext,
) {
    let (browser, edge) = full_screen_video_with_peek(cx, true, false);
    browser.set_popover(
        cx,
        Some(ardia_state::windows::Popover::Custom(
            "command:toggleSidebar".into(),
        )),
    );
    browser.redraw(cx);
    assert_dismissed(
        &browser,
        cx,
        true,
        "View › Auto-Hide Tabs from the menu bar",
    );
    assert_stays_closed_until_the_pointer_returns(&browser, cx, edge);
}
