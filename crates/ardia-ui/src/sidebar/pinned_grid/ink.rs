use ardia_theme::layout::sidebar;
use gpui::{Hsla, Styled, prelude::*};

use crate::primitives::controls::TabControl;
use crate::scale::px;
use crate::sidebar::row_look;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileInk {
    pub rest: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
    pub stroke: Option<Hsla>,
}

pub fn tile_ink_of(
    p: &crate::look::Palette,
    tokens: &row_look::SidebarTokens,
    quiet: bool,
) -> TileInk {
    if quiet {
        TileInk {
            rest: tokens.quiet_tile,
            hover: tokens.quiet_wash,
            pressed: tokens.quiet_pressed,
            stroke: None,
        }
    } else {
        TileInk {
            rest: p.pinned_resting,
            hover: p.tab_hover,
            pressed: p.tab_pressed,
            stroke: Some(p.pinned_resting_stroke),
        }
    }
}

pub(crate) fn tile_ink_fill(
    tile: gpui::Stateful<gpui::Div>,
    ink: TileInk,
    lit: bool,
    hoverable: bool,
) -> gpui::Stateful<gpui::Div> {
    tile.bg(if lit { ink.hover } else { ink.rest })
        .when_some(ink.stroke, |this, stroke| {
            this.border(px(sidebar::PINNED_RESTING_HAIRLINE))
                .border_color(stroke)
        })
        .map(|this| TabControl::press_wash(this, ink.pressed))
        .when(hoverable, |this| TabControl::hover_wash(this, ink.hover))
}
