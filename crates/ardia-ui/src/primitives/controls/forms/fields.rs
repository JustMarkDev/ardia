use super::*;
use crate::primitives::text_input::{InputStyle, TextInput, focus_input};
use crate::primitives::tokens::typography::TextRole;
use gpui::Entity;

pub mod field_metrics {
    pub const TEXT_HEIGHT: f32 = super::PUSH_HEIGHT;
    pub const MULTILINE_HEIGHT: f32 = 96.;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldInk {
    pub text: Hsla,
    pub placeholder: Hsla,
}

pub fn field_inks(p: &Palette) -> FieldInk {
    FieldInk {
        text: p.text,
        placeholder: p.placeholder,
    }
}

pub fn field_box(p: &Palette) -> gpui::Div {
    field_frame(p, radius::field())
}

fn field_frame(p: &Palette, corner: f32) -> gpui::Div {
    field_face(div(), p, corner)
}

fn field_face<E: Styled>(element: E, p: &Palette, corner: f32) -> E {
    element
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
    ring: Hsla,
    ink: FieldInk,
    corner: f32,
}

impl RenderOnce for FieldFocus {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let FieldInk { text, placeholder } = self.ink;
        self.input.update(cx, |input, cx| {
            let style = InputStyle {
                text,
                placeholder,
                ..*input.style()
            };
            input.set_style(style, cx);
        });
        div()
            .absolute()
            .inset_0()
            .when(self.input.read(cx).is_focused(window), |this| {
                this.child(focus_ring(self.ring, self.corner, false))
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
            ink: field_inks(p),
            ring: if invalid {
                p.destructive
            } else {
                p.form_accent
            },
        })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ReadOnlyFace {
    Boxed,
    Bare { ink: Hsla },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadOnlyText {
    Body,
    Mono,
}

impl ReadOnlyText {
    pub const fn role(self) -> TextRole {
        match self {
            ReadOnlyText::Body => TextRole::Body,
            ReadOnlyText::Mono => TextRole::Caption,
        }
    }
}

pub fn read_only_field(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    value: impl Into<SharedString>,
    face: ReadOnlyFace,
    text: ReadOnlyText,
    p: &Palette,
) -> gpui::Stateful<gpui::Div> {
    let target = PushButton::target(id, label);
    let target = match face {
        ReadOnlyFace::Boxed => field_face(target, p, radius::field()).text_color(p.text),
        ReadOnlyFace::Bare { ink } => target
            .px(px(space::S))
            .flex()
            .items_center()
            .text_color(ink),
    };
    text.role()
        .apply(target)
        .overflow_hidden()
        .whitespace_nowrap()
        .when(text == ReadOnlyText::Mono, |field| {
            field.font_family(crate::look::mono_font())
        })
        .child(div().truncate().child(value.into()))
}

pub fn multiline_field_box(input: &Entity<TextInput>, p: &Palette, invalid: bool) -> gpui::Div {
    text_field_box(input, p, invalid)
        .h(px(field_metrics::MULTILINE_HEIGHT))
        .py(px(space::M))
        .items_start()
        .line_height(px(line_height::PROSE_BODY))
}

#[cfg(test)]
mod read_only_tests {
    use super::*;

    #[test]
    fn read_only_fields_take_the_field_face_or_sit_bare_on_their_bar() {
        let state = crate::mock::fresh_state();
        for appearance in [gpui::WindowAppearance::Dark, gpui::WindowAppearance::Light] {
            let p = crate::look::Look::new(&state, "missing", appearance).p;
            let mut boxed = read_only_field(
                "address",
                "Edit Address",
                "ardia.dev",
                ReadOnlyFace::Boxed,
                ReadOnlyText::Body,
                &p,
            );
            let style = boxed.style();
            assert_eq!(style.background, Some(p.field.into()));
            assert_eq!(style.border_color, Some(p.field_border));
            assert_eq!(
                style.size.height,
                Some(px(field_metrics::TEXT_HEIGHT).into())
            );
            assert_eq!(style.text.color, Some(p.text));
            assert_eq!(style.text.font_size, Some(px(type_size::body()).into()));
            let ink = p.accent;
            let mut bare = read_only_field(
                "address",
                "Edit Address",
                "ardia.dev",
                ReadOnlyFace::Bare { ink },
                ReadOnlyText::Mono,
                &p,
            );
            let style = bare.style();
            assert_eq!(style.background, None);
            assert_eq!(style.border_color, None);
            assert_eq!(style.padding.left, Some(px(space::S).into()));
            assert_eq!(style.text.color, Some(ink));
            assert_eq!(style.text.font_size, Some(px(type_size::caption()).into()));
            assert_eq!(style.text.font_family, Some(crate::look::mono_font()));
        }
        assert_eq!(ReadOnlyText::Mono.role(), TextRole::Caption);
        assert_eq!(ReadOnlyText::Body.role(), TextRole::Body);
    }
}
