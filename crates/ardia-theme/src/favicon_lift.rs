use crate::color::RgbaColor;
use crate::icon_theme::{IconPixels, downscaled};

pub const TONE_ALPHA: f32 = 0.5;
pub const TONE_SHARE: usize = 10;
pub const CHIP_BELOW_CONTRAST: f32 = 2.0;
pub const DISTINCT_CHROMA: f32 = 0.12;
pub const HUE_CUE_CHROMA: f32 = 0.07;
pub const COLOURFUL_INK_CHROMA: f32 = 0.10;
pub const CHIP_CONTRAST: f32 = 3.0;
pub const CHIP_MAX_ALPHA: f32 = 0.85;
const DARK_CHIP_MAX_ALPHA: f32 = 0.60;
pub const CHIP_ALPHA_STEP: f32 = 0.01;
pub const FADED_FAVICON_CONTRAST: f32 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaviconTone {
    pub deep: RgbaColor,
    pub bright: RgbaColor,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaviconLift {
    pub chip: Option<RgbaColor>,
    pub faded_opacity: f32,
}

impl FaviconLift {
    pub fn faded(fade: f32) -> FaviconLift {
        FaviconLift {
            chip: None,
            faded_opacity: fade,
        }
    }
}

pub fn favicon_tone(icon: IconPixels<'_>) -> Option<FaviconTone> {
    if !icon.valid() {
        return None;
    }
    let mut inked: Vec<(f32, RgbaColor)> = downscaled(&icon)
        .into_iter()
        .filter(|[_, _, _, a]| *a >= TONE_ALPHA)
        .map(|[r, g, b, a]| {
            let color = RgbaColor::new(r, g, b, a);
            (color.luminance(), color)
        })
        .collect();
    if inked.is_empty() {
        return None;
    }
    inked.sort_by(|a, b| a.0.total_cmp(&b.0));
    let at = |share: usize| inked[(inked.len() - 1) * share / TONE_SHARE].1;
    Some(FaviconTone {
        deep: at(1),
        bright: at(TONE_SHARE - 1),
    })
}

pub fn shown_favicon_contrast(
    tone: FaviconTone,
    surfaces: &[RgbaColor],
    chip: Option<RgbaColor>,
    opacity: f32,
) -> f32 {
    surfaces
        .iter()
        .map(|surface| {
            let ground = surface.opaque();
            let base = chip.map_or(ground, |chip| {
                chip.with_alpha(chip.a * opacity).over(ground)
            });
            let shown = |ink: RgbaColor| {
                ink.with_alpha(ink.a * opacity)
                    .over(base)
                    .contrast_ratio(base)
            };
            shown(tone.deep).max(shown(tone.bright))
        })
        .fold(f32::INFINITY, f32::min)
}

pub fn favicon_chroma_distance(tone: FaviconTone, surfaces: &[RgbaColor]) -> f32 {
    shown_chroma_distance(tone, surfaces, 1.0)
}

pub fn shown_chroma_distance(tone: FaviconTone, surfaces: &[RgbaColor], opacity: f32) -> f32 {
    surfaces
        .iter()
        .map(|surface| {
            let ground = surface.opaque().to_oklab();
            let apart = |ink: RgbaColor| {
                let ink = ink
                    .with_alpha(ink.a * opacity)
                    .over(surface.opaque())
                    .to_oklab();
                (ink.a - ground.a).hypot(ink.b - ground.b)
            };
            apart(tone.deep).max(apart(tone.bright))
        })
        .fold(f32::INFINITY, f32::min)
}

fn chip_toward(tone: FaviconTone, surfaces: &[RgbaColor], pole: RgbaColor) -> (f32, f32) {
    let max_alpha = if pole == RgbaColor::BLACK {
        DARK_CHIP_MAX_ALPHA
    } else {
        CHIP_MAX_ALPHA
    };
    let steps = (max_alpha / CHIP_ALPHA_STEP).round() as u32;
    let mut best = (max_alpha, 0.0);
    for step in 1..=steps {
        let alpha = step as f32 * CHIP_ALPHA_STEP;
        let contrast = shown_favicon_contrast(tone, surfaces, Some(pole.with_alpha(alpha)), 1.0);
        if contrast >= CHIP_CONTRAST {
            return (alpha, contrast);
        }
        if contrast > best.1 {
            best = (alpha, contrast);
        }
    }
    best
}

fn contrast_chip(tone: FaviconTone, surfaces: &[RgbaColor], bare: f32) -> Option<RgbaColor> {
    let (light, light_contrast) = chip_toward(tone, surfaces, RgbaColor::WHITE);
    let (dark, dark_contrast) = chip_toward(tone, surfaces, RgbaColor::BLACK);
    let light_meets = light_contrast >= CHIP_CONTRAST;
    let dark_meets = dark_contrast >= CHIP_CONTRAST;
    let chip = match (light_meets, dark_meets) {
        (true, true) if dark < light => RgbaColor::BLACK.with_alpha(dark),
        (true, _) => RgbaColor::WHITE.with_alpha(light),
        (false, true) => RgbaColor::BLACK.with_alpha(dark),
        (false, false) if dark_contrast > light_contrast => RgbaColor::BLACK.with_alpha(dark),
        (false, false) => RgbaColor::WHITE.with_alpha(light),
    };
    (shown_favicon_contrast(tone, surfaces, Some(chip), 1.0) > bare).then_some(chip)
}

fn faded_opacity(
    tone: FaviconTone,
    surfaces: &[RgbaColor],
    chip: Option<RgbaColor>,
    fade: f32,
) -> f32 {
    let contrast = |opacity| shown_favicon_contrast(tone, surfaces, chip, opacity);
    let target = FADED_FAVICON_CONTRAST.min(contrast(1.0));
    lowest_opacity_meeting(fade, |opacity| contrast(opacity) >= target)
}

fn hue_cue_opacity(tone: FaviconTone, surfaces: &[RgbaColor], fade: f32) -> f32 {
    let cue = |opacity| shown_chroma_distance(tone, surfaces, opacity);
    let target = DISTINCT_CHROMA.min(cue(1.0));
    lowest_opacity_meeting(fade, |opacity| cue(opacity) >= target)
}

fn lowest_opacity_meeting(fade: f32, meets: impl Fn(f32) -> bool) -> f32 {
    let fade = fade.clamp(0.0, 1.0);
    if meets(fade) {
        return fade;
    }
    let (mut low, mut high) = (fade, 1.0);
    for _ in 0..10 {
        let mid = (low + high) / 2.0;
        if meets(mid) {
            high = mid;
        } else {
            low = mid;
        }
    }
    high
}

pub fn favicon_lift(tone: FaviconTone, surfaces: &[RgbaColor], fade: f32) -> FaviconLift {
    if surfaces.is_empty() {
        return FaviconLift::faded(fade);
    }
    let bare = shown_favicon_contrast(tone, surfaces, None, 1.0);
    let colourful = |ink: RgbaColor| {
        let lab = ink.to_oklab();
        lab.a.hypot(lab.b) >= COLOURFUL_INK_CHROMA
    };
    if bare >= CHIP_BELOW_CONTRAST {
        return FaviconLift::faded(fade);
    }
    let apart = favicon_chroma_distance(tone, surfaces);
    if apart >= DISTINCT_CHROMA
        || (apart >= HUE_CUE_CHROMA && (colourful(tone.deep) || colourful(tone.bright)))
    {
        return FaviconLift {
            chip: None,
            faded_opacity: hue_cue_opacity(tone, surfaces, fade),
        };
    }
    let chip = contrast_chip(tone, surfaces, bare);
    FaviconLift {
        chip,
        faded_opacity: faded_opacity(tone, surfaces, chip, fade),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLEEPING: f32 = 0.45;

    fn tone(deep: u32, bright: u32) -> FaviconTone {
        FaviconTone {
            deep: RgbaColor::hex(deep),
            bright: RgbaColor::hex(bright),
        }
    }

    fn flat(color: u32) -> FaviconTone {
        tone(color, color)
    }

    fn dark_sidebar() -> [RgbaColor; 2] {
        [RgbaColor::hex(0x1E1E1E), RgbaColor::hex(0x262626)]
    }

    fn green_sidebar() -> [RgbaColor; 2] {
        [RgbaColor::hex(0x0F5A3A), RgbaColor::hex(0x13704A)]
    }

    fn light_sidebar() -> [RgbaColor; 2] {
        [RgbaColor::hex(0xE9E9EB), RgbaColor::hex(0xF2F2F4)]
    }

    #[test]
    fn the_old_fade_left_low_contrast_favicons_nearly_invisible() {
        for (sidebar, icon) in [
            (dark_sidebar(), flat(0x0C0C0E)),
            (dark_sidebar(), flat(0x075E54)),
            (green_sidebar(), flat(0x075E54)),
        ] {
            let faded = shown_favicon_contrast(icon, &sidebar, None, SLEEPING);
            assert!(
                faded < FADED_FAVICON_CONTRAST,
                "{icon:?} on {sidebar:?} faded to {faded:.2}:1"
            );
        }
    }

    #[test]
    fn low_contrast_favicons_get_a_chip_and_stay_legible_loaded_and_unloaded() {
        for (sidebar, icon) in [
            (dark_sidebar(), flat(0x0C0C0E)),
            (dark_sidebar(), flat(0x075E54)),
            (green_sidebar(), flat(0x075E54)),
            (green_sidebar(), flat(0x0F5A3A)),
        ] {
            let lift = favicon_lift(icon, &sidebar, SLEEPING);
            let chip = lift.chip.expect("a chip lifts a favicon that blends in");
            assert!(chip.a <= CHIP_MAX_ALPHA);
            let loaded = shown_favicon_contrast(icon, &sidebar, Some(chip), 1.0);
            let unloaded = shown_favicon_contrast(icon, &sidebar, Some(chip), lift.faded_opacity);
            assert!(
                loaded >= CHIP_CONTRAST - 0.05,
                "{icon:?} on {sidebar:?}: {loaded:.2}:1 loaded"
            );
            assert!(
                unloaded >= FADED_FAVICON_CONTRAST - 0.05,
                "{icon:?} on {sidebar:?}: {unloaded:.2}:1 unloaded"
            );
            assert!(lift.faded_opacity < 1.0, "the unloaded favicon still fades");
        }
    }

    #[test]
    fn dark_favicons_on_dark_sidebars_take_a_light_chip() {
        let lift = favicon_lift(flat(0x0C0C0E), &dark_sidebar(), SLEEPING);
        let chip = lift.chip.unwrap();
        assert_eq!((chip.r, chip.g, chip.b), (1.0, 1.0, 1.0));
        assert!(chip.a < 0.5, "the chip stays a soft lift, got {}", chip.a);
    }

    #[test]
    fn colourful_and_light_favicons_keep_their_look_and_their_fade() {
        let youtube = tone(0xFF0000, 0xFFFFFF);
        let whatsapp = tone(0x25D366, 0xFFFFFF);
        for (sidebar, icon) in [
            (dark_sidebar(), youtube),
            (dark_sidebar(), whatsapp),
            (dark_sidebar(), flat(0xF2F2F2)),
            (dark_sidebar(), flat(0x0061FF)),
            (dark_sidebar(), flat(0xFF0000)),
            (dark_sidebar(), flat(0x6A6A6A)),
            (green_sidebar(), youtube),
            (green_sidebar(), flat(0x25D366)),
            (light_sidebar(), youtube),
            (light_sidebar(), flat(0x0C0C0E)),
            (light_sidebar(), tone(0x1A73E8, 0xFBBC04)),
        ] {
            assert_eq!(
                favicon_lift(icon, &sidebar, SLEEPING),
                FaviconLift::faded(SLEEPING),
                "{icon:?} on {sidebar:?}"
            );
        }
    }

    #[test]
    fn a_favicon_set_apart_by_hue_keeps_the_stock_fade_and_no_chip() {
        let teal = [RgbaColor::hex(0x2E9E7C), RgbaColor::hex(0x3A8FA0)];
        let red = flat(0xF0281E);
        assert!(shown_favicon_contrast(red, &teal, None, 1.0) < CHIP_BELOW_CONTRAST);
        assert!(favicon_chroma_distance(red, &teal) >= DISTINCT_CHROMA);
        assert_eq!(
            favicon_lift(red, &teal, SLEEPING),
            FaviconLift::faded(SLEEPING)
        );
    }

    #[test]
    fn a_lifted_fade_rises_only_as_far_as_the_contrast_floor() {
        for (sidebar, icon) in [
            (dark_sidebar(), flat(0x0C0C0E)),
            (dark_sidebar(), flat(0x075E54)),
            (green_sidebar(), flat(0x075E54)),
        ] {
            let lift = favicon_lift(icon, &sidebar, SLEEPING);
            let shown = shown_favicon_contrast(icon, &sidebar, lift.chip, lift.faded_opacity);
            assert!(lift.faded_opacity >= SLEEPING && lift.faded_opacity < 1.0);
            assert!(
                lift.faded_opacity == SLEEPING || (shown - FADED_FAVICON_CONTRAST).abs() < 0.05,
                "{icon:?} on {sidebar:?}: {shown:.2}:1 at {}",
                lift.faded_opacity
            );
        }
    }

    fn tile_with_mark(tile: [u8; 4], mark: [u8; 4], marked: usize) -> FaviconTone {
        let side = 10;
        let rgba: Vec<u8> = (0..side * side)
            .flat_map(|n| if n < marked { mark } else { tile })
            .collect();
        favicon_tone(IconPixels {
            width: side,
            height: side,
            rgba: &rgba,
        })
        .unwrap()
    }

    #[test]
    fn a_dark_app_tile_with_a_light_mark_keeps_its_look_on_a_dark_sidebar() {
        let tile = tile_with_mark([0, 0, 0, 255], [255, 255, 255, 255], 15);
        assert_eq!(
            favicon_lift(tile, &dark_sidebar(), SLEEPING).chip,
            None,
            "the white mark already stands out"
        );
        let bare = tile_with_mark([0, 0, 0, 255], [255, 255, 255, 255], 0);
        assert!(favicon_lift(bare, &dark_sidebar(), SLEEPING).chip.is_some());
    }

    fn flat_icon(ink: [u8; 4]) -> FaviconTone {
        let rgba: Vec<u8> = (0..64).flat_map(|_| ink).collect();
        favicon_tone(IconPixels {
            width: 8,
            height: 8,
            rgba: &rgba,
        })
        .unwrap()
    }

    #[test]
    fn half_transparent_ink_reaches_both_targets_and_solid_ink_is_unchanged() {
        let sidebar = dark_sidebar();
        for ink in [[12, 12, 14, 128], [12, 12, 14, 255]] {
            let tone = flat_icon(ink);
            assert!((tone.deep.a - f32::from(ink[3]) / 255.0).abs() < 1e-3);
            let lift = favicon_lift(tone, &sidebar, SLEEPING);
            let chip = lift.chip.expect("dark ink on a dark sidebar takes a chip");
            let loaded = shown_favicon_contrast(tone, &sidebar, Some(chip), 1.0);
            let unloaded = shown_favicon_contrast(tone, &sidebar, Some(chip), lift.faded_opacity);
            assert!(loaded >= CHIP_CONTRAST, "{ink:?}: {loaded:.3}:1 loaded");
            assert!(
                unloaded >= FADED_FAVICON_CONTRAST - 0.01,
                "{ink:?}: {unloaded:.3}:1 unloaded"
            );
        }
        let solid = flat_icon([12, 12, 14, 255]);
        assert_eq!(solid, flat(0x0C0C0E));
    }

    #[test]
    fn the_surface_behind_the_icon_decides_its_chip() {
        let icon = flat(0x303030);
        let sidebar = [RgbaColor::hex(0x606060); 2];
        let pill = [crate::tokens::selected_pill(true).0; 2];
        assert_eq!(favicon_lift(icon, &sidebar, SLEEPING).chip, None);
        let lift = favicon_lift(icon, &pill, SLEEPING);
        let chip = lift
            .chip
            .expect("the dark pill needs a chip under a dark icon");
        assert!(shown_favicon_contrast(icon, &pill, Some(chip), 1.0) >= CHIP_CONTRAST);
    }

    #[test]
    fn tones_come_from_the_inked_pixels_only() {
        let side = 8;
        let rgba: Vec<u8> = (0..side * side)
            .flat_map(|n| {
                if n % 2 == 0 {
                    [7, 94, 84, 255]
                } else {
                    [255, 255, 255, 0]
                }
            })
            .collect();
        let tone = favicon_tone(IconPixels {
            width: side,
            height: side,
            rgba: &rgba,
        })
        .unwrap();
        assert_eq!(tone.deep.to_u8(), [7, 94, 84, 255]);
        assert_eq!(tone.bright.to_u8(), [7, 94, 84, 255]);
        assert_eq!(
            favicon_tone(IconPixels {
                width: 2,
                height: 2,
                rgba: &[0; 16],
            }),
            None
        );
    }
}
