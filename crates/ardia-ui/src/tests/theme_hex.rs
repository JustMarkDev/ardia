use std::sync::Arc;

use ardia_state::Action;
use ardia_state::ProfileId;
use ardia_state::actions::ProfilePatch;
use ardia_theme::ProfileTheme;
use ardia_theme::profile_theme::{PAD_LIGHTNESS, ThemeStop, pad_color, pad_position};
use gpui::{
    ClipboardItem, Modifiers, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point,
    px,
};

use super::support::settings_window;
use crate::UiHost;
use crate::tests::support::{Browser, chord};

const SETTINGS_HEX: &str = "settings-theme-hex";

fn open_settings_editor(browser: &Browser, cx: &mut TestAppContext) -> VisualTestContext {
    let shared: Arc<dyn UiHost> = browser.host.clone();
    let handle = settings_window(cx, shared);
    cx.run_until_parked();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.update(|window, _| window.activate_window());
    let pane = visual
        .debug_bounds("settings-pane:Profiles")
        .expect("the Profiles pane is listed");
    visual.simulate_click(pane.center(), Modifiers::none());
    visual.run_until_parked();
    let content = visual
        .debug_bounds("settings-card")
        .expect("the settings card");
    visual.simulate_event(ScrollEvent {
        position: content.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-450.))),
        ..ScrollEvent::default()
    });
    visual.run_until_parked();
    super::settings_profiles::open_color_controls(&mut visual);
    visual
}

fn focus(visual: &mut VisualTestContext, selector: &str) {
    let field = visual
        .update(|window, _| window.debug_bounds(selector))
        .unwrap_or_else(|| panic!("the {selector} field is shown"));
    visual.simulate_click(field.center(), Modifiers::none());
    visual.run_until_parked();
}

fn keys(visual: &mut VisualTestContext, strokes: &str) {
    visual.simulate_keystrokes(&chord(strokes));
    visual.run_until_parked();
}

fn field_text(visual: &mut VisualTestContext) -> String {
    visual.write_to_clipboard(ClipboardItem::new_string(String::new()));
    keys(visual, "cmd-a cmd-c");
    visual
        .read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap_or_default()
}

fn retype(visual: &mut VisualTestContext, text: &str) {
    keys(visual, "cmd-a");
    visual.simulate_input(text);
    visual.run_until_parked();
}

fn stored(browser: &Browser, profile: &ProfileId) -> Option<ProfileTheme> {
    browser
        .state()
        .profile(profile.as_str())
        .and_then(|p| p.theme.as_deref().cloned())
}

fn first_stop_hex(browser: &Browser, profile: &ProfileId) -> Option<String> {
    stored(browser, profile).map(|t| t.look.stops[0].color.to_rgba().to_hex_rgb())
}

fn assert_knob_on_colour(browser: &Browser, profile: &ProfileId) {
    let theme = stored(browser, profile).expect("a stored theme");
    let stop = theme.look.stops[0];
    let (x, y) = pad_position(stop.color);
    assert!(
        (stop.x - x).abs() < 1e-9 && (stop.y - y).abs() < 1e-9,
        "the pad knob sits on the typed colour: ({}, {}) vs ({x}, {y})",
        stop.x,
        stop.y
    );
}

#[gpui::test]
fn settings_hex_field_shows_the_selected_stop_and_applies_typed_hex(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = browser.state().profile_order[0].clone();
    let swatch = browser
        .state()
        .profile(profile.as_str())
        .expect("a profile")
        .color
        .preset()
        .spec()
        .swatch;
    let preset = swatch.to_hex_rgb();
    let mut visual = open_settings_editor(&browser, cx);

    focus(&mut visual, SETTINGS_HEX);
    assert_eq!(
        field_text(&mut visual),
        preset,
        "the hex field shows the selected stop of the untouched preset"
    );
    keys(&mut visual, "enter");
    assert!(
        stored(&browser, &profile).is_none(),
        "committing the unchanged colour keeps the preset untouched"
    );

    retype(&mut visual, "#1a2");
    assert_eq!(
        field_text(&mut visual),
        "#1a2",
        "a half-typed draft is never snapped back"
    );
    assert!(
        stored(&browser, &profile).is_none(),
        "a three-digit draft does not apply while typing"
    );
    keys(&mut visual, "right");
    visual.simulate_input("b3c");
    visual.run_until_parked();
    assert_eq!(
        first_stop_hex(&browser, &profile).as_deref(),
        Some("#1A2B3C"),
        "a complete #RRGGBB applies while typing"
    );
    assert_knob_on_colour(&browser, &profile);
    assert_eq!(
        field_text(&mut visual),
        "#1a2b3c",
        "the applied draft stays as typed"
    );
    keys(&mut visual, "enter");
    assert_eq!(
        field_text(&mut visual),
        "#1A2B3C",
        "Enter normalises the field"
    );

    retype(&mut visual, "F80");
    keys(&mut visual, "enter");
    assert_eq!(
        first_stop_hex(&browser, &profile).as_deref(),
        Some("#FF8800")
    );
    assert_knob_on_colour(&browser, &profile);
    assert_eq!(field_text(&mut visual), "#FF8800");

    visual.write_to_clipboard(ClipboardItem::new_string("  3b82f6 ".into()));
    keys(&mut visual, "cmd-a cmd-v");
    assert_eq!(
        first_stop_hex(&browser, &profile).as_deref(),
        Some("#3B82F6"),
        "pasted hex without # applies"
    );
    keys(&mut visual, "enter");
    assert_eq!(field_text(&mut visual), "#3B82F6");
}

