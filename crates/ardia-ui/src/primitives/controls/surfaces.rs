use std::cell::Cell;
use std::time::{Duration, Instant};

use crate::scale::px;
use crate::sidebar::motion_clock;
use ardia_theme::layout::panel;
use ardia_theme::tokens::concentric;
use gpui::{
    AnyElement, AnyView, App, BoxShadow, Context, ElementId, FontWeight, Hsla, IntoElement,
    LiquidGlassStyle, MouseButton, ParentElement, Render, SharedString, Styled, VisualEffect,
    VisualEffectBlending, VisualEffectMaterial, VisualEffectState, Window, div, liquid_glass,
    point, prelude::*, visual_effect,
};

use crate::look::Palette;

pub fn shadow(color: Hsla, y: f32, blur: f32) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    }
}

pub const POPOVER_SHADOW_Y: f32 = 8.;
pub const POPOVER_SHADOW_RADIUS: f32 = 18.;

pub fn panel_shadows(p: &Palette) -> Vec<BoxShadow> {
    vec![shadow(
        p.popover_shadow,
        POPOVER_SHADOW_Y,
        POPOVER_SHADOW_RADIUS,
    )]
}

pub struct EmptyDrag;

impl Render for EmptyDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

pub const NATIVE_TOOLTIP_DELAY: Duration = Duration::from_millis(1530);
pub const NATIVE_TOOLTIP_WARM_DELAY: Duration = Duration::from_millis(270);
pub const GPUI_TOOLTIP_DELAY: Duration = Duration::from_millis(500);
pub const TOOLTIP_WARM_WINDOW: Duration = Duration::from_millis(1000);
pub const NATIVE_TOOLTIP_HEIGHT: f32 = 20.;
pub const NATIVE_TOOLTIP_PAD_X: f32 = 6.;
pub const NATIVE_TOOLTIP_RADIUS: f32 = 5.;
pub const NATIVE_TOOLTIP_TEXT: f32 = 11.;
pub const NATIVE_TOOLTIP_DROP: f32 = 19.;
pub const GPUI_TOOLTIP_NUDGE: f32 = 1.;
pub const NATIVE_TOOLTIP_FILL_DARK: u32 = 0x4a4a49;
pub const NATIVE_TOOLTIP_FILL_LIGHT: u32 = 0xe7e7e6;
pub const NATIVE_TOOLTIP_TEXT_DARK: u32 = 0xededec;
pub const NATIVE_TOOLTIP_TEXT_LIGHT: u32 = 0x464645;

thread_local! {
    static LAST_TOOLTIP_SHOWN: Cell<Option<Instant>> = const { Cell::new(None) };
    static ACTIVE_TOOLTIPS: Cell<usize> = const { Cell::new(0) };
}

pub fn tooltip_reveal_after(last_shown: Option<Instant>, now: Instant) -> Duration {
    let warm =
        last_shown.is_some_and(|at| now.saturating_duration_since(at) <= TOOLTIP_WARM_WINDOW);
    let wanted = if warm {
        NATIVE_TOOLTIP_WARM_DELAY
    } else {
        NATIVE_TOOLTIP_DELAY
    };
    wanted.saturating_sub(GPUI_TOOLTIP_DELAY)
}

pub fn native_tooltip_colors(dark: bool) -> (Hsla, Hsla) {
    if dark {
        (
            gpui::rgb(NATIVE_TOOLTIP_FILL_DARK).into(),
            gpui::rgb(NATIVE_TOOLTIP_TEXT_DARK).into(),
        )
    } else {
        (
            gpui::rgb(NATIVE_TOOLTIP_FILL_LIGHT).into(),
            gpui::rgb(NATIVE_TOOLTIP_TEXT_LIGHT).into(),
        )
    }
}

pub struct TooltipView {
    text: SharedString,
    fill: Hsla,
    color: Hsla,
    glass: bool,
    glass_tint: Hsla,
    reveal_at: Instant,
    waiting: bool,
    was_shown: bool,
}

impl TooltipView {
    pub fn new(text: SharedString, dark: bool) -> Self {
        Self::with_glass(text, dark, false, gpui::transparent_black())
    }

    pub fn with_glass(text: SharedString, dark: bool, glass: bool, glass_tint: Hsla) -> Self {
        Self::with_glass_raw(crate::i18n::shared(text), dark, glass, glass_tint)
    }

