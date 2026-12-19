//! Display lists: a page interpreted once at a scale, kept as drawing operations with their
//! device-space bounds, then replayed for any tile, skipping what the tile doesn't touch.
//!
//! Interpreting a heavy page (a USGS map: about 1 M path segments) costs tens of milliseconds;
//! without a list every tile paid it again. Recording happens after hayro's own logic (fonts,
//! colour, images decoded and resampled, glyph bitmaps cached), so a replay is only
//! rasterisation. A list is tied to its scale where hinting or image resampling depend on it;
//! one that isn't serves larger scales too (`DisplayList::serves`).

use super::canvas::Canvas;
use std::collections::HashSet;
use std::sync::Arc;
use vello_cpu::filter_effects::Filter;
use vello_cpu::kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape, Stroke};
use vello_cpu::peniko::color::{AlphaColor, Srgb};
use vello_cpu::peniko::{BlendMode, Fill};
use vello_cpu::{ImageSource, Mask, PaintType, Pixmap, RenderSettings, Resources, Tint};

#[derive(Clone)]
enum Op {
    Transform(Affine),
    FillRule(Fill),
    /// Most paints, inline. Others (gradients, images: 160 bytes) and strokes are boxed so an
    /// item takes 96 bytes, not 200 (a map's list: 428k items).
    Solid(AlphaColor<Srgb>),
    Paint(Box<PaintType>),
    PaintTransform(Affine),
    /// A native gradient's paint transform (`Canvas::set_gradient_transform`).
    GradientTransform(Box<(Affine, Affine)>),
    Stroke(Box<Stroke>),
    /// A stroke worked out for the transform it's replayed with (`Canvas::set_stroke_spec`).
    StrokeSpec(Box<super::path::StrokeSpec>),
    Blend(BlendMode),
    Tint(Option<Tint>),
    Aliasing(Option<u8>),
    ResetMask,
    ResetFilter,
    TakeState,
    Fill(u32),
    /// A single-segment stroke filled as its outline (`Fill`'s), and the segment's ends, to make
    /// the outline again at another scale (its width can be the minimum for this one).
    FillSegment(u32, [Point; 2]),
    StrokePath(u32),
    FillRect(Rect),
    /// A glyph, drawn as recorded at the list's scale or from its outline at another.
    Glyph(Box<GlyphOp>),
    PushClipPath(u32),
    PushClipRect(Rect),
    PopClip,
    PushLayer { clip: Option<u32>, blend: Option<BlendMode>, opacity: Option<f32>, filter: Option<Filter> },
    PopLayer,
}

impl Op {
    fn is_state(&self) -> bool {
        matches!(
            self,
            Op::Transform(_)
                | Op::FillRule(_)
                | Op::Solid(_)
                | Op::Paint(_)
                | Op::PaintTransform(_)
                | Op::GradientTransform(_)
                | Op::Stroke(_)
                | Op::StrokeSpec(_)
                | Op::Blend(_)
                | Op::Tint(_)
                | Op::Aliasing(_)
                | Op::ResetMask
                | Op::ResetFilter
                | Op::TakeState
        )
    }
}

/// A glyph in a display list: as drawn at the list's scale (`at`), and its unhinted outline and
/// transform there, to draw it at another (where a list serves one, no glyph would be hinted:
/// `DisplayList::serves`).
#[derive(Clone)]
pub(crate) struct GlyphOp {
    pub(crate) at: GlyphAt,
    pub(crate) id: u128,
    pub(crate) outline: Arc<BezPath>,
    pub(crate) transform: Affine,
    pub(crate) color: AlphaColor<Srgb>,
}

/// A glyph as drawn at the list's scale: its cached bitmap placed at a pixel, or (too big to
/// cache) its path and transform.
#[derive(Clone)]
pub(crate) enum GlyphAt {
    Bitmap(Arc<super::glyph_cache::CachedGlyph>, i32, i32),
    Path(Arc<BezPath>, Affine),
}

