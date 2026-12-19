pub const SLEEPING_TITLE_OPACITY: f32 = 0.6;
pub const CONTAINER_GLOSS_ALPHA: f32 = 0.26;
pub const CONTAINER_TINT_ALPHA: f32 = 0.14;
pub const WASH: f32 = 0.08;
pub const TINT_WASH: f32 = 0.16;
pub const TINT_BLEND: f32 = 0.22;
pub const MARKER: f32 = 0.25;
pub const TINT_HOVER: f32 = 0.3;
pub const DIMMED: f32 = 0.4;
pub const RING: f32 = 0.45;
pub const HALF: f32 = 0.5;
pub const MUTED: f32 = 0.55;
pub const STRONG: f32 = 0.75;
pub const NEAR_OPAQUE: f32 = 0.9;

pub const CAPTION_GLYPH: f32 = 0.65;
pub const STATUS_EDGE: f32 = 0.12;

pub const fn status_fill(dark: bool) -> f32 {
    if dark { 0.96 } else { 0.97 }
}

pub const fn status_text(dark: bool) -> f32 {
    (if dark { 217.0 } else { 199.0 }) / 255.0
}

pub const fn shadow(dark: bool) -> f32 {
    if dark { 0.35 } else { 0.12 }
}

pub const SCALE: [f32; 11] = [
    WASH,
    TINT_WASH,
    TINT_BLEND,
    MARKER,
    TINT_HOVER,
    DIMMED,
    RING,
    HALF,
    MUTED,
    STRONG,
    NEAR_OPAQUE,
];
