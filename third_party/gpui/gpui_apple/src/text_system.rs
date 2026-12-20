use anyhow::anyhow;
use collections::{FxHashMap, FxHashSet};
use core_foundation::{
    array::{CFArray, CFArrayRef},
    attributed_string::CFMutableAttributedString,
    base::{CFIndex, CFRange, CFType, TCFType},
    dictionary::{CFDictionary, CFDictionaryRef},
    number::CFNumber,
    string::{CFString, UniChar},
};
use core_graphics::{
    base::{CGFloat, CGGlyph, kCGImageAlphaPremultipliedLast},
    color_space::CGColorSpace,
    context::{CGContext, CGTextDrawingMode},
    geometry::{CGPoint, CGSize},
};
use core_text::{
    font::CTFont,
    font_collection::{CTFontCollection, CTFontCollectionRef},
    font_descriptor::{
        CTFontDescriptor, CTFontDescriptorCopyAttribute, kCTFontItalicTrait, kCTFontNameAttribute,
        kCTFontOrientationHorizontal, kCTFontSlantTrait, kCTFontSymbolicTrait,
        kCTFontTraitsAttribute, kCTFontWeightTrait, kCTFontWidthTrait,
    },
    line::CTLine,
    string_attributes::kCTFontAttributeName,
};
use font_kit::{
    font::Font as FontKitFont,
    handle::Handle,
    hinting::HintingOptions,
    metrics::Metrics,
    properties::{Properties, Stretch, Style as FontkitStyle, Weight as FontkitWeight},
    sources::mem::MemSource,
};
use gpui::{
    Bounds, DevicePixels, Font, FontFallbacks, FontFeatures, FontId, FontMetrics, FontRun,
    FontStyle, FontWeight, GlyphId, LineLayout, Pixels, PlatformTextSystem, RenderGlyphParams,
    Result, SUBPIXEL_VARIANTS_X, ShapedGlyph, ShapedRun, SharedString, Size, TextRenderingMode,
    point, px, size, swap_rgba_pa_to_bgra,
};
use parking_lot::{Mutex, RwLock};
use pathfinder_geometry::{
    rect::{RectF, RectI},
    vector::Vector2F,
};
use smallvec::SmallVec;
use std::{
    borrow::Cow,
    cell::RefCell,
    char,
    convert::TryFrom,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

#[cfg(target_os = "macos")]
use {
    gpui::{Hsla, Rgba},
    std::sync::OnceLock,
};

use crate::fast::ascii_tables::{MruSlots, TLS_ASCII_TABLE_SLOTS};
use crate::open_type::apply_features_and_fallbacks;

#[allow(non_upper_case_globals)]
const kCGImageAlphaOnly: u32 = 7;

/// Apple text system using CoreText for font shaping.
pub struct AppleTextSystem(
    RwLock<AppleTextSystemState>,
    RwLock<FxHashMap<(FontId, u32), Arc<RwLock<AsciiShapeTable>>>>,
    AtomicU64,
    u64,
);

#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct FontKey {
    font_family: SharedString,
    font_features: FontFeatures,
    pub(crate) font_fallbacks: Option<FontFallbacks>,
}

#[derive(Clone)]
struct RegisteredFace {
    name: SharedString,
    metrics: FontMetrics,
    normal: bool,
    synthetic: bool,
    italic_variant: Option<FontId>,
    emoji: bool,
}

struct AppleTextSystemState {
    memory_source: MemSource,
    families: FxHashMap<SharedString, Arc<Family>>,
    fonts: Vec<FontKitFont>,
    font_selections: FxHashMap<Font, FontId>,
    font_ids_by_postscript_name: FxHashMap<String, FontId>,
    font_ids_by_font_key: FxHashMap<FontKey, SmallVec<[FontId; 4]>>,
    registered_faces: Vec<RegisteredFace>,
    sized_fonts: Mutex<crate::fast::text_system::SizedFonts>,
}

fn matching_descriptors(collection: &CTFontCollection) -> Option<CFArray<CTFontDescriptor>> {
    unsafe extern "C" {
        fn CTFontCollectionCreateMatchingFontDescriptors(
            collection: CTFontCollectionRef,
        ) -> CFArrayRef;
    }
    unsafe {
        let array_ref =
            CTFontCollectionCreateMatchingFontDescriptors(collection.as_concrete_TypeRef());
        if array_ref.is_null() {
            None
        } else {
            Some(CFArray::wrap_under_create_rule(array_ref))
        }
    }
}

enum Face {
    System(CTFontDescriptor),
    Application(Handle),
}

impl Face {
    fn load(&self) -> Result<FontKitFont> {
        match self {
            Self::System(descriptor) => {
                let native = core_text::font::new_from_descriptor(descriptor, 16.);
                Ok(unsafe { FontKitFont::from_core_text_font_no_path(native) })
            }
            Self::Application(handle) => Ok(handle.load()?),
        }
    }
}

#[derive(Default)]
struct Family {
    faces: Vec<(SharedString, Face)>,
    properties: Vec<Properties>,
}

fn font_kit_css_weight(core_text_weight: f32) -> f32 {
    let mapping = &[-0.7, -0.5, -0.23, 0.0, 0.2, 0.3, 0.4, 0.6, 0.8];
    let upper = mapping.partition_point(|value| *value < core_text_weight);
    let index = if upper == 0 || upper >= mapping.len() || mapping[upper] == core_text_weight {
        upper as f32
    } else {
        let (lower_value, upper_value) = (mapping[upper - 1], mapping[upper]);
        (upper - 1) as f32 + (core_text_weight - lower_value) / (upper_value - lower_value)
    };
    index * 100.0 + 100.0
}

fn descriptor_properties(descriptor: &CTFontDescriptor) -> Option<Properties> {
    let traits = unsafe {
        let raw =
            CTFontDescriptorCopyAttribute(descriptor.as_concrete_TypeRef(), kCTFontTraitsAttribute);
        if raw.is_null() {
            return None;
        }
        let value = CFType::wrap_under_create_rule(raw);
        if !value.instance_of::<CFDictionary>() {
            return None;
        }
        CFDictionary::<CFString, CFType>::wrap_under_get_rule(raw as CFDictionaryRef)
    };
    properties_from_traits(&traits)
}

pub(crate) fn properties_from_traits(
    traits: &CFDictionary<CFString, CFType>,
) -> Option<Properties> {
    let number = |key: core_foundation::string::CFStringRef| {
        traits
            .find(key)?
            .downcast::<CFNumber>()?
            .to_f64()
            .filter(|n| n.is_finite())
    };
    let symbolic = unsafe { number(kCTFontSymbolicTrait)? } as i64 as u32;
    let slant = unsafe { number(kCTFontSlantTrait)? };
    let weight = unsafe { number(kCTFontWeightTrait)? } as f32;
    let width = unsafe { number(kCTFontWidthTrait)? } as f32;
    let style = if symbolic & kCTFontItalicTrait != 0 {
        FontkitStyle::Italic
    } else if slant > 0. {
        FontkitStyle::Oblique
    } else {
        FontkitStyle::Normal
    };
    let widths = [0.5, 0.625, 0.75, 0.875, 1., 1.125, 1.25, 1.5, 2.];
    let index = (width.clamp(-1., 1.) + 1.) * 4.;
    let lower = widths[index.floor() as usize];
    let upper = widths[index.ceil() as usize];
    Some(Properties {
        style,
        weight: FontkitWeight(font_kit_css_weight(weight)),
        stretch: Stretch(lower + (upper - lower) * index.fract()),
    })
}

impl AppleTextSystem {
    #[cfg(target_os = "macos")]
    pub fn system_font_faces(
        &self,
        name: &SharedString,
    ) -> impl Iterator<Item = (SharedString, FontStyle, f32, bool)> + use<> {
        let family = self.0.write().load_family(name).ok();
        family.into_iter().flat_map(|family| {
            (0..family.faces.len()).filter_map(move |index| {
                let (name, Face::System(_)) = &family.faces[index] else {
                    return None;
                };
                let properties = family.properties[index];
                let style = match properties.style {
                    FontkitStyle::Normal => FontStyle::Normal,
                    FontkitStyle::Italic => FontStyle::Italic,
                    FontkitStyle::Oblique => FontStyle::Oblique,
                };
                Some((
                    name.clone(),
                    style,
                    properties.weight.0,
                    properties.stretch == Stretch::NORMAL,
                ))
            })
        })
    }

    /// Create a new AppleTextSystem.
    pub fn new() -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        Self(
            RwLock::new(AppleTextSystemState {
                memory_source: MemSource::empty(),
                families: FxHashMap::default(),
                fonts: Vec::new(),
                font_selections: FxHashMap::default(),
                font_ids_by_postscript_name: FxHashMap::default(),
                font_ids_by_font_key: FxHashMap::default(),
                registered_faces: Vec::new(),
                sized_fonts: Mutex::default(),
            }),
            RwLock::default(),
            AtomicU64::new(0),
            NEXT_ID.fetch_add(1, Ordering::Relaxed),
        )
    }
}

