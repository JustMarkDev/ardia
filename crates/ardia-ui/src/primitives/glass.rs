mod roles;
use ardia_state::settings::Settings;
use ardia_theme::dev_tokens::TokenSlot;
use ardia_theme::{RgbaColor, Theme};
use gpui::{
    App, Bounds, Corners, Div, Element, ElementId, GlobalElementId, InspectorElementId, LayoutId,
    LiquidGlassStyle, PaintLiquidGlass, ParentElement, Pixels, Position, Rgba, SharedString, Style,
    Styled, Window, div, liquid_glass, prelude::*,
};
pub use roles::GlassRole;
pub(crate) use roles::sheet_shell;

use crate::look::Look;
use crate::primitives::glass_glow::{gradient_rim, specular};
use crate::primitives::theme_bridge::rgba;
use crate::scale::px;

pub const PROFILE_SHARE: f32 = 0.15;
pub const TINT_LIFT_PER_SHARE: f32 = GlassRole::Control.opacity() - CONTROL_FILL_SHARE;
pub const CONTROL_FILL_SHARE: f32 = 0.15;
pub const CONTROL_GLASS_STRENGTH: f32 = 0.5;

fn dev_token(slot: TokenSlot, default: f32) -> f32 {
    ardia_theme::dev_tokens::f32_or(slot, default)
}

