use ardia_state::settings::SettingsPatch;
use gpui::TestAppContext;
use serde_json::{Value, json};

use super::support::{Browser, InWindow};
use crate::content::toolbar::sidebar_field_row;

fn field_corners(cx: &mut TestAppContext, browser: &Browser) -> Vec<f32> {
    browser.redraw(cx);
    let field = browser.drawn(cx, "arc-address");
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let near = |a: f32, b: gpui::Pixels| (a / scale - f32::from(b)).abs() < 0.75;
        window
            .rendered_scene()
            .quads
            .iter()
            .filter(|quad| {
                near(quad.bounds.origin.x.0, field.origin.x)
                    && near(quad.bounds.origin.y.0, field.origin.y)
                    && near(quad.bounds.size.width.0, field.size.width)
                    && near(quad.bounds.size.height.0, field.size.height)
            })
            .map(|quad| quad.corner_radii.top_left.0 / scale)
            .collect()
    })
}

#[gpui::test]
fn the_sidebar_address_field_takes_the_tab_corner_setting(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let set = |cx: &mut TestAppContext, key: &str, value: Value| {
        browser.patch(cx, SettingsPatch::new().set(key, value));
    };
    set(cx, "addressBar", json!("sidebar"));
    browser.new_tab(cx, "https://site.example/");

    for (chosen, field, button) in [
        (Value::Null, 10.0, 5.0),
        (json!(0), 0.0, 0.0),
        (json!(4), 4.0, 2.0),
        (json!(16), 16.0, 11.0),
        (json!(20), 17.0, 12.0),
        (Value::Null, 10.0, 5.0),
    ] {
        set(cx, "tabCornerRadius", chosen.clone());
        let painted = field_corners(cx, &browser);
        assert!(!painted.is_empty(), "no field fill at {chosen}");
        assert!(
            painted
                .iter()
                .all(|corner| *corner == 0.0 || (corner - field).abs() < 0.01),
            "field corners at {chosen}: {painted:?}"
        );
        let roundest = painted.iter().copied().fold(0.0, f32::max);
        assert!(
            (roundest - field).abs() < 0.01,
            "field corners at {chosen}: {painted:?}"
        );
        let row = sidebar_field_row();
        assert_eq!(row.field_button_radius, button, "{chosen}");
        assert_eq!(row.button_radius, button, "{chosen}");
    }
}
