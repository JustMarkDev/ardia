use std::sync::Arc;

use ardia_state::actions::ProfilePatch;
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, ProfileId};
use ardia_theme::RgbaColor;
use ardia_theme::theme_file::{base_theme_here, parse_theme_file};
use gpui::{Hsla, TestAppContext, VisualTestContext};

use super::support::{Browser, FRAME};
use crate::UiHost as _;
use crate::mock::MockUiHost;
use crate::primitives::theme_bridge::hsla;

const SELECTED: [&str; 2] = ["#4A4FD8", "#D84A8F"];
const PANEL: [&str; 2] = ["#1E1E1F", "#F2EEE4"];

fn theme_file() -> Option<ardia_theme::theme_file::ThemeRoles> {
    let text = serde_json::json!({
        "dark": {
            "commandBarSelected": SELECTED[0], "panel": PANEL[0],
            "goButton": "#4A4FD8", "onPrimary": "#FFFFFF"
        },
        "light": {"commandBarSelected": SELECTED[1], "panel": PANEL[1]}
    })
    .to_string();
    let parsed = parse_theme_file("arc.json", &text);
    assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
    parsed.roles
}

fn blue_black() -> Arc<ardia_theme::ProfileTheme> {
    Arc::new(
        serde_json::from_value(serde_json::json!({
            "angle": 135, "grain": 0, "intensity": 0.7, "mode": "auto", "texture": "grain", "translucency": 1,
            "stops": [
                {"color": {"a": 1, "r": 0.1, "g": 0.25, "b": 0.85}, "x": 0.2, "y": 0.3},
                {"color": {"a": 1, "r": 0.02, "g": 0.03, "b": 0.08}, "x": 0.8, "y": 0.7}
            ]
        }))
        .expect("a profile theme"),
    )
}

fn seed(host: &MockUiHost, case: Case) {
    let Case {
        appearance,
        placement,
        style,
        profile_theme,
    } = case;
    host.dispatch(Action::UpdateSettings {
        patch: SettingsPatch::new()
            .set("appearance", appearance)
            .set("interfaceStyle", style)
            .set("commandBarPlacement", placement),
        from_sync: false,
    });
    if !profile_theme {
        return;
    }
    let profiles: Vec<ProfileId> = host.store().snapshot().profile_order.to_vec();
    for profile in profiles {
        host.dispatch(Action::UpdateProfile {
            profile,
            patch: ProfilePatch {
                theme: Some(Some(blue_black())),
                ..Default::default()
            },
        });
    }
}

#[derive(Clone, Copy, Debug)]
struct Case {
    appearance: &'static str,
    placement: &'static str,
    style: &'static str,
    profile_theme: bool,
}

fn cases() -> Vec<Case> {
    let mut cases = Vec::new();
    for appearance in ["dark", "light"] {
        for placement in ["field", "centred"] {
            for (style, profile_theme) in [("glass", false), ("classic", false), ("glass", true)] {
                cases.push(Case {
                    appearance,
                    placement,
                    style,
                    profile_theme,
                });
            }
        }
    }
    cases
}

fn open_with_results(case: Case, cx: &mut TestAppContext) -> Browser {
    let browser = Browser::open_with(cx, |host| seed(host, case));
    show_results(&browser, "ardia", cx);
    browser
}

fn show_results(browser: &Browser, query: &str, cx: &mut TestAppContext) {
    browser.redraw(cx);
    browser.keys(cx, "cmd-t");
    browser.typed(cx, query);
    for _ in 0..20 {
        cx.executor().advance_clock(FRAME);
        cx.run_until_parked();
        browser.redraw(cx);
    }
}

fn close(browser: &Browser, cx: &mut TestAppContext) {
    browser
        .handle
        .update(cx, |_, window, _| window.remove_window())
        .expect("open");
    cx.run_until_parked();
}

fn maybe_fill_of(
    browser: &Browser,
    cx: &mut TestAppContext,
    selector: &'static str,
) -> Option<Hsla> {
    let bounds = browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("{selector} is laid out"));
    let visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.run_until_parked();
    let (quads, scale) = browser
        .handle
        .update(cx, |_, window, _| {
            (window.painted_quads(), window.scale_factor())
        })
        .expect("open");
    let near = |a: gpui::ScaledPixels, b: gpui::Pixels| (a.0 / scale - f32::from(b)).abs() < 0.75;
    quads
        .iter()
        .rev()
        .find(|quad| {
            near(quad.bounds.origin.x, bounds.origin.x)
                && near(quad.bounds.origin.y, bounds.origin.y)
                && near(quad.bounds.size.width, bounds.size.width)
                && near(quad.bounds.size.height, bounds.size.height)
                && quad.background.as_solid().is_some_and(|fill| fill.a > 0.0)
        })
        .and_then(|quad| quad.background.as_solid())
}

fn fill_of(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) -> Hsla {
    maybe_fill_of(browser, cx, selector).unwrap_or_else(|| panic!("{selector} paints a fill"))
}

fn same(a: Hsla, b: Hsla) -> bool {
    let a = gpui::Rgba::from(a);
    let b = gpui::Rgba::from(b);
    [a.r - b.r, a.g - b.g, a.b - b.b, a.a - b.a]
        .iter()
        .all(|d| d.abs() < 0.01)
}

fn hex(text: &str) -> Hsla {
    hsla(RgbaColor::hex(
        u32::from_str_radix(text.trim_start_matches('#'), 16).expect("hex"),
    ))
}

