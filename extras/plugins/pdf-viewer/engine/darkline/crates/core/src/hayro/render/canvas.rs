//! The drawing surface the renderer talks to: a vello_cpu `RenderContext` when drawing, or a
//! [`super::record::Recorder`] when building a display list. (The same split a GPU backend
//! would use: vello_gpu's scene has the same drawing API.)

use vello_cpu::filter_effects::Filter;
use vello_cpu::kurbo::{Affine, BezPath, Point, Rect, Stroke};
use vello_cpu::peniko::{BlendMode, Fill};
use vello_cpu::{Mask, PaintType, Pixmap, RenderContext, RenderSettings, Resources, Tint};

pub(crate) trait Canvas {
    fn width(&self) -> u16;
    fn height(&self) -> u16;
    fn set_transform(&mut self, t: Affine);
    fn transform(&self) -> &Affine;
    fn set_fill_rule(&mut self, f: Fill);
    fn fill_rule(&self) -> &Fill;
    fn set_paint_dyn(&mut self, p: PaintType);
    fn set_paint_transform(&mut self, t: Affine);
    fn set_stroke(&mut self, s: Stroke);
    fn stroke(&self) -> &Stroke;
    fn set_blend_mode(&mut self, b: BlendMode);
    fn blend_mode(&self) -> BlendMode;
    fn set_tint(&mut self, t: Option<Tint>);
    fn set_aliasing_threshold(&mut self, a: Option<u8>);
    fn fill_path(&mut self, p: &BezPath);
    fn stroke_path(&mut self, p: &BezPath);
    fn fill_rect(&mut self, r: &Rect);
    fn push_clip_path(&mut self, p: &BezPath);
    fn push_clip_rect(&mut self, r: &Rect);
    fn pop_clip(&mut self);
    fn push_layer(&mut self, clip: Option<&BezPath>, blend: Option<BlendMode>, opacity: Option<f32>, mask: Option<Mask>, filter: Option<Filter>);
    fn pop_layer(&mut self);
    fn set_mask(&mut self, m: Mask);
    fn reset_mask(&mut self);
    fn reset_filter_effect(&mut self);
    fn take_current_state(&mut self);
    fn render_settings(&self) -> &RenderSettings;
    /// Finish drawing (only meaningful on a `RenderContext`).
    fn flush(&mut self);
    /// Rasterise into `pix` (only meaningful on a `RenderContext`).
    fn render_to(&mut self, pix: &mut Pixmap, res: &mut Resources);
    /// Building a display list: work that needs a raster the size of the whole target
    /// (soft masks, pattern stencils) can't be recorded, so the renderer reports it instead.
    fn recording(&self) -> bool {
        false
    }
    fn unsupported(&mut self, _what: &'static str) {}
    /// Whether a recording can't take `bytes` more (it gives up, too big) or has given up
    /// already; drawing always can.
    fn cannot_hold(&mut self, _bytes: usize) -> bool {
        false
    }
    /// What a recording holds can't be replayed at another scale (made at this one's pixels).
    fn scale_bound(&mut self) {}
    /// A glyph a recording keeps for any scale (only called on recordings): `ppem` when it
    /// could be hinted.
    fn record_glyph(&mut self, _g: super::record::GlyphOp, _ppem: Option<f64>) {}
    /// A stroke given by what the content asked for: its device width (and the minimum it's
    /// widened to) is worked out for the current transform, so a recording replays it at any scale.
    fn set_stroke_spec(&mut self, s: &super::path::StrokeSpec) {
        let stroke = s.stroke(self.transform());
        self.set_stroke(stroke);
    }
    /// A native gradient's paint transform, from the path transform's `inverse` and the
    /// gradient's device transform (offset by half a device pixel); a recording keeps both, to
    /// work it out at another scale.
    fn set_gradient_transform(&mut self, inverse: Affine, gradient: Affine) {
        self.set_paint_transform(inverse * Affine::translate((-0.5, -0.5)) * gradient);
    }
    /// A single-segment stroke (from `ends`) filled as its outline for the current stroke; a
    /// recording keeps the ends too, to work the outline out again at another scale.
    fn fill_segment(&mut self, _ends: [Point; 2], outline: &BezPath) {
        self.fill_path(outline);
    }
}

impl dyn Canvas + '_ {
    pub(crate) fn set_paint(&mut self, p: impl Into<PaintType>) {
        self.set_paint_dyn(p.into());
    }
}

