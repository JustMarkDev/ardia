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

#[gpui::test]
fn compact_new_tab_collapses_back_to_the_search_field(cx: &mut TestAppContext) {
    let browser = open(cx, "classic");
    let pinned = browser.new_tab(cx, "https://pinned.example");
    browser.set_pin(cx, &pinned, Some(ardia_state::model::TabPin::Row));
    browser.new_tab(cx, "https://active.example");
    browser.patch(
        cx,
        SettingsPatch::new()
            .set("newTabOpens", "commandBar")
            .set("newTabCommandBar", "compact"),
    );
    browser.keys(cx, "cmd-t");
    let field_only = browser.drawn(cx, "command-panel");
    assert!(browser.bounds(cx, "command-field").is_some());
    assert!(browser.bounds(cx, "command-go").is_none());
    assert!(browser.bounds(cx, "command-suggestions-viewport").is_none());

    browser.typed(cx, "pinned.example");
    assert!(browser.bounds(cx, "command-go").is_some());
    assert!(browser.bounds(cx, "command-suggestions-viewport").is_some());
    browser.keys(cx, "cmd-a backspace");
    assert_eq!(browser.drawn(cx, "command-panel"), field_only);

    browser.patch(cx, SettingsPatch::new().set("commandBarShowPinned", true));
    assert!(browser.bounds(cx, "command-suggestions-viewport").is_some());
    assert!(browser.bounds(cx, "command-go").is_none());
    browser.patch(cx, SettingsPatch::new().set("commandBarShowPinned", false));
    assert_eq!(browser.drawn(cx, "command-panel"), field_only);
    assert!(browser.bounds(cx, "command-suggestions-viewport").is_none());
}

#[gpui::test]
fn compact_new_tab_tracks_the_page_with_either_sidebar_side(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let browser = open(cx, "classic");
    browser.new_tab(cx, "https://active.example");
    cx.simulate_window_resize(
        browser.handle.into(),
        gpui::size(gpui::px(1380.), gpui::px(850.)),
    );
    for (side, docked) in [("left", true), ("right", true), ("right", false)] {
        browser.patch(
            cx,
            SettingsPatch::new()
                .set("newTabOpens", "commandBar")
                .set("newTabCommandBar", "expanded")
                .set("sidebarSide", side),
        );
        if browser.state().sidebar_shown(browser.window.as_str()) != docked {
            browser.act(
                cx,
                Action::ToggleSidebar {
                    window: browser.window.clone(),
                },
            );
        }
        crate::sidebar::motion_clock::advance(std::time::Duration::from_secs(1));
        browser.redraw(cx);
        let layout = browser.view(cx, |view| view.chrome_layout().unwrap());
        assert_eq!(layout.sidebar.is_some(), docked);
        browser.keys(cx, "cmd-t");
        let expanded = browser.drawn(cx, "command-panel");
        let stable = crate::omnibox::frame::centred_frame(layout.card, layout.width);
        assert_eq!(expanded.left(), crate::scale::px(stable.left));
        browser.keys(cx, "escape");

        browser.patch(cx, SettingsPatch::new().set("newTabCommandBar", "compact"));
        browser.keys(cx, "cmd-t");
        let compact = browser.drawn(cx, "command-panel");
        let page_center = crate::scale::px(layout.card.x + layout.card.w / 2.);
        assert!((compact.center().x - page_center).abs() <= gpui::px(0.5));
        assert_eq!(compact.top(), expanded.top());
        assert_eq!(compact.size.width, expanded.size.width);
        browser.typed(cx, "example");
        let searching = browser.drawn(cx, "command-panel");
        assert_eq!(searching.origin, compact.origin);
        browser.keys(cx, "escape");
    }
}
