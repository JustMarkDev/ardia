use std::time::{Duration, Instant};

use super::*;

const RETINA: f32 = 2.0;
const DISPLAY_LEVELS: f32 = 255.0;
const RAY_FRAMES: [u32; 5] = [12, 24, 36, 60, 96];
const RAYS_AT_LEAST: f32 = 0.02;
const MISS_OF_RAYS_AT_MOST: f32 = 0.25;
const DISPLAY_TICK: Duration = Duration::from_micros(16_667);
const TICKS: u32 = 1_000;
const HALF_FLOAT_STEP_SLACK: f32 = 0.15;
const RENDER_DEADLINE: Duration = Duration::from_secs(60);

fn request(key: &str) -> PowerUpRequest {
    PowerUpRequest {
        key: key.into(),
        page: [1200.0, 800.0],
        halo: [274.0, 330.0, 652.0, 112.0],
        palette: vec![[181.0 / 255.0, 85.0 / 255.0, 107.0 / 255.0, 1.0]],
        dark: true,
        corner_radius: 22.0,
        speed: 1.0,
        origin: 0.5,
    }
}

fn half_to_f32(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exponent = i32::from((bits >> 10) & 0x1f);
    let mantissa = f32::from(bits & 0x3ff);
    sign * match exponent {
        0 => mantissa * 2f32.powi(-24),
        31 => f32::INFINITY,
        _ => (1.0 + mantissa / 1024.0) * 2f32.powi(exponent - 15),
    }
}

struct Texels {
    width: usize,
    height: usize,
    premultiplied: Vec<[f32; 4]>,
}

fn shown(image: &gpui::RenderImage) -> Texels {
    let size = image.size(0);
    let (width, height) = (size.width.0 as usize, size.height.0 as usize);
    assert!(
        image.is_half_float(),
        "the page glow arrives in half floats"
    );
    let bytes = image.as_bytes(0).expect("the delivered pixels");
    let premultiplied = bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|px| {
            let channel = |i: usize| half_to_f32(u16::from_le_bytes([px[i], px[i + 1]]));
            let alpha = channel(6);
            [
                channel(0) * alpha,
                channel(2) * alpha,
                channel(4) * alpha,
                alpha,
            ]
        })
        .collect();
    Texels {
        width,
        height,
        premultiplied,
    }
}

fn through_core_animation(
    request: &PowerUpRequest,
    time: f32,
    drawable: objc2_metal::MTLPixelFormat,
    density: f32,
    grid: (usize, usize),
) -> Texels {
    let (width, height, pixels) =
        metal::page_through_core_animation(request, time, drawable, density)
            .expect("the page renders through the old app's steps");
    let (gw, gh) = grid;
    let fx = width / gw;
    let fy = height / gh;
    assert!(fx >= 1 && fy >= 1 && fx * gw == width && fy * gh == height);
    let mut premultiplied = vec![[0f32; 4]; gw * gh];
    for y in 0..height {
        for x in 0..width {
            let cell = &mut premultiplied[(y / fy) * gw + x / fx];
            for c in 0..4 {
                cell[c] += pixels[y * width + x][c] / (fx * fy) as f32;
            }
        }
    }
    Texels {
        width: gw,
        height: gh,
        premultiplied,
    }
}

fn old_app(request: &PowerUpRequest, time: f32, grid: (usize, usize)) -> Texels {
    through_core_animation(request, time, metal::OLD_DRAWABLE, RETINA, grid)
}

fn without_the_drawable(request: &PowerUpRequest, time: f32, grid: (usize, usize)) -> Texels {
    through_core_animation(
        request,
        time,
        objc2_metal::MTLPixelFormat::RGBA32Float,
        PAGE_SCALE,
        grid,
    )
}

fn rms_levels(a: &Texels, b: &Texels) -> f32 {
    assert_eq!((a.width, a.height), (b.width, b.height));
    let sum: f64 = a
        .premultiplied
        .iter()
        .zip(&b.premultiplied)
        .map(|(p, q)| (0..3).map(|c| f64::from(p[c] - q[c]).powi(2)).sum::<f64>() / 3.0)
        .sum();
    (sum / a.premultiplied.len() as f64).sqrt() as f32 * DISPLAY_LEVELS
}

