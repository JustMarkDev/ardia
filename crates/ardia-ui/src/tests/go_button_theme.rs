use std::sync::Arc;

use ardia_state::actions::ProfilePatch;
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, ProfileId};
use gpui::{Hsla, TestAppContext};

use super::support::{Browser, FRAME};
use crate::UiHost as _;
use crate::mock::MockUiHost;

fn two_tone(vivid: [f32; 3]) -> Arc<ardia_theme::ProfileTheme> {
    let [r, g, b] = vivid;
    Arc::new(
        serde_json::from_value(serde_json::json!({
            "angle": 135, "grain": 0, "intensity": 0.7, "mode": "auto", "texture": "grain", "translucency": 1,
            "stops": [
                {"color": {"a": 1, "r": r, "g": g, "b": b}, "x": 0.2, "y": 0.3},
                {"color": {"a": 1, "r": 0.02, "g": 0.03, "b": 0.08}, "x": 0.8, "y": 0.7}
            ]
        }))
        .expect("a profile theme"),
    )
}

fn seed(host: &MockUiHost, style: &str, appearance: &str, vivid: [f32; 3]) {
    host.dispatch(Action::UpdateSettings {
        patch: SettingsPatch::new()
            .set("appearance", appearance)
            .set("interfaceStyle", style),
        from_sync: false,
    });
    let profiles: Vec<ProfileId> = host.store().snapshot().profile_order.to_vec();
    for profile in profiles {
        host.dispatch(Action::UpdateProfile {
            profile,
            patch: ProfilePatch {
                theme: Some(Some(two_tone(vivid))),
                ..Default::default()
            },
        });
    }
}

fn go_fill(browser: &Browser, cx: &mut TestAppContext) -> Hsla {
    let bounds = browser.drawn(cx, "command-go");
    let visual = browser.visual(cx);
    visual.run_until_parked();
    let (quads, scale) = browser.update(cx, |_, window, _| {
        (window.painted_quads(), window.scale_factor())
    });
    let near = |a: gpui::ScaledPixels, b: gpui::Pixels| (a.0 / scale - f32::from(b)).abs() < 0.75;
    quads
        .iter()
        .find(|quad| {
            near(quad.bounds.origin.x, bounds.origin.x)
                && near(quad.bounds.origin.y, bounds.origin.y)
                && near(quad.bounds.size.width, bounds.size.width)
                && near(quad.bounds.size.height, bounds.size.height)
        })
        .and_then(|quad| quad.background.as_solid())
        .expect("the Go button paints a fill")
}

#[gpui::test]
fn the_go_button_takes_a_custom_themes_colour_instead_of_the_stock_pink(cx: &mut TestAppContext) {
    for style in ["classic", "glass"] {
        for (appearance, vivid, label) in [
            ("dark", [0.1, 0.25, 0.85], "blue-black, as reported"),
            ("light", [0.15, 0.7, 0.3], "green-black"),
        ] {
            let browser = Browser::open_with(cx, |host| seed(host, style, appearance, vivid));
            browser.redraw(cx);
            browser.keys(cx, "cmd-t");
            browser.typed(cx, "ardia");
            for _ in 0..20 {
                cx.executor().advance_clock(FRAME);
                cx.run_until_parked();
                browser.redraw(cx);
            }
            let shown = go_fill(&browser, cx);
            let (dark, expected) = browser.view(cx, |view| (view.look().dark, view.look().p.go));
            assert_eq!(shown, expected, "{style} {appearance} active Go fill");
            let stock =
                crate::primitives::theme_bridge::hsla(ardia_theme::tokens::roles(dark).go_button);
            let [r, g, b] = vivid;
            let theme =
                crate::primitives::theme_bridge::hsla(ardia_theme::RgbaColor::new(r, g, b, 1.0));
            assert!(
                (shown.h - stock.h).abs() > 0.05,
                "{appearance}, {label}: the Go button no longer paints the stock {stock:?}: {shown:?}"
            );
            assert!(
                (shown.h - theme.h).abs() < 0.02,
                "{appearance}, {label}: the Go button takes the theme's hue: {shown:?} vs {theme:?}"
            );
            browser
                .handle
                .update(cx, |_, window, _| window.remove_window())
                .expect("open");
            cx.run_until_parked();
        }
    }
}
