// todo("windows"): remove
#![cfg_attr(windows, allow(dead_code))]

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    AtlasTextureId, AtlasTile, Background, Bounds, ContentMask, Corners, Edges, HitboxId, Hsla,
    NativeViewId, Path, PathTiles, Pixels, Point, Radians, Rgba, ScaledPixels, Size,
    TimedTransformation, bounds_tree::BoundsTree, point, size,
};
use smallvec::{SmallVec, smallvec};
use std::{
    collections::VecDeque, fmt::Debug, iter::Peekable, ops::Range, rc::Rc, slice, time::Duration,
};

mod group;
mod paint_effects;
mod underlay;
mod visual_effect;

pub use group::{
    CompositedGroup, LiftedGlassBacking, NativeGlassSurface, PaintGroup, SceneBatch, ScrollBlur,
};
pub use paint_effects::{FadeEdge, FadeMask};
pub(crate) use paint_effects::{FadeRamp, PaintTransform};

pub use visual_effect::*;

#[expect(missing_docs)]
pub type DrawOrder = u32;

/// A boolean stored as a `u32` so that GPU-facing structs contain no
/// compiler-inserted padding bytes, which would be undefined behavior to
/// reinterpret as `&[u8]` when writing instance buffers. Guaranteed to be
/// `0` or `1` by construction; shaders read it as a `u32`/`uint`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
#[repr(transparent)]
pub struct PaddedBool32(u32);

impl From<bool> for PaddedBool32 {
    fn from(value: bool) -> Self {
        PaddedBool32(value as u32)
    }
}

impl PaddedBool32 {
    /// The wrapped boolean.
    pub fn as_bool(self) -> bool {
        self.0 != 0
    }
}

struct Layer {
    primitives: SmallVec<[Range<usize>; 1]>,
    bounds: Bounds<ScaledPixels>,
    max_kind: PrimitiveKind,
    max_shared_kind: PrimitiveKind,
    /// Whether a native view was painted in the layer, which then can't be
    /// drawn as one: what was painted after the view has to cover it.
    has_native_view: bool,
}

struct LayerMark {
    primitives: usize,
    last_end: Option<usize>,
    bounds: Bounds<ScaledPixels>,
    max_kind: PrimitiveKind,
    max_shared_kind: PrimitiveKind,
    has_native_view: bool,
}

pub(crate) struct SceneMark {
    operations: usize,
    shadows: usize,
    quads: usize,
    paths: usize,
    underlines: usize,
    monochrome_sprites: usize,
    subpixel_sprites: usize,
    polychrome_sprites: usize,
    surfaces: usize,
    native_views: usize,
    liquid_glass_regions: usize,
    visual_effect_regions: usize,
    groups: usize,
    adopted_native_views: usize,
    native_holes: usize,
    lifted_glass_backings: usize,
    lifted_glass: usize,
    attached_in_order: usize,
    animations: usize,
    fallbacks: usize,
    group_frosts: usize,
    liquid_glass_paints: usize,
    glass_surface_paints: usize,
    capture: Option<usize>,
    paint_transform: Option<PaintTransform>,
    fade_ramps: usize,
    layers: usize,
    scene_layers: usize,
    layer_stack: usize,
    open_layer: Option<LayerMark>,
    open_groups: usize,
    group: Option<Box<SceneMark>>,
}

#[allow(missing_docs)]
pub struct SceneSnapshot {
    paint_operations: Vec<PaintOperation>,
    pub(crate) animations: Vec<SpriteAnimation>,
    fallbacks: Vec<(usize, Vec<Primitive>)>,
    group_frosts: Vec<(usize, Vec<Primitive>)>,
}

fn recorded_at(recorded: &[(usize, Vec<Primitive>)], index: usize) -> Option<Vec<Primitive>> {
    recorded
        .binary_search_by_key(&index, |(at, _)| *at)
        .ok()
        .map(|found| recorded[found].1.clone())
}

impl SceneSnapshot {
    pub(crate) fn fallback_at(&self, index: usize) -> Option<Vec<Primitive>> {
        recorded_at(&self.fallbacks, index)
    }

    pub(crate) fn group_frost_at(&self, index: usize) -> Option<Vec<Primitive>> {
        recorded_at(&self.group_frosts, index)
    }
}

const MAX_DIRTY_TILE_BUFFERS: usize = 8;
const MAX_DIRTY_TILE_BUFFER_CAP: usize = 1024;
const SCENE_TRIM_WINDOW: u8 = 8;
const SCENE_TRIM_MIN_CAP: usize = 256;

#[derive(Default)]
struct SceneTrimTracker {
    clears: u8,
    aux_used_mask: u16,
    paint_operations: usize,
    quads: usize,
    monochrome_sprites: usize,
    subpixel_sprites: usize,
    polychrome_sprites: usize,
    shadows: usize,
    paths: usize,
    underlines: usize,
    pending_layers: usize,
    layer_stack: usize,
}

fn shrink_if_unused<T>(vec: &mut Vec<T>, mask: u16, bit: u16) {
    if mask & bit == 0 && vec.capacity() > 0 {
        vec.shrink_to(0);
    }
}

fn trim_vec<T>(vec: &mut Vec<T>, peak: usize) {
    if peak == 0 {
        if vec.capacity() > 0 {
            vec.shrink_to(0);
        }
        return;
    }
    let floor = peak.saturating_mul(2).max(SCENE_TRIM_MIN_CAP);
    if vec.capacity() > floor.saturating_mul(2) {
        vec.shrink_to(floor);
    }
}

fn trim_deque<T>(deque: &mut VecDeque<T>, peak: usize) {
    if peak == 0 {
        if deque.capacity() > 0 {
            deque.shrink_to(0);
        }
        return;
    }
    let floor = peak.saturating_mul(2).max(SCENE_TRIM_MIN_CAP);
    if deque.capacity() > floor.saturating_mul(2) {
        deque.shrink_to(floor);
    }
}

pub(super) fn sort_small_by_order<T>(slice: &mut [T], key: fn(&T) -> DrawOrder) {
    if slice.len() > 32 {
        if !slice.is_sorted_by_key(|item| key(item)) {
            slice.sort_by_key(key);
        }
        return;
    }
    for i in 1..slice.len() {
        let k = key(&slice[i]);
        let mut j = i;
        while j > 0 && key(&slice[j - 1]) > k {
            slice.swap(j - 1, j);
            j -= 1;
        }
    }
}

#[derive(Default)]
#[expect(missing_docs)]
pub struct Scene {
    pub traffic_lights: Option<(Point<Pixels>, f32)>,
    pub client_corner_radii: Corners<ScaledPixels>,
    pub(crate) paint_operations: Vec<PaintOperation>,
    pub(crate) primitive_bounds: BoundsTree<ScaledPixels>,
    layer_stack: Vec<usize>,
    pending_layers: VecDeque<Layer>,
    pub shadows: Vec<Shadow>,
    pub quads: Vec<Quad>,
    pub paths: Vec<PaintedPath>,
    pub underlines: Vec<Underline>,
    pub monochrome_sprites: Vec<MonochromeSprite>,
    pub subpixel_sprites: Vec<SubpixelSprite>,
    pub polychrome_sprites: Vec<PolychromeSprite>,
    pub surfaces: Vec<PaintSurface>,
    pub native_views: Vec<PaintNativeView>,
    pub liquid_glass_regions: Vec<LiquidGlassRegion>,
    pub visual_effect_regions: Vec<VisualEffectRegion>,
    pub groups: Vec<PaintGroup>,
    open_groups: Vec<group::OpenGroup>,
    adopted_native_views: Vec<PaintNativeView>,
    pub native_holes: Vec<(DrawOrder, Bounds<ScaledPixels>)>,
    pub lifted_glass_backings: Vec<LiftedGlassBacking>,
    lifted_glass: Vec<u64>,
    attached_in_order: Vec<PaintNativeView>,
    pub(crate) animations: Vec<SpriteAnimation>,
    pub(crate) source_animations: Option<Vec<SpriteAnimation>>,
    pub(crate) last_animation_elapsed: Option<Duration>,
    paint_transform: Option<PaintTransform>,
    fade_ramps: SmallVec<[FadeRamp; 2]>,
    fallbacks: Vec<(usize, Vec<Primitive>)>,
    group_frosts: Vec<(usize, Vec<Primitive>)>,
    liquid_glass_paints: usize,
    glass_surface_paints: usize,
    capture: Option<Vec<Primitive>>,
    pub(crate) sort_scratch: crate::fast::scene::SortScratch,
    pub(crate) fast_rounded_clip: crate::fast::rounded_clip::SceneClips,
    pub(crate) fast_quad_pieces: Option<smallvec::SmallVec<[Quad; 5]>>,
    pub layers: crate::fast::layers::scene::SceneLayers,
    dirty_tile_buffers: Vec<Vec<crate::TileCoord>>,
    pub(crate) fast_popups: crate::fast::beyond_window::bands::ScenePopups,
    trim_tracker: SceneTrimTracker,
}

#[expect(missing_docs)]
impl Scene {
    #[allow(dead_code)]
    pub(crate) fn copy_dirty_tiles(&mut self, tiles: &[crate::TileCoord]) -> Vec<crate::TileCoord> {
        if tiles.is_empty() {
            return Vec::new();
        }
        let mut buffer = self.dirty_tile_buffers.pop().unwrap_or_default();
        buffer.extend_from_slice(tiles);
        buffer
    }

    pub(crate) fn copy_platform_state_from(&mut self, source: &Self) {
        self.traffic_lights = source.traffic_lights;
        self.client_corner_radii = source.client_corner_radii;
    }

    pub fn clear(&mut self) {
        self.traffic_lights = None;
        self.client_corner_radii = Corners::default();
        self.clear_paint();
    }

    pub(crate) fn clear_paint(&mut self) {
        self.trim_tracker.paint_operations = self
            .trim_tracker
            .paint_operations
            .max(self.paint_operations.len());
        self.trim_tracker.quads = self.trim_tracker.quads.max(self.quads.len());
        self.trim_tracker.monochrome_sprites = self
            .trim_tracker
            .monochrome_sprites
            .max(self.monochrome_sprites.len());
        self.trim_tracker.subpixel_sprites = self
            .trim_tracker
            .subpixel_sprites
            .max(self.subpixel_sprites.len());
        self.trim_tracker.polychrome_sprites = self
            .trim_tracker
            .polychrome_sprites
            .max(self.polychrome_sprites.len());
        self.trim_tracker.shadows = self.trim_tracker.shadows.max(self.shadows.len());
        self.trim_tracker.paths = self.trim_tracker.paths.max(self.paths.len());
        self.trim_tracker.underlines = self.trim_tracker.underlines.max(self.underlines.len());
        self.trim_tracker.pending_layers = self
            .trim_tracker
            .pending_layers
            .max(self.pending_layers.len());
        self.trim_tracker.layer_stack = self.trim_tracker.layer_stack.max(self.layer_stack.len());
        let mut aux_mask = 0u16;
        if !self.fallbacks.is_empty() {
            aux_mask |= 1 << 0;
        }
        if !self.group_frosts.is_empty() {
            aux_mask |= 1 << 1;
        }
        if !self.animations.is_empty() {
            aux_mask |= 1 << 2;
        }
        if !self.surfaces.is_empty() {
            aux_mask |= 1 << 3;
        }
        if !self.native_views.is_empty() {
            aux_mask |= 1 << 4;
        }
        if !self.liquid_glass_regions.is_empty() {
            aux_mask |= 1 << 5;
        }
        if !self.visual_effect_regions.is_empty() {
            aux_mask |= 1 << 6;
        }
        if !self.groups.is_empty() {
            aux_mask |= 1 << 7;
        }
        if !self.adopted_native_views.is_empty() {
            aux_mask |= 1 << 8;
        }
        if !self.native_holes.is_empty() {
            aux_mask |= 1 << 9;
        }
        if !self.lifted_glass_backings.is_empty() {
            aux_mask |= 1 << 10;
        }
        if !self.lifted_glass.is_empty() {
            aux_mask |= 1 << 11;
        }
        if !self.attached_in_order.is_empty() {
            aux_mask |= 1 << 12;
        }
        self.trim_tracker.aux_used_mask |= aux_mask;
        self.trim_tracker.clears = self.trim_tracker.clears.saturating_add(1);

        for frame in &mut self.layers.frames {
            if frame.dirty_tiles.capacity() > 0 {
                let mut tiles = std::mem::take(&mut frame.dirty_tiles);
                if self.dirty_tile_buffers.len() < MAX_DIRTY_TILE_BUFFERS
                    && tiles.capacity() <= MAX_DIRTY_TILE_BUFFER_CAP
                {
                    tiles.clear();
                    self.dirty_tile_buffers.push(tiles);
                }
            }
        }
        if self.fast_rounded_clip.compiled {
            self.fast_rounded_clip
                .trees
                .recycle(&mut self.layers.frames);
        }
        crate::fast::rounded_clip::clear(self);
        self.paint_operations.clear();
        self.primitive_bounds.clear();
        self.layer_stack.clear();
        self.pending_layers.clear();
        self.paths.clear();
        self.shadows.clear();
        self.quads.clear();
        self.underlines.clear();
        self.monochrome_sprites.clear();
        self.subpixel_sprites.clear();
        self.polychrome_sprites.clear();
        self.surfaces.clear();
        crate::fast::layers::scene::SceneLayers::clear(&mut self.layers);
        crate::fast::beyond_window::bands::ScenePopups::clear(&mut self.fast_popups);
        self.native_views.clear();
        self.liquid_glass_regions.clear();
        self.visual_effect_regions.clear();
        self.groups.clear();
        self.open_groups.clear();
        self.adopted_native_views.clear();
        self.native_holes.clear();
        self.lifted_glass_backings.clear();
        self.lifted_glass.clear();
        self.attached_in_order.clear();
        self.animations.clear();
        self.source_animations = None;
        self.last_animation_elapsed = None;
        self.paint_transform = None;
        self.fade_ramps.clear();
        self.fallbacks.clear();
        self.group_frosts.clear();
        self.liquid_glass_paints = 0;
        self.glass_surface_paints = 0;
        self.capture = None;

        if self.trim_tracker.clears >= SCENE_TRIM_WINDOW {
            self.trim_buffers();
        }
    }

    pub(crate) fn trim_idle_memory(&mut self) {
        self.trim_tracker = Default::default();
        self.trim_buffers();
        self.release_sort_scratch();
    }

    pub(crate) fn release_sort_scratch(&mut self) {
        self.sort_scratch = Default::default();
    }

