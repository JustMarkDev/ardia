use crate::look::Palette;
use crate::scale::px;
use ardia_theme::tokens::{TypeSize, radius, space, swatch};
use gpui::{App, ClickEvent, Div, SharedString, Stateful, Window, div, prelude::*};

pub const SWATCH_PRESS_OPACITY: f32 = 0.9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkTone {
    Accent,
    Form,
}

impl LinkTone {
    pub fn ink(self, p: &Palette) -> gpui::Hsla {
        match self {
            LinkTone::Accent => p.accent,
            LinkTone::Form => p.form_accent,
        }
    }
}

impl super::PushButton {
    pub(crate) fn card_row(
        id: impl Into<gpui::ElementId>,
        label: impl Into<SharedString>,
        selected: bool,
        p: &Palette,
    ) -> Stateful<Div> {
        Self::card(id, label, selected, p).px(px(space::L))
    }

    pub(crate) fn card_row_face<E: Styled>(face: E, selected: bool, p: &Palette) -> E {
        Self::card_face(face, selected, p).px(px(space::L))
    }

    pub(crate) fn card_tile(
        id: impl Into<gpui::ElementId>,
        label: impl Into<SharedString>,
        selected: bool,
        p: &Palette,
    ) -> Stateful<Div> {
        Self::card(id, label, selected, p).p(px(space::ML))
    }

    pub(crate) fn picture_frame(
        id: impl Into<gpui::ElementId>,
        group: SharedString,
        selected: bool,
        p: &Palette,
    ) -> Stateful<Div> {
        let hover = p.row_hover;
        Self::choice_ring(div().id(id), selected, p)
            .rounded(px(radius::card()))
            .overflow_hidden()
            .when(!selected, |this| {
                this.group_hover(group.clone(), move |style| style.bg(hover))
            })
            .when(!crate::sidebar::motion_clock::still(), |this| {
                this.group_active(group, |style| {
                    style.scale(crate::primitives::tokens::press_scale::CONTROL)
                })
            })
    }

    pub(crate) fn solid_swatch(
        id: SharedString,
        label: impl Into<SharedString>,
        fill: gpui::Hsla,
        selected: bool,
        size: f32,
    ) -> Stateful<Div> {
        Self::swatch(id, label, fill, selected, size)
            .active(|style| style.opacity(SWATCH_PRESS_OPACITY))
            .when(selected, |this| {
                this.child(
                    div()
                        .size(px(size - 2.0 * (swatch::RING + swatch::INSET)))
                        .rounded_full()
                        .bg(fill),
                )
            })
            .when(!selected, |this| this.bg(fill))
    }

    pub(crate) fn sized_link(
        id: impl Into<gpui::ElementId>,
        label: impl Into<SharedString>,
        size: TypeSize,
        tone: LinkTone,
        p: &Palette,
        press: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        Self::link(id, label, press)
            .text_size(px(size.points()))
            .text_color(tone.ink(p))
    }
}

impl super::Checkbox {
    pub(crate) fn list_row(
        id: impl Into<gpui::ElementId>,
        label: impl Into<SharedString>,
        checked: bool,
    ) -> Stateful<Div> {
        let (min_height, pad_x, pad_y) = crate::primitives::list::row_padding(false);
        Self::row(id, label, checked)
            .min_h(px(min_height))
            .px(px(pad_x))
            .py(px(pad_y))
    }
}

impl super::Slider {
    pub(crate) fn inset_track(
        id: SharedString,
        label: &'static str,
        value: String,
        thumb: f32,
    ) -> Stateful<Div> {
        Self::custom_track(id, label, value).px(px(thumb / 2.))
    }
}

pub fn choice_fill<E: Styled + InteractiveElement + gpui::prelude::FluentBuilder>(
    el: E,
    rest: gpui::Hsla,
    lit: gpui::Hsla,
    selected: bool,
    interactive: bool,
) -> E {
    el.bg(if selected { lit } else { rest })
        .when(interactive, |el| el.hover(move |style| style.bg(lit)))
}

pub fn group_choice_fill<E: Styled + InteractiveElement + gpui::prelude::FluentBuilder>(
    el: E,
    group: SharedString,
    lit: gpui::Hsla,
    selected: bool,
    interactive: bool,
) -> E {
    el.when(selected, |el| el.bg(lit)).when(interactive, |el| {
        el.group_hover(group, move |style| style.bg(lit))
    })
}
