use crate::RgbaColor;
use crate::profile_theme::{Theme, ThemeFamily};

impl Theme {
    pub fn hue(&self) -> RgbaColor {
        self.backdrop.tint.color
    }

    pub fn power_up_hue(&self) -> RgbaColor {
        match (self.power_up_color, self.family) {
            (Some(color), _) => color,
            (None, ThemeFamily::Incognito) => self.roles.accent,
            (None, _) => self.hue(),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::profile_theme::{Theme, ThemeFamily};

    #[test]
    fn incognito_rings_and_pulses_stay_visible_against_its_grey_backdrop() {
        let incognito = Theme::preset(ThemeFamily::Incognito, true);
        assert_eq!(incognito.power_up_color, None);
        assert_eq!(incognito.power_up_hue(), incognito.roles.accent);
        assert_ne!(incognito.power_up_hue(), incognito.hue());
    }
}