    #[cold]
    #[inline(never)]
    fn trim_buffers(&mut self) {
        let peaks = std::mem::take(&mut self.trim_tracker);
        trim_vec(&mut self.paint_operations, peaks.paint_operations);
        trim_vec(&mut self.quads, peaks.quads);
        trim_vec(&mut self.monochrome_sprites, peaks.monochrome_sprites);
        trim_vec(&mut self.subpixel_sprites, peaks.subpixel_sprites);
        trim_vec(&mut self.polychrome_sprites, peaks.polychrome_sprites);
        trim_vec(&mut self.shadows, peaks.shadows);
        trim_vec(&mut self.paths, peaks.paths);
        trim_vec(&mut self.underlines, peaks.underlines);
        trim_deque(&mut self.pending_layers, peaks.pending_layers);
        trim_vec(&mut self.layer_stack, peaks.layer_stack);
        let mask = peaks.aux_used_mask;
        shrink_if_unused(&mut self.fallbacks, mask, 1 << 0);
        shrink_if_unused(&mut self.group_frosts, mask, 1 << 1);
        shrink_if_unused(&mut self.animations, mask, 1 << 2);
        shrink_if_unused(&mut self.surfaces, mask, 1 << 3);
        shrink_if_unused(&mut self.native_views, mask, 1 << 4);
        shrink_if_unused(&mut self.liquid_glass_regions, mask, 1 << 5);
        shrink_if_unused(&mut self.visual_effect_regions, mask, 1 << 6);
        shrink_if_unused(&mut self.groups, mask, 1 << 7);
        shrink_if_unused(&mut self.adopted_native_views, mask, 1 << 8);
        shrink_if_unused(&mut self.native_holes, mask, 1 << 9);
        shrink_if_unused(&mut self.lifted_glass_backings, mask, 1 << 10);
        shrink_if_unused(&mut self.lifted_glass, mask, 1 << 11);
        shrink_if_unused(&mut self.attached_in_order, mask, 1 << 12);
        if self.dirty_tile_buffers.len() > MAX_DIRTY_TILE_BUFFERS {
            self.dirty_tile_buffers.truncate(MAX_DIRTY_TILE_BUFFERS);
        }
    }

    pub(crate) fn collect_live_atlas_tiles(
        &self,
        live: &mut collections::FxHashSet<(AtlasTextureId, u32)>,
        visited: &mut collections::FxHashSet<*const Scene>,
    ) {
        if !visited.insert(std::ptr::from_ref(self)) {
            return;
        }
        for sprite in &self.polychrome_sprites {
            live.insert((sprite.tile.texture_id, sprite.tile.tile_id.0));
        }
        for sprite in &self.monochrome_sprites {
            live.insert((sprite.tile.texture_id, sprite.tile.tile_id.0));
        }
        for group in &self.groups {
            group
                .content
                .borrow()
                .collect_live_atlas_tiles(live, visited);
        }
        for op in &self.paint_operations {
            collect_operation_atlas_tiles(op, live, visited);
        }
        for (_, primitives) in &self.fallbacks {
            for primitive in primitives {
                collect_primitive_atlas_tiles(primitive, live, visited);
            }
        }
        for (_, primitives) in &self.group_frosts {
            for primitive in primitives {
                collect_primitive_atlas_tiles(primitive, live, visited);
            }
        }
        if let Some(primitives) = &self.capture {
            for primitive in primitives {
                collect_primitive_atlas_tiles(primitive, live, visited);
            }
        }
        for frame in &self.layers.frames {
            for op in frame.content.operations() {
                collect_operation_atlas_tiles(op, live, visited);
            }
        }
    }
}

pub(crate) fn collect_primitive_atlas_tiles(
    primitive: &Primitive,
    live: &mut collections::FxHashSet<(AtlasTextureId, u32)>,
    visited: &mut collections::FxHashSet<*const Scene>,
) {
    match primitive {
        Primitive::PolychromeSprite(sprite) => {
            live.insert((sprite.tile.texture_id, sprite.tile.tile_id.0));
        }
        Primitive::MonochromeSprite(sprite) => {
            live.insert((sprite.tile.texture_id, sprite.tile.tile_id.0));
        }
        Primitive::Group(group) => {
            group
                .content
                .borrow()
                .collect_live_atlas_tiles(live, visited);
        }
        _ => {}
    }
}

pub(crate) fn collect_operation_atlas_tiles(
    operation: &PaintOperation,
    live: &mut collections::FxHashSet<(AtlasTextureId, u32)>,
    visited: &mut collections::FxHashSet<*const Scene>,
) {
    if let PaintOperation::Primitive(primitive) = operation {
        collect_primitive_atlas_tiles(primitive, live, visited);
    }
}

#[expect(missing_docs)]
impl Scene {
    pub(crate) fn mark(&self) -> SceneMark {
        SceneMark {
            operations: self.paint_operations.len(),
            shadows: self.shadows.len(),
            quads: self.quads.len(),
            paths: self.paths.len(),
            underlines: self.underlines.len(),
            monochrome_sprites: self.monochrome_sprites.len(),
            subpixel_sprites: self.subpixel_sprites.len(),
            polychrome_sprites: self.polychrome_sprites.len(),
            surfaces: self.surfaces.len(),
            native_views: self.native_views.len(),
            liquid_glass_regions: self.liquid_glass_regions.len(),
            visual_effect_regions: self.visual_effect_regions.len(),
            groups: self.groups.len(),
            adopted_native_views: self.adopted_native_views.len(),
            native_holes: self.native_holes.len(),
            lifted_glass_backings: self.lifted_glass_backings.len(),
            lifted_glass: self.lifted_glass.len(),
            attached_in_order: self.attached_in_order.len(),
            animations: self.animations.len(),
            fallbacks: self.fallbacks.len(),
            group_frosts: self.group_frosts.len(),
            liquid_glass_paints: self.liquid_glass_paints,
            glass_surface_paints: self.glass_surface_paints,
            capture: self.capture.as_ref().map(Vec::len),
            paint_transform: self.paint_transform,
            fade_ramps: self.fade_ramps.len(),
            layers: self.pending_layers.len(),
            scene_layers: self.layers.frames.len(),
            layer_stack: self.layer_stack.len(),
            open_layer: self
                .layer_stack
                .last()
                .and_then(|index| self.pending_layers.get(*index))
                .map(|layer| LayerMark {
                    primitives: layer.primitives.len(),
                    last_end: layer.primitives.last().map(|range| range.end),
                    bounds: layer.bounds,
                    max_kind: layer.max_kind,
                    max_shared_kind: layer.max_shared_kind,
                    has_native_view: layer.has_native_view,
                }),
            open_groups: self.open_groups.len(),
            group: self
                .open_groups
                .last()
                .map(|open| Box::new(open.scene.mark())),
        }
    }

    pub(crate) fn rollback(&mut self, mark: &SceneMark) {
        self.open_groups.truncate(mark.open_groups);
        if let Some(group) = mark.group.as_deref()
            && let Some(open) = self.open_groups.last_mut()
        {
            open.scene.rollback(group);
        }
        self.paint_operations.truncate(mark.operations);
        self.shadows.truncate(mark.shadows);
        self.quads.truncate(mark.quads);
        self.paths.truncate(mark.paths);
        self.underlines.truncate(mark.underlines);
        self.monochrome_sprites.truncate(mark.monochrome_sprites);
        self.subpixel_sprites.truncate(mark.subpixel_sprites);
        self.polychrome_sprites.truncate(mark.polychrome_sprites);
        self.surfaces.truncate(mark.surfaces);
        self.native_views.truncate(mark.native_views);
        self.liquid_glass_regions
            .truncate(mark.liquid_glass_regions);
        self.visual_effect_regions
            .truncate(mark.visual_effect_regions);
        self.groups.truncate(mark.groups);
        self.adopted_native_views
            .truncate(mark.adopted_native_views);
        self.native_holes.truncate(mark.native_holes);
        self.lifted_glass_backings
            .truncate(mark.lifted_glass_backings);
        self.lifted_glass.truncate(mark.lifted_glass);
        self.attached_in_order.truncate(mark.attached_in_order);
        self.animations.truncate(mark.animations);
        self.fallbacks.truncate(mark.fallbacks);
        self.group_frosts.truncate(mark.group_frosts);
        self.liquid_glass_paints = mark.liquid_glass_paints;
        self.glass_surface_paints = mark.glass_surface_paints;
        match mark.capture {
            Some(captured) => {
                if let Some(capture) = self.capture.as_mut() {
                    capture.truncate(captured);
                }
            }
            None => self.capture = None,
        }
        self.paint_transform = mark.paint_transform;
        self.fade_ramps.truncate(mark.fade_ramps);
        self.pending_layers.truncate(mark.layers);
        self.layers.frames.truncate(mark.scene_layers);
        self.layer_stack.truncate(mark.layer_stack);
        if let Some(open_layer) = mark.open_layer.as_ref()
            && let Some(index) = self.layer_stack.last().copied()
            && let Some(layer) = self.pending_layers.get_mut(index)
        {
            layer.primitives.truncate(open_layer.primitives);
            if let Some(end) = open_layer.last_end
                && let Some(range) = layer.primitives.last_mut()
            {
                range.end = end;
            }
            layer.bounds = open_layer.bounds;
            layer.max_kind = open_layer.max_kind;
            layer.max_shared_kind = open_layer.max_shared_kind;
            layer.has_native_view = open_layer.has_native_view;
        }
    }

    /// The scale applied to what is inserted now.
    pub(crate) fn paint_transform(&self) -> Option<PaintTransform> {
        self.paint_transform
    }

    /// Replaces the scale applied to what is inserted, returning the last.
    pub(crate) fn set_paint_transform(
        &mut self,
        transform: Option<PaintTransform>,
    ) -> Option<PaintTransform> {
        std::mem::replace(&mut self.paint_transform, transform)
    }

    /// What changes the primitives inserted now, which a replayed range of
    /// a previous scene must have been inserted under too.
    pub(crate) fn paint_effects(&self) -> (Option<PaintTransform>, SmallVec<[FadeRamp; 2]>) {
        (self.paint_transform, self.fade_ramps.clone())
    }

    /// Fades what is inserted until the matching [`Self::pop_fade_ramp`].
    pub(crate) fn push_fade_ramp(&mut self, ramp: FadeRamp) {
        self.fade_ramps.push(ramp);
    }

    pub(crate) fn pop_fade_ramp(&mut self) {
        self.fade_ramps.pop();
    }

    #[cold]
    #[inline(never)]
    fn apply_paint_effects(&self, primitive: Primitive, insert: &mut dyn FnMut(Primitive)) {
        let mut transformed = SmallVec::<[Primitive; 2]>::new();
        match self.paint_transform {
            Some(transform) => transform.apply(primitive, &mut |piece| transformed.push(piece)),
            None => transformed.push(primitive),
        }
        for primitive in transformed {
            let steps = FadeRamp::steps(&self.fade_ramps, &primitive);
            let mut pieces: SmallVec<[Primitive; 1]> = smallvec![primitive];
            for (ramp, step) in self.fade_ramps.iter().zip(steps) {
                let mut faded = SmallVec::new();
                for piece in pieces {
                    ramp.apply(piece, step, &mut |piece| faded.push(piece));
                }
                pieces = faded;
            }
            for piece in pieces {
                insert(piece);
            }
        }
    }

    pub(crate) fn insert_animated_sprite(
        &mut self,
        mut sprite: MonochromeSprite,
        animation: SpriteAnimation,
    ) {
        if self.paint_transform.is_none() && self.fade_ramps.is_empty() {
            self.insert_animated_sprite_unaffected(sprite, animation);
            return;
        }
        sprite.animation = SpriteAnimationId(self.animations.len() as u32);
        let animation = match self.paint_transform {
            Some(transform) => transform.animation(animation),
            None => animation,
        };
        let mut pieces = SmallVec::<[MonochromeSprite; 1]>::new();
        self.apply_paint_effects(sprite.into(), &mut |piece| {
            if let Primitive::MonochromeSprite(sprite) = piece {
                pieces.push(sprite);
            }
        });
        for piece in pieces {
            self.insert_animated_sprite_unaffected(piece, animation);
        }
    }

    pub(crate) fn insert_animated_sprite_unaffected(
        &mut self,
        mut sprite: MonochromeSprite,
        mut animation: SpriteAnimation,
    ) {
        if let Some(open) = self.open_groups.last_mut() {
            if Primitive::MonochromeSprite(sprite)
                .clipped_bounds()
                .is_empty()
            {
                return;
            }
            open.scene
                .insert_animated_sprite_unaffected(sprite, animation);
            sprite.animation = SpriteAnimationId(self.animations.len() as u32);
            animation.base_color = sprite.color;
            animation.sprite_index = usize::MAX;
            self.animations.push(animation);
            self.paint_operations
                .push(PaintOperation::Primitive(sprite.into()));
            return;
        }
        sprite.animation = SpriteAnimationId(self.animations.len() as u32);
        animation.base_color = sprite.color;
        if self.try_insert_primitive(sprite.into()) {
            self.animations.push(animation);
        }
    }

    /// How long the window may wait between presents of this scene while only
    /// its animations need a frame: `None` when nothing in it animates, and
    /// zero when an animation wants every frame.
    pub(crate) fn animation_for(&self, id: SpriteAnimationId) -> Option<SpriteAnimation> {
        self.source_animations
            .as_deref()
            .unwrap_or(&self.animations)
            .get(id.0 as usize)
            .copied()
    }

    pub(crate) fn animation_frame_interval(&self) -> Option<Duration> {
        const GEOMETRY_KEY: crate::LayerKey = crate::LayerKey(u32::MAX);
        self.animations
            .iter()
            .map(|animation| {
                animation
                    .transformation
                    .min_frame_interval()
                    .unwrap_or_default()
            })
            .chain(
                self.groups
                    .iter()
                    .filter_map(|group| group.content.borrow().animation_frame_interval()),
            )
            .chain(
                self.layers
                    .frames
                    .iter()
                    .filter(|frame| frame.tile_size == 0 && frame.key != GEOMETRY_KEY)
                    .filter_map(|frame| frame.content.scene()?.animation_frame_interval()),
            )
            .min()
    }

    /// Moves every animated sprite to its pose at `elapsed` time on the app's
    /// synced animation clock, without the scene being rebuilt.
    pub(crate) fn advance_animations(&mut self, elapsed: Duration) {
        const GEOMETRY_KEY: crate::LayerKey = crate::LayerKey(u32::MAX);
        self.last_animation_elapsed = Some(elapsed);
        for animation in &self.animations {
            let Some(sprite) = self.monochrome_sprites.get_mut(animation.sprite_index) else {
                continue;
            };
            let pose = animation.transformation.at(elapsed);
            let matrix = pose.into_matrix(animation.center, animation.scale_factor);
            sprite.transformation = match animation.paint_matrix {
                Some(paint_matrix) => paint_matrix.compose(matrix),
                None => matrix,
            };
            sprite.color = animation.base_color.opacity(pose.alpha_factor());
        }
        for group in &self.groups {
            group.content.borrow_mut().advance_animations(elapsed);
        }
        for frame in &mut self.layers.frames {
            if frame.tile_size == 0
                && frame.key != GEOMETRY_KEY
                && let Some(child) = frame.content.scene_mut()
            {
                child.advance_animations(elapsed);
            }
        }
    }

    pub fn len(&self) -> usize {
        self.paint_operations.len()
    }