impl Default for AppleTextSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl PlatformTextSystem for AppleTextSystem {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        self.0.write().add_fonts(fonts)?;
        self.1.write().clear();
        self.2.fetch_add(1, Ordering::Release);
        Ok(())
    }

    fn all_font_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        let collection = core_text::font_collection::create_for_all_families();
        // NOTE: We intentionally avoid using `collection.get_descriptors()` here because
        // it has a memory leak bug in core-text v21.0.0. The upstream code uses
        // `wrap_under_get_rule` but `CTFontCollectionCreateMatchingFontDescriptors`
        // follows the Create Rule (caller owns the result), so it should use
        // `wrap_under_create_rule`. We call the function directly with correct memory management.
        let descriptors = matching_descriptors(&collection);
        let Some(descriptors) = descriptors else {
            return names;
        };
        for descriptor in descriptors.into_iter() {
            names.extend(lenient_font_attributes::family_name(&descriptor));
        }
        if let Ok(fonts_in_memory) = self.0.read().memory_source.all_families() {
            names.extend(fonts_in_memory);
        }
        names
    }

    fn font_id(&self, font: &Font) -> Result<FontId> {
        if let Some(id) = self.0.read().font_selections.get(font) {
            return Ok(*id);
        }
        let mut state = self.0.write();
        if let Some(id) = state.font_selections.get(font) {
            return Ok(*id);
        }
        let family = state.load_family(&font.family)?;
        let index = font_kit::matching::find_best_match(
            &family.properties,
            &Properties {
                style: fontkit_style(font.style),
                weight: fontkit_weight(font.weight),
                stretch: Default::default(),
            },
        )?;
        let (name, face) = &family.faces[index];
        let key = FontKey {
            font_family: font.family.clone(),
            font_features: font.features.clone(),
            font_fallbacks: font.fallbacks.clone(),
        };
        let base = state.font_ids_by_font_key.get(&key).and_then(|ids| {
            ids.iter()
                .copied()
                .find(|id| state.registered_faces[id.0].name == *name)
        });
        let base = match base {
            Some(id) => id,
            None => {
                let mut loaded = face.load()?;
                let fallbacks = font.fallbacks.as_ref();
                let app = crate::fast::font_fallbacks::AppFallbacks::new(
                    &state.memory_source,
                    fallbacks,
                    &loaded,
                );
                apply_features_and_fallbacks(&mut loaded, &font.features, fallbacks, &app)?;
                let postscript = loaded
                    .postscript_name()
                    .ok_or_else(|| anyhow!("Missing PostScript name for {name}"))?;
                let id = state.register_font(loaded, postscript, name.clone());
                state.font_ids_by_font_key.entry(key).or_default().push(id);
                id
            }
        };
        let id = state.select(base, crate::fast::synthetic_italic::requested(font.style));
        state.font_selections.insert(font.clone(), id);
        Ok(id)
    }

    fn font_metrics(&self, font_id: FontId) -> FontMetrics {
        self.0.read().registered_faces[font_id.0].metrics
    }

    fn typographic_bounds(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Bounds<f32>> {
        Ok(bounds_from_rect(
            self.0.read().fonts[font_id.0].typographic_bounds(glyph_id.0)?,
        ))
    }

    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Size<f32>> {
        self.0.read().advance(font_id, glyph_id)
    }

    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        self.0.read().glyph_for_char(font_id, ch)
    }

    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        self.0.read().raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        glyph_id: &RenderGlyphParams,
        raster_bounds: Bounds<DevicePixels>,
    ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        let font = self.0.read().raster_font(glyph_id);
        AppleTextSystemState::rasterize_glyph(&font, glyph_id, raster_bounds)
    }

    fn layout_line(&self, text: &str, font_size: Pixels, font_runs: &[FontRun]) -> LineLayout {
        self.shape_line(text, font_size, font_runs)
    }

    fn recommended_rendering_mode(
        &self,
        _font_id: FontId,
        _font_size: Pixels,
    ) -> TextRenderingMode {
        TextRenderingMode::Grayscale
    }

    #[cfg(target_os = "macos")]
    fn glyph_dilation_for_color(&self, color: Hsla) -> u8 {
        // When font smoothing is enabled, CoreGraphics thickens glyph strokes by an amount that
        // depends on the foreground color's luminance. We replicate the logic used by CoreGraphics
        // to select between the different levels of dilation.
        if !font_smoothing_allowed_by_user() {
            return 0;
        }
        let rgba: Rgba = color.into();
        let luminance = 0.2126 * rgba.r + 0.7152 * rgba.g + 0.0722 * rgba.b;
        let level = ((4.0 * luminance) + 0.5).floor() as i32;
        level.clamp(0, 4) as u8
    }
}

#[cfg(target_os = "macos")]
fn font_smoothing_allowed_by_user() -> bool {
    static ALLOWED: OnceLock<bool> = OnceLock::new();
    *ALLOWED.get_or_init(|| {
        use core_foundation_sys::preferences::{
            CFPreferencesCopyAppValue, kCFPreferencesCurrentApplication,
        };

        let key = CFString::new("AppleFontSmoothing");
        let value_ref = unsafe {
            CFPreferencesCopyAppValue(key.as_concrete_TypeRef(), kCFPreferencesCurrentApplication)
        };
        if value_ref.is_null() {
            return true;
        }
        let value = unsafe { CFType::wrap_under_create_rule(value_ref) };
        let Some(number) = value.downcast_into::<CFNumber>() else {
            return true;
        };
        // Only an explicit value of `0` means that font smoothing is disabled.
        number.to_i64() != Some(0)
    })
}

impl AppleTextSystemState {
    fn add_fonts(&mut self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        let fonts = fonts
            .into_iter()
            .map(|bytes| match bytes {
                Cow::Borrowed(embedded_font) => {
                    let data_provider = unsafe {
                        core_graphics::data_provider::CGDataProvider::from_slice(embedded_font)
                    };
                    let font = core_graphics::font::CGFont::from_data_provider(data_provider)
                        .map_err(|()| anyhow!("Could not load an embedded font."))?;
                    let font = font_kit::loaders::core_text::Font::from_core_graphics_font(font);
                    Ok(Handle::from_native(&font))
                }
                Cow::Owned(bytes) => {
                    let font = FontKitFont::from_bytes(Arc::new(bytes), 0)?;
                    Ok(Handle::from_native(&font))
                }
            })
            .collect::<Result<Vec<_>>>()?;
        self.memory_source.add_fonts(fonts.into_iter())?;
        self.families.clear();
        crate::fast::font_fallbacks::forget_cascades(
            &mut self.font_selections,
            &mut self.font_ids_by_font_key,
        );
        Ok(())
    }

    fn load_family(&mut self, family: &SharedString) -> Result<Arc<Family>> {
        if let Some(cached) = self.families.get(family) {
            return Ok(cached.clone());
        }
        let name = gpui::font_name_with_fallbacks(family, ".AppleSystemUIFont");
        let mut result = Family::default();
        let mut seen = FxHashSet::default();
        let mut add = |name: String, face, properties| {
            let name = SharedString::from(name);
            if seen.insert(name.clone()) {
                result.faces.push((name, face));
                result.properties.push(properties);
            }
        };
        if let Ok(memory) = self.memory_source.select_family_by_name(name) {
            for handle in memory.fonts() {
                let native = handle
                    .native_as::<CTFont>()
                    .ok_or_else(|| anyhow!("Missing application font for {name}"))?;
                add(
                    native.postscript_name(),
                    Face::Application(handle.clone()),
                    properties_from_traits(&native.all_traits()).unwrap_or_default(),
                );
            }
        } else {
            let attributes = CFDictionary::from_CFType_pairs(&[(
                CFString::new("NSFontFamilyAttribute"),
                CFString::new(name).as_CFType(),
            )]);
            let query = core_text::font_descriptor::new_from_attributes(&attributes);
            let collection =
                core_text::font_collection::new_from_descriptors(&CFArray::from_CFTypes(&[query]));
            let descriptors = matching_descriptors(&collection)
                .ok_or(font_kit::error::SelectionError::NotFound)?;
            for descriptor in descriptors.iter() {
                let name = unsafe {
                    lenient_font_attributes::get_string_attribute(&descriptor, kCTFontNameAttribute)
                };
                let properties = descriptor_properties(&descriptor);
                let face = Face::System((*descriptor).clone());
                if let (Some(name), Some(properties)) = (name, properties) {
                    add(name, face, properties);
                } else {
                    let font = face.load()?;
                    if let Some(name) = font.postscript_name() {
                        add(name, face, crate::fast::font_traits::properties(&font));
                    }
                }
            }
        }
        let result = Arc::new(result);
        self.families.insert(family.clone(), result.clone());
        Ok(result)
    }

    fn register_font(
        &mut self,
        font: FontKitFont,
        postscript: String,
        name: SharedString,
    ) -> FontId {
        let id = FontId(self.fonts.len());
        let emoji = matches!(
            postscript.as_str(),
            "AppleColorEmoji" | ".AppleColorEmojiUI"
        );
        self.font_ids_by_postscript_name.insert(postscript, id);
        self.registered_faces.push(RegisteredFace {
            name,
            metrics: font_kit_metrics_to_metrics(font.metrics()),
            normal: crate::fast::font_traits::properties(&font).style == FontkitStyle::Normal,
            synthetic: false,
            italic_variant: None,
            emoji: emoji || crate::fast::color_bitmap_fonts::has_sbix_table(&font),
        });
        self.fonts.push(font);
        id
    }

    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Size<f32>> {
        Ok(size_from_vector2f(
            self.fonts[font_id.0].advance(glyph_id.0)?,
        ))
    }

    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        self.fonts[font_id.0].glyph_for_char(ch).map(GlyphId)
    }

    fn select(&mut self, base: FontId, italic: bool) -> FontId {
        let face = &mut self.registered_faces[base.0];
        if !italic || !face.normal || face.synthetic || face.emoji {
            return base;
        }
        if let Some(id) = face.italic_variant {
            return id;
        }
        let id = FontId(self.fonts.len());
        let mut variant = face.clone();
        variant.synthetic = true;
        face.italic_variant = Some(id);
        self.registered_faces.push(variant);
        self.fonts.push(self.fonts[base.0].clone());
        id
    }

    fn raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        let font = &self.fonts[params.font_id.0];
        let scale = crate::fast::synthetic_italic::raster_transform(
            params.scale_factor,
            self.registered_faces[params.font_id.0].synthetic,
        );
        let bounds: Bounds<DevicePixels> = bounds_from_rect_i(font.raster_bounds(
            params.glyph_id.0,
            params.font_size.into(),
            scale,
            HintingOptions::None,
            font_kit::canvas::RasterizationOptions::GrayscaleAa,
        )?);

        // Expand the bounds by 1 pixel on each side to give CG room for anti-aliasing.
        Ok(bounds.dilate(DevicePixels(1)))
    }

    fn raster_font(&self, params: &RenderGlyphParams) -> CTFont {
        let face = &self.registered_faces[params.font_id.0];
        self.sized_fonts
            .lock()
            .get(
                params.font_id,
                &self.fonts[params.font_id.0],
                params.font_size,
                face.synthetic,
            )
            .clone()
    }

    fn rasterize_glyph(
        font: &CTFont,
        params: &RenderGlyphParams,
        glyph_bounds: Bounds<DevicePixels>,
    ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        if glyph_bounds.size.width.0 == 0 || glyph_bounds.size.height.0 == 0 {
            anyhow::bail!("glyph bounds are empty");
        } else {
            // Add an extra pixel when the subpixel variant isn't zero to make room for anti-aliasing.
            let mut bitmap_size = glyph_bounds.size;
            if params.subpixel_variant.x > 0 {
                bitmap_size.width += DevicePixels(1);
            }
            if params.subpixel_variant.y > 0 {
                bitmap_size.height += DevicePixels(1);
            }
            let bitmap_size = bitmap_size;

            thread_local! {
                static RGB: CGColorSpace = CGColorSpace::create_device_rgb();
                static GRAY: CGColorSpace = CGColorSpace::create_device_gray();
            }
            let (space, channels, alpha) = if params.is_emoji {
                (&RGB, 4, kCGImageAlphaPremultipliedLast)
            } else {
                (&GRAY, 1, kCGImageAlphaOnly)
            };
            let width = bitmap_size.width.0 as usize;
            let height = bitmap_size.height.0 as usize;
            let stride = width * channels;
            let mut bytes = vec![0; stride * height];
            let cx = space.with(|color_space| {
                CGContext::create_bitmap_context(
                    Some(bytes.as_mut_ptr().cast()),
                    width,
                    height,
                    8,
                    stride,
                    color_space,
                    alpha,
                )
            });

            // Move the origin to bottom left and account for scaling, this
            // makes drawing text consistent with the font-kit's raster_bounds.
            cx.translate(
                -glyph_bounds.origin.x.0 as CGFloat,
                (glyph_bounds.origin.y.0 + glyph_bounds.size.height.0) as CGFloat,
            );
            cx.scale(
                params.scale_factor as CGFloat,
                params.scale_factor as CGFloat,
            );

            let subpixel_shift = params
                .subpixel_variant
                .map(|v| v as f32 / SUBPIXEL_VARIANTS_X as f32);
            cx.set_text_drawing_mode(CGTextDrawingMode::CGTextFill);
            cx.set_allows_antialiasing(true);
            cx.set_should_antialias(true);
            cx.set_allows_font_subpixel_positioning(true);
            cx.set_should_subpixel_position_fonts(true);
            cx.set_allows_font_subpixel_quantization(false);
            cx.set_should_subpixel_quantize_fonts(false);

            if cfg!(target_os = "macos") && params.dilation > 0 {
                let luminance = params.dilation as f64 * 0.25;
                cx.set_should_smooth_fonts(true);
                cx.set_gray_fill_color(luminance, 1.0);
            } else {
                #[cfg(target_os = "macos")]
                crate::fast::text_system::smooth_undilated(&cx, font_smoothing_allowed_by_user());
                cx.set_gray_fill_color(0.0, 1.0);
            }
            font.draw_glyphs(
                &[params.glyph_id.0 as CGGlyph],
                &[CGPoint::new(
                    (subpixel_shift.x / params.scale_factor) as CGFloat,
                    (subpixel_shift.y / params.scale_factor) as CGFloat,
                )],
                cx,
            );

            if params.is_emoji {
                // Convert from RGBA with premultiplied alpha to BGRA with straight alpha.
                for pixel in bytes.chunks_exact_mut(4) {
                    swap_rgba_pa_to_bgra(pixel);
                }
            }

            Ok((bitmap_size, bytes))
        }
    }
}

