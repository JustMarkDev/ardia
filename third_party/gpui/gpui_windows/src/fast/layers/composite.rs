use gpui::{AtlasTextureId, PolychromeSprite, decode_layer_tile};
use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;

pub(crate) use gpui::{
    composited_layer_tiles as composited_tiles, is_layer_texture, layer_tile_runs as tile_runs,
};

use crate::fast::layers::TileCache;

pub(crate) fn texture_for_run<'a>(
    cache: &'a TileCache,
    texture: AtlasTextureId,
    sprites: &[PolychromeSprite],
) -> Option<&'a Option<ID3D11ShaderResourceView>> {
    let first = sprites.first()?;
    debug_assert!(
        sprites
            .iter()
            .all(|sprite| sprite.tile.tile_id == first.tile.tile_id),
        "a run of layer tile sprites spans tiles"
    );
    let (layer, tile) = decode_layer_tile(texture, first.tile.tile_id)?;
    let view = cache.texture(layer, tile).map(|texture| &texture.view);
    if view.is_none() {
        log::debug!("layer {layer:?} tile {tile:?} is composited but not rasterized");
    }
    view
}