    pub fn push_layer(&mut self, bounds: Bounds<ScaledPixels>) {
        if let Some(open) = self.open_groups.last_mut() {
            open.scene.push_layer(bounds);
            self.paint_operations
                .push(PaintOperation::StartLayer(bounds));
            return;
        }
        self.layer_stack.push(self.pending_layers.len());
        self.pending_layers.push_back(Layer {
            primitives: SmallVec::new(),
            bounds: Bounds::default(),
            max_kind: PrimitiveKind::Shadow,
            max_shared_kind: PrimitiveKind::NativeView,
            has_native_view: false,
        });
        self.paint_operations
            .push(PaintOperation::StartLayer(bounds));
    }

    pub fn pop_layer(&mut self) {
        if let Some(open) = self.open_groups.last_mut() {
            open.scene.pop_layer();
            self.paint_operations.push(PaintOperation::EndLayer);
            return;
        }
        self.layer_stack.pop();
        if self.layer_stack.is_empty() {
            while let Some(layer) = self.pending_layers.pop_front() {
                self.insert_layer(layer);
            }
        }
        self.paint_operations.push(PaintOperation::EndLayer);
    }

    fn insert_layer(&mut self, layer: Layer) {
        if layer.primitives.is_empty() {
            return;
        }
        if layer.has_native_view {
            self.insert_layer_around_native_views(layer);
            return;
        }
        let order =
            crate::fast::beyond_window::bands::order(self, layer.bounds, layer.primitives[0].start);
        for index in layer.primitives.into_iter().flatten() {
            // fast: the painted primitive keeps its draw order too (fast::layers reads it).
            if let PaintOperation::Primitive(primitive) = &mut self.paint_operations[index] {
                crate::fast::scene::set_draw_order(primitive, order);
                match primitive {
                    Primitive::Quad(quad) => self.quads.push(*quad),
                    Primitive::MonochromeSprite(sprite) => self.monochrome_sprites.push(*sprite),
                    Primitive::SubpixelSprite(sprite) => self.subpixel_sprites.push(*sprite),
                    Primitive::PolychromeSprite(sprite) => self.polychrome_sprites.push(*sprite),
                    _ => {
                        let primitive = primitive.clone();
                        self.push_primitive(primitive, order);
                    }
                }
            }
        }
    }

    /// Inserts a layer that a native view was painted in.
    ///
    /// A layer's primitives share one place in the drawing order, where they
    /// are drawn by kind and not in the order they were painted. A native
    /// view erases what is drawn before it, so the layer is inserted in parts:
    /// what was painted before each view, the view, and what was painted after.
    fn insert_layer_around_native_views(&mut self, layer: Layer) {
        let mut part = Vec::new();
        for index in layer.primitives.into_iter().flatten() {
            match &self.paint_operations[index] {
                PaintOperation::Primitive(primitive)
                    if primitive.kind() == PrimitiveKind::NativeView =>
                {
                    let primitive = (index, primitive.clone());
                    self.insert_layer_part(std::mem::take(&mut part));
                    self.insert_layer_part(vec![primitive]);
                }
                PaintOperation::Primitive(primitive)
                    if let Some(natives) = Self::group_natives_of(primitive) =>
                {
                    let primitive = (index, primitive.clone());
                    self.insert_layer_part(std::mem::take(&mut part));
                    self.place_group_natives(&natives);
                    self.insert_layer_part(vec![primitive]);
                }
                PaintOperation::Primitive(primitive) => part.push((index, primitive.clone())),
                PaintOperation::LiquidGlass(region) => {
                    let region = *region;
                    let fallback = self.fallback_at(index);
                    self.insert_layer_part(std::mem::take(&mut part));
                    self.place_liquid_glass(region, fallback);
                }
                PaintOperation::VisualEffect(region) => {
                    let region = region.clone();
                    let fallback = self.fallback_at(index);
                    self.insert_layer_part(std::mem::take(&mut part));
                    self.place_visual_effect(region, fallback);
                }
                PaintOperation::StartLayer(_)
                | PaintOperation::EndLayer
                | PaintOperation::StartGroup(_)
                | PaintOperation::EndGroup
                | PaintOperation::FastRoundedClip(_) => {}
            }
        }
        self.insert_layer_part(part);
    }

    fn insert_layer_part(&mut self, primitives: Vec<(usize, Primitive)>) {
        let Some((_, first)) = primitives.first() else {
            return;
        };
        let mut bounds = first.clipped_bounds();
        let mut max_kind = PrimitiveKind::Shadow;
        let mut max_shared_kind = PrimitiveKind::NativeView;
        for (_, primitive) in &primitives {
            let kind = primitive.kind();
            bounds = bounds.join(&primitive.clipped_bounds());
            max_kind = max_kind.max(kind);
            max_shared_kind = max_shared_kind.min(kind.max_shared_kind());
        }
        let order = crate::fast::beyond_window::bands::order(self, bounds, primitives[0].0);
        for (index, primitive) in primitives {
            // fast: the painted primitive keeps its draw order too (fast::layers reads it).
            if let PaintOperation::Primitive(painted) = &mut self.paint_operations[index] {
                crate::fast::scene::set_draw_order(painted, order);
            }
            self.push_primitive(primitive, order);
        }
    }

    #[inline]
    pub fn insert_primitive(&mut self, primitive: impl Into<Primitive>) {
        let primitive = primitive.into();
        if self.fast_quad_pieces.is_none() && !self.effects_active() {
            self.try_insert_primitive(primitive);
            return;
        }
        self.insert_with_effects(primitive);
    }

    #[cold]
    #[inline(never)]
    fn insert_with_effects(&mut self, primitive: Primitive) {
        let Some(primitive) = crate::fast::scene::quad_piece(self, primitive) else {
            return;
        };
        if self.capture.is_some() {
            let mut pieces = SmallVec::<[Primitive; 1]>::new();
            self.apply_paint_effects(primitive, &mut |piece| pieces.push(piece));
            if let Some(capture) = &mut self.capture {
                capture.extend(
                    pieces
                        .into_iter()
                        .filter(|piece| !piece.clipped_bounds().is_empty()),
                );
            }
            return;
        }
        if self.paint_transform.is_none() && self.fade_ramps.is_empty() {
            self.try_insert_primitive(primitive);
            return;
        }
        let mut pieces = SmallVec::<[Primitive; 1]>::new();
        self.apply_paint_effects(primitive, &mut |piece| pieces.push(piece));
        for piece in pieces {
            self.try_insert_primitive(piece);
        }
    }

    pub fn insert_liquid_glass(&mut self, region: LiquidGlassRegion) {
        self.insert_liquid_glass_or(region, None, None);
    }

    pub fn insert_liquid_glass_with_fallback(
        &mut self,
        region: LiquidGlassRegion,
        fallback: Vec<Primitive>,
    ) {
        self.insert_liquid_glass_or(region, Some(fallback.clone()), Some(fallback));
    }

    pub fn insert_liquid_glass_with_frosts(
        &mut self,
        region: LiquidGlassRegion,
        fallback: Vec<Primitive>,
        group_frost: Vec<Primitive>,
    ) {
        self.insert_liquid_glass_or(region, Some(fallback), Some(group_frost));
    }