impl AppleTextSystem {
    fn shaped_font(&self, font: CTFont, italic: bool) -> (FontId, bool) {
        let name = font.postscript_name();
        {
            let state = self.0.read();
            if let Some(&id) = state.font_ids_by_postscript_name.get(&name) {
                let face = &state.registered_faces[id.0];
                if !italic || !face.normal || face.emoji {
                    return (id, face.emoji);
                }
                if let Some(variant) = face.italic_variant {
                    return (variant, false);
                }
            }
        }
        let mut state = self.0.write();
        let state = &mut *state;
        let base = match state.font_ids_by_postscript_name.get(&name) {
            Some(&id) => id,
            None => state.register_font(
                FontKitFont::from_core_graphics_font(font.copy_to_CGFont()),
                name.clone(),
                name.into(),
            ),
        };
        let emoji = state.registered_faces[base.0].emoji;
        let id = state.select(base, italic);
        (id, emoji)
    }

    fn shape_line(&self, text: &str, font_size: Pixels, font_runs: &[FontRun]) -> LineLayout {
        if let [run] = font_runs
            && run.len == text.len()
            && !text.is_empty()
            && let Some(layout) = self.try_shape_fast(text, font_size, run.font_id)
        {
            return layout;
        }
        self.shape_line_coretext(text, font_size, font_runs)
    }

    fn get_ascii_table(&self, font_id: FontId, font_size: Pixels) -> Arc<RwLock<AsciiShapeTable>> {
        let size_bits = f32::from(font_size).to_bits();
        let generation = self.2.load(Ordering::Acquire);
        let instance_id = self.3;

        if let Some(table) = TLS_ASCII_TABLES.with_borrow_mut(|entries| {
            entries
                .hit((instance_id, generation, font_id, size_bits))
                .map(Arc::clone)
        }) {
            return table;
        }

        let key = (font_id, size_bits);
        let table = if let Some(table) = self.1.read().get(&key) {
            Arc::clone(table)
        } else {
            let (ct_font, metrics, is_emoji) = {
                let state = self.0.read();
                let face = &state.registered_faces[font_id.0];
                let font = &state.fonts[font_id.0];
                let mut sized_fonts = state.sized_fonts.lock();
                let sized = sized_fonts
                    .get(font_id, font, font_size, face.synthetic)
                    .clone();
                (sized, face.metrics, face.emoji)
            };
            let created = Arc::new(RwLock::new(AsciiShapeTable::new(
                ct_font, metrics, font_size, is_emoji,
            )));
            let mut tables = self.1.write();
            if tables.len() >= MAX_ASCII_TABLES && !tables.contains_key(&key) {
                tables.clear();
                self.2.fetch_add(1, Ordering::Release);
            }
            Arc::clone(tables.entry(key).or_insert(created))
        };

        let current_gen = self.2.load(Ordering::Acquire);
        TLS_ASCII_TABLES.with_borrow_mut(|entries| {
            entries.insert(
                (instance_id, current_gen, font_id, size_bits),
                Arc::clone(&table),
            );
        });
        table
    }

    fn try_shape_fast(&self, text: &str, font_size: Pixels, font_id: FontId) -> Option<LineLayout> {
        let size_bits = f32::from(font_size).to_bits();
        let generation = self.2.load(Ordering::Acquire);
        let instance_id = self.3;

        let outcome = TLS_ASCII_TABLES.with_borrow_mut(|entries| {
            entries
                .hit((instance_id, generation, font_id, size_bits))
                .map(|table| table.read().try_shape(text, font_size, font_id))
        });
        match outcome {
            Some(FastShapeOutcome::Hit(layout)) => Some(layout),
            Some(FastShapeOutcome::Fallback) => None,
            Some(FastShapeOutcome::NeedsPairs) | None => {
                self.try_shape_fast_slow(text, font_size, font_id)
            }
        }
    }

    #[inline(never)]
    fn try_shape_fast_slow(
        &self,
        text: &str,
        font_size: Pixels,
        font_id: FontId,
    ) -> Option<LineLayout> {
        let table_lock = self.get_ascii_table(font_id, font_size);
        {
            let table = table_lock.read();
            match table.try_shape(text, font_size, font_id) {
                FastShapeOutcome::Hit(layout) => return Some(layout),
                FastShapeOutcome::Fallback => return None,
                FastShapeOutcome::NeedsPairs => {}
            }
        }
        let mut table = table_lock.write();
        if !table.populate_missing_pairs_for(text) {
            return None;
        }
        match table.try_shape(text, font_size, font_id) {
            FastShapeOutcome::Hit(layout) => Some(layout),
            FastShapeOutcome::Fallback | FastShapeOutcome::NeedsPairs => None,
        }
    }

    fn shape_line_coretext(
        &self,
        text: &str,
        font_size: Pixels,
        font_runs: &[FontRun],
    ) -> LineLayout {
        // Construct the attributed string, converting UTF8 ranges to UTF16 ranges.
        let mut string = CFMutableAttributedString::new();
        let mut italic_ranges = Vec::new(); // crate::fast::synthetic_italic fallback runs
        let mut input_fonts =
            SmallVec::<[(isize, core_text::font::CTFontRef, FontId, bool); 4]>::new();
        let mut max_ascent = 0.0f32;
        let mut max_descent = 0.0f32;

        {
            let state = self.0.read();
            let mut text = text;
            // CoreText merges adjacent runs that end up in equal fonts, including runs of
            // different fonts that fall back to the same one, so every other run that inserts
            // text is set a hair larger to keep ligatures from forming across them. The first
            // run keeps its exact size: SF tracks by its exact point size, and a nudged size
            // draws wider or narrower than AppKit sets the same text.
            let mut break_ligature = false;
            for run in font_runs {
                let text_run;
                (text_run, text) = text.split_at(run.len);

                let utf16_start = string.char_len(); // insert at end of string
                // note: replace_str may silently ignore codepoints it dislikes (e.g., BOM at start of string)
                string.replace_str(&CFString::new(text_run), CFRange::init(utf16_start, 0));
                let utf16_end = string.char_len();

                let face = &state.registered_faces[run.font_id.0];
                if face.synthetic || !face.normal {
                    italic_ranges.push(utf16_start..utf16_end);
                }
                let length = utf16_end - utf16_start;
                let cf_range = CFRange::init(utf16_start, length);
                let font = &state.fonts[run.font_id.0];

                let font_metrics = face.metrics;
                let font_scale = f32::from(font_size) / font_metrics.units_per_em as f32;
                max_ascent = max_ascent.max(font_metrics.ascent * font_scale);
                max_descent = max_descent.max(-font_metrics.descent * font_scale);

                let font_size = if break_ligature {
                    px(f32::from(font_size).next_up())
                } else {
                    font_size
                };
                if length > 0 {
                    let mut sized_fonts = state.sized_fonts.lock();
                    let sized = sized_fonts.get(run.font_id, font, font_size, face.synthetic);
                    unsafe {
                        string.set_attribute(cf_range, kCTFontAttributeName, sized);
                    }
                    input_fonts.push((
                        utf16_end,
                        sized.as_concrete_TypeRef(),
                        run.font_id,
                        face.emoji,
                    ));
                    break_ligature = !break_ligature;
                }
            }
        }
        // Retrieve the glyphs from the shaped line, converting UTF16 offsets to UTF8 offsets.
        let line = CTLine::new_with_attributed_string(string.as_concrete_TypeRef());
        let glyph_runs = line.glyph_runs();
        let mut runs = <Vec<ShapedRun>>::with_capacity(glyph_runs.len() as usize);
        let mut ix_converter = (!text.is_ascii()).then(|| StringIndexConverter::new(text));
        for run in glyph_runs.into_iter() {
            let attributes = run.attributes().unwrap();
            let attribute = unsafe { attributes.get(kCTFontAttributeName) };
            let indices = run.string_indices();
            let input_ix = if input_fonts.len() <= 1 {
                0
            } else {
                input_fonts
                    .partition_point(|(end, ..)| *end <= indices.first().copied().unwrap_or(0))
            };
            let (font_id, is_emoji) = if let Some(&(_, native, id, emoji)) =
                input_fonts.get(input_ix)
                && native.cast() == attribute.as_CFTypeRef()
            {
                (id, emoji)
            } else {
                let italic = !italic_ranges.is_empty()
                    && indices
                        .first()
                        .is_some_and(|i| italic_ranges.iter().any(|r| r.contains(i)));
                self.shaped_font(attribute.downcast::<CTFont>().unwrap(), italic)
            };

            let glyphs = match runs.last_mut() {
                Some(run) if run.font_id == font_id => &mut run.glyphs,
                _ => {
                    runs.push(ShapedRun {
                        font_id,
                        glyphs: Vec::with_capacity(run.glyph_count().try_into().unwrap_or(0)),
                    });
                    &mut runs.last_mut().unwrap().glyphs
                }
            };
            for ((&glyph_id, position), &glyph_utf16_ix) in run
                .glyphs()
                .iter()
                .zip(run.positions().iter())
                .zip(indices.iter())
            {
                let glyph_utf16_ix = usize::try_from(glyph_utf16_ix).unwrap();
                let index = if let Some(converter) = &mut ix_converter {
                    if converter.utf16_ix > glyph_utf16_ix {
                        *converter = StringIndexConverter::new(text);
                    }
                    converter.advance_to_utf16_ix(glyph_utf16_ix);
                    converter.utf8_ix
                } else {
                    glyph_utf16_ix
                };
                glyphs.push(ShapedGlyph {
                    id: GlyphId(glyph_id as u32),
                    position: point(position.x as f32, position.y as f32).map(px),
                    index,
                    is_emoji,
                });
            }
        }
        let typographic_bounds = line.get_typographic_bounds();
        LineLayout {
            runs,
            font_size,
            width: typographic_bounds.width.into(),
            ascent: max_ascent.into(),
            descent: max_descent.into(),
            len: text.len(),
        }
    }
}