#[gpui::test]
fn settings_hex_field_reverts_invalid_text_on_enter_escape_and_blur(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = browser.state().profile_order[0].clone();
    let mut visual = open_settings_editor(&browser, cx);
    focus(&mut visual, SETTINGS_HEX);
    retype(&mut visual, "#123456");
    keys(&mut visual, "enter");
    let before = stored(&browser, &profile).expect("a stored theme");

    retype(&mut visual, "#12345g");
    keys(&mut visual, "enter");
    assert_eq!(
        field_text(&mut visual),
        "#123456",
        "Enter reverts invalid text"
    );

    retype(&mut visual, "#12");
    keys(&mut visual, "escape");
    assert_eq!(
        field_text(&mut visual),
        "#123456",
        "Escape reverts the draft"
    );

    retype(&mut visual, "nope");
    visual.update(|window, cx| window.blur(cx));
    visual.run_until_parked();
    focus(&mut visual, SETTINGS_HEX);
    assert_eq!(
        field_text(&mut visual),
        "#123456",
        "blur reverts invalid text"
    );
    assert_eq!(
        stored(&browser, &profile),
        Some(before),
        "invalid text never reaches the stored theme"
    );
}

#[gpui::test]
fn settings_hex_field_follows_the_colour_pad(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = browser.state().profile_order[0].clone();
    let mut visual = open_settings_editor(&browser, cx);
    let pad = visual.debug_bounds("theme-pad").expect("the colour pad");
    visual.simulate_click(
        point(pad.left() + pad.size.width * 0.2, pad.center().y),
        Modifiers::none(),
    );
    visual.run_until_parked();
    let picked = first_stop_hex(&browser, &profile).expect("the pad stored a colour");
    focus(&mut visual, SETTINGS_HEX);
    assert_eq!(
        field_text(&mut visual),
        picked,
        "the hex field follows the pad"
    );
}

fn open_personalize(browser: &Browser, cx: &mut TestAppContext) -> VisualTestContext {
    browser.keys(cx, "cmd-t");
    browser.redraw(cx);
    let mut visual = browser.visual(cx);
    let button = visual
        .debug_bounds("ntp-customize")
        .expect("Personalize button");
    visual.simulate_click(button.center(), Modifiers::none());
    visual.run_until_parked();
    super::settings_profiles::open_color_controls(&mut visual);
    visual
}

fn personalize_hex(browser: &Browser) -> String {
    format!("personalize-theme:{}-hex", browser.window.as_str())
}

fn stop_hexes(browser: &Browser, profile: &ProfileId) -> Vec<String> {
    stored(browser, profile)
        .map(|t| {
            t.look
                .stops
                .iter()
                .map(|s| s.color.to_rgba().to_hex_rgb())
                .collect()
        })
        .unwrap_or_default()
}

#[gpui::test]
fn personalize_hex_field_applies_typed_hex(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = browser.state().profile_order[0].clone();
    let mut visual = open_personalize(&browser, cx);

    focus(&mut visual, &personalize_hex(&browser));
    retype(&mut visual, "#0a7");
    keys(&mut visual, "enter");
    assert_eq!(
        first_stop_hex(&browser, &profile).as_deref(),
        Some("#00AA77")
    );
    assert_knob_on_colour(&browser, &profile);
    assert_eq!(field_text(&mut visual), "#00AA77");
}