    pub fn insert_liquid_glass_with_group_frost(
        &mut self,
        region: LiquidGlassRegion,
        frost: Vec<Primitive>,
    ) {
        self.insert_liquid_glass_or(region, None, Some(frost));
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn insert_liquid_glass_or(
        &mut self,
        region: LiquidGlassRegion,
        fallback: Option<Vec<Primitive>>,
        group_frost: Option<Vec<Primitive>>,
    ) {
        let covered = region.visible_bounds().is_empty();
        if covered && region.group_id.is_none() {
            return;
        }
        let (fallback, group_frost) = if covered {
            (None, None)
        } else {
            (fallback, group_frost)
        };
        let index = self.paint_operations.len();
        if let Some(fallback) = fallback.clone() {
            self.fallbacks.push((index, fallback));
        }
        if let Some(frost) = group_frost.clone() {
            self.group_frosts.push((index, frost));
        }
        if !self.open_groups.is_empty() {
            let visible = region.visible_bounds();
            let frost = group_frost.as_ref().or(fallback.as_ref());
            let beneath = if self.backs_glass_in_open_group(&region) {
                None
            } else {
                self.frost_over_group_paint(&underlay::GlassShape::of(&region), frost)
                    .or_else(|| {
                        self.fallback_beneath_group(region.alpha, visible, fallback.as_ref())
                    })
            };
            self.insert_native_into_group(beneath, |scene| {
                scene.insert_liquid_glass_or(region, None, None)
            });
        } else if let Some(&layer) = self.layer_stack.last()
            && let Some(layer) = self.pending_layers.get_mut(layer)
        {
            layer.bounds = layer.bounds.join(&region.visible_bounds());
            layer.has_native_view = true;
            let index = self.paint_operations.len();
            match layer.primitives.last_mut() {
                Some(range) if range.end == index => range.end += 1,
                _ => layer.primitives.push(index..index + 1),
            }
        } else {
            self.place_liquid_glass(region, fallback);
        }
        self.paint_operations
            .push(PaintOperation::LiquidGlass(region));
        self.liquid_glass_paints += 1;
    }

    #[allow(missing_docs)]
    pub fn painted_surfaces_since(
        &self,
        start: usize,
    ) -> Vec<(Bounds<ScaledPixels>, ScaledPixels)> {
        self.paint_operations
            .get(start..)
            .unwrap_or_default()
            .iter()
            .filter_map(|operation| match operation {
                PaintOperation::Primitive(Primitive::Shadow(_) | Primitive::NativeView(_)) => None,
                PaintOperation::Primitive(primitive) => {
                    let radius = match primitive {
                        Primitive::Quad(quad) => {
                            let corners = quad.corner_radii;
                            [
                                corners.top_left,
                                corners.top_right,
                                corners.bottom_right,
                                corners.bottom_left,
                            ]
                            .into_iter()
                            .fold(ScaledPixels(0.0), |most, corner| {
                                if corner.0 > most.0 { corner } else { most }
                            })
                        }
                        _ => ScaledPixels(0.0),
                    };
                    Some((primitive.clipped_bounds(), radius))
                }
                PaintOperation::LiquidGlass(region) => Some((
                    region.bounds.intersect(&region.content_mask),
                    region.corner_radius,
                )),
                _ => None,
            })
            .filter(|(bounds, _)| bounds.size.width.0 > 0.0 && bounds.size.height.0 > 0.0)
            .collect()
    }

    pub(crate) fn liquid_glass_paints(&self) -> usize {
        self.liquid_glass_paints
    }

    pub(crate) fn start_capture(&mut self) {
        self.capture = Some(Vec::new());
    }

    pub(crate) fn is_capturing(&self) -> bool {
        self.capture.is_some()
    }

    pub(crate) fn finish_capture(&mut self) -> Vec<Primitive> {
        self.capture.take().unwrap_or_default()
    }

    pub(crate) fn fallback_at(&self, index: usize) -> Option<Vec<Primitive>> {
        recorded_at(&self.fallbacks, index)
    }

    pub(crate) fn group_frost_at(&self, index: usize) -> Option<Vec<Primitive>> {
        recorded_at(&self.group_frosts, index)
    }

    fn places_fallback(
        &mut self,
        alpha: f32,
        visible: Bounds<ScaledPixels>,
        fallback: Option<Vec<Primitive>>,
    ) -> bool {
        let Some(fallback) = fallback else {
            return false;
        };
        if alpha.is_nan() || alpha >= 1. || self.native_underlay(None, visible).is_some() {
            return false;
        }
        for primitive in fallback {
            let bounds = primitive.clipped_bounds();
            if bounds.is_empty() {
                continue;
            }
            let order =
                crate::fast::beyond_window::bands::order(self, bounds, self.paint_operations.len());
            self.push_primitive(primitive, order);
        }
        true
    }

    fn place_liquid_glass(
        &mut self,
        mut region: LiquidGlassRegion,
        fallback: Option<Vec<Primitive>>,
    ) {
        if self.places_fallback(region.alpha, region.visible_bounds(), fallback) {
            return;
        }
        region.order = crate::fast::beyond_window::bands::order(
            self,
            region.visible_bounds(),
            self.paint_operations.len(),
        );
        let content_mask = ContentMask {
            bounds: region.content_mask,
        };
        let cutouts = match region.triangle {
            Some(corners) => {
                visual_effect::triangle_cutouts(region.bounds, corners, region.visible_bounds())
            }
            None => liquid_glass_cutouts(region.bounds, region.corner_radius),
        };
        for bounds in cutouts {
            if bounds.intersects(&region.content_mask) {
                self.native_views.push(PaintNativeView::cutout(
                    region.order,
                    bounds,
                    content_mask,
                    region.alpha,
                ));
            }
        }
        self.liquid_glass_regions.push(region);
    }

    pub fn attached_native_views(&self) -> impl DoubleEndedIterator<Item = &PaintNativeView> {
        let unordered = self.attached_in_order.is_empty();
        self.native_views
            .iter()
            .filter(move |native_view| unordered && native_view.id != NativeViewId::LIQUID_GLASS)
            .chain(self.adopted_native_views.iter().filter(move |_| unordered))
            .chain(self.attached_in_order.iter())
    }

    /// Returns whether the primitive was kept, rather than clipped away.
    fn try_insert_primitive(&mut self, primitive: Primitive) -> bool {
        let clipped_bounds = primitive.clipped_bounds();
        if clipped_bounds.is_empty() {
            return false;
        }
        if let Some(open) = self.open_groups.last_mut() {
            open.scene.try_insert_primitive(primitive.clone());
            self.paint_operations
                .push(PaintOperation::Primitive(primitive));
            return true;
        }

        let kind = primitive.kind();
        let natives = Self::group_natives_of(&primitive);
        if let Some(&layer) = self.layer_stack.last()
            && let Some(layer) = self.pending_layers.get_mut(layer)
        {
            layer.bounds = layer.bounds.join(&clipped_bounds);
            layer.max_kind = layer.max_kind.max(kind);
            layer.max_shared_kind = layer.max_shared_kind.min(kind.max_shared_kind());
            layer.has_native_view |= kind == PrimitiveKind::NativeView || natives.is_some();
            let index = self.paint_operations.len();
            match layer.primitives.last_mut() {
                Some(range) if range.end == index => range.end += 1,
                _ => layer.primitives.push(index..index + 1),
            }
        } else {
            if let Some(natives) = natives {
                self.place_group_natives(&natives);
            }
            let order = crate::fast::beyond_window::bands::order(
                self,
                clipped_bounds,
                self.paint_operations.len(),
            );
            self.push_ordered(primitive, order);
            return true;
        }
        self.paint_operations
            .push(PaintOperation::Primitive(primitive));
        true
    }

    // fast: fast::scene::insert_quad_pieces gives a split quad one place in the drawing order.
    pub(crate) fn composites_without_effects(&self) -> bool {
        self.liquid_glass_regions.is_empty()
            && self.visual_effect_regions.is_empty()
            && self.groups.is_empty()
            && self.native_holes.is_empty()
            && self.lifted_glass_backings.is_empty()
            && self.adopted_native_views.is_empty()
            && self.attached_in_order.is_empty()
            && self.open_groups.is_empty()
    }

    pub(crate) fn effects_active(&self) -> bool {
        !self.open_groups.is_empty()
            || self.paint_transform.is_some()
            || !self.fade_ramps.is_empty()
            || self.capture.is_some()
    }

    pub(crate) fn fast_top_level(&self) -> bool {
        self.layer_stack.is_empty()
            && self.open_groups.is_empty()
            && self.paint_transform.is_none()
            && self.fade_ramps.is_empty()
            && self.capture.is_none()
    }

    /// Pushes a primitive painted at `order` to its batch and the paint operations.
    #[inline]
    pub(crate) fn fast_push_painted(&mut self, primitive: &Primitive, order: DrawOrder) {
        match primitive {
            Primitive::Quad(q) => self.fast_push_quad(*q, order),
            Primitive::MonochromeSprite(sprite) => {
                let sprite = MonochromeSprite { order, ..*sprite };
                self.monochrome_sprites.push(sprite);
                self.paint_operations
                    .push(PaintOperation::Primitive(Primitive::MonochromeSprite(
                        sprite,
                    )));
            }
            Primitive::SubpixelSprite(sprite) => {
                let sprite = SubpixelSprite { order, ..*sprite };
                self.subpixel_sprites.push(sprite);
                self.paint_operations
                    .push(PaintOperation::Primitive(Primitive::SubpixelSprite(sprite)));
            }
            Primitive::PolychromeSprite(sprite) => {
                let sprite = PolychromeSprite { order, ..*sprite };
                self.polychrome_sprites.push(sprite);
                self.paint_operations
                    .push(PaintOperation::Primitive(Primitive::PolychromeSprite(
                        sprite,
                    )));
            }
            _ => self.push_ordered(primitive.clone(), order),
        }
    }

    #[inline]
    fn push_ordered(&mut self, mut primitive: Primitive, order: DrawOrder) {
        crate::fast::scene::set_draw_order(&mut primitive, order);
        self.push_primitive(primitive.clone(), order);
        self.paint_operations
            .push(PaintOperation::Primitive(primitive));
    }

    #[inline]
    pub(crate) fn fast_push_quad(&mut self, quad: Quad, order: DrawOrder) {
        let quad = Quad { order, ..quad };
        self.quads.push(quad);
        self.paint_operations
            .push(PaintOperation::Primitive(Primitive::Quad(quad)));
    }

    fn push_primitive(&mut self, primitive: Primitive, order: DrawOrder) {
        match primitive {
            Primitive::Shadow(shadow) => self.shadows.push(Shadow { order, ..shadow }),
            Primitive::Quad(quad) => self.quads.push(Quad { order, ..quad }),
            Primitive::Path(mut path) => {
                path.order = order;
                self.paths.push(path);
            }
            Primitive::Underline(underline) => {
                self.underlines.push(Underline { order, ..underline })
            }
            Primitive::MonochromeSprite(sprite) => self
                .monochrome_sprites
                .push(MonochromeSprite { order, ..sprite }),
            Primitive::SubpixelSprite(sprite) => self
                .subpixel_sprites
                .push(SubpixelSprite { order, ..sprite }),
            Primitive::PolychromeSprite(sprite) => self
                .polychrome_sprites
                .push(PolychromeSprite { order, ..sprite }),
            Primitive::Surface(mut surface) => {
                surface.order = order;
                self.surfaces.push(surface);
            }
            Primitive::NativeView(native_view) => self.native_views.push(PaintNativeView {
                order,
                ..native_view
            }),
            Primitive::Group(group) => self.groups.push(PaintGroup { order, ..group }),
        }
    }

    pub fn replay(&mut self, range: Range<usize>, prev_scene: &Scene) {
        self.replay_tracking_drift(range, prev_scene, &mut Vec::new());
    }

    pub(crate) fn replay_tracking_drift(
        &mut self,
        range: Range<usize>,
        prev_scene: &Scene,
        drift: &mut Vec<(usize, isize)>,
    ) {
        crate::fast::layers::paint::replay_layers(self, range.clone(), prev_scene);
        let start = range.start;
        let end = range.end;
        let landing_start = self.paint_operations.len() as isize;
        let mut last_drift = 0;
        let mut note_landing = |scene: &Scene, pending: usize, index: usize| {
            let expected = landing_start + (index - start) as isize;
            let landed = (scene.paint_operations.len() + pending) as isize - expected;
            if landed != last_drift {
                drift.push((index, landed));
                last_drift = landed;
            }
        };
        let mut quads = crate::fast::scene::QuadRun::default();
        let operations = &prev_scene.paint_operations[range];
        let mut next = 0;
        while let Some(operation) = operations.get(next) {
            let index = start + next;
            note_landing(self, quads.len(), index);
            next += 1;
            let plain = self.fast_top_level();
            if let PaintOperation::StartLayer(_) = operation
                && plain
                && prev_scene.animations.is_empty()
            {
                quads.flush(self);
                if let Some(len) =
                    crate::fast::scene::replay_flat_layer(self, &operations[next - 1..])
                {
                    next += len - 1;
                    continue;
                }
            }
            if plain && let PaintOperation::Primitive(Primitive::Quad(quad)) = operation {
                if quads.is_empty()
                    && !matches!(operations.get(next),
                    Some(PaintOperation::Primitive(Primitive::Quad(other))) if other.bounds == quad.bounds)
                {
                    let bounds = quad.bounds.intersect(&quad.content_mask.bounds);
                    if !bounds.is_empty() {
                        let order = crate::fast::beyond_window::bands::order(
                            self,
                            bounds,
                            self.paint_operations.len(),
                        );
                        self.fast_push_quad(*quad, order);
                    }
                } else {
                    quads.push(self, *quad);
                }
                continue;
            }
            quads.flush(self);
            match operation {
                PaintOperation::Primitive(Primitive::Group(_)) => {}
                PaintOperation::StartGroup(style) => self.push_styled_group(*style),
                PaintOperation::EndGroup => self.pop_group(),
                PaintOperation::Primitive(primitive) => {
                    // Animation ids index the scene they were inserted into.
                    if let Primitive::MonochromeSprite(sprite) = primitive
                        && let Some(animation) = prev_scene.animation_for(sprite.animation)
                    {
                        self.insert_animated_sprite_unaffected(*sprite, animation);
                    } else {
                        self.try_insert_primitive(primitive.clone());
                    }
                }
                PaintOperation::StartLayer(bounds) => self.push_layer(*bounds),
                PaintOperation::EndLayer => self.pop_layer(),
                PaintOperation::FastRoundedClip(fast_clip) => {
                    crate::fast::rounded_clip::record(self, *fast_clip)
                }
                PaintOperation::LiquidGlass(region) => self.insert_liquid_glass_or(
                    *region,
                    prev_scene.fallback_at(index),
                    prev_scene.group_frost_at(index),
                ),
                PaintOperation::VisualEffect(region) => {
                    self.insert_visual_effect_or(region.clone(), prev_scene.fallback_at(index))
                }
            }
        }
        quads.flush(self);
        note_landing(self, 0, end);
    }

    pub(crate) fn into_snapshot(self) -> SceneSnapshot {
        SceneSnapshot {
            paint_operations: self.paint_operations,
            animations: self.source_animations.unwrap_or(self.animations),
            fallbacks: self.fallbacks,
            group_frosts: self.group_frosts,
        }
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn replay_snapshot_translated(
        &mut self,
        snapshot: &SceneSnapshot,
        offset: Point<ScaledPixels>,
        clip: Bounds<ScaledPixels>,
    ) {
        let transform = PaintTransform::translate(offset, clip, self.paint_transform);
        let map_snapshot_primitive = |primitive: Primitive| match primitive {
            Primitive::Path(path) => {
                let content_mask = transform.content_mask(path.paint.content_mask);
                let scale = if transform.rotates() {
                    point(1., 1.)
                } else {
                    transform.scale()
                };
                Primitive::Path(path.transformed(scale, transform.translation(), content_mask))
            }
            Primitive::NativeView(mut native_view) => {
                native_view.bounds = transform.bounds(native_view.bounds);
                native_view.content_mask = transform.content_mask(native_view.content_mask);
                native_view.hole_corner_radii = transform.corners(native_view.hole_corner_radii);
                let scales = transform.scale();
                if transform.is_uniform() {
                    native_view.scale *= scales.x;
                } else {
                    native_view.axis_scale = point(
                        native_view.axis_scale.x * scales.x,
                        native_view.axis_scale.y * scales.y,
                    );
                }
                Primitive::NativeView(native_view)
            }
            other => other,
        };
        let previous = self.set_paint_transform(Some(transform));
        let transform_fallback = |scene: &Scene, fallback: Option<Vec<Primitive>>| {
            fallback.map(|items| {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    scene.apply_paint_effects(map_snapshot_primitive(item), &mut |piece| {
                        out.push(piece)
                    });
                }
                out
            })
        };
        for (index, operation) in snapshot.paint_operations.iter().enumerate() {
            match operation {
                PaintOperation::Primitive(Primitive::Group(_)) => {}
                PaintOperation::StartGroup(style) => {
                    let mut style = *style;
                    if let Some(blur) = &mut style.blur {
                        blur.bounds = transform.bounds(blur.bounds);
                        blur.top = transform.length(blur.top);
                        blur.bottom = transform.length(blur.bottom);
                        blur.radius = transform.length(blur.radius);
                    }
                    if let Some(surface) = &mut style.surface {
                        surface.bounds = transform.bounds(surface.bounds);
                        surface.content_mask = transform
                            .content_mask(ContentMask {
                                bounds: surface.content_mask,
                            })
                            .bounds;
                        surface.corner_radius = transform.length(surface.corner_radius);
                    }
                    self.push_styled_group(style);
                }
                PaintOperation::EndGroup => self.pop_group(),
                PaintOperation::Primitive(primitive) => {
                    if let Primitive::MonochromeSprite(sprite) = primitive
                        && let Some(animation) =
                            snapshot.animations.get(sprite.animation.0 as usize)
                    {
                        self.insert_animated_sprite(*sprite, *animation);
                    } else {
                        self.insert_primitive(map_snapshot_primitive(primitive.clone()));
                    }
                }
                PaintOperation::StartLayer(bounds) => self.push_layer(*bounds),
                PaintOperation::EndLayer => self.pop_layer(),
                PaintOperation::LiquidGlass(region) => {
                    let mut region = *region;
                    region.bounds = transform.bounds(region.bounds);
                    region.content_mask = transform
                        .content_mask(ContentMask {
                            bounds: region.content_mask,
                        })
                        .bounds;
                    region.corner_radius = transform.length(region.corner_radius);
                    let fallback = transform_fallback(self, snapshot.fallback_at(index));
                    let group_frost = transform_fallback(self, snapshot.group_frost_at(index));
                    self.insert_liquid_glass_or(region, fallback, group_frost);
                }
                PaintOperation::VisualEffect(region) => {
                    let mut region = region.clone();
                    region.bounds = transform.bounds(region.bounds);
                    region.content_mask = transform
                        .content_mask(ContentMask {
                            bounds: region.content_mask,
                        })
                        .bounds;
                    region.corner_radii = transform.corners(region.corner_radii);
                    let fallback = transform_fallback(self, snapshot.fallback_at(index));
                    self.insert_visual_effect_or(region, fallback);
                }
                PaintOperation::FastRoundedClip(fast_clip) => {
                    crate::fast::rounded_clip::record(self, *fast_clip)
                }
            }
        }
        self.set_paint_transform(previous);
    }

    pub fn finish(&mut self) {
        debug_assert!(self.layer_stack.is_empty(), "unbalanced scene layers");
        debug_assert!(self.open_groups.is_empty(), "unbalanced scene groups");
        crate::fast::scene::sort_in_drawing_order(self);
        sort_small_by_order(&mut self.native_views, |native_view| native_view.order);
        self.keep_first_painted_native_views();
        sort_small_by_order(&mut self.liquid_glass_regions, |region| region.order);
        sort_small_by_order(&mut self.visual_effect_regions, |region| region.order);
        sort_small_by_order(&mut self.groups, |group| group.order);
        sort_small_by_order(&mut self.adopted_native_views, |native_view| {
            native_view.order
        });
        self.lift_paint_over_glass();
        self.order_attached_native_views();

        // Sorting moved the sprites, so animations learn where theirs ended up.
        if !self.animations.is_empty() {
            for (index, sprite) in self.monochrome_sprites.iter().enumerate() {
                if let Some(animation) = self.animations.get_mut(sprite.animation.0 as usize) {
                    animation.sprite_index = index;
                }
            }
        }
    }

    /// Drops every occurrence of a native view but the one painted first,
    /// because a platform view can only be in one place.
    ///
    /// That is the occurrence whose hitbox takes the view's mouse input. It
    /// isn't always the first in the drawing order, which depends on what each
    /// occurrence overlaps.
    pub(crate) fn keep_first_painted_native_views(&mut self) {
        let attached = self
            .attached_native_views()
            .map(|native_view| native_view.id)
            .collect::<SmallVec<[_; 8]>>();
        let is_repeated = attached
            .iter()
            .enumerate()
            .any(|(index, id)| attached[..index].contains(id));
        if !is_repeated {
            return;
        }
        let mut first_painted: Vec<(NativeViewId, HitboxId)> = Vec::new();
        for operation in &self.paint_operations {
            if let PaintOperation::Primitive(Primitive::NativeView(native_view)) = operation
                && !first_painted.iter().any(|(id, _)| *id == native_view.id)
            {
                first_painted.push((native_view.id, native_view.hitbox_id));
            }
        }
        self.native_views.retain(|native_view| {
            native_view.id == NativeViewId::LIQUID_GLASS
                || first_painted.contains(&(native_view.id, native_view.hitbox_id))
        });
        self.adopted_native_views
            .retain(|native_view| first_painted.contains(&(native_view.id, native_view.hitbox_id)));
        self.drop_unkept_group_views(&first_painted);
    }

    #[cfg_attr(
        all(
            any(target_os = "linux", target_os = "freebsd"),
            not(any(feature = "x11", feature = "wayland"))
        ),
        allow(dead_code)
    )]
    pub fn batches(&self) -> impl Iterator<Item = PrimitiveBatch> + '_ {
        self.batch_iterator()
    }

    fn batch_iterator(&self) -> BatchIterator<'_> {
        let (native_views, fast_native_indices) =
            crate::fast::rounded_clip_scene::native_batches(self);
        BatchIterator {
            shadows_start: 0,
            shadows_iter: self.shadows.iter().peekable(),
            quads_start: 0,
            quads_iter: self.quads.iter().peekable(),
            paths_start: 0,
            paths_iter: self.paths.iter().peekable(),
            underlines_start: 0,
            underlines_iter: self.underlines.iter().peekable(),
            monochrome_sprites_start: 0,
            monochrome_sprites_iter: self.monochrome_sprites.iter().peekable(),
            subpixel_sprites_start: 0,
            subpixel_sprites_iter: self.subpixel_sprites.iter().peekable(),
            polychrome_sprites_start: 0,
            polychrome_sprites_iter: self.polychrome_sprites.iter().peekable(),
            surfaces_start: 0,
            surfaces_iter: self.surfaces.iter().peekable(),
            native_views_start: 0,
            native_views_iter: native_views.iter().peekable(),
            fast_native_indices,
            groups_start: 0,
            groups_iter: None,
        }
    }
}

