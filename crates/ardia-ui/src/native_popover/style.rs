use ardia_theme::layout::panel;
use serde::Serialize;

use crate::look::Palette;
use crate::popovers::downloads;
use crate::primitives::controls::{ActionTileState, action_tile_look};
use crate::site::parts;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PopoverStyle {
    width: f32,
    inset: f32,
    row_padding: f32,
    row_radius: f32,
    icon_gap: f32,
    glyph: f32,
    control_radius: f32,
    action_height: f32,
    compact_height: f32,
    tile_gap: f32,
    setting_height: f32,
    setting_badge: f32,
    download_height: f32,
    footer_height: f32,
    footer_radius: f32,
    file_icon: f32,
    button_side: f32,
    button_radius: f32,
    tile_fill: [f32; 4],
    tile_hover: [f32; 4],
    tile_pressed: [f32; 4],
    row_hover: [f32; 4],
    button_hover: [f32; 4],
    button_pressed: [f32; 4],
}

impl PopoverStyle {
    pub(super) fn new(p: &Palette, kind: &str) -> Self {
        let rgba = |ink: gpui::Hsla| {
            let rgb = ink.to_rgb();
            [rgb.r, rgb.g, rgb.b, rgb.a]
        };
        let tile = action_tile_look(p, ActionTileState::default(), None);
        Self {
            width: if kind == "site" {
                parts::SITE_PANEL_WIDTH
            } else {
                downloads::WIDTH
            },
            inset: panel::INSET,
            row_padding: panel::ROW_PADDING,
            row_radius: panel::row_radius(),
            icon_gap: panel::ICON_GAP,
            glyph: panel::ICON_SIZE,
            control_radius: ardia_theme::tokens::radius::control(),
            action_height: parts::ACTION_HEIGHT,
            compact_height: parts::EXTENSION_HEIGHT,
            tile_gap: parts::SITE_GAP,
            setting_height: parts::SETTING_HEIGHT,
            setting_badge: parts::SETTING_BADGE,
            download_height: downloads::ROW,
            footer_height: panel::ROW_HEIGHT,
            footer_radius: panel::footer_radius(),
            file_icon: downloads::FILE_ICON,
            button_side: downloads::ROW_BUTTON,
            button_radius: downloads::action_radius(),
            tile_fill: rgba(tile.rest),
            tile_hover: rgba(tile.hover),
            tile_pressed: rgba(tile.pressed),
            row_hover: rgba(p.row_hover),
            button_hover: rgba(p.toolbar_hover),
            button_pressed: rgba(p.toolbar_pressed),
        }
    }
}
