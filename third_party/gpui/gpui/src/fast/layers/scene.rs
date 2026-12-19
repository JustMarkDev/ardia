//! What the core hands a renderer about scroll layers: the tiles it
//! composites, as polychrome sprites whose texture id lies in a range no
//! atlas allocates, and the content those tiles are rasterized from.

use crate::{
    AtlasTextureId, AtlasTextureKind, Bounds, Point, Rgba, ScaledPixels, Scene, TileId, point,
    scene::{PaintOperation, Primitive, TransformationMatrix},
    size,
};
use std::rc::Rc;

/// A live scroll layer, stable while it lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LayerKey(pub u32);

/// A tile of a layer's content space, in units of the tile size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileCoord {
    /// The tile's column; tile `x` starts at `x * tile_size` device pixels.
    pub x: i32,
    /// The tile's row; tile `y` starts at `y * tile_size` device pixels.
    pub y: i32,
}

/// The first texture index of layer tiles; atlases allocate indices from 0.
pub const LAYER_TILE_TEXTURE_BASE: u32 = 0xF000_0000;
pub(crate) const LAYER_KEY_LIMIT: u32 = 0x0100_0000;
const TILE_COORD_BIAS: i32 = 2048;

/// The texture id the tiles of `layer` are composited with.
pub fn layer_tile_texture_id(layer: LayerKey) -> AtlasTextureId {
    debug_assert!(layer.0 < LAYER_KEY_LIMIT);
    AtlasTextureId {
        index: LAYER_TILE_TEXTURE_BASE + layer.0,
        kind: AtlasTextureKind::Polychrome,
    }
}

/// The tile id a composited `tile` carries.
pub fn layer_tile_id(tile: TileCoord) -> TileId {
    debug_assert!((-TILE_COORD_BIAS..TILE_COORD_BIAS).contains(&tile.x));
    debug_assert!((-TILE_COORD_BIAS..TILE_COORD_BIAS).contains(&tile.y));
    let x = (tile.x + TILE_COORD_BIAS) as u32;
    let y = (tile.y + TILE_COORD_BIAS) as u32;
    TileId((x << 16) | y)
}

/// The layer and tile a composited sprite stands for, if it is one.
pub fn decode_layer_tile(texture: AtlasTextureId, tile: TileId) -> Option<(LayerKey, TileCoord)> {
    if texture.kind != AtlasTextureKind::Polychrome
        || texture.index < LAYER_TILE_TEXTURE_BASE
        || texture.index - LAYER_TILE_TEXTURE_BASE >= LAYER_KEY_LIMIT
    {
        return None;
    }
    let layer = LayerKey(texture.index - LAYER_TILE_TEXTURE_BASE);
    let x = (tile.0 >> 16) as i32 - TILE_COORD_BIAS;
    let y = (tile.0 & 0xFFFF) as i32 - TILE_COORD_BIAS;
    Some((layer, TileCoord { x, y }))
}

/// The scroll layers a frame composites, for the renderer to rasterize their
/// tiles from.
#[derive(Default)]
pub struct SceneLayers {
    /// One per layer the frame composites.
    pub frames: Vec<LayerFrame>,
}

impl SceneLayers {
    /// Forgets the frame's layers, as [`Scene::clear`] forgets its primitives.
    pub fn clear(&mut self) {
        self.frames.clear();
    }
}

/// A layer the frame composites: the content its tiles are rasterized from.
#[derive(Clone)]
pub struct LayerFrame {
    /// The layer, stable while it lives.
    pub key: LayerKey,
    /// Bumps whenever `content` is replaced.
    pub generation: u64,
    /// The opaque colour every tile is cleared with before its content is drawn.
    pub background: Rgba,
    /// The side of a tile, in device pixels.
    pub tile_size: u32,
    /// The painted content in content space.
    pub content: LayerContent,
    /// The tiles whose content changed in this generation.
    pub dirty_tiles: Vec<TileCoord>,
}

impl LayerFrame {
    /// The rectangle `tile` covers in content space.
    pub fn tile_bounds(&self, tile: TileCoord) -> Bounds<ScaledPixels> {
        let side = self.tile_size as f32;
        Bounds {
            origin: point(
                ScaledPixels(tile.x as f32 * side),
                ScaledPixels(tile.y as f32 * side),
            ),
            size: size(ScaledPixels(side), ScaledPixels(side)),
        }
    }

