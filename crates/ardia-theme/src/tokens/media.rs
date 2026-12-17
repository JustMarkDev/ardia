use super::RgbaColor;

pub const BACKDROP: RgbaColor = RgbaColor::BLACK;
pub const FOREGROUND: RgbaColor = RgbaColor::WHITE;
pub const HUD: RgbaColor = BACKDROP.with_alpha(0.82);
pub const HUD_BORDER: RgbaColor = FOREGROUND.with_alpha(0.12);
pub const HUD_SECONDARY: RgbaColor = FOREGROUND.with_alpha(0.7);
pub const HUD_CONTROL: RgbaColor = FOREGROUND.with_alpha(0.16);
pub const CAPTURE_DOT_RIM: RgbaColor = FOREGROUND.with_alpha(0.9);
pub const RECORDING: RgbaColor = RgbaColor::rgba8(255, 66, 56, 1.);
