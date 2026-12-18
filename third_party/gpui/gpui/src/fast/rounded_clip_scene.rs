//! Transport rounded clip groups through the existing renderer layer graph.
//! No public primitive or ContentMask layout changes. Texture ids in
//! 0xF1000000.. identify clip groups, not atlas sprites or scroll tiles. Such a
//! group's LayerFrame has tile_size=0 and contains its drawable scene plus
//! a geometry LayerFrame (key u32::MAX). Horizontal radii are on the group
//! sprite and vertical radii occupy that frame's background RGBA, in
//! TL/TR/BR/BL order. This frame is metadata and is never composited.
//! Renderers evaluate the independent padding edges in colour fragments;
//! rounded groups do not allocate intermediate render targets.

use std::mem;

use crate::fast::rounded_clip::{ClipOperation, Shape};
use crate::{
    AtlasTextureId, AtlasTextureKind, AtlasTile, ContentMask, LayerContent, LayerFrame, LayerKey,
    PolychromeSprite, Rgba, ScaledPixels, Scene, TileId, bounds_tree::BoundsTree,
    scene::PaintOperation,
};

const CLIP_TEXTURE_BASE: u32 = 0xF100_0000;
const GEOMETRY_KEY: LayerKey = LayerKey(u32::MAX);

/// Materialize private paint scopes as existing, renderer-readable layer
/// objects. Preserve the original operation stream for retained paint ranges.
pub(crate) fn compile(scene: &mut Scene) {
    if scene.fast_rounded_clip.scopes.is_empty() || scene.fast_rounded_clip.compiled {
        return;
    }
    if !scene.composites_without_effects()
        || crate::fast::layers::scene::holds_composited_effects(&scene.paint_operations)
    {
        return;
    }
    // The platform reads the original placements for layout, stacking, and
    // input. Only the renderer traverses holes inside clip groups.
    scene.native_views.sort_by_key(|view| view.order);
    scene.keep_first_painted_native_views();
    let operations = mem::take(&mut scene.paint_operations);
    let mut clips = mem::take(&mut scene.fast_rounded_clip);
    let trees = &mut clips.trees;
    let native_views = mem::take(&mut scene.native_views);
    let source_animations = scene
        .source_animations
        .take()
        .unwrap_or_else(|| mem::take(&mut scene.animations));
    let popups = mem::take(&mut scene.fast_popups);
    let mut layers = mem::take(&mut scene.layers.frames);
    layers.retain(|layer| layer.tile_size != 0);
    mem::swap(&mut scene.primitive_bounds, &mut trees.root);
    scene.clear_paint();
    scene.layers.frames = layers;
    scene.paint_operations = mem::take(&mut trees.operations);
    let layer_count = scene.layers.frames.len();
    let stack = &mut trees.stack;
    let shapes = &mut trees.shapes;
    let plain_layers = popups.operations.is_empty() && source_animations.is_empty();
    let mut next = 0;
    while let Some(operation) = operations.get(next) {
        let index = next;
        next += 1;
        if plain_layers && matches!(operation, PaintOperation::StartLayer(_)) {
            let target = current(scene, stack);
            if target.fast_top_level()
                && let Some(len) =
                    crate::fast::scene::replay_flat_layer(target, &operations[index..])
            {
                next = index + len;
                continue;
            }
        }
        if !popups.operations.is_empty() {
            scene.fast_popups.forced = Some(popups.operations.band_at(index));
        }
        match operation {
            PaintOperation::FastRoundedClip(ClipOperation::Begin(shape)) => {
                let already_active = shapes.iter().any(|(active, _)| active == shape);
                shapes.push((*shape, already_active));
                if !already_active {
                    let mut content = trees
                        .pool
                        .pop()
                        .unwrap_or_else(|| LayerContent::from(Scene::default()));
                    let child = content.scene_mut().expect("private clip");
                    child
                        .layers
                        .frames
                        .extend_from_slice(&scene.layers.frames[..layer_count]);
                    stack.push(content);
                }
            }
            PaintOperation::FastRoundedClip(ClipOperation::End) => {
                let (shape, redundant) = shapes.pop().expect("balanced rounded clips");
                if redundant {
                    continue;
                }
                let mut content = stack.pop().expect("rounded clip scene");
                let child = content.scene_mut().expect("private clip");
                if child.is_empty() {
                    continue;
                }
                let metadata = trees
                    .geometry
                    .get_or_insert_with(|| LayerContent::from(Scene::default()));
                child.layers.frames.push(geometry(shape, metadata.clone()));
                child.finish();
                let parent = current(scene, stack);
                let key = LayerKey(0x0100_0000 + parent.layers.frames.len() as u32);
                parent.layers.frames.push(LayerFrame {
                    key,
                    generation: 0,
                    background: Rgba::default(),
                    tile_size: 0,
                    content,
                    dirty_tiles: Vec::new(),
                });
                parent.insert_primitive(PolychromeSprite {
                    order: 0,
                    pad: 0,
                    grayscale: false.into(),
                    opacity: 1.,
                    bounds: shape.bounds,
                    content_mask: ContentMask {
                        bounds: shape.bounds,
                    },
                    corner_radii: shape.radii.map(|radius| radius.width),
                    tile: AtlasTile {
                        texture_id: AtlasTextureId {
                            index: CLIP_TEXTURE_BASE + key.0 - 0x0100_0000,
                            kind: AtlasTextureKind::Polychrome,
                        },
                        tile_id: TileId(0),
                        padding: 0,
                        bounds: Default::default(),
                    },
                });
            }
            PaintOperation::Primitive(crate::Primitive::NativeView(view)) => {
                // AppKit hosts one occurrence of each view. Keep its first paint
                // across sibling clip groups as well as within any one scene.
                if native_views
                    .iter()
                    .any(|first| first.id == view.id && first.hitbox_id == view.hitbox_id)
                {
                    current(scene, stack).insert_primitive(*view);
                }
            }
            PaintOperation::Primitive(crate::Primitive::MonochromeSprite(sprite))
                if source_animations.get(sprite.animation.0 as usize).is_some() =>
            {
                let animation = source_animations[sprite.animation.0 as usize];
                current(scene, stack).insert_animated_sprite_unaffected(*sprite, animation);
            }
            PaintOperation::Primitive(primitive) => {
                current(scene, stack).insert_primitive(primitive.clone())
            }
            PaintOperation::StartLayer(bounds) => current(scene, stack).push_layer(*bounds),
            PaintOperation::EndLayer => current(scene, stack).pop_layer(),
            PaintOperation::LiquidGlass(_)
            | PaintOperation::VisualEffect(_)
            | PaintOperation::StartGroup(_)
            | PaintOperation::EndGroup => crate::fast::layers::scene::insert_effect(
                current(scene, stack),
                operation,
                crate::Point::default(),
            ),
        }
    }
    assert!(
        shapes.is_empty() && stack.is_empty(),
        "balanced rounded clips"
    );
    trees.operations = mem::replace(&mut scene.paint_operations, operations);
    trees.operations.clear();
    trees.pool.clear();
    mem::swap(&mut scene.primitive_bounds, &mut trees.root);
    if !source_animations.is_empty() {
        scene.source_animations = Some(source_animations);
    }
    scene.fast_popups = popups;
    scene.fast_rounded_clip = clips;
    if native_views.len() != scene.native_views.len() {
        let mut direct = mem::replace(&mut scene.native_views, native_views);
        direct.sort_by_key(|view| view.order);
        let indices = direct
            .iter()
            .map(|view| {
                scene
                    .native_views
                    .iter()
                    .position(|placement| {
                        placement.id == view.id && placement.hitbox_id == view.hitbox_id
                    })
                    .expect("every directly drawn native view has a placement")
            })
            .collect();
        scene.fast_rounded_clip.native_batches = Some(Box::new(NativeBatches { direct, indices }));
    }
    scene.fast_rounded_clip.compiled = true;
}

