use gpui::{AtlasTextureId, PolychromeSprite, decode_layer_tile};

pub(crate) use gpui::{
    composited_layer_tiles as composited_tiles, is_layer_texture, layer_tile_runs as tile_runs,
};

use crate::fast::layers::TileCache;

pub(crate) fn texture_for_batch<'a>(
    cache: &'a TileCache,
    texture: AtlasTextureId,
    sprites: &[PolychromeSprite],
) -> Option<&'a wgpu::TextureView> {
    let first = sprites.first()?;
    debug_assert!(
        sprites
            .iter()
            .all(|sprite| sprite.tile.tile_id == first.tile.tile_id),
        "a run of layer tile sprites spans tiles"
    );
    let (layer, tile) = decode_layer_tile(texture, first.tile.tile_id)?;
    let view = cache.texture(layer, tile);
    debug_assert!(view.is_some(), "a composited layer tile was not rasterized");
    view
}
