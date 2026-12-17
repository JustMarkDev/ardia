use super::{RgbaColor, ShadowLevel};

pub const DOCK_RADIUS: f32 = 20.;
pub const PAGE_DARK: RgbaColor = RgbaColor::hex(0x161718);
pub const INK_DARK: RgbaColor = RgbaColor::hex(0xECECEE);
pub const INK_LIGHT: RgbaColor = RgbaColor::hex(0x1D1D1F);
pub const POINTER: RgbaColor = RgbaColor::hex(0x111111);
pub const MESSAGE_BLUE: RgbaColor = RgbaColor::hex(0x2F7BF6);
pub const DOCK_FILL: RgbaColor = RgbaColor::hexa(0xeeeeee47);
pub const TERMINAL_BAR: RgbaColor = RgbaColor::hex(0x353537);
pub const TERMINAL_TITLE: RgbaColor = RgbaColor::hex(0xd9d9db);
pub const TERMINAL_CURSOR: RgbaColor = RgbaColor::hex(0xcdcdcf);
pub const TERMINAL_BASE: RgbaColor = RgbaColor::hex(0x18181a);
pub const TERMINAL_COMMAND: RgbaColor = RgbaColor::hex(0xf6f6f6);
pub const TERMINAL_OUTPUT: RgbaColor = RgbaColor::hex(0xb8b8be);
pub const TRAFFIC_LIGHTS: [RgbaColor; 3] = [
    RgbaColor::hex(0xFF5F57),
    RgbaColor::hex(0xFEBC2E),
    RgbaColor::hex(0x28C840),
];
pub const TAB_FIELD_NOTES: RgbaColor = RgbaColor::hex(0x4E8A5B);
pub const TAB_INBOX: RgbaColor = RgbaColor::hex(0x3A7BEA);
pub const TAB_MAPS: RgbaColor = RgbaColor::hex(0xE8664A);
pub const TAB_DOCS: RgbaColor = RgbaColor::hex(0x7C6BD6);
pub const TAB_MUSIC: RgbaColor = RgbaColor::hex(0xE0457B);
pub const TAB_COOKING: RgbaColor = RgbaColor::hex(0xE3A21A);
pub const TAB_CODE: RgbaColor = RgbaColor::hex(0x24292F);
pub const TAB_NEW: RgbaColor = RgbaColor::hex(0x8E8E93);
pub const TAB_BLANK: RgbaColor = RgbaColor::hex(0xA1A1A6);
pub const ARTICLE_SKY_COAST: RgbaColor = RgbaColor::hex(0x6D76BD);
pub const ARTICLE_SKY_CITY: RgbaColor = RgbaColor::hex(0xE5845C);
pub const MOCK_SITE_HEADER: [RgbaColor; 2] = [RgbaColor::hex(0xFAFAFD), RgbaColor::hex(0x19191D)];
pub const MOCK_WINDOW_EDGE: [RgbaColor; 2] =
    [RgbaColor::hexa(0x0000002A), RgbaColor::hexa(0xFFFFFF2E)];
pub const MOCK_APP_WINDOW_EDGE: [RgbaColor; 2] =
    [RgbaColor::hexa(0x0000001F), RgbaColor::hexa(0xFFFFFF26)];
pub const DESKTOP_WALLPAPER_LIGHT: [RgbaColor; 2] =
    [RgbaColor::hex(0xD9DCE4), RgbaColor::hex(0xC4C9D6)];
pub const DESKTOP_WALLPAPER_DARK: [RgbaColor; 2] =
    [RgbaColor::hex(0x1C1D22), RgbaColor::hex(0x2B2D35)];
pub const DAYLIGHT_GLYPH: [RgbaColor; 2] = [RgbaColor::hex(0xE3A21A), RgbaColor::hex(0xC7CCE6)];
pub const MOCK_AD_FILL: [RgbaColor; 2] = [RgbaColor::hex(0xF6F1DE), RgbaColor::hex(0x2A2719)];
pub const MOCK_AD_BORDER: [RgbaColor; 2] = [RgbaColor::hex(0xE2D6A8), RgbaColor::hex(0x5A5130)];
pub const MOCK_AD_INK: [RgbaColor; 2] = [RgbaColor::hex(0x9C8A45), RgbaColor::hex(0xB9A867)];
pub const MESSAGE_GREY: [RgbaColor; 2] = [RgbaColor::hex(0xE9E9EB), RgbaColor::hex(0x3A3A3C)];
pub const CHAT_WINDOW: [RgbaColor; 2] = [RgbaColor::WHITE, RgbaColor::hex(0x1E1E1E)];
pub const MOCK_WINDOW_SHADOW: ShadowLevel = ShadowLevel {
    opacity_dark: 0.55,
    opacity_light: 0.22,
    radius: 22.0,
    offset: [0.0, 10.0],
};
pub const DOCK_SHADOW: ShadowLevel = ShadowLevel {
    opacity_dark: 53.0 / 255.0,
    opacity_light: 53.0 / 255.0,
    radius: 16.0,
    offset: [0.0, 5.0],
};
pub const TERMINAL_SHADOW: ShadowLevel = ShadowLevel {
    opacity_dark: 103.0 / 255.0,
    opacity_light: 103.0 / 255.0,
    radius: 30.0,
    offset: [0.0, 10.0],
};
pub const MOCK_BANNER_SHADOW: ShadowLevel = ShadowLevel {
    opacity_dark: 0.5,
    opacity_light: 0.14,
    radius: 16.0,
    offset: [0.0, 4.0],
};
