use super::*;

pub(super) fn bar_edge(icon: bool) -> f32 {
    if icon { space::M } else { space::L }
}

pub fn bar_pill_width(label: f32, leading: bool, trailing: bool) -> f32 {
    let side = |icon| {
        bar_edge(icon)
            + if icon {
                bar_button::GLYPH_BOX + space::S
            } else {
                0.
            }
    };
    (label + side(leading) + side(trailing)).max(pill_height::BAR)
}

pub(super) fn bar_surface<E: ParentElement>(
    element: E,
    border: Hsla,
    fill: Hsla,
    corner: f32,
    shown: Interaction,
) -> E {
    element
        .children(hover_fill(shown, fill, corner))
        .child(border_layer(border, BORDER_WIDTH, corner))
}

pub(super) fn bar_glyph(glyph: Icon, color: Hsla, selector: Option<String>) -> Div {
    div()
        .when_some(selector, |this, name| this.debug_selector(move || name))
        .relative()
        .flex_none()
        .size(px(bar_button::GLYPH_BOX))
        .flex()
        .items_center()
        .justify_center()
        .child(icon(glyph, bar_button::GLYPH, color).weight(SymbolWeight::Medium))
}
