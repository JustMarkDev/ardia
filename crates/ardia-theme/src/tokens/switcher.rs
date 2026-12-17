use super::RgbaColor;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glint {
    pub rest: f32,
    pub peak: f32,
}

impl Glint {
    pub const fn steady(alpha: f32) -> Self {
        Self {
            rest: alpha,
            peak: 0.0,
        }
    }

    pub fn at(&self, glint: f32) -> f32 {
        self.rest + self.peak * glint
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpecularRim {
    pub top: Glint,
    pub bottom: Glint,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwitcherRoles {
    pub card_receded: RgbaColor,
    pub card_active: RgbaColor,
    pub card_edge_glass: RgbaColor,
    pub card_edge_solid: RgbaColor,
    pub shoulder_badge_fill: RgbaColor,
    pub shoulder_badge_edge: RgbaColor,
    pub page_dot: RgbaColor,
    pub veil: RgbaColor,
    pub focus_ring_glass_alpha: f32,
    pub active_shadow_alpha: f32,
    pub contact_shadow_alpha: f32,
    pub receded_shadow_alpha: f32,
    pub glass_plate_alpha: f32,
    pub card_sheen_alpha: f32,
    pub card_glint_alpha: f32,
    pub pill_fill: Glint,
    pub pill_rim_glass: SpecularRim,
    pub pill_rim_solid: SpecularRim,
    pub lens_fill: Glint,
    pub lens_rim_glass: SpecularRim,
    pub lens_glint_alpha: f32,
    pub lens_accent_rim_alpha: f32,
}

pub const DARK: SwitcherRoles = SwitcherRoles {
    card_receded: RgbaColor::hexa(0x1A1B_20F2),
    card_active: RgbaColor::hexa(0x191A_20F2),
    card_edge_glass: RgbaColor::hexa(0xFFFF_FF12),
    card_edge_solid: RgbaColor::hexa(0xFFFF_FF22),
    shoulder_badge_fill: RgbaColor::hexa(0x1616_1ACC),
    shoulder_badge_edge: RgbaColor::hexa(0xFFFF_FF24),
    page_dot: RgbaColor::hexa(0xFFFF_FF44),
    veil: super::SHADE.with_alpha(0.2),
    focus_ring_glass_alpha: 0.76,
    active_shadow_alpha: 0.32,
    contact_shadow_alpha: 0.22,
    receded_shadow_alpha: 0.24,
    glass_plate_alpha: 0.32,
    card_sheen_alpha: 0.06,
    card_glint_alpha: 0.18,
    pill_fill: Glint {
        rest: 0.08,
        peak: 0.03,
    },
    pill_rim_glass: SpecularRim {
        top: Glint {
            rest: 0.10,
            peak: 0.06,
        },
        bottom: Glint::steady(0.04),
    },
    pill_rim_solid: SpecularRim {
        top: Glint {
            rest: 0.24,
            peak: 0.14,
        },
        bottom: Glint::steady(0.10),
    },
    lens_fill: Glint {
        rest: 0.08,
        peak: 0.03,
    },
    lens_rim_glass: SpecularRim {
        top: Glint {
            rest: 0.12,
            peak: 0.08,
        },
        bottom: Glint::steady(0.04),
    },
    lens_glint_alpha: 0.08,
    lens_accent_rim_alpha: 0.34,
};

pub const LIGHT: SwitcherRoles = SwitcherRoles {
    card_receded: RgbaColor::hexa(0xF5F6_FAF2),
    card_active: RgbaColor::hexa(0xF7F8_FCF2),
    card_edge_glass: RgbaColor::hexa(0x0000_0010),
    card_edge_solid: RgbaColor::hexa(0x0000_0016),
    shoulder_badge_fill: RgbaColor::hexa(0xFFFF_FFDE),
    shoulder_badge_edge: RgbaColor::hexa(0x0000_0018),
    page_dot: RgbaColor::hexa(0x0000_0038),
    veil: super::PREVIEW_HAZE_LIGHT.with_alpha(0.14),
    focus_ring_glass_alpha: 0.76,
    active_shadow_alpha: 0.18,
    contact_shadow_alpha: 0.11,
    receded_shadow_alpha: 0.11,
    glass_plate_alpha: 0.32,
    card_sheen_alpha: 0.24,
    card_glint_alpha: 0.18,
    pill_fill: Glint {
        rest: 0.54,
        peak: 0.08,
    },
    pill_rim_glass: SpecularRim {
        top: Glint {
            rest: 0.36,
            peak: 0.08,
        },
        bottom: Glint::steady(0.12),
    },
    pill_rim_solid: SpecularRim {
        top: Glint {
            rest: 0.80,
            peak: 0.10,
        },
        bottom: Glint::steady(0.30),
    },
    lens_fill: Glint {
        rest: 0.42,
        peak: 0.10,
    },
    lens_rim_glass: SpecularRim {
        top: Glint {
            rest: 0.38,
            peak: 0.10,
        },
        bottom: Glint::steady(0.14),
    },
    lens_glint_alpha: 0.24,
    lens_accent_rim_alpha: 0.28,
};

pub const fn switcher_roles(dark: bool) -> &'static SwitcherRoles {
    if dark { &DARK } else { &LIGHT }
}

impl SwitcherRoles {
    pub const fn card_edge(&self, glass: bool) -> RgbaColor {
        if glass {
            self.card_edge_glass
        } else {
            self.card_edge_solid
        }
    }

    pub const fn pill_rim(&self, glass: bool) -> SpecularRim {
        if glass {
            self.pill_rim_glass
        } else {
            self.pill_rim_solid
        }
    }
}