/// The depth step between consecutive quads in a frame with `quad_count` quads.
pub fn quad_depth_scale(quad_count: usize) -> f32 {
    let denominator = (quad_count.min((1 << 24) - 1) + 1).next_power_of_two();
    1.0 / denominator as f32
}

/// Maps a quad's index in [`Scene::quads`] to depth, with greater values closer.
pub fn quad_depth(quad_id: u32, scale: f32) -> f32 {
    ((quad_id + 1) as f32 * scale).min(1.0)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Default)]
#[cfg_attr(
    all(
        any(target_os = "linux", target_os = "freebsd"),
        not(any(feature = "x11", feature = "wayland"))
    ),
    allow(dead_code)
)]
pub(crate) enum PrimitiveKind {
    Shadow,
    #[default]
    Quad,
    Path,
    Underline,
    MonochromeSprite,
    SubpixelSprite,
    PolychromeSprite,
    Group,
    Surface,
    NativeView,
}

impl PrimitiveKind {
    /// We guarantee that overlapping primitives are drawn in paint order.
    /// But, to improve GPU draw batching, the renderer sorts primitives that
    /// share a draw order by kind, then by atlas texture, and only then in
    /// paint order. So, a primitive can only share the draw order of the
    /// topmost primitive it overlaps if that primitive's kind is at most the
    /// one returned here. Otherwise, it needs a new draw order.
    fn max_shared_kind(self) -> Self {
        match self {
            Self::MonochromeSprite => Self::Underline,
            Self::SubpixelSprite => Self::MonochromeSprite,
            Self::PolychromeSprite => Self::SubpixelSprite,
            kind => kind,
        }
    }
}

pub(crate) enum PaintOperation {
    Primitive(Primitive),
    LiquidGlass(LiquidGlassRegion),
    VisualEffect(VisualEffectRegion),
    StartLayer(Bounds<ScaledPixels>),
    EndLayer,
    StartGroup(group::GroupStyle),
    EndGroup,
    FastRoundedClip(crate::fast::rounded_clip::ClipOperation),
}

#[derive(Clone)]
#[expect(missing_docs)]
pub enum Primitive {
    Shadow(Shadow),
    Quad(Quad),
    Path(PaintedPath),
    Underline(Underline),
    MonochromeSprite(MonochromeSprite),
    SubpixelSprite(SubpixelSprite),
    PolychromeSprite(PolychromeSprite),
    Surface(PaintSurface),
    NativeView(PaintNativeView),
    Group(PaintGroup),
}

#[expect(missing_docs)]
impl Primitive {
    pub(crate) fn kind(&self) -> PrimitiveKind {
        match self {
            Primitive::Shadow(_) => PrimitiveKind::Shadow,
            Primitive::Quad(_) => PrimitiveKind::Quad,
            Primitive::Path(_) => PrimitiveKind::Path,
            Primitive::Underline(_) => PrimitiveKind::Underline,
            Primitive::MonochromeSprite(_) => PrimitiveKind::MonochromeSprite,
            Primitive::SubpixelSprite(_) => PrimitiveKind::SubpixelSprite,
            Primitive::PolychromeSprite(_) => PrimitiveKind::PolychromeSprite,
            Primitive::Surface(_) => PrimitiveKind::Surface,
            Primitive::NativeView(_) => PrimitiveKind::NativeView,
            Primitive::Group(_) => PrimitiveKind::Group,
        }
    }

    pub fn bounds(&self) -> &Bounds<ScaledPixels> {
        match self {
            Primitive::Shadow(shadow) => &shadow.bounds,
            Primitive::Quad(quad) => &quad.bounds,
            Primitive::Path(path) => &path.bounds,
            Primitive::Underline(underline) => &underline.bounds,
            Primitive::MonochromeSprite(sprite) => &sprite.bounds,
            Primitive::SubpixelSprite(sprite) => &sprite.bounds,
            Primitive::PolychromeSprite(sprite) => &sprite.bounds,
            Primitive::Surface(surface) => &surface.bounds,
            Primitive::NativeView(native_view) => &native_view.bounds,
            Primitive::Group(group) => &group.bounds,
        }
    }

    fn transformation(&self) -> TransformationMatrix {
        match self {
            Primitive::MonochromeSprite(sprite) => sprite.transformation,
            Primitive::SubpixelSprite(sprite) => sprite.transformation,
            _ => TransformationMatrix::unit(),
        }
    }

    #[inline] // fast: also read by fast::scene
    pub(crate) fn clipped_bounds(&self) -> Bounds<ScaledPixels> {
        match self {
            Primitive::Quad(q) => return q.bounds.intersect(&q.content_mask.bounds),
            Primitive::MonochromeSprite(s) if s.transformation == TransformationMatrix::unit() => {
                return s.bounds.intersect(&s.content_mask.bounds);
            }
            Primitive::SubpixelSprite(s) if s.transformation == TransformationMatrix::unit() => {
                return s.bounds.intersect(&s.content_mask.bounds);
            }
            _ => {}
        }
        self.transformation()
            .transform_bounds(*self.bounds())
            .intersect(&self.content_mask().bounds)
    }

    pub fn content_mask(&self) -> &ContentMask<ScaledPixels> {
        match self {
            Primitive::Shadow(shadow) => &shadow.content_mask,
            Primitive::Quad(quad) => &quad.content_mask,
            Primitive::Path(path) => &path.paint.content_mask,
            Primitive::Underline(underline) => &underline.content_mask,
            Primitive::MonochromeSprite(sprite) => &sprite.content_mask,
            Primitive::SubpixelSprite(sprite) => &sprite.content_mask,
            Primitive::PolychromeSprite(sprite) => &sprite.content_mask,
            Primitive::Surface(surface) => &surface.content_mask,
            Primitive::NativeView(native_view) => &native_view.content_mask,
            Primitive::Group(group) => &group.content_mask,
        }
    }
}

#[cfg_attr(
    all(
        any(target_os = "linux", target_os = "freebsd"),
        not(any(feature = "x11", feature = "wayland"))
    ),
    allow(dead_code)
)]
struct BatchIterator<'a> {
    shadows_start: usize,
    shadows_iter: Peekable<slice::Iter<'a, Shadow>>,
    quads_start: usize,
    quads_iter: Peekable<slice::Iter<'a, Quad>>,
    paths_start: usize,
    paths_iter: Peekable<slice::Iter<'a, PaintedPath>>,
    underlines_start: usize,
    underlines_iter: Peekable<slice::Iter<'a, Underline>>,
    monochrome_sprites_start: usize,
    monochrome_sprites_iter: Peekable<slice::Iter<'a, MonochromeSprite>>,
    subpixel_sprites_start: usize,
    subpixel_sprites_iter: Peekable<slice::Iter<'a, SubpixelSprite>>,
    polychrome_sprites_start: usize,
    polychrome_sprites_iter: Peekable<slice::Iter<'a, PolychromeSprite>>,
    surfaces_start: usize,
    surfaces_iter: Peekable<slice::Iter<'a, PaintSurface>>,
    native_views_start: usize,
    native_views_iter: Peekable<slice::Iter<'a, PaintNativeView>>,
    groups_start: usize,
    groups_iter: Option<Peekable<slice::Iter<'a, PaintGroup>>>,
    fast_native_indices: Option<&'a [usize]>,
}

impl<'a> BatchIterator<'a> {
    fn next_batch(&mut self) -> Option<SceneBatch> {
        let orders_and_kinds = [
            (
                self.shadows_iter.peek().map(|s| s.order),
                PrimitiveKind::Shadow,
            ),
            (self.quads_iter.peek().map(|q| q.order), PrimitiveKind::Quad),
            (
                self.paths_iter.peek().map(|path| path.order),
                PrimitiveKind::Path,
            ),
            (
                self.underlines_iter.peek().map(|u| u.order),
                PrimitiveKind::Underline,
            ),
            (
                self.monochrome_sprites_iter.peek().map(|s| s.order),
                PrimitiveKind::MonochromeSprite,
            ),
            (
                self.subpixel_sprites_iter.peek().map(|s| s.order),
                PrimitiveKind::SubpixelSprite,
            ),
            (
                self.polychrome_sprites_iter.peek().map(|s| s.order),
                PrimitiveKind::PolychromeSprite,
            ),
            (
                self.surfaces_iter.peek().map(|s| s.order),
                PrimitiveKind::Surface,
            ),
            (
                self.native_views_iter
                    .peek()
                    .map(|native_view| native_view.order),
                PrimitiveKind::NativeView,
            ),
        ];
        let mut first = None;
        let mut second = None;
        for (order, kind) in orders_and_kinds {
            let Some(order) = order else { continue };
            let key = (order, kind);
            if first.is_none_or(|min| key < min) {
                second = first;
                first = Some(key);
            } else if second.is_none_or(|min| key < min) {
                second = Some(key);
            }
        }
        let next_group = self.groups_iter.as_mut().and_then(|groups| {
            groups
                .peek()
                .map(|group| (group.order, PrimitiveKind::Group))
        });

        if let Some(group_key) = next_group
            && first.is_none_or(|first_key| group_key < first_key)
        {
            let index = self.groups_start;
            self.groups_start += 1;
            self.groups_iter.as_mut()?.next();
            return Some(SceneBatch::Group(index));
        }
        let (_, batch_kind) = first?;
        let mut max_order_and_kind = second.unwrap_or((u32::MAX, batch_kind));
        if let Some(group_key) = next_group
            && group_key < max_order_and_kind
        {
            max_order_and_kind = group_key;
        }

        let batch = match batch_kind {
            PrimitiveKind::Group => return None,
            PrimitiveKind::Shadow => {
                let shadows_start = self.shadows_start;
                let mut shadows_end = shadows_start + 1;
                self.shadows_iter.next();
                while self
                    .shadows_iter
                    .next_if(|shadow| (shadow.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    shadows_end += 1;
                }
                self.shadows_start = shadows_end;
                Some(PrimitiveBatch::Shadows(shadows_start..shadows_end))
            }
            PrimitiveKind::Quad => {
                let quads_start = self.quads_start;
                let mut quads_end = quads_start + 1;
                self.quads_iter.next();
                while self
                    .quads_iter
                    .next_if(|quad| (quad.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    quads_end += 1;
                }
                self.quads_start = quads_end;
                Some(PrimitiveBatch::Quads(quads_start..quads_end))
            }
            PrimitiveKind::Path => {
                let paths_start = self.paths_start;
                let mut paths_end = paths_start + 1;
                self.paths_iter.next();
                while self
                    .paths_iter
                    .next_if(|path| (path.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    paths_end += 1;
                }
                self.paths_start = paths_end;
                Some(PrimitiveBatch::Paths(paths_start..paths_end))
            }
            PrimitiveKind::Underline => {
                let underlines_start = self.underlines_start;
                let mut underlines_end = underlines_start + 1;
                self.underlines_iter.next();
                while self
                    .underlines_iter
                    .next_if(|underline| (underline.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    underlines_end += 1;
                }
                self.underlines_start = underlines_end;
                Some(PrimitiveBatch::Underlines(underlines_start..underlines_end))
            }
            PrimitiveKind::MonochromeSprite => {
                let texture_id = self.monochrome_sprites_iter.peek().unwrap().tile.texture_id;
                let sprites_start = self.monochrome_sprites_start;
                let mut sprites_end = sprites_start + 1;
                self.monochrome_sprites_iter.next();
                while self
                    .monochrome_sprites_iter
                    .next_if(|sprite| {
                        (sprite.order, batch_kind) < max_order_and_kind
                            && sprite.tile.texture_id == texture_id
                    })
                    .is_some()
                {
                    sprites_end += 1;
                }
                self.monochrome_sprites_start = sprites_end;
                Some(PrimitiveBatch::MonochromeSprites {
                    texture_id,
                    range: sprites_start..sprites_end,
                })
            }
            PrimitiveKind::SubpixelSprite => {
                let texture_id = self.subpixel_sprites_iter.peek().unwrap().tile.texture_id;
                let sprites_start = self.subpixel_sprites_start;
                let mut sprites_end = sprites_start + 1;
                self.subpixel_sprites_iter.next();
                while self
                    .subpixel_sprites_iter
                    .next_if(|sprite| {
                        (sprite.order, batch_kind) < max_order_and_kind
                            && sprite.tile.texture_id == texture_id
                    })
                    .is_some()
                {
                    sprites_end += 1;
                }
                self.subpixel_sprites_start = sprites_end;
                Some(PrimitiveBatch::SubpixelSprites {
                    texture_id,
                    range: sprites_start..sprites_end,
                })
            }
            PrimitiveKind::PolychromeSprite => {
                let texture_id = self.polychrome_sprites_iter.peek().unwrap().tile.texture_id;
                let sprites_start = self.polychrome_sprites_start;
                let mut sprites_end = sprites_start + 1;
                self.polychrome_sprites_iter.next();
                while self
                    .polychrome_sprites_iter
                    .next_if(|sprite| {
                        (sprite.order, batch_kind) < max_order_and_kind
                            && sprite.tile.texture_id == texture_id
                    })
                    .is_some()
                {
                    sprites_end += 1;
                }
                self.polychrome_sprites_start = sprites_end;
                Some(PrimitiveBatch::PolychromeSprites {
                    texture_id,
                    range: sprites_start..sprites_end,
                })
            }
            PrimitiveKind::Surface => {
                let surfaces_start = self.surfaces_start;
                let mut surfaces_end = surfaces_start + 1;
                self.surfaces_iter.next();
                while self
                    .surfaces_iter
                    .next_if(|surface| (surface.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    surfaces_end += 1;
                }
                self.surfaces_start = surfaces_end;
                Some(PrimitiveBatch::Surfaces(surfaces_start..surfaces_end))
            }
            PrimitiveKind::NativeView => {
                let native_views_start = self.native_views_start;
                let mut native_views_end = native_views_start + 1;
                self.native_views_iter.next();
                if let Some(indices) = self.fast_native_indices {
                    self.native_views_start = native_views_end;
                    let index = indices[native_views_start];
                    return Some(SceneBatch::Primitives(PrimitiveBatch::NativeViews(
                        index..index + 1,
                    )));
                }
                while self
                    .native_views_iter
                    .next_if(|native_view| (native_view.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    native_views_end += 1;
                }
                self.native_views_start = native_views_end;
                Some(PrimitiveBatch::NativeViews(
                    native_views_start..native_views_end,
                ))
            }
        };
        batch.map(SceneBatch::Primitives)
    }
}

impl Iterator for BatchIterator<'_> {
    type Item = PrimitiveBatch;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let SceneBatch::Primitives(batch) = self.next_batch()? {
                return Some(batch);
            }
        }
    }
}

#[derive(Debug)]
#[cfg_attr(
    all(
        any(target_os = "linux", target_os = "freebsd"),
        not(any(feature = "x11", feature = "wayland"))
    ),
    allow(dead_code)
)]
#[allow(missing_docs)]
pub enum PrimitiveBatch {
    Shadows(Range<usize>),
    Quads(Range<usize>),
    Paths(Range<usize>),
    Underlines(Range<usize>),
    MonochromeSprites {
        texture_id: AtlasTextureId,
        range: Range<usize>,
    },
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    SubpixelSprites {
        texture_id: AtlasTextureId,
        range: Range<usize>,
    },
    PolychromeSprites {
        texture_id: AtlasTextureId,
        range: Range<usize>,
    },
    Surfaces(Range<usize>),
    NativeViews(Range<usize>),
}

impl PrimitiveBatch {
    #[expect(missing_docs)]
    pub fn label(&self) -> String {
        match self {
            Self::Shadows(range) => format!("shadows ({})", range.len()),
            Self::Quads(range) => format!("quads ({})", range.len()),
            Self::Paths(range) => format!("paths ({})", range.len()),
            Self::Underlines(range) => format!("underlines ({})", range.len()),
            Self::MonochromeSprites { texture_id, range } => {
                format!(
                    "monochrome sprites ({}) on atlas {}",
                    range.len(),
                    texture_id.index
                )
            }
            Self::SubpixelSprites { texture_id, range } => {
                format!(
                    "subpixel sprites ({}) on atlas {}",
                    range.len(),
                    texture_id.index
                )
            }
            Self::PolychromeSprites { texture_id, range } => {
                format!(
                    "polychrome sprites ({}) on atlas {}",
                    range.len(),
                    texture_id.index
                )
            }
            Self::Surfaces(range) => format!("surfaces ({})", range.len()),
            Self::NativeViews(range) => format!("native views ({})", range.len()),
        }
    }
}

#[derive(Default, Debug, Copy, Clone)]
#[repr(C)]
#[expect(missing_docs)]
pub struct Quad {
    pub order: DrawOrder,
    pub border_style: BorderStyle,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub background: Background,
    pub border_color: Hsla,
    pub corner_radii: Corners<ScaledPixels>,
    pub border_widths: Edges<ScaledPixels>,
}

impl From<Quad> for Primitive {
    fn from(quad: Quad) -> Self {
        Primitive::Quad(quad)
    }
}

#[derive(Debug, Copy, Clone)]
#[repr(C)]
#[expect(missing_docs)]
pub struct Underline {
    pub order: DrawOrder,
    pub pad: u32, // align to 8 bytes
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Hsla,
    pub thickness: ScaledPixels,
    pub wavy: PaddedBool32,
}

impl From<Underline> for Primitive {
    fn from(underline: Underline) -> Self {
        Primitive::Underline(underline)
    }
}

#[derive(Debug, Copy, Clone)]
#[repr(C)]
#[expect(missing_docs)]
pub struct Shadow {
    pub order: DrawOrder,
    pub blur_radius: ScaledPixels,
    pub bounds: Bounds<ScaledPixels>,
    pub corner_radii: Corners<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Hsla,
    pub shape_bounds: Bounds<ScaledPixels>,
    pub shape_corner_radii: Corners<ScaledPixels>,
    pub inset: PaddedBool32,
    pub knockout: u32,
}

#[allow(missing_docs)]
pub const SHADOW_KNOCKOUT_UNITS_PER_PIXEL: f32 = 64.;

impl Shadow {
    #[allow(missing_docs)]
    pub fn knockout_from_shape(offset: Point<ScaledPixels>) -> u32 {
        let pack = |value: f32| {
            let units = (value * SHADOW_KNOCKOUT_UNITS_PER_PIXEL)
                .round()
                .clamp(-32767., 32767.) as i32;
            (units + 32768) as u32
        };
        if !offset.x.0.is_finite() || !offset.y.0.is_finite() {
            return 0;
        }
        pack(offset.x.0) | (pack(offset.y.0) << 16)
    }

