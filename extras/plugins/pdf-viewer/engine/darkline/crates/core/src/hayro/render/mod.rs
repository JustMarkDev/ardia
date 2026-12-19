// Vendored from hayro 0.9.0 (https://github.com/LaurenzV/hayro, crate `hayro`), Copyright Laurenz
// Stampfl, Apache-2.0 OR MIT. Changes: the renderer draws through `canvas::Canvas` (a vello_cpu
// context or a display-list recorder), checks a `Guard` (cancellation and a drawing budget) on
// every device call, and refuses to rasterise full-target soft masks while recording (hayro draws a soft mask at the
// size of the whole target: a page at 8x would be gigabytes). Fidelity
// fixes: a small stencil mask painted with a pattern is filled as the outline
// of its set pixels (image.rs, `set_pixels`); a dash pattern finer than a tenth of a pixel is
// stroked solid (path.rs, backport of upstream #1748); a stroke with more than 100,000 dashes
// along it is dashed only where it crosses the target (path.rs, `visible_dashes`).
#![allow(dead_code, unused_imports, clippy::all)]

pub(crate) mod canvas;
pub(crate) mod record;

use canvas::Canvas;
use fearless_simd::Level;
use glyph_cache::GlyphCache;
use hayro_interpret::Device;
use hayro_interpret::FillRule;
use hayro_interpret::InterpreterCache;
use hayro_interpret::InterpreterSettings;
use hayro_interpret::font::{GlyphRun, HintingCache};
use hayro_interpret::hayro_syntax::Pdf;
use hayro_interpret::hayro_syntax::{max_decoded_len, with_max_decoded_len};
use hayro_interpret::hayro_syntax::page::Page;
use hayro_interpret::util::{RectExt, TransformExt};
use hayro_interpret::{BlendMode, Context, DrawMode, DrawProps, ImageDrawProps, SoftMask};
use hayro_interpret::{ClipPath, interpret_page};
use kurbo::{Affine, BezPath, Rect};
use pic_scale::Scaler;
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::ops::RangeInclusive;
use std::rc::Rc;


use vello_cpu::color::palette::css::{TRANSPARENT, WHITE};
use vello_cpu::color::{AlphaColor, Srgb};
use vello_cpu::peniko::{Compose, Fill, Mix};
use vello_cpu::{Mask, Pixmap, RenderContext, peniko};

mod clip;
mod glyph;
mod glyph_cache;
pub use glyph_cache::set_glyph_budget;
mod image;
mod mask;
mod paint;
mod path;
mod tiling;

type OutlineCache = FxHashMap<(u128, u32), Option<std::sync::Arc<BezPath>>>;

pub(crate) struct GlobalState {
    level: Level,
    outline_cache: Rc<RefCell<OutlineCache>>,
    glyph_cache: Rc<RefCell<GlyphCache>>,
    hinting_cache: HintingCache,
    scaler: Scaler,
    force_image_interpolation: bool,
    aliasing_threshold: Option<u8>,
    hinting: bool,
    glyph_caching: bool,
    pub(crate) guard: Guard,
}

/// Stops drawing once a render is cancelled or has drawn past its budget (path segments,
/// glyphs and image pixels, in rough units). The interpreter still walks the rest of the
/// content, but nothing more is drawn or allocated for it.
/// Cheap to clone: clones share one count, so the caller keeps a handle that survives the unwind.
#[derive(Clone)]
pub(crate) struct Guard(std::rc::Rc<GuardInner>);

pub(crate) struct GuardInner {
    cancel: Option<crate::render::CancelToken>,
    budget: u64,
    max_calls: u64,
    used: std::cell::Cell<u64>,
    calls: std::cell::Cell<u64>,
    pub(crate) exceeded: std::cell::Cell<bool>,
    pub(crate) cancelled: std::cell::Cell<bool>,
}

impl std::ops::Deref for Guard {
    type Target = GuardInner;
    fn deref(&self) -> &GuardInner {
        &self.0
    }
}