fn current<'a>(root: &'a mut Scene, stack: &'a mut [LayerContent]) -> &'a mut Scene {
    match stack.last_mut() {
        Some(content) => content.scene_mut().expect("private clip"),
        None => root,
    }
}

#[derive(Default)]
pub(crate) struct ClipTrees {
    root: BoundsTree<ScaledPixels>,
    operations: Vec<PaintOperation>,
    pool: Vec<LayerContent>,
    stack: Vec<LayerContent>,
    shapes: Vec<(Shape, bool)>,
    geometry: Option<LayerContent>,
}

impl ClipTrees {
    pub(crate) fn recycle(&mut self, frames: &mut Vec<LayerFrame>) {
        for mut frame in frames.drain(..).rev() {
            if frame.tile_size == 0
                && frame.key != GEOMETRY_KEY
                && let Some(child) = frame.content.scene_mut()
            {
                self.recycle(&mut child.layers.frames);
                child.clear();
                self.pool.push(frame.content);
            }
        }
    }
}

/// A clip's child scene draws its own native view holes. The root retains
/// all placements in upstream draw order for platform layout and input, and
/// emits GPU batches for just the views directly painted into that scene.
pub(crate) struct NativeBatches {
    direct: Vec<crate::PaintNativeView>,
    indices: Vec<usize>,
}

