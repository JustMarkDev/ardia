use anyhow::{Context as _, Result, ensure};
use dispatch2::{
    _dispatch_source_type_data_add, DispatchObject, DispatchQueue, DispatchRetained, DispatchSource,
};
use etagere::BucketedAtlasAllocator;
use gpui::{
    AtlasBackend, AtlasKey, AtlasState, AtlasTextureId, AtlasTextureKind, AtlasTextureList,
    AtlasTile, Bounds, DevicePixels, PlatformAtlas, Point, Size,
};
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_metal::{
    MTLDevice, MTLOrigin, MTLPixelFormat, MTLRegion, MTLSize, MTLStorageMode, MTLTexture,
    MTLTextureDescriptor, MTLTextureUsage,
};
use parking_lot::Mutex;
use std::{
    borrow::Cow,
    collections::{BTreeMap, VecDeque},
    ffi::c_void,
    ptr::NonNull,
    sync::{
        Arc, OnceLock, Weak,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
};

#[derive(Default)]
struct AtlasFlags {
    texture_generation: AtomicU64,
    mono_textures: AtomicUsize,
    poly_textures: AtomicUsize,
}

pub struct MetalAtlas {
    state: Mutex<AtlasState<MetalAtlasTextures>>,
    gpu_reads: Arc<AtlasGpuReads>,
    flags: Arc<AtlasFlags>,
}

pub(crate) type AtlasReclaimable = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct ReadProgress {
    outstanding: smallvec::SmallVec<[u64; 4]>,
    retired: usize,
}

impl ReadProgress {
    fn finished_through(&self, serial: u64) -> bool {
        self.outstanding
            .first()
            .is_none_or(|oldest| *oldest > serial)
    }
}

struct SharedEvent(Retained<objc2::runtime::AnyObject>);

unsafe impl Send for SharedEvent {}
unsafe impl Sync for SharedEvent {}

struct SharedEventListener(Retained<objc2::runtime::AnyObject>);

unsafe impl Send for SharedEventListener {}
unsafe impl Sync for SharedEventListener {}

#[derive(Default)]
pub(crate) struct AtlasGpuReads {
    submitted: AtomicU64,
    event_submitted: AtomicU64,
    event: OnceLock<SharedEvent>,
    event_listener: OnceLock<SharedEventListener>,
    progress: Mutex<ReadProgress>,
    on_reclaimable: Mutex<Option<AtlasReclaimable>>,
}

#[cfg(test)]
pub(crate) struct AtlasRead {
    reads: Arc<AtlasGpuReads>,
    serial: u64,
}

#[cfg(test)]
impl Drop for AtlasRead {
    fn drop(&mut self) {
        self.reads.finish(self.serial);
    }
}

impl AtlasGpuReads {
    pub(crate) fn begin(&self) -> u64 {
        let mut progress = self.progress.lock();
        let serial = self.submitted.fetch_add(1, Ordering::AcqRel) + 1;
        progress.outstanding.push(serial);
        serial
    }

    pub(crate) fn ensure_event(&self, device: &ProtocolObject<dyn MTLDevice>) {
        if self.event.get().is_some() {
            return;
        }
        let device_obj: &objc2::runtime::AnyObject = device.as_ref();
        let created: Option<Retained<objc2::runtime::AnyObject>> =
            unsafe { objc2::msg_send![device_obj, newSharedEvent] };
        if let Some(created) = created {
            let _ = self.event.set(SharedEvent(created));
        }
    }

    pub(crate) fn begin_event(
        &self,
        device: &ProtocolObject<dyn MTLDevice>,
    ) -> Option<(&objc2::runtime::AnyObject, u64)> {
        self.ensure_event(device);
        let event = self.event.get()?;
        let seq = self.event_submitted.fetch_add(1, Ordering::AcqRel) + 1;
        Some((&*event.0, seq))
    }

    #[inline(always)]
    pub(crate) fn event_completed(&self) -> u64 {
        let Some(event) = self.event.get() else {
            return 0;
        };
        unsafe { objc2::msg_send![&*event.0, signaledValue] }
    }

    #[cfg(test)]
    pub(crate) fn read(self: &Arc<Self>) -> AtlasRead {
        AtlasRead {
            serial: self.begin(),
            reads: self.clone(),
        }
    }

    pub(crate) fn finish(&self, serial: u64) {
        let wake = {
            let mut progress = self.progress.lock();
            if let Ok(index) = progress.outstanding.binary_search(&serial) {
                progress.outstanding.remove(index);
            }
            progress.retired > 0
        };
        if !wake {
            return;
        }
        self.notify_reclaimable();
    }

    fn notify_reclaimable(&self) {
        let notify = self.on_reclaimable.lock().clone();
        if let Some(notify) = notify {
            notify();
        }
    }

    pub(crate) fn notify_reclaimable_with(&self, notify: AtlasReclaimable) {
        *self.on_reclaimable.lock() = Some(notify);
    }

    #[cfg(test)]
    pub(crate) fn latest_submitted(&self) -> u64 {
        self.submitted.load(Ordering::Acquire) + self.event_submitted.load(Ordering::Acquire)
    }

    fn latest_pair(&self) -> (u64, u64) {
        (
            self.submitted.load(Ordering::Acquire),
            self.event_submitted.load(Ordering::Acquire),
        )
    }

    pub(crate) fn outstanding_reads(&self) -> usize {
        let event_out = self
            .event_submitted
            .load(Ordering::Acquire)
            .saturating_sub(self.event_completed()) as usize;
        event_out + self.progress.lock().outstanding.len()
    }

    fn retire_unless_finished(&self, classic_serial: u64, event_seq: u64) -> bool {
        let mut progress = self.progress.lock();
        let event_pending = event_seq > self.event_completed();
        if !event_pending && progress.finished_through(classic_serial) {
            return false;
        }
        progress.retired += 1;
        drop(progress);
        if event_pending && let Some(event) = self.event.get() {
            let listener = self.event_listener.get_or_init(|| {
                let obj: Retained<objc2::runtime::AnyObject> =
                    unsafe { objc2::msg_send![objc2::class!(MTLSharedEventListener), new] };
                SharedEventListener(obj)
            });
            let notify = self.on_reclaimable.lock().clone();
            if let Some(notify) = notify {
                let block =
                    block2::RcBlock::new(move |_: NonNull<objc2::runtime::AnyObject>, _: u64| {
                        notify();
                    });
                unsafe {
                    let _: () = objc2::msg_send![
                        &*event.0,
                        notifyListener: &*listener.0,
                        atValue: event_seq,
                        block: block2::RcBlock::as_ptr(&block)
                    ];
                }
            }
        }
        true
    }
}

impl MetalAtlas {
    pub(crate) fn new(
        device: Retained<ProtocolObject<dyn MTLDevice>>,
        supports_shared_storage: bool,
    ) -> Self {
        let gpu_reads = Arc::new(AtlasGpuReads::default());
        let flags = Arc::new(AtlasFlags::default());
        Self {
            state: Mutex::new(AtlasState::new(MetalAtlasTextures {
                device,
                supports_shared_storage,
                monochrome_textures: AtlasTextureList::default(),
                polychrome_textures: AtlasTextureList::default(),
                gpu_reads: gpu_reads.clone(),
                flags: flags.clone(),
                retired_tiles: VecDeque::new(),
                #[cfg(test)]
                retired_tiles_examined: 0,
            })),
            gpu_reads,
            flags,
        }
    }

    pub(crate) fn gpu_reads(&self) -> Arc<AtlasGpuReads> {
        self.gpu_reads.clone()
    }

    pub(crate) fn gpu_reads_ref(&self) -> &Arc<AtlasGpuReads> {
        &self.gpu_reads
    }

    #[inline(always)]
    pub(crate) fn texture_generation(&self) -> u64 {
        self.flags.texture_generation.load(Ordering::Acquire)
    }

    #[inline(always)]
    pub(crate) fn has_monochrome_textures(&self) -> bool {
        self.flags.mono_textures.load(Ordering::Acquire) > 0
    }

    #[inline(always)]
    pub(crate) fn has_polychrome_textures(&self) -> bool {
        self.flags.poly_textures.load(Ordering::Acquire) > 0
    }

    pub fn trim(&self) -> usize {
        let mut atlas = self.state.lock();
        let before = atlas.backend.retired_tiles.len();
        atlas.backend.reclaim_finished_tiles();
        let reclaimed = before.saturating_sub(atlas.backend.retired_tiles.len());
        let compacted = atlas.backend.compact_empty_slots();
        let keep = atlas.backend.retired_tiles.len().max(16) * 2;
        if atlas.backend.retired_tiles.capacity() > keep * 2 {
            atlas.backend.retired_tiles.shrink_to(keep);
        }
        reclaimed + compacted
    }

    pub(crate) fn reclaim_finished_tiles(&self) {
        self.state.lock().backend.reclaim_finished_tiles();
    }

    #[cfg(test)]
    fn retired_tile_count(&self) -> usize {
        self.state.lock().backend.retired_tiles.len()
    }

    #[cfg(test)]
    pub(crate) fn metal_texture(
        &self,
        id: AtlasTextureId,
    ) -> Option<Retained<ProtocolObject<dyn MTLTexture>>> {
        Some(self.state.lock().backend.texture(id)?.metal_texture.clone())
    }

    #[allow(clippy::type_complexity)]
    pub(crate) fn metal_texture_with_size(
        &self,
        id: AtlasTextureId,
    ) -> Option<(Retained<ProtocolObject<dyn MTLTexture>>, Size<DevicePixels>)> {
        let state = self.state.lock();
        let texture = state.backend.texture(id)?;
        Some((texture.metal_texture.clone(), texture.size))
    }
}

pub(crate) struct AtlasReclaimer {
    source: DispatchRetained<DispatchSource>,
    #[cfg(test)]
    atlas: *const MetalAtlas,
}

impl AtlasReclaimer {
    pub(crate) fn new(atlas: &Arc<MetalAtlas>) -> Self {
        Self::on_queue(atlas, DispatchQueue::main())
    }

    fn on_queue(atlas: &Arc<MetalAtlas>, queue: &DispatchQueue) -> Self {
        let context = Weak::into_raw(Arc::downgrade(atlas));
        let source = unsafe {
            let source = DispatchSource::new(
                &raw const _dispatch_source_type_data_add as *mut _,
                0,
                0,
                Some(queue),
            );
            source.set_context(context as *mut c_void);
            source.set_event_handler_f(reclaim_atlas);
            source.set_cancel_handler_f(release_reclaimer_context);
            source.resume();
            source
        };
        let notify_source = source.clone();
        atlas
            .gpu_reads()
            .notify_reclaimable_with(Arc::new(move || notify_source.merge_data(1)));
        Self {
            source,
            #[cfg(test)]
            atlas: context,
        }
    }

    #[cfg(test)]
    fn reclaim_now(&self) {
        reclaim_atlas(self.atlas as *mut c_void);
    }
}

impl Drop for AtlasReclaimer {
    fn drop(&mut self) {
        self.source.cancel();
    }
}

extern "C" fn reclaim_atlas(context: *mut c_void) {
    let atlas =
        std::mem::ManuallyDrop::new(unsafe { Weak::from_raw(context as *const MetalAtlas) });
    if let Some(atlas) = atlas.upgrade() {
        atlas.reclaim_finished_tiles();
    }
}

extern "C" fn release_reclaimer_context(context: *mut c_void) {
    drop(unsafe { Weak::from_raw(context as *const MetalAtlas) });
}

struct MetalAtlasTextures {
    device: Retained<ProtocolObject<dyn MTLDevice>>,
    supports_shared_storage: bool,
    monochrome_textures: AtlasTextureList<MetalAtlasTexture>,
    polychrome_textures: AtlasTextureList<MetalAtlasTexture>,
    gpu_reads: Arc<AtlasGpuReads>,
    flags: Arc<AtlasFlags>,
    retired_tiles: VecDeque<(u64, u64, AtlasTile)>,
    #[cfg(test)]
    retired_tiles_examined: usize,
}

impl PlatformAtlas for MetalAtlas {
    fn get_or_insert_with<'a>(
        &self,
        key: AtlasKey,
        build: &mut dyn FnMut() -> Result<Option<(Size<DevicePixels>, Cow<'a, [u8]>)>>,
    ) -> Result<Option<AtlasTile>> {
        let mut atlas = self.state.lock();
        if let AtlasKey::Image(params) = &key
            && atlas.backend.supports_shared_storage
            && !atlas.contains(&key)
            && let Some(image) = gpui::RenderImage::uploading(params)
        {
            let index = params.frame_index;
            let bytes_per_pixel = if params.half_float { 8 } else { 4 };
            let size = image.size(index);
            let (tile, eviction) = image.release_cpu_pixels_after_upload(index, |bytes| {
                let tile = atlas
                    .get_or_insert_with(key, &mut || Ok(Some((size, Cow::Borrowed(bytes)))))?
                    .context("uploading image to shared Metal atlas")?;
                let texture = atlas
                    .backend
                    .texture(tile.texture_id)
                    .context("retrieving uploaded image texture")?;
                Ok((tile, texture.readback(tile.bounds, bytes_per_pixel)))
            })?;
            if let Some(eviction) = eviction {
                let texture = atlas.backend.polychrome_textures.textures
                    [tile.texture_id.index as usize]
                    .as_mut()
                    .context("tracking uploaded image")?;
                if texture.allocator.is_some() {
                    texture.readbacks.insert(tile.tile_id, eviction);
                }
            }
            return Ok(Some(tile));
        }
        atlas.get_or_insert_with(key, build)
    }

    fn remove(&self, key: &AtlasKey) {
        self.state.lock().remove(key);
    }

    fn accepts_half_float_images(&self) -> bool {
        true
    }

    fn eviction_generation(&self) -> u64 {
        self.state.lock().eviction_generation()
    }

    fn full_clear_generation(&self) -> u64 {
        self.state.lock().full_clear_generation()
    }
}

impl MetalAtlasTextures {
    fn insert_upload(
        &mut self,
        kind: AtlasTextureKind,
        half_float: bool,
        size: Size<DevicePixels>,
        bytes: &[u8],
    ) -> Result<AtlasTile> {
        let upload = AtlasUpload::new(kind, half_float, size, bytes)?;
        let tile = self.allocate(size, kind, upload.format)?;
        let texture = self
            .texture(tile.texture_id)
            .context("looking up allocated atlas texture")?;
        texture.upload(tile.bounds.origin, &upload)?;
        Ok(tile)
    }
}

impl AtlasBackend for MetalAtlasTextures {
    fn insert(
        &mut self,
        kind: AtlasTextureKind,
        size: Size<DevicePixels>,
        bytes: &[u8],
    ) -> Result<AtlasTile> {
        self.insert_upload(kind, false, size, bytes)
    }

    fn insert_for_key(
        &mut self,
        key: &AtlasKey,
        size: Size<DevicePixels>,
        bytes: &[u8],
    ) -> Result<AtlasTile> {
        self.insert_upload(key.texture_kind(), key.has_half_float_pixels(), size, bytes)
    }

    fn remove(&mut self, tile: AtlasTile) {
        self.reclaim_finished_tiles();
        let (classic_serial, event_seq) = self.gpu_reads.latest_pair();
        if self
            .gpu_reads
            .retire_unless_finished(classic_serial, event_seq)
        {
            self.retired_tiles
                .push_back((classic_serial, event_seq, tile));
        } else {
            self.release_tile(tile);
        }
    }
}

impl MetalAtlasTextures {
    fn reclaim_finished_tiles(&mut self) {
        if self.retired_tiles.is_empty() {
            return;
        }
        let mut finished = Vec::new();
        let event_done = self.gpu_reads.event_completed();
        {
            let mut progress = self.gpu_reads.progress.lock();
            while let Some((classic_serial, event_seq, _)) = self.retired_tiles.front() {
                #[cfg(test)]
                {
                    self.retired_tiles_examined += 1;
                }
                if *event_seq > event_done || !progress.finished_through(*classic_serial) {
                    break;
                }
                if let Some((_, _, tile)) = self.retired_tiles.pop_front() {
                    finished.push(tile);
                }
            }
            progress.retired = self.retired_tiles.len();
        }
        for tile in finished {
            self.release_tile(tile);
        }
    }

    fn release_tile(&mut self, tile: AtlasTile) {
        let id = tile.texture_id;

        let textures = match id.kind {
            AtlasTextureKind::Monochrome => &mut self.monochrome_textures,
            AtlasTextureKind::Polychrome => &mut self.polychrome_textures,
            AtlasTextureKind::Subpixel => unreachable!(),
        };

        let Some(texture_slot) = textures.textures.get_mut(id.index as usize) else {
            return;
        };

        if let Some(mut texture) = texture_slot.take() {
            if let Some(allocator) = &mut texture.allocator {
                if let Some(eviction) = texture.readbacks.remove(&tile.tile_id) {
                    eviction.restore_pixels();
                }
                allocator.deallocate(tile.tile_id.into());
            }
            texture.decrement_ref_count();
            if texture.is_unreferenced() {
                textures.free_list.push(id.index as usize);
                match id.kind {
                    AtlasTextureKind::Monochrome => {
                        self.flags.mono_textures.fetch_sub(1, Ordering::Release);
                    }
                    AtlasTextureKind::Polychrome => {
                        self.flags.poly_textures.fetch_sub(1, Ordering::Release);
                    }
                    AtlasTextureKind::Subpixel => {}
                }
                self.flags
                    .texture_generation
                    .fetch_add(1, Ordering::Release);
            } else {
                *texture_slot = Some(texture);
            }
        }
    }

    fn compact_empty_slots(&mut self) -> usize {
        fn compact_list(list: &mut AtlasTextureList<MetalAtlasTexture>) -> usize {
            let before = list.textures.len();
            while list.textures.last().is_some_and(Option::is_none) {
                list.textures.pop();
            }
            let new_len = list.textures.len();
            let dropped = before.saturating_sub(new_len);
            if dropped > 0 {
                list.free_list.retain(|&idx| idx < new_len);
                if list.textures.capacity() > new_len.max(8) * 4 {
                    list.textures.shrink_to(new_len.max(8) * 2);
                }
                if list.free_list.capacity() > list.free_list.len().max(8) * 4 {
                    list.free_list.shrink_to(list.free_list.len().max(8) * 2);
                }
            }
            dropped
        }
        compact_list(&mut self.monochrome_textures) + compact_list(&mut self.polychrome_textures)
    }
}

impl MetalAtlasTextures {
    fn allocate(
        &mut self,
        size: Size<DevicePixels>,
        texture_kind: AtlasTextureKind,
        format: MTLPixelFormat,
    ) -> Result<AtlasTile> {
        ensure!(
            size.width.0 <= 16384 && size.height.0 <= 16384,
            "atlas dimensions exceed 16384 pixels"
        );
        self.reclaim_finished_tiles();
        let dedicated = texture_kind == AtlasTextureKind::Polychrome
            && (size.width.0 > 256 || size.height.0 > 256);
        if !dedicated {
            let textures = match texture_kind {
                AtlasTextureKind::Monochrome => &mut self.monochrome_textures,
                AtlasTextureKind::Polychrome => &mut self.polychrome_textures,
                AtlasTextureKind::Subpixel => unreachable!(),
            };

            if let Some(tile) = textures
                .iter_mut()
                .filter(|texture| texture.format == format)
                .find_map(|texture| texture.allocate(size))
            {
                return Ok(tile);
            }
        }

        let texture = self.push_texture(size, texture_kind, format, dedicated)?;
        if dedicated {
            texture.live_atlas_keys = 1;
            return Ok(AtlasTile {
                texture_id: texture.id,
                tile_id: gpui::TileId(0),
                bounds: Bounds {
                    origin: Point::default(),
                    size,
                },
                padding: 0,
            });
        }
        texture.allocate(size).context("allocating atlas tile")
    }

    fn push_texture(
        &mut self,
        min_size: Size<DevicePixels>,
        kind: AtlasTextureKind,
        format: MTLPixelFormat,
        dedicated: bool,
    ) -> Result<&mut MetalAtlasTexture> {
        const INITIAL_ATLAS_SIZE: Size<DevicePixels> = Size {
            width: DevicePixels(256),
            height: DevicePixels(256),
        };
        const DEFAULT_ATLAS_SIZE: Size<DevicePixels> = Size {
            width: DevicePixels(512),
            height: DevicePixels(512),
        };
        let has_existing = match kind {
            AtlasTextureKind::Monochrome => self
                .monochrome_textures
                .textures
                .iter()
                .any(|slot| slot.as_ref().is_some_and(|tex| tex.format == format)),
            AtlasTextureKind::Polychrome => self.polychrome_textures.textures.iter().any(|slot| {
                slot.as_ref()
                    .is_some_and(|tex| tex.format == format && tex.allocator.is_some())
            }),
            AtlasTextureKind::Subpixel => unreachable!(),
        };
        let page_size = if has_existing || min_size.width.0 > 128 || min_size.height.0 > 128 {
            DEFAULT_ATLAS_SIZE
        } else {
            INITIAL_ATLAS_SIZE
        };
        let size = if dedicated {
            min_size
        } else {
            min_size.max(&page_size)
        };
        let texture_descriptor = MTLTextureDescriptor::new();
        unsafe {
            texture_descriptor.setWidth(size.width.0 as usize);
            texture_descriptor.setHeight(size.height.0 as usize);
        }
        texture_descriptor.setPixelFormat(format);
        texture_descriptor.setUsage(MTLTextureUsage::ShaderRead);
        // Shared memory mode can be used only on Apple GPU families
        // https://developer.apple.com/documentation/metal/mtlresourceoptions/storagemodeshared
        texture_descriptor.setStorageMode(if self.supports_shared_storage {
            MTLStorageMode::Shared
        } else {
            MTLStorageMode::Managed
        });
        let metal_texture = self
            .device
            .newTextureWithDescriptor(&texture_descriptor)
            .context("allocating atlas texture")?;

        let texture_list = match kind {
            AtlasTextureKind::Monochrome => &mut self.monochrome_textures,
            AtlasTextureKind::Polychrome => &mut self.polychrome_textures,
            AtlasTextureKind::Subpixel => unreachable!(),
        };

        let index = texture_list.free_list.pop().unwrap_or_else(|| {
            let index = texture_list.textures.len();
            texture_list.textures.push(None);
            index
        });

        let atlas_texture = MetalAtlasTexture {
            id: AtlasTextureId {
                index: index as u32,
                kind,
            },
            allocator: (!dedicated).then(|| BucketedAtlasAllocator::new(size_to_etagere(size))),
            metal_texture,
            size,
            format,
            live_atlas_keys: 0,
            readbacks: BTreeMap::new(),
        };

        match kind {
            AtlasTextureKind::Monochrome => {
                self.flags.mono_textures.fetch_add(1, Ordering::Release);
            }
            AtlasTextureKind::Polychrome => {
                self.flags.poly_textures.fetch_add(1, Ordering::Release);
            }
            AtlasTextureKind::Subpixel => {}
        }
        self.flags
            .texture_generation
            .fetch_add(1, Ordering::Release);
        Ok(texture_list.textures[index].insert(atlas_texture))
    }

    fn texture(&self, id: AtlasTextureId) -> Option<&MetalAtlasTexture> {
        let textures = match id.kind {
            AtlasTextureKind::Monochrome => &self.monochrome_textures,
            AtlasTextureKind::Polychrome => &self.polychrome_textures,
            AtlasTextureKind::Subpixel => unreachable!(),
        };
        textures.textures.get(id.index as usize)?.as_ref()
    }
}

struct ReadbackTile {
    texture: Retained<ProtocolObject<dyn MTLTexture>>,
    region: MTLRegion,
    stride: usize,
}

unsafe impl Send for ReadbackTile {}

impl ReadbackTile {
    fn bytes(&self) -> Vec<u8> {
        let mut bytes = vec![0; self.stride * self.region.size.height];
        unsafe {
            self.texture.getBytes_bytesPerRow_fromRegion_mipmapLevel(
                NonNull::from(bytes.as_mut_slice()).cast(),
                self.stride,
                self.region,
                0,
            );
        }
        bytes
    }
}

struct MetalAtlasTexture {
    id: AtlasTextureId,
    allocator: Option<BucketedAtlasAllocator>,
    metal_texture: Retained<ProtocolObject<dyn MTLTexture>>,
    size: Size<DevicePixels>,
    format: MTLPixelFormat,
    live_atlas_keys: u32,
    readbacks: BTreeMap<gpui::TileId, gpui::ImageEviction>,
}

impl MetalAtlasTexture {
    fn allocate(&mut self, size: Size<DevicePixels>) -> Option<AtlasTile> {
        let allocation = self.allocator.as_mut()?.allocate(size_to_etagere(size))?;
        let tile = AtlasTile {
            texture_id: self.id,
            tile_id: allocation.id.into(),
            bounds: Bounds {
                origin: point_from_etagere(allocation.rectangle.min),
                size,
            },
            padding: 0,
        };
        self.live_atlas_keys += 1;
        Some(tile)
    }

    fn upload(&self, origin: Point<DevicePixels>, upload: &AtlasUpload<'_>) -> Result<()> {
        ensure!(
            self.id.kind == upload.kind && self.format == upload.format,
            "atlas upload kind does not match texture"
        );
        ensure!(
            origin.x.0 >= 0
                && origin.y.0 >= 0
                && (origin.x.0 as usize)
                    .checked_add(upload.size.width.0 as usize)
                    .is_some_and(|end| end <= self.metal_texture.width())
                && (origin.y.0 as usize)
                    .checked_add(upload.size.height.0 as usize)
                    .is_some_and(|end| end <= self.metal_texture.height()),
            "atlas upload is outside texture bounds"
        );
        let region = MTLRegion {
            origin: MTLOrigin {
                x: origin.x.0 as usize,
                y: origin.y.0 as usize,
                z: 0,
            },
            size: MTLSize {
                width: upload.size.width.0 as usize,
                height: upload.size.height.0 as usize,
                depth: 1,
            },
        };
        // SAFETY: Validated bytes cover every row of the checked region in this CPU-accessible texture.
        // The borrowed bytes remain live for the copy; GPU ordering is a separate caller requirement.
        unsafe {
            self.metal_texture
                .replaceRegion_mipmapLevel_withBytes_bytesPerRow(
                    region,
                    0,
                    NonNull::from(upload.bytes).cast(),
                    upload.bytes_per_row,
                );
        }
        Ok(())
    }

    fn readback(
        &self,
        bounds: Bounds<DevicePixels>,
        bytes_per_pixel: usize,
    ) -> gpui::ImageReadback {
        let source = ReadbackTile {
            texture: self.metal_texture.clone(),
            region: MTLRegion {
                origin: MTLOrigin {
                    x: bounds.origin.x.0 as usize,
                    y: bounds.origin.y.0 as usize,
                    z: 0,
                },
                size: MTLSize {
                    width: bounds.size.width.0 as usize,
                    height: bounds.size.height.0 as usize,
                    depth: 1,
                },
            },
            stride: bounds.size.width.0 as usize * bytes_per_pixel,
        };
        Box::new(move || source.bytes())
    }

    fn decrement_ref_count(&mut self) {
        self.live_atlas_keys -= 1;
    }

    fn is_unreferenced(&mut self) -> bool {
        self.live_atlas_keys == 0
    }
}

struct AtlasUpload<'a> {
    kind: AtlasTextureKind,
    format: MTLPixelFormat,
    size: Size<DevicePixels>,
    bytes: &'a [u8],
    bytes_per_row: usize,
}

