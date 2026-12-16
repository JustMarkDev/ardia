use crate::primitives::theme_bridge::hsla;
use ardia_theme::tokens::system::SYMBOL_MASK;
use std::borrow::{Borrow, Cow};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use gpui::{
    AnyElement, Bounds, Hsla, IntoElement, ObjectFit, Pixels, RenderImage, Styled, StyledImage,
    img, point, size,
};
use image::{Frame, RgbaImage};
use parking_lot::{Mutex, RwLock};

use crate::icon_picker::symbols::{SymbolWeight, packed_rgba};
use crate::scale::px;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SymbolRaster<'a> {
    pub name: &'a str,
    pub point_size: f32,
    pub weight: SymbolWeight,
    pub scale: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SymbolMask {
    pub pixels_wide: u32,
    pub pixels_high: u32,
    pub alpha: Vec<u8>,
    pub width: f32,
    pub height: f32,
    pub ink_offset: (f32, f32),
}

impl SymbolMask {
    fn is_well_formed(&self) -> bool {
        self.pixels_wide > 0
            && self.pixels_high > 0
            && self.alpha.len() == self.pixels_wide as usize * self.pixels_high as usize
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width > 0.0
            && self.height > 0.0
    }
}

pub type SymbolRenderer = fn(&SymbolRaster<'_>, f32) -> Option<SymbolMask>;

#[derive(Clone)]
pub struct SymbolGlyph {
    pub image: Arc<RenderImage>,
    pub width: f32,
    pub height: f32,
    pub pixels_wide: u32,
    pub pixels_high: u32,
    pub ink_offset: (f32, f32),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MaskKey {
    name: Arc<str>,
    raster: RasterKey,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct RasterKey {
    point_hundredths: u32,
    scale_hundredths: u32,
    fit_thousandths: u32,
    weight: SymbolWeight,
}

impl MaskKey {
    pub fn new(raster: &SymbolRaster<'_>) -> Option<Self> {
        Self::fitted(raster, 1.0)
    }

    pub fn fitted(raster: &SymbolRaster<'_>, fit: f32) -> Option<Self> {
        Some(Self {
            raster: RasterKey::fitted(raster, fit)?,
            name: Arc::from(raster.name),
        })
    }
}

impl RasterKey {
    fn fitted(raster: &SymbolRaster<'_>, fit: f32) -> Option<Self> {
        let valid = |value: f32| value.is_finite() && value > 0.0;
        if raster.name.is_empty()
            || !valid(raster.point_size)
            || !valid(raster.scale)
            || !valid(fit)
        {
            return None;
        }
        Some(Self {
            point_hundredths: hundredths(raster.point_size.min(512.0)),
            scale_hundredths: hundredths(raster.scale.min(8.0)),
            fit_thousandths: (fit.min(1.0) * 1000.0).round() as u32,
            weight: raster.weight,
        })
    }
}

fn hundredths(value: f32) -> u32 {
    (value * 100.0).round() as u32
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaskSeed {
    pub name: String,
    pub point_size: f32,
    pub weight: SymbolWeight,
    pub scale: f32,
    pub fit: f32,
}

impl MaskSeed {
    fn of(key: &MaskKey) -> Self {
        MaskSeed {
            name: key.name.to_string(),
            point_size: key.raster.point_hundredths as f32 / 100.0,
            weight: key.raster.weight,
            scale: key.raster.scale_hundredths as f32 / 100.0,
            fit: key.raster.fit_thousandths as f32 / 1000.0,
        }
    }

    fn raster(&self) -> SymbolRaster<'_> {
        SymbolRaster {
            name: &self.name,
            point_size: self.point_size,
            weight: self.weight,
            scale: self.scale,
        }
    }
}

pub fn drawn_mask_seeds(limit: usize) -> Vec<MaskSeed> {
    let cache = masks().lock();
    let mut seeds: Vec<MaskSeed> = cache
        .entries
        .iter()
        .filter(|(_, (_, mask))| mask.is_some())
        .map(|(key, _)| MaskSeed::of(key))
        .collect();
    drop(cache);
    seeds.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then(a.point_size.total_cmp(&b.point_size))
            .then(a.fit.total_cmp(&b.fit))
            .then(a.scale.total_cmp(&b.scale))
            .then(a.weight.value().cmp(&b.weight.value()))
    });
    seeds.truncate(limit);
    seeds
}

pub fn prerender_masks(seeds: &[MaskSeed]) -> usize {
    let Some(renderer) = RENDERER.get().copied() else {
        return 0;
    };
    seeds
        .iter()
        .filter(|seed| {
            let raster = seed.raster();
            MaskKey::fitted(&raster, seed.fit)
                .and_then(|key| mask(&key, &raster, seed.fit, renderer))
                .is_some()
        })
        .count()
}

const MASK_LIMIT: usize = 1024;
const IMAGE_LIMIT: usize = 4096;

static RENDERER: OnceLock<SymbolRenderer> = OnceLock::new();

type MaskCache = KeyedCache<MaskKey, Option<Arc<SymbolMask>>>;
type ImageCache = KeyedCache<(MaskKey, u32), SymbolGlyph>;

fn masks() -> &'static Mutex<MaskCache> {
    static MASKS: OnceLock<Mutex<MaskCache>> = OnceLock::new();
    MASKS.get_or_init(|| Mutex::new(KeyedCache::new(MASK_LIMIT)))
}

