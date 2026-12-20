use std::sync::{Arc, OnceLock};

use ardia_theme::RgbaColor;
use ardia_theme::winter_icon::{WinterIconPalette, WinterIconThemeKey, WinterMarkLayer};
use gpui::{Image, ImageFormat};
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ColorType, ImageEncoder, RgbaImage};
use parking_lot::Mutex;

const MAX_SVG_CACHE: usize = 32;
const MAX_MARK_CACHE: usize = 48;
const MAX_PNG_CACHE: usize = 32;
const IN_APP_SVG_SIZE: u32 = 256;

struct RingCache<K, V> {
    cap: usize,
    entries: Vec<(K, V)>,
}

impl<K: Eq, V: Clone> RingCache<K, V> {
    fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            entries: Vec::with_capacity(cap.min(64)),
        }
    }

    fn get(&mut self, key: &K) -> Option<V> {
        let index = self.entries.iter().position(|(k, _)| k == key)?;
        let entry = self.entries.remove(index);
        let value = entry.1.clone();
        self.entries.push(entry);
        Some(value)
    }

    fn insert(&mut self, key: K, value: V) {
        if let Some(index) = self.entries.iter().position(|(k, _)| k == &key) {
            self.entries.remove(index);
        } else if self.entries.len() >= self.cap {
            self.entries.remove(0);
        }
        self.entries.push((key, value));
    }

    fn trim_to(&mut self, keep: usize) -> usize {
        if self.entries.len() <= keep {
            return 0;
        }
        let drop_count = self.entries.len() - keep;
        self.entries.drain(..drop_count);
        drop_count
    }
}

pub fn trim_caches(aggressive: bool) -> usize {
    let (svg_keep, mark_keep, png_keep) = if aggressive {
        (4, 8, 4)
    } else {
        (MAX_SVG_CACHE / 2, MAX_MARK_CACHE / 2, MAX_PNG_CACHE / 2)
    };
    svg_cache().lock().trim_to(svg_keep)
        + mark_cache().lock().trim_to(mark_keep)
        + png_cache().lock().trim_to(png_keep)
}

type SvgCache = Mutex<RingCache<WinterIconThemeKey, Arc<Image>>>;
type MarkCache = Mutex<RingCache<(WinterIconThemeKey, WinterMarkLayer), Arc<Image>>>;
type PngCache = Mutex<RingCache<(WinterIconThemeKey, u32), Arc<Vec<u8>>>>;

fn svg_cache() -> &'static SvgCache {
    static CACHE: OnceLock<SvgCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(RingCache::new(MAX_SVG_CACHE)))
}

fn mark_cache() -> &'static MarkCache {
    static CACHE: OnceLock<MarkCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(RingCache::new(MAX_MARK_CACHE)))
}

fn png_cache() -> &'static PngCache {
    static CACHE: OnceLock<PngCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(RingCache::new(MAX_PNG_CACHE)))
}

pub fn themed_app_icon_svg(accent: RgbaColor, dark: bool) -> Arc<Image> {
    let key = WinterIconThemeKey::from_rgba(accent, dark);
    if let Some(cached) = svg_cache().lock().get(&key) {
        return cached;
    }
    let svg =
        WinterIconPalette::from_theme(key.accent(), key.dark).render_svg_with_size(IN_APP_SVG_SIZE);
    let image = Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()));
    svg_cache().lock().insert(key, Arc::clone(&image));
    image
}

pub fn themed_mark_layer_svg(accent: RgbaColor, dark: bool, layer: WinterMarkLayer) -> Arc<Image> {
    let key = (WinterIconThemeKey::from_rgba(accent, dark), layer);
    if let Some(cached) = mark_cache().lock().get(&key) {
        return cached;
    }
    let svg =
        WinterIconPalette::from_theme(key.0.accent(), key.0.dark).render_mark_layer_svg(layer);
    let image = Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()));
    mark_cache().lock().insert(key, Arc::clone(&image));
    image
}

pub fn rasterize_svg_rgba(svg: &str, size: u32) -> Option<RgbaImage> {
    if size == 0 {
        return None;
    }
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).ok()?;
    let tree_size = tree.size();
    let (width, height) = (tree_size.width(), tree_size.height());
    if !(width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0) {
        return None;
    }
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size)?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(size as f32 / width, size as f32 / height),
        &mut pixmap.as_mut(),
    );
    RgbaImage::from_raw(size, size, pixmap.take_demultiplied())
}

pub fn rasterize_themed_tile_rgba(accent: RgbaColor, dark: bool, size: u32) -> Option<RgbaImage> {
    let svg = WinterIconPalette::from_theme(accent, dark).render_svg();
    rasterize_svg_rgba(&svg, size)
}

