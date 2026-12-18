use crate::primitives::glass_glow::specular;
use std::hash::{Hash, Hasher};

use gpui::{
    App, Background, BorderStyle, Bounds, Corners, Div, Edges, Element, ElementId, GlobalElementId,
    Hitbox, Hsla, InspectorElementId, InteractiveElement, Interactivity, LayoutId,
    LiquidGlassStyle, PaintLiquidGlass, PathBuilder, Pixels, Rgba, SharedString,
    StatefulInteractiveElement, StyleRefinement, Styled, Window, div, linear_color_stop,
    linear_gradient, point, prelude::*, quad, size,
};

use crate::look::Look;
use crate::primitives::glass::{
    DARK_GLASS_LIFT, DARK_GLASS_LIFT_TINT, GlassLook, GlassState, SURFACE_GLASS_RIM,
    SURFACE_GLASS_RIM_DARK, SURFACE_GLASS_RIM_LIGHT, SURFACE_GLASS_SHEEN_DARK,
    SURFACE_GLASS_SHEEN_END, SURFACE_GLASS_SHEEN_LIGHT, control_glass, control_glass_on_surface,
    control_glass_shadow, control_glass_strength, control_glass_tint, painted_control_glass_fill,
    surface_edge_glow,
};
use crate::primitives::theme_bridge::rgba;
use crate::scale::px;

pub const GLASS_CONTROL_GROUP: &str = "glass-control";
const LIT_MARKER: f32 = 1.0;
const PRESSED_MARKER: f32 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlassBacking {
    Native,
    Grouped(u64),
    Surface,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlassStates {
    pub rest: Option<GlassState>,
    pub lit: GlassState,
    pub pressed: Option<GlassState>,
}

impl GlassStates {
    pub const TILE: GlassStates = GlassStates::tile_from(GlassState::Rest);
    pub const ROW: GlassStates = GlassStates {
        rest: None,
        lit: GlassState::Lit,
        pressed: Some(GlassState::Pressed),
    };
    pub const HOVER_ONLY: GlassStates = GlassStates {
        rest: Some(GlassState::Rest),
        lit: GlassState::Lit,
        pressed: None,
    };

    const fn tile_from(rest: GlassState) -> GlassStates {
        GlassStates {
            rest: Some(rest),
            lit: match rest {
                GlassState::Active => GlassState::Active,
                _ => GlassState::Lit,
            },
            pressed: Some(GlassState::Pressed),
        }
    }

    pub const fn held(state: GlassState) -> GlassStates {
        GlassStates {
            rest: Some(state),
            lit: state,
            pressed: None,
        }
    }
}

pub fn glass_layer(look: &Look, radius: f32, state: GlassState, backing: GlassBacking) -> Div {
    match backing {
        GlassBacking::Native => control_glass(look, radius, state),
        GlassBacking::Grouped(group) => {
            crate::primitives::glass::grouped_control_glass(look, radius, state, group)
        }
        GlassBacking::Surface => control_glass_on_surface(look, radius, state),
    }
}

fn layer_id(name: &'static str) -> ElementId {
    ElementId::Name(SharedString::new_static(name))
}

pub(crate) fn grouped_tile_glass(look: &Look, radius: f32, rest: GlassState, group: u64) -> Div {
    stateful_glass(
        look,
        radius,
        GlassStates::tile_from(rest),
        GlassBacking::Grouped(group),
    )
}

pub fn stateful_glass(look: &Look, radius: f32, states: GlassStates, backing: GlassBacking) -> Div {
    stateful_glass_in(
        SharedString::new_static(GLASS_CONTROL_GROUP),
        look,
        radius,
        states,
        backing,
    )
}

fn state_color(look: &Look, state: GlassState, backing: GlassBacking) -> Rgba {
    let tint = GlassLook::of_look(look).tint;
    match backing {
        GlassBacking::Native | GlassBacking::Grouped(_) => {
            rgba(control_glass_tint(&look.theme, state, tint))
        }
        GlassBacking::Surface => rgba(painted_control_glass_fill(&look.theme, state, tint)),
    }
}

fn paint_gradient_rim(
    bounds: Bounds<Pixels>,
    corner: Pixels,
    stroke: Pixels,
    fill: Background,
    window: &mut Window,
) {
    let inset = stroke / 2.;
    let inner = Bounds::new(
        point(bounds.origin.x + inset, bounds.origin.y + inset),
        size(
            (bounds.size.width - stroke).max(Pixels::ZERO),
            (bounds.size.height - stroke).max(Pixels::ZERO),
        ),
    );
    let corner = (corner - inset).max(Pixels::ZERO);
    let radius = corner
        .min(inner.size.width / 2.)
        .min(inner.size.height / 2.);
    let (left, top) = (inner.origin.x, inner.origin.y);
    let (right, bottom) = (left + inner.size.width, top + inner.size.height);
    let mut path = PathBuilder::stroke(stroke);
    path.move_to(point(left + radius, top));
    path.line_to(point(right - radius, top));
    path.curve_to(point(right, top + radius), point(right, top));
    path.line_to(point(right, bottom - radius));
    path.curve_to(point(right - radius, bottom), point(right, bottom));
    path.line_to(point(left + radius, bottom));
    path.curve_to(point(left, bottom - radius), point(left, bottom));
    path.line_to(point(left, top + radius));
    path.curve_to(point(left + radius, top), point(left, top));
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, fill);
    }
}