impl Guard {
    pub(crate) fn new(cancel: Option<crate::render::CancelToken>, budget: u64, max_calls: u64) -> Self {
        Self(std::rc::Rc::new(GuardInner { cancel, budget, max_calls, used: Default::default(), calls: Default::default(), exceeded: Default::default(), cancelled: Default::default() }))
    }

    /// Charge one drawing call of `units` work. When the render was cancelled or ran past
    /// its budget, interpretation stops: the rest of the content stream isn't even read. It
    /// unwinds with [`StopRender`] (no panic hook runs), which the raster code catches.
    fn charge(&self, units: u64) -> bool {
        if self.cancel.as_ref().is_some_and(|c| c.is_cancelled()) {
            self.cancelled.set(true);
        }
        let used = self.used.get() + units;
        let calls = self.calls.get() + 1;
        self.used.set(used);
        self.calls.set(calls);
        if used > self.budget || calls > self.max_calls {
            self.exceeded.set(true);
        }
        if self.exceeded.get() || self.cancelled.get() {
            std::panic::resume_unwind(Box::new(StopRender));
        }
        false
    }

    pub(crate) fn used(&self) -> (u64, u64) {
        (self.used.get(), self.calls.get())
    }

    /// The units left of the budget.
    fn left(&self) -> u64 {
        self.budget.saturating_sub(self.used.get())
    }
}

/// Drop the glyphs placed for lists replayed at other scales (an idle thread's).
pub(crate) fn trim_replayed_glyphs() {
    glyph_cache::trim_replayed();
}

/// Drop every thread's glyphs placed for lists replayed at other scales (memory pressure).
pub(crate) fn trim_all_replayed_glyphs() {
    glyph_cache::trim_all_replayed();
}

/// The unwind payload that ends an interpretation early.
pub(crate) struct StopRender;

impl GlobalState {
    pub(crate) fn new(cache: &RenderCache<'_>, settings: &RenderSettings, guard: Guard) -> Self {
        Self {
            guard,
            level: Level::new(),
            outline_cache: cache.outline_cache.clone(),
            glyph_cache: cache.glyph_cache.clone(),
            hinting_cache: cache.hinting_cache.clone(),
            scaler: Scaler::new(image::RESAMPLING_FUNCTION),
            force_image_interpolation: settings.force_image_interpolation,
            aliasing_threshold: settings.aliasing_threshold,
            hinting: settings.hinting,
            glyph_caching: settings.glyph_caching,
        }
    }
}

pub(crate) struct Renderer<'a> {
    global: &'a GlobalState,
    pub(crate) ctx: &'a mut dyn Canvas,
    pub(crate) inside_pattern: bool,
    pub(crate) soft_mask_cache: FxHashMap<u128, Mask>,
    pub(crate) in_type3_glyph: bool,
}

impl<'r> Renderer<'r> {
    pub(crate) fn new(ctx: &'r mut dyn Canvas, global: &'r GlobalState) -> Self {
        Self {
            global,
            ctx,
            inside_pattern: false,
            soft_mask_cache: FxHashMap::default(),
            in_type3_glyph: false,
        }
    }

    fn misses_target(&self, bbox: Rect) -> bool {
        let target = Rect::new(0.0, 0.0, self.ctx.width() as f64, self.ctx.height() as f64);
        !bbox.overlaps(target)
    }

    fn child_context(&self, width: u16, height: u16) -> RenderContext {
        let mut ctx =
            RenderContext::new_with(width, height, derive_settings(self.ctx.render_settings()));
        ctx.set_aliasing_threshold(self.global.aliasing_threshold);
        ctx
    }

    fn apply_draw_props(&mut self, props: &DrawProps<'_>) {
        self.ctx.set_transform(props.transform);
        self.apply_soft_mask(props.soft_mask.as_ref());
        self.ctx
            .set_blend_mode(convert_blend_mode(props.blend_mode));
    }

    fn apply_image_props(&mut self, props: &ImageDrawProps<'_>) {
        self.ctx.set_transform(props.transform);
        self.apply_soft_mask(props.soft_mask.as_ref());
        self.ctx
            .set_blend_mode(convert_blend_mode(props.blend_mode));
    }
}

