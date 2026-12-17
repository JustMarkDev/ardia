use std::rc::Rc;

use crate::scale::px;
use gpui::{
    AnyElement, App, ClickEvent, ElementId, FocusHandle, FontWeight, IntoElement, KeyDownEvent,
    ParentElement, SharedString, Styled, Window, div, prelude::*,
};

use crate::content::web_slot::{PageHoleShell, page_hole_shell};
use crate::look::Palette;
use crate::primitives::controls::{ClickHandler, theme_backdrop_layer};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::tokens::{
    HAIRLINE, capsule, line_height, radius, shadow, shadows, space, spacing, toast_layout,
    type_size,
};

pub const TOAST_ICON: f32 = 15.;
pub const TOAST_ICON_BOX: f32 = 20.;
pub const TOAST_CHIP_HEIGHT: f32 = 24.;

pub fn toast_width(room: Option<f32>, two_actions: bool) -> f32 {
    let cap = if two_actions {
        toast_layout::TWO_ACTION_MAX_WIDTH
    } else {
        toast_layout::MAX_WIDTH
    };
    match room {
        None => cap,
        Some(room) => cap.min(room - 2.0 * toast_layout::EDGE).max(0.0),
    }
}

pub fn toast_tint(p: &Palette, corner: f32) -> gpui::Div {
    div()
        .debug_selector(|| "toast-tint".into())
        .absolute()
        .top(px(-HAIRLINE))
        .left(px(-HAIRLINE))
        .right(px(-HAIRLINE))
        .bottom(px(-HAIRLINE))
        .rounded(px(corner))
        .border(px(HAIRLINE))
        .border_color(p.popover_border)
}

impl Palette {
    pub fn toast_panel(&self, corner: f32) -> PageHoleShell<gpui::Div> {
        page_hole_shell(
            if self.glass {
                crate::primitives::glass::liquid_glass_shell(corner, self.glass_panel_tint)
            } else {
                div()
                    .rounded(px(corner))
                    .bg(self.theme_panel)
                    .border(px(HAIRLINE))
                    .border_color(gpui::transparent_black())
                    .shadow(shadows(&shadow::POPOVER, self.dark))
                    .relative()
                    .child(theme_backdrop_layer(corner, HAIRLINE, self))
                    .child(toast_tint(self, corner))
            },
            corner,
        )
    }
}

pub fn toast_glyph(glyph: impl IntoElement) -> gpui::Div {
    div()
        .flex_none()
        .size(px(TOAST_ICON_BOX))
        .flex()
        .items_center()
        .justify_center()
        .child(glyph)
}

pub fn toast_card(
    p: &Palette,
    title: impl Into<SharedString>,
    message: Option<SharedString>,
    glyph: Option<Icon>,
    room: Option<f32>,
    actions: Vec<AnyElement>,
) -> PageHoleShell<gpui::Div> {
    toast_card_lines(
        p,
        title.into(),
        message,
        glyph.map(|glyph| toast_glyph(icon(glyph, TOAST_ICON, p.icon)).into_any_element()),
        room,
        actions,
        None,
    )
}

pub const TOAST_PRESS_GROUP: &str = "toast-press";

pub fn toast_capsule(
    p: &Palette,
    title: impl Into<SharedString>,
    glyph: Option<AnyElement>,
    room: Option<f32>,
    pressed_hover: Option<gpui::Hsla>,
) -> PageHoleShell<gpui::Div> {
    let corner = capsule(toast_layout::CAPSULE_HEIGHT);
    p.toast_panel(corner)
        .when_some(pressed_hover, |this, fill| {
            this.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(corner))
                    .group_hover(TOAST_PRESS_GROUP, move |style| style.bg(fill)),
            )
        })
        .max_w(px(toast_width(room, false)))
        .h(px(toast_layout::CAPSULE_HEIGHT))
        .pl(px(if glyph.is_some() {
            toast_layout::CAPSULE_ICON_INSET
        } else {
            toast_layout::CAPSULE_PAD
        }))
        .pr(px(toast_layout::CAPSULE_PAD))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(toast_layout::CAPSULE_GAP))
        .text_size(px(type_size::body()))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.text)
        .children(glyph)
        .child(
            div()
                .min_w_0()
                .whitespace_nowrap()
                .text_ellipsis()
                .overflow_hidden()
                .line_height(px(line_height::body()))
                .child(title.into()),
        )
}

pub fn toast_card_lines(
    p: &Palette,
    title: impl IntoElement,
    message: Option<SharedString>,
    glyph: Option<AnyElement>,
    room: Option<f32>,
    actions: Vec<AnyElement>,
    title_lines: Option<usize>,
) -> PageHoleShell<gpui::Div> {
    let two_actions = actions.len() > 1;
    p.toast_panel(radius::card())
        .max_w(px(toast_width(room, two_actions)))
        .px(px(spacing(space::XL)))
        .py(px(spacing(space::ML)))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(spacing(space::ML)))
        .text_size(px(type_size::body()))
        .text_color(p.text)
        .children(glyph)
        .child(
            div()
                .flex_shrink(1.)
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_height(px(line_height::body()))
                        .when_some(title_lines, |this, lines| {
                            this.overflow_hidden().line_clamp(lines).text_ellipsis()
                        })
                        .child(title),
                )
                .when_some(message, |this, message| {
                    this.child(
                        div()
                            .text_size(px(type_size::small()))
                            .line_height(px(line_height::small()))
                            .text_color(p.text_secondary)
                            .child(message),
                    )
                }),
        )
        .when(!actions.is_empty(), |this| {
            this.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .gap(px(spacing(space::ML)))
                    .children(actions),
            )
        })
}

fn chip_base(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    p: &Palette,
) -> gpui::Stateful<gpui::Div> {
    let (hover, pressed) = (p.toolbar_hover, p.toolbar_pressed);
    div()
        .id(id.into())
        .flex_none()
        .h(px(TOAST_CHIP_HEIGHT))
        .px(px(spacing(space::M)))
        .rounded(px(capsule(TOAST_CHIP_HEIGHT)))
        .bg(p.url_pill)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(spacing(space::XS)))
        .text_size(px(type_size::small()))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.text)
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .child(title.into())
}

pub fn chip_button(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    p: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let handler: ClickHandler = Rc::new(on_click);
    chip_base(id, title, p).on_click(move |event, window, cx| handler(event, window, cx))
}

type PressHandler = Rc<dyn Fn(&mut Window, &mut App)>;

pub fn chip_button_focusable(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    p: &Palette,
    focus: &FocusHandle,
    tab_index: isize,
    on_press: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let handler: PressHandler = Rc::new(on_press);
    let keyed = handler.clone();
    let ring = p.accent;
    chip_base(id, title, p)
        .track_focus(focus)
        .tab_index(tab_index)
        .focus_visible(move |style| style.border(px(2.)).border_color(ring))
        .on_click(move |_, window, cx| handler(window, cx))
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if is_press_key(&event.keystroke.key) {
                cx.stop_propagation();
                keyed(window, cx);
            }
        })
}

pub fn is_press_key(key: &str) -> bool {
    matches!(key, "enter" | "space")
}