pub fn control_glass_strength() -> f32 {
    dev_token(TokenSlot::GlassControlStrength, CONTROL_GLASS_STRENGTH)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlassState {
    Rest,
    Lit,
    Pressed,
    Active,
}

impl GlassState {
    pub const fn gain(self) -> f32 {
        match self {
            GlassState::Rest => 1.0,
            GlassState::Lit => 2.0,
            GlassState::Pressed => 3.0,
            GlassState::Active => 6.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassLook {
    pub controls: bool,
    pub panes: bool,
    pub tint: f32,
}

impl GlassLook {
    pub fn of(settings: &Settings) -> Self {
        let glass = crate::look::glass_shown(settings, crate::look::liquid_glass_available());
        GlassLook {
            controls: glass,
            panes: glass,
            tint: if settings.glass_tint_with_theme {
                settings.glass_tint_amount.clamp(0.0, 1.0) as f32
            } else {
                0.0
            },
        }
    }
}

fn profile_tinted(color: RgbaColor, share: f32, toward: RgbaColor) -> RgbaColor {
    let mix = |c: f32, p: f32| c + (p - c) * share;
    RgbaColor::new(
        mix(color.r, toward.r),
        mix(color.g, toward.g),
        mix(color.b, toward.b),
        color.a,
    )
}

pub fn control_glass_tint(theme: &Theme, state: GlassState, tint: f32) -> RgbaColor {
    control_glass_tint_of(theme.roles.pinned_resting, theme.hue(), state, tint)
}

pub fn control_glass_tint_of(
    rest: RgbaColor,
    accent: RgbaColor,
    state: GlassState,
    tint: f32,
) -> RgbaColor {
    let fill = dev_token(TokenSlot::GlassControlFillShare, CONTROL_FILL_SHARE);
    let lift = dev_token(TokenSlot::GlassTintLift, TINT_LIFT_PER_SHARE);
    let alpha = (rest.a * fill * state.gain() + tint * lift).min(1.0);
    profile_tinted(rest.with_alpha(alpha), tint, accent)
}

pub fn panel_glass_tint(theme: &Theme, fill: RgbaColor, tint: f32) -> RgbaColor {
    let opacity = dev_token(TokenSlot::GlassPanelTintShare, GlassRole::Popover.opacity());
    let alpha = 0.5 + fill.a * (opacity - 0.5);
    profile_tinted(
        fill.with_alpha(alpha),
        dev_token(TokenSlot::GlassProfileShare, PROFILE_SHARE) * tint.clamp(0., 1.),
        theme.hue(),
    )
}

fn glass_rgba(color: RgbaColor) -> Rgba {
    rgba(color)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlassShadowSize {
    Control,
    Panel,
}

pub const GLASS_SHADOW_CONTROL_SCALE: f32 = 0.5;
pub const GLASS_SHADOW_PANEL_SCALE: f32 = 1.25;
pub const GLASS_SHADOW_LAYERS: [(f32, f32, f32); 2] = [(2., 8., 0.10), (1., 2., 0.08)];

pub fn glass_shadow(size: GlassShadowSize) -> Vec<gpui::BoxShadow> {
    let scale = match size {
        GlassShadowSize::Control => dev_token(
            TokenSlot::GlassShadowControlScale,
            GLASS_SHADOW_CONTROL_SCALE,
        ),
        GlassShadowSize::Panel => {
            dev_token(TokenSlot::GlassShadowPanelScale, GLASS_SHADOW_PANEL_SCALE)
        }
    };
    GLASS_SHADOW_LAYERS
        .iter()
        .map(|&(y, blur, alpha)| gpui::BoxShadow {
            color: crate::primitives::theme_bridge::hsla(ardia_theme::tokens::SHADE).opacity(alpha),
            offset: gpui::point(gpui::px(0.), px(y * scale)),
            blur_radius: px(blur * scale),
            spread_radius: gpui::px(0.),
            inset: false,
        })
        .collect()
}

pub const GLASS_SHADOW_CONTROL_LIGHT_ALPHA: f32 = 0.5;

pub fn control_glass_shadow(dark: bool) -> Vec<gpui::BoxShadow> {
    let mut shadows = glass_shadow(GlassShadowSize::Control);
    if !dark {
        for shadow in &mut shadows {
            shadow.color = shadow.color.opacity(GLASS_SHADOW_CONTROL_LIGHT_ALPHA);
        }
    }
    shadows
}

pub const CONTROL_GLASS_ID: &str = "control-glass";
pub const PANEL_GLASS_ID: &str = "panel-glass";
pub const PINNED_GRID_GLASS_GROUP: u64 = 0x7069_6e6e_6564_6772;

pub fn liquid_glass_shell(corner: f32, tint: gpui::Hsla) -> Div {
    div()
        .relative()
        .rounded(px(corner))
        .shadow(glass_shadow(GlassShadowSize::Panel))
        .shadow_outside_only()
        .child(
            liquid_glass()
                .id(PANEL_GLASS_ID)
                .absolute()
                .inset_0()
                .rounded(px(corner))
                .style(LiquidGlassStyle::Regular)
                .tint(Rgba::from(tint)),
        )
}

pub fn glass_surface_on(
    el: gpui::Stateful<gpui::Div>,
    role: GlassRole,
    tint: gpui::Hsla,
) -> gpui::Stateful<gpui::Div> {
    el.glass_surface(role.style(tint))
}

pub fn glass_surface_styled(
    el: gpui::Stateful<gpui::Div>,
    style: gpui::GlassSurfaceStyle,
) -> gpui::Stateful<gpui::Div> {
    el.glass_surface(style)
}

pub fn paint_regular_glass_plate(
    id: Option<&gpui::GlobalElementId>,
    bounds: gpui::Bounds<gpui::Pixels>,
    corner_radius: gpui::Pixels,
    tint: Rgba,
    window: &mut gpui::Window,
) -> bool {
    if !window.composites_liquid_glass() {
        return false;
    }
    window.paint_liquid_glass(gpui::PaintLiquidGlass {
        id: crate::primitives::glass_states::glass_id(id),
        bounds,
        corner_radius,
        tint: Some(tint),
        style: LiquidGlassStyle::Regular,
        group_id: None,
        alpha: 1.0,
        triangle: None,
    });
    true
}

pub fn paint_theme_backdrop(
    id: Option<&gpui::GlobalElementId>,
    bounds: gpui::Bounds<gpui::Pixels>,
    corner_radii: gpui::Corners<gpui::Pixels>,
    material: gpui::VisualEffectMaterial,
    appearance: gpui::BackdropAppearance,
    layers: gpui::VisualEffectLayers,
    window: &mut gpui::Window,
) -> bool {
    if !window.composites_visual_effects() {
        return false;
    }
    window.paint_visual_effect(gpui::PaintVisualEffect {
        id: crate::primitives::glass_states::glass_id(id),
        bounds,
        corner_radii,
        continuous: false,
        material,
        blending: gpui::VisualEffectBlending::WithinWindow,
        state: gpui::VisualEffectState::Active,
        emphasized: true,
        appearance,
        layers: Some(std::sync::Arc::new(layers)),
        triangle: None,
    });
    true
}

#[cfg(any(debug_assertions, feature = "preview"))]
pub(crate) fn glass_reference(radius: f32) -> gpui::AnyElement {
    liquid_glass()
        .id("glass-reference")
        .absolute()
        .inset_0()
        .corner_radius(px(radius))
        .style(LiquidGlassStyle::InteractiveClear)
        .into_any_element()
}

#[cfg(any(debug_assertions, feature = "preview"))]
pub(crate) fn merging_glass(radius: f32, tint: gpui::Hsla, group: u64) -> gpui::AnyElement {
    liquid_glass()
        .id(("merging-glass", group))
        .absolute()
        .inset_0()
        .rounded(px(radius))
        .style(LiquidGlassStyle::InteractiveRegular)
        .tint(tint)
        .group_id(group)
        .into_any_element()
}

pub fn regular_glass_fill(radius: f32) -> gpui::AnyElement {
    liquid_glass()
        .id("regular-glass-fill")
        .absolute()
        .inset_0()
        .rounded(px(radius))
        .style(LiquidGlassStyle::Regular)
        .into_any_element()
}

pub fn clear_glass_plate(
    id: Option<SharedString>,
    radius: f32,
    alpha: f32,
    tint: Rgba,
) -> gpui::AnyElement {
    let key = id.unwrap_or_else(|| SharedString::new_static("clear-glass-plate"));
    liquid_glass()
        .id(key)
        .alpha(alpha)
        .absolute()
        .inset_0()
        .corner_radius(px(radius))
        .style(LiquidGlassStyle::Clear)
        .tint(tint)
        .into_any_element()
}

pub fn vibrancy_backdrop(
    material: gpui::VisualEffectMaterial,
    id: &'static str,
    radius: f32,
    keep_active: bool,
    appearance: gpui::BackdropAppearance,
    layers: gpui::VisualEffectLayers,
    under: Rgba,
) -> gpui::Stateful<gpui::VisualEffect> {
    gpui::visual_effect(material)
        .id(id)
        .debug_selector(move || id.to_owned())
        .absolute()
        .inset_0()
        .rounded(px(radius))
        .continuous_corners()
        .state(if keep_active {
            gpui::VisualEffectState::Active
        } else {
            gpui::VisualEffectState::FollowsWindowActiveState
        })
        .emphasized(true)
        .appearance(appearance)
        .layers(layers)
        .bg(under)
}

pub fn pinned_grid_glass_group(profile: &str) -> u64 {
    let mut hash = PINNED_GRID_GLASS_GROUP;
    for byte in profile.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    if hash == 0 {
        PINNED_GRID_GLASS_GROUP
    } else {
        hash
    }
}

pub fn control_glass(look: &Look, radius: f32, state: GlassState) -> Div {
    control_glass_in(look, radius, state, None)
}

pub fn grouped_control_glass(look: &Look, radius: f32, state: GlassState, group: u64) -> Div {
    control_glass_in(look, radius, state, Some(group))
}

struct ControlGlassLayer {
    radius: Pixels,
    tint: Rgba,
    painted_fill: Rgba,
    dark: bool,
    group: Option<u64>,
}

impl Element for ControlGlassLayer {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Name(SharedString::new_static(CONTROL_GLASS_ID)))
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style {
            position: Position::Absolute,
            ..Default::default()
        };
        style.inset.top = gpui::Length::Definite(gpui::DefiniteLength::Absolute(
            gpui::AbsoluteLength::Pixels(gpui::px(0.)),
        ));
        style.inset.right = style.inset.top;
        style.inset.bottom = style.inset.top;
        style.inset.left = style.inset.top;
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        if window.composites_liquid_glass() {
            let corner_radii = Corners::all(self.radius).clamp_radii_for_quad_size(bounds.size);
            window.paint_liquid_glass(PaintLiquidGlass {
                id: crate::primitives::glass_states::glass_id(id),
                bounds,
                corner_radius: corner_radii.top_left,
                tint: Some(self.tint),
                style: LiquidGlassStyle::InteractiveClear,
                group_id: self.group,
                alpha: control_glass_strength(),
                triangle: None,
            });
        } else {
            crate::primitives::glass_states::paint_surface_glass(
                bounds,
                self.radius,
                self.painted_fill,
                self.dark,
                window,
            );
        }
    }
}

fn control_glass_in(look: &Look, radius: f32, state: GlassState, group: Option<u64>) -> Div {
    let tint = GlassLook::of_look(look).tint;
    let color = control_glass_tint(&look.theme, state, tint);
    control_glass_of(color, look.dark, radius, group)
}

pub fn control_glass_of(color: RgbaColor, dark: bool, radius: f32, group: Option<u64>) -> Div {
    div()
        .absolute()
        .inset_0()
        .rounded(px(radius))
        .shadow(control_glass_shadow(dark))
        .shadow_outside_only()
        .child(ControlGlassLayer {
            radius: px(radius),
            tint: glass_rgba(color),
            painted_fill: glass_rgba(color.with_alpha(color.a * control_glass_strength())),
            dark,
            group,
        })
}

pub const DARK_GLASS_LIFT: f32 = 0.072;
pub const DARK_GLASS_LIFT_TINT: [f32; 3] = [1.0, 1.0, 1.0];
pub const SURFACE_GLASS_RIM: f32 = 1.0;
pub const SURFACE_GLASS_RIM_DARK: [f32; 2] = [0.25, 0.25];
pub const SURFACE_GLASS_RIM_LIGHT: [f32; 2] = [1.0, 0.4];
pub const SURFACE_GLASS_SHEEN_DARK: f32 = 0.015;
pub const SURFACE_GLASS_SHEEN_LIGHT: f32 = 0.25;
pub const SURFACE_GLASS_SHEEN_END: f32 = 0.7;

pub fn painted_control_glass_fill(theme: &Theme, state: GlassState, tint: f32) -> RgbaColor {
    let glass = control_glass_tint(theme, state, tint);
    glass.with_alpha(glass.a * control_glass_strength())
}

pub fn painted_glass_lift(theme: &Theme, from: GlassState, to: GlassState, tint: f32) -> RgbaColor {
    let low = painted_control_glass_fill(theme, from, tint);
    let high = painted_control_glass_fill(theme, to, tint);
    high.with_alpha((high.a - low.a).max(0.0))
}

pub fn control_glass_on_surface(look: &Look, radius: f32, state: GlassState) -> Div {
    let tint = GlassLook::of_look(look).tint;
    surface_glass(
        painted_control_glass_fill(&look.theme, state, tint),
        look.dark,
        radius,
    )
}

pub fn surface_glass(fill: RgbaColor, dark: bool, radius: f32) -> Div {
    let (rim, sheen) = if dark {
        (SURFACE_GLASS_RIM_DARK, SURFACE_GLASS_SHEEN_DARK)
    } else {
        (SURFACE_GLASS_RIM_LIGHT, SURFACE_GLASS_SHEEN_LIGHT)
    };
    div()
        .absolute()
        .inset_0()
        .rounded(px(radius))
        .bg(gpui::Hsla::from(glass_rgba(fill)))
        .when(dark, |this| {
            this.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(radius))
                    .bg(gpui::Hsla::from(gpui::Rgba {
                        r: DARK_GLASS_LIFT_TINT[0],
                        g: DARK_GLASS_LIFT_TINT[1],
                        b: DARK_GLASS_LIFT_TINT[2],
                        a: DARK_GLASS_LIFT,
                    }))
                    .shadow(surface_edge_glow()),
            )
        })
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(radius))
                .bg(gpui::linear_gradient(
                    180.,
                    gpui::linear_color_stop(specular(sheen), 0.),
                    gpui::linear_color_stop(specular(0.), SURFACE_GLASS_SHEEN_END),
                )),
        )
        .children(surface_rim(dark, radius, rim))
}