#[derive(Debug, Clone)]
struct StringIndexConverter<'a> {
    text: &'a str,
    /// Index in UTF-8 bytes
    utf8_ix: usize,
    /// Index in UTF-16 code units
    utf16_ix: usize,
}

impl<'a> StringIndexConverter<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text,
            utf8_ix: 0,
            utf16_ix: 0,
        }
    }

    fn advance_to_utf16_ix(&mut self, utf16_target: usize) {
        for (ix, c) in self.text[self.utf8_ix..].char_indices() {
            if self.utf16_ix >= utf16_target {
                self.utf8_ix += ix;
                return;
            }
            self.utf16_ix += c.len_utf16();
        }
        self.utf8_ix = self.text.len();
    }
}

fn font_kit_metrics_to_metrics(metrics: Metrics) -> FontMetrics {
    FontMetrics {
        units_per_em: metrics.units_per_em,
        ascent: metrics.ascent,
        descent: metrics.descent,
        line_gap: metrics.line_gap,
        underline_position: metrics.underline_position,
        underline_thickness: metrics.underline_thickness,
        cap_height: metrics.cap_height,
        x_height: metrics.x_height,
        bounding_box: bounds_from_rect(metrics.bounding_box),
    }
}

fn bounds_from_rect(rect: RectF) -> Bounds<f32> {
    Bounds {
        origin: point(rect.origin_x(), rect.origin_y()),
        size: size(rect.width(), rect.height()),
    }
}

fn bounds_from_rect_i(rect: RectI) -> Bounds<DevicePixels> {
    Bounds {
        origin: point(DevicePixels(rect.origin_x()), DevicePixels(rect.origin_y())),
        size: size(DevicePixels(rect.width()), DevicePixels(rect.height())),
    }
}

// impl From<Vector2I> for Size<DevicePixels> {
//     fn from(value: Vector2I) -> Self {
//         size(value.x().into(), value.y().into())
//     }
// }

// impl From<RectI> for Bounds<i32> {
//     fn from(rect: RectI) -> Self {
//         Bounds {
//             origin: point(rect.origin_x(), rect.origin_y()),
//             size: size(rect.width(), rect.height()),
//         }
//     }
// }

// impl From<Point<u32>> for Vector2I {
//     fn from(size: Point<u32>) -> Self {
//         Vector2I::new(size.x as i32, size.y as i32)
//     }
// }

fn size_from_vector2f(vec: Vector2F) -> Size<f32> {
    size(vec.x(), vec.y())
}

fn fontkit_weight(value: FontWeight) -> FontkitWeight {
    FontkitWeight(value.0)
}

fn fontkit_style(style: FontStyle) -> FontkitStyle {
    match style {
        FontStyle::Normal => FontkitStyle::Normal,
        FontStyle::Italic => FontkitStyle::Italic,
        FontStyle::Oblique => FontkitStyle::Oblique,
    }
}

// Some fonts may have no attributes despite `core_text` requiring them (and panicking).
// This is the same version as `core_text` has without `expect` calls.
mod lenient_font_attributes {
    use core_foundation::{
        base::{CFType, TCFType},
        string::{CFString, CFStringRef},
    };
    use core_text::font_descriptor::{
        CTFontDescriptor, CTFontDescriptorCopyAttribute, kCTFontFamilyNameAttribute,
    };

    pub fn family_name(descriptor: &CTFontDescriptor) -> Option<String> {
        unsafe { get_string_attribute(descriptor, kCTFontFamilyNameAttribute) }
    }

    pub(super) fn get_string_attribute(
        descriptor: &CTFontDescriptor,
        attribute: CFStringRef,
    ) -> Option<String> {
        unsafe {
            let value = CTFontDescriptorCopyAttribute(descriptor.as_concrete_TypeRef(), attribute);
            if value.is_null() {
                return None;
            }

            CFType::wrap_under_create_rule(value)
                .downcast_into::<CFString>()
                .map(|name| name.to_string())
        }
    }
}

const ASCII_BASE: u8 = 0x20;
const ASCII_COUNT: usize = 95;
const EXTRA_CHARS: [char; 9] = [
    '\u{00B7}', '\u{2014}', '\u{2013}', '\u{2026}', '\u{2022}', '\u{2019}', '\u{2018}', '\u{201D}',
    '\u{201C}',
];
const SLOT_COUNT: usize = ASCII_COUNT + EXTRA_CHARS.len();
const PAIR_STRIDE: usize = 128;
const PAIR_CHUNK_SIZE: usize = 1000;
const MAX_ASCII_TABLES: usize = 256;
type AsciiTableKey = (u64, u64, FontId, u32);
const COLON_SLOT: usize = (b':' - ASCII_BASE) as usize;
const X_SLOT: usize = (b'x' - ASCII_BASE) as usize;
const MINUS_SLOT: usize = (b'-' - ASCII_BASE) as usize;

thread_local! {
    static TLS_ASCII_TABLES: RefCell<
        MruSlots<AsciiTableKey, Arc<RwLock<AsciiShapeTable>>, TLS_ASCII_TABLE_SLOTS>,
    > = const { RefCell::new(MruSlots::new()) };
}

#[inline(always)]
fn slot_to_char(slot: usize) -> char {
    if slot < ASCII_COUNT {
        (ASCII_BASE + slot as u8) as char
    } else {
        EXTRA_CHARS[slot - ASCII_COUNT]
    }
}

#[inline(always)]
fn char_to_slot(ch: char) -> Option<usize> {
    let code = ch as u32;
    if (0x20..=0x7E).contains(&code) {
        return Some((code - 0x20) as usize);
    }
    match ch {
        '\u{00B7}' => Some(ASCII_COUNT),
        '\u{2014}' => Some(ASCII_COUNT + 1),
        '\u{2013}' => Some(ASCII_COUNT + 2),
        '\u{2026}' => Some(ASCII_COUNT + 3),
        '\u{2022}' => Some(ASCII_COUNT + 4),
        '\u{2019}' => Some(ASCII_COUNT + 5),
        '\u{2018}' => Some(ASCII_COUNT + 6),
        '\u{201D}' => Some(ASCII_COUNT + 7),
        '\u{201C}' => Some(ASCII_COUNT + 8),
        _ => None,
    }
}

enum FastShapeOutcome {
    Hit(LineLayout),
    NeedsPairs,
    Fallback,
}

struct AsciiShapeTable {
    ct_font: CTFont,
    glyphs: [u16; SLOT_COUNT],
    advances: [f64; SLOT_COUNT],
    pair_adv: Vec<f64>,
    ascent: Pixels,
    descent: Pixels,
    disabled: bool,
    all_ascii_present: bool,
    has_contextual_colon: bool,
    has_coding_calt: bool,
    digits_promoted: bool,
    lowercase_promoted: bool,
    miss_lines: u32,
}

impl AsciiShapeTable {
    fn new(ct_font: CTFont, metrics: FontMetrics, font_size: Pixels, is_emoji: bool) -> Self {
        let size_f32 = f32::from(font_size);
        let font_scale = size_f32 / metrics.units_per_em as f32;
        let ascent = px(0.0f32.max(metrics.ascent * font_scale));
        let descent = px(0.0f32.max(-metrics.descent * font_scale));

        if is_emoji || !size_f32.is_finite() || size_f32 <= 0.0 || !font_scale.is_finite() {
            return Self {
                ct_font,
                glyphs: [0; SLOT_COUNT],
                advances: [0.0; SLOT_COUNT],
                pair_adv: Vec::new(),
                ascent,
                descent,
                disabled: true,
                all_ascii_present: false,
                has_contextual_colon: false,
                has_coding_calt: false,
                digits_promoted: false,
                lowercase_promoted: false,
                miss_lines: 0,
            };
        }

        let mut unichars = [0 as UniChar; SLOT_COUNT];
        for i in 0..ASCII_COUNT {
            unichars[i] = (ASCII_BASE + i as u8) as UniChar;
        }
        for (i, &ch) in EXTRA_CHARS.iter().enumerate() {
            unichars[ASCII_COUNT + i] = ch as UniChar;
        }

        let mut glyphs = [0 as CGGlyph; SLOT_COUNT];
        unsafe {
            ct_font.get_glyphs_for_characters(
                unichars.as_ptr(),
                glyphs.as_mut_ptr(),
                SLOT_COUNT as CFIndex,
            );
        }

        let mut adv_sizes = [CGSize::new(0.0, 0.0); SLOT_COUNT];
        unsafe {
            ct_font.get_advances_for_glyphs(
                kCTFontOrientationHorizontal,
                glyphs.as_ptr(),
                adv_sizes.as_mut_ptr(),
                SLOT_COUNT as CFIndex,
            );
        }

        let mut advances = [0.0f64; SLOT_COUNT];
        for i in 0..SLOT_COUNT {
            let w = adv_sizes[i].width as f64;
            if w.is_finite() {
                advances[i] = w;
            } else {
                glyphs[i] = 0;
            }
        }

        let all_ascii_present = glyphs[..ASCII_COUNT].iter().all(|&g| g != 0);

        let (verified, has_contextual_colon, has_coding_calt) =
            Self::probe_font(&ct_font, &glyphs, &advances);

        let pair_adv = if verified {
            vec![f64::NAN; SLOT_COUNT * PAIR_STRIDE]
        } else {
            Vec::new()
        };

        Self {
            ct_font,
            glyphs,
            advances,
            pair_adv,
            ascent,
            descent,
            disabled: !verified,
            all_ascii_present,
            has_contextual_colon,
            has_coding_calt,
            digits_promoted: false,
            lowercase_promoted: false,
            miss_lines: 0,
        }
    }