pub(crate) fn glass_id(global_id: Option<&GlobalElementId>) -> Option<u64> {
    let global_id = global_id?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    global_id.hash(&mut hasher);
    Some(hasher.finish())
}

pub(crate) fn paint_surface_glass(
    bounds: Bounds<Pixels>,
    radius: Pixels,
    color: Rgba,
    dark: bool,
    window: &mut Window,
) {
    let corner_radii = Corners::all(radius).clamp_radii_for_quad_size(bounds.size);
    let fill = Hsla::from(color);
    window.paint_quad(quad(
        bounds,
        corner_radii,
        fill,
        Edges::default(),
        fill.opacity(0.),
        BorderStyle::Solid,
    ));
    if dark {
        let lift = Hsla::from(Rgba {
            r: DARK_GLASS_LIFT_TINT[0],
            g: DARK_GLASS_LIFT_TINT[1],
            b: DARK_GLASS_LIFT_TINT[2],
            a: DARK_GLASS_LIFT,
        });
        window.paint_quad(quad(
            bounds,
            corner_radii,
            lift,
            Edges::default(),
            lift.opacity(0.),
            BorderStyle::Solid,
        ));
        window.paint_inset_shadows(bounds, corner_radii, &surface_edge_glow());
    }
    let (rim, sheen) = if dark {
        (SURFACE_GLASS_RIM_DARK, SURFACE_GLASS_SHEEN_DARK)
    } else {
        (SURFACE_GLASS_RIM_LIGHT, SURFACE_GLASS_SHEEN_LIGHT)
    };
    let sheen_top = specular(sheen);
    window.paint_quad(quad(
        bounds,
        corner_radii,
        linear_gradient(
            180.,
            linear_color_stop(sheen_top, 0.),
            linear_color_stop(specular(0.), SURFACE_GLASS_SHEEN_END),
        ),
        Edges::default(),
        sheen_top.opacity(0.),
        BorderStyle::Solid,
    ));
    let stroke = gpui::px(SURFACE_GLASS_RIM);
    let mut paint_rim = |from: (f32, f32), to: (f32, f32)| {
        paint_gradient_rim(
            bounds,
            radius,
            stroke,
            linear_gradient(
                180.,
                linear_color_stop(specular(from.0), from.1),
                linear_color_stop(specular(to.0), to.1),
            ),
            window,
        );
    };
    if dark {
        paint_rim((rim[0], 0.), (0., 0.5));
        paint_rim((0., 0.5), (rim[1], 1.));
    } else {
        paint_rim((rim[0], 0.), (rim[1], 1.));
    }
}

pub(super) fn paint_glass(
    global_id: Option<&GlobalElementId>,
    bounds: Bounds<Pixels>,
    radius: Pixels,
    color: Rgba,
    backing: GlassBacking,
    dark: bool,
    window: &mut Window,
) {
    let corner_radii = Corners::all(radius).clamp_radii_for_quad_size(bounds.size);
    match backing {
        GlassBacking::Native | GlassBacking::Grouped(_) => {
            window.paint_drop_shadows_outside(bounds, corner_radii, &control_glass_shadow(dark));
            if window.composites_liquid_glass() {
                window.paint_liquid_glass(PaintLiquidGlass {
                    id: glass_id(global_id),
                    bounds,
                    corner_radius: corner_radii.top_left,
                    tint: Some(color),
                    style: LiquidGlassStyle::InteractiveClear,
                    group_id: match backing {
                        GlassBacking::Grouped(group) => Some(group),
                        _ => None,
                    },
                    alpha: control_glass_strength(),
                    triangle: None,
                });
            } else {
                paint_surface_glass(
                    bounds,
                    radius,
                    Rgba {
                        a: color.a * control_glass_strength(),
                        ..color
                    },
                    dark,
                    window,
                );
            }
        }
        GlassBacking::Surface => {
            paint_surface_glass(bounds, radius, color, dark, window);
        }
    }
}

