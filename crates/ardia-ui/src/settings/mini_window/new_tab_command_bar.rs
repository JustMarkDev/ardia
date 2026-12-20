use gpui::{AnyElement, IntoElement, div, prelude::*, relative};

use super::line;
use crate::look::Palette;
use crate::primitives::icons::{Icon, icon};
use crate::primitives::tokens::{HAIRLINE, icon_size, opacity, radius, shadow, shadows, space};
use crate::scale::px;

pub fn new_tab_command_bar(p: &Palette, expanded: bool) -> AnyElement {
    let panel_id = if expanded {
        "expanded-preview-panel"
    } else {
        "compact-preview-panel"
    };

    let field_height = space::XXL;
    let panel_radius = if expanded {
        radius::control()
    } else {
        radius::capsule(field_height)
    };

    let panel_edge = if p.dark {
        p.popover_border
            .blend(p.text_secondary.opacity(opacity::TINT_WASH))
    } else {
        p.popover_border
    };

    let placeholder = p.text_secondary.opacity(opacity::HALF);
    let suggestion = p.text_secondary.opacity(opacity::DIMMED);

    let panel = div()
        .id(panel_id)
        .debug_selector(move || panel_id.into())
        .w(relative(0.70))
        .flex_none()
        .flex()
        .flex_col()
        .rounded(px(panel_radius))
        .border(px(HAIRLINE))
        .border_color(panel_edge)
        .bg(p.ntp_bar)
        .shadow(shadows(&shadow::CONTACT, p.dark))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(space::XS))
                .h(px(field_height))
                .px(px(space::M))
                .child(icon(Icon::Search, icon_size::S, p.text_secondary))
                .child(line(0.36, placeholder)),
        )
        .when(expanded, |panel| {
            panel
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .border_t(px(HAIRLINE))
                        .border_color(p.ntp_bar_border)
                        .p(px(space::XXS))
                        .children([0.72, 0.53, 0.63].into_iter().enumerate().map(
                            |(index, width)| {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(space::XS))
                                    .h(px(space::L))
                                    .px(px(space::XS))
                                    .rounded(px(radius::badge()))
                                    .when(index == 0, |row| row.bg(p.command_selected))
                                    .child(
                                        div()
                                            .flex_none()
                                            .size(px(space::XS))
                                            .rounded(px(radius::capsule(space::XS)))
                                            .bg(suggestion),
                                    )
                                    .child(line(width, suggestion))
                            },
                        )),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .px(px(space::XS))
                        .pb(px(space::XS))
                        .child(
                            div()
                                .w(px(space::XL))
                                .h(px(space::XS))
                                .rounded(px(radius::capsule(space::XS)))
                                .bg(placeholder),
                        ),
                )
        });

    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(panel)
        .into_any_element()
}
