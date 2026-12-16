use ardia_state::model::EffectiveLayout;
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, TabId};
use gpui::TestAppContext;

use super::support::Browser;
use crate::host::UiHost;

#[derive(Clone, Copy, Debug)]
enum Layout {
    Toolbar,
    AddressInSidebar,
}

const LAYOUTS: [Layout; 2] = [Layout::Toolbar, Layout::AddressInSidebar];

fn open_in(cx: &mut TestAppContext, layout: Layout) -> Browser {
    let browser = Browser::open(cx);
    let address_bar = match layout {
        Layout::Toolbar => "toolbar",
        Layout::AddressInSidebar => "sidebar",
    };
    browser.patch(cx, SettingsPatch::new().set("addressBar", address_bar));
    browser.redraw(cx);
    let expected = match layout {
        Layout::Toolbar => EffectiveLayout::Sidebar,
        Layout::AddressInSidebar => EffectiveLayout::ArcSidebar,
    };
    assert_eq!(
        browser.state().effective_layout(browser.window.as_str()),
        expected,
        "{layout:?} is the layout under test"
    );
    browser
}

fn press_new_tab(browser: &Browser, cx: &mut TestAppContext) -> TabId {
    let before = browser.active();
    let count = browser.tab_count();
    browser.keys(cx, "cmd-t");
    browser.redraw(cx);
    let opened = browser.active();
    assert_ne!(opened, before, "⌘T activates the new tab");
    assert_eq!(browser.tab_count(), count + 1, "⌘T opens one tab");
    assert!(
        browser.view(cx, |view| view.panel().is_hero()),
        "⌘T focuses the New Tab omnibox"
    );
    opened
}

fn exists(browser: &Browser, tab: &TabId) -> bool {
    browser.state().tab(tab.as_str()).is_some()
}

#[gpui::test]
fn escape_right_after_new_tab_returns_to_the_previous_tab(cx: &mut TestAppContext) {
    for layout in LAYOUTS {
        let browser = open_in(cx, layout);
        let previous = browser.active();
        let count = browser.tab_count();
        let opened = press_new_tab(&browser, cx);
        browser.keys(cx, "escape");
        assert!(
            !exists(&browser, &opened),
            "{layout:?}: Esc cancels the untouched new tab"
        );
        assert_eq!(
            browser.active(),
            previous,
            "{layout:?}: Esc returns to the tab ⌘T left"
        );
        assert_eq!(browser.tab_count(), count, "{layout:?}");
        assert!(
            browser.state().window(browser.window.as_str()).is_some(),
            "{layout:?}: the window stays open"
        );
        assert!(
            !browser
                .state()
                .closed
                .tabs
                .iter()
                .any(|closed| closed.tab_id.as_ref() == Some(&opened)),
            "{layout:?}: a cancelled blank tab is not a Recently Closed entry"
        );
    }
}

#[gpui::test]
fn escape_after_typing_clears_the_query_before_cancelling(cx: &mut TestAppContext) {
    for layout in LAYOUTS {
        let browser = open_in(cx, layout);
        let previous = browser.active();
        let opened = press_new_tab(&browser, cx);
        browser.typed(cx, "weather");
        browser.keys(cx, "escape");
        assert!(
            exists(&browser, &opened),
            "{layout:?}: the first Esc after typing keeps the tab"
        );
        assert_eq!(browser.active(), opened, "{layout:?}");
        assert_eq!(
            browser.view(cx, |view| view.panel().typed().to_owned()),
            "",
            "{layout:?}: the first Esc clears the query"
        );
        browser.keys(cx, "escape");
        assert!(
            !exists(&browser, &opened),
            "{layout:?}: Esc on the cleared field cancels the tab"
        );
        assert_eq!(browser.active(), previous, "{layout:?}");
    }
}

#[gpui::test]
fn escape_after_the_new_tab_navigates_keeps_it(cx: &mut TestAppContext) {
    for layout in LAYOUTS {
        let browser = open_in(cx, layout);
        let opened = press_new_tab(&browser, cx);
        browser.typed(cx, "example.org");
        browser.keys(cx, "enter");
        browser.redraw(cx);
        assert!(
            !browser
                .state()
                .tab(opened.as_str())
                .expect("the tab")
                .url
                .is_empty(),
            "{layout:?}: the new tab navigated"
        );
        browser.keys(cx, "escape");
        browser.keys(cx, "escape");
        assert!(
            exists(&browser, &opened),
            "{layout:?}: Esc never closes a tab that navigated"
        );
        assert_eq!(browser.active(), opened, "{layout:?}");
    }
}