struct StatefulGlassElement {
    interactivity: Interactivity,
    radius: Pixels,
    backing: GlassBacking,
    dark: bool,
    rest: Option<Rgba>,
    lit: Rgba,
    pressed: Option<Rgba>,
}

impl Styled for StatefulGlassElement {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.interactivity.base_style
    }
}

impl InteractiveElement for StatefulGlassElement {
    fn interactivity(&mut self) -> &mut Interactivity {
        &mut self.interactivity
    }
}

impl StatefulInteractiveElement for StatefulGlassElement {}

impl Element for StatefulGlassElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        self.interactivity.element_id.clone()
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        self.interactivity.source_location()
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let layout_id = self.interactivity.request_layout(
            global_id,
            inspector_id,
            window,
            cx,
            |style, window, cx| window.request_layout(style, [], cx),
        );
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.interactivity.prepaint(
            global_id,
            inspector_id,
            bounds,
            bounds.size,
            window,
            cx,
            |_, _, hitbox, _, _| hitbox,
        )
    }

    fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let radius = self.radius;
        let backing = self.backing;
        let dark = self.dark;
        let rest = self.rest;
        let lit = self.lit;
        let pressed = self.pressed;
        self.interactivity.paint(
            global_id,
            inspector_id,
            bounds,
            hitbox.as_ref(),
            window,
            cx,
            |style, window, _| {
                let active = if style.flex_grow == PRESSED_MARKER {
                    pressed
                } else if style.flex_grow == LIT_MARKER {
                    Some(lit)
                } else {
                    rest
                };
                if let Some(color) = active {
                    paint_glass(global_id, bounds, radius, color, backing, dark, window);
                }
            },
        );
    }
}