    fn probe_font(
        ct_font: &CTFont,
        glyphs: &[u16; SLOT_COUNT],
        advances: &[f64; SLOT_COUNT],
    ) -> (bool, bool, bool) {
        let probe = "a\nM\n0\n.\n \n1:2\nA:B\n0x1\n1-2\n";
        let mut string = CFMutableAttributedString::new();
        string.replace_str(&CFString::new(probe), CFRange::init(0, 0));
        let char_len = string.char_len();
        unsafe {
            string.set_attribute(CFRange::init(0, char_len), kCTFontAttributeName, ct_font);
        }
        let line = CTLine::new_with_attributed_string(string.as_concrete_TypeRef());
        let font_ref = ct_font.as_concrete_TypeRef().cast();

        let single_probes: [(isize, usize); 5] = [
            (0, (b'a' - ASCII_BASE) as usize),
            (2, (b'M' - ASCII_BASE) as usize),
            (4, (b'0' - ASCII_BASE) as usize),
            (6, (b'.' - ASCII_BASE) as usize),
            (8, (b' ' - ASCII_BASE) as usize),
        ];
        let mut single_seen = [false; 5];
        let mut colon_glyph_1: Option<u16> = None;
        let mut colon_glyph_2: Option<u16> = None;
        let mut x_glyph: Option<u16> = None;
        let mut minus_glyph: Option<u16> = None;

        for run in line.glyph_runs().into_iter() {
            let Some(attrs) = run.attributes() else {
                continue;
            };
            let attr = unsafe { attrs.get(kCTFontAttributeName) };
            if attr.as_CFTypeRef() != font_ref {
                continue;
            }
            let run_glyphs = run.glyphs();
            let run_positions = run.positions();
            let run_indices = run.string_indices();
            for k in 0..run_glyphs.len() {
                let idx = run_indices[k];
                let g = run_glyphs[k];
                let pos = run_positions[k];
                for (pi, &(probe_idx, slot)) in single_probes.iter().enumerate() {
                    if idx == probe_idx && glyphs[slot] != 0 {
                        if g != glyphs[slot] || pos.y != 0.0 {
                            return (false, false, false);
                        }
                        if k + 1 < run_glyphs.len() && run_indices[k + 1] == probe_idx + 1 {
                            let step = (run_positions[k + 1].x - pos.x) as f64;
                            if (step - advances[slot]).abs() > 1e-4 {
                                return (false, false, false);
                            }
                            single_seen[pi] = true;
                        }
                    }
                }
                match idx {
                    11 => colon_glyph_1 = Some(g),
                    15 => colon_glyph_2 = Some(g),
                    19 => x_glyph = Some(g),
                    23 => minus_glyph = Some(g),
                    _ => {}
                }
            }
        }

        for (pi, &(_, slot)) in single_probes.iter().enumerate() {
            if glyphs[slot] != 0 && !single_seen[pi] {
                return (false, false, false);
            }
        }

        let has_contextual_colon = glyphs[COLON_SLOT] != 0
            && (colon_glyph_1 != Some(glyphs[COLON_SLOT])
                || colon_glyph_2 != Some(glyphs[COLON_SLOT]));
        let has_coding_calt = (glyphs[X_SLOT] != 0 && x_glyph != Some(glyphs[X_SLOT]))
            || (glyphs[MINUS_SLOT] != 0 && minus_glyph != Some(glyphs[MINUS_SLOT]));

        (true, has_contextual_colon, has_coding_calt)
    }

    #[inline(always)]
    fn is_contextual_trigger(&self, prev_prev: usize, prev: usize, curr: usize) -> bool {
        if self.has_contextual_colon && prev == COLON_SLOT && prev_prev != 0 && curr != 0 {
            return true;
        }
        if self.has_coding_calt
            && (prev == X_SLOT || prev == MINUS_SLOT)
            && prev_prev >= (b'0' - ASCII_BASE) as usize
            && prev_prev <= (b'9' - ASCII_BASE) as usize
            && curr >= (b'0' - ASCII_BASE) as usize
            && curr <= (b'9' - ASCII_BASE) as usize
        {
            return true;
        }
        false
    }

    #[inline]
    fn try_shape(&self, text: &str, font_size: Pixels, font_id: FontId) -> FastShapeOutcome {
        if self.disabled {
            return FastShapeOutcome::Fallback;
        }
        if self.all_ascii_present && !self.has_coding_calt {
            return self.try_shape_ascii_fast(text, font_size, font_id);
        }
        if text.is_ascii() {
            self.try_shape_ascii_checked(text.as_bytes(), font_size, font_id)
        } else {
            self.try_shape_extended(text, font_size, font_id)
        }
    }

    fn try_shape_ascii_fast(
        &self,
        text: &str,
        font_size: Pixels,
        font_id: FontId,
    ) -> FastShapeOutcome {
        let bytes = text.as_bytes();
        let len = bytes.len();
        let b_ptr = bytes.as_ptr();
        let b0 = unsafe { *b_ptr };
        let slot0 = b0.wrapping_sub(ASCII_BASE) as usize;
        if slot0 >= ASCII_COUNT {
            return if b0 >= 0x80 {
                self.try_shape_extended(text, font_size, font_id)
            } else {
                FastShapeOutcome::Fallback
            };
        }

        let g_ptr = self.glyphs.as_ptr();
        let p_ptr = self.pair_adv.as_ptr();
        let colon_guard = if self.has_contextual_colon {
            COLON_SLOT
        } else {
            usize::MAX
        };

        let mut glyphs = Vec::with_capacity(len);
        let out_ptr: *mut ShapedGlyph = glyphs.as_mut_ptr();
        unsafe {
            out_ptr.write(ShapedGlyph {
                id: GlyphId(*g_ptr.add(slot0) as u32),
                position: point(px(0.0), px(0.0)),
                index: 0,
                is_emoji: false,
            });
        }

        let mut x = 0.0f64;
        let mut prev_slot = slot0;
        let mut i = 1usize;

        while i + 4 <= len {
            let (s1, s2, s3, s4) = unsafe {
                (
                    (*b_ptr.add(i)).wrapping_sub(ASCII_BASE) as usize,
                    (*b_ptr.add(i + 1)).wrapping_sub(ASCII_BASE) as usize,
                    (*b_ptr.add(i + 2)).wrapping_sub(ASCII_BASE) as usize,
                    (*b_ptr.add(i + 3)).wrapping_sub(ASCII_BASE) as usize,
                )
            };
            if s1 >= ASCII_COUNT || s2 >= ASCII_COUNT || s3 >= ASCII_COUNT || s4 >= ASCII_COUNT {
                break;
            }
            if ((prev_slot == colon_guard) as u8
                | (s1 == colon_guard) as u8
                | (s2 == colon_guard) as u8
                | (s3 == colon_guard) as u8)
                != 0
                && ((prev_slot == colon_guard
                    && s1 != 0
                    && i >= 2
                    && unsafe { *b_ptr.add(i - 2) } != b' ')
                    || (s1 == colon_guard && s2 != 0 && prev_slot != 0)
                    || (s2 == colon_guard && s3 != 0 && s1 != 0)
                    || (s3 == colon_guard && s4 != 0 && s2 != 0))
            {
                return FastShapeOutcome::Fallback;
            }
            let d0 = unsafe { *p_ptr.add((prev_slot << 7) | s1) };
            let d1 = unsafe { *p_ptr.add((s1 << 7) | s2) };
            let d2 = unsafe { *p_ptr.add((s2 << 7) | s3) };
            let d3 = unsafe { *p_ptr.add((s3 << 7) | s4) };
            let d01 = d0 + d1;
            let d23 = d2 + d3;
            let d0123 = d01 + d23;
            if !(d0123 < f64::INFINITY) {
                break;
            }
            let x1 = x + d0;
            let x2 = x + d01;
            let x3 = x2 + d2;
            let x4 = x + d0123;
            x = x4;
            let (g1, g2, g3, g4) = unsafe {
                (
                    *g_ptr.add(s1),
                    *g_ptr.add(s2),
                    *g_ptr.add(s3),
                    *g_ptr.add(s4),
                )
            };
            unsafe {
                let p = out_ptr.add(i);
                p.write(ShapedGlyph {
                    id: GlyphId(g1 as u32),
                    position: point(px(x1 as f32), px(0.0)),
                    index: i,
                    is_emoji: false,
                });
                p.add(1).write(ShapedGlyph {
                    id: GlyphId(g2 as u32),
                    position: point(px(x2 as f32), px(0.0)),
                    index: i + 1,
                    is_emoji: false,
                });
                p.add(2).write(ShapedGlyph {
                    id: GlyphId(g3 as u32),
                    position: point(px(x3 as f32), px(0.0)),
                    index: i + 2,
                    is_emoji: false,
                });
                p.add(3).write(ShapedGlyph {
                    id: GlyphId(g4 as u32),
                    position: point(px(x4 as f32), px(0.0)),
                    index: i + 3,
                    is_emoji: false,
                });
            }
            prev_slot = s4;
            i += 4;
        }

        while i < len {
            let b = unsafe { *b_ptr.add(i) };
            let slot = b.wrapping_sub(ASCII_BASE) as usize;
            if slot >= ASCII_COUNT {
                return if b >= 0x80 {
                    self.try_shape_extended(text, font_size, font_id)
                } else {
                    FastShapeOutcome::Fallback
                };
            }
            if prev_slot == colon_guard
                && slot != 0
                && i >= 2
                && unsafe { *b_ptr.add(i - 2) } != b' '
            {
                return FastShapeOutcome::Fallback;
            }
            let step = unsafe { *p_ptr.add((prev_slot << 7) | slot) };
            if !(step < f64::INFINITY) {
                return if step.is_nan() {
                    FastShapeOutcome::NeedsPairs
                } else {
                    FastShapeOutcome::Fallback
                };
            }
            x += step;
            let gid = unsafe { *g_ptr.add(slot) };
            unsafe {
                out_ptr.add(i).write(ShapedGlyph {
                    id: GlyphId(gid as u32),
                    position: point(px(x as f32), px(0.0)),
                    index: i,
                    is_emoji: false,
                });
            }
            prev_slot = slot;
            i += 1;
        }

        x += unsafe { *self.advances.get_unchecked(prev_slot) };
        unsafe {
            glyphs.set_len(len);
        }

        FastShapeOutcome::Hit(LineLayout {
            runs: vec![ShapedRun { font_id, glyphs }],
            font_size,
            width: px(x as f32),
            ascent: self.ascent,
            descent: self.descent,
            len,
        })
    }

