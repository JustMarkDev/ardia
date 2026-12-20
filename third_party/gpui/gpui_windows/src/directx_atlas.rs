use etagere::BucketedAtlasAllocator;
use parking_lot::Mutex;
use windows::Win32::Graphics::{
    Direct3D11::{
        D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
        ID3D11Device, ID3D11DeviceContext, ID3D11ShaderResourceView, ID3D11Texture2D,
    },
    Dxgi::Common::*,
};

use gpui::{
    AtlasBackend, AtlasKey, AtlasState, AtlasTextureId, AtlasTextureKind, AtlasTextureList,
    AtlasTile, Bounds, DevicePixels, PlatformAtlas, Point, Size,
};

pub(crate) struct DirectXAtlas(pub(crate) Mutex<AtlasState<DirectXAtlasTextures>>);

pub(crate) struct DirectXAtlasTextures {
    pub(crate) device: ID3D11Device,
    pub(crate) device_context: ID3D11DeviceContext,
    monochrome_textures: AtlasTextureList<DirectXAtlasTexture>,
    pub(crate) polychrome_textures: AtlasTextureList<DirectXAtlasTexture>,
    subpixel_textures: AtlasTextureList<DirectXAtlasTexture>,
    pub(crate) fast_opaque_tiles: crate::fast::opaque_tiles::OpaqueTiles,
    pub(crate) fast_partial_uploads: crate::fast::partial::Uploads,
    pub(crate) fast_pool: crate::fast::atlas_pool::AtlasPool,
}

pub(crate) struct DirectXAtlasTexture {
    pub(crate) id: AtlasTextureId,
    pub(crate) size: Size<DevicePixels>,
    pub(crate) bytes_per_pixel: u32,
    allocator: Option<BucketedAtlasAllocator>,
    pub(crate) texture: ID3D11Texture2D,
    pub(crate) view: [Option<ID3D11ShaderResourceView>; 1],
    live_atlas_keys: u32,
}

impl DirectXAtlas {
    pub(crate) fn new(device: &ID3D11Device, device_context: &ID3D11DeviceContext) -> Self {
        DirectXAtlas(Mutex::new(AtlasState::new(DirectXAtlasTextures {
            device: device.clone(),
            device_context: device_context.clone(),
            monochrome_textures: Default::default(),
            polychrome_textures: Default::default(),
            subpixel_textures: Default::default(),
            fast_opaque_tiles: Default::default(),
            fast_partial_uploads: Default::default(),
            fast_pool: Default::default(),
        })))
    }

    /// Returns the view backing `id`, or `None` once every tile in it has been
    /// removed. A scene can still reference such a texture when a cached view
    /// replays a paint from before the image was dropped, so callers must skip
    /// those sprites rather than assume the texture exists.
    pub(crate) fn get_texture_view(
        &self,
        id: AtlasTextureId,
    ) -> Option<[Option<ID3D11ShaderResourceView>; 1]> {
        // Dynamic textures never live in the atlas: their ids only name a
        // texture the core's dynamic texture backend allocated.
        if let Some(view) = crate::fast::dynamic_textures::view(id) {
            return Some(view);
        }
        let lock = self.0.lock();
        let texture = lock.backend.texture(id)?;
        Some(texture.view.clone())
    }

    pub(crate) fn handle_device_lost(
        &self,
        device: &ID3D11Device,
        device_context: &ID3D11DeviceContext,
    ) {
        crate::fast::dynamic_textures::handle_device_lost(device, device_context);
        let mut lock = self.0.lock();
        lock.clear(|textures| {
            textures.device = device.clone();
            textures.device_context = device_context.clone();
            textures.monochrome_textures = AtlasTextureList::default();
            textures.polychrome_textures = AtlasTextureList::default();
            textures.subpixel_textures = AtlasTextureList::default();
            crate::fast::opaque_tiles::OpaqueTiles::clear(&mut textures.fast_opaque_tiles);
            crate::fast::partial::Uploads::clear(&mut textures.fast_partial_uploads);
            crate::fast::atlas_pool::AtlasPool::clear(&mut textures.fast_pool);
        });
    }
}

impl PlatformAtlas for DirectXAtlas {
    fn get_or_insert_with<'a>(
        &self,
        key: AtlasKey,
        build: &mut dyn FnMut() -> anyhow::Result<
            Option<(Size<DevicePixels>, std::borrow::Cow<'a, [u8]>)>,
        >,
    ) -> anyhow::Result<Option<AtlasTile>> {
        self.0.lock().get_or_insert_with(key, build)
    }