fn images() -> &'static Mutex<ImageCache> {
    static IMAGES: OnceLock<Mutex<ImageCache>> = OnceLock::new();
    IMAGES.get_or_init(|| Mutex::new(KeyedCache::new(IMAGE_LIMIT)))
}

static HAS_RENAMES: AtomicBool = AtomicBool::new(false);

fn renamed() -> &'static RwLock<Arc<HashMap<String, String>>> {
    static NAMES: OnceLock<RwLock<Arc<HashMap<String, String>>>> = OnceLock::new();
    NAMES.get_or_init(|| RwLock::new(Arc::new(HashMap::new())))
}

pub fn set_symbol_renderer(renderer: SymbolRenderer) -> bool {
    RENDERER.set(renderer).is_ok()
}

pub fn has_symbol_renderer() -> bool {
    RENDERER.get().is_some()
}

pub fn set_symbol_names(names: HashMap<String, String>) {
    let mut current = renamed().write();
    *current = Arc::new(names);
    HAS_RENAMES.store(!current.is_empty(), Ordering::Release);
}

pub fn drawn_symbol_name(name: &str) -> String {
    symbol_name(name).into_owned()
}

pub(super) fn symbol_name(name: &str) -> Cow<'_, str> {
    if !HAS_RENAMES.load(Ordering::Acquire) {
        return Cow::Borrowed(name);
    }
    renamed()
        .read()
        .get(name)
        .cloned()
        .map_or(Cow::Borrowed(name), Cow::Owned)
}

fn mask(
    key: &MaskKey,
    raster: &SymbolRaster<'_>,
    fit: f32,
    renderer: SymbolRenderer,
) -> Option<Arc<SymbolMask>> {
    if let Some(found) = masks().lock().get(key) {
        return found;
    }
    let rendered = renderer(raster, fit.min(1.0))
        .filter(SymbolMask::is_well_formed)
        .map(Arc::new);
    let mut cache = masks().lock();
    cache.insert(key.clone(), rendered.clone());
    rendered
}

pub fn cached_symbol_mask(raster: &SymbolRaster<'_>, fit: f32) -> Option<Arc<SymbolMask>> {
    let renderer = *RENDERER.get()?;
    let key = MaskKey::fitted(raster, fit)?;
    mask(&key, raster, fit, renderer)
}

pub fn tinted_pixels(mask: &SymbolMask, rgba: u32) -> Vec<u8> {
    let [red, green, blue, alpha] = rgba.to_be_bytes();
    let mut pixels = Vec::with_capacity(mask.alpha.len() * 4);
    for &coverage in &mask.alpha {
        let ink = (u16::from(coverage) * u16::from(alpha) + 127) / 255;
        pixels.extend_from_slice(&[blue, green, red, ink as u8]);
    }
    pixels
}

