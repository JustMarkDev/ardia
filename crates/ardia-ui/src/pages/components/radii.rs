use super::*;
use crate::primitives::tokens::capsule;

const SAMPLE_HEIGHT: f32 = space::HUGE * 2.;

fn specimen(p: &Palette, name: &'static str, usage: String, corner: f32) -> Div {
    let value = if corner == capsule(SAMPLE_HEIGHT) {
        "Pill".to_owned()
    } else {
        format!("{corner} pt")
    };
    stack()
        .flex_1()
        .min_w(px(216.))
        .max_w_full()
        .gap(px(space::L))
        .child(
            div()
                .h(px(SAMPLE_HEIGHT))
                .rounded(px(corner))
                .border_1()
                .border_color(p.control_border)
                .bg(gpui::linear_gradient(
                    45.,
                    gpui::linear_color_stop(p.control, 0.),
                    gpui::linear_color_stop(p.group_fill, 0.75),
                )),
        )
        .child(
            stack()
                .gap(px(space::XXS))
                .child(
                    row()
                        .justify_between()
                        .child(div().font_weight(FontWeight::MEDIUM).child(name))
                        .child(caption(p, value).font_family(crate::look::mono_font())),
                )
                .child(caption(p, usage).text_color(p.panel_text.supporting)),
        )
}

impl Gallery {
    pub(super) fn radii(&self, p: &Palette) -> Div {
        let samples = [
            (
                "Small",
                radius::badge(),
                "Checkboxes, badges and compact tags",
            ),
            (
                "Medium",
                radius::control(),
                "Buttons, inputs, rows, tabs and tiles",
            ),
            (
                "Large",
                radius::card(),
                "Cards, popovers, dialogs and sheets",
            ),
            (
                "Full",
                capsule(SAMPLE_HEIGHT),
                "Pills, switches, circular buttons and toasts",
            ),
        ];
        let cards =
            samples.map(|(name, corner, usage)| specimen(p, name, usage.to_owned(), corner));
        stack()
            .debug_selector(|| "gallery-radius".into())
            .gap(px(space::XXL))
            .child(titled(
                p,
                "Corner radius",
                "Four tiers  ·  Derive nested corners with outer − inset",
                row().items_start().gap(px(space::XXL)).children(cards),
            ))
            .child(caption(
                p,
                "Leave square edges unrounded. For nested corners, subtract the inset from the outer radius.",
            ))
    }
}