    /// The primitives of `content` that are visible over `tile`, translated
    /// into the tile's space (its top-left corner at the origin), in drawing
    /// order, finished and ready to batch.
    pub fn tile_scene(&self, tile: TileCoord) -> Scene {
        let bounds = self.tile_bounds(tile);
        let delta = point(
            ScaledPixels(-bounds.origin.x.0),
            ScaledPixels(-bounds.origin.y.0),
        );
        let mut scene = Scene::default();
        for operation in self.content.operations_over(bounds) {
            match operation {
                PaintOperation::Primitive(Primitive::Group(_)) => {}
                PaintOperation::Primitive(primitive) => {
                    if visible_bounds(primitive).intersects(&bounds) {
                        scene.insert_primitive(translate_primitive(primitive, delta));
                    }
                }
                PaintOperation::StartLayer(layer_bounds) => {
                    scene.push_layer(translate_bounds(*layer_bounds, delta))
                }
                PaintOperation::EndLayer => scene.pop_layer(),
                PaintOperation::FastRoundedClip(clip) => {
                    crate::fast::rounded_clip::record(&mut scene, clip.translated(delta))
                }
                PaintOperation::LiquidGlass(_)
                | PaintOperation::VisualEffect(_)
                | PaintOperation::StartGroup(_)
                | PaintOperation::EndGroup => {
                    crate::fast::layers::scene::insert_effect(&mut scene, operation, delta)
                }
            }
        }
        scene.finish();
        scene
    }
}

/// A layer's content, in content space: one or more parts drawn one after
/// another. A scrolling `div`'s content is one part, a finished scene; a
/// virtual list's is one part per row, so that a frame adding or changing
/// rows hands the renderer the rows it kept as they were, without copying
/// them.
#[derive(Clone, Default)]
pub struct LayerContent {
    parts: Rc<[LayerPart]>,
}

/// A part of a layer's content.
#[derive(Clone)]
pub(crate) enum LayerPart {
    Scene {
        bounds: Option<Bounds<ScaledPixels>>,
        scene: Rc<Scene>,
    },
    Row {
        bounds: Option<Bounds<ScaledPixels>>,
        operations: Rc<Vec<PaintOperation>>,
    },
}

impl LayerPart {
    pub(crate) fn operations(&self) -> &[PaintOperation] {
        match self {
            Self::Scene { scene, .. } => &scene.paint_operations,
            Self::Row { operations, .. } => operations,
        }
    }

    fn intersects(&self, viewport: &Bounds<ScaledPixels>) -> bool {
        let (Self::Row { bounds, .. } | Self::Scene { bounds, .. }) = self;
        bounds.is_none_or(|bounds| bounds.intersects(viewport))
    }
}

impl From<Scene> for LayerContent {
    fn from(scene: Scene) -> Self {
        Self::from(Rc::new(scene))
    }
}

pub(super) struct RowBatchSpan {
    pub(super) top: ScaledPixels,
    pub(super) bottom: ScaledPixels,
    pub(super) left: ScaledPixels,
    pub(super) right: ScaledPixels,
    pub(super) mask_left: ScaledPixels,
    pub(super) mask_top: ScaledPixels,
    pub(super) mask_right: ScaledPixels,
    pub(super) mask_bottom: ScaledPixels,
    pub(super) quads: std::ops::Range<usize>,
    pub(super) mono: std::ops::Range<usize>,
    pub(super) subpixel: std::ops::Range<usize>,
    pub(super) poly: std::ops::Range<usize>,
}

#[derive(Default)]
pub(super) struct RowBatchMeta {
    pub(super) spans: Vec<RowBatchSpan>,
    pub(super) y_ordered: bool,
    pub(super) quad_order: Option<u32>,
    pub(super) mono_order: Option<u32>,
    pub(super) subpixel_order: Option<u32>,
    pub(super) poly_order: Option<u32>,
}

impl RowBatchMeta {
    pub(super) fn clear(&mut self) {
        self.spans.clear();
        self.y_ordered = false;
        self.quad_order = None;
        self.mono_order = None;
        self.subpixel_order = None;
        self.poly_order = None;
    }
}

impl From<Rc<Scene>> for LayerContent {
    fn from(scene: Rc<Scene>) -> Self {
        LayerContent {
            parts: Rc::new([LayerPart::Scene {
                bounds: None,
                scene,
            }]),
        }
    }
}

