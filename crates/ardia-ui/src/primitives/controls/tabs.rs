use crate::look::Palette;
use crate::primitives::a11y::Accessible;
use crate::scale::px;
use gpui::{Div, ElementId, SharedString, Stateful, div, prelude::*};

pub(crate) struct TabControl;

impl TabControl {
    pub(crate) fn frame(id: impl Into<ElementId>, height: f32, corner: f32) -> Stateful<Div> {
        div()
            .id(id)
            .flex()
            .items_center()
            .h(px(height))
            .rounded(px(corner))
    }

    pub(crate) fn action(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        height: f32,
        corner: f32,
    ) -> Stateful<Div> {
        Self::frame(id, height, corner).a11y_button(label)
    }

    pub(crate) fn press_fill(corner: f32, p: &Palette) -> Stateful<Div> {
        let (hover, pressed) = (p.toolbar_hover, p.toolbar_pressed);
        div()
            .id("fill")
            .absolute()
            .inset_0()
            .rounded(px(corner))
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(pressed))
    }

    pub(crate) fn icon(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        size: f32,
    ) -> Stateful<Div> {
        Self::action(id, label, size, 0.)
            .relative()
            .flex_none()
            .w(px(size))
            .justify_center()
    }

    pub(crate) fn new_tab(
        id: &'static str,
        height: f32,
        corner: f32,
        p: &Palette,
        quiet: bool,
    ) -> Stateful<Div> {
        Self::frame(id, height, corner).when(!quiet, |button| {
            button.bg(p
                .pinned_resting
                .opacity(ardia_theme::profile_theme::NEW_TAB_FILL_OPACITY))
        })
    }

    pub(crate) fn interactive(row: Stateful<Div>, p: &Palette) -> Stateful<Div> {
        let hover = p.tab_hover;
        let pressed = p.tab_pressed;
        row.hover(move |s| s.bg(hover))
            .active(move |s| s.bg(pressed))
    }
}
