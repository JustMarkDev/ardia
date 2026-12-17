use super::RgbaColor;

pub const RING_ALPHA: f32 = super::opacity::RING;
pub const CURSOR_FILL_ALPHA: f32 = super::opacity::MARKER;

pub const fn ring(accent: RgbaColor) -> RgbaColor {
    accent.with_alpha(accent.a * RING_ALPHA)
}

pub const fn cursor_fill(accent: RgbaColor) -> RgbaColor {
    accent.with_alpha(accent.a * CURSOR_FILL_ALPHA)
}
