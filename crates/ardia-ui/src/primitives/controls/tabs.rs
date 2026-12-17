use crate::look::Palette;
use crate::primitives::a11y::Accessible;
use crate::scale::px;
use gpui::{Div, ElementId, Hsla, SharedString, Stateful, div, prelude::*};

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
        Self::interactive_with(row, p.tab_hover, p)
    }

    pub(crate) fn interactive_with(row: Stateful<Div>, hover: Hsla, p: &Palette) -> Stateful<Div> {
        Self::press_wash(Self::hover_wash(row, hover), p.tab_pressed)
    }

    pub(crate) fn hover_wash<E: InteractiveElement>(element: E, hover: Hsla) -> E {
        element.hover(move |s| s.bg(hover))
    }

    pub(crate) fn press_wash<E: StatefulInteractiveElement>(element: E, pressed: Hsla) -> E {
        element.active(move |s| s.bg(pressed))
    }

    pub(crate) fn group_hover_wash<E: InteractiveElement>(
        element: E,
        group: impl Into<SharedString>,
        hover: Hsla,
    ) -> E {
        element.group_hover(group, move |s| s.bg(hover))
    }

    pub(crate) fn content_inset<E: Styled>(element: E, left: f32, right: f32) -> E {
        element.pl(px(left)).pr(px(right))
    }

    pub(crate) fn outline<E: Styled>(element: E, width: f32, stroke: Hsla) -> E {
        element.border(px(width)).border_color(stroke)
    }

    pub(crate) fn backing<E: Styled>(element: E, fill: impl Into<Option<Hsla>>) -> E {
        match fill.into() {
            Some(fill) => element.bg(fill),
            None => element,
        }
    }

    pub(crate) fn selected_fill<E: Styled>(element: E, selected: bool, p: &Palette) -> E {
        Self::backing(element, selected.then_some(p.pinned_selected_fill))
    }

    pub(crate) fn chip(
        group: impl Into<SharedString>,
        height: f32,
        corner: f32,
        p: &Palette,
    ) -> Div {
        let lit = p.text;
        crate::primitives::tokens::typography::TextRole::SupportingStrong
            .apply(div())
            .min_w(px(height))
            .h(px(height))
            .px(px(chip::PAD))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(corner))
            .bg(p.tab_hover)
            .text_color(p.text_secondary)
            .group_hover(group, move |s| s.text_color(lit))
    }
}

pub(crate) mod chip {
    pub const PAD: f32 = ardia_theme::tokens::space::XS;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palette() -> Palette {
        let state = crate::mock::fresh_state();
        crate::look::Look::new(&state, "missing", gpui::WindowAppearance::Dark).p
    }

    #[test]
    fn insets_backings_outlines_and_selected_fills_paint_only_what_they_name() {
        let p = palette();
        let mut inset = TabControl::content_inset(div(), 12.0, 8.0);
        let style = inset.style();
        assert_eq!(style.padding.left, Some(px(12.0).into()));
        assert_eq!(style.padding.right, Some(px(8.0).into()));
        assert_eq!(style.padding.top, None);
        let mut backed = TabControl::backing(div(), p.tab_hover);
        assert_eq!(backed.style().background, Some(p.tab_hover.into()));
        let mut bare = TabControl::backing(div(), None);
        assert_eq!(bare.style().background, None);
        let mut selected = TabControl::selected_fill(div(), true, &p);
        assert_eq!(
            selected.style().background,
            Some(p.pinned_selected_fill.into())
        );
        let mut resting = TabControl::selected_fill(div(), false, &p);
        assert_eq!(resting.style().background, None);
        let mut outlined = TabControl::outline(div(), 0.5, p.pinned_resting_stroke);
        let style = outlined.style();
        assert_eq!(style.border_widths.left, Some(px(0.5).into()));
        assert_eq!(style.border_widths.bottom, Some(px(0.5).into()));
        assert_eq!(style.border_color, Some(p.pinned_resting_stroke));
        assert_eq!(style.background, None);
    }

    #[test]
    fn chips_take_the_tab_hover_fill_and_strong_supporting_text() {
        let p = palette();
        let mut chip = TabControl::chip("count", 22.0, 6.0, &p);
        let style = chip.style();
        assert_eq!(style.background, Some(p.tab_hover.into()));
        assert_eq!(style.size.height, Some(px(22.0).into()));
        assert_eq!(style.min_size.width, Some(px(22.0).into()));
        assert_eq!(style.padding.left, Some(px(chip::PAD).into()));
        assert_eq!(style.corner_radii.top_left, Some(px(6.0).into()));
        let (size, _, weight) =
            crate::primitives::tokens::typography::TextRole::SupportingStrong.metrics();
        assert_eq!(size, crate::primitives::tokens::type_size::small());
        assert_eq!(weight, gpui::FontWeight::SEMIBOLD);
    }
}