fn box_blur_horizontal(src: &[f32], dst: &mut [f32], side: usize, radius: usize) {
    let window = (radius * 2 + 1) as f32;
    let last = side - 1;
    for y in 0..side {
        let row = y * side;
        let mut sum = src[row] * (radius as f32 + 1.0);
        for x in 1..=radius {
            sum += src[row + x.min(last)];
        }
        for x in 0..side {
            dst[row + x] = sum / window;
            let remove = x.saturating_sub(radius);
            let add = (x + radius + 1).min(last);
            sum += src[row + add] - src[row + remove];
        }
    }
}

fn box_blur_vertical(src: &[f32], dst: &mut [f32], side: usize, radius: usize) {
    let window = (radius * 2 + 1) as f32;
    let last = side - 1;
    for x in 0..side {
        let mut sum = src[x] * (radius as f32 + 1.0);
        for y in 1..=radius {
            sum += src[y.min(last) * side + x];
        }
        for y in 0..side {
            dst[y * side + x] = sum / window;
            let remove = y.saturating_sub(radius);
            let add = (y + radius + 1).min(last);
            sum += src[add * side + x] - src[remove * side + x];
        }
    }
}

fn blur_alpha(mask: &mut [f32], side: usize, sigma: f64) {
    if side <= 1 || sigma <= 0.25 {
        return;
    }
    let ideal = ((12.0 * sigma * sigma / 3.0) + 1.0).sqrt();
    let mut wl = ideal.floor() as usize;
    if wl.is_multiple_of(2) {
        wl = wl.saturating_sub(1);
    }
    let wl = wl.max(1);
    let wu = wl + 2;
    let m_ideal = (12.0 * sigma * sigma - 3.0 * (wl * wl) as f64 - 12.0 * wl as f64 - 9.0)
        / (-4.0 * wl as f64 - 4.0);
    let m = (m_ideal.round() as isize).clamp(0, 3) as usize;
    let mut scratch = vec![0.0f32; side * side];
    for pass in 0..3 {
        let width = if pass < m { wl } else { wu };
        let radius = width / 2;
        if radius == 0 {
            continue;
        }
        box_blur_horizontal(mask, &mut scratch, side, radius);
        box_blur_vertical(&scratch, mask, side, radius);
    }
}

fn composite_mac_icon(face: &RgbaImage, size: u32) -> RgbaImage {
    let side = size as usize;
    let face_side = face.width();
    let pos = (size.saturating_sub(face_side)) / 2;
    let dy = (f64::from(size) * 3.0 / 512.0).round() as i32;
    let mut shadow = vec![0.0f32; side * side];
    for fy in 0..face_side {
        let sy = pos as i32 + fy as i32 + dy;
        if sy < 0 || sy >= size as i32 {
            continue;
        }
        let row = (sy as usize) * side;
        for fx in 0..face_side {
            let sx = pos + fx;
            if sx < size {
                shadow[row + sx as usize] = f32::from(face.get_pixel(fx, fy)[3]) / 255.0;
            }
        }
    }
    blur_alpha(&mut shadow, side, 7.0 * f64::from(size) / 512.0);
    let mut out = RgbaImage::new(size, size);
    for y in 0..size {
        let row = (y as usize) * side;
        for x in 0..size {
            let sa = (shadow[row + x as usize] * 0.30).clamp(0.0, 1.0);
            let fx = x.checked_sub(pos);
            let fy = y.checked_sub(pos);
            let pixel = match (fx, fy) {
                (Some(fx), Some(fy)) if fx < face_side && fy < face_side => {
                    let fg = face.get_pixel(fx, fy).0;
                    let fa = f32::from(fg[3]) / 255.0;
                    let out_a = fa + sa * (1.0 - fa);
                    if out_a <= 0.0 {
                        [0, 0, 0, 0]
                    } else {
                        let scale = fa / out_a;
                        [
                            (f32::from(fg[0]) * scale).round().clamp(0.0, 255.0) as u8,
                            (f32::from(fg[1]) * scale).round().clamp(0.0, 255.0) as u8,
                            (f32::from(fg[2]) * scale).round().clamp(0.0, 255.0) as u8,
                            (out_a * 255.0).round().clamp(0.0, 255.0) as u8,
                        ]
                    }
                }
                _ => [0, 0, 0, (sa * 255.0).round().clamp(0.0, 255.0) as u8],
            };
            out.put_pixel(x, y, image::Rgba(pixel));
        }
    }
    out
}