pub const SURFACE_EDGE_GLOW: f32 = 0.12;
pub const SURFACE_EDGE_GLOW_BLUR: f32 = 4.0;
pub const SURFACE_EDGE_GLOW_OFFSET: f32 = 1.0;

pub fn surface_edge_glow() -> Vec<gpui::BoxShadow> {
    [SURFACE_EDGE_GLOW_OFFSET, -SURFACE_EDGE_GLOW_OFFSET]
        .into_iter()
        .map(|dy| gpui::BoxShadow {
            color: specular(SURFACE_EDGE_GLOW),
            offset: gpui::point(gpui::px(0.), px(dy)),
            blur_radius: px(SURFACE_EDGE_GLOW_BLUR),
            spread_radius: gpui::px(0.),
            inset: true,
        })
        .collect()
}

pub fn surface_rim(dark: bool, radius: f32, rim: [f32; 2]) -> Vec<gpui::AnyElement> {
    let stroke = gpui::px(SURFACE_GLASS_RIM);
    let edge = |from: (f32, f32), to: (f32, f32)| {
        gradient_rim(
            px(radius),
            stroke,
            gpui::linear_gradient(
                180.,
                gpui::linear_color_stop(specular(from.0), from.1),
                gpui::linear_color_stop(specular(to.0), to.1),
            ),
        )
        .into_any_element()
    };
    if dark {
        vec![edge((rim[0], 0.), (0., 0.5)), edge((0., 0.5), (rim[1], 1.))]
    } else {
        vec![edge((rim[0], 0.), (rim[1], 1.))]
    }
}