impl GlyphOp {
    fn replay(&self, ctx: &mut dyn Canvas, off: Affine, target: Rect, ratio: f64) {
        use super::glyph_cache::{draw_placed, draw_rescaled, fill_glyph_path};
        if ratio == 1.0 {
            match &self.at {
                GlyphAt::Bitmap(g, x, y) => draw_placed(ctx, g, *x, *y, self.color, off),
                GlyphAt::Path(p, t) => fill_glyph_path(ctx, p, off * *t, self.color),
            }
        } else {
            let base = Affine::translate((-target.x0, -target.y0));
            draw_rescaled(ctx, self.id, &self.outline, Affine::scale(ratio) * self.transform, self.color, base);
        }
    }

    /// What it can touch at the list's scale, drawn either way.
    fn bbox(&self) -> Rect {
        let at = match &self.at {
            GlyphAt::Bitmap(g, x, y) => g.rect(*x, *y),
            GlyphAt::Path(p, t) => t.transform_rect_bbox(p.bounding_box()),
        };
        // Its unhinted outline's too: hinting and the rounding of its position move it by up to
        // a pixel.
        at.union(self.transform.transform_rect_bbox(self.outline.control_box())).inflate(1.0, 1.0)
    }
}

const _: () = assert!(std::mem::size_of::<Item>() <= 96, "display list items stay small");

struct Item {
    op: Op,
    /// Device-space bounds of what the operation can touch (for a push: of its whole group).
    bbox: Rect,
    /// For a push, the index of its matching pop.
    end: u32,
}

const EVERYTHING: Rect = Rect::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::INFINITY);
const NOTHING: Rect = Rect::new(f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);

/// A recorded page. `Send + Sync`: workers replay one list concurrently.
pub(crate) struct DisplayList {
    items: Vec<Item>,
    paths: Vec<BezPath>,
    pub(crate) width: u16,
    pub(crate) height: u16,
    /// Estimated memory: operations, path segments, and images (each counted once).
    pub(crate) bytes: usize,
    /// Nothing in it was made at its scale's pixels.
    scale_free: bool,
    /// Its smallest glyph that could be hinted, in pixels to the em.
    min_ppem: f64,
}

impl DisplayList {
    /// Whether this list, recorded at `from`, draws the page at `to` as one recorded there would
    /// (up to rounding): nothing in it was made at its scale's pixels, and no glyph is small
    /// enough at `to` to be hinted.
    pub(crate) fn serves(&self, from: f32, to: f32) -> bool {
        to == from || (self.scale_free && to > from && self.min_ppem * f64::from(to / from) > super::glyph::MAX_HINTING_PPEM)
    }

    pub(crate) fn len(&self) -> usize {
        self.items.len()
    }

    /// Draw the part of the list inside `tile` (device pixels of the recorded page) into
    /// `ctx`, whose origin is the tile's top-left.
    pub(crate) fn replay(&self, ctx: &mut dyn Canvas, tile: Rect) {
        self.replay_scaled(ctx, tile, 1.0);
    }

