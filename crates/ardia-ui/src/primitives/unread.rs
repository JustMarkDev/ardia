use crate::primitives::theme_bridge::hsla;
use ardia_state::unread::Unread;
use ardia_theme::tokens::system;
use gpui::{AnyElement, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Styled, div};

use crate::scale::px;

pub const UNREAD_DOT: f32 = 6.0;
pub const UNREAD_INLINE_GAP: f32 = ardia_theme::tokens::space::S;
pub const TILE_INSET: f32 = ardia_theme::tokens::space::XXS;
pub const TILE_DOT_INSET: f32 = 5.5;
pub const HIDDEN_SCALE: f32 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PillSize {
    pub height: f32,
    pub pad_x: f32,
    pub text: f32,
}

pub const ROW_PILL: PillSize = PillSize {
    height: 16.0,
    pad_x: 5.0,
    text: 11.0,
};

pub const TILE_PILL: PillSize = PillSize {
    height: 11.0,
    pad_x: 3.0,
    text: 9.0,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UnreadInk {
    pub row_fill: Hsla,
    pub row_ink: Hsla,
    pub row_dot: Hsla,
    pub tile_fill: Hsla,
}

pub fn unread_ink(dark: bool) -> UnreadInk {
    if dark {
        UnreadInk {
            row_fill: hsla(system::UNREAD_ROW_FILL_DARK),
            row_ink: hsla(system::UNREAD_ROW_INK_DARK),
            row_dot: hsla(system::UNREAD_ROW_DOT_DARK),
            tile_fill: hsla(system::UNREAD_TILE_FILL_DARK),
        }
    } else {
        UnreadInk {
            row_fill: hsla(system::UNREAD_ROW_FILL_LIGHT),
            row_ink: hsla(system::UNREAD_ROW_INK_LIGHT),
            row_dot: hsla(system::UNREAD_ROW_DOT_LIGHT),
            tile_fill: hsla(system::UNREAD_TILE_FILL_LIGHT),
        }
    }
}

pub fn ink_is_dark(ink: Option<Hsla>, dark: bool) -> bool {
    ink.map_or(dark, |ink| ink.l > 0.5)
}

pub fn row_unread_width(unread: &Unread) -> f32 {
    match unread {
        Unread::Dot => UNREAD_DOT,
        Unread::Count(label) => {
            let glyphs = label.chars().count().max(1) as f32;
            (glyphs * 7.2 + ROW_PILL.pad_x * 2.0).max(ROW_PILL.height)
        }
    }
}

fn pill(label: &str, size: PillSize, fill: Hsla, ink: Hsla) -> gpui::Div {
    div()
        .flex_none()
        .h(px(size.height))
        .min_w(px(size.height))
        .px(px(size.pad_x))
        .rounded(px(size.height / 2.0))
        .bg(fill)
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(size.text))
        .line_height(px(size.height))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(ink)
        .whitespace_nowrap()
        .child(SharedString::from(label.to_owned()))
}

pub fn unread_dot(row_ink: Option<Hsla>, dark: bool) -> gpui::Div {
    let ink = unread_ink(ink_is_dark(row_ink, dark));
    crate::primitives::shapes::dot(UNREAD_DOT, ink.row_dot)
}

pub fn unread_count(unread: &Unread, row_ink: Option<Hsla>, dark: bool) -> AnyElement {
    let badge = match unread {
        Unread::Dot => unread_dot(row_ink, dark),
        Unread::Count(label) => {
            let ink = unread_ink(ink_is_dark(row_ink, dark));
            pill(label, ROW_PILL, ink.row_fill, ink.row_ink)
        }
    };
    div().flex_none().child(badge).into_any_element()
}

pub fn tile_unread(unread: &Unread, dark: bool) -> gpui::Div {
    let (inset, badge) = match unread {
        Unread::Dot => (TILE_DOT_INSET, unread_dot(None, dark)),
        Unread::Count(label) => {
            let ink = unread_ink(dark);
            (
                TILE_INSET,
                pill(label, TILE_PILL, ink.tile_fill, ink.row_ink),
            )
        }
    };
    div()
        .absolute()
        .top(px(inset))
        .right(px(inset))
        .child(badge)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_ink_follows_the_ink_it_sits_on() {
        assert!(ink_is_dark(Some(gpui::white()), false));
        assert!(!ink_is_dark(Some(gpui::black()), true));
        assert!(ink_is_dark(None, true));
        let dark = unread_ink(true);
        assert!((dark.row_fill.a - 0.16).abs() < 0.01);
        let light = unread_ink(false);
        assert!((light.row_fill.a - 0.11).abs() < 0.01);
    }
}
