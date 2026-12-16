use ardia_theme::favicon_lift::{
    CHIP_BELOW_CONTRAST, CHIP_CONTRAST, DISTINCT_CHROMA, FADED_FAVICON_CONTRAST, HUE_CUE_CHROMA,
    shown_chroma_distance, shown_favicon_contrast,
};
use ardia_theme::{FaviconLift, FaviconTone, IconPixels, RgbaColor, favicon_lift, favicon_tone};

const SLEEPING: f32 = 0.45;

fn transparent_glyph(rgb: u32) -> FaviconTone {
    let ink = RgbaColor::hex(rgb).to_u8();
    let rgba: Vec<_> = (0..64)
        .flat_map(|i| if i % 8 < 4 { ink } else { [0; 4] })
        .collect();
    favicon_tone(IconPixels {
        width: 8,
        height: 8,
        rgba: &rgba,
    })
    .unwrap()
}

fn legible(glyph: FaviconTone, surfaces: &[RgbaColor], lift: FaviconLift, opacity: f32) -> bool {
    let contrast = shown_favicon_contrast(glyph, surfaces, lift.chip, opacity);
    match lift.chip {
        Some(_) => contrast >= FADED_FAVICON_CONTRAST - 0.05,
        None => {
            let cue = shown_chroma_distance(glyph, surfaces, opacity);
            contrast >= FADED_FAVICON_CONTRAST
                || (cue >= HUE_CUE_CHROMA - 0.005 && cue >= kept_hue_cue(glyph, surfaces) - 0.005)
        }
    }
}

fn kept_hue_cue(glyph: FaviconTone, surfaces: &[RgbaColor]) -> f32 {
    DISTINCT_CHROMA.min(shown_chroma_distance(glyph, surfaces, 1.0))
}

#[test]
fn colourful_transparent_favicons_never_take_a_backing_and_fade_only_while_their_hue_shows() {
    for rgb in [0x00A1D6, 0x2D6DA3] {
        let glyph = transparent_glyph(rgb);
        for sidebar in [[0xE9E9EB, 0xF2F2F4], [0x1E1E1E, 0x262626]] {
            let surfaces = sidebar.map(RgbaColor::hex);
            assert_eq!(
                favicon_lift(glyph, &surfaces, SLEEPING),
                FaviconLift::faded(SLEEPING),
                "{rgb:06x} on {sidebar:x?}"
            );
        }
        for sidebar in [[0x547878, 0x648086], [0x779983, 0x9ABCB5]] {
            let surfaces = sidebar.map(RgbaColor::hex);
            let lift = favicon_lift(glyph, &surfaces, SLEEPING);
            assert_eq!(lift.chip, None, "{rgb:06x} on {sidebar:x?}");
            assert!(lift.faded_opacity >= SLEEPING);
            let cue = shown_chroma_distance(glyph, &surfaces, lift.faded_opacity);
            assert!(
                lift.faded_opacity == SLEEPING
                    || (cue - kept_hue_cue(glyph, &surfaces)).abs() < 0.005,
                "{rgb:06x} on {sidebar:x?}: hue cue {cue:.3} at {}",
                lift.faded_opacity
            );
        }
    }
}

#[test]
fn low_contrast_monochrome_glyphs_keep_a_soft_lift() {
    for (rgb, sidebar) in [
        (0x111111, [0x1E1E1E, 0x262626]),
        (0xEEEEEE, [0xE9E9EB, 0xF2F2F4]),
        (0x505050, [0x547878, 0x648086]),
        (0x858585, [0x547878, 0x9ABCB5]),
    ] {
        let glyph = transparent_glyph(rgb);
        let surfaces = sidebar.map(RgbaColor::hex);
        let lift = favicon_lift(glyph, &surfaces, SLEEPING);
        let chip = lift.chip.expect("low-contrast glyph needs a backing");
        assert!(
            chip.opaque() != RgbaColor::BLACK || chip.a <= 0.6,
            "{chip:?}"
        );
        let contrast = |opacity| shown_favicon_contrast(glyph, &surfaces, lift.chip, opacity);
        assert!(contrast(1.0) >= CHIP_CONTRAST, "{rgb:06x} on {sidebar:x?}");
        assert!(contrast(lift.faded_opacity) >= FADED_FAVICON_CONTRAST);
    }
}

const WHATSAPP_INKS: [u32; 4] = [0x25D366, 0x00A884, 0x128C7E, 0x4FAA63];

const COLOURED_SIDEBARS: [[u32; 2]; 6] = [
    [0x54A774, 0x54A774],
    [0x658B8D, 0x658B8D],
    [0x2FA866, 0x3CB874],
    [0x0F5A3A, 0x13704A],
    [0x1B4F8A, 0x2563A8],
    [0x547878, 0x648086],
];

#[test]
fn whatsapp_green_stays_legible_loaded_and_unloaded_on_green_and_blue_sidebars() {
    let mut lifted = 0;
    for rgb in WHATSAPP_INKS {
        let glyph = transparent_glyph(rgb);
        for sidebar in COLOURED_SIDEBARS {
            let surfaces = sidebar.map(RgbaColor::hex);
            if shown_favicon_contrast(glyph, &surfaces, None, 1.0) >= CHIP_BELOW_CONTRAST {
                continue;
            }
            lifted += 1;
            let lift = favicon_lift(glyph, &surfaces, SLEEPING);
            for (state, opacity) in [("loaded", 1.0), ("unloaded", lift.faded_opacity)] {
                assert!(
                    legible(glyph, &surfaces, lift, opacity),
                    "{rgb:06x} on {sidebar:x?} {state}: {lift:?}, {:.2}:1, hue cue {:.3}",
                    shown_favicon_contrast(glyph, &surfaces, lift.chip, opacity),
                    shown_chroma_distance(glyph, &surfaces, opacity),
                );
            }
            if lift.chip.is_some() {
                assert!(
                    lift.faded_opacity < 1.0,
                    "{rgb:06x} on {sidebar:x?} still fades"
                );
            }
        }
    }
    assert!(
        lifted >= 12,
        "only {lifted} low-contrast pairs were exercised"
    );
}

#[test]
fn whatsapp_green_on_a_green_sidebar_takes_a_backing_again() {
    for (rgb, sidebar) in [
        (0x00A884, [0x54A774, 0x54A774]),
        (0x4FAA63, [0x54A774, 0x54A774]),
        (0x00A884, [0x2FA866, 0x3CB874]),
        (0x128C7E, [0x547878, 0x648086]),
    ] {
        let glyph = transparent_glyph(rgb);
        let surfaces = sidebar.map(RgbaColor::hex);
        let lift = favicon_lift(glyph, &surfaces, SLEEPING);
        assert!(lift.chip.is_some(), "{rgb:06x} on {sidebar:x?}: {lift:?}");
        assert!(
            shown_favicon_contrast(glyph, &surfaces, lift.chip, lift.faded_opacity)
                >= FADED_FAVICON_CONTRAST - 0.05
        );
    }
}

#[test]
fn whatsapp_green_reads_on_selected_rows() {
    for pill in [0xFFFFFF, 0x141617] {
        let surfaces = [RgbaColor::hex(pill); 2];
        for rgb in WHATSAPP_INKS {
            let glyph = transparent_glyph(rgb);
            let lift = favicon_lift(glyph, &surfaces, SLEEPING);
            assert!(
                legible(glyph, &surfaces, lift, 1.0),
                "{rgb:06x} on {pill:06x}: {lift:?}"
            );
        }
    }
}