    /// Replay at `ratio` times the recorded scale: `target` is in the target's pixels. Paths and
    /// glyphs are drawn afresh there; images are resampled, so unless the list `serves` the target
    /// scale this is a placeholder until the page is recorded there.
    pub(crate) fn replay_scaled(&self, ctx: &mut dyn Canvas, target: Rect, ratio: f64) {
        let off = Affine::translate((-target.x0, -target.y0)) * Affine::scale(ratio);
        let tile = Rect::new(target.x0 / ratio, target.y0 / ratio, target.x1 / ratio, target.y1 / ratio);
        let mut skip_until = 0usize;
        for (i, it) in self.items.iter().enumerate() {
            if i < skip_until && !it.op.is_state() {
                continue;
            }
            let hit = it.bbox.overlaps(tile);
            match &it.op {
                Op::Transform(t) => ctx.set_transform(off * *t),
                Op::FillRule(f) => ctx.set_fill_rule(*f),
                Op::Solid(c) => ctx.set_paint_dyn(PaintType::Solid(*c)),
                Op::Paint(p) => ctx.set_paint_dyn((**p).clone()),
                Op::PaintTransform(t) => ctx.set_paint_transform(*t),
                // The gradient's device transform, and its half pixel, at the target's scale.
                Op::GradientTransform(g) if ratio != 1.0 => {
                    let half = Affine::scale(1.0 / ratio) * Affine::translate((-0.5, -0.5)) * Affine::scale(ratio);
                    ctx.set_paint_transform(g.0 * half * g.1);
                }
                Op::GradientTransform(g) => ctx.set_gradient_transform(g.0, g.1),
                Op::Stroke(s) => ctx.set_stroke((**s).clone()),
                Op::StrokeSpec(s) => {
                    let t = *ctx.transform();
                    ctx.set_stroke(s.stroke(&t));
                }
                Op::Blend(b) => ctx.set_blend_mode(*b),
                Op::Tint(t) => ctx.set_tint(*t),
                Op::Aliasing(a) => ctx.set_aliasing_threshold(*a),
                Op::ResetMask => ctx.reset_mask(),
                Op::ResetFilter => ctx.reset_filter_effect(),
                Op::TakeState => ctx.take_current_state(),
                Op::Fill(p) if hit => ctx.fill_path(&self.paths[*p as usize]),
                Op::FillSegment(p, _) if hit && ratio == 1.0 => ctx.fill_path(&self.paths[*p as usize]),
                // The outline again for the stroke at this scale (or the stroke, if it can't be one).
                Op::FillSegment(_, ends) if hit => match super::path::segment_outline(*ends, ctx.stroke()) {
                    Some(outline) => ctx.fill_path(&outline),
                    None => ctx.stroke_path(&BezPath::from_vec(vec![PathEl::MoveTo(ends[0]), PathEl::LineTo(ends[1])])),
                },
                Op::StrokePath(p) if hit => ctx.stroke_path(&self.paths[*p as usize]),
                Op::FillRect(r) if hit => ctx.fill_rect(r),
                Op::Glyph(g) if hit => g.replay(ctx, off, target, ratio),
                Op::Fill(_) | Op::FillSegment(..) | Op::StrokePath(_) | Op::FillRect(_) | Op::Glyph(_) => {}
                Op::PushClipPath(_) | Op::PushClipRect(_) | Op::PushLayer { .. } if !hit => {
                    skip_until = it.end as usize + 1;
                }
                Op::PushClipPath(p) => ctx.push_clip_path(&self.paths[*p as usize]),
                Op::PushClipRect(r) => ctx.push_clip_rect(r),
                Op::PushLayer { clip, blend, opacity, filter } => {
                    ctx.push_layer(clip.map(|c| &self.paths[c as usize]), *blend, *opacity, None, filter.clone())
                }
                Op::PopClip => ctx.pop_clip(),
                Op::PopLayer => ctx.pop_layer(),
            }
        }
    }
}

impl DisplayList {
    /// Hand the operations that touch `region` to an outside renderer (`crate::display`).
    /// Mirrors `replay` without the tile offset.
    pub(crate) fn visit(&self, sink: &mut dyn crate::display::Sink, region: Option<Rect>) {
        let region = region.unwrap_or(EVERYTHING);
        let mut skip_until = 0usize;
        // For strokes given by their spec.
        let mut transform = Affine::IDENTITY;
        for (i, it) in self.items.iter().enumerate() {
            if i < skip_until && !it.op.is_state() {
                continue;
            }
            let hit = it.bbox.overlaps(region);
            match &it.op {
                Op::Transform(t) => {
                    transform = *t;
                    sink.set_transform(*t);
                }
                Op::FillRule(f) => sink.set_fill_rule(*f),
                Op::Solid(c) => sink.set_paint(&PaintType::Solid(*c)),
                Op::Paint(p) => sink.set_paint(p),
                Op::PaintTransform(t) => sink.set_paint_transform(*t),
                Op::GradientTransform(g) => sink.set_paint_transform(g.0 * Affine::translate((-0.5, -0.5)) * g.1),
                Op::Stroke(s) => sink.set_stroke(s),
                Op::StrokeSpec(s) => sink.set_stroke(&s.stroke(&transform)),
                Op::Blend(b) => sink.set_blend_mode(*b),
                Op::Tint(t) => sink.set_tint(*t),
                Op::Aliasing(a) => sink.set_aliasing_threshold(*a),
                Op::ResetMask | Op::ResetFilter => {}
                Op::TakeState => sink.reset_state(),
                Op::Fill(p) | Op::FillSegment(p, _) if hit => sink.fill_path(&self.paths[*p as usize]),
                Op::StrokePath(p) if hit => sink.stroke_path(&self.paths[*p as usize]),
                Op::FillRect(r) if hit => sink.fill_rect(r),
                // As recorded: a sink draws at the list's scale.
                Op::Glyph(g) if hit => match &g.at {
                    GlyphAt::Bitmap(c, x, y) => {
                        let r = c.rect(*x, *y);
                        transform = Affine::translate((r.x0, r.y0));
                        sink.set_transform(transform);
                        sink.set_paint_transform(Affine::IDENTITY);
                        sink.set_paint(&PaintType::from(c.image()));
                        let tint = g.color != vello_cpu::color::palette::css::BLACK;
                        if tint {
                            sink.set_tint(Some(Tint { color: g.color, mode: vello_cpu::TintMode::AlphaMask }));
                        }
                        sink.fill_rect(&Rect::new(0.0, 0.0, r.width(), r.height()));
                        if tint {
                            sink.set_tint(None);
                        }
                    }
                    GlyphAt::Path(p, t) => {
                        transform = *t;
                        sink.set_paint(&PaintType::Solid(g.color));
                        sink.set_transform(*t);
                        sink.fill_path(p);
                    }
                },
                Op::Fill(_) | Op::FillSegment(..) | Op::StrokePath(_) | Op::FillRect(_) | Op::Glyph(_) => {}
                Op::PushClipPath(_) | Op::PushClipRect(_) | Op::PushLayer { .. } if !hit => {
                    skip_until = it.end as usize + 1;
                }
                Op::PushClipPath(p) => sink.push_clip_path(&self.paths[*p as usize]),
                Op::PushClipRect(r) => sink.push_clip_rect(r),
                Op::PushLayer { clip, blend, opacity, .. } => sink.push_layer(clip.map(|c| &self.paths[c as usize]), *blend, *opacity),
                Op::PopClip => sink.pop_clip(),
                Op::PopLayer => sink.pop_layer(),
            }
        }
    }
}