impl<'a, 'r> Device<'a> for Renderer<'r> {
    fn draw_image(&mut self, image: hayro_interpret::Image<'a, '_>, props: ImageDrawProps<'a>) {
        // An image costs its pixels, 256 a unit, at most the decode limit's: no decode makes
        // more (past it an image decodes smaller or is refused). One past what's left of the
        // budget stopped the page there, blank after it (125 images declaring 900 M pixels each:
        // the third); it gets half of what's left instead, its decodes limited to that, so it's
        // drawn less sharp and the rest of the page is drawn. Only while that half is worth a
        // decode (16 KB past the 64 every image costs): a page of small images past the budget
        // stops as it did (73047 inline 16 x 16 stencils: drawn on, each decoded under a
        // limit of a few bytes was a canvas-sized mask, 8 GB in 14 s), and a page gets halves
        // for at most 16 images.
        const SMALLEST_SHARE: u64 = 64 + 64;
        let pixels = u64::from(image.width()) * u64::from(image.height());
        let units = 64 + pixels.min(max_decoded_len() as u64) / 256;
        let left = self.global.guard.left();
        let share = left / 2;
        if units <= left || share < SMALLEST_SHARE {
            if self.global.guard.charge(units) {
                return;
            }
            Self::draw_pdf_image(self, image, props);
        } else {
            if self.global.guard.charge(share) {
                return;
            }
            let bytes = usize::try_from((share - 64).saturating_mul(256)).unwrap_or(usize::MAX);
            with_max_decoded_len(bytes, || Self::draw_pdf_image(self, image, props));
        }
    }

    fn push_clip_path(&mut self, clip_path: &ClipPath) {
        Self::push_clip_path(self, clip_path);
    }

    fn push_clip_rect(&mut self, rect: &Rect) {
        Self::push_clip_rect(self, rect);
    }

    fn push_transparency_group(
        &mut self,
        opacity: f32,
        mask: Option<SoftMask<'a>>,
        blend_mode: BlendMode,
    ) {
        Self::push_transparency_group(self, opacity, mask, blend_mode);
    }

    fn pop_clip(&mut self) {
        Self::pop_clip(self);
    }

    fn pop_transparency_group(&mut self) {
        Self::pop_transparency_group(self);
    }

    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, draw_mode: &DrawMode) {
        if self.global.guard.charge(path.elements().len() as u64 + 1) {
            return;
        }
        Self::draw_path(self, path, props, draw_mode);
    }

    fn draw_rect(&mut self, rect: &Rect, props: DrawProps<'a>, draw_mode: &DrawMode) {
        if self.global.guard.charge(5) {
            return;
        }
        Self::draw_rect(self, rect, props, draw_mode);
    }

    fn draw_glyph_run(
        &mut self,
        glyph_run: &GlyphRun<'_, 'a>,
        props: DrawProps<'a>,
        draw_mode: &DrawMode,
    ) {
        if self.global.guard.charge(8 * glyph_run.glyphs().len() as u64) {
            return;
        }
        Self::draw_glyph_run(self, glyph_run, props, draw_mode);
    }
}

/// A cache used by the renderer.
///
/// Ideally, such a cache should be constructed once per PDF and then reused across
/// multiple render invocations on the same document.
// TODO: Allow clearing the cache.
#[derive(Default)]
pub struct RenderCache<'a> {
    pub(crate) interpreter_cache: InterpreterCache<'a>,
    pub(crate) outline_cache: Rc<RefCell<OutlineCache>>,
    pub(crate) glyph_cache: Rc<RefCell<GlyphCache>>,
    pub(crate) hinting_cache: HintingCache,
    /// The pages this thread drew last, detached (`raster::page`).
    pub(crate) pages: RefCell<Vec<(usize, Rc<Page<'a>>)>>,
}

impl<'a> RenderCache<'a> {
    /// Create a new render cache.
    pub fn new() -> Self {
        Self {
            interpreter_cache: InterpreterCache::new(),
            outline_cache: Rc::new(RefCell::new(FxHashMap::default())),
            glyph_cache: Rc::new(RefCell::new(GlyphCache::default())),
            hinting_cache: HintingCache::new(),
            pages: RefCell::default(),
        }
    }
}

