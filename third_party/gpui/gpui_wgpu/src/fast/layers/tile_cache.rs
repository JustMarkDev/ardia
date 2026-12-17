use gpui::{LayerKey, LayerTileCache, LayerTileTexture, SceneLayers, TileCoord};

use crate::fast::frame::FrameTarget;

const TILE_BUDGET_BYTES: u64 = 16 * 1024 * 1024;

pub(crate) struct TileTexture {
    size: u32,
    #[cfg_attr(not(test), allow(dead_code))]
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

impl LayerTileTexture for TileTexture {
    fn tile_size(&self) -> u32 {
        self.size
    }
}

#[derive(Default)]
pub(crate) struct TileCache {
    core: LayerTileCache<TileTexture>,
}

impl TileCache {
    pub(crate) fn texture(&self, layer: LayerKey, tile: TileCoord) -> Option<&wgpu::TextureView> {
        self.core.texture(layer, tile).map(|texture| &texture.view)
    }

    #[cfg(test)]
    pub(crate) fn tile_texture(&self, layer: LayerKey, tile: TileCoord) -> Option<&wgpu::Texture> {
        self.core
            .texture(layer, tile)
            .map(|texture| &texture.texture)
    }

    #[cfg(test)]
    pub(crate) fn holds(&self, layer: LayerKey, tile: TileCoord) -> bool {
        self.core.holds(layer, tile)
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.core.is_empty()
    }

    pub(crate) fn begin_frame(
        &mut self,
        layers: &SceneLayers,
        composited: impl Iterator<Item = (LayerKey, TileCoord)>,
    ) -> Vec<(usize, TileCoord)> {
        self.core.begin_frame(layers, composited, true)
    }

    #[cfg(test)]
    pub(crate) fn evict_to_budget(&mut self, budget_bytes: u64) {
        self.core.evict_to_budget(budget_bytes);
    }

    pub(crate) fn clear(&mut self) {
        self.core.clear();
    }

    pub(crate) fn prepare(
        &mut self,
        target: &FrameTarget,
        layers: &SceneLayers,
        planned: &[(usize, TileCoord)],
    ) {
        self.core.evict_to_budget(TILE_BUDGET_BYTES);
        let Ok(()) = self.core.prepare(layers, planned, |size| {
            Ok::<_, std::convert::Infallible>(Some(create_tile_texture(
                target.device,
                target.format,
                size,
            )))
        });
    }
}

fn create_tile_texture(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    size: u32,
) -> TileTexture {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("scroll_layer_tile"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    TileTexture {
        size,
        texture,
        view,
    }
}