/// A `Canvas` that records. Getters answer from the state it tracks.
pub(crate) struct Recorder {
    items: Vec<Item>,
    paths: Vec<BezPath>,
    /// Open pushes: item index and the union of what was drawn inside.
    open: Vec<(usize, Rect)>,
    width: u16,
    height: u16,
    transform: Affine,
    fill: Fill,
    stroke: Stroke,
    blend: BlendMode,
    settings: RenderSettings,
    images: HashSet<usize>,
    bytes: usize,
    max_bytes: usize,
    /// Why the page can't be recorded, if it can't.
    pub(crate) unsupported: Option<&'static str>,
    /// Ran past `max_bytes`.
    pub(crate) truncated: bool,
    /// Nothing recorded was made at this scale's pixels (`DisplayList::serves`).
    scale_free: bool,
    /// The smallest glyph that could be hinted, in pixels to the em.
    min_ppem: f64,
}

impl Recorder {
    pub(crate) fn new(width: u16, height: u16, max_bytes: usize) -> Self {
        Self {
            items: Vec::new(),
            paths: Vec::new(),
            open: Vec::new(),
            width,
            height,
            transform: Affine::IDENTITY,
            fill: Fill::NonZero,
            stroke: Stroke::default(),
            blend: BlendMode::default(),
            settings: RenderSettings { num_threads: 0, ..RenderSettings::default() },
            images: HashSet::new(),
            bytes: 0,
            max_bytes,
            unsupported: None,
            truncated: false,
            scale_free: true,
            min_ppem: f64::INFINITY,
        }
    }

    pub(crate) fn finish(self) -> Option<DisplayList> {
        if self.unsupported.is_some() || self.truncated || !self.open.is_empty() {
            return None;
        }
        Some(DisplayList {
            items: self.items,
            paths: self.paths,
            width: self.width,
            height: self.height,
            bytes: self.bytes,
            scale_free: self.scale_free,
            min_ppem: self.min_ppem,
        })
    }

    fn live(&self) -> bool {
        self.unsupported.is_none() && !self.truncated
    }

    fn account(&mut self, bytes: usize) {
        self.bytes += bytes;
        if self.bytes > self.max_bytes {
            self.truncated = true;
        }
    }

    fn push_item(&mut self, op: Op, bbox: Rect) {
        let i = self.items.len() as u32;
        self.items.push(Item { op, bbox, end: i });
        self.account(std::mem::size_of::<Item>());
    }

