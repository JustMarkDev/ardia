use ardia_state::Action;
use ardia_state::settings::SettingsPatch;
use gpui::{Bounds, Pixels, TestAppContext};

use super::support::{Browser, settle};
use crate::host::UiHost as _;

fn open(cx: &mut TestAppContext, style: &str) -> Browser {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("interfaceStyle", style),
            from_sync: false,
        },
    );
    browser.redraw(cx);
    browser
}

fn show_new_tab_bar(browser: &Browser, cx: &mut TestAppContext) {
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
    settle(browser, cx);
}

fn show_command_panel(browser: &Browser, cx: &mut TestAppContext) {
    browser.new_tab(cx, "https://news.example/story");
    settle(browser, cx);
    browser.keys(cx, "cmd-l");
    settle(browser, cx);
}

fn footer_controls(browser: &Browser, cx: &mut TestAppContext, label: &str) -> [Bounds<Pixels>; 3] {
    [
        &["command-add"][..],
        &["command-mic", "ntp-mic"],
        &["command-go"],
    ]
    .map(|ids| {
        ids.iter()
            .find_map(|id| browser.bounds(cx, id))
            .unwrap_or_else(|| panic!("{label}: one of {ids:?} is drawn"))
    })
}

fn assert_even_footer(label: &str, bar: Bounds<Pixels>, controls: [Bounds<Pixels>; 3]) {
    let [add, mic, go] = controls;
    let heights = controls.map(|control| f32::from(control.size.height));
    assert_eq!(heights, [f32::from(crate::scale::px(32.)); 3], "{label}");
    assert!(
        (f32::from(mic.size.width) - heights[0]).abs() < 0.01,
        "{label}: the mic is a circle as tall as its neighbours, got {mic:?}"
    );
    let left = f32::from(add.left() - bar.left());
    let right = f32::from(bar.right() - go.right());
    let bottom = f32::from(bar.bottom() - add.bottom());
    assert!(
        (left - right).abs() <= 0.5 && (left - bottom).abs() <= 0.5,
        "{label}: the footer sits the same distance from the left, right and bottom edges, got {left} / {right} / {bottom}"
    );
}

#[gpui::test]
fn the_command_bar_footer_is_evenly_inset_with_matching_controls(cx: &mut TestAppContext) {
    for style in ["glass", "classic"] {
        let browser = open(cx, style);
        show_new_tab_bar(&browser, cx);
        let label = format!("{style} new tab bar");
        let bar = browser
            .bounds(cx, "command-panel")
            .or_else(|| browser.bounds(cx, "ntp-bar"))
            .unwrap_or_else(|| panic!("{label}: the bar is drawn"));
        assert_even_footer(&label, bar, footer_controls(&browser, cx, &label));

        let browser = open(cx, style);
        show_command_panel(&browser, cx);
        let label = format!("{style} command panel");
        let bar = browser
            .bounds(cx, "command-panel")
            .unwrap_or_else(|| panic!("{label}: the panel is drawn"));
        assert_even_footer(&label, bar, footer_controls(&browser, cx, &label));
    }
}
