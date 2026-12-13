use std::sync::Arc;

use ardia_state::Action;
use ardia_state::actions::PageUpdate;
use ardia_state::settings::SettingsPatch;
use ardia_theme::RgbaColor;
use gpui::{Hsla, TestAppContext};

use super::support::Browser;
use crate::content::toolbar::{ToolbarInk, ink_for};
use crate::window::chrome::Chrome;

const LIGHT_SITE: &str = "https://light.example/";

fn set(browser: &Browser, cx: &mut TestAppContext, key: &str, value: serde_json::Value) {
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set(key, value),
            from_sync: false,
        },
    );
}

fn show_site(browser: &Browser, cx: &mut TestAppContext, url: &str, tint: RgbaColor) {
    browser.act(
        cx,
        Action::UpdatePage {
            tab: browser.active(),
            update: PageUpdate {
                url: Some(url.to_owned()),
                theme_color: Some(Some(tint)),
                ..PageUpdate::default()
            },
        },
    );
    browser.redraw(cx);
}

fn active_ink(browser: &Browser, cx: &mut TestAppContext) -> ToolbarInk {
    browser
        .handle
        .read_with(cx, |view, _| {
            let state = browser.state();
            let window = state.window(browser.window.as_str()).expect("window");
            let tab: Arc<_> = state.tab(browser.active().as_str()).cloned().expect("tab");
            let layout = view.layout.as_ref().expect("layout");
            let sections = std::rc::Rc::new(crate::sidebar::model::Sections::default());
            let c = Chrome {
                drag_source: Default::default(),
                state: &state,
                window,
                active: Some(&tab),
                look: &view.look,
                p: &view.look.p,
                layout,
                emit: &view.emit,
                host: &view.host,
                ui: &view.ui,
                rename_input: &view.rename_input,
                sections: &sections,
                toast_focus: None,
            };
            ink_for(&c, Some(&tab))
        })
        .expect("the window is open")
}

fn fill_is_light(ink: &ToolbarInk) -> bool {
    let fill: Hsla = ink.fill.expect("the toolbar takes the site's colour");
    fill.l > 0.5
}

fn dark_browser(cx: &mut TestAppContext) -> Browser {
    let browser = Browser::open(cx);
    set(&browser, cx, "appearance", serde_json::json!("dark"));
    set(&browser, cx, "extendWebsiteColor", serde_json::json!(true));
    browser
}

#[gpui::test]
fn adaptive_dark_mode_darkens_the_toolbar_of_a_plain_white_page(cx: &mut TestAppContext) {
    let browser = dark_browser(cx);
    show_site(&browser, cx, LIGHT_SITE, RgbaColor::WHITE);
    assert!(fill_is_light(&active_ink(&browser, cx)));

    set(&browser, cx, "adaptiveDarkMode", serde_json::json!(true));
    let darkened = active_ink(&browser, cx);
    assert!(
        !fill_is_light(&darkened),
        "a page Adaptive Dark Mode darkens never keeps a white toolbar"
    );
    assert!(
        darkened.text.l > 0.5,
        "the address text reads light on the dark bar"
    );

    set(&browser, cx, "adaptiveDarkMode", serde_json::json!(false));
    assert!(
        fill_is_light(&active_ink(&browser, cx)),
        "turning Adaptive Dark Mode off gives the site its own colour back"
    );
}

#[gpui::test]
fn adaptive_dark_mode_darkens_a_light_meta_theme_color(cx: &mut TestAppContext) {
    let browser = dark_browser(cx);
    set(&browser, cx, "adaptiveDarkMode", serde_json::json!(true));
    show_site(&browser, cx, LIGHT_SITE, RgbaColor::hex(0xF1F3F4));
    assert!(!fill_is_light(&active_ink(&browser, cx)));

    set(
        &browser,
        cx,
        "adaptiveDarkModeSites",
        serde_json::json!({"light.example": false}),
    );
    assert!(
        fill_is_light(&active_ink(&browser, cx)),
        "a site turned off keeps its own light colour"
    );
}

#[gpui::test]
fn adaptive_dark_mode_keeps_a_natively_dark_sites_colour(cx: &mut TestAppContext) {
    let browser = dark_browser(cx);
    set(&browser, cx, "adaptiveDarkMode", serde_json::json!(true));
    let navy = RgbaColor::hex(0x0D1117);
    show_site(&browser, cx, "https://dark.example/", navy);
    let ink = active_ink(&browser, cx);
    assert_eq!(
        ink.fill,
        Some(crate::primitives::theme_bridge::hsla(navy)),
        "a page that is already dark keeps its exact colour"
    );
}

#[gpui::test]
fn a_light_app_appearance_leaves_the_light_toolbar_alone(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    set(&browser, cx, "appearance", serde_json::json!("light"));
    set(&browser, cx, "extendWebsiteColor", serde_json::json!(true));
    set(&browser, cx, "adaptiveDarkMode", serde_json::json!(true));
    show_site(&browser, cx, LIGHT_SITE, RgbaColor::WHITE);
    assert!(fill_is_light(&active_ink(&browser, cx)));
}