impl LayerContent {
    /// Content made of `parts`, drawn in order.
    pub(crate) fn from_parts<'a>(
        mut parts: impl ExactSizeIterator<Item = &'a mut LayerPart>,
    ) -> Self {
        if parts.len() == 1 {
            let part = parts.next().unwrap();
            if let LayerPart::Row { bounds, operations } = part {
                let mut scene = Scene::default();
                scene.paint_operations = std::mem::take(Rc::make_mut(operations));
                *part = LayerPart::Scene {
                    bounds: *bounds,
                    scene: Rc::new(scene),
                };
            }
            return Self {
                parts: Rc::new([part.clone()]),
            };
        }
        Self {
            parts: parts.map(|part| part.clone()).collect(),
        }
    }

    /// The content's scene, when it is one part, as a `div`'s is.
    pub fn scene(&self) -> Option<&Scene> {
        match &*self.parts {
            [LayerPart::Scene { scene, .. }] => Some(scene),
            _ => None,
        }
    }

    pub(super) fn row_batches(&self, target: &mut Scene, meta: &mut RowBatchMeta) -> bool {
        target.clear();
        meta.clear();
        let mut bottom = None;
        let mut quad_order: Option<Option<u32>> = None;
        let mut mono_order: Option<Option<u32>> = None;
        let mut subpixel_order: Option<Option<u32>> = None;
        let mut poly_order: Option<Option<u32>> = None;
        let record_order = |slot: &mut Option<Option<u32>>, order: u32| match *slot {
            None => *slot = Some(Some(order)),
            Some(Some(prev)) if prev == order => {}
            _ => *slot = Some(None),
        };
        for part in self.parts.iter() {
            let (LayerPart::Scene { bounds, .. } | LayerPart::Row { bounds, .. }) = part;
            let Some(reach) = *bounds else {
                return false;
            };
            if reach.is_empty() {
                continue;
            }
            if bottom.is_some_and(|previous| previous > reach.top()) {
                return false;
            }
            bottom = Some(reach.bottom());
            let q0 = target.quads.len();
            let m0 = target.monochrome_sprites.len();
            let s0 = target.subpixel_sprites.len();
            let p0 = target.polychrome_sprites.len();
            let mut left = ScaledPixels(f32::INFINITY);
            let mut right = ScaledPixels(f32::NEG_INFINITY);
            let mut top = ScaledPixels(f32::INFINITY);
            let mut span_bottom = ScaledPixels(f32::NEG_INFINITY);
            let mut mask_left = ScaledPixels(f32::NEG_INFINITY);
            let mut mask_top = ScaledPixels(f32::NEG_INFINITY);
            let mut mask_right = ScaledPixels(f32::INFINITY);
            let mut mask_bottom = ScaledPixels(f32::INFINITY);
            let mut note_bounds = |b: Bounds<ScaledPixels>, m: Bounds<ScaledPixels>| {
                if b.origin.x < left {
                    left = b.origin.x;
                }
                let br = b.origin.x + b.size.width;
                if br > right {
                    right = br;
                }
                if b.origin.y < top {
                    top = b.origin.y;
                }
                let bb = b.origin.y + b.size.height;
                if bb > span_bottom {
                    span_bottom = bb;
                }
                if m.origin.x > mask_left {
                    mask_left = m.origin.x;
                }
                if m.origin.y > mask_top {
                    mask_top = m.origin.y;
                }
                let mr = m.origin.x + m.size.width;
                if mr < mask_right {
                    mask_right = mr;
                }
                let mb = m.origin.y + m.size.height;
                if mb < mask_bottom {
                    mask_bottom = mb;
                }
            };
            for operation in part.operations() {
                match operation {
                    PaintOperation::Primitive(Primitive::Quad(q)) if q.order != 0 => {
                        record_order(&mut quad_order, q.order);
                        note_bounds(q.bounds, q.content_mask.bounds);
                        target.quads.push(*q);
                    }
                    PaintOperation::Primitive(Primitive::MonochromeSprite(s))
                        if s.order != 0
                            && s.transformation == TransformationMatrix::unit()
                            && s.animation == crate::SpriteAnimationId::NONE =>
                    {
                        record_order(&mut mono_order, s.order);
                        note_bounds(s.bounds, s.content_mask.bounds);
                        target.monochrome_sprites.push(*s);
                    }
                    PaintOperation::Primitive(Primitive::SubpixelSprite(s))
                        if s.order != 0 && s.transformation == TransformationMatrix::unit() =>
                    {
                        record_order(&mut subpixel_order, s.order);
                        note_bounds(s.bounds, s.content_mask.bounds);
                        target.subpixel_sprites.push(*s);
                    }
                    PaintOperation::Primitive(Primitive::PolychromeSprite(s))
                        if s.order != 0 && s.tile.texture_id.index < LAYER_TILE_TEXTURE_BASE =>
                    {
                        record_order(&mut poly_order, s.order);
                        note_bounds(s.bounds, s.content_mask.bounds);
                        target.polychrome_sprites.push(*s);
                    }
                    PaintOperation::StartLayer(_) | PaintOperation::EndLayer => {}
                    _ => return false,
                }
            }
            meta.spans.push(RowBatchSpan {
                top: reach.top().min(top),
                bottom: reach.bottom().max(span_bottom),
                left,
                right,
                mask_left,
                mask_top,
                mask_right,
                mask_bottom,
                quads: q0..target.quads.len(),
                mono: m0..target.monochrome_sprites.len(),
                subpixel: s0..target.subpixel_sprites.len(),
                poly: p0..target.polychrome_sprites.len(),
            });
        }
        let uniform = !matches!(quad_order, Some(None))
            && !matches!(mono_order, Some(None))
            && !matches!(subpixel_order, Some(None))
            && !matches!(poly_order, Some(None));
        if uniform {
            meta.y_ordered = true;
            meta.quad_order = quad_order.flatten();
            meta.mono_order = mono_order.flatten();
            meta.subpixel_order = subpixel_order.flatten();
            meta.poly_order = poly_order.flatten();
        } else {
            meta.clear();
            crate::fast::scene::sort_in_drawing_order(target);
        }
        true
    }

    pub(crate) fn scene_mut(&mut self) -> Option<&mut Scene> {
        let [LayerPart::Scene { scene, .. }] = Rc::get_mut(&mut self.parts)? else {
            return None;
        };
        Rc::get_mut(scene)
    }

    #[cfg(test)]
    pub(crate) fn parts(&self) -> &[LayerPart] {
        &self.parts
    }

    /// Whether `self` and `other` are the same content, shared.
    pub fn ptr_eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.parts, &other.parts)
    }

    /// Every paint operation of the content, in drawing order.
    pub(crate) fn operations(&self) -> impl Iterator<Item = &PaintOperation> {
        self.parts.iter().flat_map(|part| part.operations().iter())
    }

    /// The paint operations of the parts that can draw over `bounds`, in
    /// drawing order. Leaving out a part that draws nothing there changes
    /// no pixel there: a layer it pushed only raises the draw orders of what
    /// follows, keeping every overlapping pair in order.
    pub(crate) fn operations_over(
        &self,
        bounds: Bounds<ScaledPixels>,
    ) -> impl Iterator<Item = &PaintOperation> {
        self.parts
            .iter()
            .filter(move |part| part.intersects(&bounds))
            .flat_map(|part| part.operations().iter())
    }
}