    fn remove(&self, key: &AtlasKey) {
        self.0.lock().remove(key);
    }

    fn eviction_generation(&self) -> u64 {
        self.0.lock().eviction_generation()
    }

    fn full_clear_generation(&self) -> u64 {
        self.0.lock().full_clear_generation()
    }
}

impl AtlasBackend for DirectXAtlasTextures {
    fn insert(
        &mut self,
        kind: AtlasTextureKind,
        size: Size<DevicePixels>,
        bytes: &[u8],
    ) -> anyhow::Result<AtlasTile> {
        crate::fast::atlas_pool::validate_upload(kind, size, bytes)?;
        let tile = self
            .allocate(size, kind)
            .ok_or_else(|| anyhow::anyhow!("failed to allocate"))?;
        let texture = self
            .texture(tile.texture_id)
            .ok_or_else(|| anyhow::anyhow!("allocated tile refers to a missing texture"))?;
        crate::fast::atlas_pool::upload(self, texture, tile.bounds, bytes);
        crate::fast::opaque_tiles::OpaqueTiles::record(
            &mut self.fast_opaque_tiles,
            kind,
            &tile,
            bytes,
        );
        crate::fast::partial::Uploads::record(&mut self.fast_partial_uploads, &tile);
        Ok(tile)
    }

    fn remove(&mut self, tile: AtlasTile) {
        crate::fast::opaque_tiles::OpaqueTiles::forget(&mut self.fast_opaque_tiles, &tile);
        let id = tile.texture_id;

        let textures = self.texture_list_mut(id.kind);

        let Some(texture_slot) = textures.textures.get_mut(id.index as usize) else {
            return;
        };

        if let Some(mut texture) = texture_slot.take() {
            if let Some(allocator) = &mut texture.allocator {
                allocator.deallocate(tile.tile_id.into());
            }
            texture.decrement_ref_count();
            if texture.is_unreferenced() {
                textures.free_list.push(texture.id.index as usize);
                crate::fast::atlas_pool::AtlasPool::recycle(&mut self.fast_pool, texture);
            } else {
                *texture_slot = Some(texture);
            }
        }
    }
}

const INITIAL_ATLAS_SIZE: Size<DevicePixels> = Size {
    width: DevicePixels(256),
    height: DevicePixels(256),
};
const DEFAULT_ATLAS_SIZE: Size<DevicePixels> = Size {
    width: DevicePixels(512),
    height: DevicePixels(512),
};
const MAX_ATLAS_SIZE: Size<DevicePixels> = Size {
    width: DevicePixels(16384),
    height: DevicePixels(16384),
};

impl DirectXAtlasTextures {
    fn texture_list(&self, kind: AtlasTextureKind) -> &AtlasTextureList<DirectXAtlasTexture> {
        match kind {
            AtlasTextureKind::Monochrome => &self.monochrome_textures,
            AtlasTextureKind::Polychrome => &self.polychrome_textures,
            AtlasTextureKind::Subpixel => &self.subpixel_textures,
        }
    }

    fn texture_list_mut(
        &mut self,
        kind: AtlasTextureKind,
    ) -> &mut AtlasTextureList<DirectXAtlasTexture> {
        match kind {
            AtlasTextureKind::Monochrome => &mut self.monochrome_textures,
            AtlasTextureKind::Polychrome => &mut self.polychrome_textures,
            AtlasTextureKind::Subpixel => &mut self.subpixel_textures,
        }
    }

    fn allocate(
        &mut self,
        size: Size<DevicePixels>,
        texture_kind: AtlasTextureKind,
    ) -> Option<AtlasTile> {
        if size.width.0 <= 0
            || size.height.0 <= 0
            || size.width.0 > MAX_ATLAS_SIZE.width.0
            || size.height.0 > MAX_ATLAS_SIZE.height.0
        {
            return None;
        }

        let dedicated = texture_kind == AtlasTextureKind::Polychrome
            && (size.width.0 > 256 || size.height.0 > 256);
        if !dedicated {
            let textures = self.texture_list_mut(texture_kind);

            if let Some(tile) = textures
                .iter_mut()
                .rev()
                .find_map(|texture| texture.allocate(size))
            {
                return Some(tile);
            }
        }

        let texture = self.push_texture(size, texture_kind, dedicated)?;
        if dedicated {
            texture.live_atlas_keys = 1;
            return Some(AtlasTile {
                texture_id: texture.id,
                tile_id: gpui::TileId(0),
                bounds: Bounds {
                    origin: Point::default(),
                    size,
                },
                padding: 0,
            });
        }
        texture.allocate(size)
    }