    pub fn with_glass_raw(text: SharedString, dark: bool, glass: bool, glass_tint: Hsla) -> Self {
        let now = motion_clock::now();
        let (fill, color) = native_tooltip_colors(dark);
        let warm_stamp = if ACTIVE_TOOLTIPS.with(Cell::get) > 0 {
            Some(now)
        } else {
            LAST_TOOLTIP_SHOWN.with(Cell::get)
        };
        let wait = tooltip_reveal_after(warm_stamp, now);
        TooltipView {
            text,
            fill,
            color,
            glass,
            glass_tint,
            reveal_at: now + wait,
            waiting: false,
            was_shown: false,
        }
    }
}

impl Drop for TooltipView {
    fn drop(&mut self) {
        if self.was_shown {
            let _ = ACTIVE_TOOLTIPS.try_with(|active| active.set(active.get().saturating_sub(1)));
            let _ = LAST_TOOLTIP_SHOWN.try_with(|last| last.set(Some(motion_clock::now())));
        }
    }
}

impl Render for TooltipView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = motion_clock::now();
        let shown = now >= self.reveal_at;
        if shown {
            if !self.was_shown {
                self.was_shown = true;
                ACTIVE_TOOLTIPS.with(|active| active.set(active.get().saturating_add(1)));
            }
            LAST_TOOLTIP_SHOWN.with(|last| last.set(Some(now)));
        } else if !self.waiting {
            self.waiting = true;
            let reveal_at = self.reveal_at;
            cx.spawn(async move |this, cx| {
                motion_clock::sleep_until(cx.background_executor().clone(), reveal_at).await;
                this.update(cx, |_, cx| cx.notify()).ok();
            })
            .detach();
        }
        div()
            .pt(px(NATIVE_TOOLTIP_DROP - GPUI_TOOLTIP_NUDGE))
            .when(!shown, |this| this.opacity(0.))
            .child(
                div()
                    .relative()
                    .h(px(NATIVE_TOOLTIP_HEIGHT))
                    .px(px(NATIVE_TOOLTIP_PAD_X))
                    .flex()
                    .items_center()
                    .rounded(px(NATIVE_TOOLTIP_RADIUS))
                    .when(shown, |this| {
                        this.child(crate::content::web_slot::page_hole(NATIVE_TOOLTIP_RADIUS))
                    })
                    .when_else(
                        self.glass && shown,
                        |this| {
                            this.child(
                                crate::primitives::glass::liquid_glass_shell(
                                    NATIVE_TOOLTIP_RADIUS,
                                    self.glass_tint,
                                )
                                .absolute()
                                .inset_0(),
                            )
                        },
                        |this| this.bg(self.fill),
                    )
                    .text_size(px(NATIVE_TOOLTIP_TEXT))
                    .text_color(self.color)
                    .whitespace_nowrap()
                    .child(self.text.clone()),
            )
    }
}

pub fn tooltip(
    text: SharedString,
    p: &Palette,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let dark = p.surface_dark;
    let glass = p.glass;
    let glass_tint = p.glass_panel_tint;
    move |_, cx| {
        let text = text.clone();
        cx.new(|_| TooltipView::with_glass(text, dark, glass, glass_tint))
            .into()
    }
}

pub fn tooltip_raw(
    text: SharedString,
    p: &Palette,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let dark = p.surface_dark;
    let glass = p.glass;
    let glass_tint = p.glass_panel_tint;
    move |_, cx| {
        let text = text.clone();
        cx.new(|_| TooltipView::with_glass_raw(text, dark, glass, glass_tint))
            .into()
    }
}

pub const POPOVER_MATERIAL: VisualEffectMaterial = VisualEffectMaterial::Menu;
pub const POPOVER_BORDER: f32 = 0.5;

pub fn material_layer(
    material: VisualEffectMaterial,
    radius: f32,
    border: f32,
    dark: bool,
) -> VisualEffect {
    visual_effect(material)
        .blending(VisualEffectBlending::WithinWindow)
        .state(VisualEffectState::Active)
        .appearance(crate::primitives::theme_bridge::backdrop_appearance(dark))
        .absolute()
        .inset_0()
        .rounded(px(concentric(radius, border)))
}

pub fn sheet_effect(dark: bool) -> VisualEffect {
    visual_effect(VisualEffectMaterial::Sheet)
        .blending(VisualEffectBlending::WithinWindow)
        .appearance(crate::primitives::theme_bridge::backdrop_appearance(dark))
}

pub fn popover_tint(dark: bool) -> Hsla {
    crate::primitives::theme_bridge::hsla(ardia_theme::theme_file::base_roles(dark).popover_tint)
}