    #[allow(missing_docs)]
    pub fn knocked_out_box(&self) -> Option<Bounds<ScaledPixels>> {
        if self.knockout == 0 || self.inset.as_bool() {
            return None;
        }
        let unpack =
            |bits: u32| ((bits & 0xffff) as i32 - 32768) as f32 / SHADOW_KNOCKOUT_UNITS_PER_PIXEL;
        Some(Bounds {
            origin: point(
                self.shape_bounds.origin.x - ScaledPixels(unpack(self.knockout)),
                self.shape_bounds.origin.y - ScaledPixels(unpack(self.knockout >> 16)),
            ),
            size: self.shape_bounds.size,
        })
    }
}

impl From<Shadow> for Primitive {
    fn from(shadow: Shadow) -> Self {
        Primitive::Shadow(shadow)
    }
}

/// The style of a border.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[repr(C)]
pub enum BorderStyle {
    /// A solid border.
    #[default]
    Solid = 0,
    /// A dashed border.
    Dashed = 1,
    #[allow(missing_docs)]
    Continuous = 2,
}

impl BorderStyle {
    #[allow(missing_docs)]
    pub const CONTINUOUS_EXTENT: f32 = if cfg!(target_vendor = "apple") {
        1.528
    } else {
        1.
    };
    #[allow(missing_docs)]
    pub const CONTINUOUS_EXPONENT: f32 = if cfg!(target_vendor = "apple") {
        3.25
    } else {
        2.
    };
}

/// A data type representing a 2 dimensional transformation that can be applied to an element.
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct TransformationMatrix {
    /// 2x2 matrix containing rotation and scale,
    /// stored row-major
    pub rotation_scale: [[f32; 2]; 2],
    /// translation vector
    pub translation: [f32; 2],
}

impl Eq for TransformationMatrix {}

impl TransformationMatrix {
    /// The unit matrix, has no effect.
    pub fn unit() -> Self {
        Self {
            rotation_scale: [[1.0, 0.0], [0.0, 1.0]],
            translation: [0.0, 0.0],
        }
    }

    /// Move the origin by a given point
    pub fn translate(self, point: Point<ScaledPixels>) -> Self {
        self.compose(Self {
            rotation_scale: [[1.0, 0.0], [0.0, 1.0]],
            translation: [point.x.0, point.y.0],
        })
    }

    /// Clockwise rotation in radians around the origin
    pub fn rotate(self, angle: Radians) -> Self {
        self.compose(Self {
            rotation_scale: [
                [angle.0.cos(), -angle.0.sin()],
                [angle.0.sin(), angle.0.cos()],
            ],
            translation: [0.0, 0.0],
        })
    }

    /// Scale around the origin
    pub fn scale(self, size: Size<f32>) -> Self {
        self.compose(Self {
            rotation_scale: [[size.width, 0.0], [0.0, size.height]],
            translation: [0.0, 0.0],
        })
    }

    /// Perform matrix multiplication with another transformation
    /// to produce a new transformation that is the result of
    /// applying both transformations: first, `other`, then `self`.
    #[inline]
    pub fn compose(self, other: TransformationMatrix) -> TransformationMatrix {
        if other == Self::unit() {
            return self;
        }
        // Perform matrix multiplication
        TransformationMatrix {
            rotation_scale: [
                [
                    self.rotation_scale[0][0] * other.rotation_scale[0][0]
                        + self.rotation_scale[0][1] * other.rotation_scale[1][0],
                    self.rotation_scale[0][0] * other.rotation_scale[0][1]
                        + self.rotation_scale[0][1] * other.rotation_scale[1][1],
                ],
                [
                    self.rotation_scale[1][0] * other.rotation_scale[0][0]
                        + self.rotation_scale[1][1] * other.rotation_scale[1][0],
                    self.rotation_scale[1][0] * other.rotation_scale[0][1]
                        + self.rotation_scale[1][1] * other.rotation_scale[1][1],
                ],
            ],
            translation: [
                self.translation[0]
                    + self.rotation_scale[0][0] * other.translation[0]
                    + self.rotation_scale[0][1] * other.translation[1],
                self.translation[1]
                    + self.rotation_scale[1][0] * other.translation[0]
                    + self.rotation_scale[1][1] * other.translation[1],
            ],
        }
    }

    /// The smallest bounds that contain `bounds` once it is transformed.
    pub(crate) fn transform_bounds(&self, bounds: Bounds<ScaledPixels>) -> Bounds<ScaledPixels> {
        if *self == Self::unit() {
            return bounds;
        }
        let [[xx, xy], [yx, yy]] = self.rotation_scale;
        let [translate_x, translate_y] = self.translation;
        let corners = [
            bounds.origin,
            bounds.top_right(),
            bounds.bottom_left(),
            bounds.bottom_right(),
        ]
        .map(|corner| {
            Point::new(
                ScaledPixels(xx * corner.x.0 + xy * corner.y.0 + translate_x),
                ScaledPixels(yx * corner.x.0 + yy * corner.y.0 + translate_y),
            )
        });
        let [first, rest @ ..] = corners;
        let top_left = rest.iter().fold(first, |min, corner| min.min(corner));
        let bottom_right = rest.iter().fold(first, |max, corner| max.max(corner));
        Bounds::from_corners(top_left, bottom_right)
    }

    /// Apply transformation to a point, mainly useful for debugging
    pub fn apply(&self, point: Point<Pixels>) -> Point<Pixels> {
        let input = [point.x.0, point.y.0];
        let mut output = self.translation;
        for (i, output_cell) in output.iter_mut().enumerate() {
            for (k, input_cell) in input.iter().enumerate() {
                *output_cell += self.rotation_scale[i][k] * *input_cell;
            }
        }
        Point::new(output[0].into(), output[1].into())
    }
}

impl Default for TransformationMatrix {
    fn default() -> Self {
        Self::unit()
    }
}

#[derive(Copy, Clone, Debug)]
#[repr(C)]
#[expect(missing_docs)]
pub struct MonochromeSprite {
    pub order: DrawOrder,
    pub animation: SpriteAnimationId,
    pub tile: AtlasTile,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Hsla,
    pub transformation: TransformationMatrix,
}

/// Refers to an animation of the scene a sprite is inserted into.
///
/// A single `u32` so it fits the sprite's existing padding and leaves the
/// instance layout unchanged on every backend; renderers ignore it.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct SpriteAnimationId(pub(crate) u32);

impl SpriteAnimationId {
    /// No animation.
    pub const NONE: Self = Self(u32::MAX);
}

impl Default for SpriteAnimationId {
    fn default() -> Self {
        Self::NONE
    }
}

/// A [`TimedTransformation`] the window applies to a sprite right before
/// every present, so the scene can be presented again without being redrawn.
#[derive(Copy, Clone, Debug)]
pub(crate) struct SpriteAnimation {
    transformation: TimedTransformation,
    pub(crate) center: Point<Pixels>,
    pub(crate) scale_factor: f32,
    pub(crate) paint_matrix: Option<TransformationMatrix>,
    base_color: Hsla,
    sprite_index: usize,
}

impl SpriteAnimation {
    pub(crate) fn new(
        transformation: TimedTransformation,
        center: Point<Pixels>,
        scale_factor: f32,
    ) -> Self {
        Self {
            transformation,
            center,
            scale_factor,
            paint_matrix: None,
            base_color: Hsla::default(),
            sprite_index: usize::MAX,
        }
    }
}

impl From<MonochromeSprite> for Primitive {
    fn from(sprite: MonochromeSprite) -> Self {
        Primitive::MonochromeSprite(sprite)
    }
}

#[derive(Copy, Clone, Debug)]
#[repr(C)]
#[expect(missing_docs)]
pub struct SubpixelSprite {
    pub order: DrawOrder,
    pub pad: u32, // align to 8 bytes
    pub tile: AtlasTile,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Hsla,
    pub transformation: TransformationMatrix,
}

impl From<SubpixelSprite> for Primitive {
    fn from(sprite: SubpixelSprite) -> Self {
        Primitive::SubpixelSprite(sprite)
    }
}

#[derive(Copy, Clone, Debug)]
#[repr(C)]
#[expect(missing_docs)]
pub struct PolychromeSprite {
    pub order: DrawOrder,
    pub pad: u32,
    pub tile: AtlasTile,
    pub grayscale: PaddedBool32,
    pub opacity: f32,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub corner_radii: Corners<ScaledPixels>,
}

impl From<PolychromeSprite> for Primitive {
    fn from(sprite: PolychromeSprite) -> Self {
        Primitive::PolychromeSprite(sprite)
    }
}

#[derive(Clone, Debug)]
#[allow(missing_docs)]
pub struct PaintSurface {
    pub order: DrawOrder,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub image_buffer: objc2_core_foundation::CFRetained<objc2_core_video::CVPixelBuffer>,
}

impl From<PaintSurface> for Primitive {
    fn from(surface: PaintSurface) -> Self {
        Primitive::Surface(surface)
    }
}

/// Where a platform view shows through the scene.
#[derive(Clone, Copy, Debug)]
pub struct PaintNativeView {
    /// The view's position among the scene's other primitives.
    pub order: DrawOrder,
    /// The view these bounds belong to.
    pub id: NativeViewId,
    /// The hitbox that decides whether a mouse position reaches the view.
    pub hitbox_id: HitboxId,
    /// Where the view shows, before clipping: its frame once scaled. A view
    /// is never turned, so this is also its frame on the platform.
    pub bounds: Bounds<ScaledPixels>,
    /// The clip applied to the view.
    pub content_mask: ContentMask<ScaledPixels>,
    /// The color to show where the view has not caught up with these bounds,
    /// or a transparent color for none.
    pub background: Hsla,
    /// The size the view is laid out at, before `scale`.
    pub layout_size: Size<ScaledPixels>,
    /// How much the view is scaled about the center of `bounds`.
    pub scale: f32,
    /// How much more the view is scaled horizontally and vertically, on top
    /// of `scale`.
    pub axis_scale: Point<f32>,
    /// How opaque the view is, from 0 to 1.
    pub opacity: f32,
    #[allow(missing_docs)]
    pub scales_by_layer: bool,
    #[allow(missing_docs)]
    pub hole_corner_radii: Corners<ScaledPixels>,
    #[allow(missing_docs)]
    pub round_visible_clip: bool,
    #[allow(missing_docs)]
    pub resting_offset: Point<ScaledPixels>,
}

impl PaintNativeView {
    /// A view laid out at `bounds`, neither scaled nor faded.
    pub fn new(
        id: NativeViewId,
        hitbox_id: HitboxId,
        bounds: Bounds<ScaledPixels>,
        content_mask: ContentMask<ScaledPixels>,
        background: Hsla,
    ) -> Self {
        Self {
            order: 0,
            id,
            hitbox_id,
            bounds,
            content_mask,
            background,
            layout_size: bounds.size,
            scale: 1.,
            axis_scale: Point { x: 1., y: 1. },
            opacity: 1.,
            scales_by_layer: false,
            hole_corner_radii: Corners::default(),
            round_visible_clip: false,
            resting_offset: Point::default(),
        }
    }