pub fn stateful_glass_in(
    group: SharedString,
    look: &Look,
    radius: f32,
    states: GlassStates,
    backing: GlassBacking,
) -> Div {
    let pressable = states.pressed.is_some();
    if states.rest == Some(states.lit) && !pressable {
        return glass_layer(look, radius, states.lit, backing);
    }
    let mut element = StatefulGlassElement {
        interactivity: Interactivity::new(),
        radius: px(radius),
        backing,
        dark: look.dark,
        rest: states.rest.map(|state| state_color(look, state, backing)),
        lit: state_color(look, states.lit, backing),
        pressed: states
            .pressed
            .map(|state| state_color(look, state, backing)),
    };
    element.interactivity.element_id = Some(layer_id(crate::primitives::glass::CONTROL_GLASS_ID));
    let element = element
        .absolute()
        .inset_0()
        .group_hover(group.clone(), |mut style| {
            style.flex_grow = Some(LIT_MARKER);
            style
        })
        .when(pressable, |this| {
            this.group_active(group, |mut style| {
                style.flex_grow = Some(PRESSED_MARKER);
                style
            })
        });
    div().absolute().inset_0().child(element)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tile_shows_rest_lit_and_pressed_glass() {
        let tile = GlassStates::TILE;
        assert_eq!(tile.rest, Some(GlassState::Rest));
        assert_eq!(tile.lit, GlassState::Lit);
        assert_eq!(tile.pressed, Some(GlassState::Pressed));
    }

    #[test]
    fn a_row_has_no_glass_until_it_is_lit() {
        assert_eq!(GlassStates::ROW.rest, None);
    }

    #[test]
    fn an_open_control_holds_one_state() {
        let held = GlassStates::held(GlassState::Pressed);
        assert_eq!(held.rest, Some(GlassState::Pressed));
        assert_eq!(held.lit, GlassState::Pressed);
        assert_eq!(held.pressed, None);
    }

    struct StatefulGlassFixture {
        look: Look,
        states: GlassStates,
        backing: GlassBacking,
        clicks: std::rc::Rc<std::cell::Cell<usize>>,
    }

    impl gpui::Render for StatefulGlassFixture {
        fn render(
            &mut self,
            _: &mut Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            use crate::primitives::a11y::Accessible;
            let clicks = std::rc::Rc::clone(&self.clicks);
            div().size_full().child(
                div()
                    .id("glass-target")
                    .group(GLASS_CONTROL_GROUP)
                    .relative()
                    .ml(gpui::px(40.))
                    .mt(gpui::px(40.))
                    .w(gpui::px(80.))
                    .h(gpui::px(36.))
                    .a11y_button("Pin")
                    .on_click(move |_, _, _| {
                        clicks.set(clicks.get() + 1);
                    })
                    .child(stateful_glass(&self.look, 8., self.states, self.backing)),
            )
        }
    }

    fn test_look() -> Look {
        use ardia_state::BrowserState;
        use ardia_state::persistence::session::{LoadOptions, SessionData};
        let state = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 0);
        Look::new(&state, "missing", gpui::WindowAppearance::Dark)
    }

    #[gpui::test]
    fn stateful_glass_paints_only_the_active_native_state(cx: &mut gpui::TestAppContext) {
        check_native_states(cx, GlassBacking::Native, None);
    }

    #[gpui::test]
    fn grouped_tiles_keep_their_container_through_hover_press_and_release(
        cx: &mut gpui::TestAppContext,
    ) {
        check_native_states(cx, GlassBacking::Grouped(77), Some(77));
    }

    fn check_native_states(
        cx: &mut gpui::TestAppContext,
        backing: GlassBacking,
        expected_group: Option<u64>,
    ) {
        use crate::tests::support::MacGlass;
        let look = test_look();
        let rest_tint = state_color(&look, GlassState::Rest, GlassBacking::Native);
        let lit_tint = state_color(&look, GlassState::Lit, GlassBacking::Native);
        let pressed_tint = state_color(&look, GlassState::Pressed, GlassBacking::Native);
        let clicks = std::rc::Rc::new(std::cell::Cell::new(0));
        let handle = cx.add_window(|_, _| StatefulGlassFixture {
            look,
            states: GlassStates::TILE,
            backing,
            clicks: std::rc::Rc::clone(&clicks),
        });
        let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
        visual.composite_mac_glass(true);
        crate::look::note_liquid_glass_available(true);

        let snapshot = |visual: &mut gpui::VisualTestContext| {
            visual.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                let scene = window.rendered_scene();
                (
                    scene.liquid_glass_regions.len(),
                    scene.liquid_glass_regions.first().and_then(|r| {
                        assert_eq!(r.style, LiquidGlassStyle::InteractiveClear);
                        assert_eq!(r.alpha, 0.5);
                        assert_eq!(r.group_id, expected_group);
                        r.tint
                    }),
                    scene.shadows.len(),
                )
            })
        };

        assert_eq!(snapshot(&mut visual), (1, Some(rest_tint), 2));

        let glass_id = |visual: &mut gpui::VisualTestContext| {
            visual.update(|window, _| window.rendered_scene().liquid_glass_regions[0].id)
        };
        let original = glass_id(&mut visual);
        for states in [GlassStates::held(GlassState::Lit), GlassStates::TILE] {
            handle
                .update(&mut visual, |view, _, cx| {
                    view.states = states;
                    cx.notify();
                })
                .expect("open glass fixture");
            let tint = if states == GlassStates::TILE {
                rest_tint
            } else {
                lit_tint
            };
            assert_eq!(snapshot(&mut visual), (1, Some(tint), 2));
            assert_eq!(glass_id(&mut visual), original);
        }

        let inside = point(gpui::px(60.), gpui::px(58.));
        let outside = point(gpui::px(180.), gpui::px(180.));
        visual.simulate_mouse_move(inside, None, gpui::Modifiers::none());
        visual.run_until_parked();
        assert_eq!(snapshot(&mut visual), (1, Some(lit_tint), 2));

        visual.simulate_mouse_down(inside, gpui::MouseButton::Left, gpui::Modifiers::none());
        visual.run_until_parked();
        assert_eq!(snapshot(&mut visual), (1, Some(pressed_tint), 2));

        visual.simulate_mouse_up(inside, gpui::MouseButton::Left, gpui::Modifiers::none());
        visual.run_until_parked();
        assert_eq!(clicks.get(), 1);
        assert_eq!(snapshot(&mut visual), (1, Some(lit_tint), 2));

        visual.simulate_mouse_move(outside, None, gpui::Modifiers::none());
        visual.run_until_parked();
        assert_eq!(snapshot(&mut visual), (1, Some(rest_tint), 2));
    }

    #[gpui::test]
    fn row_glass_emits_zero_primitives_at_rest_and_preserves_a11y(cx: &mut gpui::TestAppContext) {
        let look = test_look();
        let clicks = std::rc::Rc::new(std::cell::Cell::new(0));
        let handle = cx.add_window(|_, _| StatefulGlassFixture {
            look,
            states: GlassStates::ROW,
            backing: GlassBacking::Surface,
            clicks: std::rc::Rc::clone(&clicks),
        });
        let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
        let counts = |visual: &mut gpui::VisualTestContext| {
            visual.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                let scene = window.rendered_scene();
                (scene.quads.len(), scene.paths.len(), scene.shadows.len())
            })
        };

        assert_eq!(counts(&mut visual), (0, 0, 0));

        let inside = point(gpui::px(60.), gpui::px(58.));
        let outside = point(gpui::px(180.), gpui::px(180.));
        visual.simulate_mouse_move(inside, None, gpui::Modifiers::none());
        visual.run_until_parked();
        let (quads, paths, shadows) = counts(&mut visual);
        assert!(quads > 0);
        assert_eq!(paths, 2);
        assert_eq!(shadows, 2);

        visual.simulate_mouse_down(inside, gpui::MouseButton::Left, gpui::Modifiers::none());
        visual.simulate_mouse_up(inside, gpui::MouseButton::Left, gpui::Modifiers::none());
        visual.run_until_parked();
        assert_eq!(clicks.get(), 1);

        visual.update(|window, cx| {
            window.activate_a11y_for_tests();
            window.refresh();
            window.draw(cx).clear(cx);
            let tree = window.a11y_tree_for_tests().expect("a11y tree");
            assert!(
                tree.nodes
                    .iter()
                    .any(|(_, node)| node.label() == Some("Pin"))
            );
        });

        visual.simulate_mouse_move(outside, None, gpui::Modifiers::none());
        visual.run_until_parked();
        assert_eq!(counts(&mut visual), (0, 0, 0));
    }

    #[gpui::test]
    fn stateful_glass_paints_calibrated_surface_twin_when_window_cannot_composite_glass(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::primitives::glass::{GlassLook, control_glass_tint, painted_control_glass_fill};
        let to_hsla = |c: ardia_theme::RgbaColor| {
            gpui::Hsla::from(gpui::Rgba {
                r: c.r,
                g: c.g,
                b: c.b,
                a: c.a,
            })
        };
        let look = test_look();
        let tint = GlassLook::of_look(&look).tint;
        let clicks = std::rc::Rc::new(std::cell::Cell::new(0));
        let handle = cx.add_window(|_, _| StatefulGlassFixture {
            look: look.clone(),
            states: GlassStates::TILE,
            backing: GlassBacking::Native,
            clicks,
        });
        let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        let assert_state_fill = |visual: &mut gpui::VisualTestContext, state: GlassState| {
            let calibrated = to_hsla(painted_control_glass_fill(&look.theme, state, tint));
            let unscaled = to_hsla(control_glass_tint(&look.theme, state, tint));
            visual.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                let scene = window.rendered_scene();
                assert!(scene.liquid_glass_regions.is_empty());
                assert_eq!(scene.paths.len(), 2);
                let outside_only = scene
                    .shadows
                    .iter()
                    .filter(|shadow| shadow.knocked_out_box().is_some())
                    .count();
                assert_eq!(outside_only, 2);
                let has_solid = |target: gpui::Hsla| {
                    scene.quads.iter().any(|quad| {
                        quad.background.as_solid().is_some_and(|color| {
                            close(color.h, target.h)
                                && close(color.s, target.s)
                                && close(color.l, target.l)
                                && close(color.a, target.a)
                        })
                    })
                };
                assert!(has_solid(calibrated), "missing calibrated {state:?} fill");
                assert!(
                    !has_solid(unscaled),
                    "unexpected unscaled {state:?} fill without CONTROL_GLASS_STRENGTH"
                );
            });
        };

        assert_state_fill(&mut visual, GlassState::Rest);

        let inside = point(gpui::px(60.), gpui::px(58.));
        visual.simulate_mouse_move(inside, None, gpui::Modifiers::none());
        visual.run_until_parked();
        assert_state_fill(&mut visual, GlassState::Lit);

        visual.simulate_mouse_down(inside, gpui::MouseButton::Left, gpui::Modifiers::none());
        visual.run_until_parked();
        assert_state_fill(&mut visual, GlassState::Pressed);
    }
}
