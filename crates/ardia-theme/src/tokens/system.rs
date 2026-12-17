use super::RgbaColor;

pub const SPECULAR: RgbaColor = RgbaColor::WHITE;
pub const SHADE: RgbaColor = RgbaColor::BLACK;

pub const READER_PAPER_DARK: RgbaColor = RgbaColor::hex(0x1C1C1E);
pub const WINDOW_GROUND_DARK: RgbaColor = RgbaColor::hex(0x1E1E1E);
pub const WINDOW_GROUND_LIGHT: RgbaColor = RgbaColor::hex(0xF4F4F4);
pub const CAUTION_AMBER: RgbaColor = RgbaColor::hex(0xF2B33D);
pub const MASTERCARD_RED: RgbaColor = RgbaColor::hex(0xEB001B);
pub const MASTERCARD_ORANGE: RgbaColor = RgbaColor::hex(0xF79E1B);
pub const WINDOWS_CLOSE_HOVER: RgbaColor = RgbaColor::hex(0xC42B1C);
pub const WINDOWS_CLOSE_PRESSED: RgbaColor = RgbaColor::hex(0xA8251A);
pub const EXTENSION_BADGE_FALLBACK: RgbaColor = RgbaColor::hex(0x5F6368);

pub const KNOB_OUTLINE: RgbaColor = RgbaColor::hexa(0x0000_0040);
pub const THUMB_BORDER: RgbaColor = RgbaColor::hexa(0x0000_0033);
pub const STACK_RING_DARK: u32 = 0x0000_0059;
pub const STACK_RING_LIGHT: u32 = 0xFFFF_FFFF;
pub const BADGE_EDGE: u32 = 0x0000_001F;
pub const UNKNOWN_SWATCH: u32 = 0x8888_88FF;
pub const CELL_HOVER_DARK: RgbaColor = RgbaColor::hexa(0xFFFF_FF40);
pub const CELL_HOVER_LIGHT: RgbaColor = RgbaColor::hexa(0x8688_8D40);
pub const KNOB_FILL: RgbaColor = RgbaColor::WHITE;
pub const BADGE_INK: RgbaColor = RgbaColor::WHITE;

pub const SYMBOL_MASK: RgbaColor = RgbaColor::WHITE;
pub const TEXT_MEASUREMENT: RgbaColor = RgbaColor::BLACK;
pub const INPUT_SELECTION_HSLA: (f32, f32, f32, f32) = (0.6, 0.04, 0.5, 0.7);

pub const UNREAD_ROW_FILL_DARK: RgbaColor = RgbaColor::hexa(0xFFFF_FF29);
pub const UNREAD_ROW_INK_DARK: RgbaColor = RgbaColor::hexa(0xFFFF_FFE6);
pub const UNREAD_ROW_DOT_DARK: RgbaColor = RgbaColor::hexa(0xFFFF_FFCC);
pub const UNREAD_TILE_FILL_DARK: RgbaColor = RgbaColor::hexa(0x5555_5AFF);
pub const UNREAD_ROW_FILL_LIGHT: RgbaColor = RgbaColor::hexa(0x0000_001C);
pub const UNREAD_ROW_INK_LIGHT: RgbaColor = RgbaColor::hexa(0x0000_00CC);
pub const UNREAD_ROW_DOT_LIGHT: RgbaColor = RgbaColor::hexa(0x0000_00A6);
pub const UNREAD_TILE_FILL_LIGHT: RgbaColor = RgbaColor::hexa(0xD4D4_D8FF);
