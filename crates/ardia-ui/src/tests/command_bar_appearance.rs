use ardia_state::Action;
use ardia_state::settings::SettingsPatch;
use gpui::{Hsla, TestAppContext, WindowAppearance};

use super::support::{Browser, OpenWindow};
use crate::UiHost as _;
use crate::mock::MockUiHost;

fn follow_system_appearance(host: &MockUiHost) {
    host.dispatch(Action::UpdateSettings {
        patch: SettingsPatch::new().set("appearance", "auto"),
        from_sync: false,
    });
}

fn bar_text_against_theme(browser: &Browser, cx: &mut TestAppContext) -> (bool, Hsla, Hsla) {
    browser.handle.read_view(cx, |view, app| {
        assert!(view.panel.is_open(), "the command bar is open");
        let wanted = crate::omnibox::view::field_style(&view.look, view.panel.variant);
        (
            view.look.dark,
            view.panel.input.read(app).style().text,
            wanted.text,
        )
    })
}

#[gpui::test]
fn the_command_bar_text_follows_a_dark_appearance_reported_after_it_opened(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open_with(cx, follow_system_appearance);
    browser.keys(cx, "cmd-t");
    browser.redraw(cx);
    let (dark, typed, _) = bar_text_against_theme(&browser, cx);
    assert!(
        !dark,
        "the window starts light, as Linux does before the portal answers"
    );
    let light_text = typed;

    let visual = browser.visual(cx);
    visual.simulate_appearance_change(WindowAppearance::Dark);
    visual.run_until_parked();
    browser.typed(cx, "dark query");

    let (dark, typed, wanted) = bar_text_against_theme(&browser, cx);
    assert!(dark, "the look follows the dark appearance");
    assert_ne!(
        typed, light_text,
        "the typed text left the light theme's colour"
    );
    assert_eq!(
        typed, wanted,
        "the typed text takes the dark theme's text colour"
    );
}