#[gpui::test]
fn escape_on_a_new_tab_that_is_the_only_tab_keeps_it(cx: &mut TestAppContext) {
    for layout in LAYOUTS {
        let browser = open_in(cx, layout);
        let previous = browser.active();
        let opened = press_new_tab(&browser, cx);
        browser.act(
            cx,
            Action::ForgetTabs {
                tabs: vec![previous],
            },
        );
        browser.redraw(cx);
        assert_eq!(browser.tab_count(), 1, "{layout:?}: the new tab is alone");
        browser.keys(cx, "escape");
        assert!(
            exists(&browser, &opened),
            "{layout:?}: Esc keeps the window's only tab"
        );
        assert!(
            browser.state().window(browser.window.as_str()).is_some(),
            "{layout:?}: Esc never closes the window"
        );
    }
}

#[gpui::test]
fn escape_on_a_blank_tab_not_just_opened_by_new_tab_keeps_it(cx: &mut TestAppContext) {
    for layout in LAYOUTS {
        let browser = open_in(cx, layout);
        let previous = browser.active();
        let opened = press_new_tab(&browser, cx);
        browser.activate_tab(cx, &previous);
        browser.activate_tab(cx, &opened);
        browser.redraw(cx);
        browser.keys(cx, "escape");
        assert!(
            exists(&browser, &opened),
            "{layout:?}: a blank tab the user came back to is no longer a fresh ⌘T tab"
        );
        assert_eq!(browser.active(), opened, "{layout:?}");
    }
}

#[gpui::test]
fn escape_on_a_pinned_blank_tab_keeps_it(cx: &mut TestAppContext) {
    for layout in LAYOUTS {
        let browser = open_in(cx, layout);
        let opened = press_new_tab(&browser, cx);
        browser.pin_tabs(
            cx,
            vec![opened.clone()],
            Some(ardia_state::model::TabPin::Row),
        );
        browser.redraw(cx);
        browser.keys(cx, "escape");
        assert!(
            exists(&browser, &opened),
            "{layout:?}: Esc never closes a pinned tab"
        );
    }
}

#[gpui::test]
fn escape_keeps_a_new_tab_whose_navigation_reached_the_store_first(cx: &mut TestAppContext) {
    for layout in LAYOUTS {
        let browser = open_in(cx, layout);
        let opened = press_new_tab(&browser, cx);
        browser
            .host
            .store()
            .dispatch(Action::Navigate {
                tab: opened.clone(),
                input: "https://raced.example/".into(),
            })
            .expect("the navigation lands");
        browser.keys(cx, "escape");
        assert!(
            exists(&browser, &opened),
            "{layout:?}: a tab that started loading a page before Esc was handled stays"
        );
        assert_eq!(browser.active(), opened, "{layout:?}");
    }
}

#[gpui::test]
fn escape_back_to_a_top_app_opens_no_replacement_tab(cx: &mut TestAppContext) {
    for layout in LAYOUTS {
        let browser = open_in(cx, layout);
        let top_app = browser.active();
        browser.set_pin(cx, &top_app, Some(ardia_state::model::TabPin::TILE));
        browser.redraw(cx);
        let tabs_before = browser.state().tabs.len();
        let opened = press_new_tab(&browser, cx);
        browser.keys(cx, "escape");
        assert!(!exists(&browser, &opened), "{layout:?}");
        assert_eq!(browser.active(), top_app, "{layout:?}: back on the Top App");
        assert_eq!(
            browser.state().tabs.len(),
            tabs_before,
            "{layout:?}: no blank tab replaces the cancelled one"
        );
    }
}

#[gpui::test]
fn escape_closes_downloads_opened_over_a_new_tab_before_cancelling_it(cx: &mut TestAppContext) {
    for layout in LAYOUTS {
        let browser = open_in(cx, layout);
        let previous = browser.active();
        let opened = press_new_tab(&browser, cx);
        browser.keys(cx, "alt-cmd-l");
        browser.redraw(cx);
        let popover = |browser: &Browser| {
            browser
                .state()
                .window(browser.window.as_str())
                .and_then(|w| w.chrome.popover.clone())
        };
        assert_eq!(
            popover(&browser),
            Some(ardia_state::windows::Popover::Downloads),
            "{layout:?}: ⌥⌘L opens Downloads over the new tab"
        );
        browser.keys(cx, "escape");
        assert_eq!(
            popover(&browser),
            None,
            "{layout:?}: the first Esc closes Downloads"
        );
        assert!(
            exists(&browser, &opened),
            "{layout:?}: the first Esc keeps the new tab"
        );
        assert_eq!(browser.active(), opened, "{layout:?}");
        browser.keys(cx, "escape");
        assert!(
            !exists(&browser, &opened),
            "{layout:?}: the next Esc cancels the new tab"
        );
        assert_eq!(browser.active(), previous, "{layout:?}");
    }
}
