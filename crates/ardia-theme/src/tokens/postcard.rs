use super::{IconButtonSize, RgbaColor};

pub const PAPER: RgbaColor = RgbaColor::hex(0xFCFCFA);
pub const EDGE: RgbaColor = RgbaColor::black(0x14 as f32 / 255.);
pub const INK: RgbaColor = RgbaColor::hex(0x1D1B1A);
pub const RULE: RgbaColor = INK.with_alpha(0x14 as f32 / 255.);
pub const STAMP_FRAME: RgbaColor = INK.with_alpha(0x33 as f32 / 255.);
pub const STAMP_RING: RgbaColor = INK.with_alpha(0x59 as f32 / 255.);
pub const STAMP_LABEL: RgbaColor = INK.with_alpha(0x80 as f32 / 255.);
pub const ITEM_BODY: RgbaColor = INK.with_alpha(0x99 as f32 / 255.);
pub const SUMMARY: RgbaColor = INK.with_alpha(0xB3 as f32 / 255.);
pub const ART_DARK: RgbaColor = RgbaColor::hex(0x10121A);
pub const SHADOW: RgbaColor = RgbaColor::black(0.3);
pub const DISMISS: IconButtonSize = IconButtonSize {
    box_size: 18.,
    glyph: 9.,
};
pub const CLOSE: IconButtonSize = IconButtonSize {
    box_size: 23.,
    glyph: 10.,
};
pub const DETAIL_RADIUS: f32 = 6.;

pub const fn backdrop(dark: bool) -> RgbaColor {
    if dark {
        RgbaColor::hexa(0x0A0A0A59)
    } else {
        RgbaColor::hexa(0xFFFFFF59)
    }
}