    fn push_texture(
        &mut self,
        min_size: Size<DevicePixels>,
        kind: AtlasTextureKind,
        dedicated: bool,
    ) -> Option<&mut DirectXAtlasTexture> {
        let has_existing = self
            .texture_list(kind)
            .textures
            .iter()
            .any(|slot| slot.as_ref().is_some_and(|tex| tex.allocator.is_some()));
        let page_size = if has_existing || min_size.width.0 > 128 || min_size.height.0 > 128 {
            DEFAULT_ATLAS_SIZE
        } else {
            INITIAL_ATLAS_SIZE
        };
        let size = if dedicated {
            min_size.min(&MAX_ATLAS_SIZE)
        } else {
            min_size.min(&MAX_ATLAS_SIZE).max(&page_size)
        };
        let pixel_format;
        let bind_flag;
        let bytes_per_pixel;
        match kind {
            AtlasTextureKind::Monochrome => {
                pixel_format = DXGI_FORMAT_R8_UNORM;
                bind_flag = D3D11_BIND_SHADER_RESOURCE;
                bytes_per_pixel = 1;
            }
            AtlasTextureKind::Polychrome => {
                pixel_format = DXGI_FORMAT_B8G8R8A8_UNORM;
                bind_flag = D3D11_BIND_SHADER_RESOURCE;
                bytes_per_pixel = 4;
            }
            AtlasTextureKind::Subpixel => {
                pixel_format = DXGI_FORMAT_R8G8B8A8_UNORM;
                bind_flag = D3D11_BIND_SHADER_RESOURCE;
                bytes_per_pixel = 4;
            }
        }
        let texture_desc = D3D11_TEXTURE2D_DESC {
            Width: size.width.0 as u32,
            Height: size.height.0 as u32,
            MipLevels: 1,
            ArraySize: 1,
            Format: pixel_format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: bind_flag.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let (size, texture, view) =
            crate::fast::atlas_pool::acquire_texture(self, kind, size, &texture_desc, !dedicated)?;
        let texture_list = self.texture_list_mut(kind);
        let index = texture_list.free_list.pop();
        let atlas_texture = DirectXAtlasTexture {
            id: AtlasTextureId {
                index: index.unwrap_or(texture_list.textures.len()) as u32,
                kind,
            },
            size,
            bytes_per_pixel,
            allocator: (!dedicated)
                .then(|| etagere::BucketedAtlasAllocator::new(device_size_to_etagere(size))),
            texture,
            view,
            live_atlas_keys: 0,
        };
        if let Some(ix) = index {
            texture_list.textures[ix] = Some(atlas_texture);
            texture_list.textures.get_mut(ix).unwrap().as_mut()
        } else {
            texture_list.textures.push(Some(atlas_texture));
            texture_list.textures.last_mut().unwrap().as_mut()
        }
    }

    pub(crate) fn texture(&self, id: AtlasTextureId) -> Option<&DirectXAtlasTexture> {
        self.texture_list(id.kind)
            .textures
            .get(id.index as usize)?
            .as_ref()
    }
}

impl DirectXAtlasTexture {
    fn allocate(&mut self, size: Size<DevicePixels>) -> Option<AtlasTile> {
        let allocation = self
            .allocator
            .as_mut()?
            .allocate(device_size_to_etagere(size))?;
        let tile = AtlasTile {
            texture_id: self.id,
            tile_id: allocation.id.into(),
            bounds: Bounds {
                origin: etagere_point_to_device(allocation.rectangle.min),
                size,
            },
            padding: 0,
        };
        self.live_atlas_keys += 1;
        Some(tile)
    }

    pub(crate) fn upload(
        &self,
        device_context: &ID3D11DeviceContext,
        bounds: Bounds<DevicePixels>,
        bytes: &[u8],
    ) {
        // `UpdateSubresource` reads `row_pitch * height` bytes from `bytes` based on the
        // `D3D11_BOX` below. If the caller hands us a slice shorter than that, the driver would
        // over-read past the end of the source buffer (potentially by multiple megabytes), so bail
        // out instead. This is a first-insert path rather than a per-frame one, so the check is
        // effectively free.
        if let Err(expected) =
            crate::fast::atlas_pool::check_length(bounds.size, self.bytes_per_pixel, bytes)
        {
            log::error!(
                "DirectXAtlasTexture::upload: source slice is {} bytes but the {}x{} region \
                 requires {} bytes; skipping upload to avoid a driver over-read",
                bytes.len(),
                bounds.size.width.0,
                bounds.size.height.0,
                expected,
            );
            return;
        }
        unsafe {
            device_context.UpdateSubresource(
                &self.texture,
                0,
                Some(&D3D11_BOX {
                    left: bounds.left().0 as u32,
                    top: bounds.top().0 as u32,
                    front: 0,
                    right: bounds.right().0 as u32,
                    bottom: bounds.bottom().0 as u32,
                    back: 1,
                }),
                bytes.as_ptr() as _,
                bounds.size.width.to_bytes(self.bytes_per_pixel as u8),
                0,
            );
        }
    }