pub fn popover_material(radius: f32, p: &Palette) -> [AnyElement; 2] {
    [
        material_layer(POPOVER_MATERIAL, radius, POPOVER_BORDER, p.surface_dark).into_any_element(),
        div()
            .absolute()
            .inset_0()
            .rounded(px(concentric(radius, POPOVER_BORDER)))
            .bg(popover_tint(p.surface_dark))
            .into_any_element(),
    ]
}

pub fn popover_triangle_material(corners: [[f32; 2]; 3], dark: bool) -> VisualEffect {
    material_layer(POPOVER_MATERIAL, 0., 0., dark).triangle(corners)
}

pub fn panel_triangle_glass(corners: [[f32; 2]; 3], p: &Palette) -> impl IntoElement {
    liquid_glass()
        .absolute()
        .inset_0()
        .style(LiquidGlassStyle::Regular)
        .tint(gpui::Rgba::from(p.glass_panel_tint))
        .triangle(corners)
}

pub fn surface(glass: bool, radius: f32, p: &Palette) -> gpui::Div {
    if glass {
        div().rounded(px(radius))
    } else {
        div()
            .rounded(px(radius))
            .bg(p.popover_fill)
            .border(px(POPOVER_BORDER))
            .border_color(p.popover_border)
            .shadow(panel_shadows(p))
            .children(popover_material(radius, p))
    }
}

pub type PagePanel = crate::content::web_slot::PageHoleShell<gpui::Stateful<gpui::Div>>;

fn panel_shell(
    id: impl Into<ElementId>,
    glass: bool,
    radius: f32,
    p: &Palette,
    occlude: bool,
) -> PagePanel {
    let shell = div()
        .id(id)
        .relative()
        .when(occlude, |this| this.occlude())
        .rounded(px(radius))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
    let shell = if glass {
        shell
            .shadow(crate::primitives::glass::glass_shadow(
                crate::primitives::glass::GlassShadowSize::Panel,
            ))
            .shadow_outside_only()
            .child(
                liquid_glass()
                    .id(crate::primitives::glass::PANEL_GLASS_ID)
                    .absolute()
                    .inset_0()
                    .rounded(px(radius))
                    .style(LiquidGlassStyle::Regular)
                    .tint(gpui::Rgba::from(p.glass_panel_tint)),
            )
    } else {
        shell
            .bg(p.popover_fill)
            .border(px(POPOVER_BORDER))
            .border_color(p.popover_border)
            .shadow(panel_shadows(p))
            .children(popover_material(radius, p))
    };
    crate::content::web_slot::page_hole_shell(shell, radius)
}

pub fn glass_panel(id: impl Into<ElementId>, glass: bool, radius: f32, p: &Palette) -> PagePanel {
    panel_shell(id, glass, radius, p, true)
}

pub fn hover_glass_panel(
    id: impl Into<ElementId>,
    glass: bool,
    radius: f32,
    p: &Palette,
) -> PagePanel {
    panel_shell(id, glass, radius, p, false)
}

pub fn popover(id: impl Into<ElementId>, glass: bool, width: f32, p: &Palette) -> PagePanel {
    glass_panel(id, glass, panel::RADIUS, p)
        .w(px(width))
        .flex()
        .flex_col()
        .py(px(panel::LIST_PADDING))
        .text_color(p.text)
}

pub fn separator(p: &Palette) -> impl IntoElement {
    div()
        .mx(px(panel::INSET))
        .my(px(panel::SEPARATOR_GAP))
        .h(px(0.5))
        .bg(p.divider)
}

pub fn section_label(text: impl Into<SharedString>, p: &Palette) -> impl IntoElement {
    div()
        .px(px(panel::INSET))
        .pt(px(6.))
        .pb(px(4.))
        .text_size(px(crate::primitives::tokens::type_size::caption()))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.text_tertiary)
        .child(crate::i18n::shared(text.into()))
}

pub const TOOLTIP_PAD_X: f32 = 6.5;
pub const TOOLTIP_PAD_Y: f32 = 5.;
pub const TOOLTIP_RING: f32 = 0.5;
pub fn tooltip_text() -> f32 {
    crate::primitives::tokens::type_size::small()
}
pub const TOOLTIP_SHADOW_Y: f32 = 1.;
pub const TOOLTIP_SHADOW_RADIUS: f32 = 4.;

