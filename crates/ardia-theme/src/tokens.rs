use crate::color::RgbaColor;
use serde::{Deserialize, Serialize};

const fn white(a: f32) -> RgbaColor {
    RgbaColor::white(a)
}

const fn black(a: f32) -> RgbaColor {
    RgbaColor::black(a)
}

const fn hex(v: u32) -> RgbaColor {
    RgbaColor::hex(v)
}

const fn hexa(v: u32) -> RgbaColor {
    RgbaColor::hexa(v)
}

const fn rgba(r: u8, g: u8, b: u8, a: f32) -> RgbaColor {
    RgbaColor::rgba8(r, g, b, a)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorRoles {
    pub dark: bool,
    pub grain: f32,
    pub card: RgbaColor,
    pub card_edge: RgbaColor,
    pub divider: RgbaColor,
    pub text_primary: RgbaColor,
    pub text_tab: RgbaColor,
    pub text_secondary: RgbaColor,
    pub text_tertiary: RgbaColor,
    pub icon: RgbaColor,
    pub icon_disabled: RgbaColor,
    pub mark: RgbaColor,
    pub tab_hover: RgbaColor,
    pub tab_pressed: RgbaColor,
    pub tab_selected: RgbaColor,
    pub tab_selected_text: RgbaColor,
    pub tab_selected_border: [RgbaColor; 2],
    pub tab_selected_shadow: RgbaColor,
    pub tab_selected_shadow_radius: f32,
    pub pinned_resting: RgbaColor,
    pub pinned_resting_stroke: RgbaColor,
    pub pinned_selected_fill: RgbaColor,
    pub pinned_selected_rim: RgbaColor,
    pub pinned_selected_outline: RgbaColor,
    pub toolbar_hover: RgbaColor,
    pub toolbar_pressed: RgbaColor,
    pub url_pill: RgbaColor,
    pub panel: RgbaColor,
    pub panel_border: RgbaColor,
    pub panel_shadow_opacity: f32,
    pub scrim: RgbaColor,
    pub row_selected: RgbaColor,
    pub row_hover: RgbaColor,
    pub command_bar_selected: RgbaColor,
    pub command_bar_hover: RgbaColor,
    pub selection: RgbaColor,
    pub placeholder: RgbaColor,
    pub chip_border: RgbaColor,
    pub chip_text: RgbaColor,
    pub go_button: RgbaColor,
    pub go_button_hover: RgbaColor,
    pub go_button_pressed: RgbaColor,
    pub go_button_idle: RgbaColor,
    pub ntp_bar_solid: RgbaColor,
    pub ntp_bar_border: RgbaColor,
    pub accent: RgbaColor,
    pub favicon_tile: RgbaColor,
    pub drop_zone_fill: RgbaColor,
    pub popover_fill: RgbaColor,
    pub popover_tint: RgbaColor,
    pub popover_border: RgbaColor,
    pub popover_row_pressed: RgbaColor,
    pub prompt_fill: RgbaColor,
    pub prompt_fill_hover: RgbaColor,
    pub prompt_fill_pressed: RgbaColor,
    pub toggle_off: RgbaColor,
    pub tooltip_fill: RgbaColor,
    pub tooltip_ring: RgbaColor,
    pub tooltip_text: RgbaColor,
    pub on_primary: RgbaColor,
    pub ring_radio_fill: RgbaColor,
    pub ring_radio_border: RgbaColor,
    pub ring_radio_on: RgbaColor,
    pub hud_close_fill: RgbaColor,
    pub hud_close_hover: RgbaColor,
    pub hud_close_border: RgbaColor,
    pub hud_close_glyph: RgbaColor,
    pub group_fill: RgbaColor,
    pub group_border: RgbaColor,
    pub control: RgbaColor,
    pub control_hover: RgbaColor,
    pub control_pressed: RgbaColor,
    pub control_border: RgbaColor,
    pub field: RgbaColor,
    pub field_border: RgbaColor,
    pub switch_off: RgbaColor,
    pub knob_border: RgbaColor,
    pub form_accent: RgbaColor,
    pub form_accent_pressed: RgbaColor,
    pub on_accent: RgbaColor,
    pub destructive: RgbaColor,
    pub warning: RgbaColor,
    pub success: RgbaColor,
    pub done: RgbaColor,
    pub search_flash: RgbaColor,
    pub badge_fill: RgbaColor,
    pub chip_fill: RgbaColor,
    pub progress_track: RgbaColor,
    pub toast_fill: RgbaColor,
}

struct Neutral {
    text: RgbaColor,
    subtle: RgbaColor,
    fill: RgbaColor,
    hover: RgbaColor,
    pressed: RgbaColor,
    border: RgbaColor,
    selected: RgbaColor,
}

const DARK_BASE: Neutral = Neutral {
    text: RgbaColor::WHITE,
    subtle: white(0.07),
    fill: white(0.1),
    hover: white(0.14),
    pressed: white(0.18),
    border: white(0.12),
    selected: white(0.22),
};

const LIGHT_BASE: Neutral = Neutral {
    text: RgbaColor::BLACK,
    subtle: black(0.05),
    fill: black(0.06),
    hover: black(0.09),
    pressed: black(0.12),
    border: black(0.14),
    selected: rgba(15, 24, 44, 0.08),
};

pub const DARK: ColorRoles = ColorRoles {
    dark: true,
    grain: 0.006,
    card: rgba(18, 18, 18, 0.5),
    card_edge: black(0.35),
    divider: white(0.09),
    text_primary: DARK_BASE.text,
    text_tab: hexa(0xFFFFFFC7),
    text_secondary: hexa(0xFFFFFF80),
    text_tertiary: hexa(0xFFFFFF59),
    icon: hexa(0xF7F5FFC6),
    icon_disabled: hexa(0xF7F5FF4D),
    mark: DARK_BASE.text,
    tab_hover: white(0.16),
    tab_pressed: white(0.31),
    tab_selected: rgba(18, 18, 18, 0.5),
    tab_selected_text: DARK_BASE.text,
    tab_selected_border: [white(0.15), white(0.15)],
    tab_selected_shadow: white(0.15),
    tab_selected_shadow_radius: 15.0,
    pinned_resting: DARK_BASE.fill,
    pinned_resting_stroke: DARK_BASE.hover,
    pinned_selected_fill: white(0.25),
    pinned_selected_rim: black(0.85),
    pinned_selected_outline: white(0.2),
    toolbar_hover: DARK_BASE.fill,
    toolbar_pressed: DARK_BASE.pressed,
    url_pill: DARK_BASE.subtle,
    panel: hex(0x2A2A2A),
    panel_border: DARK_BASE.fill,
    panel_shadow_opacity: 0.5,
    scrim: black(0.35),
    row_selected: DARK_BASE.selected,
    row_hover: DARK_BASE.subtle,
    command_bar_selected: DARK_BASE.selected,
    command_bar_hover: rgba(120, 125, 134, 0.32),
    selection: rgba(120, 125, 134, 0.7),
    placeholder: hexa(0xFFFFFF87),
    chip_border: DARK_BASE.border,
    chip_text: hexa(0xFFFFFF99),
    go_button: hex(0xDCCBD8),
    go_button_hover: hex(0xE6D8E2),
    go_button_pressed: hex(0xC9B8C5),
    go_button_idle: DARK_BASE.fill,
    ntp_bar_solid: hex(0x2D2D2D),
    ntp_bar_border: rgba(120, 125, 134, 0.32),
    accent: hex(0x4A77D4),
    favicon_tile: rgba(247, 245, 255, 0.2),
    drop_zone_fill: DARK_BASE.subtle,
    popover_fill: rgba(38, 38, 38, 0.94),
    popover_tint: rgba(38, 38, 38, 0.72),
    popover_border: DARK_BASE.border,
    popover_row_pressed: DARK_BASE.border,
    prompt_fill: DARK_BASE.fill,
    prompt_fill_hover: DARK_BASE.hover,
    prompt_fill_pressed: DARK_BASE.pressed,
    toggle_off: DARK_BASE.hover,
    tooltip_fill: hex(0x262626),
    tooltip_ring: black(0.4),
    tooltip_text: white(0.85),
    on_primary: RgbaColor::BLACK,
    ring_radio_fill: DARK_BASE.fill,
    ring_radio_border: white(0.25),
    ring_radio_on: DARK_BASE.text,
    hud_close_fill: hexa(0xFFFFFF14),
    hud_close_hover: hexa(0xFFFFFF4D),
    hud_close_border: hexa(0xFFFFFF1F),
    hud_close_glyph: hexa(0xFFFFFFE6),
    group_fill: white(0.06),
    group_border: white(0.045),
    control: DARK_BASE.fill,
    control_hover: DARK_BASE.hover,
    control_pressed: DARK_BASE.pressed,
    control_border: DARK_BASE.border,
    field: black(0.25),
    field_border: DARK_BASE.border,
    switch_off: DARK_BASE.hover,
    knob_border: black(0.12),
    form_accent: shared::FORM_ACCENT_DARK,
    form_accent_pressed: hex(0x0060D0),
    on_accent: DARK_BASE.text,
    destructive: shared::DESTRUCTIVE_DARK,
    warning: hex(0xFF9F0A),
    success: hex(0x30D158),
    done: hex(0xA371F7),
    search_flash: rgba(10, 132, 255, 0.22),
    badge_fill: DARK_BASE.hover,
    chip_fill: DARK_BASE.fill,
    progress_track: hex(0x717782),
    toast_fill: rgba(44, 42, 43, 0.9),
};

pub const LIGHT: ColorRoles = ColorRoles {
    dark: false,
    grain: 0.05,
    card: white(0.7),
    card_edge: black(0.08),
    divider: black(0.09),
    text_primary: LIGHT_BASE.text,
    text_tab: hexa(0x000000AD),
    text_secondary: hexa(0x00000080),
    text_tertiary: hexa(0x00000059),
    icon: hexa(0x000000C6),
    icon_disabled: hexa(0x0000004D),
    mark: LIGHT_BASE.text,
    tab_hover: white(0.55),
    tab_pressed: white(0.7),
    tab_selected: white(0.7),
    tab_selected_text: LIGHT_BASE.text,
    tab_selected_border: [white(0.98), black(0.06)],
    tab_selected_shadow: black(0.12),
    tab_selected_shadow_radius: 12.5,
    pinned_resting: LIGHT_BASE.fill,
    pinned_resting_stroke: black(0.2),
    pinned_selected_fill: white(0.7),
    pinned_selected_rim: black(0.12),
    pinned_selected_outline: white(0.98),
    toolbar_hover: LIGHT_BASE.fill,
    toolbar_pressed: LIGHT_BASE.pressed,
    url_pill: LIGHT_BASE.subtle,
    panel: RgbaColor::WHITE,
    panel_border: black(0.1),
    panel_shadow_opacity: 0.18,
    scrim: black(0.15),
    row_selected: LIGHT_BASE.selected,
    row_hover: LIGHT_BASE.subtle,
    command_bar_selected: LIGHT_BASE.selected,
    command_bar_hover: rgba(15, 24, 44, 0.05),
    selection: rgba(120, 125, 134, 0.4),
    placeholder: hexa(0x00000073),
    chip_border: LIGHT_BASE.border,
    chip_text: hexa(0x00000099),
    go_button: hex(0x0F182C),
    go_button_hover: hex(0x1B2640),
    go_button_pressed: hex(0x26314A),
    go_button_idle: LIGHT_BASE.fill,
    ntp_bar_solid: hex(0xFEFFFF),
    ntp_bar_border: black(0.07),
    accent: hex(0x6395FC),
    favicon_tile: black(0.13),
    drop_zone_fill: LIGHT_BASE.subtle,
    popover_fill: white(0.96),
    popover_tint: white(0.7),
    popover_border: LIGHT_BASE.border,
    popover_row_pressed: black(0.1),
    prompt_fill: LIGHT_BASE.fill,
    prompt_fill_hover: LIGHT_BASE.hover,
    prompt_fill_pressed: LIGHT_BASE.pressed,
    toggle_off: black(0.12),
    tooltip_fill: RgbaColor::WHITE,
    tooltip_ring: black(0.12),
    tooltip_text: black(0.85),
    on_primary: RgbaColor::WHITE,
    ring_radio_fill: RgbaColor::WHITE,
    ring_radio_border: black(0.2),
    ring_radio_on: LIGHT_BASE.text,
    hud_close_fill: hexa(0x00000033),
    hud_close_hover: hexa(0x0000004D),
    hud_close_border: hexa(0x00000014),
    hud_close_glyph: hexa(0xFFFFFFE6),
    group_fill: black(0.028),
    group_border: LIGHT_BASE.subtle,
    control: RgbaColor::WHITE,
    control_hover: hex(0xF7F7F7),
    control_pressed: hex(0xEBEBEB),
    control_border: LIGHT_BASE.border,
    field: RgbaColor::WHITE,
    field_border: LIGHT_BASE.border,
    switch_off: black(0.1),
    knob_border: black(0.12),
    form_accent: shared::FORM_ACCENT_LIGHT,
    form_accent_pressed: hex(0x0060D0),
    on_accent: RgbaColor::WHITE,
    destructive: shared::DESTRUCTIVE_LIGHT,
    warning: hex(0xFF9500),
    success: hex(0x34C759),
    done: hex(0x8250DF),
    search_flash: rgba(0, 122, 255, 0.16),
    badge_fill: black(0.15),
    chip_fill: LIGHT_BASE.fill,
    progress_track: hex(0xCED7E7),
    toast_fill: white(0.92),
};

pub const fn roles(dark: bool) -> &'static ColorRoles {
    if dark { &DARK } else { &LIGHT }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HighContrastInk {
    pub tab: f32,
    pub icon: f32,
    pub placeholder: f32,
    pub secondary: f32,
    pub tertiary: f32,
}

pub const HIGH_CONTRAST_INK: HighContrastInk = HighContrastInk {
    tab: 1.0,
    icon: 1.0,
    placeholder: 0.82,
    secondary: 0.82,
    tertiary: 0.7,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DiaTokens {
    pub tab_background_hovered: RgbaColor,
    pub tab_background_pressed: RgbaColor,
    pub tab_background_selected_primary: RgbaColor,
    pub tab_background_selected_secondary: RgbaColor,
    pub tab_background_unselected: RgbaColor,
    pub tab_outline: RgbaColor,
    pub tab_selected_shadow: RgbaColor,
    pub tab_title_selected: RgbaColor,
    pub tab_title_unselected: RgbaColor,
    pub dock_item_resting_background: RgbaColor,
    pub dock_item_resting_stroke: RgbaColor,
    pub dock_item_default_selection_stroke: RgbaColor,
    pub window_content_base_tint: RgbaColor,
    pub window_content_rebrand_tint: RgbaColor,
    pub window_background_base_tint: RgbaColor,
    pub menu_item_background_hovered: RgbaColor,
    pub menu_hairline_border: RgbaColor,
    pub command_bar_hover_go: RgbaColor,
    pub command_bar_placeholder: RgbaColor,
    pub command_bar_primary_text: RgbaColor,
    pub command_bar_secondary_text: RgbaColor,
    pub command_bar_cursor_search: RgbaColor,
    pub command_bar_border: RgbaColor,
    pub command_bar_panel_background: RgbaColor,
    pub command_bar_transparent_background: RgbaColor,
    pub downloads_button_tint: RgbaColor,
    pub primary_600: RgbaColor,
    pub primary_1100: RgbaColor,
    pub primary_1200: RgbaColor,
    pub tab_group_neutral_background: RgbaColor,
    pub tab_group_neutral_background_hovered: RgbaColor,
    pub tab_group_sidebar_stroke: RgbaColor,
    pub secondary_label: RgbaColor,
    pub tertiary_label: RgbaColor,
}

pub const DIA_DARK: DiaTokens = DiaTokens {
    tab_background_hovered: white(0.16),
    tab_background_pressed: white(0.31),
    tab_background_selected_primary: RgbaColor::BLACK,
    tab_background_selected_secondary: white(0.25),
    tab_background_unselected: white(0.06),
    tab_outline: white(0.2),
    tab_selected_shadow: white(0.15),
    tab_title_selected: RgbaColor::WHITE,
    tab_title_unselected: white(0.78),
    dock_item_resting_background: white(0.1),
    dock_item_resting_stroke: white(0.14),
    dock_item_default_selection_stroke: white(0.45),
    window_content_base_tint: rgba(18, 18, 18, 0.6),
    window_content_rebrand_tint: rgba(18, 18, 18, 0.5),
    window_background_base_tint: black(0.4),
    menu_item_background_hovered: white(0.07),
    menu_hairline_border: white(0.3),
    command_bar_hover_go: rgba(120, 125, 134, 0.32),
    command_bar_placeholder: white(0.53),
    command_bar_primary_text: RgbaColor::WHITE,
    command_bar_secondary_text: rgba(239, 244, 255, 0.6),
    command_bar_cursor_search: hex(0x4A77D4),
    command_bar_border: rgba(120, 125, 134, 0.32),
    command_bar_panel_background: hex(0x2D2D2D),
    command_bar_transparent_background: rgba(24, 24, 24, 0.8),
    downloads_button_tint: rgba(247, 245, 255, 0.78),
    primary_600: white(0.6),
    primary_1100: white(0.12),
    primary_1200: white(0.09),
    tab_group_neutral_background: white(0.1),
    tab_group_neutral_background_hovered: white(0.12),
    tab_group_sidebar_stroke: white(0.1),
    secondary_label: white(0.55),
    tertiary_label: white(0.25),
};

pub const DIA_LIGHT: DiaTokens = DiaTokens {
    tab_background_hovered: white(0.55),
    tab_background_pressed: white(0.7),
    tab_background_selected_primary: RgbaColor::WHITE,
    tab_background_selected_secondary: white(0.7),
    tab_background_unselected: black(0.06),
    tab_outline: white(0.98),
    tab_selected_shadow: black(0.12),
    tab_title_selected: RgbaColor::BLACK,
    tab_title_unselected: black(0.68),
    dock_item_resting_background: black(0.05),
    dock_item_resting_stroke: black(0.18),
    dock_item_default_selection_stroke: black(0.48),
    window_content_base_tint: white(0.8),
    window_content_rebrand_tint: white(0.7),
    window_background_base_tint: white(0.8),
    menu_item_background_hovered: black(0.07),
    menu_hairline_border: black(0.25),
    command_bar_hover_go: rgba(15, 24, 44, 0.08),
    command_bar_placeholder: black(0.4),
    command_bar_primary_text: hex(0x0F182C),
    command_bar_secondary_text: rgba(15, 24, 44, 0.6),
    command_bar_cursor_search: hex(0x6395FC),
    command_bar_border: black(0.07),
    command_bar_panel_background: RgbaColor::new(0.996, 1.0, 1.0, 1.0),
    command_bar_transparent_background: white(0.85),
    downloads_button_tint: black(0.78),
    primary_600: black(0.6),
    primary_1100: black(0.12),
    primary_1200: black(0.09),
    tab_group_neutral_background: black(0.05),
    tab_group_neutral_background_hovered: white(0.4),
    tab_group_sidebar_stroke: black(0.1),
    secondary_label: black(0.5),
    tertiary_label: black(0.26),
};

pub const fn dia(dark: bool) -> &'static DiaTokens {
    if dark { &DIA_DARK } else { &DIA_LIGHT }
}

pub const ONBOARDING_CARD_DARK: RgbaColor = hex(0x161616);
pub use system::{SHADE, SPECULAR};
pub const DRAG_SILHOUETTE_DARK: RgbaColor = hex(0x0F0F14);
pub const ICON_PLATE_DARK: RgbaColor = hex(0x2C2C2E);
pub const PREVIEW_HAZE_LIGHT: RgbaColor = hex(0xDCE3F0);

pub const DESIGN_CANVAS_SHADE: RgbaColor = black(0.57);

pub const fn selected_pill(dark: bool) -> (RgbaColor, RgbaColor) {
    if dark {
        (hex(0x141617), white(0.1))
    } else {
        (RgbaColor::WHITE, black(0.1))
    }
}

pub const NEUTRAL_GREY: RgbaColor = hexa(0x808080A6);
pub const INCOGNITO_TINT: RgbaColor = hex(0x3A3A3C);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProfileColor {
    Plum,
    Blue,
    Purple,
    Pink,
    Red,
    Orange,
    Yellow,
    Green,
    Neutral,
}

impl ProfileColor {
    pub const ALL: [ProfileColor; 9] = [
        ProfileColor::Plum,
        ProfileColor::Blue,
        ProfileColor::Purple,
        ProfileColor::Pink,
        ProfileColor::Red,
        ProfileColor::Orange,
        ProfileColor::Yellow,
        ProfileColor::Green,
        ProfileColor::Neutral,
    ];

    pub const NEW_PROFILE_CYCLE: [ProfileColor; 7] = [
        ProfileColor::Blue,
        ProfileColor::Green,
        ProfileColor::Orange,
        ProfileColor::Purple,
        ProfileColor::Red,
        ProfileColor::Yellow,
        ProfileColor::Pink,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            ProfileColor::Plum => "plum",
            ProfileColor::Blue => "blue",
            ProfileColor::Purple => "purple",
            ProfileColor::Pink => "pink",
            ProfileColor::Red => "red",
            ProfileColor::Orange => "orange",
            ProfileColor::Yellow => "yellow",
            ProfileColor::Green => "green",
            ProfileColor::Neutral => "neutral",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.key() == key)
    }

    pub const fn spec(self) -> &'static ProfileColorSpec {
        match self {
            ProfileColor::Plum => &PLUM,
            ProfileColor::Blue => &BLUE,
            ProfileColor::Purple => &PURPLE,
            ProfileColor::Pink => &PINK,
            ProfileColor::Red => &RED,
            ProfileColor::Orange => &ORANGE,
            ProfileColor::Yellow => &YELLOW,
            ProfileColor::Green => &GREEN,
            ProfileColor::Neutral => &NEUTRAL,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AreaLightPalette {
    Blue,
    Red,
    Pink,
    Orange,
    Yellow,
    Green,
    Purple,
}

impl AreaLightPalette {
    pub const fn key(self) -> &'static str {
        match self {
            AreaLightPalette::Blue => "blue",
            AreaLightPalette::Red => "red",
            AreaLightPalette::Pink => "pink",
            AreaLightPalette::Orange => "orange",
            AreaLightPalette::Yellow => "yellow",
            AreaLightPalette::Green => "green",
            AreaLightPalette::Purple => "purple",
        }
    }

    pub const fn power_up(self) -> [RgbaColor; 5] {
        match self {
            AreaLightPalette::Pink => [
                hex(0xFF6AFF),
                hex(0xFE8097),
                hex(0xFF9966),
                hex(0xFCE0FF),
                hex(0xFA62B1),
            ],
            AreaLightPalette::Purple => [
                hex(0x7293FF),
                hex(0x7D5DFF),
                hex(0xE263FF),
                hex(0xFF81EE),
                hex(0xA585FF),
            ],
            AreaLightPalette::Red => [
                hex(0xFD3131),
                hex(0xFA607C),
                hex(0xFDA733),
                hex(0xFFEBC9),
                hex(0xF55F5D),
            ],
            AreaLightPalette::Orange => [
                hex(0xFFBB62),
                hex(0xFE8026),
                hex(0xFF7C5F),
                hex(0xFFFCBE),
                hex(0xFF9D00),
            ],
            AreaLightPalette::Yellow => [
                hex(0xFFD11A),
                hex(0xFFE23E),
                hex(0xFFA144),
                hex(0xF8FFB5),
                hex(0xFFE30A),
            ],
            AreaLightPalette::Green => [
                hex(0x90CE01),
                hex(0x43CC60),
                hex(0x0CD9EB),
                hex(0xC3EEAF),
                hex(0x9EDD73),
            ],
            AreaLightPalette::Blue => [
                hex(0x4ACCFF),
                hex(0x5FADFF),
                hex(0x60F0CF),
                hex(0x9CEEFF),
                hex(0x72C1FF),
            ],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProfileColorSpec {
    pub color: ProfileColor,
    pub name: &'static str,
    pub swatch: RgbaColor,
    pub palette: Option<AreaLightPalette>,
    pub power_up: Option<RgbaColor>,
    pub tint: Option<RgbaColor>,
    pub action: Option<RgbaColor>,
}

impl ProfileColorSpec {
    pub fn power_up_color(&self) -> RgbaColor {
        match self.palette {
            Some(_) => self.power_up.unwrap_or(self.swatch),
            None => NEUTRAL_GREY,
        }
    }

    pub fn action_color(&self) -> RgbaColor {
        self.action.unwrap_or(self.swatch)
    }

    pub fn is_neutral(&self) -> bool {
        self.palette.is_none()
    }
}

const fn spec(
    color: ProfileColor,
    name: &'static str,
    swatch: u32,
    palette: Option<AreaLightPalette>,
) -> ProfileColorSpec {
    ProfileColorSpec {
        color,
        name,
        swatch: hex(swatch),
        palette,
        power_up: None,
        tint: None,
        action: None,
    }
}

const PLUM: ProfileColorSpec = ProfileColorSpec {
    color: ProfileColor::Plum,
    name: "Plum",
    swatch: hex(0xC07A98),
    palette: Some(AreaLightPalette::Pink),
    power_up: Some(hex(0xB5556B)),
    tint: Some(hex(0xB25B6B)),
    action: Some(hex(0xDD899B)),
};
const BLUE: ProfileColorSpec = spec(
    ProfileColor::Blue,
    "Blue",
    0x4691C3,
    Some(AreaLightPalette::Blue),
);
const PURPLE: ProfileColorSpec = spec(
    ProfileColor::Purple,
    "Purple",
    0x7873AF,
    Some(AreaLightPalette::Purple),
);
const PINK: ProfileColorSpec = spec(
    ProfileColor::Pink,
    "Pink",
    0xD37B8B,
    Some(AreaLightPalette::Pink),
);
const RED: ProfileColorSpec = spec(
    ProfileColor::Red,
    "Red",
    0xC1575C,
    Some(AreaLightPalette::Red),
);
const ORANGE: ProfileColorSpec = spec(
    ProfileColor::Orange,
    "Orange",
    0xD87249,
    Some(AreaLightPalette::Orange),
);
const YELLOW: ProfileColorSpec = spec(
    ProfileColor::Yellow,
    "Yellow",
    0xE3AC38,
    Some(AreaLightPalette::Yellow),
);
const GREEN: ProfileColorSpec = spec(
    ProfileColor::Green,
    "Green",
    0x3EB489,
    Some(AreaLightPalette::Green),
);
const NEUTRAL: ProfileColorSpec = spec(ProfileColor::Neutral, "Neutral", 0x8E8E93, None);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SiteToolbarRoles {
    pub text: RgbaColor,
    pub secondary: RgbaColor,
    pub icon: RgbaColor,
    pub icon_disabled: RgbaColor,
    pub hover: RgbaColor,
    pub pressed: RgbaColor,
    pub pill: RgbaColor,
    pub divider: RgbaColor,
}

pub const SITE_TOOLBAR_ON_LIGHT: SiteToolbarRoles = SiteToolbarRoles {
    text: black(0.8),
    secondary: black(0.55),
    icon: black(0.8),
    icon_disabled: black(0.4),
    hover: black(0.05),
    pressed: black(0.1),
    pill: black(0.05),
    divider: black(0.05),
};

pub const SITE_TOOLBAR_ON_DARK: SiteToolbarRoles = SiteToolbarRoles {
    text: white(0.8),
    secondary: white(0.5),
    icon: white(0.8),
    icon_disabled: white(0.4),
    hover: white(0.1),
    pressed: white(0.15),
    pill: white(0.1),
    divider: white(0.1),
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SiteInkAlphas {
    pub primary: f32,
    pub secondary: f32,
    pub disabled: f32,
    pub hover: f32,
    pub pressed: f32,
    pub divider: f32,
}

pub const SITE_TINTED_ALPHAS: SiteInkAlphas = SiteInkAlphas {
    primary: 0.7,
    secondary: 0.25,
    disabled: 0.35,
    hover: 0.5,
    pressed: 0.75,
    divider: 0.3,
};

pub const SITE_TINTED_LIGHTNESS: std::ops::RangeInclusive<f32> = 0.05..=0.97;
pub const SITE_INK_LIGHTNESS_SHIFT: f32 = 0.75;
pub const SITE_EDGE_LIGHTNESS_SHIFT: f32 = 0.1;
pub const SITE_DARK_CONTRAST_HEADROOM: f32 = 10.5;
pub const SITE_SECONDARY_CONTRAST: f32 = 4.5;
pub const SITE_SECONDARY_BELOW_PRIMARY: f32 = 0.1;

fn site_secondary(ink: RgbaColor, site: RgbaColor, alphas: SiteInkAlphas) -> RgbaColor {
    let most = alphas.primary - SITE_SECONDARY_BELOW_PRIMARY;
    (0..=32)
        .map(|step| {
            ink.with_alpha(alphas.secondary + (most - alphas.secondary) * step as f32 / 32.0)
        })
        .find(|shown| shown.over(site).contrast_ratio(site) >= SITE_SECONDARY_CONTRAST)
        .unwrap_or(ink.with_alpha(most))
}

pub fn site_toolbar_is_dark(site_color: RgbaColor) -> bool {
    let site = site_color.opaque();
    site.contrast_ratio(RgbaColor::WHITE) + SITE_DARK_CONTRAST_HEADROOM
        >= site.contrast_ratio(RgbaColor::BLACK)
}

pub fn site_toolbar_roles(site_color: RgbaColor) -> SiteToolbarRoles {
    let site = site_color.opaque();
    let dark = site_toolbar_is_dark(site);
    if !SITE_TINTED_LIGHTNESS.contains(&site.to_hsl().l) {
        return if dark {
            SITE_TOOLBAR_ON_DARK
        } else {
            SITE_TOOLBAR_ON_LIGHT
        };
    }
    let toward_ink = if dark { 1.0 } else { -1.0 };
    let ink = site.lightened(toward_ink * SITE_INK_LIGHTNESS_SHIFT);
    let edge = site.lightened(toward_ink * SITE_EDGE_LIGHTNESS_SHIFT);
    let alphas = SITE_TINTED_ALPHAS;
    SiteToolbarRoles {
        text: ink.with_alpha(alphas.primary),
        secondary: site_secondary(ink, site, alphas),
        icon: ink.with_alpha(alphas.primary),
        icon_disabled: ink.with_alpha(alphas.disabled),
        hover: edge.with_alpha(alphas.hover),
        pressed: edge.with_alpha(alphas.pressed),
        pill: edge.with_alpha(alphas.hover),
        divider: edge.with_alpha(alphas.divider),
    }
}

pub const SWIPE_CONFIRMED_WASH: RgbaColor = SPECULAR.with_alpha(0.4);

pub const COMMAND_BAR_POWER_UP_ALPHA_DARK: f32 = 0.56;
pub const COMMAND_BAR_POWER_UP_ALPHA_LIGHT: f32 = 0.3;
pub const CARET_DARK: RgbaColor = RgbaColor::WHITE;
pub const CARET_LIGHT: RgbaColor = hex(0x787D86);
pub const QUIET_GLYPH_LIGHT: RgbaColor = hexa(0x0000007A);
pub const POPOVER_MENU_MATERIAL_LIGHT: RgbaColor = rgba(246, 246, 246, 0.72);
pub const POPOVER_MENU_MATERIAL_DARK: RgbaColor = rgba(40, 40, 42, 0.72);
pub const ARC_SELECTED_FILL_DARK: RgbaColor = white(0.24);
pub const ARC_SELECTED_FILL_LIGHT: RgbaColor = white(0.8);

mod glyphs;
mod groups;
pub mod media;
pub mod radius;
mod shared;
pub mod space;
mod type_scale;
pub use type_scale::{DISPLAY_POINTS, HERO_POINTS, display_points, hero_points};
pub mod system;
pub use glyphs::{IconButtonSize, icon_button, icon_size};
pub use groups::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TypeSize {
    Badge,
    Tiny,
    Caption,
    Small,
    Body,
    Title,
    Large,
}

impl TypeSize {
    pub fn points(self) -> f32 {
        self.scaled_points().unwrap_or_else(|| self.base_points())
    }

    pub fn line_height(self) -> f32 {
        let base = self.base_line_height();
        match self.scaled_points() {
            Some(points) => (base * points / self.base_points()).round(),
            None => base,
        }
    }

    pub const fn base_points(self) -> f32 {
        match self {
            TypeSize::Badge => 9.0,
            TypeSize::Tiny => 10.0,
            TypeSize::Caption => 11.0,
            TypeSize::Small => 12.0,
            TypeSize::Body => 13.0,
            TypeSize::Title => 15.0,
            TypeSize::Large => 17.0,
        }
    }

    pub const fn base_line_height(self) -> f32 {
        match self {
            TypeSize::Badge => 11.0,
            TypeSize::Tiny => 13.0,
            TypeSize::Caption => 14.0,
            TypeSize::Small => 15.0,
            TypeSize::Body => 16.0,
            TypeSize::Title => 20.0,
            TypeSize::Large => 22.0,
        }
    }
}

pub const DISPLAY_LINE_HEIGHT: f32 = 32.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowLevel {
    pub opacity_dark: f32,
    pub opacity_light: f32,
    pub radius: f32,
    pub offset: [f32; 2],
}

impl ShadowLevel {
    pub const fn opacity(&self, dark: bool) -> f32 {
        if dark {
            self.opacity_dark
        } else {
            self.opacity_light
        }
    }
}

pub mod shadow {
    use super::{DARK, LIGHT, ShadowLevel};

    const fn panel_share(share: f32, radius: f32, offset: [f32; 2]) -> ShadowLevel {
        ShadowLevel {
            opacity_dark: DARK.panel_shadow_opacity * share,
            opacity_light: LIGHT.panel_shadow_opacity * share,
            radius,
            offset,
        }
    }

    const fn level(opacity_dark: f32, opacity_light: f32, radius: f32, y: f32) -> ShadowLevel {
        ShadowLevel {
            opacity_dark,
            opacity_light,
            radius,
            offset: [0.0, y],
        }
    }

    pub const POPOVER: ShadowLevel = level(0.45, 0.16, 18.0, 8.0);
    pub const DIALOG: ShadowLevel = panel_share(1.0, 24.0, [0.0, 10.0]);
    pub const SHEET: ShadowLevel = DIALOG;
    pub const FLOATING_SIDEBAR: ShadowLevel = panel_share(1.0, 20.0, [0.0, 6.0]);
    pub const HUD: ShadowLevel = level(0.3, 0.1, 12.0, 2.0);
    pub const CONTACT: ShadowLevel = level(0.15, 0.08, 4.0, 1.0);
    pub const TILE_GLOW: ShadowLevel = level(0.15, 0.12, 3.0, 0.5);
    pub const RESTING_LIFT: [ShadowLevel; 2] =
        [level(0.08, 0.08, 2.0, 0.5), level(0.04, 0.04, 1.0, 2.0)];
}

pub mod hairline {
    pub const PANEL: f32 = 0.5;
}

pub mod swatch {
    pub const SIZE: f32 = 20.0;
    pub const INSET: f32 = 2.0;
    pub const RING: f32 = 2.0;
    pub const GAP: f32 = super::space::M;
}

pub const DISABLED_OPACITY: f32 = 0.45;

pub mod bar_button {
    pub const GLYPH: f32 = super::icon_size::M;
    pub const GLYPH_BOX: f32 = 14.0;
    pub const ICON_GLYPH: f32 = 14.0;
    pub const HINT_ALPHA: f32 = 0.6;
}

pub mod pill_height {
    pub const BAR: f32 = 32.0;
    pub const PROMPT: f32 = 28.0;
    pub const CHIP: f32 = 24.0;
}

pub mod sheet_width {
    pub const XS: f32 = 320.0;
    pub const S: f32 = 420.0;
    pub const M: f32 = 440.0;
    pub const L: f32 = 480.0;
    pub const XL: f32 = 560.0;
}

pub const fn caption_glyph() -> RgbaColor {
    RgbaColor::BLACK.with_alpha(opacity::CAPTION_GLYPH)
}

pub mod popover_width {
    pub const COMPACT: f32 = 180.;
    pub const COMPACT_TRIGGER: f32 = 130.;
    pub const S: f32 = 300.0;
    pub const M: f32 = 340.0;
    pub const L: f32 = 360.0;
}

pub mod toast_layout {
    pub const EDGE: f32 = super::space::L;
    pub const CAPSULE_HEIGHT: f32 = 32.0;
    pub const CAPSULE_PAD: f32 = super::space::L;
    pub const CAPSULE_ICON_INSET: f32 = super::space::ML;
    pub const CAPSULE_GAP: f32 = super::space::S;
    pub const STACK_GAP: f32 = super::space::S;
    pub const MAX_WIDTH: f32 = 420.0;
    pub const TWO_ACTION_MAX_WIDTH: f32 = 600.0;
}

pub const fn centered_inset(outer: f32, inner: f32) -> f32 {
    if outer > inner {
        (outer - inner) / 2.0
    } else {
        0.0
    }
}

pub const fn concentric(outer: f32, inset: f32) -> f32 {
    let r = outer - inset;
    if r > 0.0 { r } else { 0.0 }
}

pub const fn capsule(height: f32) -> f32 {
    height / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_and_light_roles_mirror_the_shell_tokens() {
        assert_eq!(DARK.text_tab.to_hex(), "#FFFFFFC7");
        assert_eq!(LIGHT.text_tab.to_hex(), "#000000AD");
        assert_eq!(DARK.card.to_hex(), "#12121280");
        assert_eq!(LIGHT.card.to_u8()[3], 178);
        assert_eq!(DARK.panel.to_hex(), "#2A2A2A");
        assert_eq!(LIGHT.ntp_bar_solid.to_hex(), "#FEFFFF");
        const { assert!(DARK.dark && !LIGHT.dark) };
        assert_eq!(roles(true), &DARK);
        assert_eq!(roles(false), &LIGHT);
    }

    #[test]
    fn icon_buttons_and_bar_buttons_draw_their_glyphs_from_icon_size() {
        assert_eq!(icon_button::XS.glyph, icon_size::XS);
        assert_eq!(icon_button::S.glyph, icon_size::S);
        assert_eq!(icon_button::M.glyph, icon_size::M);
        assert_eq!(icon_button::L.glyph, icon_size::L);
        assert_eq!(icon_size::M, bar_button::GLYPH);
    }

    #[test]
    fn neutral_controls_share_a_small_interaction_scale() {
        for roles in [LIGHT, DARK] {
            assert_eq!(roles.toolbar_hover, roles.prompt_fill);
            assert_eq!(roles.toolbar_pressed, roles.prompt_fill_pressed);
            assert_eq!(roles.chip_fill, roles.prompt_fill);
            assert_eq!(roles.control_border, roles.field_border);
            assert_eq!(roles.mark, roles.text_primary);
            assert!(roles.prompt_fill.a < roles.prompt_fill_hover.a);
            assert!(roles.prompt_fill_hover.a < roles.prompt_fill_pressed.a);
        }
    }

    #[test]
    fn profile_colors_round_trip_their_keys() {
        for color in ProfileColor::ALL {
            assert_eq!(ProfileColor::from_key(color.key()), Some(color));
            assert_eq!(color.spec().color, color);
            let json = serde_json::to_string(&color).unwrap();
            assert_eq!(json, format!("\"{}\"", color.key()));
        }
        assert_eq!(ProfileColor::from_key("teal"), None);
    }

    #[test]
    fn plum_carries_the_measured_dia_tint_and_power_up() {
        let plum = ProfileColor::Plum.spec();
        assert_eq!(plum.tint.unwrap().to_hex(), "#B25B6B");
        assert_eq!(plum.power_up_color().to_hex(), "#B5556B");
        assert_eq!(
            ProfileColor::Neutral.spec().power_up_color().to_hex(),
            "#808080A6"
        );
        assert_eq!(
            ProfileColor::Blue.spec().power_up_color().to_hex(),
            "#4691C3"
        );
    }

    #[test]
    fn site_toolbar_picks_ink_by_page_color() {
        assert_eq!(site_toolbar_roles(RgbaColor::WHITE), SITE_TOOLBAR_ON_LIGHT);
        assert_eq!(site_toolbar_roles(RgbaColor::BLACK), SITE_TOOLBAR_ON_DARK);
        assert_eq!(
            site_toolbar_roles(RgbaColor::hex(0x010409)),
            SITE_TOOLBAR_ON_DARK
        );
    }

    fn over(ink: RgbaColor, site: u32) -> String {
        ink.over(RgbaColor::hex(site)).to_hex_rgb()
    }

    #[test]
    fn a_tinted_site_takes_ink_of_its_own_hue_as_dia_draws_it() {
        let lavender = site_toolbar_roles(RgbaColor::hex(0xDDDDFA));
        assert_eq!(over(lavender.text, 0xDDDDFA), "#4A4A81");
        assert_eq!(over(lavender.secondary, 0xDDDDFA), "#5F5F92");
        assert_eq!(lavender.icon, lavender.text);
        let github_body = site_toolbar_roles(RgbaColor::hex(0x0D1117));
        assert_eq!(github_body.text.with_alpha(1.0).to_hex_rgb(), "#C5CFDE");
        assert_eq!(over(github_body.text, 0x0D1117), "#8D96A2");
    }

    #[test]
    fn mid_tones_take_light_ink_up_to_dia_s_luminance_line() {
        assert!(site_toolbar_is_dark(RgbaColor::hex(0xFF9800)));
        assert!(site_toolbar_is_dark(RgbaColor::hex(0x808080)));
        assert!(site_toolbar_is_dark(RgbaColor::hex(0xC4C4C4)));
        assert!(!site_toolbar_is_dark(RgbaColor::hex(0xC8C8C8)));
        assert!(!site_toolbar_is_dark(RgbaColor::hex(0xFFEB3B)));
        assert!(!site_toolbar_is_dark(RgbaColor::hex(0xDDDDFA)));
    }

    #[test]
    fn shadows_follow_the_panel_share() {
        assert!((shadow::DIALOG.opacity(false) - 0.18).abs() < 1e-6);
        assert_eq!(concentric(12.0, 6.0), 6.0);
        assert_eq!(concentric(4.0, 6.0), 0.0);
    }
}
