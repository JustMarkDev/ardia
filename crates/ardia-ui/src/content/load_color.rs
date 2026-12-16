use crate::content::load_fill::GLOW;
use gpui::Hsla;

pub const GLOW_CONTRAST_ON_DARK: f32 = 7.0;
pub const LIFT_STEP: f32 = 0.01;

fn theme_rgba(color: Hsla) -> ardia_theme::RgbaColor {
    let rgb = color.to_rgb();
    ardia_theme::RgbaColor::new(rgb.r, rgb.g, rgb.b, rgb.a)
}

fn opaque(color: Hsla) -> Hsla {
    Hsla { a: 1.0, ..color }
}

pub fn glow_contrast(color: Hsla, backdrop: Hsla) -> f32 {
    let ground = theme_rgba(opaque(backdrop));
    let peak = GLOW.last().map_or(1.0, |stop| stop.1);
    theme_rgba(color.opacity(peak))
        .over(ground)
        .contrast_ratio(ground)
}

pub fn legible_on(color: Hsla, backdrop: Hsla) -> Hsla {
    if theme_rgba(opaque(backdrop)).is_light() {
        return color;
    }
    let mut lifted = color;
    while lifted.l < 1.0 && glow_contrast(lifted, backdrop) < GLOW_CONTRAST_ON_DARK {
        lifted.l = (lifted.l + LIFT_STEP).min(1.0);
    }
    lifted
}

pub fn legible_on_known(color: Hsla, backdrop: Option<Hsla>) -> Hsla {
    backdrop.map_or(color, |backdrop| legible_on(color, backdrop))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn swatch(color: ardia_theme::ProfileColor) -> Hsla {
        crate::primitives::theme_bridge::hsla(color.spec().swatch)
    }

    fn ground(hex: u32) -> Hsla {
        crate::primitives::theme_bridge::hsla(ardia_theme::RgbaColor::hex(hex))
    }

    #[test]
    fn the_glow_lifts_until_it_reads_on_dark_grounds_and_keeps_its_hue() {
        let plum = swatch(ardia_theme::ProfileColor::Plum);
        let dark_site = ground(0x121212);
        assert!(glow_contrast(plum, dark_site) < GLOW_CONTRAST_ON_DARK);
        let lifted = legible_on(plum, dark_site);
        assert!(glow_contrast(lifted, dark_site) >= GLOW_CONTRAST_ON_DARK);
        assert!((lifted.h - plum.h).abs() < 1e-4);
        assert!((lifted.s - plum.s).abs() < 1e-4);
        assert!(lifted.l > plum.l);
        for color in ardia_theme::ProfileColor::ALL {
            for hex in [0x000000, 0x121212, 0x1E1E1E, 0x202124, 0x2B2D31, 0x3A1F4D] {
                let dark = ground(hex);
                assert!(
                    glow_contrast(legible_on(swatch(color), dark), dark) >= GLOW_CONTRAST_ON_DARK,
                    "{color:?} on {hex:06X}"
                );
            }
        }
    }

    #[test]
    fn a_translucent_ground_is_judged_as_its_opaque_colour() {
        let plum = swatch(ardia_theme::ProfileColor::Plum);
        let dark = ground(0x121212);
        let half = dark.opacity(0.5);
        assert_eq!(glow_contrast(plum, half), glow_contrast(plum, dark));
        assert_eq!(legible_on(plum, half), legible_on(plum, dark));
    }

    #[test]
    fn mid_grey_grounds_lift_to_the_brightest_ink_the_glow_can_carry() {
        let plum = swatch(ardia_theme::ProfileColor::Plum);
        let mid = ground(0x707070);
        let lifted = legible_on(plum, mid);
        assert_eq!(lifted.l, 1.0);
        assert!(glow_contrast(lifted, mid) > glow_contrast(plum, mid));
        let dark_ink = Hsla { l: 0.0, ..plum };
        assert!(glow_contrast(lifted, mid) >= glow_contrast(dark_ink, mid));
    }

    #[test]
    fn an_unknown_ground_keeps_the_profile_colour_and_a_known_dark_one_lifts_it() {
        let plum = swatch(ardia_theme::ProfileColor::Plum);
        assert_eq!(legible_on_known(plum, None), plum);
        let dark = ground(0x121212);
        assert_eq!(legible_on_known(plum, Some(dark)), legible_on(plum, dark));
        assert!(legible_on_known(plum, Some(dark)).l > plum.l);
    }

    #[test]
    fn light_grounds_keep_the_profile_colour() {
        for color in ardia_theme::ProfileColor::ALL {
            for hex in [0xFFFFFF, 0xF5F5F7, 0xE8E3DD] {
                assert_eq!(legible_on(swatch(color), ground(hex)), swatch(color));
            }
        }
    }
}
