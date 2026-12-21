use std::sync::Arc;

use ardia_state::actions::ProfilePatch;
use ardia_state::{Action, ProfileId};
use gpui::{Modifiers, TestAppContext, point, px};

use super::support::{Browser, InWindow};
use crate::UiHost as _;
use crate::mock::MockUiHost;

fn green_theme() -> Arc<ardia_theme::ProfileTheme> {
    let green = serde_json::json!({"a": 1, "r": 0.239, "g": 0.741, "b": 0.471});
    Arc::new(
        serde_json::from_value(serde_json::json!({
            "angle": 135, "grain": 0, "intensity": 1, "mode": "dark", "texture": "grain", "translucency": 0,
            "stops": [
                {"color": green, "x": 0.3, "y": 0.3},
                {"color": green, "x": 0.7, "y": 0.7}
            ]
        }))
        .expect("a profile theme"),
    )
}

fn theme_every_profile(host: &MockUiHost) {
    let profiles: Vec<ProfileId> = host.store().snapshot().profile_order.to_vec();
    for profile in profiles {
        host.dispatch(Action::UpdateProfile {
            profile,
            patch: ProfilePatch {
                theme: Some(Some(green_theme())),
                ..Default::default()
            },
        });
    }
}

struct Spaces {
    window: bool,
    panel: bool,
}

fn colour_spaces(browser: &Browser, cx: &mut TestAppContext) -> Spaces {
    browser.visual(cx).set_composites_visual_effects(true);
    browser.keys(cx, "cmd-s");
    browser.update(cx, |view, _, _| view.snap_dock(0.0));
    browser.redraw(cx);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(point(px(300.), px(400.)), None, Modifiers::none());
    visual.simulate_mouse_move(point(px(1.), px(400.)), None, Modifiers::none());
    visual.run_until_parked();
    browser.update(cx, |view, _, _| view.peek.snap(1.0));
    browser.redraw(cx);
    let panel = browser.drawn(cx, "peek-sidebar");
    let (window, page_radius) = browser.view(cx, |view| {
        let window = view
            .backdrop
            .shown()
            .map(|spec| spec.display_p3)
            .expect("a window backdrop");
        let page_radius = view.chrome_layout().expect("a window layout").frame.radius;
        (window, page_radius)
    });
    let panel = cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let near =
            |a: gpui::ScaledPixels, b: gpui::Pixels| (a.0 / scale - f32::from(b)).abs() <= 1.0;
        window
            .rendered_scene()
            .visual_effect_regions
            .iter()
            .find(|region| {
                near(region.bounds.origin.x, panel.origin.x)
                    && near(region.bounds.origin.y, panel.origin.y)
                    && near(region.bounds.size.width, panel.size.width)
                    && near(region.bounds.size.height, panel.size.height)
            })
            .inspect(|region| {
                assert!(
                    !region.continuous,
                    "the sidebar matches the page's circular curve"
                );
                let radii = region.corner_radii;
                assert!(
                    [
                        radii.top_left,
                        radii.top_right,
                        radii.bottom_right,
                        radii.bottom_left
                    ]
                    .into_iter()
                    .all(|radius| near(radius, px(page_radius))),
                    "the sidebar's corners {radii:?} match the page's {page_radius} pt radius"
                );
                assert!(
                    window.rendered_scene().quads.iter().any(|quad| {
                        quad.bounds == region.bounds
                            && quad.background.as_solid().is_none()
                            && !quad.background.is_transparent()
                    }),
                    "the pixels around the native cutout need the sidebar gradient"
                );
            })
            .and_then(|region| region.layers.as_deref().map(|layers| layers.display_p3))
            .expect("the hover sidebar's material carries the theme layers")
    });
    Spaces { window, panel }
}

#[gpui::test]
fn the_hover_sidebar_paints_a_custom_theme_in_the_same_colour_space_as_the_window(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open_with(cx, theme_every_profile);
    let spaces = colour_spaces(&browser, cx);
    assert!(
        !spaces.window,
        "a custom theme's colours are sRGB in the window backdrop"
    );
    assert_eq!(
        spaces.panel, spaces.window,
        "the hover sidebar reads the same sRGB values, so #3DBD78 doesn't turn #00BF71 when the tabs collapse"
    );
}

#[gpui::test]
fn the_hover_sidebar_keeps_display_p3_for_a_preset_colour(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let spaces = colour_spaces(&browser, cx);
    assert!(spaces.window, "preset tints are Display P3 values");
    assert_eq!(spaces.panel, spaces.window);
}

#[gpui::test]
fn the_hover_sidebar_sits_in_the_page_frame_with_the_pages_circular_corners_at_every_frame(
    cx: &mut TestAppContext,
) {
    let mut problems = Vec::new();
    for frame in [0u8, 1, 5, 9, 12] {
        let browser = Browser::open(cx);
        browser.patch(
            cx,
            ardia_state::settings::SettingsPatch::new().set("pageFrame", frame),
        );
        browser.visual(cx).set_composites_visual_effects(true);
        browser.keys(cx, "cmd-s");
        browser.update(cx, |view, _, _| view.snap_dock(0.0));
        browser.redraw(cx);
        let mut visual = browser.visual(cx);
        visual.simulate_mouse_move(point(px(300.), px(400.)), None, Modifiers::none());
        visual.simulate_mouse_move(point(px(1.), px(400.)), None, Modifiers::none());
        visual.run_until_parked();
        browser.update(cx, |view, _, _| view.peek.snap(1.0));
        browser.redraw(cx);
        let panel = browser.drawn(cx, "peek-sidebar");
        let (inset, radius, window_height) = browser.view(cx, |view| {
            let layout = view.chrome_layout().expect("a window layout");
            (layout.frame.inset, layout.frame.radius, layout.height)
        });
        assert_eq!(inset, f32::from(frame), "frame {frame}");
        let gaps = [
            f32::from(panel.origin.x),
            f32::from(panel.origin.y),
            window_height - f32::from(panel.origin.y) - f32::from(panel.size.height),
        ];
        if gaps != [inset; 3] {
            problems.push(format!(
                "frame {frame}: left, top and bottom gaps are {gaps:?}, not {inset}"
            ));
        }
        let region = cx.in_window(browser.handle.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let scale = window.scale_factor();
            window
                .rendered_scene()
                .visual_effect_regions
                .iter()
                .find(|region| {
                    (region.bounds.origin.x.0 / scale - f32::from(panel.origin.x)).abs() <= 1.0
                        && (region.bounds.size.height.0 / scale - f32::from(panel.size.height))
                            .abs()
                            <= 1.0
                })
                .map(|region| {
                    let radii = region.corner_radii;
                    (
                        region.continuous,
                        [
                            radii.top_left,
                            radii.top_right,
                            radii.bottom_right,
                            radii.bottom_left,
                        ]
                        .map(|radius| radius.0 / scale),
                    )
                })
                .expect("the hover sidebar draws a material region")
        });
        if region.0 {
            problems.push(format!(
                "frame {frame}: the sidebar's corners are continuous, the page's are circular"
            ));
        }
        if region.1.iter().any(|corner| (corner - radius).abs() > 0.5) {
            problems.push(format!(
                "frame {frame}: the sidebar's corners are {:?} pt, the page's are {radius} pt",
                region.1
            ));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
