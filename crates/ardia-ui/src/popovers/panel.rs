use ardia_theme::layout::panel;
use ardia_theme::tokens::{TypeSize, radius, space};
use gpui::{
    AnyElement, App, ClickEvent, ElementId, FontWeight, Hsla, IntoElement, ParentElement,
    SharedString, Styled, Window, div, prelude::*,
};

use crate::look::Palette;
use crate::primitives::controls::{ButtonKind, PUSH_HEIGHT, PushButton, glass_panel, shadow};
use crate::primitives::icons::{Icon, icon};
use crate::scale::px;

pub const PILL_HEIGHT: f32 = PUSH_HEIGHT;
pub const VALUE_HEIGHT: f32 = 22.0;
pub const VALUE_PAD: f32 = space::S;

pub fn surface(
    id: impl Into<ElementId>,
    width: f32,
    p: &Palette,
) -> crate::primitives::controls::PagePanel {
    glass_panel(id, p.glass, radius::card(), p)
        .w(px(width))
        .flex()
        .flex_col()
        .text_color(p.text)
}

pub fn header(
    glyph: AnyElement,
    title: impl Into<SharedString>,
    accessory: Option<AnyElement>,
    p: &Palette,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(panel::ICON_GAP))
        .px(px(panel::INSET))
        .pt(px(panel::INSET))
        .pb(px(panel::HEADER_GAP))
        .child(
            div()
                .flex_none()
                .size(px(panel::ICON_SLOT))
                .flex()
                .items_center()
                .justify_center()
                .child(glyph),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(TypeSize::Body.points()))
                .line_height(px(TypeSize::Body.line_height()))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text)
                .child(title.into()),
        )
        .children(accessory)
        .into_any_element()
}

pub fn pill(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    p: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    PushButton::new(id, title, p)
        .on_click(on_click)
        .into_any_element()
}

pub fn primary_pill(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    p: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    PushButton::new(id, title, p)
        .kind(ButtonKind::Primary)
        .on_click(on_click)
        .into_any_element()
}

pub fn value_button(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    chevron: Icon,
    p: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let hover = p.toolbar_hover;
    let title: SharedString = title.into();
    PushButton::surface(id, title.clone(), on_click)
        .flex_none()
        .mr(px(-VALUE_PAD))
        .h(px(VALUE_HEIGHT))
        .pl(px(space::M))
        .pr(px(VALUE_PAD))
        .rounded(px(radius::badge()))
        .flex()
        .items_center()
        .gap(px(space::XS))
        .hover(move |style| style.bg(hover))
        .cursor_pointer()
        .child(
            div()
                .text_size(px(TypeSize::Small.points()))
                .text_color(p.text_secondary)
                .child(title),
        )
        .child(icon(chevron, 9., p.text_secondary))
        .into_any_element()
}

pub fn icon_tile(glyph: Icon, fill: Hsla, ink: Hsla) -> AnyElement {
    let (side, size) = crate::primitives::shapes::IconTileSize::M.metrics();
    div()
        .flex_none()
        .size(px(side))
        .rounded(px(radius::control()))
        .bg(fill)
        .flex()
        .items_center()
        .justify_center()
        .child(icon(glyph, size, ink))
        .into_any_element()
}

pub fn card_shadow(p: &Palette) -> Vec<gpui::BoxShadow> {
    vec![shadow(p.shadow.opacity(0.8), 6., 16.)]
}
