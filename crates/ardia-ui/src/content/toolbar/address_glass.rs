use super::{ToolbarInk, dark_site_glass, glass_lit, glass_rest};
use crate::scale::px;
use gpui::{AnyElement, Hsla, IntoElement, ParentElement, Styled, div, prelude::*};

#[derive(IntoElement)]
pub(super) struct AddressGlass {
    radius: f32,
    fallback: Hsla,
    dark: bool,
}

impl gpui::RenderOnce for AddressGlass {
    fn render(self, _: &mut gpui::Window, _: &mut gpui::App) -> impl IntoElement {
        div()
            .absolute()
            .inset_0()
            .rounded(px(self.radius))
            .bg(self.fallback)
            .when(self.dark, |this| {
                this.shadow(crate::primitives::glass::surface_edge_glow())
                    .children(crate::primitives::glass::surface_rim(
                        true,
                        self.radius,
                        crate::primitives::glass::SURFACE_GLASS_RIM_DARK,
                    ))
            })
    }
}

pub(super) fn address_face(
    ink: &ToolbarInk,
    look: &crate::look::Look,
    radius: f32,
    hovered: bool,
) -> AnyElement {
    if look.glass {
        return address_glass(ink, look, radius, hovered).into_any_element();
    }
    div()
        .absolute()
        .inset_0()
        .rounded(px(radius))
        .when(hovered, |this| this.bg(ink.pill))
        .into_any_element()
}

fn address_glass(
    ink: &ToolbarInk,
    look: &crate::look::Look,
    radius: f32,
    hovered: bool,
) -> AddressGlass {
    AddressGlass {
        radius,
        fallback: if hovered {
            glass_lit(ink, look)
        } else {
            glass_rest(ink)
        },
        dark: dark_site_glass(ink),
    }
}