impl<'a> AtlasUpload<'a> {
    fn new(
        kind: AtlasTextureKind,
        half_float: bool,
        size: Size<DevicePixels>,
        bytes: &'a [u8],
    ) -> Result<Self> {
        ensure!(
            size.width.0 > 0 && size.height.0 > 0,
            "atlas dimensions must be positive"
        );
        let (format, bytes_per_pixel) = match (kind, half_float) {
            (AtlasTextureKind::Monochrome, false) => (MTLPixelFormat::A8Unorm, 1),
            (AtlasTextureKind::Polychrome, true) => (MTLPixelFormat::RGBA16Float, 8),
            (AtlasTextureKind::Polychrome, false) => (MTLPixelFormat::BGRA8Unorm, 4),
            (AtlasTextureKind::Monochrome, true) => {
                anyhow::bail!("monochrome atlas tiles have no half-float format")
            }
            (AtlasTextureKind::Subpixel, _) => unreachable!(),
        };
        let bytes_per_row = (size.width.0 as usize)
            .checked_mul(bytes_per_pixel)
            .context("calculating atlas row byte count")?;
        let byte_count = bytes_per_row
            .checked_mul(size.height.0 as usize)
            .context("calculating atlas byte count")?;
        ensure!(
            bytes.len() >= byte_count,
            "atlas upload byte length is {}, expected at least {byte_count}",
            bytes.len()
        );
        Ok(Self {
            kind,
            format,
            size,
            bytes,
            bytes_per_row,
        })
    }
}

