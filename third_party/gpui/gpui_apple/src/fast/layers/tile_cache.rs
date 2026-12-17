use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{
    LayerKey, LayerTileCache, LayerTileTexture, Scene, SceneLayers, TileCoord, decode_layer_tile,
};
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_foundation::NSString;
use objc2_metal::{
    MTLDevice, MTLPixelFormat, MTLResource, MTLStorageMode, MTLTexture, MTLTextureDescriptor,
    MTLTextureUsage,
};

const TILE_BUDGET_BYTES: u64 = 16 * 1024 * 1024;

struct TileTexture {
    size: u32,
    texture: Retained<ProtocolObject<dyn MTLTexture>>,
}

impl LayerTileTexture for TileTexture {
    fn tile_size(&self) -> u32 {
        self.size
    }
}

pub(crate) struct TileCache {
    core: LayerTileCache<TileTexture>,
    composited: Vec<(usize, TileCoord)>,
    failed: Arc<AtomicBool>,
    format: Option<MTLPixelFormat>,
    #[cfg(test)]
    pub(crate) rasterized: usize,
}

impl Default for TileCache {
    fn default() -> Self {
        Self {
            core: LayerTileCache::default(),
            composited: Vec::new(),
            failed: Arc::new(AtomicBool::new(false)),
            format: None,
            #[cfg(test)]
            rasterized: 0,
        }
    }
}

impl TileCache {
    pub(crate) fn texture(
        &self,
        layer: LayerKey,
        tile: TileCoord,
    ) -> Option<&ProtocolObject<dyn MTLTexture>> {
        self.core
            .texture(layer, tile)
            .map(|texture| &*texture.texture)
    }

    pub(crate) fn texture_with_size(
        &self,
        layer: LayerKey,
        tile: TileCoord,
    ) -> Option<(
        &ProtocolObject<dyn MTLTexture>,
        gpui::Size<gpui::DevicePixels>,
    )> {
        self.core.texture(layer, tile).map(|texture| {
            let side = gpui::DevicePixels(texture.size as i32);
            (&*texture.texture, gpui::size(side, side))
        })
    }

    #[cfg(test)]
    pub(crate) fn holds(&self, layer: LayerKey, tile: TileCoord) -> bool {
        self.core.holds(layer, tile)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.core.is_empty()
    }

    pub(crate) fn has_failure(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    pub(crate) fn format(&self) -> Option<MTLPixelFormat> {
        self.format
    }

    pub(crate) fn set_format(&mut self, format: MTLPixelFormat) {
        self.format = Some(format);
    }

    pub(crate) fn failure_flag(&self) -> Arc<AtomicBool> {
        self.failed.clone()
    }

    pub(crate) fn take_failure(&self) -> bool {
        self.failed.swap(false, Ordering::AcqRel)
    }

    #[inline(always)]
    pub(crate) fn note_composited(&mut self, scene: &Scene) {
        if !self.composited.is_empty() {
            self.composited.clear();
        }
        if scene.layers.frames.is_empty()
            || !scene.layers.frames.iter().any(|frame| frame.tile_size > 0)
        {
            return;
        }
        self.composited
            .extend(
                scene
                    .polychrome_sprites
                    .iter()
                    .enumerate()
                    .filter_map(|(index, sprite)| {
                        decode_layer_tile(sprite.tile.texture_id, sprite.tile.tile_id)
                            .map(|(_, tile)| (index, tile))
                    }),
            );
    }

    pub(crate) fn tile_runs(
        &self,
        sprites: Range<usize>,
    ) -> impl Iterator<Item = (TileCoord, Range<usize>)> + '_ {
        let start = self
            .composited
            .partition_point(|(index, _)| *index < sprites.start);
        let end = self
            .composited
            .partition_point(|(index, _)| *index < sprites.end);
        let entries = &self.composited[start..end];
        let mut at = 0;
        std::iter::from_fn(move || {
            let &(first, tile) = entries.get(at)?;
            let mut last = first;
            at += 1;
            while let Some(&(index, next)) = entries.get(at)
                && next == tile
                && index == last + 1
            {
                last = index;
                at += 1;
            }
            Some((tile, first..last + 1))
        })
    }

    pub(crate) fn begin_composition(&mut self) {
        self.core.begin_composition();
    }

    pub(crate) fn begin_frame(
        &mut self,
        layers: &SceneLayers,
        composited: impl Iterator<Item = (LayerKey, TileCoord)>,
    ) -> Vec<(usize, TileCoord)> {
        self.core.begin_frame(layers, composited, false)
    }

    #[cfg(test)]
    pub(crate) fn evict_to_budget(&mut self, budget_bytes: u64) {
        self.core.evict_to_budget(budget_bytes);
    }

    pub(crate) fn clear(&mut self) {
        self.core.clear();
        self.composited.clear();
    }

    pub(crate) fn release_textures(&mut self) -> Self {
        Self {
            core: std::mem::take(&mut self.core),
            composited: std::mem::take(&mut self.composited),
            failed: self.failed.clone(),
            format: self.format,
            #[cfg(test)]
            rasterized: 0,
        }
    }

    pub(crate) fn prepare(
        &mut self,
        device: &ProtocolObject<dyn MTLDevice>,
        format: MTLPixelFormat,
        layers: &SceneLayers,
        planned: &[(usize, TileCoord)],
    ) {
        self.core.evict_to_budget(TILE_BUDGET_BYTES);
        let Ok(()) = self.core.prepare(layers, planned, |size| {
            Ok::<_, std::convert::Infallible>(create_tile_texture(device, format, size))
        });
    }
}

fn create_tile_texture(
    device: &ProtocolObject<dyn MTLDevice>,
    format: MTLPixelFormat,
    size: u32,
) -> Option<TileTexture> {
    let descriptor = MTLTextureDescriptor::new();
    unsafe {
        descriptor.setWidth(size as usize);
        descriptor.setHeight(size as usize);
    }
    descriptor.setPixelFormat(format);
    descriptor.setStorageMode(MTLStorageMode::Private);
    descriptor.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
    let Some(texture) = device.newTextureWithDescriptor(&descriptor) else {
        log::error!("failed to allocate a {size}px scroll layer tile texture");
        return None;
    };
    texture.setLabel(Some(&NSString::from_str("scroll_layer_tile")));
    Some(TileTexture { size, texture })
}