pub(crate) fn native_batches(scene: &Scene) -> (&[crate::PaintNativeView], Option<&[usize]>) {
    match scene.fast_rounded_clip.native_batches.as_deref() {
        Some(batches) => (&batches.direct, Some(&batches.indices)),
        None => (&scene.native_views, None),
    }
}

fn geometry(shape: Shape, content: LayerContent) -> LayerFrame {
    let r = shape.radii;
    LayerFrame {
        key: GEOMETRY_KEY,
        generation: 0,
        // Private analytic geometry: horizontal radii are on the group sprite;
        // this non-composited frame carries the corresponding vertical radii.
        background: Rgba {
            r: r.top_left.height.0,
            g: r.top_right.height.0,
            b: r.bottom_right.height.0,
            a: r.bottom_left.height.0,
        },
        tile_size: 0,
        content,
        dirty_tiles: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bounds, Corners, Quad, fast::rounded_clip::record, point, size};

    fn draw_clip(scene: &mut Scene, x: f32) {
        let bounds = Bounds {
            origin: point(ScaledPixels(x), ScaledPixels(0.)),
            size: size(ScaledPixels(64.), ScaledPixels(64.)),
        };
        let radius = size(ScaledPixels(4.), ScaledPixels(4.));
        let shape = Shape {
            bounds,
            radii: Corners {
                top_left: radius,
                top_right: radius,
                bottom_left: radius,
                bottom_right: radius,
            },
        };
        record(scene, ClipOperation::Begin(shape));
        scene.insert_primitive(Quad {
            bounds,
            content_mask: ContentMask { bounds },
            ..Default::default()
        });
        record(scene, ClipOperation::End);
        scene.finish();
    }

    #[test]
    fn effect_free_rounded_clip_preserves_platform_state_until_frame_clear() {
        let mut scene = Scene::default();
        let traffic_lights = Some((point(crate::px(12.), crate::px(18.)), 0.625));
        let radii = Corners::all(ScaledPixels(9.));
        scene.traffic_lights = traffic_lights;
        scene.client_corner_radii = radii;

        draw_clip(&mut scene, 0.);
        assert!(scene.fast_rounded_clip.compiled);
        assert_eq!(scene.traffic_lights, traffic_lights);
        assert_eq!(scene.client_corner_radii, radii);

        let flat = scene.flatten_groups();
        assert_eq!(flat.traffic_lights, traffic_lights);
        assert_eq!(flat.client_corner_radii, radii);

        scene.clear();
        assert_eq!(scene.traffic_lights, None);
        assert_eq!(scene.client_corner_radii, Corners::default());
    }

    #[test]
    fn clip_storage_reuses_private_scenes_and_preserves_shared_scenes() {
        let mut scene = Scene::default();
        draw_clip(&mut scene, 0.);
        let operations = scene.paint_operations.as_ptr();
        let quads = scene.layers.frames[0]
            .content
            .scene()
            .unwrap()
            .quads
            .as_ptr();
        scene.clear();
        draw_clip(&mut scene, 1.);
        assert_eq!(operations, scene.paint_operations.as_ptr());
        let shared = scene.layers.frames[0].content.clone();
        assert_eq!(quads, shared.scene().unwrap().quads.as_ptr());
        scene.clear();
        draw_clip(&mut scene, 2.);
        assert_eq!(shared.scene().unwrap().quads[0].bounds.origin.x.0, 1.);
        assert_eq!(
            scene.layers.frames[0].content.scene().unwrap().quads[0]
                .bounds
                .origin
                .x
                .0,
            2.
        );
    }
}
