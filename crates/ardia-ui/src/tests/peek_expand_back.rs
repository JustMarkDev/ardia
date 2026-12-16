use ardia_state::TabId;
use ardia_state::actions::{Action, PageUpdate};
use gpui::TestAppContext;

use super::support::Browser;
use crate::content::nav_buttons::history_with;
use crate::host::UiHost;
use crate::mock::HostCall;

fn expanded_peek(browser: &Browser, cx: &mut TestAppContext) -> (TabId, TabId) {
    let source = browser.active();
    let other = browser.new_tab(cx, "https://other.example/");
    browser.activate_tab(cx, &source);
    let peek = browser
        .host
        .store()
        .dispatch(Action::OpenPeek {
            window: browser.window.clone(),
            url: "https://peek.example/article".into(),
            source: Some(source.clone()),
        })
        .expect("a peek")
        .tab
        .expect("a peek tab");
    cx.run_until_parked();
    browser.act(
        cx,
        Action::PromotePeek {
            window: browser.window.clone(),
        },
    );
    assert_eq!(browser.active(), peek);
    assert_ne!(other, peek);
    (source, peek)
}

fn page_history(browser: &Browser, cx: &mut TestAppContext, tab: &TabId, can_go_back: bool) {
    browser.update_page(
        cx,
        tab,
        PageUpdate {
            can_go_back: Some(can_go_back),
            ..Default::default()
        },
    );
}

fn backs(browser: &Browser, tab: &TabId) -> usize {
    browser
        .host
        .calls()
        .iter()
        .filter(|call| **call == HostCall::Back(tab.clone()))
        .count()
}

#[gpui::test]
fn an_expanded_peek_keeps_its_source_as_the_tab_back_returns_to(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (source, peek) = expanded_peek(&browser, cx);
    let state = browser.state();
    let tab = state.tab(peek.as_str()).expect("the expanded tab");
    assert!(!tab.live.peek);
    assert_eq!(tab.link_opener_id.as_ref(), Some(&source));
    let history = history_with(&state, tab, false, false);
    assert!(history.back && history.back_closes);
}

#[gpui::test]
fn back_on_the_first_page_of_an_expanded_peek_closes_it_and_shows_the_source(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let (source, peek) = expanded_peek(&browser, cx);
    browser.keys(cx, "cmd-[");
    assert!(browser.state().tab(peek.as_str()).is_none());
    assert_eq!(browser.active(), source);
    assert_eq!(backs(&browser, &peek), 0);
}

#[gpui::test]
fn back_walks_an_expanded_peek_history_before_closing_it(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (source, peek) = expanded_peek(&browser, cx);
    page_history(&browser, cx, &peek, true);
    let state = browser.state();
    let history = history_with(&state, state.tab(peek.as_str()).expect("tab"), false, false);
    assert!(history.back && !history.back_closes);
    browser.keys(cx, "cmd-[");
    assert_eq!(backs(&browser, &peek), 1);
    assert!(browser.state().tab(peek.as_str()).is_some());
    assert_eq!(browser.active(), peek);
    page_history(&browser, cx, &peek, false);
    browser.keys(cx, "cmd-[");
    assert_eq!(backs(&browser, &peek), 1);
    assert!(browser.state().tab(peek.as_str()).is_none());
    assert_eq!(browser.active(), source);
}

#[gpui::test]
fn a_peek_opened_behind_closes_on_back_without_stealing_the_source(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let source = browser.active();
    let peek = browser
        .host
        .store()
        .dispatch(Action::OpenPeek {
            window: browser.window.clone(),
            url: "https://peek.example/later".into(),
            source: Some(source.clone()),
        })
        .expect("a peek")
        .tab
        .expect("a peek tab");
    browser.act(
        cx,
        Action::PromotePeekBehind {
            window: browser.window.clone(),
        },
    );
    assert_eq!(browser.active(), source);
    let state = browser.state();
    let tab = state.tab(peek.as_str()).expect("the background tab");
    assert_eq!(tab.link_opener_id.as_ref(), Some(&source));
    assert!(history_with(&state, tab, false, false).back_closes);
    browser.activate_tab(cx, &peek);
    assert_eq!(browser.active(), peek);
    browser.keys(cx, "cmd-[");
    assert!(browser.state().tab(peek.as_str()).is_none());
    assert_eq!(browser.active(), source);
    assert_eq!(backs(&browser, &peek), 0);
}
