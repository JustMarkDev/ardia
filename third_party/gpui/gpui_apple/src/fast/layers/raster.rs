//! Rasterizing scroll layer tiles: each tile's part of its layer's content,
//! translated into the tile's space, drawn into the tile's texture cleared
//! to the layer's baked background, with the frame's pipelines and a
//! viewport the size of the tile.
//!
//! All position-dependent shading is relative to each primitive's own bounds,
//! and the tile is a whole number of device pixels from the content's
//! origin, so a tile holds exactly the pixels the content would have drawn
//! over the same background in the window.

use std::cell::Cell;
use std::ptr;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use anyhow::Result;
use block2::RcBlock;
use gpui::{DevicePixels, Rgba, Scene, direct_layer_tiles, size};
use objc2::{Message as _, rc::Retained, runtime::ProtocolObject};
use objc2_core_foundation::CFRetained;
use objc2_core_video::CVMetalTexture;
use objc2_metal::{
    MTLClearColor, MTLCommandBuffer, MTLCommandBufferStatus, MTLPixelFormat, MTLTexture,
};
use smallvec::SmallVec;

use crate::metal_renderer::{InstanceBufferWriter, MetalRenderer, write_instances};

struct TileWrites(Cell<Option<Arc<AtomicBool>>>);

impl Drop for TileWrites {
    fn drop(&mut self) {
        if let Some(failed) = self.0.take() {
            failed.store(true, Ordering::Release);
        }
    }
}

impl TileWrites {
    fn complete(&self, buffer: &ProtocolObject<dyn MTLCommandBuffer>) {
        if buffer.status() == MTLCommandBufferStatus::Completed {
            self.0.take();
        }
    }
}

pub(crate) fn rasterize_tiles(
    renderer: &mut MetalRenderer,
    scene: &Scene,
    format: MTLPixelFormat,
    command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
    writer: &mut InstanceBufferWriter,
    surface_textures: &mut Vec<CFRetained<CVMetalTexture>>,
    owned_textures: &mut SmallVec<[Retained<ProtocolObject<dyn MTLTexture>>; 4]>,
) -> Result<()> {
    renderer.fast_layers.begin_composition();
    rasterize_scene_tiles(
        renderer,
        scene,
        format,
        command_buffer,
        writer,
        surface_textures,
        owned_textures,
    )
}

fn rasterize_scene_tiles(
    renderer: &mut MetalRenderer,
    scene: &Scene,
    format: MTLPixelFormat,
    command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
    writer: &mut InstanceBufferWriter,
    surface_textures: &mut Vec<CFRetained<CVMetalTexture>>,
    owned_textures: &mut SmallVec<[Retained<ProtocolObject<dyn MTLTexture>>; 4]>,
) -> Result<()> {
    if scene.layers.frames.is_empty()
        && renderer.fast_layers.is_empty()
        && !renderer.fast_layers.has_failure()
    {
        return Ok(());
    }
    if !scene.polychrome_sprites.is_empty() && !scene.layers.frames.is_empty() {
        for child in crate::fast::rounded_clip::child_scenes(scene) {
            rasterize_scene_tiles(
                renderer,
                child,
                format,
                command_buffer,
                writer,
                surface_textures,
                owned_textures,
            )?;
        }
    }
    let cache = &mut renderer.fast_layers;
    if cache.is_empty()
        && !cache.has_failure()
        && !scene.layers.frames.iter().any(|frame| frame.tile_size > 0)
    {
        return Ok(());
    }
    if cache.take_failure() || cache.format() != Some(format) {
        cache.clear();
        cache.set_format(format);
    }
    let planned = cache.begin_frame(
        &scene.layers,
        direct_layer_tiles(scene).inspect(|tile| {
            renderer.visible_tiles.push(*tile);
        }),
    );
    if planned.is_empty() {
        return Ok(());
    }
    let writes = TileWrites(Cell::new(Some(cache.failure_flag())));
    cache.prepare(&renderer.device, format, &scene.layers, &planned);
    let mut rasterized_any = false;
    for (index, tile) in planned {
        let layer = &scene.layers.frames[index];
        let Some(texture) = renderer
            .fast_layers
            .texture(layer.key, tile)
            .map(|texture| texture.retain())
        else {
            debug_assert!(false, "a planned tile was not prepared");
            continue;
        };
        let tile_scene = layer.tile_scene(tile);
        let bindings = write_instances(&tile_scene, writer, &mut renderer.hsla_cache)?;
        let viewport_size = size(
            DevicePixels(layer.tile_size as i32),
            DevicePixels(layer.tile_size as i32),
        );
        renderer.encode_fast_scene(
            &tile_scene,
            &bindings,
            writer,
            &texture,
            viewport_size,
            command_buffer,
            clear_color(layer.background),
            surface_textures,
            owned_textures,
        )?;
        owned_textures.push(texture);
        rasterized_any = true;
        #[cfg(test)]
        {
            renderer.fast_layers.rasterized += 1;
        }
    }

    if rasterized_any {
        let block = RcBlock::new(
            move |buffer: ptr::NonNull<ProtocolObject<dyn MTLCommandBuffer>>| {
                writes.complete(unsafe { buffer.as_ref() });
            },
        );
        unsafe { command_buffer.addCompletedHandler(RcBlock::as_ptr(&block)) };
    }
    Ok(())
}

