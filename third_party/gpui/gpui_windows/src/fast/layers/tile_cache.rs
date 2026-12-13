use anyhow::{Context as _, Result};
use collections::{FxHashMap, hash_map::Entry};
use gpui::{LayerKey, LayerTileCache, LayerTileTexture, SceneLayers, TileCoord};
use windows::Win32::Graphics::{
    Direct3D11::{
        D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
        D3D11_BUFFER_DESC, D3D11_COMPARISON_ALWAYS, D3D11_FILTER_MIN_MAG_MIP_POINT,
        D3D11_FLOAT32_MAX, D3D11_SAMPLER_DESC, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE_ADDRESS_CLAMP,
        D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_IMMUTABLE, ID3D11Buffer,
        ID3D11Device, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
        ID3D11Texture2D,
    },
    Dxgi::Common::DXGI_SAMPLE_DESC,
};

use crate::DirectXRenderer;
use crate::directx_renderer::{GlobalParams, RENDER_TARGET_FORMAT};

pub(crate) struct TileTexture {
    size: u32,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) texture: ID3D11Texture2D,
    pub(crate) render_target: Option<ID3D11RenderTargetView>,
    pub(crate) view: Option<ID3D11ShaderResourceView>,
}

impl LayerTileTexture for TileTexture {
    fn tile_size(&self) -> u32 {
        self.size
    }
}

#[derive(Default)]
pub(crate) struct TileCache {
    core: LayerTileCache<TileTexture>,
    globals: FxHashMap<u32, Option<ID3D11Buffer>>,
    sampler: Option<ID3D11SamplerState>,
}

impl TileCache {
    pub(crate) fn texture(&self, layer: LayerKey, tile: TileCoord) -> Option<&TileTexture> {
        self.core.texture(layer, tile)
    }

    pub(crate) fn has_layers(&self) -> bool {
        self.core.has_layers()
    }

    #[cfg(test)]
    pub(crate) fn holds(&self, layer: LayerKey, tile: TileCoord) -> bool {
        self.core.holds(layer, tile)
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.core.is_empty() && self.globals.is_empty()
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
        self.globals.clear();
        self.sampler = None;
    }

    pub(crate) fn prepare(
        &mut self,
        device: &ID3D11Device,
        layers: &SceneLayers,
        planned: &[(usize, TileCoord)],
    ) -> Result<()> {
        if self.sampler.is_none() {
            self.sampler = create_point_sampler(device)?;
        }
        self.core.prepare(layers, planned, |size| {
            create_tile_texture(device, size).map(Some)
        })?;
        for &(index, _) in planned {
            let tile_size = layers.frames[index].tile_size;
            if let Entry::Vacant(entry) = self.globals.entry(tile_size) {
                entry.insert(create_globals(device, tile_size, tile_size)?);
            }
        }
        Ok(())
    }

    pub(crate) fn globals(&self, tile_size: u32) -> Option<&Option<ID3D11Buffer>> {
        self.globals.get(&tile_size)
    }

    pub(crate) fn sampler(&self) -> &Option<ID3D11SamplerState> {
        &self.sampler
    }
}

pub(crate) fn global_params(width: u32, height: u32) -> GlobalParams {
    let font_info = DirectXRenderer::get_font_info();
    GlobalParams {
        gamma_ratios: font_info.gamma_ratios,
        viewport_size: [width as f32, height as f32],
        grayscale_enhanced_contrast: font_info.grayscale_enhanced_contrast,
        subpixel_enhanced_contrast: font_info.subpixel_enhanced_contrast,
        is_bgr: font_info.is_bgr as u32,
        depth_scale: 0.0,
        _pad: [1, 0],
    }
}

pub(crate) fn create_globals(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<Option<ID3D11Buffer>> {
    let params = global_params(width, height);
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: size_of::<GlobalParams>() as u32,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let data = D3D11_SUBRESOURCE_DATA {
        pSysMem: &params as *const GlobalParams as *const _,
        SysMemPitch: 0,
        SysMemSlicePitch: 0,
    };
    let mut buffer = None;
    unsafe { device.CreateBuffer(&desc, Some(&data), Some(&mut buffer))? };
    Ok(buffer)
}

fn create_point_sampler(device: &ID3D11Device) -> Result<Option<ID3D11SamplerState>> {
    let desc = D3D11_SAMPLER_DESC {
        Filter: D3D11_FILTER_MIN_MAG_MIP_POINT,
        AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
        MipLODBias: 0.0,
        MaxAnisotropy: 1,
        ComparisonFunc: D3D11_COMPARISON_ALWAYS,
        BorderColor: [0.0; 4],
        MinLOD: 0.0,
        MaxLOD: D3D11_FLOAT32_MAX,
    };
    let mut sampler = None;
    unsafe { device.CreateSamplerState(&desc, Some(&mut sampler))? };
    Ok(sampler)
}

pub(crate) fn create_tile_texture(device: &ID3D11Device, size: u32) -> Result<TileTexture> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: size,
        Height: size,
        MipLevels: 1,
        ArraySize: 1,
        Format: RENDER_TARGET_FORMAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut texture = None;
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture))? };
    let texture = texture.context("creating a layer tile texture")?;
    let mut render_target = None;
    unsafe { device.CreateRenderTargetView(&texture, None, Some(&mut render_target))? };
    let mut view = None;
    unsafe { device.CreateShaderResourceView(&texture, None, Some(&mut view))? };
    Ok(TileTexture {
        size,
        texture,
        render_target,
        view,
    })
}
