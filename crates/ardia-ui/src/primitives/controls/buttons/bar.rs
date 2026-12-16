use super::*;
use crate::primitives::glass::GlassState;
use crate::primitives::glass_states::{GlassBacking, GlassStates, stateful_glass};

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
    look: &Look,
    corner: f32,
    shown: Interaction,
    enabled: bool,
) -> E {
    if look.glass {
        let states = if enabled {
            GlassStates::TILE
        } else {
            GlassStates::held(GlassState::Rest)
        };
        return element.child(stateful_glass(look, corner, states, GlassBacking::Surface));
    }
    let fill = if shown.pressed {
        look.p.toolbar_pressed
    } else {
        look.p.row_hover
    };
    element
        .children(hover_fill(shown, fill, corner))
        .child(border_layer(look.p.chip_border, BORDER_WIDTH, corner))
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
