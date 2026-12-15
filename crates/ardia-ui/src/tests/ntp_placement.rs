use ardia_state::Action;
use ardia_state::settings::SettingsPatch;
use gpui::TestAppContext;

use super::support::{Browser, settle};
use crate::host::UiHost as _;

fn open(cx: &mut TestAppContext, settings: SettingsPatch) -> Browser {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: settings,
            from_sync: false,
        },
    );
    browser.redraw(cx);
    browser
}

fn old_new_tab_bar_top(height: f32, under: f32) -> f32 {
    ((height - under) / 2.0 - 158.0).max(100.0) + 38.0 + 1.0 + under
}

#[gpui::test]
fn the_new_tab_hero_sits_where_the_old_app_puts_it_with_and_without_a_toolbar(
    cx: &mut TestAppContext,
) {
    for (label, settings, under) in [
        ("toolbar", SettingsPatch::new(), 0.0),
        (
            "address in the sidebar",
            SettingsPatch::new().set("addressBar", "sidebar"),
            41.0,
        ),
    ] {
        let browser = open(cx, settings);
        let outcome = browser
            .host
            .store()
            .dispatch(Action::NewTab {
                window: browser.window.clone(),
                tab: ardia_state::NewTab::default(),
            })
            .expect("a blank tab");
        cx.run_until_parked();
        browser.act(
            cx,
            Action::ActivateTab {
                tab: outcome.tab.expect("a tab id"),
            },
        );
        settle(&browser, cx);
        let page = browser
            .bounds(cx, "new-tab-page")
            .unwrap_or_else(|| panic!("{label}: the new tab page"));
        let hero = browser
            .bounds(cx, "ntp-bar")
            .unwrap_or_else(|| panic!("{label}: the hero box"));
        let shown = f32::from(hero.origin.y - page.origin.y);
        let expected = old_new_tab_bar_top(f32::from(page.size.height), under);
        assert!(
            (shown - expected).abs() <= 0.5,
            "{label}: the hero box sits {shown} pt into the page, the old app {expected}"
        );
    }
}

fn engine_reports_the_active_page(browser: &Browser, cx: &mut TestAppContext, url: &str) {
    let Some(tab) = browser.state().active_tab(browser.window.as_str()).cloned() else {
        return;
    };
    browser.act(
        cx,
        Action::UpdatePage {
            tab: tab.id.clone(),
            update: ardia_state::PageUpdate {
                url: Some(if url.is_empty() {
                    tab.url.clone()
                } else {
                    url.to_owned()
                }),
                loading: Some(false),
                ..ardia_state::PageUpdate::default()
            },
        },
    );
    settle(browser, cx);
}

#[gpui::test]
fn command_t_in_minimalism_after_an_engine_backed_new_tab_opens_the_command_bar(
    cx: &mut TestAppContext,
) {
    for (top, url) in [
        (false, ""),
        (false, ardia_state::tabs::BLANK_ADDRESS),
        (false, ardia_state::tabs::NEW_TAB_ADDRESS),
        (true, ardia_state::tabs::NEW_TAB_ADDRESS),
    ] {
        let label = format!("horizontal {top}, engine page {url:?}");
        let browser = open(cx, SettingsPatch::new().set("minimalismMode", true));
        if top {
            browser.act(
                cx,
                Action::SetTabLayout {
                    window: Some(browser.window.clone()),
                    layout: ardia_state::model::TabLayout::Top,
                },
            );
        }
        browser.new_tab(cx, "https://news.example/story");
        settle(&browser, cx);
        for keys in ["minimalism", "cmd-t", "escape", "minimalism", "cmd-t"] {
            if keys == "minimalism" {
                browser.run(cx, "toggleMinimalism");
            } else {
                browser.keys(cx, keys);
            }
            settle(&browser, cx);
            if keys == "cmd-t" {
                engine_reports_the_active_page(&browser, cx, url);
            }
        }
        assert!(
            browser.state().settings.minimalism_mode,
            "{label}: minimalism is back on"
        );
        assert!(
            browser.view(cx, |view| view.panel.is_open()),
            "{label}: the command bar is open"
        );
        assert!(
            browser.bounds(cx, "command-panel").is_some(),
            "{label}: the command bar is drawn"
        );
        assert!(
            browser.bounds(cx, "command-add").is_some(),
            "{label}: its chips are drawn"
        );
    }
}

#[gpui::test]
fn command_l_on_an_empty_card_opens_the_new_tab_bar_with_the_open_tabs(cx: &mut TestAppContext) {
    for top in [false, true] {
        let label = format!("horizontal {top}");
        let browser = open(cx, SettingsPatch::new().set("minimalismMode", true));
        if top {
            browser.act(
                cx,
                Action::SetTabLayout {
                    window: Some(browser.window.clone()),
                    layout: ardia_state::model::TabLayout::Top,
                },
            );
        }
        for _ in 0..3 {
            browser.new_tab(cx, "https://news.example/story");
        }
        let outcome = browser
            .host
            .store()
            .dispatch(Action::NewTab {
                window: browser.window.clone(),
                tab: ardia_state::NewTab::default(),
            })
            .expect("a blank tab");
        cx.run_until_parked();
        browser.act(
            cx,
            Action::ActivateTab {
                tab: outcome.tab.expect("a tab id"),
            },
        );
        settle(&browser, cx);
        browser.keys(cx, "escape");
        settle(&browser, cx);
        browser.keys(cx, "cmd-l");
        settle(&browser, cx);
        let (open, new_tab, rows) = browser.view(cx, |view| {
            (
                view.panel.is_open(),
                view.panel.new_tab.is_some(),
                view.panel.result.items.len(),
            )
        });
        assert!(open, "{label}: the bar opens");
        assert!(new_tab, "{label}: it is the new tab bar, as in the old app");
        assert!(rows > 0, "{label}: it lists the open tabs");
        browser.keys(cx, "cmd-l");
        settle(&browser, cx);
        assert!(
            !browser.view(cx, |view| view.panel.is_open()),
            "{label}: the command key closes it again"
        );
    }
}

#[gpui::test]
fn command_t_keeps_a_new_tab_bar_that_showed_by_itself_then_closes_it(cx: &mut TestAppContext) {
    let browser = open(cx, SettingsPatch::new().set("minimalismMode", true));
    browser.new_tab(cx, "https://news.example/story");
    settle(&browser, cx);
    let outcome = browser
        .host
        .store()
        .dispatch(Action::NewTab {
            window: browser.window.clone(),
            tab: ardia_state::NewTab::default(),
        })
        .expect("a blank tab");
    cx.run_until_parked();
    let blank = outcome.tab.expect("a tab id");
    settle(&browser, cx);
    assert_eq!(browser.active(), blank, "the blank tab is the active tab");
    let shown = |browser: &Browser, cx: &mut TestAppContext| {
        browser.view(cx, |view| {
            view.panel.is_open() && view.panel.new_tab.is_some()
        })
    };
    assert!(
        shown(&browser, cx),
        "the empty card shows the new tab bar by itself"
    );
    browser.keys(cx, "cmd-t");
    settle(&browser, cx);
    assert!(
        shown(&browser, cx),
        "the first command key keeps a bar nobody asked for, as the old app does"
    );
    browser.keys(cx, "cmd-t");
    settle(&browser, cx);
    assert!(
        !browser.view(cx, |view| view.panel.is_open()),
        "the next one closes it"
    );
}