    /// A region erased for a platform layer that is not an attached view,
    /// as opaque as that layer.
    pub(crate) fn cutout(
        order: DrawOrder,
        bounds: Bounds<ScaledPixels>,
        content_mask: ContentMask<ScaledPixels>,
        opacity: f32,
    ) -> Self {
        Self {
            order,
            opacity,
            ..Self::new(
                NativeViewId::LIQUID_GLASS,
                HitboxId::NONE,
                bounds,
                content_mask,
                Hsla::transparent_black(),
            )
        }
    }

    /// How much the view is scaled horizontally and vertically, in all.
    pub fn scales(&self) -> Point<f32> {
        Point {
            x: self.scale * self.axis_scale.x,
            y: self.scale * self.axis_scale.y,
        }
    }

    /// Whether the view is shown scaled.
    pub fn is_transformed(&self) -> bool {
        self.scale != 1. || self.axis_scale != (Point { x: 1., y: 1. })
    }

    #[allow(missing_docs)]
    pub fn logical_rect(bounds: Bounds<ScaledPixels>, scale: f32) -> Option<Bounds<i32>> {
        let sc = valid_scale(scale);
        let edge = |v: f32| {
            let l = (v / sc).round();
            l.is_finite()
                .then(|| l.clamp(i32::MIN as f32, i32::MAX as f32) as i32)
        };
        let (l, t) = (edge(bounds.origin.x.0)?, edge(bounds.origin.y.0)?);
        let r = edge((bounds.origin.x + bounds.size.width).0)?;
        let b = edge((bounds.origin.y + bounds.size.height).0)?;
        let (w, h) = (r.saturating_sub(l), b.saturating_sub(t));
        Some(Bounds::new(point(l, t), size(w, h)))
    }

    #[allow(missing_docs)]
    pub fn logical_placement(&self, scale: f32) -> Option<(Bounds<i32>, Bounds<i32>)> {
        let vd = self.bounds.intersect(&self.content_mask.bounds);
        let lr = Self::logical_rect;
        let (mut f, mut v) = (lr(self.bounds, scale)?, lr(vd, scale)?);
        let s = self.resting_offset;
        if s.x.0.is_finite() && s.y.0.is_finite() && (s.x.0 != 0.0 || s.y.0 != 0.0) {
            let ox = ScaledPixels(self.bounds.origin.x.0 + s.x.0);
            let oy = ScaledPixels(self.bounds.origin.y.0 + s.y.0);
            let t = lr(Bounds::new(point(ox, oy), self.bounds.size), scale)?;
            if t.size.width <= 0 || t.size.height <= 0 {
                return None;
            }
            let sc = valid_scale(scale);
            let axis = |fo: i32, (mut vo, mut vs): (i32, i32), (d0, d1): (f32, f32), tw: i32| {
                if vs > tw {
                    if d0 / sc - vo as f32 > (vo as f32 + vs as f32) - (d0 + d1) / sc {
                        vo = vo.saturating_add(vs - tw);
                    }
                    vs = tw;
                }
                let lo = vo.saturating_add(vs).saturating_sub(tw);
                ((fo.clamp(lo, vo.max(lo)), tw), (vo, vs))
            };
            let (fo, vo, vs, ts) = (f.origin, v.origin, v.size, t.size);
            let (do_, ds) = (vd.origin, vd.size);
            let (fx, vx) = axis(fo.x, (vo.x, vs.width), (do_.x.0, ds.width.0), ts.width);
            let (fy, vy) = axis(fo.y, (vo.y, vs.height), (do_.y.0, ds.height.0), ts.height);
            f = Bounds::new(point(fx.0, fy.0), size(fx.1, fy.1));
            v = Bounds::new(point(vx.0, vy.0), size(vx.1, vy.1));
        }
        (f.size.width > 0 && f.size.height > 0 && v.size.width > 0 && v.size.height > 0)
            .then_some((f, v))
    }
}

fn valid_scale(scale: f32) -> f32 {
    (scale.is_finite() && scale > 0.0)
        .then_some(scale)
        .unwrap_or(1.0)
}

impl From<PaintNativeView> for Primitive {
    fn from(native_view: PaintNativeView) -> Self {
        Primitive::NativeView(native_view)
    }
}

#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum LiquidGlassStyle {
    #[default]
    Regular,
    Clear,
    InteractiveRegular,
    InteractiveClear,
}

#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LiquidGlassRegion {
    pub id: u64,
    pub order: DrawOrder,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: Bounds<ScaledPixels>,
    pub corner_radius: ScaledPixels,
    pub tint: Option<Rgba>,
    pub style: LiquidGlassStyle,
    pub group_id: Option<u64>,
    /// The native glass view's alpha, from 0 to 1. Regions with different alphas never merge.
    pub alpha: f32,
    /// The corners of a triangle, in the unit space of the bounds, outside
    /// which the glass is hidden. The corner radius is ignored when it is set.
    pub triangle: Option<[[f32; 2]; 3]>,
}

#[allow(missing_docs)]
impl LiquidGlassRegion {
    pub fn visible_bounds(&self) -> Bounds<ScaledPixels> {
        self.bounds.intersect(&self.content_mask)
    }

    pub fn is_clipped(&self) -> bool {
        self.visible_bounds() != self.bounds
    }
}