    fn add_path(&mut self, p: &BezPath) -> u32 {
        self.account(p.elements().len() * std::mem::size_of::<PathEl>() + 32);
        self.paths.push(p.clone());
        (self.paths.len() - 1) as u32
    }

    fn state(&mut self, op: Op) {
        if self.live() {
            self.push_item(op, EVERYTHING);
        }
    }

    fn draw(&mut self, op: Op, bbox: Rect) {
        let bbox = if bbox.is_finite() { bbox } else { EVERYTHING };
        if let Some((_, u)) = self.open.last_mut() {
            *u = u.union(bbox);
        }
        self.push_item(op, bbox);
    }

    fn device_bbox(&self, r: Rect) -> Rect {
        self.transform.transform_rect_bbox(r)
    }

    fn stroke_bbox(&self, r: Rect) -> Rect {
        let [a, b, c, d, ..] = self.transform.as_coeffs();
        let s = (a * d - b * c).abs().sqrt();
        let w = self.stroke.width * s * 0.5 * self.stroke.miter_limit.max(1.0) + 2.0;
        self.device_bbox(r).inflate(w, w)
    }

    fn push_group(&mut self, op: Op, clip: Option<Rect>) {
        let i = self.items.len();
        self.push_item(op, clip.unwrap_or(EVERYTHING));
        self.open.push((i, NOTHING));
    }

    fn pop_group(&mut self, op: Op) {
        let Some((i, drawn)) = self.open.pop() else {
            self.unsupported = Some("unbalanced group");
            return;
        };
        let end = self.items.len() as u32;
        self.push_item(op, EVERYTHING);
        // A group shows at most what it drew, inside its clip.
        let item = &mut self.items[i];
        item.end = end;
        let shown = item.bbox.intersect(drawn);
        item.bbox = shown;
        if shown.x0 <= shown.x1
            && shown.y0 <= shown.y1
            && let Some((_, u)) = self.open.last_mut()
        {
            *u = u.union(shown);
        }
    }
}

