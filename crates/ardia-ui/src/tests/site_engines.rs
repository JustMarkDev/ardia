use ardia_state::Action;
use ardia_state::model::PageEngine;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::Popover;
use gpui::TestAppContext;

use super::support::send_and_park as send;
use crate::mock::HostCall;
use crate::msg::{MenuTarget, Msg};
use crate::sidebar::row_look::{engine_mark_box, engine_mark_plate};
use crate::site::SiteMsg;
use crate::site::menus::SiteMenu;
use crate::tests::support::Browser;

fn rules(browser: &Browser, cx: &mut TestAppContext, site: &str, engine: &str) {
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("websiteEngines", serde_json::json!({ site: engine })),
            from_sync: false,
        },
    );
}

fn webkit_browser(cx: &mut TestAppContext) -> Browser {
    Browser::open_with(cx, |host| host.set_webkit(true, false, false))
}

#[gpui::test]
fn engine_mark_shows_only_where_the_engine_differs(cx: &mut TestAppContext) {
    assert_eq!(engine_mark_box(16.0), 10.0);
    assert_ne!(engine_mark_plate(true), engine_mark_plate(false));
    let browser = webkit_browser(cx);
    let tab = browser.new_tab(cx, "https://app.example/inbox");
    browser.redraw(cx);
    assert!(browser.bounds(cx, "engine-mark:safari").is_none());
    rules(&browser, cx, "https://app.example", "webkit");
    browser.redraw(cx);
    assert!(browser.bounds(cx, "engine-mark:safari").is_some());
    let _ = tab;
    let plain = Browser::open(cx);
    let other = plain.new_tab(cx, "https://app.example/inbox");
    rules(&plain, cx, "https://app.example", "webkit");
    plain.redraw(cx);
    assert!(plain.bounds(cx, "engine-mark:safari").is_none());
    let _ = other;
}

#[gpui::test]
fn site_controls_offer_the_engine_choice(cx: &mut TestAppContext) {
    let browser = webkit_browser(cx);
    let tab = browser.new_tab(cx, "https://news.example/story");
    send(&browser, cx, Msg::TogglePopover(Popover::SiteControls));
    assert!(browser.bounds(cx, "site-engine").is_some());
    browser.click(cx, "site-engine");
    let menu = browser.view(cx, |view| view.ui.menu.clone());
    assert!(matches!(
        menu,
        Some((MenuTarget::Site(SiteMenu::Engine(ref known)), _)) if *known == tab
    ));
    let entries = browser.view(cx, |view| {
        let state = view.host.store().snapshot();
        let listed = state.tab(tab.as_str()).cloned().expect("tab");
        crate::site::menus::engine_titles(&state, &listed)
    });
    assert_eq!(
        entries,
        vec![
            ("Default (Chromium)".to_owned(), true),
            ("Chromium".to_owned(), false),
            ("WebKit".to_owned(), false)
        ]
    );
    send(
        &browser,
        cx,
        Msg::Site(SiteMsg::OpenIn(tab.clone(), Some(PageEngine::Webkit))),
    );
    send(&browser, cx, Msg::Site(SiteMsg::OpenIn(tab.clone(), None)));
    let calls = browser.host.calls();
    assert!(calls.contains(&HostCall::PageEngine(
        crate::host::PageEngineCommand::OpenIn {
            tab: tab.clone(),
            engine: PageEngine::Webkit,
        }
    )));
    assert!(calls.contains(&HostCall::PageEngine(
        crate::host::PageEngineCommand::Reset(tab.clone())
    )));
    send(&browser, cx, Msg::TogglePopover(Popover::SiteControls));
    send(&browser, cx, Msg::TogglePopover(Popover::SiteControls));
    let more = browser.pick_from_menu(cx, "site-more", Some("site-other-engine"));
    assert!(more.iter().any(|item| item.id == "site-other-engine"));
    assert!(browser.host.calls().contains(&HostCall::PageEngine(
        crate::host::PageEngineCommand::Toggle(tab.clone())
    )));
}

#[gpui::test]
fn streaming_sites_say_recommended_and_webkit_hides_site_settings(cx: &mut TestAppContext) {
    let browser = webkit_browser(cx);
    let tab = browser.new_tab(cx, "https://www.netflix.com/browse");
    let titles = browser.view(cx, |view| {
        let state = view.host.store().snapshot();
        let listed = state.tab(tab.as_str()).cloned().expect("tab");
        crate::site::menus::engine_titles(&state, &listed)
    });
    assert_eq!(titles[0], ("Recommended (WebKit)".to_owned(), true));
    send(&browser, cx, Msg::TogglePopover(Popover::SiteControls));
    let more = browser.pick_from_menu(cx, "site-more", None);
    assert!(!more.iter().any(|item| item.id == "site-settings"));
    assert!(more.iter().any(|item| item.id == "site-other-engine"));
}

#[gpui::test]
fn site_controls_reset_to_the_parent_rule_before_the_streaming_list(cx: &mut TestAppContext) {
    let browser = webkit_browser(cx);
    let tab = browser.new_tab(cx, "https://www.netflix.com/browse");
    let choices = |cx: &mut TestAppContext| {
        browser.view(cx, |view| {
            let state = view.host.store().snapshot();
            crate::site::menus::engine_titles(&state, state.tab(tab.as_str()).unwrap())
        })
    };
    rules(&browser, cx, "https://netflix.com", "chromium");
    assert_eq!(choices(cx)[0], ("Default (Chromium)".to_owned(), true));
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set(
                "websiteEngines",
                serde_json::json!({
                    "https://netflix.com": "chromium",
                    "https://www.netflix.com": "webkit",
                }),
            ),
            from_sync: false,
        },
    );
    let titles = choices(cx);
    assert_eq!(titles[0], ("Default (Chromium)".to_owned(), false));
    assert_eq!(titles[2], ("WebKit".to_owned(), true));
}

#[gpui::test]
fn no_engine_rows_without_webkit(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://news.example/story");
    send(&browser, cx, Msg::TogglePopover(Popover::SiteControls));
    assert!(browser.bounds(cx, "site-engine").is_none());
    let more = browser.pick_from_menu(cx, "site-more", None);
    assert!(!more.iter().any(|item| item.id == "site-other-engine"));
    assert!(more.iter().any(|item| item.id == "site-settings"));
}