#[gpui::test]
fn personalize_clicking_the_panel_commits_the_hex_draft(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = browser.state().profile_order[0].clone();
    let mut visual = open_personalize(&browser, cx);
    focus(&mut visual, &personalize_hex(&browser));
    retype(&mut visual, "#0a7");
    assert!(
        stored(&browser, &profile).is_none(),
        "a three-digit draft waits for Enter or blur"
    );

    let panel = visual
        .debug_bounds("personalize-panel")
        .expect("the Personalize panel");
    let padding = point(
        panel.left() + px(PANEL_INSET),
        panel.top() + px(PANEL_INSET),
    );
    visual.simulate_click(padding, Modifiers::none());
    visual.run_until_parked();

    assert_eq!(
        first_stop_hex(&browser, &profile).as_deref(),
        Some("#00AA77"),
        "clicking the panel padding blurs the field and commits the draft"
    );
    assert!(
        visual.debug_bounds("personalize-panel").is_some(),
        "clicking inside the panel keeps it open"
    );
    focus(&mut visual, &personalize_hex(&browser));
    assert_eq!(field_text(&mut visual), "#00AA77");
}

const PANEL_INSET: f32 = 8.0;

fn twin_stop_theme(browser: &Browser) -> (ProfileTheme, String) {
    let profile = browser.state().profile_order[0].clone();
    let swatch = browser
        .state()
        .profile(profile.as_str())
        .expect("a profile")
        .color
        .preset()
        .spec()
        .swatch;
    let mut theme = ProfileTheme::starting(swatch);
    let twin = pad_color(0.8, 0.5, PAD_LIGHTNESS);
    theme.look.stops = vec![
        ThemeStop {
            color: twin,
            x: 0.2,
            y: 0.5,
        },
        ThemeStop {
            color: twin,
            x: 0.8,
            y: 0.5,
        },
    ];
    (theme, twin.to_rgba().to_hex_rgb())
}

#[gpui::test]
fn a_hex_draft_never_lands_on_another_stop_with_the_same_colour(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = browser.state().profile_order[0].clone();
    let (theme, twin) = twin_stop_theme(&browser);
    browser.act(
        cx,
        Action::UpdateProfile {
            profile: profile.clone(),
            patch: ProfilePatch {
                theme: Some(Some(Arc::new(theme))),
                ..ProfilePatch::default()
            },
        },
    );
    let mut visual = open_settings_editor(&browser, cx);
    focus(&mut visual, SETTINGS_HEX);
    assert_eq!(field_text(&mut visual), twin, "stop A is selected");
    retype(&mut visual, "123");

    let pad = visual.debug_bounds("theme-pad").expect("the colour pad");
    let second_knob = point(
        pad.left() + pad.size.width * 0.8,
        pad.top() + pad.size.height * 0.5,
    );
    visual.simulate_click(second_knob, Modifiers::none());
    visual.run_until_parked();
    keys(&mut visual, "enter");

    assert_eq!(
        stop_hexes(&browser, &profile),
        vec![twin.clone(), twin.clone()],
        "the draft typed on stop A never writes stop B"
    );
    focus(&mut visual, SETTINGS_HEX);
    keys(&mut visual, "cmd-z");
    assert_eq!(
        field_text(&mut visual),
        twin,
        "undo cannot bring stop A's draft back onto stop B"
    );
}

#[gpui::test]
fn a_hex_draft_never_lands_on_another_profile_with_the_same_colour(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.state().profile_order[0].clone();
    let colour = browser
        .state()
        .profile(first.as_str())
        .expect("a profile")
        .color
        .preset();
    browser.create_profile(cx, "Work", Some(colour));
    let second = browser.state().profile_order[1].clone();
    let mut visual = open_personalize(&browser, cx);
    focus(&mut visual, &personalize_hex(&browser));
    retype(&mut visual, "123");

    browser.switch_profile(cx, &second);
    browser.redraw(cx);
    let field = personalize_hex(&browser);
    assert!(
        visual
            .update(|window, _| window.debug_bounds(&field))
            .is_some(),
        "the Personalize hex field stays up across the profile switch"
    );
    keys(&mut visual, "enter");

    assert!(
        stored(&browser, &second).is_none(),
        "the draft typed for one profile never writes the next profile's theme"
    );
    assert!(
        stored(&browser, &first).is_none(),
        "the abandoned draft never writes the profile it was typed for either"
    );
}

#[gpui::test]
fn personalize_side_row_shares_the_panel_content_edges(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let mut visual = open_personalize(&browser, cx);
    let side = visual
        .debug_bounds("personalize-side")
        .expect("the sidebar side control");
    let sidebar_card = visual
        .debug_bounds("personalize-layout-sidebar")
        .expect("the sidebar layout card");
    let top_card = visual
        .debug_bounds("personalize-layout-top")
        .expect("the classic layout card");
    assert!(
        (f32::from(side.right()) - f32::from(top_card.right())).abs() < 0.5,
        "the Left/Right control ends on the cards' right edge ({:?} vs {:?})",
        side.right(),
        top_card.right()
    );
    assert!(sidebar_card.left() <= side.left());
}
