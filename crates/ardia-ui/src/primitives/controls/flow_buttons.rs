use crate::primitives::a11y::Accessible;
use crate::primitives::hover_fill::pressed_scale;
use crate::primitives::icons::{Icon, icon};
use crate::primitives::tokens::{DISABLED_OPACITY, THICK_HAIRLINE, capsule, press_scale, space};
use crate::scale::px;
use gpui::{
    AnyElement, App, ClickEvent, FontWeight, Hsla, IntoElement, ParentElement, SharedString,
    Styled, Window, div, prelude::*,
};

pub const BUTTON_HEIGHT: f32 = 36.;
pub type Click = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub primary: Hsla,
    pub primary_hover: Hsla,
    pub primary_text: Hsla,
    pub button: Hsla,
    pub button_hover: Hsla,
    pub button_text: Hsla,
    pub outlined_hover: Hsla,
    pub no_thanks_border: Hsla,
    pub no_thanks_text: Hsla,
    pub glass: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ChoiceMaterial {
    pub ink: super::ChoiceInk,
    pub dark: bool,
    pub glass: Option<[Hsla; 2]>,
}

impl ChoiceMaterial {
    pub fn over_backdrop(look: &crate::look::Look, p: &crate::look::Palette) -> Self {
        use crate::primitives::glass::{GlassLook, GlassState, control_glass_tint};
        let glass = look.glass.then(|| {
            let tint = GlassLook::of_look(look).tint;
            [GlassState::Rest, GlassState::Active].map(|state| {
                crate::primitives::theme_bridge::hsla(control_glass_tint(&look.theme, state, tint))
            })
        });
        let mut ink = super::ChoiceInk::of(p);
        ink.edge_selected = if look.high_contrast {
            p.ring_radio_on
        } else {
            p.ring_radio_on
                .opacity(ardia_theme::tokens::opacity::TINT_HOVER)
        };
        Self {
            ink,
            dark: look.dark,
            glass,
        }
    }
}

pub fn backdrop_wash(dark: bool, alpha: f32) -> Hsla {
    let ink = if dark {
        ardia_theme::tokens::SPECULAR
    } else {
        ardia_theme::tokens::SHADE
    };
    crate::primitives::theme_bridge::hsla(ink.with_alpha(alpha))
}

impl Colors {
    pub fn control_palette(&self, p: &crate::look::Palette) -> crate::look::Palette {
        crate::look::Palette {
            form_accent: p.ring_radio_on,
            on_accent: self.primary_text,
            control: p.ring_radio_fill,
            control_border: p.ring_radio_border,
            ..*p
        }
    }

    pub fn over_backdrop(dark: bool, glass: bool) -> Self {
        let wash = |alpha| backdrop_wash(dark, alpha);
        Self {
            primary: wash(0.85),
            primary_hover: wash(0.9),
            primary_text: backdrop_wash(!dark, 1.0),
            button: wash(0.08),
            button_hover: wash(0.1),
            button_text: wash(1.0),
            outlined_hover: wash(0.03),
            no_thanks_border: wash(if dark { 0.2 } else { 0.1 }),
            no_thanks_text: wash(0.5),
            glass,
        }
    }
}

fn button(face: gpui::Div, id: SharedString, title: SharedString) -> gpui::Stateful<gpui::Div> {
    let selector = id.to_string();
    face.id(id)
        .a11y_button(title)
        .debug_selector(move || selector)
}

fn button_glass() -> AnyElement {
    crate::primitives::glass::regular_glass_fill(capsule(BUTTON_HEIGHT))
}

fn outlined(face: gpui::Div, ink: &Colors) -> gpui::Div {
    if ink.glass {
        face.child(button_glass())
    } else {
        face.border(px(THICK_HAIRLINE))
            .border_color(ink.no_thanks_border)
    }
}

pub fn text_action(id: &'static str, label: &'static str, ink: Hsla) -> gpui::Stateful<gpui::Div> {
    button(
        div()
            .text_size(px(crate::primitives::tokens::type_size::body()))
            .text_color(ink),
        id.into(),
        label.into(),
    )
    .cursor_pointer()
    .child(label)
}

pub fn text_link(
    id: &'static str,
    label: &'static str,
    ink: Hsla,
    hover: Hsla,
) -> gpui::Stateful<gpui::Div> {
    text_action(id, label, ink)
        .h(px(BUTTON_HEIGHT))
        .flex()
        .items_center()
        .font_weight(FontWeight::MEDIUM)
        .hover(move |s| s.text_color(hover))
}

fn button_face() -> gpui::Div {
    div()
        .h(px(BUTTON_HEIGHT))
        .rounded(px(capsule(BUTTON_HEIGHT)))
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(crate::primitives::tokens::type_size::body()))
}

pub fn circle_button(
    id: impl Into<SharedString>,
    title: &'static str,
    ink: &Colors,
    on_click: Option<Click>,
) -> gpui::Stateful<gpui::Div> {
    let ink = *ink;
    button(outlined(button_face(), &ink), id.into(), title.into())
        .aria_disabled(on_click.is_none())
        .flex_none()
        .w(px(BUTTON_HEIGHT))
        .map(|this| match on_click {
            Some(click) => this
                .cursor_pointer()
                .hover(move |s| s.bg(ink.outlined_hover))
                .active(|s| pressed_scale(s, press_scale::ICON))
                .on_click(click),
            None => this.opacity(DISABLED_OPACITY),
        })
}

pub fn primary_button(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    arrow: bool,
    disabled: bool,
    ink: &Colors,
    on_click: Click,
) -> AnyElement {
    let ink = *ink;
    let title = title.into();
    let label = ink.primary_text;
    button(button_face(), id.into(), title.clone())
        .aria_disabled(disabled)
        .px(px(space::XXL))
        .gap(px(space::S))
        .bg(ink.primary)
        .when(disabled, |this| this.opacity(DISABLED_OPACITY))
        .when(!disabled, |this| {
            this.cursor_pointer()
                .hover(move |s| s.bg(ink.primary_hover))
                .active(|s| pressed_scale(s, press_scale::CONTROL))
                .on_click(on_click)
        })
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(label)
        .child(title)
        .when(arrow, |this| this.child(icon(Icon::ArrowRight, 11., label)))
        .into_any_element()
}

pub fn secondary_button(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    filled: bool,
    ink: &Colors,
    on_click: Click,
) -> AnyElement {
    let title = title.into();
    let hover = if filled && !ink.glass {
        ink.button_hover
    } else {
        ink.outlined_hover
    };
    button(
        secondary_button_face(title.clone(), filled, ink),
        id.into(),
        title,
    )
    .cursor_pointer()
    .hover(move |s| s.bg(hover))
    .active(|s| pressed_scale(s, press_scale::CONTROL))
    .on_click(on_click)
    .into_any_element()
}

pub fn secondary_button_face(title: SharedString, filled: bool, ink: &Colors) -> gpui::Div {
    let face = button_face().px(px(space::XL));
    if filled && !ink.glass {
        face.bg(ink.button)
    } else {
        outlined(face, ink)
    }
    .font_weight(FontWeight::MEDIUM)
    .text_color(if filled {
        ink.button_text
    } else {
        ink.no_thanks_text
    })
    .child(title)
}

pub fn back_button(
    id: impl Into<SharedString>,
    ink: &Colors,
    on_click: Option<Click>,
) -> AnyElement {
    circle_button(id, "Back", ink, on_click)
        .child(icon(Icon::ChevronLeft, 12., ink.no_thanks_text))
        .into_any_element()
}