    fn try_shape_ascii_checked(
        &self,
        bytes: &[u8],
        font_size: Pixels,
        font_id: FontId,
    ) -> FastShapeOutcome {
        let len = bytes.len();
        let b0 = bytes[0];
        let slot0 = b0.wrapping_sub(ASCII_BASE) as usize;
        if slot0 >= ASCII_COUNT {
            return FastShapeOutcome::Fallback;
        }
        let gid0 = self.glyphs[slot0];
        if gid0 == 0 {
            return FastShapeOutcome::Fallback;
        }

        let mut glyphs = Vec::with_capacity(len);
        let spare = glyphs.spare_capacity_mut();
        spare[0].write(ShapedGlyph {
            id: GlyphId(gid0 as u32),
            position: point(px(0.0), px(0.0)),
            index: 0,
            is_emoji: false,
        });

        let pair_adv = self.pair_adv.as_slice();
        let glyph_table = &self.glyphs;
        let check_ctx = self.has_contextual_colon || self.has_coding_calt;

        let mut x = 0.0f64;
        let mut prev_prev_slot = 0usize;
        let mut prev_slot = slot0;

        for i in 1..len {
            let b = bytes[i];
            let slot = b.wrapping_sub(ASCII_BASE) as usize;
            if slot >= ASCII_COUNT {
                return FastShapeOutcome::Fallback;
            }
            let gid = glyph_table[slot];
            if gid == 0 {
                return FastShapeOutcome::Fallback;
            }
            if check_ctx && i >= 2 && self.is_contextual_trigger(prev_prev_slot, prev_slot, slot) {
                return FastShapeOutcome::Fallback;
            }
            let step = pair_adv[(prev_slot << 7) | slot];
            if !step.is_finite() {
                return if step.is_nan() {
                    FastShapeOutcome::NeedsPairs
                } else {
                    FastShapeOutcome::Fallback
                };
            }
            x += step;
            spare[i].write(ShapedGlyph {
                id: GlyphId(gid as u32),
                position: point(px(x as f32), px(0.0)),
                index: i,
                is_emoji: false,
            });
            prev_prev_slot = prev_slot;
            prev_slot = slot;
        }

        x += self.advances[prev_slot];
        unsafe {
            glyphs.set_len(len);
        }

        FastShapeOutcome::Hit(LineLayout {
            runs: vec![ShapedRun { font_id, glyphs }],
            font_size,
            width: px(x as f32),
            ascent: self.ascent,
            descent: self.descent,
            len,
        })
    }

    fn try_shape_extended(
        &self,
        text: &str,
        font_size: Pixels,
        font_id: FontId,
    ) -> FastShapeOutcome {
        let mut chars = text.char_indices();
        let Some((idx0, ch0)) = chars.next() else {
            return FastShapeOutcome::Fallback;
        };
        let Some(slot0) = char_to_slot(ch0) else {
            return FastShapeOutcome::Fallback;
        };
        let gid0 = self.glyphs[slot0];
        if gid0 == 0 {
            return FastShapeOutcome::Fallback;
        }

        let mut glyphs = Vec::with_capacity(text.len());
        glyphs.push(ShapedGlyph {
            id: GlyphId(gid0 as u32),
            position: point(px(0.0), px(0.0)),
            index: idx0,
            is_emoji: false,
        });

        let pair_adv = self.pair_adv.as_slice();
        let glyph_table = &self.glyphs;
        let check_ctx = self.has_contextual_colon || self.has_coding_calt;

        let mut x = 0.0f64;
        let mut prev_prev_slot = 0usize;
        let mut prev_slot = slot0;
        let mut count = 1usize;

        for (byte_ix, ch) in chars {
            let Some(slot) = char_to_slot(ch) else {
                return FastShapeOutcome::Fallback;
            };
            let gid = glyph_table[slot];
            if gid == 0 {
                return FastShapeOutcome::Fallback;
            }
            if check_ctx
                && count >= 2
                && self.is_contextual_trigger(prev_prev_slot, prev_slot, slot)
            {
                return FastShapeOutcome::Fallback;
            }
            let step = pair_adv[(prev_slot << 7) | slot];
            if !step.is_finite() {
                return if step.is_nan() {
                    FastShapeOutcome::NeedsPairs
                } else {
                    FastShapeOutcome::Fallback
                };
            }
            x += step;
            glyphs.push(ShapedGlyph {
                id: GlyphId(gid as u32),
                position: point(px(x as f32), px(0.0)),
                index: byte_ix,
                is_emoji: false,
            });
            prev_prev_slot = prev_slot;
            prev_slot = slot;
            count += 1;
        }

        x += self.advances[prev_slot];
        FastShapeOutcome::Hit(LineLayout {
            runs: vec![ShapedRun { font_id, glyphs }],
            font_size,
            width: px(x as f32),
            ascent: self.ascent,
            descent: self.descent,
            len: text.len(),
        })
    }

    fn populate_missing_pairs_for(&mut self, text: &str) -> bool {
        if self.disabled {
            return false;
        }
        let check_ctx = self.has_contextual_colon || self.has_coding_calt;
        let mut seen_bits = [0u64; (SLOT_COUNT * SLOT_COUNT).div_ceil(64)];
        let mut missing = Vec::<(u8, u8)>::new();
        let mut saw_digit_pair = false;
        let mut saw_lower_pair = false;

        let mut prev_prev_slot = 0usize;
        let mut prev_slot: Option<usize> = None;
        let mut count = 0usize;

        for ch in text.chars() {
            let Some(slot) = char_to_slot(ch) else {
                return false;
            };
            if self.glyphs[slot] == 0 {
                return false;
            }
            if let Some(prev) = prev_slot {
                if check_ctx && count >= 2 && self.is_contextual_trigger(prev_prev_slot, prev, slot)
                {
                    return false;
                }
                let step = self.pair_adv[(prev << 7) | slot];
                if step.is_infinite() {
                    return false;
                }
                if step.is_nan() {
                    let bit_ix = prev * SLOT_COUNT + slot;
                    let word = bit_ix >> 6;
                    let mask = 1u64 << (bit_ix & 63);
                    if (seen_bits[word] & mask) == 0 {
                        seen_bits[word] |= mask;
                        missing.push((prev as u8, slot as u8));
                        let d0 = (b'0' - ASCII_BASE) as usize;
                        let d9 = (b'9' - ASCII_BASE) as usize;
                        let a0 = (b'a' - ASCII_BASE) as usize;
                        let z0 = (b'z' - ASCII_BASE) as usize;
                        if (prev >= d0 && prev <= d9) || (slot >= d0 && slot <= d9) {
                            saw_digit_pair = true;
                        }
                        if prev >= a0 && prev <= z0 && slot >= a0 && slot <= z0 {
                            saw_lower_pair = true;
                        }
                    }
                }
                prev_prev_slot = prev;
            }
            prev_slot = Some(slot);
            count += 1;
        }

        if missing.is_empty() {
            return true;
        }

        let mut add_pair = |a: usize, b: usize, pair_adv: &[f64], glyphs: &[u16; SLOT_COUNT]| {
            if glyphs[a] == 0 || glyphs[b] == 0 {
                return;
            }
            if !pair_adv[(a << 7) | b].is_nan() {
                return;
            }
            let bit_ix = a * SLOT_COUNT + b;
            let word = bit_ix >> 6;
            let mask = 1u64 << (bit_ix & 63);
            if (seen_bits[word] & mask) == 0 {
                seen_bits[word] |= mask;
                missing.push((a as u8, b as u8));
            }
        };

        if !self.digits_promoted && self.miss_lines >= 1 && saw_digit_pair {
            let d0 = (b'0' - ASCII_BASE) as usize;
            let d9 = (b'9' - ASCII_BASE) as usize;
            let seps = [
                b' ', b'.', b',', b':', b'-', b'%', b')', b']', b'$', b'+', b'#', b'(', b'[',
            ];
            for a in d0..=d9 {
                for b in d0..=d9 {
                    add_pair(a, b, &self.pair_adv, &self.glyphs);
                }
                for &sep in &seps {
                    let s = (sep - ASCII_BASE) as usize;
                    add_pair(a, s, &self.pair_adv, &self.glyphs);
                    add_pair(s, a, &self.pair_adv, &self.glyphs);
                }
            }
            self.digits_promoted = true;
        }

        if !self.lowercase_promoted && self.miss_lines >= 3 && saw_lower_pair {
            let a0 = (b'a' - ASCII_BASE) as usize;
            let z0 = (b'z' - ASCII_BASE) as usize;
            for a in a0..=z0 {
                for b in a0..=z0 {
                    add_pair(a, b, &self.pair_adv, &self.glyphs);
                }
            }
            self.lowercase_promoted = true;
        }

        self.measure_pair_chunks(&missing);
        self.miss_lines = self.miss_lines.saturating_add(1);
        true
    }