pub fn tooltip_above_plate_raw(text: impl Into<SharedString>, p: &Palette) -> gpui::Div {
    let radius = ardia_theme::tokens::radius::control();
    div()
        .p(px(TOOLTIP_RING))
        .rounded(px(radius + TOOLTIP_RING))
        .border(px(TOOLTIP_RING))
        .border_color(p.tooltip_ring)
        .shadow(vec![shadow(
            p.tooltip_shadow,
            TOOLTIP_SHADOW_Y,
            TOOLTIP_SHADOW_RADIUS,
        )])
        .child(
            div()
                .px(px(TOOLTIP_PAD_X))
                .py(px(TOOLTIP_PAD_Y))
                .rounded(px(radius))
                .bg(p.tooltip_fill)
                .border(px(1.))
                .border_color(p.panel_border)
                .text_size(px(tooltip_text()))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.tooltip_text)
                .whitespace_nowrap()
                .child(text.into()),
        )
}

pub const CARD_SHADOW_Y: f32 = 6.;
pub const CARD_SHADOW_RADIUS: f32 = 16.;

pub fn hover_card(width: f32, p: &Palette) -> gpui::Div {
    hover_card_surface(p).w(px(width))
}

pub fn hover_card_surface(p: &Palette) -> gpui::Div {
    div()
        .rounded(px(panel::RADIUS))
        .bg(p.panel)
        .border(px(0.5))
        .border_color(p.panel_border)
        .shadow(vec![shadow(
            p.card_shadow,
            CARD_SHADOW_Y,
            CARD_SHADOW_RADIUS,
        )])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltips_wait_like_macos_and_warm_up_after_one_was_shown() {
        let now = Instant::now();
        assert_eq!(tooltip_reveal_after(None, now), Duration::from_millis(1030));
        assert_eq!(
            tooltip_reveal_after(Some(now - Duration::from_millis(1200)), now),
            Duration::from_millis(1030)
        );
        assert_eq!(
            tooltip_reveal_after(Some(now - Duration::from_millis(600)), now),
            Duration::ZERO
        );
        assert_eq!(
            tooltip_reveal_after(Some(now - Duration::from_millis(16)), now),
            Duration::ZERO
        );
    }

    #[test]
    fn tooltip_drop_stamps_warm_window_only_when_previously_shown() {
        ACTIVE_TOOLTIPS.with(|active| active.set(0));
        LAST_TOOLTIP_SHOWN.with(|last| last.set(None));
        {
            let _unshown = TooltipView {
                text: "One".into(),
                fill: gpui::black(),
                color: gpui::white(),
                glass: false,
                glass_tint: gpui::transparent_black(),
                reveal_at: Instant::now() + Duration::from_secs(1),
                waiting: false,
                was_shown: false,
            };
        }
        assert!(LAST_TOOLTIP_SHOWN.with(Cell::get).is_none());
        {
            let _shown = TooltipView {
                text: "Two".into(),
                fill: gpui::black(),
                color: gpui::white(),
                glass: false,
                glass_tint: gpui::transparent_black(),
                reveal_at: Instant::now(),
                waiting: false,
                was_shown: true,
            };
        }
        assert!(LAST_TOOLTIP_SHOWN.with(Cell::get).is_some());
        LAST_TOOLTIP_SHOWN.with(|last| last.set(None));
        ACTIVE_TOOLTIPS.with(|active| active.set(0));
    }

    #[test]
    fn active_tooltip_keeps_next_tooltip_warm_without_a_heartbeat_timer() {
        ACTIVE_TOOLTIPS.with(|active| active.set(1));
        LAST_TOOLTIP_SHOWN
            .with(|last| last.set(Some(motion_clock::now() - Duration::from_secs(10))));
        let next = TooltipView::new("Next".into(), true);
        let cold_wait = tooltip_reveal_after(None, motion_clock::now());
        assert!(
            next.reveal_at
                .saturating_duration_since(motion_clock::now())
                < cold_wait
        );
        drop(next);
        ACTIVE_TOOLTIPS.with(|active| active.set(0));
        LAST_TOOLTIP_SHOWN.with(|last| last.set(None));
    }

    #[test]
    fn tooltip_plates_use_the_measured_system_colours() {
        let (dark_fill, dark_text) = native_tooltip_colors(true);
        let (light_fill, light_text) = native_tooltip_colors(false);
        assert!(dark_fill.l < 0.3 && dark_text.l > 0.9);
        assert!(light_fill.l > 0.9 && light_text.l < 0.3);
    }
}