/// Settings for rendering a page.
#[derive(Clone, Copy)]
pub struct RenderSettings {
    /// Whether all images should forcibly be rendered with bilinear interpolation.
    pub force_image_interpolation: bool,
    /// The aliasing threshold for fills and strokes.
    ///
    /// `None` (the default) enables anti-aliasing; `Some(threshold)` paints pixels
    /// whose coverage exceeds the threshold.
    pub aliasing_threshold: Option<u8>,
    /// Whether text should be hinted.
    pub hinting: bool,
    /// Whether rasterized glyphs should be cached and reused.
    pub glyph_caching: bool,
}

impl Default for RenderSettings {
    fn default() -> Self {
        Self {
            force_image_interpolation: false,
            aliasing_threshold: None,
            hinting: true,
            glyph_caching: true,
        }
    }
}

/// Interpret `page` and draw it into `ctx` with `transform` (page user space to target pixels).
pub(crate) fn render_into<'a>(
    page: &Page<'a>,
    cache: &RenderCache<'a>,
    interpreter_settings: &InterpreterSettings,
    render_settings: &RenderSettings,
    ctx: &mut dyn Canvas,
    transform: Affine,
    guard: Guard,
) {
    let target = Rect::new(0.0, 0.0, ctx.width() as f64, ctx.height() as f64);
    let mut state = Context::new(
        transform,
        target,
        &cache.interpreter_cache,
        page.xref(),
        interpreter_settings.clone(),
    );
    ctx.take_current_state();
    ctx.reset_mask();
    ctx.reset_filter_effect();
    ctx.set_aliasing_threshold(render_settings.aliasing_threshold);

    let global = GlobalState::new(cache, render_settings, guard);
    {
        let mut device = Renderer::new(ctx, &global);
        let crop_box = page.intersected_crop_box().to_kurbo();
        let [a, b, c, d, _, _] = transform.as_coeffs();
        let axis_aligned = (b == 0.0 && c == 0.0) || (a == 0.0 && d == 0.0);
        let mapped_crop_box = transform
            .transform_rect_bbox(crop_box)
            .inflate(1.0 / 256.0, 1.0 / 256.0);
        let clip_crop_box = !axis_aligned || !mapped_crop_box.contains_rect(target);

        if clip_crop_box {
            device.ctx.set_transform(transform);
            device.ctx.push_clip_rect(&crop_box);
        }

        interpret_page(page, &mut state, &mut device);

        if clip_crop_box {
            device.pop_clip();
        }
    }
}

pub(crate) fn derive_settings(settings: &vello_cpu::RenderSettings) -> vello_cpu::RenderSettings {
    vello_cpu::RenderSettings {
        num_threads: 0,
        ..*settings
    }
}

fn convert_fill_rule(fill_rule: FillRule) -> Fill {
    match fill_rule {
        FillRule::NonZero => Fill::NonZero,
        FillRule::EvenOdd => Fill::EvenOdd,
    }
}

fn convert_blend_mode(blend_mode: BlendMode) -> peniko::BlendMode {
    let mix = match blend_mode {
        BlendMode::Normal => Mix::Normal,
        BlendMode::Multiply => Mix::Multiply,
        BlendMode::Screen => Mix::Screen,
        BlendMode::Overlay => Mix::Overlay,
        BlendMode::Darken => Mix::Darken,
        BlendMode::Lighten => Mix::Lighten,
        BlendMode::ColorDodge => Mix::ColorDodge,
        BlendMode::ColorBurn => Mix::ColorBurn,
        BlendMode::HardLight => Mix::HardLight,
        BlendMode::SoftLight => Mix::SoftLight,
        BlendMode::Difference => Mix::Difference,
        BlendMode::Exclusion => Mix::Exclusion,
        BlendMode::Hue => Mix::Hue,
        BlendMode::Saturation => Mix::Saturation,
        BlendMode::Color => Mix::Color,
        BlendMode::Luminosity => Mix::Luminosity,
    };

    peniko::BlendMode::new(mix, Compose::SrcOver)
}