pub fn rasterize_themed_mac_icon_png(accent: RgbaColor, dark: bool, size: u32) -> Option<Vec<u8>> {
    if size == 0 {
        return None;
    }
    let key = (WinterIconThemeKey::from_rgba(accent, dark), size);
    if let Some(cached) = png_cache().lock().get(&key) {
        return Some((*cached).clone());
    }
    let face_side = ((f64::from(size) * 412.0 / 512.0).round() as u32).clamp(1, size);
    let face = rasterize_themed_tile_rgba(key.0.accent(), key.0.dark, face_side)?;
    let composed = composite_mac_icon(&face, size);
    let mut out = Vec::new();
    PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Adaptive)
        .write_image(composed.as_raw(), size, size, ColorType::Rgba8.into())
        .ok()?;
    png_cache().lock().insert(key, Arc::new(out.clone()));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_theme::ProfileColor;

    fn mean_luminance(image: &RgbaImage, x0: u32, y0: u32, x1: u32, y1: u32) -> f64 {
        let mut sum = 0.0;
        let mut count = 0u64;
        for y in y0..y1 {
            for x in x0..x1 {
                let [r, g, b, a] = image.get_pixel(x, y).0;
                if a > 200 {
                    sum += 0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b);
                    count += 1;
                }
            }
        }
        assert!(count > 0);
        sum / count as f64
    }

    #[test]
    fn resvg_renders_optical_glass_svg_with_transparent_corners_and_rich_tones() {
        let tile = rasterize_themed_tile_rgba(ProfileColor::Green.spec().swatch, false, 128)
            .expect("tile renders");
        assert_eq!((tile.width(), tile.height()), (128, 128));
        assert_eq!(tile.get_pixel(0, 0)[3], 0);
        assert_eq!(tile.get_pixel(127, 0)[3], 0);
        assert_eq!(tile.get_pixel(0, 127)[3], 0);
        assert_eq!(tile.get_pixel(127, 127)[3], 0);
        assert!(tile.get_pixel(64, 64)[3] > 240);

        let top_plate = tile.get_pixel(24, 24).0;
        let front_body = tile.get_pixel(92, 92).0;
        let sun_center = tile.get_pixel(64, 31).0;
        assert_ne!(top_plate, front_body);
        assert_ne!(sun_center, top_plate);
        assert!(sun_center[0] > sun_center[2]);
    }

    #[test]
    fn different_themes_and_light_dark_modes_produce_distinct_mac_icon_pngs() {
        let green_light =
            rasterize_themed_mac_icon_png(ProfileColor::Green.spec().swatch, false, 112)
                .expect("green light png");
        let plum_light =
            rasterize_themed_mac_icon_png(ProfileColor::Plum.spec().swatch, false, 112)
                .expect("plum light png");
        let green_dark =
            rasterize_themed_mac_icon_png(ProfileColor::Green.spec().swatch, true, 112)
                .expect("green dark png");

        assert!(green_light.starts_with(b"\x89PNG"));
        assert_ne!(green_light, plum_light);
        assert_ne!(green_light, green_dark);

        let decoded_light =
            image::load_from_memory_with_format(&green_light, image::ImageFormat::Png)
                .unwrap()
                .to_rgba8();
        let decoded_dark =
            image::load_from_memory_with_format(&green_dark, image::ImageFormat::Png)
                .unwrap()
                .to_rgba8();
        assert_eq!((decoded_light.width(), decoded_light.height()), (112, 112));
        assert_eq!(decoded_light.get_pixel(0, 0)[3], 0);
        assert_eq!(decoded_light.get_pixel(111, 0)[3], 0);
        assert_eq!(decoded_light.get_pixel(0, 111)[3], 0);
        assert_eq!(decoded_light.get_pixel(111, 111)[3], 0);

        let light_plate = mean_luminance(&decoded_light, 24, 20, 42, 36);
        let dark_plate = mean_luminance(&decoded_dark, 24, 20, 42, 36);
        assert!(
            dark_plate < light_plate - 60.0,
            "dark plate {dark_plate} should be much darker than light plate {light_plate}"
        );
    }

    #[test]
    fn mark_layer_svgs_rasterize_cleanly_with_resvg_filters() {
        let palette = WinterIconPalette::from_theme(ProfileColor::Blue.spec().swatch, false);
        for layer in [
            WinterMarkLayer::Sun,
            WinterMarkLayer::Back,
            WinterMarkLayer::Front,
        ] {
            let svg = palette.render_mark_layer_svg(layer);
            let rendered = rasterize_svg_rgba(&svg, 128).expect("layer renders");
            let opaque = rendered.pixels().filter(|pixel| pixel[3] > 200).count();
            let soft = rendered
                .pixels()
                .filter(|pixel| (4..120).contains(&pixel[3]))
                .count();
            assert!(opaque > 500, "{layer:?} has visible glass body");
            assert!(soft > 50, "{layer:?} renders soft filtered drop shadow");
        }
    }
}