pub fn ink_gained(cover: &SymbolMask, under: &SymbolMask) -> Option<Vec<u8>> {
    if cover.pixels_wide != under.pixels_wide
        || cover.pixels_high != under.pixels_high
        || cover.alpha.len() != under.alpha.len()
    {
        return None;
    }
    Some(
        cover
            .alpha
            .iter()
            .zip(&under.alpha)
            .map(|(&kept, &more)| {
                let room = 255 - u32::from(kept);
                let gained = u32::from(more.saturating_sub(kept));
                (gained * 255 + room / 2)
                    .checked_div(room)
                    .map_or(0, |share| share.min(255) as u8)
            })
            .collect(),
    )
}

pub struct InkGained {
    pub image: Arc<RenderImage>,
    alpha: Vec<u8>,
    wide: usize,
}

impl InkGained {
    pub fn any_in_columns(&self, from: usize, to: usize) -> bool {
        let to = to.min(self.wide);
        from < to
            && self
                .alpha
                .chunks(self.wide.max(1))
                .any(|row| row[from..to].iter().any(|&alpha| alpha > 0))
    }

    pub fn ink_columns(&self) -> Option<(usize, usize)> {
        let inked = |column: usize| self.any_in_columns(column, column + 1);
        let first = (0..self.wide).find(|&column| inked(column))?;
        let last = (0..self.wide).rev().find(|&column| inked(column))?;
        Some((first, last))
    }
}

pub struct KeyedCache<K, V> {
    entries: HashMap<K, (Cell<u64>, V)>,
    clock: Cell<u64>,
    limit: usize,
}

impl<K: Hash + Eq, V: Clone> KeyedCache<K, V> {
    pub fn new(limit: usize) -> Self {
        KeyedCache {
            entries: HashMap::new(),
            clock: Cell::new(0),
            limit: limit.max(1),
        }
    }

    fn tick(&self) -> u64 {
        let stamp = self.clock.get() + 1;
        self.clock.set(stamp);
        stamp
    }

    pub fn get<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
    {
        let (last, value) = self.entries.get(key)?;
        last.set(self.tick());
        Some(value.clone())
    }

    pub fn insert(&mut self, key: K, value: V) {
        if self.entries.len() >= self.limit && !self.entries.contains_key(&key) {
            let mut stamps: Vec<_> = self
                .entries
                .values()
                .map(|(stamp, _)| stamp.get())
                .collect();
            let cutoff = *stamps.select_nth_unstable(self.limit.div_ceil(4) - 1).1;
            self.entries.retain(|_, (stamp, _)| stamp.get() > cutoff);
        }
        self.entries.insert(key, (Cell::new(self.tick()), value));
    }
}

type GainedCache = KeyedCache<(MaskKey, MaskKey), Option<Arc<InkGained>>>;

pub fn ink_gained_for(
    cover: &SymbolRaster<'_>,
    under: &SymbolRaster<'_>,
    fit: f32,
) -> Option<Arc<InkGained>> {
    static GAINED: OnceLock<Mutex<GainedCache>> = OnceLock::new();
    let cache = GAINED.get_or_init(|| Mutex::new(KeyedCache::new(MASK_LIMIT)));
    let key = (MaskKey::fitted(cover, fit)?, MaskKey::fitted(under, fit)?);
    if let Some(found) = cache.lock().get(&key) {
        return found;
    }
    let cover_mask = cached_symbol_mask(cover, fit)?;
    let under_mask = cached_symbol_mask(under, fit)?;
    let gained = ink_gained(&cover_mask, &under_mask).and_then(|alpha| {
        let mask = SymbolMask {
            alpha: alpha.clone(),
            ..(*cover_mask).clone()
        };
        tinted(&mask, packed_rgba(hsla(SYMBOL_MASK))).map(|glyph| {
            Arc::new(InkGained {
                image: glyph.image,
                alpha,
                wide: cover_mask.pixels_wide as usize,
            })
        })
    });
    cache.lock().insert(key, gained.clone());
    gained
}

