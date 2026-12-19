use super::*;
use crate::primitives::glass_states::{GlassBacking, GlassStates, stateful_glass};
use crate::primitives::tokens::opacity;
use crate::primitives::tokens::typography::TextRole;

pub const QUIET_LINK_ROLE: TextRole = TextRole::Tiny;
pub const QUIET_LINK_GLYPH_GAP: f32 = space::XS;
pub const TINTED_LABEL_ROLE: TextRole = TextRole::SupportingEmphasis;
pub const TINTED_PRESSED_OPACITY: f32 = opacity::STRONG;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QuietLinkInk {
    pub rest: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
}

pub fn quiet_link_ink(p: &Palette) -> QuietLinkInk {
    QuietLinkInk {
        rest: p.text_tertiary,
        hover: p.text,
        pressed: p.text_secondary,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QuietLinkSize {
    pub height: f32,
    pub text: f32,
}

impl QuietLinkSize {
    pub fn scaled(height: f32, scale: impl Fn(f32) -> f32) -> Self {
        QuietLinkSize {
            height,
            text: scale(QUIET_LINK_ROLE.metrics().0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PushTint {
    Solid { fill: Hsla, ink: Hsla },
    Glass { states: GlassStates, ink: Hsla },
}

impl PushTint {
    pub const fn ink(self) -> Hsla {
        match self {
            PushTint::Solid { ink, .. } | PushTint::Glass { ink, .. } => ink,
        }
    }

    pub const fn fill(self) -> Option<Hsla> {
        match self {
            PushTint::Solid { fill, .. } => Some(fill),
            PushTint::Glass { .. } => None,
        }
    }
}

impl PushButton {
    pub(crate) fn target(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
    ) -> Stateful<Div> {
        div().id(id).a11y_button(label)
    }

    pub fn on_press(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        action: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        let action = Rc::new(action);
        let accessible = action.clone();
        Self::target(id, label)
            .on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
                accessible(window, cx)
            })
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                action(window, cx);
            })
    }

    pub fn surface(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        clicks(div().id(id), Some(Rc::new(handler)), Some(label.into()))
    }

    pub fn quiet_link(
        id: &'static str,
        label: impl Into<SharedString>,
        size: QuietLinkSize,
        p: &Palette,
        press: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        let ink = quiet_link_ink(p);
        Self::surface(id, label, press)
            .group(id)
            .h(px(size.height))
            .flex()
            .items_center()
            .text_size(px(size.text))
            .font_weight(QUIET_LINK_ROLE.metrics().2)
            .text_color(ink.rest)
            .cursor_pointer()
            .hover(move |style| style.text_color(ink.hover))
            .active(move |style| style.text_color(ink.pressed))
    }

    pub fn quiet_link_glyph(
        group: &'static str,
        frame: (f32, f32),
        p: &Palette,
        layer: impl Fn(Hsla) -> AnyElement,
    ) -> Div {
        let ink = quiet_link_ink(p);
        let overlay = || {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
        };
        div()
            .flex_none()
            .w(px(frame.0))
            .h(px(frame.1))
            .mr(px(QUIET_LINK_GLYPH_GAP))
            .relative()
            .child(
                overlay()
                    .group_hover(group, |style| style.opacity(0.))
                    .child(layer(ink.rest)),
            )
            .child(
                overlay()
                    .opacity(0.)
                    .group_hover(group, |style| style.opacity(1.))
                    .child(layer(ink.hover)),
            )
    }

    pub fn tinted(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        tint: PushTint,
        corner: f32,
        look: &Look,
        press: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        let face = Self::surface(id, label, press)
            .relative()
            .h(px(PUSH_HEIGHT))
            .rounded(px(corner))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(tint.ink());
        match tint {
            PushTint::Solid { fill, .. } => face
                .bg(fill)
                .active(|style| style.opacity(TINTED_PRESSED_OPACITY)),
            PushTint::Glass { states, .. } => face
                .group(GLASS_CONTROL_GROUP)
                .child(stateful_glass(look, corner, states, GlassBacking::Native)),
        }
    }

    pub fn tinted_label(text: impl Into<SharedString>, scale: impl Fn(f32) -> f32) -> Div {
        let (size, _, weight) = TINTED_LABEL_ROLE.metrics();
        div()
            .relative()
            .px(px(space::ML))
            .text_size(px(scale(size)))
            .font_weight(weight)
            .whitespace_nowrap()
            .child(crate::i18n::shared(text.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::glass::GlassState;

    fn looks() -> Vec<Look> {
        let state = crate::mock::fresh_state();
        [gpui::WindowAppearance::Dark, gpui::WindowAppearance::Light]
            .map(|appearance| Look::new(&state, "missing", appearance))
            .to_vec()
    }

    #[test]
    fn quiet_links_rest_tertiary_brighten_on_hover_and_settle_secondary_when_pressed() {
        for look in looks() {
            let p = look.p;
            let ink = quiet_link_ink(&p);
            assert_eq!(
                (ink.rest, ink.hover, ink.pressed),
                (p.text_tertiary, p.text, p.text_secondary)
            );
            let size = QuietLinkSize::scaled(21.0, |points| points * 2.0);
            assert_eq!(size.text, TypeSize::Tiny.points() * 2.0);
            let mut link = PushButton::quiet_link("quiet", "Clear", size, &p, |_, _, _| {});
            let style = link.style();
            assert_eq!(style.size.height, Some(px(21.0).into()));
            assert_eq!(style.text.font_weight, Some(FontWeight::MEDIUM));
            assert_eq!(style.text.color, Some(p.text_tertiary));
            assert_eq!(
                style.text.font_size,
                Some(px(TypeSize::Tiny.points() * 2.0).into())
            );
        }
        assert_eq!(QUIET_LINK_ROLE.metrics().2, FontWeight::MEDIUM);
    }

    #[test]
    fn tinted_buttons_take_their_fill_and_ink_from_the_tint_or_a_glass_backing() {
        for look in looks() {
            let p = look.p;
            let solid = PushTint::Solid {
                fill: p.tab_selected,
                ink: p.text_selected,
            };
            let mut button = PushButton::tinted(
                "tinted",
                "Update",
                solid,
                radius::control(),
                &look,
                |_, _, _| {},
            );
            let style = button.style();
            assert_eq!(style.background, Some(p.tab_selected.into()));
            assert_eq!(style.text.color, Some(p.text_selected));
            assert_eq!(style.size.height, Some(px(PUSH_HEIGHT).into()));
            let glass = PushTint::Glass {
                states: GlassStates {
                    rest: Some(GlassState::Lit),
                    lit: GlassState::Pressed,
                    pressed: Some(GlassState::Active),
                },
                ink: p.text,
            };
            assert_eq!(glass.fill(), None);
            assert_eq!(solid.fill(), Some(p.tab_selected));
            let mut glassy = PushButton::tinted(
                "tinted",
                "Update",
                glass,
                radius::control(),
                &look,
                |_, _, _| {},
            );
            let style = glassy.style();
            assert_eq!(style.background, None);
            assert_eq!(style.text.color, Some(p.text));
            let mut label = PushButton::tinted_label("Update", |points| points);
            let label_style = label.style();
            assert_eq!(
                label_style.text.font_size,
                Some(px(TypeSize::Small.points()).into())
            );
            assert_eq!(label_style.text.font_weight, Some(FontWeight::MEDIUM));
            assert_eq!(label_style.padding.left, Some(px(space::ML).into()));
        }
        assert_eq!(TINTED_PRESSED_OPACITY, opacity::STRONG);
    }
}
