use ardia_state::settings::SettingsPatch;
use gpui::{InputEvent as _, Modifiers, MouseButton, TestAppContext, WindowAppearance};

use super::support::{Browser, InWindow, id_selector, top_strip};
use crate::window::chrome::TabDrag;

const VISIBLE_LIGHTNESS_STEP: f32 = 0.03;
const GHOST_WIDTH: f32 = 200.;

fn lifted_fill(cx: &mut TestAppContext, appearance: &str) -> (gpui::Hsla, gpui::Hsla) {
    let browser: Browser = top_strip(cx);
    browser.patch(cx, SettingsPatch::new().set("appearance", appearance));
    browser.new_tab(cx, "https://a.example");
    let tab = browser.new_tab(cx, "https://b.example");
    browser.rest_strip(cx);
    let start = browser
        .bounds(cx, id_selector("strip-tab", tab.as_str()))
        .expect("the strip tab is drawn")
        .center();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(start, None, Modifiers::none());
    visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    let fill = cx.in_window(browser.handle.into(), |_, window, cx| {
        for step in 1..=8 {
            window.dispatch_event(
                gpui::MouseMoveEvent {
                    position: start + gpui::point(gpui::px(6. * step as f32), gpui::px(0.)),
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Modifiers::none(),
                }
                .to_platform_input(),
                cx,
            );
        }
        cx.active_drag_value::<TabDrag>().map(|drag| drag.fill)
    });
    let fill = fill.expect("dragging a strip tab lifts a TabDrag");
    let painted = cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        window.painted_quads().iter().any(|quad| {
            quad.background.as_solid() == Some(fill)
                && (quad.bounds.size.width.0 / scale - GHOST_WIDTH).abs() < 0.5
        })
    });
    assert!(painted, "the lifted ghost paints its face in the drag fill");
    let mode = if appearance == "dark" {
        WindowAppearance::Dark
    } else {
        WindowAppearance::Light
    };
    let look = crate::look::Look::new(&browser.state(), browser.window.as_str(), mode);
    let [top, bottom] = look.theme.window_tint;
    let ground = crate::primitives::theme_bridge::hsla(ardia_theme::RgbaColor {
        r: (top.r + bottom.r) / 2.0,
        g: (top.g + bottom.g) / 2.0,
        b: (top.b + bottom.b) / 2.0,
        a: 1.0,
    });
    (fill, ground)
}

#[gpui::test]
fn a_lifted_strip_tab_stands_off_a_light_strip(cx: &mut TestAppContext) {
    stands_off(cx, "light");
}

#[gpui::test]
fn a_lifted_strip_tab_stands_off_a_dark_strip(cx: &mut TestAppContext) {
    stands_off(cx, "dark");
}

fn stands_off(cx: &mut TestAppContext, appearance: &str) {
    let (fill, ground) = lifted_fill(cx, appearance);
    assert_eq!(
        fill.a, 1.0,
        "the ghost face is opaque, not a see-through wash"
    );
    assert!(
        (fill.l - ground.l).abs() >= VISIBLE_LIGHTNESS_STEP,
        "the {appearance} ghost reads against the strip: fill {fill:?} ground {ground:?}"
    );
}
