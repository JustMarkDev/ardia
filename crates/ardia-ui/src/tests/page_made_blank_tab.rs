use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, NewTab, PageUpdate, TabId};
use gpui::TestAppContext;

use super::support::{Browser, bar_open};
use crate::host::UiHost as _;

fn new_tab_opens(browser: &Browser, cx: &mut TestAppContext, value: &str) {
    browser.patch(cx, SettingsPatch::new().set("newTabOpens", value));
    browser.redraw(cx);
}

fn page_opens_blank_tab(browser: &Browser, cx: &mut TestAppContext, opener: &TabId) -> TabId {
    let tab = browser
        .host
        .store()
        .dispatch(Action::NewTab {
            window: browser.window.clone(),
            tab: NewTab {
                opener: Some(opener.clone()),
                by_page: true,
                ..NewTab::default()
            },
        })
        .expect("a tab the page opened")
        .tab
        .expect("a tab id");
    cx.run_until_parked();
    browser.redraw(cx);
    tab
}

fn user_opens_blank_tab(browser: &Browser, cx: &mut TestAppContext) -> TabId {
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

fn arrives(browser: &Browser, cx: &mut TestAppContext, tab: &TabId, url: &str) {
    browser.update_page(
        cx,
        tab,
        PageUpdate {
            url: Some(url.into()),
            ..PageUpdate::default()
        },
    );
    browser.redraw(cx);
}

#[gpui::test]
fn a_blank_tab_a_page_opens_never_opens_the_new_tab_bar(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let docs = browser.new_tab(cx, "https://docs.example/document/d/1/edit");
    new_tab_opens(&browser, cx, "commandBar");
    assert!(!bar_open(&browser, cx));

    let script = page_opens_blank_tab(&browser, cx, &docs);

    assert_eq!(browser.active(), script, "the page's tab comes forward");
    assert!(
        !bar_open(&browser, cx),
        "a tab the page opened blank never opens the New Tab command bar"
    );
    assert!(
        browser.bounds(cx, "new-tab-page").is_none(),
        "nor draws the New Tab page"
    );

    arrives(
        &browser,
        cx,
        &script,
        "https://script.example/home/projects/1/edit",
    );
    assert!(!bar_open(&browser, cx));

    browser.keys(cx, "cmd-t");
    browser.redraw(cx);
    assert!(
        bar_open(&browser, cx),
        "⌘T still opens the New Tab command bar"
    );
}

#[gpui::test]
fn a_blank_tab_a_page_opens_in_the_background_never_opens_the_bar_when_chosen(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let docs = browser.new_tab(cx, "https://docs.example/document/d/1/edit");
    new_tab_opens(&browser, cx, "commandBar");
    let script = browser
        .host
        .store()
        .dispatch(Action::NewTab {
            window: browser.window.clone(),
            tab: NewTab {
                opener: Some(docs.clone()),
                by_page: true,
                background: true,
                ..NewTab::default()
            },
        })
        .expect("a background tab the page opened")
        .tab
        .expect("a tab id");
    cx.run_until_parked();
    browser.redraw(cx);
    assert_eq!(browser.active(), docs);

    browser.activate_tab(cx, &script);
    browser.redraw(cx);

    assert_eq!(browser.active(), script);
    assert!(
        !bar_open(&browser, cx),
        "choosing a page's blank tab never opens the New Tab command bar"
    );
}

#[gpui::test]
fn a_blank_tab_a_page_opens_never_draws_the_new_tab_page(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let docs = browser.new_tab(cx, "https://docs.example/document/d/1/edit");
    new_tab_opens(&browser, cx, "page");

    let script = page_opens_blank_tab(&browser, cx, &docs);

    assert_eq!(browser.active(), script);
    assert!(
        browser.bounds(cx, "new-tab-page").is_none(),
        "a tab the page opened blank never draws the New Tab page"
    );
    assert!(
        crate::omnibox::hero::hero_shown(&browser.state(), browser.window.as_str()).is_none(),
        "nor the New Tab command bar hero"
    );
    assert!(!bar_open(&browser, cx));

    let mine = user_opens_blank_tab(&browser, cx);
    browser.activate_tab(cx, &mine);
    browser.redraw(cx);
    assert_eq!(browser.active(), mine);
    assert!(
        browser.bounds(cx, "new-tab-page").is_some(),
        "a blank tab the person opened still draws the New Tab page"
    );
}

#[gpui::test]
fn command_t_over_a_pages_blank_tab_still_opens_the_new_tab_bar(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let docs = browser.new_tab(cx, "https://docs.example/document/d/1/edit");
    new_tab_opens(&browser, cx, "commandBar");
    let script = page_opens_blank_tab(&browser, cx, &docs);
    assert_eq!(browser.active(), script);
    assert!(!bar_open(&browser, cx));

    browser.keys(cx, "cmd-t");
    browser.redraw(cx);

    assert!(
        bar_open(&browser, cx),
        "⌘T opens the New Tab command bar while a page's blank tab is in front"
    );
}
