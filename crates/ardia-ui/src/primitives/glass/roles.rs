use gpui::{GlassSurfaceStyle, Hsla};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlassRole {
    Control,
    Popover,
    Command,
    Sheet,
    Sidebar,
}

pub(crate) fn sheet_shell(corner: f32, base: Hsla) -> gpui::Div {
    super::liquid_glass_shell(corner, GlassRole::Sheet.tint(base))
}

impl GlassRole {
    pub const fn opacity(self) -> f32 {
        match self {
            Self::Control => 0.40,
            Self::Popover => 0.65,
            Self::Command => 0.70,
            Self::Sheet => 0.0,
            Self::Sidebar => 0.85,
        }
    }

    pub fn tint(self, base: Hsla) -> Hsla {
        Hsla {
            a: self.opacity(),
            ..base
        }
    }

    pub fn style(self, base: Hsla) -> GlassSurfaceStyle {
        GlassSurfaceStyle {
            tint: Some(self.tint(base)),
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheets_are_clear_glass_and_other_tints_keep_the_profile_hue_in_density_order() {
        let base = gpui::hsla(0.6, 0.4, 0.3, 1.);
        let mut previous = -1.;
        for role in [
            GlassRole::Sheet,
            GlassRole::Control,
            GlassRole::Popover,
            GlassRole::Command,
            GlassRole::Sidebar,
        ] {
            let tint = role.tint(base);
            assert_eq!(tint.h, base.h);
            assert_eq!(tint.s, base.s);
            assert_eq!(tint.l, base.l);
            assert!(tint.a > previous && tint.a < 1.);
            previous = tint.a;
        }
    }
}
