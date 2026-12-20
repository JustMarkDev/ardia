use ardia_state::TabId;
use gpui::{TestAppContext, point, px};

use super::support::{
    Browser, activate, advance_frames as frames, row_selector, send_and_park as send,
};
use crate::msg::{MenuTarget, Msg};

fn two_viewless_pages(cx: &mut TestAppContext) -> (Browser, TabId, TabId) {
    let browser = Browser::open_with(cx, |host| host.enable_viewless_page_slots());
    activate(cx, browser.handle.into());
    let first = browser.new_tab(cx, "https://first.example/");
    let second = browser.new_tab(cx, "https://second.example/");
    browser.redraw(cx);
    browser.settle_rows(cx);
    frames(&browser, cx, 4);
    assert_eq!(browser.active(), second);
    (browser, first, second)
}

fn asks_after(
    browser: &Browser,
    cx: &mut TestAppContext,
    switch: impl FnOnce(&Browser, &mut TestAppContext),
) -> Vec<TabId> {
    let before = browser.host.page_focus_asks().len();
    switch(browser, cx);
    frames(browser, cx, 4);
    browser.host.page_focus_asks().split_off(before)
}

#[gpui::test]
fn a_tab_picked_in_the_sidebar_hands_its_viewless_page_the_keyboard(cx: &mut TestAppContext) {
    let (browser, first, _) = two_viewless_pages(cx);
    let asks = asks_after(&browser, cx, |browser, cx| {
        browser.click(cx, row_selector(&first))
    });
    assert_eq!(browser.active(), first);
    assert_eq!(
        asks,
        vec![first],
        "an engine that serves no page views never attaches one, so the switch asks it for page focus at once"
    );
}

#[gpui::test]
fn every_switch_between_viewless_pages_hands_the_new_page_the_keyboard(cx: &mut TestAppContext) {
    let (browser, first, second) = two_viewless_pages(cx);
    for tab in [&first, &second, &first] {
        let asks = asks_after(&browser, cx, |browser, cx| browser.activate_tab(cx, tab));
        assert_eq!(asks, vec![tab.clone()], "switching to {tab}");
    }
}

#[gpui::test]
fn a_slot_page_whose_view_is_still_coming_waits_for_it(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| host.enable_page_slots());
    activate(cx, browser.handle.into());
    let first = browser.new_tab(cx, "https://first.example/");
    browser.new_tab(cx, "https://second.example/");
    frames(&browser, cx, 4);
    let asks = asks_after(&browser, cx, |browser, cx| browser.activate_tab(cx, &first));
    assert!(
        asks.is_empty(),
        "an engine that serves page views focuses the page once its view attaches: {asks:?}"
    );
}

#[gpui::test]
fn the_switcher_holds_a_viewless_pages_keys_and_hands_the_picked_page_the_keyboard(
    cx: &mut TestAppContext,
) {
    let (browser, first, _) = two_viewless_pages(cx);
    let gpui_window = browser.update(cx, |_, window, _| window.window_handle().window_id());
    browser.keys(cx, "ctrl-tab");
    assert!(crate::sidebar::tab_switcher::is_open(
        browser.window.as_str()
    ));
    assert!(
        crate::sidebar::tab_switcher::holds_keys_in(gpui_window),
        "the Windows key hook must leave the keyboard with Ardia while the switcher waits for Ctrl to come up"
    );
    let asks = asks_after(&browser, cx, |browser, cx| browser.keys(cx, "enter"));
    assert!(!crate::sidebar::tab_switcher::is_open(
        browser.window.as_str()
    ));
    assert!(!crate::sidebar::tab_switcher::holds_keys_in(gpui_window));
    assert_eq!(browser.active(), first);
    assert_eq!(
        asks.last(),
        Some(&first),
        "the page the switcher picked gets the keyboard back: {asks:?}"
    );
}

#[gpui::test]
fn a_page_focus_request_still_pending_when_the_switcher_opens_leaves_the_keyboard_with_it(
    cx: &mut TestAppContext,
) {
    let (browser, first, second) = two_viewless_pages(cx);
    let before = browser.host.page_focus_asks().len();
    browser.activate_tab(cx, &first);
    browser.keys(cx, "ctrl-tab");
    assert!(crate::sidebar::tab_switcher::is_open(
        browser.window.as_str()
    ));
    frames(&browser, cx, 4);
    let while_open = browser.host.page_focus_asks().split_off(before);
    assert!(
        while_open.is_empty(),
        "a request queued before the switcher opened would hand the page the keyboard and cancel the switcher: {while_open:?}"
    );
    let asks = asks_after(&browser, cx, |browser, cx| browser.keys(cx, "enter"));
    let picked = browser.active();
    assert_eq!(picked, second);
    assert_eq!(asks.last(), Some(&picked), "{asks:?}");
}

#[gpui::test]
fn a_menu_opened_while_a_viewless_page_focus_request_waits_keeps_the_keyboard(
    cx: &mut TestAppContext,
) {
    let (browser, first, _) = two_viewless_pages(cx);
    let asks = asks_after(&browser, cx, |browser, cx| {
        browser.activate_tab(cx, &first);
        send(
            browser,
            cx,
            Msg::Menu(Some((
                MenuTarget::Tab(first.clone()),
                point(px(60.), px(80.)),
            ))),
        );
    });
    assert!(
        asks.is_empty(),
        "a tab menu opened during the delay owns the keys, so the request is dropped: {asks:?}"
    );
}
