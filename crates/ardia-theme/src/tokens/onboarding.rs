use super::ShadowLevel;

pub const TILE_SHADOW: ShadowLevel = ShadowLevel {
    opacity_dark: 0.3,
    opacity_light: 0.06,
    radius: 10.0,
    offset: [0.0, 3.0],
};
pub const TILE_RAISED_SHADOW: ShadowLevel = ShadowLevel {
    opacity_dark: 0.4,
    opacity_light: 0.1,
    radius: 14.0,
    offset: [0.0, 5.0],
};
pub const PREVIEW_PANE_SHADOW: ShadowLevel = ShadowLevel {
    opacity_dark: 0.35,
    opacity_light: 0.08,
    radius: 24.0,
    offset: [0.0, 10.0],
};