    fn decrement_ref_count(&mut self) {
        self.live_atlas_keys -= 1;
    }

    fn is_unreferenced(&mut self) -> bool {
        self.live_atlas_keys == 0
    }
}

fn device_size_to_etagere(size: Size<DevicePixels>) -> etagere::Size {
    etagere::Size::new(size.width.into(), size.height.into())
}

fn etagere_point_to_device(value: etagere::Point) -> Point<DevicePixels> {
    Point {
        x: DevicePixels::from(value.x),
        y: DevicePixels::from(value.y),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{ImageId, RenderImageParams};
    use std::borrow::Cow;
    use windows::Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_WARP,
            Direct3D11::{D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice},
        },
    };

    fn create_atlas() -> Option<DirectXAtlas> {
        let mut device: Option<ID3D11Device> = None;
        let mut device_context: Option<ID3D11DeviceContext> = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut device_context),
            )
        }
        .ok()?;
        Some(DirectXAtlas::new(&device?, &device_context?))
    }

    fn make_image_key(image_id: usize) -> AtlasKey {
        AtlasKey::Image(RenderImageParams {
            image_id: ImageId(image_id),
            frame_index: 0,
            half_float: false,
        })
    }

    fn insert_tile(atlas: &DirectXAtlas, key: AtlasKey, size: Size<DevicePixels>) -> AtlasTile {
        atlas
            .get_or_insert_with(key, &mut || {
                let byte_count = (size.width.0 as usize) * (size.height.0 as usize) * 4;
                Ok(Some((size, Cow::Owned(vec![0u8; byte_count]))))
            })
            .expect("allocation should succeed")
            .expect("callback returns Some")
    }

    #[test]
    fn test_remove_deallocates_tile_space_for_reuse() {
        let Some(atlas) = create_atlas() else {
            return;
        };

        let small = Size {
            width: DevicePixels(64),
            height: DevicePixels(64),
        };
        let medium = Size {
            width: DevicePixels(180),
            height: DevicePixels(180),
        };

        let keeper_key = make_image_key(1);
        let medium_key_a = make_image_key(2);
        let medium_key_b = make_image_key(3);

        let keeper_tile = insert_tile(&atlas, keeper_key, small);
        let tile_a = insert_tile(&atlas, medium_key_a.clone(), medium);
        assert_eq!(keeper_tile.texture_id, tile_a.texture_id);

        atlas.remove(&medium_key_a);

        let tile_b = insert_tile(&atlas, medium_key_b, medium);
        assert_eq!(tile_b.texture_id, keeper_tile.texture_id);
    }

    #[test]
    fn large_polychrome_images_use_dedicated_textures_and_reclaim_on_remove() {
        let Some(atlas) = create_atlas() else {
            return;
        };

        let small = Size {
            width: DevicePixels(32),
            height: DevicePixels(32),
        };
        let large = Size {
            width: DevicePixels(480),
            height: DevicePixels(300),
        };

        let keeper = insert_tile(&atlas, make_image_key(10), small);
        let large_key = make_image_key(11);
        let big = insert_tile(&atlas, large_key.clone(), large);
        assert_ne!(keeper.texture_id, big.texture_id);
        assert_eq!(big.bounds.origin, Point::default());
        assert_eq!(big.bounds.size, large);

        {
            let lock = atlas.0.lock();
            let small_tex = lock.backend.texture(keeper.texture_id).unwrap();
            let mut small_desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { small_tex.texture.GetDesc(&mut small_desc) };
            assert_eq!((small_desc.Width, small_desc.Height), (256, 256));

            let big_tex = lock.backend.texture(big.texture_id).unwrap();
            let mut big_desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { big_tex.texture.GetDesc(&mut big_desc) };
            assert_eq!((big_desc.Width, big_desc.Height), (480, 300));
        }

        atlas.remove(&large_key);
        assert!(atlas.get_texture_view(big.texture_id).is_none());
        assert!(atlas.get_texture_view(keeper.texture_id).is_some());
    }
}
