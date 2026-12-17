//! Dynamic texture support for the Metal renderer.
//!
//! The core's [`gpui::DynamicTexturePlatform`] contract arrives here with
//! tightly packed BGRA8 rows. Each texture is its own `MTLTexture` — outside
//! the sprite atlas — so an in-place sub-region upload can never disturb the
//! glyphs and icons sharing an atlas texture, and the renderer resolves a
//! dynamic texture id through [`metal_texture`] before it consults the atlas.
//!
//! Updates never overwrite a texture on the CPU: [`update_texture`] stages
//! the rows in a buffer, and [`encode_uploads`] copies them into the texture
//! with a blit on the sampling frame's own command buffer. Encoders on a
//! command buffer run in order, and command buffers on one queue run in the
//! order committed, so a frame never samples a region an in-flight
//! predecessor is still overwriting.

use std::{
    collections::HashMap,
    ffi::c_void,
    ptr::NonNull,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::{Context as _, Result};
use block2::RcBlock;
use gpui::{
    Bounds, DevicePixels, DynamicTextureId, DynamicTexturePlatform, Size,
    set_dynamic_texture_platform,
};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::NSRange;
use objc2_metal::{
    MTLBlitCommandEncoder, MTLBlitOption, MTLBuffer, MTLCommandBuffer, MTLCommandEncoder,
    MTLCommandQueue, MTLDevice, MTLOrigin, MTLPixelFormat, MTLRegion, MTLResourceOptions, MTLSize,
    MTLStorageMode, MTLTexture, MTLTextureDescriptor, MTLTextureUsage,
};
use parking_lot::{Mutex, RwLock};

/// The Metal objects kept alive for the life of the process.
type Device = Retained<ProtocolObject<dyn MTLDevice>>;
type CommandQueue = Retained<ProtocolObject<dyn MTLCommandQueue>>;
type Texture = Retained<ProtocolObject<dyn MTLTexture>>;
type Buffer = Retained<ProtocolObject<dyn MTLBuffer>>;

const STAGING_CHUNK: usize = 256 * 1024;
const MAX_POOLED_CHUNKS: usize = 4;
const MAX_COMMAND_BUFFERS: usize = 64;

static METAL_TEXTURES: RwLock<Option<Arc<MetalDynamicTextures>>> = RwLock::new(None);
static METAL_TEXTURES_INITIALIZED: AtomicBool = AtomicBool::new(false);
static HAS_PENDING_UPLOADS: AtomicBool = AtomicBool::new(false);
static HAS_DYNAMIC_TEXTURES: AtomicBool = AtomicBool::new(false);

#[inline(always)]
pub(crate) fn has_textures() -> bool {
    HAS_DYNAMIC_TEXTURES.load(Ordering::Acquire)
}

#[inline(always)]
pub(crate) fn has_pending_uploads() -> bool {
    HAS_PENDING_UPLOADS.load(Ordering::Acquire)
}

pub(crate) fn init(device: Device, supports_shared_storage: bool) {
    if METAL_TEXTURES_INITIALIZED.load(Ordering::Acquire) {
        return;
    }
    let mut textures = METAL_TEXTURES.write();
    if textures.is_none() {
        *textures = Some(Arc::new(MetalDynamicTextures {
            device,
            supports_shared_storage,
            textures: Mutex::new(HashMap::new()),
            pending_uploads: Mutex::new(Vec::new()),
            staging: Mutex::new(Vec::new()),
        }));
        set_dynamic_texture_platform(textures.as_ref().unwrap().clone());
        METAL_TEXTURES_INITIALIZED.store(true, Ordering::Release);
    }
}

pub(crate) fn command_queue(device: &ProtocolObject<dyn MTLDevice>) -> Result<CommandQueue> {
    static SHARED_QUEUE: RwLock<Option<(u64, CommandQueue)>> = RwLock::new(None);
    let registry_id = device.registryID();
    if let Some((installed_for, queue)) = SHARED_QUEUE.read().as_ref()
        && *installed_for == registry_id
    {
        return Ok(queue.clone());
    }
    let mut shared = SHARED_QUEUE.write();
    if let Some((installed_for, queue)) = shared.as_ref()
        && *installed_for == registry_id
    {
        return Ok(queue.clone());
    }
    let queue = device
        .newCommandQueueWithMaxCommandBufferCount(MAX_COMMAND_BUFFERS)
        .or_else(|| device.newCommandQueue())
        .context("creating command queue")?;
    *shared = Some((registry_id, queue.clone()));
    Ok(queue)
}

pub(crate) fn metal_texture_with_size(
    device: &ProtocolObject<dyn MTLDevice>,
    id: gpui::AtlasTextureId,
) -> Option<(Texture, Size<DevicePixels>)> {
    let dynamic_id = DynamicTextureId::from_atlas_texture_id(id)?;
    let textures = METAL_TEXTURES.read().clone()?;
    if textures.device.registryID() != device.registryID() {
        return None;
    }
    textures
        .textures
        .lock()
        .get(&dynamic_id)
        .map(|(texture, size)| (texture.clone(), *size))
}

pub(crate) struct EncodedUploads {
    textures: Arc<MetalDynamicTextures>,
    pending: Vec<PendingUpload>,
}

impl EncodedUploads {
    pub(crate) fn commit(mut self, command_buffer: &ProtocolObject<dyn MTLCommandBuffer>) {
        let pending = std::mem::take(&mut self.pending);
        let mut chunks = Vec::<Buffer>::new();
        for upload in pending {
            if chunks.len() < MAX_POOLED_CHUNKS
                && upload.buffer.length() == STAGING_CHUNK
                && chunks
                    .last()
                    .is_none_or(|last| !std::ptr::eq(&**last, &*upload.buffer))
            {
                chunks.push(upload.buffer);
            }
        }
        if !chunks.is_empty() {
            let textures = self.textures.clone();
            let chunks = std::cell::Cell::new(chunks);
            let completed =
                RcBlock::new(move |_: NonNull<ProtocolObject<dyn MTLCommandBuffer>>| {
                    let mut pool = textures.staging.lock();
                    let remaining = MAX_POOLED_CHUNKS - pool.len();
                    pool.extend(chunks.take().into_iter().take(remaining));
                });
            unsafe { command_buffer.addCompletedHandler(RcBlock::as_ptr(&completed)) };
        }
    }
}

impl Drop for EncodedUploads {
    fn drop(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let mut locked = self.textures.pending_uploads.lock();
        let newer = std::mem::take(&mut *locked);
        locked.extend(self.pending.drain(..));
        locked.extend(newer);
        HAS_PENDING_UPLOADS.store(true, Ordering::Release);
    }
}

pub(crate) fn encode_uploads(
    command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
) -> Option<EncodedUploads> {
    if !HAS_PENDING_UPLOADS.load(Ordering::Acquire) {
        return None;
    }
    let textures = METAL_TEXTURES.read().clone()?;
    encode_pending(textures, command_buffer)
}

fn encode_pending(
    textures: Arc<MetalDynamicTextures>,
    command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
) -> Option<EncodedUploads> {
    {
        let pending = textures.pending_uploads.lock();
        if pending.is_empty() {
            HAS_PENDING_UPLOADS.store(false, Ordering::Release);
            return None;
        }
    }
    let encoder = command_buffer.blitCommandEncoder()?;
    let pending = {
        let mut locked = textures.pending_uploads.lock();
        HAS_PENDING_UPLOADS.store(false, Ordering::Release);
        std::mem::take(&mut *locked)
    };
    if pending.is_empty() {
        encoder.endEncoding();
        return None;
    }
    for upload in &pending {
        let Some((texture, _)) = textures.textures.lock().get(&upload.id).cloned() else {
            continue;
        };
        unsafe {
            encoder.copyFromBuffer_sourceOffset_sourceBytesPerRow_sourceBytesPerImage_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin_options(
                &upload.buffer,
                upload.offset,
                upload.bytes_per_row,
                0,
                MTLSize {
                    width: upload.region.size.width,
                    height: upload.region.size.height,
                    depth: 1,
                },
                &texture,
                0,
                0,
                MTLOrigin {
                    x: upload.region.origin.x,
                    y: upload.region.origin.y,
                    z: 0,
                },
                MTLBlitOption::None,
            );
        }
    }
    encoder.endEncoding();
    Some(EncodedUploads { textures, pending })
}

struct MetalDynamicTextures {
    device: Device,
    supports_shared_storage: bool,
    textures: Mutex<HashMap<DynamicTextureId, (Texture, Size<DevicePixels>)>>,
    /// Updates staged by [`update_texture`], copied into their textures by
    /// the frame that samples them (see [`encode_uploads`]). Bounded per
    /// texture by bytes; see the budget in [`update_texture`].
    pending_uploads: Mutex<Vec<PendingUpload>>,
    staging: Mutex<Vec<Buffer>>,
}

// SAFETY: every field that mutates is behind a parking_lot mutex, and the
// Metal handles on the other side (device, queue, textures, buffers) are
// documented as thread-safe to use from any thread; sharing them through the
// core's platform slot therefore adds no race the mutexes do not cover.
unsafe impl Send for MetalDynamicTextures {}
unsafe impl Sync for MetalDynamicTextures {}

/// One staged update: tightly packed rows for a region of a texture, in a
/// buffer the CPU wrote and a frame's blit copies from.
struct PendingUpload {
    id: DynamicTextureId,
    buffer: Buffer,
    offset: usize,
    length: usize,
    bytes_per_row: usize,
    region: MTLRegion,
}

/// A region in device pixels, for the blit paths.
fn region(origin: (i32, i32), width: i32, height: i32) -> MTLRegion {
    MTLRegion {
        origin: MTLOrigin {
            x: origin.0 as usize,
            y: origin.1 as usize,
            z: 0,
        },
        size: MTLSize {
            width: width as usize,
            height: height as usize,
            depth: 1,
        },
    }
}

impl MetalDynamicTextures {
    fn staging_buffer(
        &self,
        last: Option<&PendingUpload>,
        length: usize,
    ) -> Result<(Buffer, usize)> {
        if let Some(last) = last {
            let offset = (last.offset + last.length).next_multiple_of(256);
            if offset + length <= last.buffer.length() {
                return Ok((last.buffer.clone(), offset));
            }
        }
        if length <= STAGING_CHUNK
            && let Some(buffer) = self.staging.lock().pop()
        {
            return Ok((buffer, 0));
        }
        let options = if self.supports_shared_storage {
            MTLResourceOptions::StorageModeShared | MTLResourceOptions::CPUCacheModeWriteCombined
        } else {
            MTLResourceOptions::StorageModeManaged
        };
        self.device
            .newBufferWithLength_options(length.max(STAGING_CHUNK), options)
            .map(|buffer| (buffer, 0))
            .with_context(|| format!("staging a {length} byte dynamic texture update"))
    }

    /// A standalone BGRA8 texture, shared storage when the device allows it.
    fn new_texture(&self, size: Size<DevicePixels>) -> Option<Texture> {
        let descriptor = MTLTextureDescriptor::new();
        // SAFETY: every caller refuses non-positive dimensions first, so both
        // properties name a real texture size.
        unsafe {
            descriptor.setWidth(size.width.0 as usize);
            descriptor.setHeight(size.height.0 as usize);
        }
        descriptor.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        // A blit copy into the texture writes it on the GPU, which needs the
        // write usage alongside the shader reads the draw path performs.
        descriptor.setUsage(MTLTextureUsage::ShaderRead | MTLTextureUsage::ShaderWrite);
        descriptor.setStorageMode(if self.supports_shared_storage {
            MTLStorageMode::Shared
        } else {
            MTLStorageMode::Managed
        });
        self.device.newTextureWithDescriptor(&descriptor)
    }
}

impl DynamicTexturePlatform for MetalDynamicTextures {
    fn create_texture(
        &self,
        id: DynamicTextureId,
        size: Size<DevicePixels>,
        bytes: &[u8],
    ) -> Result<()> {
        let expected = size.width.0 as usize * size.height.0 as usize * 4;
        anyhow::ensure!(
            bytes.len() == expected,
            "dynamic texture payload does not match its dimensions"
        );

        // `newTextureWithDescriptor:` answers nil when the device cannot back
        // the descriptor — a texture past its size limit, or a storage mode it
        // does not support. Refuse here instead of storing nothing under this
        // id, which would draw empty sprites with no error anywhere.
        let texture = self.new_texture(size).with_context(|| {
            format!(
                "the device could not allocate a {}x{} dynamic texture",
                size.width.0, size.height.0
            )
        })?;

        // The initial upload happens before any frame can reference the
        // texture's never-reused id, so no in-flight frame samples it.
        // SAFETY: `bytes` holds exactly one tightly packed frame for this
        // texture, and the region covers all of it.
        unsafe {
            texture.replaceRegion_mipmapLevel_withBytes_bytesPerRow(
                region((0, 0), size.width.0, size.height.0),
                0,
                NonNull::new_unchecked(bytes.as_ptr() as *mut c_void),
                size.width.0 as usize * 4,
            );
        }
        self.textures.lock().insert(id, (texture, size));
        HAS_DYNAMIC_TEXTURES.store(true, Ordering::Release);
        Ok(())
    }

    fn update_texture(
        &self,
        id: DynamicTextureId,
        bounds: Bounds<DevicePixels>,
        bytes: &[u8],
    ) -> Result<()> {
        let entry = self
            .textures
            .lock()
            .get(&id)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("unknown dynamic texture {id:?}"))?;
        let (_, texture_size) = entry;

        // The core validates the region against the created size; re-check
        // the region against this texture so a stale id cannot write past it.
        anyhow::ensure!(
            bounds.origin.x.0 + bounds.size.width.0 <= texture_size.width.0
                && bounds.origin.y.0 + bounds.size.height.0 <= texture_size.height.0,
            "dynamic texture update is outside the texture"
        );

        // Bound the staging queue per texture by bytes, not by update
        // count: a producer that splits a frame into many small dirty
        // regions pushes a legitimate same-tick burst, which a fixed
        // count would truncate. What needs bounding is a stream into a
        // window that stopped drawing, where nothing drains the queue.
        // At the budget's edge the update reports failure instead of
        // dropping an older staged region: the caller learns the pixels
        // have not reached the GPU, and the core does not advance the
        // texture's version, so no cached tile re-renders against
        // contents it will not get.
        const MAX_STAGED_FULL_FRAMES: usize = 4;
        let frame_bytes = texture_size.width.0 as usize * texture_size.height.0 as usize * 4;
        let mut pending = self.pending_uploads.lock();
        let staged_bytes = pending
            .iter()
            .filter(|upload| upload.id == id)
            .map(|upload| upload.length)
            .sum::<usize>();
        anyhow::ensure!(
            staged_bytes + bytes.len() <= frame_bytes.saturating_mul(MAX_STAGED_FULL_FRAMES),
            "dynamic texture {id:?}'s staging queue is full; draw the window to drain it"
        );
        let (buffer, offset) = self.staging_buffer(pending.last(), bytes.len())?;
        unsafe {
            std::ptr::copy_nonoverlapping(
                bytes.as_ptr(),
                buffer.contents().as_ptr().cast::<u8>().add(offset),
                bytes.len(),
            );
        }
        if !self.supports_shared_storage {
            buffer.didModifyRange(NSRange {
                location: offset,
                length: bytes.len(),
            });
        }
        pending.push(PendingUpload {
            id,
            buffer,
            offset,
            length: bytes.len(),
            bytes_per_row: bounds.size.width.0 as usize * 4,
            region: region(
                (bounds.origin.x.0, bounds.origin.y.0),
                bounds.size.width.0,
                bounds.size.height.0,
            ),
        });
        HAS_PENDING_UPLOADS.store(true, Ordering::Release);
        Ok(())
    }

    fn remove_texture(&self, id: DynamicTextureId) {
        self.textures.lock().remove(&id);
        let mut pending = self.pending_uploads.lock();
        pending.retain(|upload| upload.id != id);
        if pending.is_empty() {
            HAS_PENDING_UPLOADS.store(false, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MetalDynamicTextures, PendingUpload};
    use gpui::{
        AtlasTextureId, AtlasTextureKind, Bounds, DevicePixels, DynamicTextureId,
        DynamicTexturePlatform, Size, point,
    };
    use objc2_metal::{MTLBuffer, MTLCreateSystemDefaultDevice};
    use parking_lot::Mutex;
    use std::collections::HashMap;

    /// A texture id for tests, named through the public mapping: an atlas
    /// texture id inside the reserved range maps back to the texture of the
    /// same offset. `BASE` mirrors the core's reserved range base, which is
    /// private to the `fast` module.
    fn test_id(offset: u32) -> DynamicTextureId {
        const BASE: u32 = 0xE000_0000;
        DynamicTextureId::from_atlas_texture_id(AtlasTextureId {
            index: BASE + offset,
            kind: AtlasTextureKind::Polychrome,
        })
        .expect("the reserved dynamic range maps to texture ids")
    }

    /// A backend over the host's Metal device, in managed storage so the
    /// textures allocate on every Mac the tests can run on. Staging is
    /// pure CPU work, so these tests exercise it without a GPU frame.
    fn managed_backend() -> Option<MetalDynamicTextures> {
        let device = MTLCreateSystemDefaultDevice()?;
        Some(MetalDynamicTextures {
            device,
            supports_shared_storage: false,
            textures: Mutex::new(HashMap::new()),
            pending_uploads: Mutex::new(Vec::new()),
            staging: Mutex::new(Vec::new()),
        })
    }

    fn size_of(width: i32, height: i32) -> Size<DevicePixels> {
        Size {
            width: DevicePixels(width),
            height: DevicePixels(height),
        }
    }

    fn bounds_at(origin: (i32, i32), width: i32, height: i32) -> Bounds<DevicePixels> {
        Bounds {
            origin: point(DevicePixels(origin.0), DevicePixels(origin.1)),
            size: size_of(width, height),
        }
    }

    /// Distinct bytes per pixel, so a staged region is recognisable.
    fn packed_bytes(width: i32, height: i32, seed: u8) -> Vec<u8> {
        (0..width * height * 4)
            .map(|i| seed.wrapping_add(i as u8))
            .collect()
    }

    fn staged_bytes(upload: &PendingUpload) -> Vec<u8> {
        let length = upload.length;
        // SAFETY: the buffer holds the packed rows the upload staged.
        unsafe {
            std::slice::from_raw_parts(
                upload
                    .buffer
                    .contents()
                    .as_ptr()
                    .cast::<u8>()
                    .add(upload.offset),
                length,
            )
        }
        .to_vec()
    }

    #[test]
    fn stages_more_than_four_disjoint_updates_without_loss() {
        let Some(backend) = managed_backend() else {
            return;
        };
        let id = test_id(1);
        backend
            .create_texture(id, size_of(32, 32), &packed_bytes(32, 32, 0))
            .expect("created");

        // Six disjoint 2x2 updates — one past the per-texture count a count
        // cap would have kept, all distinct in place and content.
        let mut expected = Vec::new();
        for i in 0..6u32 {
            let bounds = bounds_at(((i % 3) as i32 * 4, (i / 3) as i32 * 4), 2, 2);
            let bytes = packed_bytes(2, 2, (i + 1) as u8);
            backend
                .update_texture(id, bounds, &bytes)
                .expect("every disjoint update is staged");
            expected.push((bounds, bytes));
        }

        let pending = backend.pending_uploads.lock();
        assert_eq!(
            pending.len(),
            expected.len(),
            "every disjoint update stays staged"
        );
        for (upload, (bounds, bytes)) in pending.iter().zip(&expected) {
            assert!(std::ptr::eq(&*pending[0].buffer, &*upload.buffer));
            assert_eq!(upload.id, id);
            assert_eq!(upload.region.origin.x, bounds.origin.x.0 as usize);
            assert_eq!(upload.region.origin.y, bounds.origin.y.0 as usize);
            assert_eq!(upload.region.size.width, bounds.size.width.0 as usize);
            assert_eq!(upload.region.size.height, bounds.size.height.0 as usize);
            assert_eq!(&staged_bytes(upload)[..bytes.len()], bytes);
        }
    }

    #[test]
    fn staging_chunks_return_only_after_the_blit_finishes() -> anyhow::Result<()> {
        use objc2_metal::{MTLCommandBuffer as _, MTLCommandQueue as _};
        use std::sync::Arc;

        let Some(backend) = managed_backend() else {
            return Ok(());
        };
        let backend = Arc::new(backend);
        let id = test_id(3);
        backend.create_texture(id, size_of(16, 16), &packed_bytes(16, 16, 0))?;
        let update = |x, seed| {
            backend.update_texture(id, bounds_at((x, 0), 2, 2), &packed_bytes(2, 2, seed))
        };
        update(0, 1)?;
        update(2, 2)?;
        let buffer = backend.pending_uploads.lock()[0].buffer.clone();
        let queue = super::command_queue(&backend.device)?;
        let frame = queue.commandBuffer().expect("command buffer");
        super::encode_pending(backend.clone(), &frame)
            .expect("encoded uploads")
            .commit(&frame);
        let empty_before_commit = backend.staging.lock().is_empty();
        frame.commit();
        crate::metal_renderer::wait_until_rendered(&frame)?;
        assert!(empty_before_commit);
        assert_eq!(backend.staging.lock().len(), 1);
        update(4, 3)?;
        assert!(std::ptr::eq(
            &*buffer,
            &*backend.pending_uploads.lock()[0].buffer
        ));
        Ok(())
    }

    #[test]
    fn refuses_updates_past_the_staging_budget() {
        let Some(backend) = managed_backend() else {
            return;
        };
        let id = test_id(2);
        // A 16x16 texture stages 1024 bytes per full frame; four fit.
        backend
            .create_texture(id, size_of(16, 16), &packed_bytes(16, 16, 0))
            .expect("created");

        let frame = packed_bytes(16, 16, 1);
        for _ in 0..4 {
            backend
                .update_texture(id, bounds_at((0, 0), 16, 16), &frame)
                .expect("four full frames fit the budget");
        }
        assert!(
            backend
                .update_texture(id, bounds_at((0, 0), 16, 16), &frame)
                .is_err()
        );
        assert_eq!(
            backend.pending_uploads.lock().len(),
            4,
            "the refusal leaves the staged updates untouched"
        );

        backend.remove_texture(id);
        assert!(
            backend.pending_uploads.lock().is_empty(),
            "removing the texture drops its staged updates"
        );
    }

    #[test]
    fn abandoned_upload_batch_restores_ahead_of_newer_updates() -> anyhow::Result<()> {
        use objc2_metal::MTLCommandQueue as _;
        use std::sync::Arc;

        let Some(backend) = managed_backend() else {
            return Ok(());
        };
        let backend = Arc::new(backend);
        let id = test_id(3);
        backend.create_texture(id, size_of(8, 8), &packed_bytes(8, 8, 0))?;
        backend.update_texture(id, bounds_at((0, 0), 2, 2), &packed_bytes(2, 2, 1))?;
        let queue = super::command_queue(&backend.device)?;
        let frame = queue.commandBuffer().expect("command buffer");
        let batch = super::encode_pending(backend.clone(), &frame).expect("encoded uploads");
        backend.update_texture(id, bounds_at((2, 0), 2, 2), &packed_bytes(2, 2, 2))?;
        drop(batch);
        assert!(super::has_pending_uploads());
        let origins: Vec<_> = backend
            .pending_uploads
            .lock()
            .iter()
            .map(|upload| upload.region.origin.x)
            .collect();
        assert_eq!(origins, vec![0, 2]);
        assert!(backend.staging.lock().is_empty());
        Ok(())
    }
}
