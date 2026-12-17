pub const NONE: f32 = 0.;
pub const BADGE: f32 = 4.;
pub const CONTROL: f32 = 8.;
pub const FIELD: f32 = CONTROL;
pub const ROW: f32 = crate::layout::sidebar::ROW_RADIUS;
pub const CARD: f32 = 12.;
pub const PANEL: f32 = 16.;
pub const SHEET: f32 = PANEL;

pub const fn capsule(height: f32) -> f32 {
    height / 2.
}

pub const TOOLBAR: f32 = CONTROL;
pub const PINNED: f32 = crate::layout::sidebar::PINNED_TILE_RADIUS;

use crate::dev_tokens::{self, TokenSlot};

fn themed(slot: TokenSlot, name: &str, base: f32) -> f32 {
    dev_tokens::value(slot)
        .or_else(|| crate::theme_look::themed_radius(name))
        .unwrap_or(base)
}

pub fn badge() -> f32 {
    themed(TokenSlot::RadiusBadge, "control", BADGE)
}

pub fn control() -> f32 {
    themed(TokenSlot::RadiusControl, "tile", CONTROL)
}

pub fn field() -> f32 {
    control()
}

pub fn card() -> f32 {
    themed(TokenSlot::RadiusCard, "panel", CARD)
}

pub fn panel() -> f32 {
    dev_tokens::f32_or(TokenSlot::RadiusPanel, PANEL)
}

pub fn sheet() -> f32 {
    themed(TokenSlot::RadiusSheet, "sheet", SHEET)
}

pub fn toolbar() -> f32 {
    themed(TokenSlot::RadiusToolbar, "toolbar", TOOLBAR)
}

pub fn chrome() -> f32 {
    themed(TokenSlot::RadiusChrome, "row", ROW)
}

pub fn pinned() -> f32 {
    themed(TokenSlot::RadiusPinned, "pinned", PINNED)
}