fn liquid_glass_cutouts(
    bounds: Bounds<ScaledPixels>,
    corner_radius: ScaledPixels,
) -> SmallVec<[Bounds<ScaledPixels>; 32]> {
    let mut cutouts = SmallVec::new();
    let (left, top) = (bounds.left().0, bounds.top().0);
    let (right, bottom) = (bounds.right().0, bounds.bottom().0);
    let radius = corner_radius
        .0
        .min((right - left) / 2.)
        .min((bottom - top) / 2.);
    if radius.is_nan() || radius < 1. {
        if !bounds.is_empty() {
            cutouts.push(bounds);
        }
        return cutouts;
    }
    let mut push = |top: f32, bottom: f32, inset: f32| {
        if bottom > top && right - inset > left + inset {
            cutouts.push(Bounds::from_corners(
                point(ScaledPixels(left + inset), ScaledPixels(top)),
                point(ScaledPixels(right - inset), ScaledPixels(bottom)),
            ));
        }
    };
    let rows = (0..radius.ceil() as u32).map(|row| {
        let distance = radius - row as f32;
        let inset = (radius - (radius * radius - distance * distance).max(0.).sqrt()).ceil();
        (row as f32, (row as f32 + 1.).min(radius), inset)
    });
    let mut bands: SmallVec<[(f32, f32, f32); 16]> = SmallVec::new();
    for (start, end, inset) in rows {
        match bands.last_mut() {
            Some(band) if band.2 == inset => band.1 = end,
            _ => bands.push((start, end, inset)),
        }
    }
    for &(start, end, inset) in &bands {
        push(top + start, top + end, inset);
        push(bottom - end, bottom - start, inset);
    }
    push(top + radius, bottom - radius, 0.);
    cutouts
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
#[expect(missing_docs)]
pub struct PathCurve {
    pub p0: Point<f32>,
    pub p1: Point<f32>,
    pub a: Point<f32>,
    pub b: Point<f32>,
    pub sign: f32,
    pub pad: u32, // align to 8 bytes
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
#[expect(missing_docs)]
pub struct PathPaint {
    /// The path's bounds, in device pixels.
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Background,
    pub even_odd: PaddedBool32,
    pub pad: u32, // align to 8 bytes
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
#[expect(missing_docs)]
pub struct PathTile {
    pub paint: u32,
    pub curve_start: u32,
    pub curve_count: u32,
    pub backdrop: i32,
    pub top_left: Point<f32>,
    pub bottom_right: Point<f32>,
    pub reference: Point<f32>,
    pub curves_top_left: Point<f32>,
    pub curves_bottom_right: Point<f32>,
}

#[derive(Clone, Debug)]
#[expect(missing_docs)]
pub struct PaintedPath {
    pub(crate) order: DrawOrder,
    pub(crate) bounds: Bounds<ScaledPixels>,
    pub(crate) tiles: Rc<PathTiles>,
    pub(crate) outline: Option<std::sync::Arc<[PathCurve]>>,
    pub(crate) paint: PathPaint,
}

#[expect(missing_docs)]
impl PaintedPath {
    /// Bins `path` into tiles, to be filled with `color` within `content_mask`.
    pub fn new(
        path: Path,
        scale_factor: f32,
        content_mask: ContentMask<Pixels>,
        color: Background,
    ) -> Self {
        Self::binned(path, scale_factor, content_mask.scale(scale_factor), color)
    }

    /// Bins `path`, given in device pixels, into tiles, to be filled with
    /// `color` within `content_mask`.
    pub(crate) fn in_device_pixels(
        path: Path,
        content_mask: ContentMask<ScaledPixels>,
        color: Background,
    ) -> Self {
        Self::binned(path, 1., content_mask, color)
    }

    fn binned(
        path: Path,
        scale_factor: f32,
        content_mask: ContentMask<ScaledPixels>,
        color: Background,
    ) -> Self {
        let content_mask = crate::fast::layers::paint::snap_mask(content_mask);
        let tiles = crate::fast::path_cache::bin(&path, scale_factor);
        let tiles = crate::fast::path_cache::visible(tiles, content_mask.bounds);
        let paint = PathPaint {
            bounds: tiles.bounds(),
            content_mask,
            color,
            even_odd: path.even_odd().into(),
            pad: 0,
        };
        Self {
            order: 0,
            bounds: tiles.painted_bounds(),
            tiles,
            outline: Some(crate::device_outline(path.curves(), scale_factor)),
            paint,
        }
    }

    pub(crate) fn order(&self) -> DrawOrder {
        self.order
    }

    /// The bounds of the pixels the path paints, in device pixels
    /// (gpui-fast composition occluders).
    pub fn painted_bounds(&self) -> Bounds<ScaledPixels> {
        self.bounds
    }

    /// The mask the path is drawn within (gpui-fast composition occluders).
    pub fn content_mask(&self) -> &ContentMask<ScaledPixels> {
        &self.paint.content_mask
    }

    /// Narrows the mask the path is drawn within (gpui-fast layers).
    pub(crate) fn clip_content_mask(&mut self, mask: &Bounds<ScaledPixels>) {
        self.paint.content_mask.bounds = self.paint.content_mask.bounds.intersect(mask);
    }

    /// Moves the path by `delta` device pixels (gpui-fast layers).
    pub(crate) fn translate(&mut self, delta: Point<ScaledPixels>) {
        let move_bounds = |bounds: Bounds<ScaledPixels>| Bounds {
            origin: bounds.origin + delta,
            size: bounds.size,
        };
        self.bounds = move_bounds(self.bounds);
        self.paint.bounds = move_bounds(self.paint.bounds);
        self.paint.content_mask.bounds = move_bounds(self.paint.content_mask.bounds);
        self.tiles = Rc::new(self.tiles.translated(point(delta.x.0, delta.y.0)));
        self.outline = self
            .outline
            .as_deref()
            .and_then(|curves| crate::moved_outline(curves, point(1., 1.), delta));
    }

    pub fn tile_count(&self) -> usize {
        self.tiles.tiles().len()
    }

    pub(crate) fn transformed(
        mut self,
        scale: Point<f32>,
        translation: Point<ScaledPixels>,
        content_mask: ContentMask<ScaledPixels>,
    ) -> Self {
        let tiles = self
            .tiles
            .transformed(scale, translation, content_mask.bounds);
        self.bounds = tiles.painted_bounds();
        self.paint.bounds = tiles.bounds();
        self.paint.content_mask = content_mask;
        self.tiles = Rc::new(tiles);
        self.outline = self
            .outline
            .as_deref()
            .and_then(|curves| crate::moved_outline(curves, scale, translation));
        self
    }

    pub fn append_to(
        &self,
        paints: &mut Vec<PathPaint>,
        curves: &mut Vec<PathCurve>,
        tiles: &mut Vec<PathTile>,
    ) {
        let paint_index = paints.len() as u32;
        let curve_start = curves.len() as u32;
        paints.push(self.paint);
        curves.extend_from_slice(self.tiles.curves());
        tiles.extend(self.tiles.tiles().iter().map(|tile| PathTile {
            paint: paint_index,
            curve_start: curve_start + tile.curve_start,
            ..*tile
        }));
    }
}

impl From<PaintedPath> for Primitive {
    fn from(path: PaintedPath) -> Self {
        Primitive::Path(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{point, size};

    fn square(x: f32) -> Bounds<ScaledPixels> {
        Bounds {
            origin: point(ScaledPixels(x), ScaledPixels(0.)),
            size: size(ScaledPixels(10.), ScaledPixels(10.)),
        }
    }

    fn quad(x: f32) -> Quad {
        Quad {
            bounds: square(x),
            content_mask: ContentMask { bounds: square(x) },
            ..Default::default()
        }
    }

    fn underline(x: f32) -> Underline {
        Underline {
            order: 0,
            pad: 0,
            bounds: square(x),
            content_mask: ContentMask { bounds: square(x) },
            color: Hsla::default(),
            thickness: ScaledPixels(1.),
            wavy: false.into(),
        }
    }

    fn batch_labels(scene: &mut Scene) -> Vec<String> {
        scene.finish();
        scene.batches().map(|batch| batch.label()).collect()
    }

    #[test]
    fn a_native_view_in_a_layer_is_covered_by_what_the_layer_paints_after_it() {
        let mut scene = Scene::default();
        scene.push_layer(Bounds::default());
        scene.insert_primitive(quad(0.));
        scene.insert_primitive(PaintNativeView::new(
            NativeViewId::for_test(1),
            HitboxId::placeholder(),
            square(0.),
            ContentMask { bounds: square(0.) },
            Hsla::default(),
        ));
        scene.insert_primitive(quad(0.));
        // A quad beside the view shares nothing with it, so it isn't held back.
        scene.insert_primitive(quad(20.));
        scene.pop_layer();
        assert_eq!(
            batch_labels(&mut scene),
            ["quads (1)", "native views (1)", "quads (2)"]
        );
    }

    #[test]
    fn a_native_view_painted_twice_is_kept_where_it_was_painted_first() {
        let native_view = |hitbox_id: HitboxId, x: f32| {
            PaintNativeView::new(
                NativeViewId::for_test(1),
                hitbox_id,
                square(x),
                ContentMask { bounds: square(x) },
                Hsla::default(),
            )
        };
        let first_hitbox = HitboxId::placeholder();
        let second_hitbox = first_hitbox.next();
        let mut scene = Scene::default();
        // The quad can't be drawn with the underline it covers, so the first
        // occurrence, painted over both, is drawn after the second, which
        // overlaps nothing.
        scene.insert_primitive(underline(0.));
        scene.insert_primitive(quad(0.));
        scene.insert_primitive(native_view(first_hitbox, 0.));
        scene.insert_primitive(native_view(second_hitbox, 20.));
        scene.finish();

        let shown = scene
            .native_views
            .iter()
            .map(|native_view| native_view.bounds)
            .collect::<Vec<_>>();
        assert_eq!(shown, [square(0.)]);
    }

    #[test]
    fn layers_are_drawn_in_paint_order() {
        // A quad painted after a layer goes above it.
        let mut scene = Scene::default();
        scene.insert_primitive(quad(0.));
        scene.push_layer(Bounds::default());
        scene.insert_primitive(underline(0.));
        scene.insert_primitive(underline(5.));
        scene.pop_layer();
        scene.insert_primitive(quad(5.));
        assert_eq!(
            batch_labels(&mut scene),
            ["quads (1)", "underlines (2)", "quads (1)"]
        );

        // A layer goes above the layer painted before it.
        let mut scene = Scene::default();
        scene.push_layer(Bounds::default());
        scene.insert_primitive(underline(0.));
        scene.pop_layer();
        scene.push_layer(Bounds::default());
        scene.insert_primitive(quad(5.));
        scene.pop_layer();
        assert_eq!(batch_labels(&mut scene), ["underlines (1)", "quads (1)"]);
    }

    fn glass(id: u64, x: f32) -> LiquidGlassRegion {
        LiquidGlassRegion {
            id,
            order: 0,
            bounds: Bounds {
                origin: point(ScaledPixels(x), ScaledPixels(0.)),
                size: size(ScaledPixels(10.), ScaledPixels(10.)),
            },
            content_mask: Bounds {
                origin: point(ScaledPixels(-100.), ScaledPixels(-100.)),
                size: size(ScaledPixels(400.), ScaledPixels(400.)),
            },
            corner_radius: ScaledPixels(0.),
            tint: None,
            style: LiquidGlassStyle::Regular,
            group_id: None,
            alpha: 1.,
            triangle: None,
        }
    }

    fn native_view(id: u64, x: f32) -> PaintNativeView {
        PaintNativeView::new(
            NativeViewId::for_test(id),
            HitboxId::placeholder(),
            square(x),
            ContentMask { bounds: square(x) },
            Hsla::default(),
        )
    }

    #[test]
    fn liquid_glass_is_clipped_to_its_content_mask_and_dropped_when_unseen() {
        let mut scene = Scene::default();
        let mut hidden = glass(1, 0.);
        hidden.content_mask = square(50.);
        scene.insert_liquid_glass(hidden);
        let mut clipped = glass(3, 0.);
        clipped.content_mask = Bounds {
            origin: point(ScaledPixels(4.), ScaledPixels(0.)),
            size: size(ScaledPixels(100.), ScaledPixels(100.)),
        };
        scene.insert_liquid_glass(clipped);
        scene.finish();

        assert_eq!(
            scene
                .liquid_glass_regions
                .iter()
                .map(|region| region.id)
                .collect::<Vec<_>>(),
            [3]
        );
        let region = scene.liquid_glass_regions[0];
        assert!(region.is_clipped());
        assert_eq!(
            region.visible_bounds(),
            Bounds {
                origin: point(ScaledPixels(4.), ScaledPixels(0.)),
                size: size(ScaledPixels(6.), ScaledPixels(10.)),
            }
        );
        assert!(
            scene
                .native_views
                .iter()
                .all(|cutout| cutout.content_mask.bounds == clipped.content_mask)
        );
    }

    #[test]
    fn liquid_glass_erases_what_is_beneath_it_and_is_covered_by_what_follows() {
        let mut scene = Scene::default();
        scene.insert_primitive(quad(0.));
        scene.insert_liquid_glass(glass(1, 0.));
        scene.insert_primitive(quad(0.));
        scene.insert_primitive(quad(40.));
        assert_eq!(
            batch_labels(&mut scene),
            ["quads (2)", "native views (1)", "quads (1)"]
        );
        assert_eq!(scene.attached_native_views().count(), 0);
        assert!(
            scene
                .native_views
                .iter()
                .all(|cutout| cutout.order == scene.liquid_glass_regions[0].order)
        );
    }

    #[test]
    fn liquid_glass_stacks_with_native_views_in_paint_order() {
        let mut scene = Scene::default();
        scene.insert_liquid_glass(glass(1, 0.));
        scene.insert_primitive(native_view(7, 0.));
        scene.insert_liquid_glass(glass(2, 0.));
        scene.insert_liquid_glass(glass(3, 100.));
        scene.finish();

        let orders = scene
            .liquid_glass_regions
            .iter()
            .map(|region| (region.id, region.order))
            .collect::<Vec<_>>();
        let page = scene
            .attached_native_views()
            .map(|native_view| native_view.order)
            .collect::<Vec<_>>();
        assert_eq!(page.len(), 1);
        assert!(orders[0].1 <= page[0]);
        let over_page = orders
            .iter()
            .find(|(id, _)| *id == 2)
            .map(|(_, order)| *order);
        assert!(over_page > Some(page[0]));
        assert_eq!(
            orders
                .iter()
                .find(|(id, _)| *id == 3)
                .map(|(_, order)| *order),
            Some(1)
        );
    }

    #[test]
    fn liquid_glass_in_a_layer_keeps_its_place_in_paint_order() {
        let mut scene = Scene::default();
        scene.push_layer(Bounds::default());
        scene.insert_primitive(quad(0.));
        scene.insert_liquid_glass(glass(1, 0.));
        scene.insert_primitive(quad(0.));
        scene.pop_layer();
        assert_eq!(
            batch_labels(&mut scene),
            ["quads (1)", "native views (1)", "quads (1)"]
        );
        assert_eq!(scene.liquid_glass_regions.len(), 1);
    }

    #[test]
    fn replaying_a_scene_places_its_liquid_glass_again() {
        let mut previous = Scene::default();
        previous.insert_primitive(quad(0.));
        previous.insert_liquid_glass(glass(5, 0.));
        previous.finish();

        let mut scene = Scene::default();
        scene.replay(0..previous.len(), &previous);
        scene.finish();
        assert_eq!(scene.liquid_glass_regions, previous.liquid_glass_regions);
        assert_eq!(scene.native_views.len(), previous.native_views.len());
    }

    #[test]
    fn liquid_glass_cutouts_cover_the_rounded_shape_from_inside() {
        let bounds = Bounds {
            origin: point(ScaledPixels(10.), ScaledPixels(20.)),
            size: size(ScaledPixels(120.), ScaledPixels(80.)),
        };
        let radius = 24.;
        let cutouts = liquid_glass_cutouts(bounds, ScaledPixels(radius));
        let inside = |x: f32, y: f32| {
            let (left, top) = (bounds.left().0, bounds.top().0);
            let (right, bottom) = (bounds.right().0, bounds.bottom().0);
            let cx = x.clamp(left + radius, right - radius);
            let cy = y.clamp(top + radius, bottom - radius);
            (x - cx).powi(2) + (y - cy).powi(2) <= radius * radius + 1e-3
        };
        let mut area = 0.;
        for cutout in &cutouts {
            for (x, y) in [
                (cutout.left().0, cutout.top().0),
                (cutout.right().0, cutout.top().0),
                (cutout.left().0, cutout.bottom().0),
                (cutout.right().0, cutout.bottom().0),
            ] {
                assert!(inside(x, y), "{cutout:?} leaves the rounded shape");
            }
            area += cutout.size.width.0 * cutout.size.height.0;
        }
        for (index, cutout) in cutouts.iter().enumerate() {
            for other in &cutouts[index + 1..] {
                assert!(cutout.intersect(other).is_empty());
            }
        }
        let shape = 120. * 80. - (4. - std::f32::consts::PI) * radius * radius;
        assert!(area > shape * 0.97, "{area} of {shape}");
        assert!(cutouts.len() < 40);

        let square = liquid_glass_cutouts(bounds, ScaledPixels(0.));
        assert_eq!(square.as_slice(), [bounds]);
    }

    #[test]
    fn nested_layers_are_drawn_above_their_parents() {
        // A layer has one draw order, so what it paints after a nested layer
        // still goes below that layer.
        let mut scene = Scene::default();
        scene.push_layer(Bounds::default());
        scene.insert_primitive(underline(0.));
        scene.push_layer(Bounds::default());
        scene.insert_primitive(quad(5.));
        scene.pop_layer();
        scene.insert_primitive(underline(5.));
        scene.pop_layer();
        assert_eq!(batch_labels(&mut scene), ["underlines (2)", "quads (1)"]);

        // The same holds when the nested layer shares its parent's order.
        let mut scene = Scene::default();
        scene.push_layer(Bounds::default());
        scene.insert_primitive(quad(0.));
        scene.push_layer(Bounds::default());
        scene.insert_primitive(quad(5.));
        scene.pop_layer();
        scene.insert_primitive(quad(8.));
        scene.pop_layer();
        assert_eq!(batch_labels(&mut scene), ["quads (3)"]);
        assert_eq!(
            scene
                .quads
                .iter()
                .map(|quad| quad.bounds)
                .collect::<Vec<_>>(),
            [square(0.), square(8.), square(5.)]
        );

        // A layer goes above the layers nested in the layer before it.
        let mut scene = Scene::default();
        scene.push_layer(Bounds::default());
        scene.push_layer(Bounds::default());
        scene.insert_primitive(underline(0.));
        scene.pop_layer();
        scene.pop_layer();
        scene.push_layer(Bounds::default());
        scene.insert_primitive(quad(5.));
        scene.pop_layer();
        assert_eq!(batch_labels(&mut scene), ["underlines (1)", "quads (1)"]);
    }

    #[test]
    fn direct_path_under_axis_aligned_transform_is_not_double_transformed() {
        use crate::px;
        let mut scene = Scene::default();
        let clip = Bounds {
            origin: point(ScaledPixels(0.), ScaledPixels(0.)),
            size: size(ScaledPixels(400.), ScaledPixels(400.)),
        };
        let transform = PaintTransform::about(
            point(ScaledPixels(0.), ScaledPixels(0.)),
            point(2., 2.),
            crate::Radians(0.),
            clip,
            None,
        );
        scene.set_paint_transform(Some(transform));
        let mut builder = crate::PathBuilder::fill();
        builder.move_to(point(px(10.), px(10.)));
        builder.line_to(point(px(30.), px(10.)));
        builder.line_to(point(px(30.), px(20.)));
        builder.line_to(point(px(10.), px(20.)));
        builder.close();
        let path = builder.build().expect("rect path");
        let scaled = path.scaled(transform.scale().x, transform.logical_translation(1.));
        let mask = transform.logical_content_mask(
            ContentMask {
                bounds: Bounds {
                    origin: point(px(0.), px(0.)),
                    size: size(px(200.), px(200.)),
                },
            },
            1.,
        );
        scene.insert_primitive(PaintedPath::new(
            scaled,
            1.,
            mask,
            crate::Background::from(crate::rgb(0xff0000)),
        ));
        scene.finish();
        assert_eq!(scene.paths.len(), 1);
        let painted = &scene.paths[0];
        assert!((painted.paint.bounds.origin.x.0 - 20.).abs() < 1e-2);
        assert!((painted.paint.bounds.size.width.0 - 40.).abs() < 1e-2);
    }

    #[test]
    fn replay_snapshot_translated_maps_paths_and_materials_consistently() {
        use crate::px;
        let mut scratch = Scene::default();
        let mut builder = crate::PathBuilder::fill();
        builder.move_to(point(px(10.), px(10.)));
        builder.line_to(point(px(30.), px(10.)));
        builder.line_to(point(px(30.), px(20.)));
        builder.line_to(point(px(10.), px(20.)));
        builder.close();
        let path = builder.build().expect("rect path");
        let local_mask = ContentMask {
            bounds: Bounds {
                origin: point(px(0.), px(0.)),
                size: size(px(200.), px(200.)),
            },
        };
        scratch.insert_primitive(PaintedPath::new(
            path,
            1.,
            local_mask,
            crate::Background::from(crate::rgb(0x00ff00)),
        ));
        let mut glass_region = glass(7, 10.);
        glass_region.corner_radius = ScaledPixels(8.);
        scratch.insert_liquid_glass(glass_region);
        let snapshot = scratch.into_snapshot();

        let mut scene = Scene::default();
        let parent_clip = Bounds {
            origin: point(ScaledPixels(0.), ScaledPixels(0.)),
            size: size(ScaledPixels(300.), ScaledPixels(300.)),
        };
        let parent = PaintTransform::about(
            point(ScaledPixels(0.), ScaledPixels(0.)),
            point(2., 2.),
            crate::Radians(0.),
            parent_clip,
            None,
        );
        scene.set_paint_transform(Some(parent));
        scene.replay_snapshot_translated(
            &snapshot,
            point(ScaledPixels(5.), ScaledPixels(0.)),
            Bounds {
                origin: point(ScaledPixels(0.), ScaledPixels(0.)),
                size: size(ScaledPixels(500.), ScaledPixels(500.)),
            },
        );
        scene.finish();
        assert_eq!(scene.paths.len(), 1);
        assert!((scene.paths[0].paint.bounds.origin.x.0 - 30.).abs() < 1e-2);
        assert_eq!(scene.paths[0].paint.content_mask.bounds.origin.x.0, 10.);
        assert_eq!(scene.paths[0].paint.content_mask.bounds.size.width.0, 290.);
        assert_eq!(scene.liquid_glass_regions.len(), 1);
        assert_eq!(scene.liquid_glass_regions[0].bounds.origin.x.0, 30.);
        assert_eq!(scene.liquid_glass_regions[0].corner_radius.0, 16.);
        assert_eq!(
            scene.liquid_glass_regions[0].content_mask.size.width.0,
            300.
        );
    }

    #[test]
    fn collect_live_atlas_tiles_visits_nested_shared_groups_once() {
        let mut scene = Scene::default();
        let depth = 20;
        for _ in 0..depth {
            scene.push_group(0.5);
        }
        let texture_id = crate::AtlasTextureId {
            index: 7,
            kind: crate::AtlasTextureKind::Polychrome,
        };
        let tile = crate::AtlasTile {
            texture_id,
            tile_id: crate::TileId(42),
            padding: 0,
            bounds: Bounds {
                origin: point(crate::DevicePixels(0), crate::DevicePixels(0)),
                size: size(crate::DevicePixels(16), crate::DevicePixels(16)),
            },
        };
        scene.insert_primitive(PolychromeSprite {
            order: 0,
            pad: 0,
            tile,
            grayscale: crate::PaddedBool32::from(false),
            opacity: 1.0,
            bounds: Bounds {
                origin: point(ScaledPixels(0.), ScaledPixels(0.)),
                size: size(ScaledPixels(16.), ScaledPixels(16.)),
            },
            content_mask: ContentMask {
                bounds: Bounds {
                    origin: point(ScaledPixels(0.), ScaledPixels(0.)),
                    size: size(ScaledPixels(100.), ScaledPixels(100.)),
                },
            },
            corner_radii: Corners::default(),
        });
        for _ in 0..depth {
            scene.pop_group();
        }
        let mut live = collections::FxHashSet::default();
        let mut visited = collections::FxHashSet::default();
        scene.collect_live_atlas_tiles(&mut live, &mut visited);
        assert!(live.contains(&(texture_id, 42)));
        assert_eq!(visited.len(), depth + 1);
    }
}