pub(crate) fn clear_color(background: Rgba) -> MTLClearColor {
    MTLClearColor {
        red: background.r as f64,
        green: background.g as f64,
        blue: background.b as f64,
        alpha: background.a as f64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{
        AtlasTile, Bounds, ContentMask, LayerFrame, LayerKey, PolychromeSprite, ScaledPixels,
        TileCoord, layer_tile_id, layer_tile_texture_id, rgba,
    };
    use std::rc::Rc;

    #[test]
    fn a_parked_renderer_releases_its_tiles_and_rasterizes_them_again() -> Result<()> {
        let mut renderer = MetalRenderer::new_headless(Default::default())?;
        let key = LayerKey(1);
        let tile = TileCoord { x: 0, y: 0 };
        let extent = size(DevicePixels(256), DevicePixels(256));
        let bounds = Bounds {
            origin: Default::default(),
            size: extent.map(|value| ScaledPixels(value.0 as f32)),
        };
        let mut scene = Scene::default();
        scene.layers.frames.push(LayerFrame {
            key,
            generation: 1,
            background: rgba(0x336699ff),
            tile_size: extent.width.0 as u32,
            content: Rc::new(Scene::default()).into(),
            dirty_tiles: vec![tile],
        });
        scene.insert_primitive(PolychromeSprite {
            order: 0,
            pad: 0,
            grayscale: false.into(),
            opacity: 1.,
            bounds,
            content_mask: ContentMask { bounds },
            corner_radii: Default::default(),
            tile: AtlasTile {
                texture_id: layer_tile_texture_id(key),
                tile_id: layer_tile_id(tile),
                padding: 0,
                bounds: Bounds {
                    origin: Default::default(),
                    size: extent,
                },
            },
        });
        scene.finish();
        let expected = renderer.render_scene_to_image(&scene, extent)?;
        assert_eq!(expected.get_pixel(8, 8).0, [51, 102, 153, 255]);
        assert!(renderer.fast_layers.texture(key, tile).is_some());
        renderer.set_drawable_size(size(DevicePixels(1), DevicePixels(1)), false);
        assert!(renderer.fast_layers.texture(key, tile).is_none());
        assert!(renderer.fast_layers.is_empty());
        renderer.set_drawable_size(extent, false);
        let restored = renderer.render_scene_to_image(&scene, extent)?;
        assert_eq!(renderer.fast_layers.rasterized, 2);
        assert_eq!(expected, restored);
        Ok(())
    }
}
