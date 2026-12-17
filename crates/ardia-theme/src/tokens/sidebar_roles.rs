use super::RgbaColor;

const fn white(a: f32) -> RgbaColor {
    RgbaColor::white(a)
}

const fn black(a: f32) -> RgbaColor {
    RgbaColor::black(a)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SidebarRoles {
    pub multi_selected: RgbaColor,
    pub multi_selected_stroke: RgbaColor,
    pub drag_border: RgbaColor,
    pub drag_silhouette: RgbaColor,
    pub drop_mark: RgbaColor,
    pub edge_glow: RgbaColor,
    pub folder_drop_fill: RgbaColor,
    pub split_drop_fill: RgbaColor,
    pub new_tab_label: RgbaColor,
    pub new_tab_icon: RgbaColor,
    pub badge: RgbaColor,
    pub quiet_wash: RgbaColor,
    pub quiet_hover: RgbaColor,
    pub quiet_pressed: RgbaColor,
    pub quiet_tile: RgbaColor,
    pub quiet_tile_live: RgbaColor,
    pub quiet_active_text: f32,
    pub quiet_text: f32,
    pub quiet_faint_text: f32,
}

pub const DARK: SidebarRoles = SidebarRoles {
    multi_selected: white(0.1),
    multi_selected_stroke: white(0.14),
    drag_border: white(0.33),
    drag_silhouette: super::DRAG_SILHOUETTE_DARK,
    drop_mark: white(0.93),
    edge_glow: white(0.105),
    folder_drop_fill: white(0.08),
    split_drop_fill: white(0.42),
    new_tab_label: RgbaColor::hexa(0xFFFF_FF8C),
    new_tab_icon: RgbaColor::hexa(0xFFFF_FF40),
    badge: white(0.9),
    quiet_wash: white(0.073),
    quiet_hover: white(0.045),
    quiet_pressed: white(0.1),
    quiet_tile: white(0.04),
    quiet_tile_live: white(0.112),
    quiet_active_text: 0.92,
    quiet_text: 0.53,
    quiet_faint_text: 0.24,
};

pub const LIGHT: SidebarRoles = SidebarRoles {
    multi_selected: black(0.1),
    multi_selected_stroke: black(0.08),
    drag_border: black(0.28),
    drag_silhouette: white(1.0),
    drop_mark: black(0.8),
    edge_glow: black(0.1),
    folder_drop_fill: black(0.05),
    split_drop_fill: black(0.08),
    new_tab_label: RgbaColor::hexa(0x0000_0080),
    new_tab_icon: RgbaColor::hexa(0x0000_0042),
    badge: black(0.75),
    quiet_wash: black(0.063),
    quiet_hover: black(0.035),
    quiet_pressed: black(0.09),
    quiet_tile: black(0.035),
    quiet_tile_live: black(0.1),
    quiet_active_text: 0.9,
    quiet_text: 0.45,
    quiet_faint_text: 0.2,
};

pub const DARK_HIGH_CONTRAST: SidebarRoles = SidebarRoles {
    new_tab_label: RgbaColor::hexa(0xFFFF_FFD1),
    new_tab_icon: RgbaColor::hexa(0xFFFF_FFB3),
    badge: white(1.0),
    ..DARK
};

pub const LIGHT_HIGH_CONTRAST: SidebarRoles = SidebarRoles {
    new_tab_label: RgbaColor::hexa(0x0000_00D1),
    new_tab_icon: RgbaColor::hexa(0x0000_00B3),
    badge: black(1.0),
    ..LIGHT
};

pub const fn sidebar_roles(dark: bool, high_contrast: bool) -> &'static SidebarRoles {
    match (dark, high_contrast) {
        (true, false) => &DARK,
        (true, true) => &DARK_HIGH_CONTRAST,
        (false, false) => &LIGHT,
        (false, true) => &LIGHT_HIGH_CONTRAST,
    }
}
