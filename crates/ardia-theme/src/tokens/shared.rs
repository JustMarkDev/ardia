use crate::color::RgbaColor;

pub mod space {
    pub const NONE: f32 = 0.0;
    pub const XXS: f32 = 2.0;
    pub const XS: f32 = 4.0;
    pub const M: f32 = 8.0;
    pub const L: f32 = 12.0;
    pub const XL: f32 = 16.0;
    pub const XXL: f32 = 20.0;
    pub const XXXL: f32 = 24.0;
    pub const HUGE: f32 = 32.0;
}

pub const FORM_ACCENT_LIGHT: RgbaColor = RgbaColor::hex(0x007AFF);
pub const FORM_ACCENT_DARK: RgbaColor = RgbaColor::hex(0x0A84FF);
pub const DESTRUCTIVE_LIGHT: RgbaColor = RgbaColor::hex(0xFF3B30);
pub const DESTRUCTIVE_DARK: RgbaColor = RgbaColor::hex(0xFF453A);
