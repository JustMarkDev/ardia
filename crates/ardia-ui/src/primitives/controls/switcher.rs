use super::{PushButton, level_shadow};
use crate::primitives::theme_bridge::hsla;
use crate::scale::px;
use ardia_theme::motion::ease::lerp;
use ardia_theme::tokens::{SHADE, radius, shadow, space, switcher::DeckColors, switcher_roles};
use gpui::{
    App, BoxShadow, Div, ElementId, Hsla, SharedString, Stateful, Styled, Window, prelude::*,
};

impl PushButton {
    pub(crate) fn option_on_press(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        action: impl Fn(&mut Window, &mut App) + 'static,
        height: f32,
        selection: Option<Hsla>,
    ) -> Stateful<Div> {
        Self::on_press(id, label, action)
            .h(px(height))
            .px(px(space::ML))
            .rounded(px(radius::card().min(radius::capsule(height))))
            .flex()
            .items_center()
            .gap(px(space::ML))
            .when_some(selection, |this, fill| this.bg(fill))
    }

    pub(crate) fn preview_on_press(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        action: impl Fn(&mut Window, &mut App) + 'static,
        colors: &DeckColors,
        dark: bool,
        card_radius: f32,
        receded: Option<(f32, Hsla)>,
    ) -> Stateful<Div> {
        let card = Self::on_press(id, label, action)
            .rounded(px(card_radius))
            .shadow_outside_only();
        if let Some((weight, edge)) = receded {
            card.bg(hsla(colors.card_receded))
                .child(
                    gpui::div()
                        .absolute()
                        .inset_0()
                        .rounded(px(card_radius))
                        .border(px(1.0))
                        .border_color(edge),
                )
                .shadow(receded_shadows(dark, weight))
        } else {
            card.bg(hsla(colors.card_active))
                .shadow(active_shadows(dark))
        }
    }
}

fn active_shadows(dark: bool) -> Vec<BoxShadow> {
    let roles = switcher_roles(dark);
    vec![
        level_shadow(
            hsla(SHADE).opacity(roles.active_shadow_alpha),
            &shadow::DIALOG,
        ),
        level_shadow(
            hsla(SHADE).opacity(roles.contact_shadow_alpha),
            &shadow::CONTACT,
        ),
    ]
}

fn receded_shadows(dark: bool, weight: f32) -> Vec<BoxShadow> {
    let alpha = switcher_roles(dark).receded_shadow_alpha * lerp(0.65, 1.0, weight);
    vec![level_shadow(
        hsla(SHADE).opacity(alpha),
        &shadow::FLOATING_SIDEBAR,
    )]
}
