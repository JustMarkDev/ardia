use ardia_state::model::TabPin;
use ardia_state::{PageUpdate, TabId};
use gpui::TestAppContext;

use super::support::Browser;
use crate::mock::HostCall;

fn pin(browser: &Browser, cx: &mut TestAppContext, tab: &TabId, pin: TabPin) {
    browser.set_pin(cx, tab, Some(pin));
}

fn browse(browser: &Browser, cx: &mut TestAppContext, tab: &TabId, url: &str) {
    browser.update_page(
        cx,
        tab,
        PageUpdate {
            url: Some(url.to_owned()),
            loading: Some(false),
            ..PageUpdate::default()
        },
    );
}

fn url_of(browser: &Browser, tab: &TabId) -> String {
    browser
        .state()
        .tab(tab.as_str())
        .map(|t| t.url.clone())
        .expect("the tab")
}

fn reloads(browser: &Browser, tab: &TabId) -> usize {
    browser
        .host
        .calls()
        .iter()
        .filter(|call| matches!(call, HostCall::Reload { tab: t, hard: false } if t == tab))
        .count()
}

fn pinned_tile(browser: &Browser, cx: &mut TestAppContext, home: &str) -> TabId {
    let tile = browser.new_tab(cx, home);
    pin(browser, cx, &tile, TabPin::TILE);
    assert_eq!(
        browser
            .state()
            .tab(tile.as_str())
            .and_then(|t| t.pinned_url.clone())
            .as_deref(),
        Some(home)
    );
    tile
}

#[gpui::test]
fn pressing_the_shown_top_apps_number_again_leaves_its_page_alone(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let start = browser.active();
    pinned_tile(&browser, cx, "https://mail.example/inbox");
    let tile = pinned_tile(&browser, cx, "https://chat.example/");
    browser.activate_tab(cx, &start);
    browser.keys(cx, "cmd-2");
    assert_eq!(browser.active(), tile);
    browse(&browser, cx, &tile, "https://chat.example/c/42");
    for _ in 0..3 {
        browser.keys(cx, "cmd-2");
        assert_eq!(browser.active(), tile);
        assert_eq!(url_of(&browser, &tile), "https://chat.example/c/42");
    }
    browse(&browser, cx, &tile, "https://chat.example/");
    browser.keys(cx, "cmd-2");
    assert_eq!(reloads(&browser, &tile), 0);
}

#[gpui::test]
fn a_number_key_back_to_a_top_app_under_the_command_bar_only_switches_to_it(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let start = browser.active();
    let tile = pinned_tile(&browser, cx, "https://mail.example/inbox");
    browser.activate_tab(cx, &start);
    browser.keys(cx, "cmd-1");
    browse(&browser, cx, &tile, "https://mail.example/thread/42");
    for opens_the_bar in ["cmd-t", "cmd-l"] {
        browser.keys(cx, opens_the_bar);
        assert!(
            browser.view(cx, |v| v.panel.is_open()),
            "{opens_the_bar} opens the bar"
        );
        browser.keys(cx, "cmd-1");
        assert_eq!(browser.active(), tile);
        assert!(
            !browser.view(cx, |v| v.panel.is_open()),
            "{opens_the_bar} then cmd-1 closes it"
        );
        assert_eq!(url_of(&browser, &tile), "https://mail.example/thread/42");
        assert_eq!(reloads(&browser, &tile), 0);
    }
}

#[gpui::test]
fn a_number_key_on_another_tab_only_switches_to_it(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = pinned_tile(&browser, cx, "https://mail.example/inbox");
    let second = pinned_tile(&browser, cx, "https://cal.example/week");
    browse(&browser, cx, &second, "https://cal.example/day/3");
    browser.keys(cx, "cmd-1");
    assert_eq!(browser.active(), first);
    browser.keys(cx, "cmd-2");
    assert_eq!(browser.active(), second);
    assert_eq!(url_of(&browser, &second), "https://cal.example/day/3");
    assert_eq!(reloads(&browser, &second), 0);
}

#[gpui::test]
fn the_last_tab_key_leaves_the_shown_pinned_row_alone(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let start = browser.active();
    pinned_tile(&browser, cx, "https://mail.example/inbox");
    pin(&browser, cx, &start, TabPin::Row);
    browser.activate_tab(cx, &start);
    browse(&browser, cx, &start, "https://example.com/docs/elsewhere");
    browser.keys(cx, "cmd-9");
    assert_eq!(browser.active(), start);
    assert_eq!(
        url_of(&browser, &start),
        "https://example.com/docs/elsewhere"
    );
    assert_eq!(reloads(&browser, &start), 0);
}

#[gpui::test]
fn a_number_key_on_the_shown_unpinned_tab_does_nothing(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let start = browser.active();
    browser.keys(cx, "cmd-1");
    browser.keys(cx, "cmd-1");
    assert_eq!(browser.active(), start);
    assert_eq!(url_of(&browser, &start), "https://example.com/docs/start");
    assert_eq!(reloads(&browser, &start), 0);
}