fn translate_bounds(
    bounds: Bounds<ScaledPixels>,
    delta: Point<ScaledPixels>,
) -> Bounds<ScaledPixels> {
    Bounds {
        origin: bounds.origin + delta,
        size: bounds.size,
    }
}

/// The part of window (or content) space `primitive` can draw into: what
/// the renderer rasterizes for it, clipped to its content mask. A drop
/// shadow reaches three blur radii past its bounds and an inset one fills
/// its element's bounds (`vs_shadow`); a mono or subpixel sprite's bounds
/// are transformed (`to_device_position_transformed`).
pub(crate) fn visible_bounds(primitive: &Primitive) -> Bounds<ScaledPixels> {
    drawn_bounds(primitive).intersect(&primitive.content_mask().bounds)
}

/// The part of window (or content) space `primitive` can draw into, its
/// content mask aside. See [`visible_bounds`].
pub(crate) fn drawn_bounds(primitive: &Primitive) -> Bounds<ScaledPixels> {
    match primitive {
        Primitive::Shadow(shadow) if shadow.inset.as_bool() => shadow.bounds,
        Primitive::Shadow(shadow) => {
            let margin = ScaledPixels(3. * shadow.blur_radius.0.max(0.));
            Bounds {
                origin: point(
                    shadow.bounds.origin.x - margin,
                    shadow.bounds.origin.y - margin,
                ),
                size: size(
                    shadow.bounds.size.width + margin * 2.,
                    shadow.bounds.size.height + margin * 2.,
                ),
            }
        }
        Primitive::MonochromeSprite(sprite) => {
            transformed_bounds(sprite.bounds, &sprite.transformation)
        }
        Primitive::SubpixelSprite(sprite) => {
            transformed_bounds(sprite.bounds, &sprite.transformation)
        }
        primitive => *primitive.bounds(),
    }
}