fn compare(image: &gpui::RenderImage, time: f32) -> (f32, f32) {
    let request = request("rays");
    let ours = shown(image);
    let grid = (ours.width, ours.height);
    let old = old_app(&request, time, grid);
    let smooth = without_the_drawable(&request, time, grid);
    let rays = rms_levels(&old, &smooth);
    let miss = rms_levels(&ours, &old);
    eprintln!(
        "t={time:.3}: the old app's rays stand {rays:.4} levels RMS off a glow drawn without its 8-bit drawable; ours misses the old app by {miss:.4}"
    );
    (rays, miss)
}

#[test]
fn the_page_glow_carries_the_old_apps_rays() {
    for index in RAY_FRAMES {
        let time = shader_time(index);
        let image =
            metal::delivered_page_image(&request("rays"), time).expect("the page glow renders");
        let (rays, miss) = compare(&image, time);
        assert!(
            rays >= RAYS_AT_LEAST,
            "at {time}s the old app's 8-bit drawable leaves only {rays:.4} levels of rays: the reference lost them"
        );
        assert!(
            miss <= rays * MISS_OF_RAYS_AT_MOST,
            "at {time}s the glow misses the old app's rays by {miss:.4} levels RMS, against rays of {rays:.4}"
        );
    }
}

#[test]
fn the_halo_keeps_the_old_apps_eight_bit_alpha_steps() {
    let request = request("rays-halo");
    for time in [0.3f32, 0.4, 0.5] {
        let image = metal::delivered_halo_image(&request, time).expect("the halo renders");
        let texels = shown(&image);
        let lit = texels.premultiplied.iter().filter(|px| px[3] > 0.0).count();
        let off_step = texels
            .premultiplied
            .iter()
            .map(|px| {
                let steps = px[3] * DISPLAY_LEVELS;
                (steps - steps.round()).abs()
            })
            .fold(0f32, f32::max);
        eprintln!(
            "t={time}: {lit} halo texels lit, alpha at most {off_step:.4} of a step off the old app's 1/255 steps"
        );
        assert!(lit > 0, "at {time}s the halo drew nothing");
        assert!(
            off_step <= HALF_FLOAT_STEP_SLACK,
            "at {time}s a halo alpha sits {off_step:.4} of a step between the old app's 8-bit steps"
        );
    }
}

#[test]
fn the_rays_play_on_the_old_apps_sixtieths() {
    let _one = super::ONE_PLAYER.lock();
    let request = request("rays-timing");
    let start = Instant::now() + Duration::from_secs(1);
    let mut checked = Vec::new();
    for tick in 0..TICKS {
        let frame = super::frame_at(&request, start + DISPLAY_TICK * tick).expect("the intro runs");
        if let Some(page) = frame.page.as_ref() {
            let index = (frame.time / FRAME_SECONDS).round() as u32;
            if RAY_FRAMES.contains(&index) && !checked.contains(&index) {
                assert!(
                    (frame.time - shader_time(index)).abs() < 1e-6,
                    "frame {index} was drawn at {}s, off the old app's 1/60 s clock",
                    frame.time
                );
                let (rays, miss) = compare(page, frame.time);
                assert!(
                    miss <= rays * MISS_OF_RAYS_AT_MOST,
                    "frame {index} shown at display tick {tick} misses the old app's rays by {miss:.4} against {rays:.4}"
                );
                checked.push(index);
            }
        }
        if checked.len() == RAY_FRAMES.len() || frame.done {
            break;
        }
        assert!(
            platform::wait_for_next_frame(&request.key, Instant::now() + RENDER_DEADLINE),
            "the worker rendered no next frame within {RENDER_DEADLINE:?}"
        );
    }
    assert_eq!(
        checked, RAY_FRAMES,
        "the intro skipped ray frames the old app draws"
    );
}