#[gpui::test]
fn the_command_bar_paints_a_theme_files_selected_row_and_panel(cx: &mut TestAppContext) {
    let _theme = base_theme_here(theme_file());
    for case in cases() {
        let browser = open_with_results(case, cx);
        let dark = browser.view(cx, |view| view.look().dark);
        assert_eq!(
            dark,
            case.appearance == "dark",
            "{case:?}: the appearance applies"
        );
        let side = usize::from(!dark);
        assert_eq!(
            browser.view(cx, |view| view.panel.selected_index()),
            0,
            "{case:?}: the first row is selected"
        );
        let row = fill_of(&browser, cx, "suggestion-0");
        assert!(
            same(row, hex(SELECTED[side])),
            "{case:?}: the selected row paints commandBarSelected {}: {row:?}",
            SELECTED[side]
        );
        let panel = fill_of(&browser, cx, "command-panel");
        assert!(
            same(panel, hex(PANEL[side])),
            "{case:?}: the panel paints the theme's panel {}: {panel:?}",
            PANEL[side]
        );
        close(&browser, cx);
    }
}

#[gpui::test]
fn without_a_theme_file_the_command_bar_keeps_its_stock_panel(cx: &mut TestAppContext) {
    let _theme = base_theme_here(None);
    for case in cases() {
        let browser = open_with_results(case, cx);
        let dark = browser.view(cx, |view| view.look().dark);
        let stock = ardia_theme::tokens::roles(dark);
        let panel = fill_of(&browser, cx, "command-panel");
        assert!(
            same(panel, hsla(stock.ntp_bar_solid)),
            "{case:?}: the stock panel stays {}: {panel:?}",
            stock.ntp_bar_solid.to_hex()
        );
        let row = fill_of(&browser, cx, "suggestion-0");
        let tint = browser.view(cx, |view| view.look().theme.command_bar_selected());
        assert!(
            same(row, hsla(tint)),
            "{case:?}: the selected row keeps the profile tint: {row:?}"
        );
        assert_ne!(
            tint, stock.command_bar_selected,
            "{case:?}: the profile colour still tints the selected row"
        );
        close(&browser, cx);
    }
}

#[gpui::test]
fn selected_row_omits_selection_marker_while_keeping_custom_fill(cx: &mut TestAppContext) {
    let rgba = |color: Hsla| {
        let c = color.to_rgb();
        RgbaColor::new(c.r, c.g, c.b, c.a)
    };
    for (light, dark) in [("#D84A8F", "#4A4FD8"), ("#00000020", "#FFFFFFE0")] {
        let text = serde_json::json!({
            "light": {"commandBarSelected": light, "ntpBarSolid": "#FFFFFF"},
            "dark": {"commandBarSelected": dark, "ntpBarSolid": "#000000"}
        });
        let file = parse_theme_file("selection.json", &text.to_string());
        assert!(file.problems.is_empty(), "{:?}", file.problems);
        let _theme = base_theme_here(file.roles);
        for case in cases() {
            let browser = open_with_results(case, cx);
            let fill = rgba(fill_of(&browser, cx, "suggestion-0"));
            let expected = match case.appearance {
                "dark" => dark,
                _ => light,
            };
            assert_eq!(fill.to_hex(), expected, "{case:?}");
            assert!(
                browser.bounds(cx, "suggestion-selection").is_none(),
                "{case:?}: selected row must not render a vertical selection marker"
            );
            close(&browser, cx);
        }
    }
}

#[gpui::test]
fn selection_highlight_follows_the_keyboard_without_moving_results_or_rendering_marker(
    cx: &mut TestAppContext,
) {
    let _theme = base_theme_here(None);
    let browser = Browser::open(cx);
    show_results(&browser, "example.com", cx);
    let first = browser.bounds(cx, "suggestion-0").unwrap();
    let next = browser.bounds(cx, "suggestion-1").unwrap();
    let expected = hsla(browser.view(cx, |view| view.look().theme.command_bar_selected()));
    assert!(browser.bounds(cx, "suggestion-selection").is_none());
    assert!(same(fill_of(&browser, cx, "suggestion-0"), expected));
    assert!(maybe_fill_of(&browser, cx, "suggestion-1").is_none());
    browser.keys(cx, "down");
    browser.redraw(cx);
    assert_eq!(browser.view(cx, |view| view.panel.selected_index()), 1);
    assert!(browser.bounds(cx, "suggestion-selection").is_none());
    assert!(maybe_fill_of(&browser, cx, "suggestion-0").is_none());
    assert!(same(fill_of(&browser, cx, "suggestion-1"), expected));
    assert_eq!(browser.bounds(cx, "suggestion-0"), Some(first));
    assert_eq!(browser.bounds(cx, "suggestion-1"), Some(next));
    browser.keys(cx, "up");
    browser.redraw(cx);
    assert_eq!(browser.view(cx, |view| view.panel.selected_index()), 0);
    assert!(browser.bounds(cx, "suggestion-selection").is_none());
    assert!(same(fill_of(&browser, cx, "suggestion-0"), expected));
    assert!(maybe_fill_of(&browser, cx, "suggestion-1").is_none());
    assert_eq!(browser.bounds(cx, "suggestion-0"), Some(first));
    assert_eq!(browser.bounds(cx, "suggestion-1"), Some(next));
}
