use std::sync::Arc;

use gpui::TestAppContext;

use crate::tests::support::{Browser, setting};

fn page_with_bar(cx: &mut TestAppContext, settings: &[(&str, &str)]) -> Browser {
    let browser = Browser::open(cx);
    for (key, value) in settings {
        setting(&browser, cx, key, *value);
    }
    browser.new_tab(cx, "https://quiet.test/page");
    browser.redraw(cx);
    browser
}

fn sidebar_kept_across_cmd_l(browser: &Browser, cx: &mut TestAppContext) -> bool {
    let before = browser.view(cx, |view| view.sidebar_drawn().unwrap());
    browser.keys(cx, "cmd-l");
    browser.view(cx, |view| {
        assert!(view.panel().is_open());
        view.sidebar_drawn()
            .is_some_and(|drawn| Arc::ptr_eq(&before, &drawn))
    })
}

#[gpui::test]
fn opening_the_centred_bar_over_a_page_reuses_an_unchanged_sidebar(cx: &mut TestAppContext) {
    let browser = page_with_bar(cx, &[("commandBarPlacement", "centred")]);
    assert!(sidebar_kept_across_cmd_l(&browser, cx));
    assert!(browser.bounds(cx, "command-panel").is_some());
    browser.keys(cx, "escape");
    browser.view(cx, |view| assert!(!view.panel().is_open()));
}

#[gpui::test]
fn opening_the_toolbar_panel_over_a_page_reuses_an_unchanged_sidebar(cx: &mut TestAppContext) {
    let browser = page_with_bar(cx, &[]);
    assert!(sidebar_kept_across_cmd_l(&browser, cx));
    browser.view(cx, |view| {
        assert_eq!(view.panel().variant, crate::omnibox::frame::Variant::Panel);
    });
}

#[gpui::test]
fn opening_the_bar_from_the_sidebar_field_still_redraws_the_sidebar(cx: &mut TestAppContext) {
    let browser = page_with_bar(cx, &[("addressBar", "sidebar")]);
    assert!(!sidebar_kept_across_cmd_l(&browser, cx));
}

#[gpui::test]
fn centred_command_layer_preserves_panes_and_focus(cx: &mut TestAppContext) {
    use gpui::Focusable as _;

    let browser = page_with_bar(cx, &[("commandBarPlacement", "centred")]);
    browser.keys(cx, "escape");
    browser.settle_rows(cx);
    let counts =
        |cx: &mut TestAppContext| browser.update(cx, |view, _, cx| view.pane_render_counts(cx));
    let before = counts(cx);
    browser.keys(cx, "cmd-l");
    assert!(browser.bounds(cx, "command-panel").is_some());
    browser.update(cx, |view, window, cx| {
        assert!(view.panel.input.focus_handle(cx).is_focused(window));
        assert!(view.overlay_state.occludes_page);
        assert_eq!(view.applied_revision, view.host.store().current().0);
    });
    assert_eq!(before, counts(cx));
    browser.keys(cx, "escape");
    assert!(browser.bounds(cx, "command-panel").is_none());
    browser.view(cx, |view| assert!(!view.overlay_state.occludes_page));
    browser.keys(cx, "cmd-l");
    assert!(browser.bounds(cx, "command-panel").is_some());
    let page = browser.drawn(cx, "page");
    browser.click_at(
        cx,
        page.bottom_right() - gpui::point(gpui::px(10.), gpui::px(10.)),
    );
    assert!(browser.bounds(cx, "command-panel").is_none());
    browser.view(cx, |view| assert!(!view.overlay_state.occludes_page));
}

#[gpui::test]
fn toolbar_panel_animation_only_draws_the_overlay(cx: &mut TestAppContext) {
    use crate::sidebar::motion_clock;
    use crate::tests::support::{SteppedClock, advance_frames};

    let _clock = SteppedClock::start();
    let browser = page_with_bar(cx, &[]);
    browser.keys(cx, "escape");
    browser.settle_rows(cx);
    browser.keys(cx, "cmd-l");
    let mut draws = Vec::new();
    for _ in 0..7 {
        motion_clock::advance(std::time::Duration::from_millis(16));
        advance_frames(&browser, cx, 1);
        draws.push(browser.update(cx, |view, _, cx| view.pane_render_counts(cx)));
    }
    assert!(browser.bounds(cx, "command-panel").is_some());
    assert_eq!(draws[1], draws[6], "{draws:?}");
}