pub fn widget_glass(fill: RgbaColor, dark: bool, radius: f32, available: bool) -> Div {
    if !available {
        return surface_glass(fill, dark, radius);
    }
    div().absolute().inset_0().rounded(px(radius)).child(
        liquid_glass()
            .id("widget-glass")
            .absolute()
            .inset_0()
            .corner_radius(px(radius))
            .style(LiquidGlassStyle::Regular)
            .tint(glass_rgba(fill)),
    )
}

pub fn panel_glass(look: &Look, radius: f32, fill: RgbaColor) -> Div {
    let tint = GlassLook::of_look(look).tint;
    div()
        .absolute()
        .inset_0()
        .rounded(px(radius))
        .shadow(glass_shadow(GlassShadowSize::Panel))
        .shadow_outside_only()
        .child(
            liquid_glass()
                .id(PANEL_GLASS_ID)
                .absolute()
                .inset_0()
                .corner_radius(px(radius))
                .style(LiquidGlassStyle::Regular)
                .tint(glass_rgba(panel_glass_tint(&look.theme, fill, tint))),
        )
}

impl GlassLook {
    pub fn of_look(look: &Look) -> Self {
        GlassLook {
            controls: look.glass,
            panes: look.glass,
            tint: look.glass_tint,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_theme::{ProfileColor, ThemeFamily};

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn a_lit_control_adds_only_the_step_above_rest() {
        let theme = Theme::preset(ThemeFamily::Preset(ProfileColor::Green), true);
        let lift = painted_glass_lift(&theme, GlassState::Rest, GlassState::Lit, 0.0);
        let rest = painted_control_glass_fill(&theme, GlassState::Rest, 0.0);
        let lit = painted_control_glass_fill(&theme, GlassState::Lit, 0.0);
        assert!(close(lift.a, lit.a - rest.a));
        assert!(lift.a > 0.0);
        assert!(close(
            painted_glass_lift(&theme, GlassState::Lit, GlassState::Rest, 0.0).a,
            0.0
        ));
    }

    #[test]
    fn dark_surface_glass_lights_its_top_and_bottom_edges() {
        assert_eq!(surface_rim(true, 8., SURFACE_GLASS_RIM_DARK).len(), 2);
        assert_eq!(surface_rim(false, 8., SURFACE_GLASS_RIM_LIGHT).len(), 1);
        assert!(close(SURFACE_GLASS_RIM_DARK[0], SURFACE_GLASS_RIM_DARK[1]));
    }

    #[test]
    fn control_glass_gains_alpha_with_each_state() {
        let theme = Theme::preset(ThemeFamily::Preset(ProfileColor::Green), true);
        let rest = theme.roles.pinned_resting;
        for state in [
            GlassState::Rest,
            GlassState::Lit,
            GlassState::Pressed,
            GlassState::Active,
        ] {
            let shown = control_glass_tint(&theme, state, 0.0);
            assert!(close(shown.a, (rest.a * 0.15 * state.gain()).min(1.0)));
            assert!(close(shown.r, rest.r) && close(shown.b, rest.b));
        }
    }

    #[test]
    fn a_tinted_control_leans_toward_the_theme_backdrop_not_the_readability_accent() {
        let theme = Theme::preset(ThemeFamily::Preset(ProfileColor::Plum), false);
        let rest = theme.roles.pinned_resting;
        let accent = theme.hue();
        assert_ne!(accent, theme.roles.accent);
        let shown = control_glass_tint(&theme, GlassState::Lit, 0.2);
        assert!(close(shown.a, (rest.a * 0.15 * 2.0 + 0.2 * 0.25).min(1.0)));
        assert!(close(shown.r, rest.r + (accent.r - rest.r) * 0.2));
    }

    #[test]
    fn a_theme_whose_accent_falls_back_to_blue_keeps_its_own_hue_in_glass_and_rings() {
        let warm = |color: RgbaColor| color.r > color.b;
        for dark in [true, false] {
            let theme = Theme::preset(ThemeFamily::Preset(ProfileColor::Plum), dark);
            assert!(!warm(theme.roles.accent));
            assert!(warm(theme.hue()));
            assert!(warm(theme.power_up_hue()));
            for state in [GlassState::Rest, GlassState::Lit, GlassState::Active] {
                let tile = control_glass_tint(&theme, state, 1.0);
                assert!(warm(tile));
            }
            assert!(warm(panel_glass_tint(&theme, theme.roles.panel, 1.0)));
        }
    }

    #[test]
    fn panel_glass_keeps_half_the_glass_left_by_the_fill() {
        let theme = Theme::preset(ThemeFamily::Preset(ProfileColor::Blue), true);
        let fill = RgbaColor::new(0.15, 0.15, 0.15, 0.94);
        let plain = panel_glass_tint(&theme, fill, 0.0);
        assert!(close(plain.a, 0.641));
        assert!(close(plain.r, 0.15));
        let toward = theme.backdrop.tint.color;
        let tinted = panel_glass_tint(&theme, fill, 1.0);
        assert!(close(tinted.r, 0.15 + (toward.r - 0.15) * 0.15));
    }

    #[test]
    fn panel_glass_tracks_the_tint_slider_without_changing_opacity() {
        for dark in [false, true] {
            let theme = Theme::preset(ThemeFamily::Preset(ProfileColor::Blue), dark);
            let fill = theme.roles.panel;
            let plain = panel_glass_tint(&theme, fill, 0.);
            let half = panel_glass_tint(&theme, fill, 0.5);
            let full = panel_glass_tint(&theme, fill, 1.);
            assert!(close(plain.a, 0.65));
            assert_eq!(plain, fill.with_alpha(plain.a));
            assert_eq!(plain.a, half.a);
            assert_eq!(plain.a, full.a);
            assert_ne!(plain, half);
            assert_ne!(half, full);
            assert!(close(half.r, (plain.r + full.r) / 2.));
            assert!(close(half.g, (plain.g + full.g) / 2.));
            assert!(close(half.b, (plain.b + full.b) / 2.));
        }
    }

    #[test]
    fn painted_glass_over_a_dark_card_matches_the_native_measurement() {
        let theme = Theme::preset(ThemeFamily::Preset(ProfileColor::Blue), true);
        let fill = painted_control_glass_fill(&theme, GlassState::Rest, 0.0);
        let under = 45.0 / 255.0;
        let over = |c: f32, lift: f32| {
            let glassed = under * (1.0 - fill.a) + c * fill.a;
            (glassed + (lift - glassed) * DARK_GLASS_LIFT) * 255.0
        };
        let [lift_r, lift_g, lift_b] = DARK_GLASS_LIFT_TINT;
        assert!((over(fill.r, lift_r) - 62.0).abs() < 3.0);
        assert!((over(fill.g, lift_g) - 62.0).abs() < 3.0);
        assert!((over(fill.b, lift_b) - 62.0).abs() < 3.0);
        assert!((over(fill.b, lift_b) - over(fill.r, lift_r)).abs() < 1.5);
        let light = Theme::preset(ThemeFamily::Preset(ProfileColor::Green), false);
        let fill = painted_control_glass_fill(&light, GlassState::Rest, 0.17);
        let paper = 254.0 / 255.0;
        let shown = (paper * (1.0 - fill.a) + fill.g * fill.a) * 255.0;
        assert!((shown - 249.0).abs() < 2.0);
    }

    #[test]
    fn the_glass_tint_follows_the_settings() {
        let plain = Settings {
            glass_tint_with_theme: false,
            ..Settings::default()
        };
        assert_eq!(GlassLook::of(&plain).tint, 0.0);
        let tinted = Settings {
            glass_tint_with_theme: true,
            glass_tint_amount: 0.17,
            ..Settings::default()
        };
        assert!(close(GlassLook::of(&tinted).tint, 0.17));
    }

    struct GlassRow {
        look: Look,
        lead: bool,
    }

    impl gpui::Render for GlassRow {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            let cell = |id: &'static str, x: f32, glass: Div| {
                div()
                    .id(id)
                    .absolute()
                    .left(px(x))
                    .top(px(0.))
                    .size(px(40.))
                    .child(glass)
            };
            div()
                .size_full()
                .when(self.lead, |this| {
                    this.child(cell(
                        "lead",
                        0.,
                        control_glass(&self.look, 8., GlassState::Rest),
                    ))
                })
                .child(cell(
                    "a",
                    50.,
                    grouped_control_glass(
                        &self.look,
                        8.,
                        GlassState::Rest,
                        PINNED_GRID_GLASS_GROUP,
                    ),
                ))
                .child(cell(
                    "b",
                    100.,
                    grouped_control_glass(
                        &self.look,
                        8.,
                        GlassState::Active,
                        PINNED_GRID_GLASS_GROUP,
                    ),
                ))
                .child(cell(
                    "panel",
                    150.,
                    panel_glass(&self.look, 12., self.look.theme.roles.panel),
                ))
        }
    }