fn tinted(mask: &SymbolMask, rgba: u32) -> Option<SymbolGlyph> {
    let buffer = RgbaImage::from_raw(
        mask.pixels_wide,
        mask.pixels_high,
        tinted_pixels(mask, rgba),
    )?;
    Some(SymbolGlyph {
        image: Arc::new(RenderImage::new([Frame::new(buffer)])),
        width: mask.width,
        height: mask.height,
        pixels_wide: mask.pixels_wide,
        pixels_high: mask.pixels_high,
        ink_offset: mask.ink_offset,
    })
}

pub fn symbol_glyph(raster: &SymbolRaster<'_>, color: Hsla) -> Option<SymbolGlyph> {
    fitted_symbol_glyph(raster, 1.0, color)
}

type LocalImages = KeyedCache<u64, (MaskKey, u32, Option<SymbolGlyph>)>;

thread_local! {
    static LOCAL_IMAGES: RefCell<LocalImages> = RefCell::new(KeyedCache::new(256));
}

pub fn fitted_symbol_glyph(
    raster: &SymbolRaster<'_>,
    fit: f32,
    color: Hsla,
) -> Option<SymbolGlyph> {
    let renderer = *RENDERER.get()?;
    let rgba = packed_rgba(color);
    local_glyph(raster, fit, rgba, |key| {
        shared_glyph(key, raster, fit, rgba, renderer)
    })
}

fn local_glyph(
    raster: &SymbolRaster<'_>,
    fit: f32,
    rgba: u32,
    load: impl FnOnce(&MaskKey) -> Option<SymbolGlyph>,
) -> Option<SymbolGlyph> {
    let dimensions = RasterKey::fitted(raster, fit)?;
    let mut hasher = DefaultHasher::new();
    (raster.name, dimensions, rgba).hash(&mut hasher);
    let hash = hasher.finish();
    if let Some((key, tint, glyph)) = LOCAL_IMAGES.with_borrow(|cache| cache.get(&hash))
        && key.name.as_ref() == raster.name
        && key.raster == dimensions
        && tint == rgba
    {
        return glyph;
    }
    let key = MaskKey {
        name: Arc::from(raster.name),
        raster: dimensions,
    };
    let glyph = load(&key);
    LOCAL_IMAGES.with_borrow_mut(|cache| cache.insert(hash, (key, rgba, glyph.clone())));
    glyph
}

fn shared_glyph(
    key: &MaskKey,
    raster: &SymbolRaster<'_>,
    fit: f32,
    rgba: u32,
    renderer: SymbolRenderer,
) -> Option<SymbolGlyph> {
    let image_key = (key.clone(), rgba);
    if let Some(found) = images().lock().get(&image_key) {
        return Some(found);
    }
    let mask = mask(key, raster, fit, renderer)?;
    let glyph = tinted(&mask, rgba)?;
    images().lock().insert(image_key, glyph.clone());
    Some(glyph)
}

type PngMaskCache = KeyedCache<usize, Option<Arc<SymbolMask>>>;
type PngImageCache = KeyedCache<(usize, u32), Arc<RenderImage>>;

fn png_masks() -> &'static Mutex<PngMaskCache> {
    static PNG_MASKS: OnceLock<Mutex<PngMaskCache>> = OnceLock::new();
    PNG_MASKS.get_or_init(|| Mutex::new(KeyedCache::new(MASK_LIMIT)))
}

fn png_images() -> &'static Mutex<PngImageCache> {
    static PNG_IMAGES: OnceLock<Mutex<PngImageCache>> = OnceLock::new();
    PNG_IMAGES.get_or_init(|| Mutex::new(KeyedCache::new(IMAGE_LIMIT)))
}

fn png_mask(png: &'static [u8]) -> Option<Arc<SymbolMask>> {
    let key = png.as_ptr() as usize;
    if let Some(found) = png_masks().lock().get(&key) {
        return found;
    }
    let decoded = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .ok()
        .map(|image| {
            let rgba = image.to_rgba8();
            let (pixels_wide, pixels_high) = rgba.dimensions();
            let alpha = rgba.pixels().map(|pixel| pixel[3]).collect();
            Arc::new(SymbolMask {
                pixels_wide,
                pixels_high,
                alpha,
                width: pixels_wide as f32,
                height: pixels_high as f32,
                ink_offset: (0.0, 0.0),
            })
        })
        .filter(|mask| mask.is_well_formed());
    let mut cache = png_masks().lock();
    cache.insert(key, decoded.clone());
    decoded
}