/// The smallest rectangle holding `bounds` transformed by `matrix`.
fn transformed_bounds(
    bounds: Bounds<ScaledPixels>,
    matrix: &TransformationMatrix,
) -> Bounds<ScaledPixels> {
    if *matrix == TransformationMatrix::unit() {
        return bounds;
    }
    let apply = |x: f32, y: f32| {
        let m = &matrix.rotation_scale;
        (
            m[0][0] * x + m[0][1] * y + matrix.translation[0],
            m[1][0] * x + m[1][1] * y + matrix.translation[1],
        )
    };
    let (x0, y0) = (bounds.origin.x.0, bounds.origin.y.0);
    let (x1, y1) = (x0 + bounds.size.width.0, y0 + bounds.size.height.0);
    let corners = [apply(x0, y0), apply(x1, y0), apply(x0, y1), apply(x1, y1)];
    let min_x = corners.iter().map(|c| c.0).fold(f32::INFINITY, f32::min);
    let max_x = corners
        .iter()
        .map(|c| c.0)
        .fold(f32::NEG_INFINITY, f32::max);
    let min_y = corners.iter().map(|c| c.1).fold(f32::INFINITY, f32::min);
    let max_y = corners
        .iter()
        .map(|c| c.1)
        .fold(f32::NEG_INFINITY, f32::max);
    Bounds {
        origin: point(ScaledPixels(min_x), ScaledPixels(min_y)),
        size: size(ScaledPixels(max_x - min_x), ScaledPixels(max_y - min_y)),
    }
}

/// `primitive` moved by `delta`: every position it carries, its content mask
/// included, so it draws the same pixels `delta` away.
pub(crate) fn translate_primitive(primitive: &Primitive, delta: Point<ScaledPixels>) -> Primitive {
    let mut primitive = primitive.clone();
    move_primitive(&mut primitive, delta);
    primitive
}

/// Moves `primitive` by `delta`, as [`translate_primitive`] does, in place.
pub(crate) fn move_primitive(primitive: &mut Primitive, delta: Point<ScaledPixels>) {
    move_with_clip(primitive, delta, None);
}

pub(super) fn insert_clipped(
    scene: &mut Scene,
    primitive: &Primitive,
    delta: Point<ScaledPixels>,
    viewports: &super::paint::Viewports,
) {
    let visible = |bounds| {
        let moved = translate_bounds(bounds, delta);
        moved.intersects(&viewports.snapped).then_some(moved)
    };
    let clip = |bounds| translate_bounds(bounds, delta).intersect(&viewports.snapped);
    match primitive {
        Primitive::MonochromeSprite(sprite)
            if sprite.transformation == TransformationMatrix::unit() =>
        {
            if let Some(bounds) = visible(sprite.bounds) {
                let mut sprite = *sprite;
                sprite.bounds = bounds;
                sprite.content_mask.bounds = clip(sprite.content_mask.bounds);
                scene.insert_layer_text(sprite, bounds, sprite.content_mask.bounds);
            }
        }
        Primitive::SubpixelSprite(sprite)
            if sprite.transformation == TransformationMatrix::unit() =>
        {
            if let Some(bounds) = visible(sprite.bounds) {
                let mut sprite = *sprite;
                sprite.bounds = bounds;
                sprite.content_mask.bounds = clip(sprite.content_mask.bounds);
                scene.insert_layer_text(sprite, bounds, sprite.content_mask.bounds);
            }
        }
        Primitive::PolychromeSprite(p) if visible(p.bounds).is_none() => {}
        Primitive::Underline(p) if visible(p.bounds).is_none() => {}
        _ => {
            let mut moved = primitive.clone();
            move_with_clip(&mut moved, delta, Some(viewports));
            scene.insert_primitive(moved);
        }
    }
}