    #[cfg(any(debug_assertions, feature = "preview"))]
    #[gpui::test]
    fn glass_reference_stays_untinted_and_only_the_pair_shares_a_container(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::tests::support::MacGlass;
        struct Comparison;
        impl gpui::Render for Comparison {
            fn render(
                &mut self,
                _: &mut Window,
                _: &mut gpui::Context<Self>,
            ) -> impl gpui::IntoElement {
                div().flex().children(
                    [
                        glass_reference(10.),
                        merging_glass(10., gpui::black(), 42),
                        merging_glass(10., gpui::black(), 42),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, glass)| {
                        div()
                            .id(("sample", index))
                            .relative()
                            .size(px(40.))
                            .child(glass)
                    }),
                )
            }
        }
        let handle = cx.add_window(|_, _| Comparison);
        let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
        visual.composite_mac_glass(true);
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let regions = &window.rendered_scene().liquid_glass_regions;
            assert_eq!(regions.len(), 3);
            assert_eq!(regions[0].tint, None);
            assert_eq!(regions[0].group_id, None);
            assert_eq!(regions[0].style, LiquidGlassStyle::InteractiveClear);
            for member in &regions[1..] {
                assert_eq!(member.group_id, Some(42));
                assert_eq!(member.style, LiquidGlassStyle::InteractiveRegular);
                assert_eq!(member.alpha, 1.);
            }
        });
    }

    #[gpui::test]
    fn grouped_and_lone_glass_render_as_siblings_come_and_go(cx: &mut gpui::TestAppContext) {
        use ardia_state::BrowserState;
        use ardia_state::persistence::session::{LoadOptions, SessionData};
        let state = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 0);
        let look = Look::new(&state, "missing", gpui::WindowAppearance::Dark);
        assert!(look.glass);
        let window = cx.add_window(|_, _| GlassRow {
            look: look.clone(),
            lead: true,
        });
        cx.run_until_parked();
        window
            .update(cx, |row, _, cx| {
                row.lead = false;
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        window.update(cx, |row, _, _| assert!(!row.lead)).unwrap();
    }

    const OLD_TREATMENT: &str = include_str!("../../tests/fixtures/WindowTreatmentView.swift");

    #[test]
    fn glass_parameters_match_the_design_tokens() {
        for (name, expected, ours) in [
            ("PROFILE_SHARE", 0.15, PROFILE_SHARE),
            ("TINT_LIFT_PER_SHARE", 0.25, TINT_LIFT_PER_SHARE),
            ("CONTROL_FILL_SHARE", 0.15, CONTROL_FILL_SHARE),
            ("CONTROL_GLASS_STRENGTH", 0.5, CONTROL_GLASS_STRENGTH),
            ("Popover", 0.65, GlassRole::Popover.opacity()),
        ] {
            assert!(close(expected, ours), "{name}");
        }
        assert!(close(GlassState::Rest.gain(), 1.0));
        assert!(close(GlassState::Lit.gain(), 2.0));
        assert!(close(GlassState::Pressed.gain(), 3.0));
        assert!(close(GlassState::Active.gain(), 6.0));
        assert!(OLD_TREATMENT.contains(&format!(
            "Material(rawValue: dark ? {} : {})",
            crate::sidebar::peek_backdrop::DARK_BACKDROP_MATERIAL,
            crate::sidebar::peek_backdrop::LIGHT_BACKDROP_MATERIAL
        )));
    }

    #[test]
    fn glass_ids_and_the_pinned_group_are_distinct() {
        assert_ne!(CONTROL_GLASS_ID, PANEL_GLASS_ID);
        assert_ne!(PINNED_GRID_GLASS_GROUP, 0);
    }

    #[gpui::test]
    fn control_glass_uses_native_when_composited_and_calibrated_surface_otherwise(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::tests::support::MacGlass;
        use ardia_state::BrowserState;
        use ardia_state::persistence::session::{LoadOptions, SessionData};
        let state = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 0);
        let look = Look::new(&state, "missing", gpui::WindowAppearance::Dark);
        let window = cx.add_window(|_, _| GlassRow {
            look: look.clone(),
            lead: true,
        });
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);

        let tint = GlassLook::of_look(&look).tint;
        visual.composite_mac_glass(false);
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let scene = window.rendered_scene();
            assert!(scene.liquid_glass_regions.is_empty());
            let knocked_out = scene
                .shadows
                .iter()
                .filter(|shadow| shadow.knocked_out_box().is_some())
                .count();
            assert_eq!(knocked_out, 8);
            assert!(scene.paths.len() >= 7);
            let has_solid = |expected: RgbaColor| {
                let target = gpui::Hsla::from(glass_rgba(expected));
                scene.quads.iter().any(|quad| {
                    quad.background.as_solid().is_some_and(|color| {
                        close(color.h, target.h)
                            && close(color.s, target.s)
                            && close(color.l, target.l)
                            && close(color.a, target.a)
                    })
                })
            };
            for state in [GlassState::Rest, GlassState::Active] {
                let calibrated = painted_control_glass_fill(&look.theme, state, tint);
                let unscaled = control_glass_tint(&look.theme, state, tint);
                assert!(has_solid(calibrated), "missing calibrated {state:?} fill");
                assert!(
                    !has_solid(unscaled),
                    "unexpected unscaled {state:?} fill without CONTROL_GLASS_STRENGTH"
                );
            }
        });

        visual.composite_mac_glass(true);
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let scene = window.rendered_scene();
            assert_eq!(scene.liquid_glass_regions.len(), 4);
            let mut panels = 0;
            for region in &scene.liquid_glass_regions {
                if region.style == LiquidGlassStyle::Regular {
                    panels += 1;
                    assert!(region.tint.is_some_and(|tint| close(tint.a, 0.65)));
                } else {
                    assert!(close(region.alpha, 0.5));
                }
            }
            assert_eq!(panels, 1);
            let grouped = scene
                .liquid_glass_regions
                .iter()
                .filter(|region| region.group_id == Some(PINNED_GRID_GLASS_GROUP))
                .count();
            assert_eq!(grouped, 2);
        });
    }
}
