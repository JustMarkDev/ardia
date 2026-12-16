use ardia_state::settings::ContainerIndicator;
use gpui::{AnyElement, Hsla, IntoElement, ParentElement, Styled, div};

use crate::look::Palette;
use crate::primitives::tokens::space;
use crate::scale::px;
use crate::settings::mini_window::Look;
use crate::sidebar::row_look::{ContainerMark, container_wash_inset};

const TAB_HEIGHT: f32 = 14.0;
const TAB_WIDTH: f32 = 34.0;
const TAB_RADIUS: f32 = crate::primitives::tokens::radius::BADGE;
const LINE_INSET: f32 = 3.0;

fn tab(base: Hsla, style: Option<ContainerIndicator>) -> AnyElement {
    let body = div()
        .relative()
        .w(px(TAB_WIDTH))
        .h(px(TAB_HEIGHT))
        .rounded(px(TAB_RADIUS))
        .overflow_hidden()
        .bg(base);
    match style {
        Some(style) => body
            .child(container_wash_inset(
                ContainerMark {
                    color: crate::primitives::theme_bridge::hsla(
                        ardia_theme::ProfileColor::Orange.spec().swatch,
                    ),
                    style,
                },
                TAB_RADIUS,
                LINE_INSET,
            ))
            .into_any_element(),
        None => body.into_any_element(),
    }
}

pub fn preview(p: &Palette, style: ContainerIndicator) -> AnyElement {
    let plain = Look::settings(p).bar;
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(space::XS))
        .child(tab(plain, None))
        .child(tab(plain, Some(style)))
        .child(tab(plain, None))
        .into_any_element()
}