impl Canvas for RenderContext {
    fn width(&self) -> u16 { RenderContext::width(self) }
    fn height(&self) -> u16 { RenderContext::height(self) }
    fn set_transform(&mut self, t: Affine) { RenderContext::set_transform(self, t) }
    fn transform(&self) -> &Affine { RenderContext::transform(self) }
    fn set_fill_rule(&mut self, f: Fill) { RenderContext::set_fill_rule(self, f) }
    fn fill_rule(&self) -> &Fill { RenderContext::fill_rule(self) }
    fn set_paint_dyn(&mut self, p: PaintType) { RenderContext::set_paint(self, p) }
    fn set_paint_transform(&mut self, t: Affine) { RenderContext::set_paint_transform(self, t) }
    fn set_stroke(&mut self, s: Stroke) { RenderContext::set_stroke(self, s) }
    fn stroke(&self) -> &Stroke { RenderContext::stroke(self) }
    fn set_blend_mode(&mut self, b: BlendMode) { RenderContext::set_blend_mode(self, b) }
    fn blend_mode(&self) -> BlendMode { RenderContext::blend_mode(self) }
    fn set_tint(&mut self, t: Option<Tint>) { RenderContext::set_tint(self, t) }
    fn set_aliasing_threshold(&mut self, a: Option<u8>) { RenderContext::set_aliasing_threshold(self, a) }
    fn fill_path(&mut self, p: &BezPath) { RenderContext::fill_path(self, p) }
    fn stroke_path(&mut self, p: &BezPath) { RenderContext::stroke_path(self, p) }
    fn fill_rect(&mut self, r: &Rect) { RenderContext::fill_rect(self, r) }
    fn push_clip_path(&mut self, p: &BezPath) { RenderContext::push_clip_path(self, p) }
    fn push_clip_rect(&mut self, r: &Rect) { RenderContext::push_clip_rect(self, r) }
    fn pop_clip(&mut self) { RenderContext::pop_clip(self) }
    fn push_layer(&mut self, clip: Option<&BezPath>, blend: Option<BlendMode>, opacity: Option<f32>, mask: Option<Mask>, filter: Option<Filter>) {
        RenderContext::push_layer(self, clip, blend, opacity, mask, filter)
    }
    fn pop_layer(&mut self) { RenderContext::pop_layer(self) }
    fn set_mask(&mut self, m: Mask) { RenderContext::set_mask(self, m) }
    fn reset_mask(&mut self) { RenderContext::reset_mask(self) }
    fn reset_filter_effect(&mut self) { RenderContext::reset_filter_effect(self) }
    fn take_current_state(&mut self) { RenderContext::take_current_state(self); }
    fn render_settings(&self) -> &RenderSettings { RenderContext::render_settings(self) }
    fn flush(&mut self) { RenderContext::flush(self) }
    fn render_to(&mut self, pix: &mut Pixmap, res: &mut Resources) { RenderContext::render(self, pix, res) }
}

/// A `RenderContext` that remembers its open clips and layers, so a render stopped part-way
/// (see `Guard`) can be closed and still rasterised.
pub(crate) struct Tracked<'a> {
    pub(crate) ctx: &'a mut RenderContext,
    /// Open groups: true for a layer, false for a clip.
    open: Vec<bool>,
}

impl<'a> Tracked<'a> {
    pub(crate) fn new(ctx: &'a mut RenderContext) -> Self {
        Self { ctx, open: Vec::new() }
    }

    /// Close whatever a stopped render left open.
    pub(crate) fn close_all(&mut self) {
        while let Some(layer) = self.open.pop() {
            if layer { self.ctx.pop_layer() } else { self.ctx.pop_clip() }
        }
    }
}

impl Canvas for Tracked<'_> {
    fn width(&self) -> u16 { self.ctx.width() }
    fn height(&self) -> u16 { self.ctx.height() }
    fn set_transform(&mut self, t: Affine) { self.ctx.set_transform(t) }
    fn transform(&self) -> &Affine { self.ctx.transform() }
    fn set_fill_rule(&mut self, f: Fill) { self.ctx.set_fill_rule(f) }
    fn fill_rule(&self) -> &Fill { self.ctx.fill_rule() }
    fn set_paint_dyn(&mut self, p: PaintType) { self.ctx.set_paint(p) }
    fn set_paint_transform(&mut self, t: Affine) { self.ctx.set_paint_transform(t) }
    fn set_stroke(&mut self, s: Stroke) { self.ctx.set_stroke(s) }
    fn stroke(&self) -> &Stroke { self.ctx.stroke() }
    fn set_blend_mode(&mut self, b: BlendMode) { self.ctx.set_blend_mode(b) }
    fn blend_mode(&self) -> BlendMode { self.ctx.blend_mode() }
    fn set_tint(&mut self, t: Option<Tint>) { self.ctx.set_tint(t) }
    fn set_aliasing_threshold(&mut self, a: Option<u8>) { self.ctx.set_aliasing_threshold(a) }
    fn fill_path(&mut self, p: &BezPath) { self.ctx.fill_path(p) }
    fn stroke_path(&mut self, p: &BezPath) { self.ctx.stroke_path(p) }
    fn fill_rect(&mut self, r: &Rect) { self.ctx.fill_rect(r) }
    fn push_clip_path(&mut self, p: &BezPath) { self.open.push(false); self.ctx.push_clip_path(p) }
    fn push_clip_rect(&mut self, r: &Rect) { self.open.push(false); self.ctx.push_clip_rect(r) }
    fn pop_clip(&mut self) { self.open.pop(); self.ctx.pop_clip() }
    fn push_layer(&mut self, clip: Option<&BezPath>, blend: Option<BlendMode>, opacity: Option<f32>, mask: Option<Mask>, filter: Option<Filter>) {
        self.open.push(true);
        self.ctx.push_layer(clip, blend, opacity, mask, filter)
    }
    fn pop_layer(&mut self) { self.open.pop(); self.ctx.pop_layer() }
    fn set_mask(&mut self, m: Mask) { self.ctx.set_mask(m) }
    fn reset_mask(&mut self) { self.ctx.reset_mask() }
    fn reset_filter_effect(&mut self) { self.ctx.reset_filter_effect() }
    fn take_current_state(&mut self) { self.ctx.take_current_state(); }
    fn render_settings(&self) -> &RenderSettings { self.ctx.render_settings() }
    fn flush(&mut self) { self.ctx.flush() }
    fn render_to(&mut self, pix: &mut Pixmap, res: &mut Resources) { self.ctx.render(pix, res) }
}
