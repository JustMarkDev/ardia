use super::*;

const BACKGROUND: f32 = 0.30;
const DEEP_LEVELS: f32 = 4095.0;
const LOW_PASS_POINTS: usize = 64;
const FLAT_RUN_POINTS: usize = 32;
const ROWS: [usize; 3] = [400, 560, 700];
const OLD_APP_TIME: f32 = 0.6;
const OLD_APP_ROW_Y: usize = 560;
const OLD_APP_ROW: [f32; 24] = [
    0.0003, 0.0018, 0.0040, 0.0064, 0.0093, 0.0125, 0.0152, 0.0179, 0.0201, 0.0218, 0.0223, 0.0223,
    0.0223, 0.0223, 0.0223, 0.0218, 0.0198, 0.0176, 0.0152, 0.0123, 0.0093, 0.0064, 0.0037, 0.0018,
];
const OLD_APP_COLUMN_X: usize = 600;
const OLD_APP_COLUMN: [f32; 20] = [
    0.0247, 0.0225, 0.0223, 0.0223, 0.0223, 0.0223, 0.0223, 0.0223, 0.0223, 0.0223, 0.0223, 0.0223,
    0.0223, 0.0223, 0.0223, 0.0223, 0.0210, 0.0174, 0.0113, 0.0049,
];

fn request() -> PowerUpRequest {
    PowerUpRequest {
        key: "glow-pixels".into(),
        page: [1200.0, 800.0],
        halo: [274.0, 330.0, 652.0, 112.0],
        palette: vec![[0.565, 0.808, 0.004, 1.0]],
        dark: true,
        corner_radius: 22.0,
        speed: 1.0,
        origin: 0.5,
    }
}

struct Lifted {
    width: usize,
    height: usize,
    lift: Vec<f32>,
}

impl Lifted {
    fn magnified(
        texels: (usize, usize),
        page: [f32; 2],
        green_alpha: impl Fn(usize, usize) -> (f32, f32),
    ) -> Self {
        let (tw, th) = texels;
        let width = page[0] as usize;
        let height = page[1] as usize;
        let lift_at = |x: usize, y: usize| {
            let (g, a) = green_alpha(x, y);
            a * (g - BACKGROUND)
        };
        let mut lift = Vec::with_capacity(width * height);
        for y in 0..height {
            let fy = (y as f32 + 0.5) * th as f32 / page[1] - 0.5;
            let y0 = fy.floor().clamp(0.0, (th - 1) as f32) as usize;
            let y1 = (y0 + 1).min(th - 1);
            let ty = (fy - y0 as f32).clamp(0.0, 1.0);
            for x in 0..width {
                let fx = (x as f32 + 0.5) * tw as f32 / page[0] - 0.5;
                let x0 = fx.floor().clamp(0.0, (tw - 1) as f32) as usize;
                let x1 = (x0 + 1).min(tw - 1);
                let tx = (fx - x0 as f32).clamp(0.0, 1.0);
                let top = lift_at(x0, y0) * (1.0 - tx) + lift_at(x1, y0) * tx;
                let bottom = lift_at(x0, y1) * (1.0 - tx) + lift_at(x1, y1) * tx;
                lift.push(top * (1.0 - ty) + bottom * ty);
            }
        }
        Lifted {
            width,
            height,
            lift,
        }
    }

    fn at(&self, x: usize, y: usize) -> f32 {
        self.lift[y * self.width + x]
    }
}

struct Glow {
    page: Option<Arc<gpui::RenderImage>>,
    size: [f32; 2],
}

impl gpui::Render for Glow {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{ParentElement, Styled, StyledImage, px};
        gpui::div()
            .size_full()
            .bg(gpui::Rgba {
                r: BACKGROUND,
                g: BACKGROUND,
                b: BACKGROUND,
                a: 1.0,
            })
            .children(self.page.clone().map(|page| {
                gpui::img(page)
                    .absolute()
                    .left_0()
                    .top_0()
                    .w(px(self.size[0]))
                    .h(px(self.size[1]))
                    .object_fit(gpui::ObjectFit::Fill)
            }))
    }
}

fn window_green(
    cx: &mut gpui::HeadlessAppContext,
    page: Option<Arc<gpui::RenderImage>>,
    deep_color: bool,
) -> image::Rgba32FImage {
    use gpui::{AppContext, px};
    let size = request().page;
    let bounds = gpui::Bounds::new(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(size[0]), px(size[1])),
    );
    let handle = cx
        .update(|cx| {
            cx.open_window(
                gpui::WindowOptions {
                    window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                    focus: false,
                    show: false,
                    deep_color,
                    ..Default::default()
                },
                |_, cx| cx.new(|_| Glow { page, size }),
            )
        })
        .expect("a window opens");
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, _| window.refresh())
        .expect("the window is open");
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, _| {
        window.render_to_float_image(1.0)
    })
    .expect("the window is open")
    .expect("the window renders in float")
}