fn size_to_etagere(size: Size<DevicePixels>) -> etagere::Size {
    etagere::Size::new(size.width.into(), size.height.into())
}

fn point_from_etagere(value: etagere::Point) -> Point<DevicePixels> {
    Point {
        x: DevicePixels::from(value.x),
        y: DevicePixels::from(value.y),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dispatch2::DispatchQueueAttr;
    use gpui::{PlatformAtlas, point, size};
    use objc2_metal::{MTLCreateSystemDefaultDevice, MTLGPUFamily};
    use std::borrow::Cow;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn test_remove_clears_stale_keys_from_tiles_by_key() {
        let Some(atlas) = create_atlas() else {
            return;
        };

        let small = Size {
            width: DevicePixels(64),
            height: DevicePixels(64),
        };

        let key_a = make_image_key(1, 0);
        let key_b = make_image_key(2, 0);
        let key_c = make_image_key(3, 0);

        let tile_a = insert_tile(&atlas, key_a.clone(), small);
        let tile_b = insert_tile(&atlas, key_b.clone(), small);
        let tile_c = insert_tile(&atlas, key_c.clone(), small);

        assert_eq!(tile_a.texture_id, tile_b.texture_id);
        assert_eq!(tile_b.texture_id, tile_c.texture_id);

        // Remove A: texture still has B and C, so it stays.
        // The key for A must be removed from tiles_by_key.
        atlas.remove(&key_a);

        // Remove B: texture still has C.
        atlas.remove(&key_b);

        // Remove C: texture becomes unreferenced and is deleted.
        atlas.remove(&key_c);

        // Re-inserting A must allocate a fresh tile on a new texture,
        // NOT return a stale tile referencing the deleted texture.
        let tile_a2 = insert_tile(&atlas, key_a, small);
        assert_eq!(tile_a2.texture_id, tile_a.texture_id);

        // The texture must actually exist — this would panic before the fix.
        assert!(atlas.metal_texture(tile_a2.texture_id).is_some());
    }

    #[test]
    fn test_metal_texture_is_none_after_last_tile_removed() {
        let Some(atlas) = create_atlas() else {
            return;
        };

        let key = make_image_key(1, 0);
        let tile = insert_tile(
            &atlas,
            key.clone(),
            Size {
                width: DevicePixels(64),
                height: DevicePixels(64),
            },
        );
        assert!(atlas.metal_texture(tile.texture_id).is_some());

        // A scene built before the removal may still carry `tile`; looking its
        // texture up must report the gap instead of panicking.
        atlas.remove(&key);
        assert!(atlas.metal_texture(tile.texture_id).is_none());
    }

    #[test]
    fn emptying_a_page_releases_its_metal_texture() {
        let Some(atlas) = create_atlas() else {
            return;
        };
        let small = size(DevicePixels(64), DevicePixels(64));
        let first_key = make_image_key(1, 0);
        let second_key = make_image_key(2, 0);
        let first = insert_tile(&atlas, first_key.clone(), small);
        let second = insert_tile(&atlas, second_key.clone(), small);
        assert_eq!(first.texture_id, second.texture_id);
        assert_eq!(atlas.flags.poly_textures.load(Ordering::Acquire), 1);
        let page = objc2::rc::autoreleasepool(|_| {
            objc2::rc::Weak::from_retained(&atlas.metal_texture(first.texture_id).unwrap())
        });

        atlas.remove(&first_key);
        assert!(objc2::rc::autoreleasepool(|_| page.load().is_some()));
        assert!(atlas.has_polychrome_textures());

        atlas.remove(&second_key);
        assert!(objc2::rc::autoreleasepool(|_| page.load().is_none()));
        assert_eq!(atlas.flags.poly_textures.load(Ordering::Acquire), 0);
        assert!(!atlas.has_polychrome_textures());

        let big_key = make_image_key(3, 0);
        let big = insert_tile(
            &atlas,
            big_key.clone(),
            size(DevicePixels(350), DevicePixels(350)),
        );
        let dedicated = objc2::rc::autoreleasepool(|_| {
            objc2::rc::Weak::from_retained(&atlas.metal_texture(big.texture_id).unwrap())
        });
        let gpu_reads = atlas.gpu_reads();
        let in_flight = gpu_reads.begin();
        atlas.remove(&big_key);
        assert!(objc2::rc::autoreleasepool(|_| dedicated.load().is_some()));
        assert_eq!(atlas.flags.poly_textures.load(Ordering::Acquire), 1);

        gpu_reads.finish(in_flight);
        atlas.reclaim_finished_tiles();
        assert_eq!(atlas.retired_tile_count(), 0);
        assert!(objc2::rc::autoreleasepool(|_| dedicated.load().is_none()));
        assert_eq!(atlas.flags.poly_textures.load(Ordering::Acquire), 0);
    }

    #[test]
    fn small_tiles_reuse_space_on_the_oldest_page() {
        let Some(atlas) = create_atlas() else { return };
        let square = size(DevicePixels(256), DevicePixels(256));
        let tiles = (0..5)
            .map(|id| insert_tile(&atlas, make_image_key(id, 0), square))
            .collect::<Vec<_>>();
        assert_eq!(tiles[0].texture_id, tiles[3].texture_id);
        assert_ne!(tiles[0].texture_id, tiles[4].texture_id);
        atlas.remove(&make_image_key(0, 0));
        atlas.remove(&make_image_key(1, 0));
        let next = insert_tile(&atlas, make_image_key(6, 0), square);
        assert_eq!(tiles[0].texture_id, next.texture_id);
    }

    #[test]
    fn large_images_do_not_share_pages_with_icons() {
        let Some(atlas) = create_atlas() else {
            return;
        };

        let small = Size {
            width: DevicePixels(64),
            height: DevicePixels(64),
        };
        let big = Size {
            width: DevicePixels(350),
            height: DevicePixels(350),
        };

        let keeper_key = make_image_key(1, 0);
        let big_key_a = make_image_key(2, 0);
        let big_key_b = make_image_key(3, 0);

        let keeper_tile = insert_tile(&atlas, keeper_key, small);
        let tile_a = insert_tile(&atlas, big_key_a.clone(), big);
        assert_ne!(keeper_tile.texture_id, tile_a.texture_id);
        let icon = insert_tile(&atlas, make_image_key(4, 0), small);
        assert_eq!(icon.texture_id, keeper_tile.texture_id);
        let page = atlas.metal_texture(tile_a.texture_id).unwrap();
        assert_eq!((page.width(), page.height()), (350, 350));

        atlas.remove(&big_key_a);
        let tile_b = insert_tile(&atlas, big_key_b, big);
        assert_eq!(tile_b.texture_id, tile_a.texture_id);
    }

    #[test]
    fn a_removed_tile_is_not_reused_until_frames_that_read_it_finish() {
        let Some(atlas) = create_atlas() else {
            return;
        };
        let big = Size {
            width: DevicePixels(350),
            height: DevicePixels(350),
        };
        let small = Size {
            width: DevicePixels(64),
            height: DevicePixels(64),
        };
        let keeper = insert_tile(&atlas, make_image_key(1, 0), small);
        let old_key = make_image_key(2, 0);
        let old_tile = insert_tile(&atlas, old_key.clone(), big);
        assert_ne!(old_tile.texture_id, keeper.texture_id);

        let gpu_reads = atlas.gpu_reads();
        let in_flight = gpu_reads.begin();
        atlas.remove(&old_key);
        assert_eq!(atlas.retired_tile_count(), 1);
        assert!(atlas.metal_texture(old_tile.texture_id).is_some());

        let while_reading = insert_tile(&atlas, make_image_key(3, 0), big);
        assert_ne!(
            while_reading.texture_id, old_tile.texture_id,
            "a frame still reads the old tile, so its space stays allocated"
        );

        gpu_reads.finish(in_flight);
        let after_reading = insert_tile(&atlas, make_image_key(4, 0), big);
        assert_eq!(atlas.retired_tile_count(), 0);
        assert_eq!(after_reading.texture_id, old_tile.texture_id);
    }

    #[test]
    fn finished_frames_free_retired_tiles_without_another_insert() {
        let Some(atlas) = create_atlas() else {
            return;
        };
        #[allow(clippy::arc_with_non_send_sync)]
        let atlas = Arc::new(atlas);
        let reclaimer = AtlasReclaimer::new(&atlas);
        let notified = Arc::new(AtomicUsize::new(0));
        let counted = notified.clone();
        atlas.gpu_reads().notify_reclaimable_with(Arc::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        }));
        let small = Size {
            width: DevicePixels(64),
            height: DevicePixels(64),
        };
        let first = make_image_key(1, 0);
        let second = make_image_key(2, 0);
        let tile = insert_tile(&atlas, first.clone(), small);
        insert_tile(&atlas, second.clone(), small);

        let gpu_reads = atlas.gpu_reads();
        let in_flight = gpu_reads.begin();
        atlas.remove(&first);
        atlas.remove(&second);
        assert_eq!(atlas.retired_tile_count(), 2);
        assert!(atlas.metal_texture(tile.texture_id).is_some());

        gpu_reads.finish(in_flight);
        assert_eq!(
            notified.load(Ordering::SeqCst),
            1,
            "the finished frame asks for the retired tiles to be reclaimed"
        );
        reclaimer.reclaim_now();
        assert_eq!(atlas.retired_tile_count(), 0);
        assert!(
            atlas.metal_texture(tile.texture_id).is_none(),
            "the emptied texture is released with no further insert"
        );

        let idle = gpu_reads.begin();
        gpu_reads.finish(idle);
        assert_eq!(
            notified.load(Ordering::SeqCst),
            1,
            "frames with nothing retired don't wake the main queue"
        );
    }

    #[test]
    fn a_frame_finishing_while_a_tile_retires_never_strands_the_tile() {
        let Some(atlas) = create_atlas() else {
            return;
        };
        #[allow(clippy::arc_with_non_send_sync)]
        let atlas = Arc::new(atlas);
        let gpu_reads = atlas.gpu_reads();
        let woken = Arc::new(AtomicUsize::new(0));
        let counted = woken.clone();
        gpu_reads.notify_reclaimable_with(Arc::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        }));
        let small = Size {
            width: DevicePixels(16),
            height: DevicePixels(16),
        };
        for round in 0..400 {
            let key = make_image_key(round + 10, 0);
            insert_tile(&atlas, key.clone(), small);
            let serial = gpu_reads.begin();
            let woken_before = woken.load(Ordering::SeqCst);
            let finishing = gpu_reads.clone();
            let finisher = std::thread::spawn(move || finishing.finish(serial));
            atlas.remove(&key);
            finisher.join().expect("the finishing thread");
            assert!(
                atlas.retired_tile_count() == 0 || woken.load(Ordering::SeqCst) > woken_before,
                "round {round}: a retired tile was left with no wake to reclaim it"
            );
            atlas.reclaim_finished_tiles();
            assert_eq!(atlas.retired_tile_count(), 0, "round {round}");
        }
    }

    #[test]
    fn a_reclaimer_dropped_mid_callback_keeps_its_context_until_the_callback_ends() {
        let Some(atlas) = create_atlas() else {
            return;
        };
        #[allow(clippy::arc_with_non_send_sync)]
        let atlas = Arc::new(atlas);
        let queue = DispatchQueue::new("atlas-reclaim-test", DispatchQueueAttr::SERIAL);
        let reclaimer = AtlasReclaimer::on_queue(&atlas, &queue);
        let gpu_reads = atlas.gpu_reads();
        let held = atlas.state.lock();
        let notify = gpu_reads
            .on_reclaimable
            .lock()
            .clone()
            .expect("the reclaimer listens for finished frames");
        notify();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while Arc::strong_count(&atlas) < 2 && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(
            Arc::strong_count(&atlas),
            2,
            "the callback is running and waits on the atlas"
        );
        drop(reclaimer);
        assert_eq!(
            Arc::weak_count(&atlas),
            1,
            "cancelling doesn't free the context a running callback still reads"
        );
        drop(held);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while Arc::weak_count(&atlas) > 0 && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(
            Arc::weak_count(&atlas),
            0,
            "the cancel handler frees the context once the callback ends"
        );
    }

    #[test]
    fn removing_many_tiles_during_one_frame_checks_the_retired_queue_once_each() {
        let Some(atlas) = create_atlas() else {
            return;
        };
        let small = Size {
            width: DevicePixels(8),
            height: DevicePixels(8),
        };
        let keys: Vec<_> = (0..600).map(|id| make_image_key(id + 100, 0)).collect();
        for key in &keys {
            insert_tile(&atlas, key.clone(), small);
        }
        let gpu_reads = atlas.gpu_reads();
        let in_flight = gpu_reads.begin();
        for key in &keys {
            atlas.remove(key);
        }
        let examined = atlas.state.lock().backend.retired_tiles_examined;
        assert_eq!(atlas.retired_tile_count(), keys.len());
        assert!(
            examined <= keys.len(),
            "{examined} retired-queue checks for {} removals",
            keys.len()
        );
        gpu_reads.finish(in_flight);
        atlas.reclaim_finished_tiles();
        assert_eq!(atlas.retired_tile_count(), 0);
    }

    #[test]
    fn an_abandoned_read_releases_its_hold_without_finishing_older_reads() {
        let Some(atlas) = create_atlas() else {
            return;
        };
        let gpu_reads = atlas.gpu_reads();
        let older = gpu_reads.begin();
        let abandoned = gpu_reads.read();
        let key = make_image_key(1, 0);
        insert_tile(
            &atlas,
            key.clone(),
            Size {
                width: DevicePixels(16),
                height: DevicePixels(16),
            },
        );
        atlas.remove(&key);
        assert_eq!(atlas.retired_tile_count(), 1);
        drop(abandoned);
        atlas.reclaim_finished_tiles();
        assert_eq!(
            atlas.retired_tile_count(),
            1,
            "the older frame may still read the tile"
        );
        gpu_reads.finish(older);
        atlas.reclaim_finished_tiles();
        assert_eq!(atlas.retired_tile_count(), 0);
        assert_eq!(gpu_reads.outstanding_reads(), 0);
    }

    #[test]
    fn test_remove_nonexistent_key_is_noop() {
        let Some(atlas) = create_atlas() else {
            return;
        };
        let key = make_image_key(999, 0);
        atlas.remove(&key);
    }

    #[test]
    fn oversized_requests_never_allocate_a_page() {
        let Some(atlas) = create_atlas() else { return };
        let mut state = atlas.state.lock();
        for (width, height) in [(16385, 1), (1, 16385)] {
            assert!(
                state
                    .backend
                    .allocate(
                        size(DevicePixels(width), DevicePixels(height)),
                        AtlasTextureKind::Polychrome,
                        MTLPixelFormat::BGRA8Unorm
                    )
                    .is_err()
            );
        }
        assert!(state.backend.polychrome_textures.textures.is_empty());
    }

    #[test]
    fn test_invalid_upload_does_not_allocate() {
        let Some(atlas) = create_atlas() else {
            return;
        };
        let mut state = atlas.state.lock();
        for (key, short_bytes, short_error) in [
            (
                AtlasKey::Svg(gpui::RenderSvgParams {
                    path: "invalid-upload".into(),
                    size: size(DevicePixels(1), DevicePixels(1)),
                }),
                &[][..],
                "atlas upload byte length is 0, expected at least 1",
            ),
            (
                make_image_key(1, 0),
                &[0][..],
                "atlas upload byte length is 1, expected at least 4",
            ),
        ] {
            for (width, height, bytes, expected_error) in [
                (1, 1, short_bytes, short_error),
                (0, 1, &[][..], "atlas dimensions must be positive"),
                (1, 0, &[][..], "atlas dimensions must be positive"),
                (i32::MIN, 1, &[][..], "atlas dimensions must be positive"),
                (1, i32::MIN, &[][..], "atlas dimensions must be positive"),
            ] {
                assert_eq!(
                    state
                        .backend
                        .insert_for_key(
                            &key,
                            size(DevicePixels(width), DevicePixels(height)),
                            bytes
                        )
                        .err()
                        .map(|error| error.to_string()),
                    Some(expected_error.to_owned())
                );
                for textures in [
                    &state.backend.monochrome_textures,
                    &state.backend.polychrome_textures,
                ] {
                    assert_eq!((textures.textures.len(), textures.free_list.len()), (0, 0));
                }
            }
        }
    }

    #[test]
    fn test_texture_upload_preserves_pixel_layout() -> Result<()> {
        let Some(atlas) = create_atlas() else {
            return Ok(());
        };
        let mut state = atlas.state.lock();
        for (kind, format, bytes_per_pixel) in [
            (AtlasTextureKind::Monochrome, MTLPixelFormat::A8Unorm, 1),
            (AtlasTextureKind::Polychrome, MTLPixelFormat::BGRA8Unorm, 4),
            (AtlasTextureKind::Polychrome, MTLPixelFormat::RGBA16Float, 8),
        ] {
            let half_float = format == MTLPixelFormat::RGBA16Float;
            let texture = state.backend.push_texture(
                size(DevicePixels(8), DevicePixels(8)),
                kind,
                format,
                false,
            )?;
            texture.upload(
                Point::default(),
                &AtlasUpload::new(
                    kind,
                    half_float,
                    size(DevicePixels(8), DevicePixels(8)),
                    &vec![0; 8 * 8 * bytes_per_pixel],
                )?,
            )?;
            let pixels = (1..=3 * 2 * bytes_per_pixel)
                .map(|value| value as u8)
                .collect::<Vec<_>>();
            texture.upload(
                point(DevicePixels(2), DevicePixels(3)),
                &AtlasUpload::new(
                    kind,
                    half_float,
                    size(DevicePixels(3), DevicePixels(2)),
                    &pixels,
                )?,
            )?;
            let mut actual = vec![0; 8 * 8 * bytes_per_pixel];
            unsafe {
                texture
                    .metal_texture
                    .getBytes_bytesPerRow_fromRegion_mipmapLevel(
                        NonNull::from(actual.as_mut_slice()).cast(),
                        8 * bytes_per_pixel,
                        MTLRegion {
                            origin: MTLOrigin { x: 0, y: 0, z: 0 },
                            size: MTLSize {
                                width: 8,
                                height: 8,
                                depth: 1,
                            },
                        },
                        0,
                    );
            }
            let mut expected = vec![0; actual.len()];
            for row in 0..2 {
                let start = ((row + 3) * 8 + 2) * bytes_per_pixel;
                let source = row * 3 * bytes_per_pixel;
                expected[start..start + 3 * bytes_per_pixel]
                    .copy_from_slice(&pixels[source..source + 3 * bytes_per_pixel]);
            }
            assert_eq!(actual, expected);
        }
        Ok(())
    }

    #[test]
    fn shared_upload_recovers_original_pixels_after_tile_reuse_and_atlas_drop() -> Result<()> {
        let Some(atlas) = create_atlas() else {
            return Ok(());
        };
        if !atlas.state.lock().backend.supports_shared_storage {
            return Ok(());
        }
        let upload = |image: &Arc<gpui::RenderImage>| -> Result<AtlasTile> {
            let key = AtlasKey::Image(gpui::RenderImageParams {
                image_id: image.id,
                frame_index: 0,
                half_float: image.is_half_float(),
            });
            image
                .clone()
                .with_gpu_upload(|_| {
                    atlas.get_or_insert_with(key, &mut || panic!("unexpected CPU read"))
                })?
                .context("image tile")
        };
        let image = Arc::new(gpui::RenderImage::new(vec![image::Frame::new(
            image::RgbaImage::from_pixel(256, 256, image::Rgba([17, 2, 48, 223])),
        )]));
        let tile = upload(&image)?;
        assert!(!image.has_cpu_pixels(0));
        assert_eq!(upload(&image)?, tile);
        assert!(!image.has_cpu_pixels(0));
        let image = Arc::try_unwrap(image)
            .ok()
            .context("atlas retained the owner")?;
        atlas.remove(&make_image_key(image.id.0, 0));
        assert!(image.has_cpu_pixels(0));
        let replacement = insert_tile(&atlas, make_image_key(usize::MAX, 0), image.size(0));
        assert_eq!(replacement.texture_id, tile.texture_id);
        assert_eq!(
            image.as_bytes(0).unwrap(),
            [17, 2, 48, 223].repeat(256 * 256)
        );
        let pixels = [0x3c00u16, 0x3800, 0x4000, 0x1c00].repeat(8);
        let half = Arc::new(gpui::RenderImage::from_rgba_half_floats(4, 2, &pixels)?);
        upload(&half)?;
        assert!(!half.has_cpu_pixels(0));
        drop(atlas);
        assert_eq!(
            half.as_bytes(0).unwrap(),
            pixels
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
        );
        Ok(())
    }

    #[test]
    fn half_float_images_get_their_own_rgba16_float_texture() {
        let Some(atlas) = create_atlas() else {
            return;
        };
        let tile_size = size(DevicePixels(4), DevicePixels(4));
        let eight_bit = insert_tile(&atlas, make_image_key(1, 0), tile_size);
        let pixels: Vec<u8> = (0..4 * 4 * 8).map(|value| value as u8).collect();
        let half = atlas
            .get_or_insert_with(make_half_float_image_key(2), &mut || {
                Ok(Some((tile_size, Cow::Owned(pixels.clone()))))
            })
            .expect("inserting a half-float tile")
            .expect("a half-float tile");
        let another_eight_bit = insert_tile(&atlas, make_image_key(3, 0), tile_size);
        assert_ne!(half.texture_id, eight_bit.texture_id);
        assert_eq!(another_eight_bit.texture_id, eight_bit.texture_id);
        let eight_bit_texture = atlas
            .metal_texture(eight_bit.texture_id)
            .expect("a texture");
        let half_texture = atlas.metal_texture(half.texture_id).expect("a texture");
        assert_eq!(eight_bit_texture.pixelFormat(), MTLPixelFormat::BGRA8Unorm);
        assert_eq!(half_texture.pixelFormat(), MTLPixelFormat::RGBA16Float);
        let mut actual = vec![0u8; pixels.len()];
        unsafe {
            half_texture.getBytes_bytesPerRow_fromRegion_mipmapLevel(
                NonNull::from(actual.as_mut_slice()).cast(),
                4 * 8,
                MTLRegion {
                    origin: MTLOrigin {
                        x: half.bounds.origin.x.0 as usize,
                        y: half.bounds.origin.y.0 as usize,
                        z: 0,
                    },
                    size: MTLSize {
                        width: 4,
                        height: 4,
                        depth: 1,
                    },
                },
                0,
            );
        }
        assert_eq!(actual, pixels);
    }

    #[test]
    fn an_eight_bit_image_with_trailing_bytes_stays_eight_bit() {
        let Some(atlas) = create_atlas() else {
            return;
        };
        let tile_size = size(DevicePixels(1), DevicePixels(1));
        let bgra_with_trailing_bytes = [0u8, 0, 255, 255, 0, 0, 0, 0];
        let tile = atlas
            .get_or_insert_with(make_image_key(4, 0), &mut || {
                Ok(Some((tile_size, Cow::Borrowed(&bgra_with_trailing_bytes))))
            })
            .expect("inserting an eight-bit tile")
            .expect("an eight-bit tile");
        let texture = atlas.metal_texture(tile.texture_id).expect("a texture");
        assert_eq!(texture.pixelFormat(), MTLPixelFormat::BGRA8Unorm);
    }

    #[test]
    fn trim_reclaims_retired_tiles_and_compacts_empty_slots_without_evicting_live_tiles() {
        let Some(atlas) = create_atlas() else {
            return;
        };
        let tile_size = size(DevicePixels(4), DevicePixels(4));
        let pixels = vec![255u8; 4 * 4 * 4];
        let live_key = make_image_key(9001, 0);
        let dead_key = make_image_key(9002, 0);
        let live_tile = atlas
            .get_or_insert_with(live_key.clone(), &mut || {
                Ok(Some((tile_size, Cow::Borrowed(&pixels))))
            })
            .expect("live insert")
            .expect("live tile");
        let _dead_tile = atlas
            .get_or_insert_with(dead_key.clone(), &mut || {
                Ok(Some((tile_size, Cow::Borrowed(&pixels))))
            })
            .expect("dead insert")
            .expect("dead tile");
        let read = atlas.gpu_reads().read();
        atlas.remove(&dead_key);
        drop(read);
        let reclaimed = atlas.trim();
        assert!(reclaimed >= 1);
        let still_live = atlas
            .get_or_insert_with(live_key, &mut || panic!("live tile was evicted"))
            .expect("live lookup")
            .expect("live tile present");
        assert_eq!(still_live.tile_id, live_tile.tile_id);
        assert_eq!(still_live.texture_id, live_tile.texture_id);
    }

    fn create_atlas() -> Option<MetalAtlas> {
        let device = MTLCreateSystemDefaultDevice()?;
        let supports_shared_storage =
            cfg!(target_os = "ios") || device.supportsFamily(MTLGPUFamily::Apple1);
        Some(MetalAtlas::new(device, supports_shared_storage))
    }

    fn make_image_key(image_id: usize, frame_index: usize) -> AtlasKey {
        AtlasKey::Image(gpui::RenderImageParams {
            image_id: gpui::ImageId(image_id),
            frame_index,
            half_float: false,
        })
    }

    fn make_half_float_image_key(image_id: usize) -> AtlasKey {
        AtlasKey::Image(gpui::RenderImageParams {
            image_id: gpui::ImageId(image_id),
            frame_index: 0,
            half_float: true,
        })
    }

    fn insert_tile(atlas: &MetalAtlas, key: AtlasKey, size: Size<DevicePixels>) -> AtlasTile {
        atlas
            .get_or_insert_with(key, &mut || {
                let byte_count = (size.width.0 as usize) * (size.height.0 as usize) * 4;
                Ok(Some((size, Cow::Owned(vec![0u8; byte_count]))))
            })
            .expect("inserting atlas tile")
            .expect("retrieving inserted atlas tile")
    }
}