#[inline(always)]
fn move_with_clip(
    primitive: &mut Primitive,
    delta: Point<ScaledPixels>,
    viewports: Option<&super::paint::Viewports>,
) {
    let mv = |bounds: &mut Bounds<ScaledPixels>| *bounds = translate_bounds(*bounds, delta);
    let mask = |bounds: &mut Bounds<ScaledPixels>| {
        mv(bounds);
        if let Some(viewports) = viewports {
            *bounds = bounds.intersect(&viewports.snapped);
        }
    };
    match primitive {
        Primitive::Shadow(shadow) => {
            mv(&mut shadow.bounds);
            mv(&mut shadow.shape_bounds);
            mask(&mut shadow.content_mask.bounds);
        }
        Primitive::Quad(quad) => {
            mv(&mut quad.bounds);
            mask(&mut quad.content_mask.bounds);
        }
        Primitive::Path(path) => {
            path.translate(delta);
            if let Some(viewports) = viewports {
                path.clip_content_mask(&viewports.exact);
            }
        }
        Primitive::Underline(underline) => {
            mv(&mut underline.bounds);
            mask(&mut underline.content_mask.bounds);
        }
        Primitive::MonochromeSprite(sprite) => {
            mv(&mut sprite.bounds);
            mask(&mut sprite.content_mask.bounds);
            translate_transformation(&mut sprite.transformation, delta);
        }
        Primitive::SubpixelSprite(sprite) => {
            mv(&mut sprite.bounds);
            mask(&mut sprite.content_mask.bounds);
            translate_transformation(&mut sprite.transformation, delta);
        }
        Primitive::PolychromeSprite(sprite) => {
            mv(&mut sprite.bounds);
            mask(&mut sprite.content_mask.bounds);
        }
        Primitive::Surface(surface) => {
            mv(&mut surface.bounds);
            mask(&mut surface.content_mask.bounds);
        }
        Primitive::NativeView(native_view) => {
            mv(&mut native_view.bounds);
            mask(&mut native_view.content_mask.bounds);
        }
        Primitive::Group(group) => {
            mv(&mut group.bounds);
            mask(&mut group.content_mask.bounds);
        }
    }
}

pub(crate) fn holds_effects(operations: &[PaintOperation]) -> bool {
    operations.iter().any(|operation| {
        matches!(
            operation,
            PaintOperation::Primitive(Primitive::NativeView(_))
        ) || matches!(
            operation,
            PaintOperation::Primitive(Primitive::MonochromeSprite(sprite))
                if sprite.animation != crate::SpriteAnimationId::NONE
        ) || is_effect(operation)
    })
}

pub(crate) fn holds_composited_effects(operations: &[PaintOperation]) -> bool {
    operations.iter().any(is_effect)
}

fn is_effect(operation: &PaintOperation) -> bool {
    matches!(
        operation,
        PaintOperation::LiquidGlass(_)
            | PaintOperation::VisualEffect(_)
            | PaintOperation::StartGroup(_)
            | PaintOperation::EndGroup
            | PaintOperation::Primitive(Primitive::Group(_))
    )
}

pub(crate) fn translate_operation(
    operation: &PaintOperation,
    delta: Point<ScaledPixels>,
) -> PaintOperation {
    match operation {
        PaintOperation::Primitive(primitive) => {
            PaintOperation::Primitive(translate_primitive(primitive, delta))
        }
        PaintOperation::StartLayer(bounds) => {
            PaintOperation::StartLayer(translate_bounds(*bounds, delta))
        }
        PaintOperation::EndLayer => PaintOperation::EndLayer,
        PaintOperation::FastRoundedClip(clip) => {
            PaintOperation::FastRoundedClip(clip.translated(delta))
        }
        PaintOperation::LiquidGlass(region) => {
            let mut region = *region;
            region.bounds = translate_bounds(region.bounds, delta);
            region.content_mask = translate_bounds(region.content_mask, delta);
            PaintOperation::LiquidGlass(region)
        }
        PaintOperation::VisualEffect(region) => {
            let mut region = region.clone();
            region.bounds = translate_bounds(region.bounds, delta);
            region.content_mask = translate_bounds(region.content_mask, delta);
            PaintOperation::VisualEffect(region)
        }
        PaintOperation::StartGroup(style) => {
            let mut style = *style;
            if let Some(blur) = &mut style.blur {
                blur.bounds = translate_bounds(blur.bounds, delta);
            }
            if let Some(surface) = &mut style.surface {
                surface.bounds = translate_bounds(surface.bounds, delta);
                surface.content_mask = translate_bounds(surface.content_mask, delta);
            }
            PaintOperation::StartGroup(style)
        }
        PaintOperation::EndGroup => PaintOperation::EndGroup,
    }
}

