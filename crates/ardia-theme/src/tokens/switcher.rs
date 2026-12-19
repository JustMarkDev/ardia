use super::{ColorRoles, RgbaColor};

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
    pub veil: RgbaColor,
    pub focus_ring_glass_alpha: f32,
    pub active_shadow_alpha: f32,
    pub contact_shadow_alpha: f32,
    pub receded_shadow_alpha: f32,
    pub card_glint_alpha: f32,
    pub pill_fill: Glint,
    pub pill_rim_glass: SpecularRim,
    pub pill_rim_solid: SpecularRim,
}

pub const DARK: SwitcherRoles = SwitcherRoles {
    veil: super::SHADE.with_alpha(0.2),
    focus_ring_glass_alpha: 0.76,
    active_shadow_alpha: 0.32,
    contact_shadow_alpha: 0.22,
    receded_shadow_alpha: 0.24,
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
};

pub const LIGHT: SwitcherRoles = SwitcherRoles {
    veil: super::PREVIEW_HAZE_LIGHT.with_alpha(0.14),
    focus_ring_glass_alpha: 0.76,
    active_shadow_alpha: 0.18,
    contact_shadow_alpha: 0.11,
    receded_shadow_alpha: 0.11,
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
};

pub const fn switcher_roles(dark: bool) -> &'static SwitcherRoles {
    if dark { &DARK } else { &LIGHT }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeckColors {
    pub card_receded: RgbaColor,
    pub card_active: RgbaColor,
    pub card_edge_glass: RgbaColor,
    pub card_edge_solid: RgbaColor,
    pub shoulder_badge_fill: RgbaColor,
    pub shoulder_badge_edge: RgbaColor,
    pub page_dot: RgbaColor,
}

impl DeckColors {
    pub fn from_roles(colors: &ColorRoles) -> Self {
        let panel = colors.panel;
        let edge = colors.panel_border;
        Self {
            card_receded: colors.card.over(panel).with_alpha(0.95),
            card_active: colors.accent.with_alpha(0.06).over(panel).with_alpha(0.95),
            card_edge_glass: colors.popover_border,
            card_edge_solid: edge,
            shoulder_badge_fill: panel.with_alpha(if colors.dark { 0.8 } else { 0.87 }),
            shoulder_badge_edge: edge,
            page_dot: colors
                .text_primary
                .with_alpha(if colors.dark { 0.27 } else { 0.22 }),
        }
    }

    pub const fn card_edge(&self, glass: bool) -> RgbaColor {
        if glass {
            self.card_edge_glass
        } else {
            self.card_edge_solid
        }
    }
}

impl SwitcherRoles {
    pub const fn pill_rim(&self, glass: bool) -> SpecularRim {
        if glass {
            self.pill_rim_glass
        } else {
            self.pill_rim_solid
        }
    }
}
