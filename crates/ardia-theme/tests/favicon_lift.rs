use ardia_theme::favicon_lift::{CHIP_CONTRAST, FADED_FAVICON_CONTRAST, shown_favicon_contrast};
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

#[test]
fn colourful_transparent_favicons_keep_their_background_and_fade() {
    for rgb in [0x00A1D6, 0x2D6DA3] {
        let glyph = transparent_glyph(rgb);
        for sidebar in [
            [0xE9E9EB, 0xF2F2F4],
            [0x1E1E1E, 0x262626],
            [0x547878, 0x648086],
            [0x779983, 0x9ABCB5],
        ] {
            let surfaces = sidebar.map(RgbaColor::hex);
            assert_eq!(
                favicon_lift(glyph, &surfaces, SLEEPING),
                FaviconLift::faded(SLEEPING),
                "{rgb:06x} on {sidebar:x?}"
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
