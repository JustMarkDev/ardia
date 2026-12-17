use ardia_theme::tokens::{radius, space};
use gpui::{
    AnyElement, App, ElementId, Hsla, IntoElement, ParentElement, RenderOnce, SharedString, Styled,
    Window, div, prelude::*,
};

use crate::look::Palette;
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::tokens::{line_height, type_size};
use crate::scale::px;

pub const NOTICE_GLYPH: f32 = 12.0;
pub const NOTICE_GLYPH_BOX: f32 = 16.0;
pub const NOTICE_TINT_DARK: f32 = 0.12;
pub const NOTICE_TINT_LIGHT: f32 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeTone {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoticeLook {
    pub fill: Hsla,
    pub glyph: Icon,
    pub ink: Hsla,
    pub text: Hsla,
    pub role: Role,
}

pub fn notice_look(p: &Palette, tone: NoticeTone) -> NoticeLook {
    let tint = |color: Hsla| {
        color.opacity(if p.dark {
            NOTICE_TINT_DARK
        } else {
            NOTICE_TINT_LIGHT
        })
    };
    match tone {
        NoticeTone::Info => NoticeLook {
            fill: p.group_fill,
            glyph: Icon::Info,
            ink: p.text_secondary,
            text: p.text_secondary,
            role: Role::Status,
        },
        NoticeTone::Warning => NoticeLook {
            fill: tint(p.warning),
            glyph: Icon::WarningFill,
            ink: p.panel_text.warning_glyph,
            text: p.text,
            role: Role::Status,
        },
        NoticeTone::Error => NoticeLook {
            fill: tint(p.destructive),
            glyph: Icon::ExclamationCircleFill,
            ink: p.destructive,
            text: p.text,
            role: Role::Alert,
        },
    }
}

#[derive(IntoElement)]
pub struct Notice {
    id: SharedString,
    tone: NoticeTone,
    message: SharedString,
    body: Option<AnyElement>,
    p: Palette,
}

impl Notice {
    pub fn new(
        id: impl Into<SharedString>,
        tone: NoticeTone,
        message: impl Into<SharedString>,
        p: &Palette,
    ) -> Self {
        Notice {
            id: id.into(),
            tone,
            message: crate::i18n::shared(message.into()),
            body: None,
            p: *p,
        }
    }

    pub fn body(mut self, body: impl IntoElement) -> Self {
        self.body = Some(body.into_any_element());
        self
    }
}

impl RenderOnce for Notice {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let look = notice_look(&self.p, self.tone);
        let selector = self.id.to_string();
        let body = self
            .body
            .unwrap_or_else(|| self.message.clone().into_any_element());
        div()
            .id(ElementId::Name(self.id))
            .debug_selector(move || selector)
            .a11y_raw(look.role, self.message)
            .flex()
            .items_start()
            .gap(px(space::M))
            .p(px(space::ML))
            .rounded(px(radius::card()))
            .bg(look.fill)
            .child(
                div()
                    .flex_none()
                    .w(px(NOTICE_GLYPH_BOX))
                    .h(px(line_height::body()))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(look.glyph, NOTICE_GLYPH, look.ink)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(type_size::small()))
                    .line_height(px(line_height::body()))
                    .text_color(look.text)
                    .child(body),
            )
    }
}