pub(crate) fn insert_effect(
    scene: &mut Scene,
    operation: &PaintOperation,
    delta: Point<ScaledPixels>,
) {
    match translate_operation(operation, delta) {
        PaintOperation::LiquidGlass(region) => scene.insert_liquid_glass(region),
        PaintOperation::VisualEffect(region) => scene.insert_visual_effect(region),
        PaintOperation::StartGroup(style) => scene.push_styled_group(style),
        PaintOperation::EndGroup => scene.pop_group(),
        _ => {}
    }
}

pub(crate) fn insert_effect_clipped(
    scene: &mut Scene,
    operation: &PaintOperation,
    delta: Point<ScaledPixels>,
    viewport: Bounds<ScaledPixels>,
) {
    match translate_operation(operation, delta) {
        PaintOperation::LiquidGlass(mut region) => {
            region.content_mask = region.content_mask.intersect(&viewport);
            if !region.visible_bounds().is_empty() {
                scene.insert_liquid_glass(region);
            }
        }
        PaintOperation::VisualEffect(mut region) => {
            region.content_mask = region.content_mask.intersect(&viewport);
            if !region.visible_bounds().is_empty() {
                scene.insert_visual_effect(region);
            }
        }
        PaintOperation::StartGroup(mut style) => {
            if let Some(surface) = &mut style.surface {
                surface.content_mask = surface.content_mask.intersect(&viewport);
            }
            scene.push_styled_group(style);
        }
        PaintOperation::EndGroup => scene.pop_group(),
        _ => {}
    }
}

pub(crate) fn replay_effect(
    target: &mut Scene,
    source: &Scene,
    index: usize,
    operation: &PaintOperation,
    delta: Point<ScaledPixels>,
) {
    let translate_list = |list: Option<Vec<Primitive>>| -> Option<Vec<Primitive>> {
        list.map(|items| {
            if delta == Point::default() {
                items
            } else {
                items
                    .iter()
                    .map(|primitive| translate_primitive(primitive, delta))
                    .collect()
            }
        })
    };
    match translate_operation(operation, delta) {
        PaintOperation::LiquidGlass(region) => {
            let fallback = translate_list(source.fallback_at(index));
            let frost = translate_list(source.group_frost_at(index));
            target.insert_liquid_glass_or(region, fallback, frost);
        }
        PaintOperation::VisualEffect(region) => {
            let fallback = translate_list(source.fallback_at(index));
            target.insert_visual_effect_or(region, fallback);
        }
        PaintOperation::StartGroup(style) => target.push_styled_group(style),
        PaintOperation::EndGroup => target.pop_group(),
        _ => {}
    }
}

/// A sprite's transformation applies to window positions (`R·p + t`, see
/// `to_device_position_transformed` in the shaders), so for the sprite to
/// move by `delta` with it, `t` becomes `t + (I − R)·delta`. The unit
/// transformation stays the unit.
fn translate_transformation(matrix: &mut TransformationMatrix, delta: Point<ScaledPixels>) {
    let r = matrix.rotation_scale;
    let (dx, dy) = (delta.x.0, delta.y.0);
    matrix.translation[0] += dx - (r[0][0] * dx + r[0][1] * dy);
    matrix.translation[1] += dy - (r[1][0] * dx + r[1][1] * dy);
}

pub(crate) fn translate_animation(
    mut animation: crate::scene::SpriteAnimation,
    delta: Point<ScaledPixels>,
) -> crate::scene::SpriteAnimation {
    if animation.scale_factor > 0.0 {
        animation.center += point(
            crate::px(delta.x.0 / animation.scale_factor),
            crate::px(delta.y.0 / animation.scale_factor),
        );
    }
    if let Some(paint_matrix) = &mut animation.paint_matrix {
        translate_transformation(paint_matrix, delta);
    }
    animation
}