pub fn tinted_png_image(png: &'static [u8], color: Hsla) -> Option<Arc<RenderImage>> {
    let rgba = packed_rgba(color);
    let key = (png.as_ptr() as usize, rgba);
    if let Some(found) = png_images().lock().get(&key) {
        return Some(found);
    }
    let mask = png_mask(png)?;
    let buffer = RgbaImage::from_raw(
        mask.pixels_wide,
        mask.pixels_high,
        tinted_pixels(&mask, rgba),
    )?;
    let image = Arc::new(RenderImage::new([Frame::new(buffer)]));
    let mut cache = png_images().lock();
    cache.insert(key, Arc::clone(&image));
    Some(image)
}

pub fn tinted_png_mask(png: &'static [u8], side: f32, color: Hsla) -> AnyElement {
    match tinted_png_image(png, color) {
        Some(image) => img(image)
            .flex_none()
            .size(px(side))
            .object_fit(ObjectFit::Contain)
            .into_any_element(),
        None => gpui::div().flex_none().size(px(side)).into_any_element(),
    }
}

pub fn glyph_bounds(
    frame: Bounds<Pixels>,
    glyph: &SymbolGlyph,
    scale: f32,
    centres_ink: bool,
) -> Bounds<Pixels> {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let drawn = symbol_drawn_rect(
        frame,
        (glyph.width, glyph.height),
        None,
        centres_ink.then_some(glyph.ink_offset),
        scale,
    );
    Bounds {
        origin: drawn.origin,
        size: size(
            gpui::px(glyph.pixels_wide as f32 / scale),
            gpui::px(glyph.pixels_high as f32 / scale),
        ),
    }
}

pub fn symbol_fit(width: f32, height: f32, frame_width: f32, frame_height: f32) -> f32 {
    let usable = |value: f32| value.is_finite() && value > 0.0;
    if !(usable(width) && usable(height) && usable(frame_width) && usable(frame_height)) {
        return 1.0;
    }
    (frame_width / width).min(frame_height / height).min(1.0)
}

pub fn symbol_drawn_rect(
    frame: Bounds<Pixels>,
    image: (f32, f32),
    fit_frame: Option<(f32, f32)>,
    ink_offset: Option<(f32, f32)>,
    scale: f32,
) -> Bounds<Pixels> {
    let fit = fit_frame.map_or(1.0, |(width, height)| {
        symbol_fit(image.0, image.1, width, height)
    });
    let (dx, dy) = ink_offset.unwrap_or((0.0, 0.0));
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let (width, height) = (image.0 * fit, image.1 * fit);
    let center = frame.center();
    let left = f32::from(center.x) - width / 2.0 + dx * fit;
    let top = f32::from(center.y) - height / 2.0 - dy * fit;
    let snap = |value: f32| (value * scale).round() / scale;
    Bounds {
        origin: point(gpui::px(snap(left)), gpui::px(snap(top))),
        size: size(gpui::px(width), gpui::px(height)),
    }
}