fn composited(time: f32, deep_color: bool) -> Lifted {
    let request = request();
    let page = metal::delivered_page_image(&request, time).expect("the page glow renders");
    let mut cx = gpui::HeadlessAppContext::with_platform(
        Arc::new(gpui::NoopTextSystem::new()),
        Arc::new(()),
        gpui_platform::current_headless_renderer,
    );
    let glow = window_green(&mut cx, Some(page), deep_color);
    let bare = window_green(&mut cx, None, deep_color);
    let width = request.page[0] as usize;
    let height = request.page[1] as usize;
    let scale = glow.width() as usize / width;
    assert!(scale >= 1 && glow.height() as usize == height * scale);
    let mut lift = Vec::with_capacity(width * height);
    for y in 0..height {
        for x in 0..width {
            let mut sum = 0.0;
            for dy in 0..scale {
                for dx in 0..scale {
                    let at = ((x * scale + dx) as u32, (y * scale + dy) as u32);
                    sum += glow.get_pixel(at.0, at.1).0[1] - bare.get_pixel(at.0, at.1).0[1];
                }
            }
            lift.push(sum / (scale * scale) as f32);
        }
    }
    Lifted {
        width,
        height,
        lift,
    }
}

fn reference(time: f32) -> Lifted {
    let request = request();
    let (w, h, rgba) = metal::reference_page(&request, time).expect("the reference renders");
    Lifted::magnified((w, h), request.page, |x, y| {
        let px = rgba[y * w + x];
        (px[1], px[3])
    })
}

fn worst_low_passed_error(delivered: &Lifted, reference: &Lifted, n: usize) -> f32 {
    let (w, h) = (delivered.width, delivered.height);
    let mut sums = vec![0f64; (w + 1) * (h + 1)];
    for y in 0..h {
        for x in 0..w {
            let error = f64::from(delivered.at(x, y) - reference.at(x, y));
            sums[(y + 1) * (w + 1) + x + 1] =
                error + sums[y * (w + 1) + x + 1] + sums[(y + 1) * (w + 1) + x]
                    - sums[y * (w + 1) + x];
        }
    }
    let mut worst = 0f64;
    for y in 0..=h - n {
        for x in 0..=w - n {
            let total = sums[(y + n) * (w + 1) + x + n]
                - sums[y * (w + 1) + x + n]
                - sums[(y + n) * (w + 1) + x]
                + sums[y * (w + 1) + x];
            worst = worst.max((total / (n * n) as f64).abs());
        }
    }
    worst as f32 * DEEP_LEVELS
}

fn tallest_flat_step(delivered: &Lifted, reference: &Lifted) -> f32 {
    let level = |v: f32| ((BACKGROUND + v) * DEEP_LEVELS).round();
    let mut tallest = 0f32;
    for y in ROWS {
        let mut start = 0;
        for x in 1..=delivered.width {
            if x == delivered.width || level(delivered.at(x, y)) != level(delivered.at(start, y)) {
                if x - start >= FLAT_RUN_POINTS {
                    let rise = (reference.at(x - 1, y) - reference.at(start, y)).abs();
                    tallest = tallest.max(rise * DEEP_LEVELS);
                }
                start = x;
            }
        }
    }
    tallest
}

#[test]
fn the_page_glow_is_as_smooth_as_the_old_apps_in_a_deep_color_window() {
    for time in [0.6f32, 1.0, 1.6] {
        let delivered = composited(time, true);
        let reference = reference(time);
        let banding = worst_low_passed_error(&delivered, &reference, LOW_PASS_POINTS);
        let flat = tallest_flat_step(&delivered, &reference);
        eprintln!("t={time}: low-passed error {banding:.2} and flat step {flat:.2} deep levels");
        assert!(
            banding <= 1.5,
            "at {time}s the delivered glow sits {banding:.2} deep levels off the smooth glow in a {LOW_PASS_POINTS}pt patch: it bands"
        );
        assert!(
            flat <= 2.0,
            "at {time}s the delivered glow holds one level while the smooth glow climbs {flat:.2} deep levels: a visible step"
        );
    }
}

#[test]
fn an_eight_bit_window_bands_the_page_glow() {
    let time = 1.0;
    let delivered = composited(time, false);
    let reference = reference(time);
    let banding = worst_low_passed_error(&delivered, &reference, LOW_PASS_POINTS);
    let flat = tallest_flat_step(&delivered, &reference);
    eprintln!("8-bit window: low-passed error {banding:.2} and flat step {flat:.2} deep levels");
    assert!(
        banding > 1.5 || flat > 2.0,
        "an 8-bit window is expected to band the glow: {banding:.2} / {flat:.2}"
    );
}

const PEAK_TIME: f32 = 0.25;
const ALPHA_LEVELS_AT_LEAST: usize = 250;
const STRETCH: f32 = 28.0;
const DISPLAY_LEVELS: f32 = 255.0;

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