    fn measure_pair_chunks(&mut self, pairs: &[(u8, u8)]) {
        let font_ref = self.ct_font.as_concrete_TypeRef().cast();
        let mut buf = String::new();

        for chunk in pairs.chunks(PAIR_CHUNK_SIZE) {
            buf.clear();
            buf.reserve(chunk.len() * 4);
            for &(a, b) in chunk {
                self.pair_adv[((a as usize) << 7) | (b as usize)] = f64::INFINITY;
                buf.push(slot_to_char(a as usize));
                buf.push(slot_to_char(b as usize));
                buf.push('\n');
            }

            let mut string = CFMutableAttributedString::new();
            string.replace_str(&CFString::new(&buf), CFRange::init(0, 0));
            let char_len = string.char_len();
            unsafe {
                string.set_attribute(
                    CFRange::init(0, char_len),
                    kCTFontAttributeName,
                    &self.ct_font,
                );
            }
            let line = CTLine::new_with_attributed_string(string.as_concrete_TypeRef());

            for run in line.glyph_runs().into_iter() {
                let Some(attrs) = run.attributes() else {
                    continue;
                };
                let attr = unsafe { attrs.get(kCTFontAttributeName) };
                if attr.as_CFTypeRef() != font_ref {
                    continue;
                }
                let run_glyphs = run.glyphs();
                let run_positions = run.positions();
                let run_indices = run.string_indices();
                let cnt = run_glyphs.len();
                let mut k = 0;
                while k + 1 < cnt {
                    let i0 = run_indices[k];
                    if i0 >= 0 && i0 % 3 == 0 && run_indices[k + 1] == i0 + 1 {
                        let p = (i0 / 3) as usize;
                        if p < chunk.len() && (k + 2 == cnt || run_indices[k + 2] >= i0 + 2) {
                            let (a, b) = chunk[p];
                            let a_ix = a as usize;
                            let b_ix = b as usize;
                            if run_glyphs[k] == self.glyphs[a_ix]
                                && run_glyphs[k + 1] == self.glyphs[b_ix]
                                && run_positions[k].y == 0.0
                                && run_positions[k + 1].y == 0.0
                            {
                                let step = (run_positions[k + 1].x - run_positions[k].x) as f64;
                                if step.is_finite() {
                                    self.pair_adv[(a_ix << 7) | b_ix] = step;
                                }
                            }
                        }
                        k += 2;
                    } else {
                        k += 1;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::AppleTextSystem;
    use gpui::{
        FontFallbacks, FontFeatures, FontId, FontRun, GlyphId, PlatformTextSystem, font, px,
    };
    use std::sync::Arc;

    #[test]
    fn fast_ascii_shaper_matches_coretext_exactly() {
        let fonts = AppleTextSystem::new();
        fonts
            .add_fonts(vec![
                include_bytes!("../../gpui/resources/fonts/lilex/Lilex-Regular.ttf")
                    .as_slice()
                    .into(),
            ])
            .unwrap();
        let cold_para: String = (0..18)
            .map(|i| {
                format!(
                    "Sentence {i}: GPUI lays out multi-paragraph rich text with fast word wrapping and glyph positioning across variable-width fonts. "
                )
            })
            .collect();
        let samples = [
            "Hamburgefonstiv 0123 Wafer",
            "AVAWAY fi ffi 12.5 office",
            "Photo_00042.png \u{00B7} 4.2 MB",
            "Item #00042 \u{2014} system file entry",
            "Tab Row #0042 \u{2014} ardia.dev/docs/performance",
            "12:34:56 A:B 0xFF 1-2",
            "a",
            ">>> != -> ===",
            cold_para.as_str(),
        ];

        for (family, size) in [
            (".SystemUIFont", 11.0),
            (".SystemUIFont", 13.0),
            (".SystemUIFont", 17.0),
            (".SystemUIFont", 22.0),
            ("Helvetica", 16.0),
            ("Times", 16.0),
            ("Menlo", 14.0),
            ("Lilex", 16.0),
        ] {
            let font_id = fonts.font_id(&font(family)).unwrap();
            for sample in samples {
                let runs = [FontRun {
                    len: sample.len(),
                    font_id,
                }];
                let fast = fonts.shape_line(sample, px(size), &runs);
                let fast2 = fonts.shape_line(sample, px(size), &runs);
                let ref_layout = fonts.shape_line_coretext(sample, px(size), &runs);
                for actual in [fast, fast2] {
                    assert_eq!(actual.len, ref_layout.len, "{family}@{size} {sample:?}");
                    assert_eq!(
                        actual.ascent, ref_layout.ascent,
                        "{family}@{size} {sample:?}"
                    );
                    assert_eq!(
                        actual.descent, ref_layout.descent,
                        "{family}@{size} {sample:?}"
                    );
                    assert!(
                        (f32::from(actual.width) - f32::from(ref_layout.width)).abs() <= 1e-4,
                        "{family}@{size} {sample:?}: actual={:?} ref={:?}",
                        actual.width,
                        ref_layout.width
                    );
                    assert_eq!(
                        actual.runs.len(),
                        ref_layout.runs.len(),
                        "{family}@{size} {sample:?}"
                    );
                    for (r1, r2) in actual.runs.iter().zip(&ref_layout.runs) {
                        assert_eq!(r1.font_id, r2.font_id, "{family}@{size} {sample:?}");
                        assert_eq!(
                            r1.glyphs.len(),
                            r2.glyphs.len(),
                            "{family}@{size} {sample:?}"
                        );
                        for (g1, g2) in r1.glyphs.iter().zip(&r2.glyphs) {
                            assert_eq!(g1.id, g2.id, "{family}@{size} {sample:?} idx={}", g1.index);
                            assert_eq!(g1.index, g2.index, "{family}@{size} {sample:?}");
                            assert_eq!(g1.is_emoji, g2.is_emoji, "{family}@{size} {sample:?}");
                            assert!(
                                (f32::from(g1.position.x) - f32::from(g2.position.x)).abs() <= 1e-4,
                                "{family}@{size} {sample:?} idx={}: actual={:?} ref={:?}",
                                g1.index,
                                g1.position.x,
                                g2.position.x
                            );
                            assert_eq!(g1.position.y, g2.position.y, "{family}@{size} {sample:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn font_kit_weights_match_the_core_text_table() {
        use super::font_kit_css_weight;
        assert_eq!(font_kit_css_weight(0.0), 400.0);
        assert_eq!(font_kit_css_weight(0.3), 600.0);
        assert!((font_kit_css_weight(0.23) - 530.0).abs() < 0.01);
        assert_eq!(font_kit_css_weight(-1.0), 100.0);
        assert_eq!(font_kit_css_weight(1.0), 1000.0);
    }

    #[test]
    fn descriptor_matching_agrees_with_loaded_faces() {
        let fonts = AppleTextSystem::new();
        for name in [".SystemUIFont", "Helvetica Neue", "Menlo"] {
            let family = fonts.0.write().load_family(&name.into()).unwrap();
            for ((name, face), properties) in family.faces.iter().zip(&family.properties) {
                let loaded = face.load().unwrap();
                let expected = crate::fast::font_traits::properties(&loaded);
                assert_eq!(properties.style, expected.style, "{name}");
                assert_eq!(properties.weight, expected.weight, "{name}");
                assert!(
                    (properties.stretch.0 - expected.stretch.0).abs() < 0.0001,
                    "{name}"
                );
            }
        }
    }

    #[test]
    fn owned_application_font_is_available_without_a_system_face() {
        let fonts = AppleTextSystem::new();
        let bytes = include_bytes!("../../gpui/resources/fonts/lilex/Lilex-Regular.ttf");
        fonts
            .add_fonts(vec![std::borrow::Cow::Owned(bytes.to_vec())])
            .unwrap();
        let request = font("Lilex");
        let id = fonts.font_id(&request).unwrap();
        assert!(fonts.glyph_for_char(id, 'A').is_some());
        #[cfg(target_os = "macos")]
        assert_eq!(fonts.system_font_faces(&request.family).count(), 0);
    }

    #[test]
    fn system_family_materializes_only_selected_faces() {
        let fonts = AppleTextSystem::new();
        let mut request = font(".SystemUIFont");
        let regular = fonts.font_id(&request).unwrap();
        assert_eq!(fonts.0.read().fonts.len(), 1);
        assert!(fonts.0.read().families[&request.family].faces.len() > 2);
        request.weight = gpui::FontWeight::BOLD;
        let bold = fonts.font_id(&request).unwrap();
        assert_ne!(regular, bold);
        assert_eq!(fonts.0.read().fonts.len(), 2);
        request.weight = gpui::FontWeight(699.);
        assert_eq!(fonts.font_id(&request).unwrap(), bold);
        assert_eq!(fonts.0.read().fonts.len(), 2);
    }

    #[test]
    fn test_reload_family_with_features_and_fallbacks() {
        let fonts = AppleTextSystem::new();
        let mut font = font("Helvetica");
        let original_id = fonts.font_id(&font).unwrap();
        font.features = FontFeatures::disable_ligatures();
        font.fallbacks = Some(FontFallbacks(Arc::new(vec!["Times".into()])));
        let configured_id = fonts.font_id(&font).unwrap();
        assert_ne!(original_id, configured_id);
        assert_eq!(fonts.font_id(&font).unwrap(), configured_id);
        assert!(fonts.glyph_for_char(configured_id, 'm').is_some());
        let layout = fonts.layout_line(
            "office",
            px(16.),
            &[FontRun {
                font_id: configured_id,
                len: 6,
            }],
        );
        assert_eq!(layout.len, 6);
        assert!(!layout.runs.is_empty());
    }

    #[test]
    fn test_layout_line_sets_a_lone_run_at_its_exact_size() {
        use core_foundation::attributed_string::CFMutableAttributedString;
        use core_foundation::base::{CFRange, TCFType};
        use core_foundation::string::CFString;
        use core_text::line::CTLine;
        use core_text::string_attributes::kCTFontAttributeName;

        let fonts = AppleTextSystem::new();
        let font_id = fonts.font_id(&font(".SystemUIFont")).unwrap();
        let text = "Hamburgefonstiv 0123 Wafer";
        let bom = "\u{feff}";
        let with_bom = format!("{bom}{text}");
        for size in [11., 17., 22.] {
            let exact = fonts.0.read().fonts[font_id.0]
                .native_font()
                .clone_with_font_size(size as f64);
            let mut string = CFMutableAttributedString::new();
            string.replace_str(&CFString::new(text), CFRange::init(0, 0));
            let range = CFRange::init(0, string.char_len());
            unsafe { string.set_attribute(range, kCTFontAttributeName, &exact) };
            let line = CTLine::new_with_attributed_string(string.as_concrete_TypeRef());
            let width = line.get_typographic_bounds().width as f32;

            let layout = fonts.layout_line(
                text,
                px(size),
                &[FontRun {
                    font_id,
                    len: text.len(),
                }],
            );
            assert_eq!(f32::from(layout.width), width, "{size} px");

            // replace_str drops a leading BOM, so its run must not count as the previous run.
            let layout = fonts.layout_line(
                &with_bom,
                px(size),
                &[
                    FontRun {
                        font_id,
                        len: bom.len(),
                    },
                    FontRun {
                        font_id,
                        len: text.len(),
                    },
                ],
            );
            assert_eq!(f32::from(layout.width), width, "{size} px after a BOM run");
        }
    }

    #[test]
    fn test_layout_line_breaks_ligatures_between_runs() {
        let fonts = AppleTextSystem::new();
        fonts
            .add_fonts(vec![
                include_bytes!("../../gpui/resources/fonts/lilex/Lilex-Regular.ttf")
                    .as_slice()
                    .into(),
            ])
            .unwrap();
        let glyphs = |text: &str, runs: &[(FontId, usize)]| -> Vec<GlyphId> {
            let runs = runs
                .iter()
                .map(|&(font_id, len)| FontRun { font_id, len })
                .collect::<Vec<_>>();
            fonts
                .layout_line(text, px(16.), &runs)
                .runs
                .iter()
                .flat_map(|run| run.glyphs.iter().map(|glyph| glyph.id))
                .collect()
        };

        let lilex = fonts.font_id(&font("Lilex")).unwrap();
        let gt = glyphs(">", &[(lilex, 1)])[0];
        assert_ne!(glyphs(">>>", &[(lilex, 3)]), vec![gt; 3], ">>> as one run");
        assert_eq!(
            glyphs(">>>", &[(lilex, 1), (lilex, 1), (lilex, 1)]),
            vec![gt; 3]
        );
        let mut split = glyphs(">>", &[(lilex, 2)]);
        split.push(gt);
        assert_eq!(glyphs(">>>", &[(lilex, 2), (lilex, 1)]), split);
        let mut split = vec![gt];
        split.extend(glyphs(">>", &[(lilex, 2)]));
        assert_eq!(glyphs(">>>", &[(lilex, 1), (lilex, 2)]), split);

        // Distinct font ids that resolve to the same font.
        let zed_mono = fonts.font_id(&font(".ZedMono")).unwrap();
        let mut no_fallbacks = font("Lilex");
        no_fallbacks.fallbacks = Some(FontFallbacks(Arc::new(Vec::new())));
        let no_fallbacks = fonts.font_id(&no_fallbacks).unwrap();
        for other in [zed_mono, no_fallbacks] {
            assert_ne!(lilex, other);
            assert_eq!(
                glyphs(">>>", &[(lilex, 1), (other, 1), (lilex, 1)]),
                vec![gt; 3]
            );
        }

        // Empty runs between two runs of one font.
        let times = fonts.font_id(&font("Times")).unwrap();
        let helvetica = fonts.font_id(&font("Helvetica")).unwrap();
        let system = fonts.font_id(&font(".SystemUIFont")).unwrap();
        let mut split = glyphs("f", &[(times, 1)]);
        split.extend(glyphs("i", &[(times, 1)]));
        assert_ne!(glyphs("fi", &[(times, 2)]), split, "fi as one run");
        assert_eq!(
            glyphs("fi", &[(times, 1), (helvetica, 0), (system, 0), (times, 1)]),
            split
        );

        // Runs of different fonts that both fall back to Geeza Pro for Arabic.
        assert_eq!(glyphs("لا", &[(helvetica, 4)]).len(), 1, "لا as one run");
        assert_eq!(glyphs("لا", &[(helvetica, 2), (times, 2)]).len(), 2);
    }

    #[test]
    fn test_layout_line_bom_char() {
        let fonts = AppleTextSystem::new();
        let font_id = fonts.font_id(&font("Helvetica")).unwrap();
        let line = "\u{feff}";
        let mut style = FontRun {
            font_id,
            len: line.len(),
        };

        let layout = fonts.layout_line(line, px(16.), &[style]);
        assert_eq!(layout.len, line.len());
        assert!(layout.runs.is_empty());

        let line = "a\u{feff}b";
        style.len = line.len();
        let layout = fonts.layout_line(line, px(16.), &[style]);
        assert_eq!(layout.len, line.len());
        assert_eq!(layout.runs.len(), 1);
        assert_eq!(layout.runs[0].glyphs.len(), 2);
        assert_eq!(layout.runs[0].glyphs[0].id, GlyphId(68u32)); // a
        // There's no glyph for \u{feff}
        assert_eq!(layout.runs[0].glyphs[1].id, GlyphId(69u32)); // b

        let line = "\u{feff}ab";
        let font_runs = &[
            FontRun {
                len: "\u{feff}".len(),
                font_id,
            },
            FontRun {
                len: "ab".len(),
                font_id,
            },
        ];
        let layout = fonts.layout_line(line, px(16.), font_runs);
        assert_eq!(layout.len, line.len());
        assert_eq!(layout.runs.len(), 1);
        assert_eq!(layout.runs[0].glyphs.len(), 2);
        // There's no glyph for \u{feff}
        assert_eq!(layout.runs[0].glyphs[0].id, GlyphId(68u32)); // a
        assert_eq!(layout.runs[0].glyphs[1].id, GlyphId(69u32)); // b
    }

    #[test]
    fn test_layout_line_zwnj_insertion() {
        let fonts = AppleTextSystem::new();
        let font_id = fonts.font_id(&font("Helvetica")).unwrap();

        let text = "hello world";
        let font_runs = &[
            FontRun { font_id, len: 5 }, // "hello"
            FontRun { font_id, len: 6 }, // " world"
        ];

        let layout = fonts.layout_line(text, px(16.), font_runs);
        assert_eq!(layout.len, text.len());

        for run in &layout.runs {
            for glyph in &run.glyphs {
                assert!(
                    glyph.index < text.len(),
                    "Glyph index {} is out of bounds for text length {}",
                    glyph.index,
                    text.len()
                );
            }
        }

        // Test with different font runs - should not insert ZWNJ
        let font_id2 = fonts.font_id(&font("Times")).unwrap_or(font_id);
        let font_runs_different = &[
            FontRun { font_id, len: 5 }, // "hello"
            // " world"
            FontRun {
                font_id: font_id2,
                len: 6,
            },
        ];

        let layout2 = fonts.layout_line(text, px(16.), font_runs_different);
        assert_eq!(layout2.len, text.len());

        for run in &layout2.runs {
            for glyph in &run.glyphs {
                assert!(
                    glyph.index < text.len(),
                    "Glyph index {} is out of bounds for text length {}",
                    glyph.index,
                    text.len()
                );
            }
        }
    }

    #[test]
    fn test_layout_line_zwnj_edge_cases() {
        let fonts = AppleTextSystem::new();
        let font_id = fonts.font_id(&font("Helvetica")).unwrap();

        let text = "hello";
        let font_runs = &[FontRun { font_id, len: 5 }];
        let layout = fonts.layout_line(text, px(16.), font_runs);
        assert_eq!(layout.len, text.len());

        let text = "abc";
        let font_runs = &[
            FontRun { font_id, len: 1 }, // "a"
            FontRun { font_id, len: 1 }, // "b"
            FontRun { font_id, len: 1 }, // "c"
        ];
        let layout = fonts.layout_line(text, px(16.), font_runs);
        assert_eq!(layout.len, text.len());

        for run in &layout.runs {
            for glyph in &run.glyphs {
                assert!(
                    glyph.index < text.len(),
                    "Glyph index {} is out of bounds for text length {}",
                    glyph.index,
                    text.len()
                );
            }
        }

        // Test with empty text
        let text = "";
        let font_runs = &[];
        let layout = fonts.layout_line(text, px(16.), font_runs);
        assert_eq!(layout.len, 0);
        assert!(layout.runs.is_empty());
    }

    #[test]
    fn eight_simultaneous_ui_font_sizes_stay_in_the_thread_cache() {
        let fonts = AppleTextSystem::new();
        let font_id = fonts.font_id(&font("Helvetica")).unwrap();
        let sizes = [10., 11., 12., 13., 14., 15., 16., 18.];
        let text = "Sidebar row";
        let runs = [FontRun {
            font_id,
            len: text.len(),
        }];
        for _ in 0..3 {
            for size in sizes {
                fonts.layout_line(text, px(size), &runs);
            }
        }
        let cached = super::TLS_ASCII_TABLES.with_borrow(|entries| {
            entries
                .keys()
                .filter(|(instance, generation, id, _)| {
                    *instance == fonts.3
                        && *generation == fonts.2.load(std::sync::atomic::Ordering::Acquire)
                        && *id == font_id
                })
                .map(|(_, _, _, size)| f32::from_bits(size))
                .collect::<Vec<_>>()
        });
        for size in sizes {
            assert!(
                cached.contains(&size),
                "{size}px fell out of the thread cache: {cached:?}"
            );
        }
    }

    #[test]
    fn glyphs_rasterize_from_the_kept_sized_font_exactly_as_from_a_fresh_one() {
        use gpui::{FontStyle, RenderGlyphParams, point};
        let fonts = AppleTextSystem::new();
        for style in [FontStyle::Normal, FontStyle::Italic] {
            let mut request = font("Helvetica");
            request.style = style;
            let font_id = fonts.font_id(&request).unwrap();
            let glyph_id = fonts.glyph_for_char(font_id, 'R').unwrap();
            for (subpixel_variant, dilation) in [(point(0, 0), 0), (point(2, 0), 3)] {
                let params = RenderGlyphParams {
                    font_id,
                    glyph_id,
                    font_size: px(13.),
                    subpixel_variant,
                    scale_factor: 2.,
                    is_emoji: false,
                    subpixel_rendering: false,
                    dilation,
                };
                let bounds = fonts.glyph_raster_bounds(&params).unwrap();
                let kept = fonts.rasterize_glyph(&params, bounds).unwrap();
                assert!(
                    fonts.0.read().sized_fonts.lock().contains(font_id, px(13.)),
                    "rasterizing made a throwaway font instead of reusing the kept one"
                );
                let fresh = {
                    let state = fonts.0.read();
                    crate::fast::synthetic_italic::sized(
                        &state.fonts[font_id.0],
                        13.,
                        state.registered_faces[font_id.0].synthetic,
                    )
                };
                let expected =
                    super::AppleTextSystemState::rasterize_glyph(&fresh, &params, bounds).unwrap();
                assert_eq!(kept, expected);
                assert!(kept.1.iter().any(|&coverage| coverage > 0));
            }
        }
    }
}
