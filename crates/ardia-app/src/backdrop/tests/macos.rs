use crate::backdrop::{continuous_distance, tests::render_backdrop};
use ardia_ui::host::PinnedBackdrop;
use image::{Rgba, RgbaImage};

#[test]
fn the_tile_corner_leaves_its_edge_earlier_than_a_circle_and_meets_it_on_the_diagonal() {
    let distance = |x: f32, y: f32| continuous_distance(x, y, 100.0, 100.0, 20.0);
    assert!(distance(25.0, 0.0) > 0.0);
    let on_a_circle = 20.0 * (1.0 - std::f32::consts::FRAC_1_SQRT_2);
    assert!(distance(on_a_circle, on_a_circle).abs() < 0.1);
    assert!(distance(50.0, 0.0).abs() < 1e-3);
}

fn golden_fixtures() -> Vec<(RgbaImage, PinnedBackdrop)> {
    let mut ramp = RgbaImage::new(48, 48);
    for (x, y, pixel) in ramp.enumerate_pixels_mut() {
        *pixel = Rgba([(x * 5) as u8, (y * 5) as u8, 200, 255]);
    }
    let mut checks = RgbaImage::new(40, 32);
    for (x, y, pixel) in checks.enumerate_pixels_mut() {
        *pixel = if (x / 8 + y / 8) % 2 == 0 {
            Rgba([255, 20, 0, 255])
        } else {
            Rgba([0, 60, 255, (128 + x * 3) as u8])
        };
    }
    let mut cases = Vec::new();
    for icon in [ramp, checks] {
        for (dark, glass, stroke) in [
            (true, false, 3.0),
            (false, false, 3.0),
            (true, true, 2.0),
            (false, true, 2.0),
        ] {
            cases.push((
                icon.clone(),
                PinnedBackdrop {
                    width: 61.5,
                    height: 40.0,
                    radius: 10.0,
                    stroke,
                    dark,
                    glass,
                    scale: 2.0,
                },
            ));
        }
    }
    cases
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[test]
fn composing_from_the_kept_blur_draws_the_recorded_tiles() {
    let drawn: Vec<u64> = golden_fixtures()
        .iter()
        .map(|(icon, look)| fnv(render_backdrop(icon, look).unwrap().as_raw()))
        .collect();
    assert_eq!(
        drawn,
        [
            13763431281470598227,
            7458141052170493745,
            11895471504646466781,
            11895471504646466781,
            3542994169137003524,
            14757857886036949680,
            8553953546330108472,
            8553953546330108472,
        ]
    );
}