impl Canvas for Recorder {
    fn width(&self) -> u16 {
        self.width
    }
    fn height(&self) -> u16 {
        self.height
    }
    fn set_transform(&mut self, t: Affine) {
        self.transform = t;
        self.state(Op::Transform(t));
    }
    fn transform(&self) -> &Affine {
        &self.transform
    }
    fn set_fill_rule(&mut self, f: Fill) {
        self.fill = f;
        self.state(Op::FillRule(f));
    }
    fn fill_rule(&self) -> &Fill {
        &self.fill
    }
    fn set_paint_dyn(&mut self, p: PaintType) {
        if let PaintType::Image(img) = &p
            && let ImageSource::Pixmap(px) = &img.image
            && self.images.insert(std::sync::Arc::as_ptr(px) as usize)
        {
            self.account(px.width() as usize * px.height() as usize * 4);
        }
        let op = match p {
            PaintType::Solid(c) => Op::Solid(c),
            p => {
                self.account(std::mem::size_of::<PaintType>());
                Op::Paint(Box::new(p))
            }
        };
        self.state(op);
    }
    fn set_paint_transform(&mut self, t: Affine) {
        self.state(Op::PaintTransform(t));
    }
    fn set_gradient_transform(&mut self, inverse: Affine, gradient: Affine) {
        self.account(std::mem::size_of::<(Affine, Affine)>());
        self.state(Op::GradientTransform(Box::new((inverse, gradient))));
    }
    fn set_stroke_spec(&mut self, s: &super::path::StrokeSpec) {
        self.stroke = s.stroke(&self.transform);
        self.account(std::mem::size_of::<super::path::StrokeSpec>());
        self.state(Op::StrokeSpec(Box::new(s.clone())));
    }
    fn set_stroke(&mut self, s: Stroke) {
        self.stroke = s.clone();
        self.account(std::mem::size_of::<Stroke>());
        self.state(Op::Stroke(Box::new(s)));
    }
    fn stroke(&self) -> &Stroke {
        &self.stroke
    }
    fn set_blend_mode(&mut self, b: BlendMode) {
        self.blend = b;
        self.state(Op::Blend(b));
    }
    fn blend_mode(&self) -> BlendMode {
        self.blend
    }
    fn set_tint(&mut self, t: Option<Tint>) {
        self.state(Op::Tint(t));
    }
    fn set_aliasing_threshold(&mut self, a: Option<u8>) {
        self.state(Op::Aliasing(a));
    }
    fn fill_path(&mut self, p: &BezPath) {
        if self.live() {
            let bbox = self.device_bbox(p.bounding_box()).inflate(1.0, 1.0);
            let i = self.add_path(p);
            self.draw(Op::Fill(i), bbox);
        }
    }
    fn fill_segment(&mut self, ends: [Point; 2], outline: &BezPath) {
        if self.live() {
            let bbox = self.device_bbox(outline.bounding_box()).inflate(1.0, 1.0);
            let i = self.add_path(outline);
            self.draw(Op::FillSegment(i, ends), bbox);
        }
    }
    fn stroke_path(&mut self, p: &BezPath) {
        if self.live() {
            let bbox = self.stroke_bbox(p.bounding_box());
            let i = self.add_path(p);
            self.draw(Op::StrokePath(i), bbox);
        }
    }
    fn fill_rect(&mut self, r: &Rect) {
        if self.live() {
            let bbox = self.device_bbox(*r).inflate(1.0, 1.0);
            self.draw(Op::FillRect(*r), bbox);
        }
    }
    fn push_clip_path(&mut self, p: &BezPath) {
        if self.live() {
            let bbox = self.device_bbox(p.bounding_box()).inflate(1.0, 1.0);
            let i = self.add_path(p);
            self.push_group(Op::PushClipPath(i), Some(bbox));
        }
    }
    fn push_clip_rect(&mut self, r: &Rect) {
        if self.live() {
            let bbox = self.device_bbox(*r).inflate(1.0, 1.0);
            self.push_group(Op::PushClipRect(*r), Some(bbox));
        }
    }
    fn pop_clip(&mut self) {
        if self.live() {
            self.pop_group(Op::PopClip);
        }
    }
    fn push_layer(&mut self, clip: Option<&BezPath>, blend: Option<BlendMode>, opacity: Option<f32>, mask: Option<Mask>, filter: Option<Filter>) {
        if mask.is_some() {
            self.unsupported("mask layer");
        }
        if filter.is_some() {
            self.unsupported("filter layer");
        }
        if self.live() {
            let bbox = clip.map(|c| self.device_bbox(c.bounding_box()).inflate(1.0, 1.0));
            let clip = clip.map(|c| self.add_path(c));
            self.push_group(Op::PushLayer { clip, blend, opacity, filter }, bbox);
        }
    }
    fn pop_layer(&mut self) {
        if self.live() {
            self.pop_group(Op::PopLayer);
        }
    }
    fn set_mask(&mut self, _m: Mask) {
        self.unsupported("soft mask");
    }
    fn reset_mask(&mut self) {
        self.state(Op::ResetMask);
    }
    fn reset_filter_effect(&mut self) {
        self.state(Op::ResetFilter);
    }
    fn take_current_state(&mut self) {
        self.state(Op::TakeState);
    }
    fn render_settings(&self) -> &RenderSettings {
        &self.settings
    }
    fn flush(&mut self) {}
    fn render_to(&mut self, _pix: &mut Pixmap, _res: &mut Resources) {}
    fn recording(&self) -> bool {
        true
    }
    fn unsupported(&mut self, what: &'static str) {
        if self.unsupported.is_none() {
            self.unsupported = Some(what);
        }
    }
    fn scale_bound(&mut self) {
        self.scale_free = false;
    }
    fn cannot_hold(&mut self, bytes: usize) -> bool {
        if self.bytes.saturating_add(bytes) > self.max_bytes {
            self.truncated = true;
        }
        !self.live()
    }
    fn record_glyph(&mut self, g: GlyphOp, ppem: Option<f64>) {
        if let Some(p) = ppem {
            self.min_ppem = self.min_ppem.min(p);
        }
        if !self.live() {
            return;
        }
        if let GlyphAt::Bitmap(c, ..) = &g.at
            && self.images.insert(Arc::as_ptr(c.pixmap()) as usize)
        {
            self.account(c.bytes());
        }
        self.account(std::mem::size_of::<GlyphOp>());
        let bbox = g.bbox();
        self.draw(Op::Glyph(Box::new(g)), bbox);
    }
}
