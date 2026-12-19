use crate::primitives::tokens::typography::TextRole;
use crate::scale::px;
use gpui::{
    AnyElement, App, ElementId, Entity, IntoElement, ParentElement, SharedString, Styled, Window,
    div, prelude::*,
};

use crate::look::Palette;
use crate::primitives::controls::{ButtonKind, PushButton};
use crate::primitives::text_input::{InputStyle, TextInput};
use crate::primitives::tokens::space;

pub const SEARCH_MAX_WIDTH: f32 = 480.0;
pub const SEARCH_MIN_WIDTH: f32 = 160.0;

pub fn search_field(
    key: impl Into<SharedString>,
    placeholder: &'static str,
    initial: &str,
    p: &Palette,
    window: &mut Window,
    cx: &mut App,
) -> Entity<TextInput> {
    let style = InputStyle::palette(p);
    let initial = initial.to_owned();
    window.use_keyed_state(ElementId::Name(key.into()), cx, move |_, cx| {
        let mut input = TextInput::new(placeholder, cx);
        input.set_style(style, cx);
        if !initial.is_empty() {
            input.set_text(initial, false, cx);
        }
        input
    })
}

pub const PAGE_WIDTH: f32 = 880.0;
pub const PAGE_TOOLBAR_HEIGHT: f32 = 64.0;
pub const PAGE_TOOLBAR_PAD_X: f32 = ardia_theme::tokens::space::XXXL;
pub const PAGE_TOOLBAR_GAP: f32 = ardia_theme::tokens::space::XL;
pub const PAGE_SIDE_WIDTH: f32 = 200.0;
pub const PAGE_TITLE_NUDGE: f32 = -2.0;

pub(super) fn selection_actions(
    count: usize,
    cancel_id: &'static str,
    delete_id: &'static str,
    p: &Palette,
    cancel: impl Fn(&mut App) + 'static,
    delete: impl Fn(&mut App) + 'static,
) -> AnyElement {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(space::M))
        .child(
            div()
                .whitespace_nowrap()
                .text_size(px(crate::primitives::tokens::type_size::small()))
                .text_color(p.text_secondary)
                .child(format!("{count} selected")),
        )
        .child(
            PushButton::new(cancel_id, "Cancel", p)
                .selector(cancel_id)
                .on_click(move |_, _, cx| cancel(cx)),
        )
        .child(
            PushButton::new(delete_id, "Delete", p)
                .selector(delete_id)
                .kind(ButtonKind::Destructive)
                .on_click(move |_, _, cx| delete(cx)),
        )
        .into_any_element()
}

pub fn page_header(
    title: &'static str,
    search: Option<gpui::Div>,
    actions: Option<AnyElement>,
    p: &Palette,
) -> AnyElement {
    div()
        .flex_none()
        .min_h(px(PAGE_TOOLBAR_HEIGHT))
        .py(px(space::M))
        .flex_wrap()
        .content_center()
        .px(px(PAGE_TOOLBAR_PAD_X))
        .flex()
        .items_center()
        .gap(px(PAGE_TOOLBAR_GAP))
        .child(
            TextRole::Display
                .apply(div())
                .flex_auto()
                .max_w(px(PAGE_SIDE_WIDTH))
                .whitespace_nowrap()
                .relative()
                .top(px(PAGE_TITLE_NUDGE))
                .text_color(p.text)
                .child(crate::i18n::t(title)),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(SEARCH_MIN_WIDTH))
                .flex()
                .justify_center()
                .when_some(search, |this, search| {
                    this.child(
                        search
                            .debug_selector(|| "page-search".into())
                            .w_full()
                            .max_w(px(SEARCH_MAX_WIDTH)),
                    )
                }),
        )
        .child(
            div()
                .ml_auto()
                .min_w(px(PAGE_SIDE_WIDTH))
                .flex_none()
                .flex()
                .justify_end()
                .items_center()
                .gap(px(space::M))
                .children(actions),
        )
        .into_any_element()
}

pub fn page_frame_with(
    id: &'static str,
    header: AnyElement,
    body: AnyElement,
    overlay: Option<AnyElement>,
) -> AnyElement {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .size_full()
        .relative()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(header)
        .child(div().flex_1().min_h_0().relative().child(body))
        .children(overlay)
        .into_any_element()
}