/// Exported with the layer types (`gpui::painted_path_key`).
pub use crate::fast::scene::painted_path_key;

#[cfg(test)]
mod tests {
    use super::holds_effects;
    use crate::{
        AtlasTextureId, AtlasTextureKind, AtlasTile, Bounds, ContentMask, Hsla, MonochromeSprite,
        PaintOperation, Primitive, SpriteAnimationId, TileId, TransformationMatrix,
    };

    fn sprite(animation: SpriteAnimationId) -> MonochromeSprite {
        MonochromeSprite {
            order: 0,
            animation,
            tile: AtlasTile {
                texture_id: AtlasTextureId {
                    index: 0,
                    kind: AtlasTextureKind::Monochrome,
                },
                tile_id: TileId(0),
                padding: 0,
                bounds: Bounds::default(),
            },
            bounds: Bounds::default(),
            content_mask: ContentMask::default(),
            color: Hsla::default(),
            transformation: TransformationMatrix::unit(),
        }
    }

    #[test]
    fn animated_sprites_keep_scrollers_off_cached_layers() {
        assert!(!holds_effects(&[PaintOperation::Primitive(
            Primitive::MonochromeSprite(sprite(SpriteAnimationId::NONE)),
        )]));
        assert!(holds_effects(&[PaintOperation::Primitive(
            Primitive::MonochromeSprite(sprite(SpriteAnimationId(0))),
        )]));
    }

    #[test]
    fn insert_effect_clipped_intersects_liquid_glass_and_visual_effect_with_viewport() {
        use super::insert_effect_clipped;
        use crate::{
            BackdropAppearance, Corners, LiquidGlassRegion, LiquidGlassStyle, Point, ScaledPixels,
            Scene, Size, VisualEffectBlending, VisualEffectMaterial, VisualEffectRegion,
            VisualEffectState,
        };
        let rect = |x, y, w, h| Bounds {
            origin: Point::new(ScaledPixels(x), ScaledPixels(y)),
            size: Size::new(ScaledPixels(w), ScaledPixels(h)),
        };
        let viewport = rect(0., 50., 200., 100.);
        let mut scene = Scene::default();
        let inside_glass = PaintOperation::LiquidGlass(LiquidGlassRegion {
            id: 1,
            order: 0,
            bounds: rect(10., 30., 80., 60.),
            content_mask: rect(0., 0., 200., 200.),
            corner_radius: ScaledPixels(8.),
            tint: None,
            style: LiquidGlassStyle::Regular,
            group_id: None,
            alpha: 1.,
            triangle: None,
        });
        let outside_glass = PaintOperation::LiquidGlass(LiquidGlassRegion {
            id: 2,
            order: 0,
            bounds: rect(10., 0., 80., 40.),
            content_mask: rect(0., 0., 200., 200.),
            corner_radius: ScaledPixels(8.),
            tint: None,
            style: LiquidGlassStyle::Regular,
            group_id: None,
            alpha: 1.,
            triangle: None,
        });
        let inside_effect = PaintOperation::VisualEffect(VisualEffectRegion {
            id: 3,
            order: 0,
            bounds: rect(10., 30., 80., 60.),
            content_mask: rect(0., 0., 200., 200.),
            continuous: false,
            corner_radii: Corners::default(),
            material: VisualEffectMaterial::Sidebar,
            blending: VisualEffectBlending::WithinWindow,
            state: VisualEffectState::Active,
            emphasized: false,
            appearance: BackdropAppearance::System,
            layers: None,
            alpha: 1.,
            triangle: None,
        });
        insert_effect_clipped(&mut scene, &inside_glass, Point::default(), viewport);
        insert_effect_clipped(&mut scene, &outside_glass, Point::default(), viewport);
        insert_effect_clipped(&mut scene, &inside_effect, Point::default(), viewport);
        assert_eq!(scene.liquid_glass_regions.len(), 1);
        assert_eq!(scene.liquid_glass_regions[0].id, 1);
        assert_eq!(scene.liquid_glass_regions[0].content_mask, viewport);
        assert_eq!(scene.visual_effect_regions.len(), 1);
        assert_eq!(scene.visual_effect_regions[0].content_mask, viewport);
    }
}

#[cfg(test)]
#[path = "../tests/layer_primitives.rs"]
mod layer_primitive_tests;