pub fn ink_offset(
    alpha: &[u8],
    wide: usize,
    high: usize,
    scale: f32,
    width: f32,
    height: f32,
) -> (f32, f32) {
    let usable = |value: f32| value.is_finite() && value > 0.0;
    if wide == 0
        || high == 0
        || alpha.len() != wide * high
        || !usable(scale)
        || !usable(width)
        || !usable(height)
    {
        return (0.0, 0.0);
    }
    let mut columns = vec![0u8; wide];
    let mut rows = vec![0u8; high];
    for (y, row) in alpha.chunks_exact(wide).enumerate() {
        for (x, &value) in row.iter().enumerate() {
            columns[x] = columns[x].max(value);
            rows[y] = rows[y].max(value);
        }
    }
    let edges = |line: &[u8], extent: f32| -> Option<(f32, f32)> {
        let first = line.iter().position(|&value| value > 0)?;
        let last = line.iter().rposition(|&value| value > 0)?;
        let lead = first as f32 + 1.0 - f32::from(line[first]) / 255.0;
        let trail = extent - last as f32 - f32::from(line[last]) / 255.0;
        Some((lead, trail))
    };
    let (Some((left, right)), Some((top, bottom))) =
        (edges(&columns, width * scale), edges(&rows, height * scale))
    else {
        return (0.0, 0.0);
    };
    ((right - left) / 2.0 / scale, (top - bottom) / 2.0 / scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_keyed_cache_keeps_recent_entries_and_never_answers_for_another_key() {
        let raster = |name: &'static str, scale: f32| SymbolRaster {
            name,
            point_size: 15.0,
            weight: SymbolWeight::Regular,
            scale,
        };
        let key = |name: &'static str, scale: f32| {
            MaskKey::fitted(&raster(name, scale), 1.0).expect("a key")
        };
        let mut cache = KeyedCache::new(2);
        cache.insert(key("circle.fill", 1.0), "circle at 1x");
        cache.insert(key("circle.fill", 2.0), "circle at 2x");
        assert_eq!(cache.get(&key("circle.fill", 1.0)), Some("circle at 1x"));
        cache.insert(key("checkmark.circle.fill", 1.0), "check at 1x");
        assert_eq!(cache.get(&key("circle.fill", 1.0)), Some("circle at 1x"));
        assert_eq!(cache.get(&key("circle.fill", 2.0)), None);
        assert_eq!(
            cache.get(&key("checkmark.circle.fill", 1.0)),
            Some("check at 1x")
        );
        cache.insert(key("circle.fill", 2.0), "circle at 2x again");
        assert_eq!(cache.get(&key("circle.fill", 1.0)), None);
        assert_eq!(
            cache.get(&key("circle.fill", 2.0)),
            Some("circle at 2x again")
        );
        cache.insert(key("circle.fill", 2.0), "replaced in place");
        assert_eq!(
            cache.get(&key("checkmark.circle.fill", 1.0)),
            Some("check at 1x")
        );
        assert_eq!(
            cache.get(&key("circle.fill", 2.0)),
            Some("replaced in place")
        );
    }

    #[test]
    fn the_columns_holding_gained_ink_are_found() {
        let gained = InkGained {
            image: Arc::new(RenderImage::new([Frame::new(RgbaImage::new(1, 1))])),
            alpha: vec![0, 0, 5, 0, 9, 0, 0, 0, 0, 0, 0, 0],
            wide: 6,
        };
        assert_eq!(gained.ink_columns(), Some((2, 4)));
        assert!(gained.any_in_columns(4, 5));
        assert!(!gained.any_in_columns(5, 6));
    }

    #[test]
    fn the_ink_one_glyph_gains_over_another_fills_only_what_it_lacks() {
        let mask = |alpha: Vec<u8>| SymbolMask {
            pixels_wide: alpha.len() as u32,
            pixels_high: 1,
            alpha,
            width: 4.0,
            height: 1.0,
            ink_offset: (0.0, 0.0),
        };
        let cover = mask(vec![255, 0, 100, 100]);
        let under = mask(vec![255, 200, 100, 200]);
        assert_eq!(ink_gained(&cover, &under), Some(vec![0, 200, 0, 165]));
        assert_eq!(ink_gained(&cover, &mask(vec![1, 2])), None);
    }

    fn raster(name: &str) -> SymbolRaster<'_> {
        SymbolRaster {
            name,
            point_size: 13.0,
            weight: SymbolWeight::Medium,
            scale: 2.0,
        }
    }

    #[test]
    fn mask_keys_separate_every_input_and_refuse_bad_ones() {
        let base = MaskKey::new(&raster("chevron.left")).expect("valid");
        assert_eq!(MaskKey::new(&raster("chevron.left")), Some(base.clone()));
        for other in [
            SymbolRaster {
                name: "chevron.right",
                ..raster("")
            },
            SymbolRaster {
                point_size: 13.5,
                ..raster("chevron.left")
            },
            SymbolRaster {
                scale: 1.0,
                ..raster("chevron.left")
            },
            SymbolRaster {
                weight: SymbolWeight::Regular,
                ..raster("chevron.left")
            },
        ] {
            assert_ne!(MaskKey::new(&other), Some(base.clone()), "{other:?}");
        }
        assert_eq!(MaskKey::new(&raster("")), None);
        assert_eq!(
            MaskKey::new(&SymbolRaster {
                point_size: 0.0,
                ..raster("x")
            }),
            None
        );
        assert_eq!(
            MaskKey::new(&SymbolRaster {
                scale: f32::NAN,
                ..raster("x")
            }),
            None
        );
    }

    #[test]
    fn no_renderer_means_no_glyph() {
        assert!(!has_symbol_renderer());
        assert!(symbol_glyph(&raster("chevron.left"), gpui::black()).is_none());
    }

    #[test]
    fn tint_keeps_straight_colour_and_scales_coverage() {
        let mask = SymbolMask {
            pixels_wide: 2,
            pixels_high: 1,
            alpha: vec![255, 128],
            width: 1.0,
            height: 0.5,
            ink_offset: (0.0, 0.0),
        };
        assert_eq!(
            tinted_pixels(&mask, 0x1020_30ff),
            vec![0x30, 0x20, 0x10, 255, 0x30, 0x20, 0x10, 128]
        );
        assert_eq!(tinted_pixels(&mask, 0x1020_3080)[3], 128);
        assert_eq!(tinted_pixels(&mask, 0x1020_3080)[7], 64);
    }

    #[test]
    fn glyphs_centre_on_the_frame_and_snap_to_device_pixels() {
        let mask = SymbolMask {
            pixels_wide: 31,
            pixels_high: 27,
            alpha: vec![0; 31 * 27],
            width: 15.3,
            height: 13.2,
            ink_offset: (0.5, 1.0),
        };
        let glyph = tinted(&mask, 0xffff_ffff).expect("tinted");
        let frame = Bounds {
            origin: point(gpui::px(10.0), gpui::px(20.0)),
            size: size(gpui::px(26.0), gpui::px(26.0)),
        };
        let placed = glyph_bounds(frame, &glyph, 2.0, false);
        assert_eq!(f32::from(placed.origin.x), 15.5);
        assert_eq!(f32::from(placed.origin.y), 26.5);
        assert_eq!(f32::from(placed.size.width), 15.5);
        assert_eq!(f32::from(placed.size.height), 13.5);
        let inked = glyph_bounds(frame, &glyph, 2.0, true);
        assert_eq!(f32::from(inked.origin.x), 16.0);
        assert_eq!(f32::from(inked.origin.y), 25.5);
    }

    fn frame(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds {
            origin: point(gpui::px(x), gpui::px(y)),
            size: size(gpui::px(width), gpui::px(height)),
        }
    }

    fn rect(bounds: Bounds<Pixels>) -> (f32, f32, f32, f32) {
        (
            f32::from(bounds.origin.x),
            f32::from(bounds.origin.y),
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        )
    }

    #[test]
    fn plain_frames_centre_the_whole_image_at_its_natural_size() {
        let drawn = symbol_drawn_rect(
            frame(100.0, 50.0, 10.0, 10.0),
            (16.0, 12.0),
            None,
            None,
            2.0,
        );
        assert_eq!(rect(drawn), (97.0, 49.0, 16.0, 12.0));
        let odd = symbol_drawn_rect(frame(0.0, 0.0, 22.0, 22.0), (21.5, 17.0), None, None, 2.0);
        assert_eq!(rect(odd), (0.5, 2.5, 21.5, 17.0));
    }

    #[test]
    fn fit_frames_scale_proportionally_down_then_centre_like_ns_image_view() {
        let fitted = symbol_drawn_rect(
            frame(100.0, 50.0, 16.0, 10.0),
            (16.0, 12.0),
            Some((16.0, 10.0)),
            None,
            2.0,
        );
        let (x, y, width, height) = rect(fitted);
        assert_eq!((x, y), (101.5, 50.0));
        assert!((width - 16.0 * 10.0 / 12.0).abs() < 1e-4);
        assert_eq!(height, 10.0);
        let roomy = symbol_drawn_rect(
            frame(0.0, 0.0, 16.0, 16.0),
            (12.0, 11.0),
            Some((16.0, 16.0)),
            None,
            2.0,
        );
        assert_eq!(rect(roomy), (2.0, 2.5, 12.0, 11.0));
        let wide = symbol_drawn_rect(
            frame(0.0, 0.0, 16.0, 10.0),
            (20.0, 10.0),
            Some((16.0, 10.0)),
            None,
            1.0,
        );
        assert_eq!(rect(wide), (0.0, 1.0, 16.0, 8.0));
    }

    #[test]
    fn ink_offsets_shrink_with_the_fit_and_flip_upwards() {
        let inked = symbol_drawn_rect(
            frame(0.0, 0.0, 16.0, 10.0),
            (16.0, 12.0),
            Some((16.0, 10.0)),
            Some((1.2, 1.2)),
            2.0,
        );
        assert_eq!(rect(inked).0, 2.5);
        assert_eq!(rect(inked).1, -1.0);
        let bad_scale = symbol_drawn_rect(
            frame(0.0, 0.0, 10.0, 10.0),
            (3.3, 3.3),
            None,
            None,
            f32::NAN,
        );
        assert_eq!(rect(bad_scale).0, 3.0);
    }

    #[test]
    fn fitted_mask_keys_differ_from_natural_ones() {
        let natural = MaskKey::new(&raster("person.2.fill")).expect("valid");
        assert_eq!(
            MaskKey::fitted(&raster("person.2.fill"), 1.0),
            Some(natural.clone())
        );
        assert_eq!(
            MaskKey::fitted(&raster("person.2.fill"), 4.0),
            Some(natural.clone())
        );
        assert_ne!(
            MaskKey::fitted(&raster("person.2.fill"), 10.0 / 12.0),
            Some(natural)
        );
        assert_eq!(MaskKey::fitted(&raster("person.2.fill"), 0.0), None);
        assert_eq!(MaskKey::fitted(&raster("person.2.fill"), f32::NAN), None);
    }

    #[test]
    fn ink_offset_moves_low_right_ink_back_to_the_middle() {
        let wide = 4;
        let high = 4;
        let mut alpha = vec![0u8; wide * high];
        alpha[3 * wide + 3] = 255;
        let (dx, dy) = ink_offset(&alpha, wide, high, 1.0, 4.0, 4.0);
        assert_eq!((dx, dy), (-1.5, 1.5));
        assert_eq!(ink_offset(&[0; 16], 4, 4, 1.0, 4.0, 4.0), (0.0, 0.0));
        assert_eq!(ink_offset(&[255; 3], 4, 4, 1.0, 4.0, 4.0), (0.0, 0.0));
    }

    #[test]
    fn local_images_reuse_quantized_sizes_and_separate_fit_and_tint() {
        let mask = SymbolMask {
            pixels_wide: 1,
            pixels_high: 1,
            width: 1.0,
            height: 1.0,
            alpha: vec![255],
            ink_offset: (0., 0.),
        };
        let raster = raster("local.image.test");
        let lookup = |fit, tint| {
            local_glyph(&raster, fit, tint, |_| tinted(&mask, tint))
                .unwrap()
                .image
        };
        let first = lookup(1., 0xff);
        assert!(Arc::ptr_eq(&first, &lookup(0.9999, 0xff)));
        assert!(!Arc::ptr_eq(&first, &lookup(0.5, 0xff)));
        assert!(!Arc::ptr_eq(&first, &lookup(1., 0xffff)));
    }

    #[test]
    fn look_renames_symbols_by_name() {
        assert!(matches!(symbol_name("plus"), Cow::Borrowed("plus")));
        assert_eq!(drawn_symbol_name("plus"), "plus");
        set_symbol_names(HashMap::from([(
            "plus".to_owned(),
            "plus.circle".to_owned(),
        )]));
        assert_eq!(drawn_symbol_name("plus"), "plus.circle");
        assert_eq!(drawn_symbol_name("minus"), "minus");
        set_symbol_names(HashMap::new());
        assert_eq!(drawn_symbol_name("plus"), "plus");
    }
}