fn delivered_texels(time: f32) -> (usize, usize, Vec<[f32; 4]>) {
    let request = request();
    let image = metal::delivered_page_image(&request, time).expect("the page glow renders");
    let size = image.size(0);
    let (w, h) = (size.width.0 as usize, size.height.0 as usize);
    let bytes = image.as_bytes(0).expect("the delivered pixels");
    let texels = if image.is_half_float() {
        bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|px| {
                let channel = |i: usize| half_to_f32(u16::from_le_bytes([px[i], px[i + 1]]));
                [channel(0), channel(2), channel(4), channel(6)]
            })
            .collect()
    } else {
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|px| {
                let channel = |i: usize| f32::from(px[i]) / 255.0;
                [channel(2), channel(1), channel(0), channel(3)]
            })
            .collect()
    };
    (w, h, texels)
}

#[test]
fn the_delivered_glow_keeps_far_more_than_25_alpha_levels_at_its_peak() {
    let (_, _, texels) = delivered_texels(PEAK_TIME);
    let mut levels: Vec<u32> = texels
        .iter()
        .filter(|px| px[3] > 0.0)
        .map(|px| px[3].to_bits())
        .collect();
    levels.sort_unstable();
    levels.dedup();
    let peak = texels.iter().map(|px| px[3]).fold(0.0, f32::max);
    eprintln!(
        "at {PEAK_TIME}s the delivered glow peaks at alpha {peak:.4} with {} distinct alpha levels",
        levels.len()
    );
    assert!(
        levels.len() >= ALPHA_LEVELS_AT_LEAST,
        "the delivered glow has only {} alpha levels up to its peak of {peak:.4}: it can't carry a smooth fade",
        levels.len()
    );
}

#[test]
fn the_delivered_glow_shows_no_dither_pattern_at_28x_contrast() {
    for time in [PEAK_TIME, 0.6, 1.6, 2.8] {
        let (w, h, texels) = delivered_texels(time);
        let (rw, rh, truth) =
            metal::reference_page(&request(), time).expect("the reference renders");
        assert_eq!((w, h), (rw, rh));
        let lift = |px: &[f32; 4]| px[3] * (px[1] - BACKGROUND);
        let stretched: Vec<f32> = texels
            .iter()
            .zip(&truth)
            .map(|(ours, smooth)| (lift(ours) - lift(smooth)) * STRETCH * DISPLAY_LEVELS)
            .collect();
        let worst = stretched.iter().fold(0f32, |m, e| m.max(e.abs()));
        let rms = (stretched.iter().map(|e| e * e).sum::<f32>() / stretched.len() as f32).sqrt();
        eprintln!(
            "t={time}: stretched x{STRETCH}, the delivered glow is off the smooth one by {rms:.3} levels RMS, {worst:.3} at worst"
        );
        assert!(
            worst <= 1.5 && rms <= 0.25,
            "at {time}s, stretched x{STRETCH}, the delivered glow carries a pattern of {rms:.2} levels RMS ({worst:.2} at worst) that the smooth glow doesn't"
        );
    }
}

#[test]
fn the_glow_in_a_deep_window_has_the_old_apps_shape_and_reach() {
    let shown = composited(OLD_APP_TIME, true);
    for (i, old) in OLD_APP_ROW.iter().enumerate() {
        let ours = shown.at(i * 50, OLD_APP_ROW_Y);
        assert!(
            (ours - old).abs() <= 0.0035,
            "row {OLD_APP_ROW_Y} at x={}: the window lifts {ours:.4}, the old app {old:.4}",
            i * 50
        );
    }
    for (i, old) in OLD_APP_COLUMN.iter().enumerate() {
        let ours = shown.at(OLD_APP_COLUMN_X, 300 + i * 25);
        assert!(
            (ours - old).abs() <= 0.0035,
            "column {OLD_APP_COLUMN_X} at y={}: the window lifts {ours:.4}, the old app {old:.4}",
            300 + i * 25
        );
    }
}

#[test]
fn the_page_glow_has_the_old_apps_shape_and_reach() {
    let reference = reference(OLD_APP_TIME);
    for (i, old) in OLD_APP_ROW.iter().enumerate() {
        let ours = reference.at(i * 50, OLD_APP_ROW_Y);
        assert!(
            (ours - old).abs() <= 0.0035,
            "row {OLD_APP_ROW_Y} at x={}: ours lifts {ours:.4}, the old app {old:.4}",
            i * 50
        );
    }
    for (i, old) in OLD_APP_COLUMN.iter().enumerate() {
        let ours = reference.at(OLD_APP_COLUMN_X, 300 + i * 25);
        assert!(
            (ours - old).abs() <= 0.0035,
            "column {OLD_APP_COLUMN_X} at y={}: ours lifts {ours:.4}, the old app {old:.4}",
            300 + i * 25
        );
    }
}
