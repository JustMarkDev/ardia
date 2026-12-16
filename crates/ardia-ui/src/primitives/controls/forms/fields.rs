use super::*;
use crate::primitives::text_input::{TextInput, focus_input};
use gpui::Entity;

pub mod field_metrics {
    pub const TEXT_HEIGHT: f32 = super::PUSH_HEIGHT;
    pub const MULTILINE_HEIGHT: f32 = 96.;
}

pub fn field_box(p: &Palette) -> gpui::Div {
    field_frame(p, radius::field())
}

fn field_frame(p: &Palette, corner: f32) -> gpui::Div {
    div()
        .relative()
        .h(px(field_metrics::TEXT_HEIGHT))
        .px(px(space::ML))
        .rounded(px(corner))
        .bg(p.field)
        .border(px(crate::primitives::tokens::border::FIELD))
        .border_color(p.field_border)
        .flex()
        .items_center()
}

#[derive(IntoElement)]
struct FieldFocus {
    input: Entity<TextInput>,
    ink: Hsla,
    corner: f32,
}

impl RenderOnce for FieldFocus {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .absolute()
            .inset_0()
            .when(self.input.read(cx).is_focused(window), |this| {
                this.child(focus_ring(self.ink, self.corner, false))
            })
    }
}

pub fn text_field_box(input: &Entity<TextInput>, p: &Palette, invalid: bool) -> gpui::Div {
    input_box(input, p, invalid, radius::field())
}

pub fn text_field<'a>(
    input: impl Into<Option<&'a Entity<TextInput>>>,
    p: &Palette,
    invalid: bool,
) -> gpui::Div {
    match input.into() {
        Some(input) => {
            text_field_box(input, p, invalid).child(div().flex_1().min_w_0().child(input.clone()))
        }
        None => field_box(p).when(invalid, |field| field.border_color(p.destructive)),
    }
}

pub fn search_field_box(input: &Entity<TextInput>, p: &Palette) -> gpui::Div {
    search_box(p, Some(input), input.clone())
}

pub(crate) fn search_box(
    p: &Palette,
    input: Option<&Entity<TextInput>>,
    content: impl IntoElement,
) -> gpui::Div {
    let corner = capsule(field_metrics::TEXT_HEIGHT);
    match input {
        Some(field) => input_box(field, p, false, corner),
        None => field_frame(p, corner),
    }
    .gap(px(space::S))
    .child(icon(Icon::Search, space::L, p.text_secondary))
    .child(div().flex_1().min_w_0().child(content))
}

fn input_box(input: &Entity<TextInput>, p: &Palette, invalid: bool, corner: f32) -> gpui::Div {
    let field = input.clone();
    field_frame(p, corner)
        .when(invalid, |this| this.border_color(p.destructive))
        .text_size(px(type_size::body()))
        .text_color(p.text)
        .cursor_text()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            if !field.read(cx).is_focused(window) {
                focus_input(&field, window, cx);
            }
        })
        .child(FieldFocus {
            input: input.clone(),
            corner,
            ink: if invalid {
                p.destructive
            } else {
                p.form_accent
            },
        })
}

pub fn multiline_field_box(input: &Entity<TextInput>, p: &Palette, invalid: bool) -> gpui::Div {
    text_field_box(input, p, invalid)
        .h(px(field_metrics::MULTILINE_HEIGHT))
        .py(px(space::M))
        .items_start()
        .line_height(px(line_height::PROSE_BODY))
}
