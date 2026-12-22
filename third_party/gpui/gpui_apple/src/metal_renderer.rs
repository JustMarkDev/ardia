#[path = "fast/frame.rs"]
mod fast_frame;
use crate::drawable::Drawable;
use crate::metal_atlas::{AtlasReclaimer, MetalAtlas};
use fast_frame::EncoderState;

mod frame_tap;
mod pipeline_archive;
#[allow(unexpected_cfgs)]
mod transaction_wait;
mod uber;

use transaction_wait::HandoffState;
pub use transaction_wait::{DrawableLease, DrawablesInUse, is_standard_refresh_interval};

#[cfg(test)]
thread_local! {
    pub(crate) static UBER_DRAWS: Cell<usize> = const { Cell::new(0) };
}

thread_local! {
    static THREAD_PIPELINE_BUILDS: Cell<u64> = const { Cell::new(0) };
}
use anyhow::{Context as _, Result};
use block2::RcBlock;
use gpui::{
    Bounds, ContentMask, Corners, DevicePixels, PaintSurface, PaintedPath, PrimitiveBatch,
    ScaledPixels, Scene, SceneBatch, Size, point, size,
};
#[cfg(any(test, feature = "bench-support", feature = "test-support"))]
use image::{Rgba32FImage, RgbaImage};
use objc2::{Message, rc::Retained, runtime::ProtocolObject};
use objc2_core_foundation::{CFRetained, CFString, CGSize};
use objc2_core_graphics::{
    CGColorSpace, kCGColorSpaceDisplayP3, kCGColorSpaceExtendedDisplayP3, kCGColorSpaceExtendedSRGB,
};
use objc2_core_video::{
    CVMetalTexture, CVMetalTextureCache, CVMetalTextureGetTexture, CVPixelBufferGetHeightOfPlane,
    CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidthOfPlane,
    kCVPixelFormatType_420YpCbCr8BiPlanarFullRange, kCVReturnSuccess,
};
use objc2_foundation::{NSRange, NSString};
#[cfg(all(target_os = "macos", not(target_arch = "aarch64")))]
use objc2_metal::MTLCopyAllDevices;
use objc2_metal::{
    MTLBlendFactor, MTLBlendOperation, MTLBuffer, MTLClearColor, MTLCommandBuffer,
    MTLCommandBufferStatus, MTLCommandEncoder, MTLCommandQueue, MTLCreateSystemDefaultDevice,
    MTLDevice, MTLDrawable, MTLGPUFamily, MTLLibrary, MTLLoadAction, MTLPixelFormat,
    MTLPrimitiveType, MTLRenderCommandEncoder, MTLRenderPassColorAttachmentDescriptor,
    MTLRenderPassDescriptor, MTLRenderPipelineDescriptor, MTLRenderPipelineState,
    MTLResourceOptions, MTLStorageMode, MTLStoreAction, MTLTexture, MTLTextureDescriptor,
    MTLTextureUsage, MTLViewport,
};
#[cfg(any(test, feature = "bench-support", feature = "test-support"))]
use objc2_metal::{MTLBlitCommandEncoder, MTLOrigin, MTLRegion, MTLSize};
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer, CATransaction};
use parking_lot::{Condvar, Mutex};
use smallvec::SmallVec;

use std::{
    cell::Cell,
    collections::VecDeque,
    mem,
    mem::MaybeUninit,
    ops::Range,
    ptr,
    rc::Rc,
    slice,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

#[cfg(not(feature = "runtime_shaders"))]
const SHADERS_METALLIB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shaders.metallib"));
#[cfg(feature = "runtime_shaders")]
const SHADERS_SOURCE_FILE: &str = include_str!(concat!(env!("OUT_DIR"), "/stitched_shaders.metal"));

#[cfg(not(feature = "runtime_shaders"))]
fn shader_source() -> &'static [u8] {
    SHADERS_METALLIB
}

#[cfg(feature = "runtime_shaders")]
fn shader_source() -> &'static [u8] {
    SHADERS_SOURCE_FILE.as_bytes()
}

const INSTANCE_BUFFER_ALIGNMENT: usize = 256;
const MAX_INSTANCE_BUFFER_SIZE: usize = 256 * 1024 * 1024;
const GROUP_TEXTURE_STEP: usize = 64;
const RING_SLOTS: usize = 256;
const INITIAL_RING_SIZE: usize = 256 * 1024;
const PREWARM_COMMAND_BUFFERS: usize = 4;

const _: () = {
    assert!(RING_SLOTS <= 256);
    assert!(RING_SLOTS.is_power_of_two());
    assert!(RING_SLOTS.is_multiple_of(64));
};

#[derive(Clone, Copy, Default)]
pub(super) struct AtlasCaps {
    pub(super) can_draw_mono: bool,
    pub(super) can_draw_poly_atlas: bool,
}

pub type Context = Arc<Mutex<InstanceBufferPool>>;
pub type Renderer = MetalRenderer;

pub fn new_renderer(
    context: self::Context,
    transparent: bool,
    use_display_p3: bool,
    deep_color: bool,
) -> Result<Renderer> {
    MetalRenderer::new_with_deep_color(context, transparent, use_display_p3, deep_color)
}

#[allow(missing_docs)]
pub fn drawable_pixel_format(deep_color: bool) -> MTLPixelFormat {
    if deep_color {
        MTLPixelFormat::RGBA16Float
    } else {
        MTLPixelFormat::BGRA8Unorm
    }
}

fn layer_color_space_name(use_display_p3: bool, deep_color: bool) -> Option<&'static CFString> {
    unsafe {
        match (use_display_p3, deep_color) {
            (false, false) => None,
            (true, false) => Some(kCGColorSpaceDisplayP3),
            (false, true) => Some(kCGColorSpaceExtendedSRGB),
            (true, true) => Some(kCGColorSpaceExtendedDisplayP3),
        }
    }
}

#[allow(missing_docs)]
pub fn drawable_bytes_per_pixel(format: MTLPixelFormat) -> Result<usize> {
    drawable_layout(format).map(|(bytes, _)| bytes)
}

fn drawable_layout(format: MTLPixelFormat) -> Result<(usize, u32)> {
    use objc2_core_video::{kCVPixelFormatType_32BGRA, kCVPixelFormatType_64RGBAHalf};
    match format {
        MTLPixelFormat::BGRA8Unorm => Ok((4, kCVPixelFormatType_32BGRA)),
        MTLPixelFormat::RGBA16Float => Ok((8, kCVPixelFormatType_64RGBAHalf)),
        other => anyhow::bail!("unsupported drawable pixel format {other:?}"),
    }
}

#[allow(missing_docs)]
pub fn drawable_pixels_to_rgba8(format: MTLPixelFormat, bytes: &[u8]) -> Result<Vec<u8>> {
    match format {
        MTLPixelFormat::BGRA8Unorm => Ok(bytes
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|&[blue, green, red, alpha]| [red, green, blue, alpha])
            .collect()),
        MTLPixelFormat::RGBA16Float => Ok(half_floats(bytes)
            .map(|value| (value.clamp(0., 1.) * 255.).round() as u8)
            .collect()),
        other => anyhow::bail!("unsupported drawable pixel format {other:?}"),
    }
}

#[allow(missing_docs)]
pub fn drawable_pixels_to_rgba_f32(format: MTLPixelFormat, bytes: &[u8]) -> Result<Vec<f32>> {
    match format {
        MTLPixelFormat::BGRA8Unorm => Ok(bytes
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|&[blue, green, red, alpha]| [red, green, blue, alpha])
            .map(|value| f32::from(value) / 255.)
            .collect()),
        MTLPixelFormat::RGBA16Float => Ok(half_floats(bytes).collect()),
        other => anyhow::bail!("unsupported drawable pixel format {other:?}"),
    }
}

fn half_floats(bytes: &[u8]) -> impl Iterator<Item = f32> + '_ {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| half_to_f32(u16::from_le_bytes(pair)))
}

fn half_to_f32(bits: u16) -> f32 {
    let sign = if bits & 0x8000 == 0 { 1. } else { -1. };
    let exponent = i32::from((bits >> 10) & 0x1f);
    let fraction = f32::from(bits & 0x3ff);
    sign * match exponent {
        0 => fraction * 2f32.powi(-24),
        31 if fraction == 0. => f32::INFINITY,
        31 => f32::NAN,
        _ => (1. + fraction / 1024.) * 2f32.powi(exponent - 15),
    }
}

pub fn new_overlay_renderer(context: self::Context, base: &Renderer) -> Result<Renderer> {
    crate::fast::composition::new_overlay_renderer(context, base)
}

pub struct InstanceBufferPool {
    buffer_size: usize,
    buffers: Vec<InstanceBuffer>,
    idle: bool,
    users: Vec<std::sync::Weak<AtomicBool>>,
    small_frames: u8,
}

#[cfg(test)]
const MAX_POOLED_INSTANCE_BUFFERS: usize = 4;
const DEFAULT_INSTANCE_BUFFER_SIZE: usize = 256 * 1024;

impl Default for InstanceBufferPool {
    fn default() -> Self {
        Self {
            buffer_size: DEFAULT_INSTANCE_BUFFER_SIZE,
            buffers: Vec::new(),
            idle: false,
            users: Vec::new(),
            small_frames: 0,
        }
    }
}

#[allow(missing_docs)]
#[derive(Debug)]
pub struct InstanceBufferPoolUser {
    idle: Arc<AtomicBool>,
    pool: std::sync::Weak<Mutex<InstanceBufferPool>>,
}

impl InstanceBufferPoolUser {
    #[allow(missing_docs)]
    pub fn set_idle(&self, idle: bool) {
        self.idle.store(idle, Ordering::Release);
    }
}

impl Drop for InstanceBufferPoolUser {
    fn drop(&mut self) {
        self.idle.store(true, Ordering::Release);
        if let Some(pool) = self.pool.upgrade() {
            pool.lock().shrink_if_every_user_idle();
        }
    }
}

#[allow(dead_code)]
pub(crate) struct InstanceBuffer {
    metal_buffer: Retained<ProtocolObject<dyn MTLBuffer>>,
    size: usize,
}

// SAFETY: Each buffer has one CPU writer and returns to the mutex-protected pool only after GPU completion.
unsafe impl Send for InstanceBuffer {}

impl InstanceBufferPool {
    pub(crate) fn reset(&mut self, buffer_size: usize) {
        self.small_frames = 0;
        self.buffer_size = buffer_size;
        self.buffers.clear();
    }

    #[allow(missing_docs)]
    pub fn register_user(pool: &Arc<Mutex<Self>>) -> InstanceBufferPoolUser {
        let idle = Arc::new(AtomicBool::new(false));
        let mut locked = pool.lock();
        locked.users.retain(|user| user.strong_count() > 0);
        locked.users.push(Arc::downgrade(&idle));
        InstanceBufferPoolUser {
            idle,
            pool: Arc::downgrade(pool),
        }
    }

    #[allow(missing_docs)]
    pub fn every_user_idle(&mut self) -> bool {
        self.users.retain(|user| user.strong_count() > 0);
        self.users
            .iter()
            .filter_map(std::sync::Weak::upgrade)
            .all(|idle| idle.load(Ordering::Acquire))
    }

    #[allow(missing_docs)]
    pub fn shrink_if_every_user_idle(&mut self) -> bool {
        if !self.every_user_idle() {
            return false;
        }
        self.reset(DEFAULT_INSTANCE_BUFFER_SIZE);
        self.idle = true;
        true
    }

    #[allow(missing_docs)]
    pub fn buffer_size(&self) -> usize {
        self.buffer_size
    }

    #[cfg(test)]
    fn acquire(
        &mut self,
        device: &ProtocolObject<dyn MTLDevice>,
        unified_memory: bool,
    ) -> Result<InstanceBuffer> {
        self.idle = false;
        if let Some(buffer) = self.buffers.pop() {
            return Ok(buffer);
        }
        let options = if unified_memory {
            MTLResourceOptions::StorageModeShared
        } else {
            MTLResourceOptions::StorageModeManaged
        };
        let buffer = device
            .newBufferWithLength_options(self.buffer_size, options)
            .with_context(|| format!("allocating {}-byte instance buffer", self.buffer_size))?;
        Ok(InstanceBuffer {
            metal_buffer: buffer,
            size: self.buffer_size,
        })
    }

    #[cfg(test)]
    fn note_usage(&mut self, capacity: usize, used: usize) {
        if capacity != self.buffer_size || used > capacity / 4 {
            self.small_frames = 0;
        } else {
            self.small_frames += 1;
            if self.small_frames >= 30 {
                self.reset((capacity / 2).max(DEFAULT_INSTANCE_BUFFER_SIZE));
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn release(&mut self, buffer: InstanceBuffer) {
        if !self.idle
            && buffer.size == self.buffer_size
            && self.buffers.len() < MAX_POOLED_INSTANCE_BUFFERS
            && (self.buffers.is_empty()
                || (self.buffers.len() + 1) * buffer.size <= 16 * 1024 * 1024)
        {
            self.buffers.push(buffer)
        }
    }
}

#[allow(missing_docs)]
#[cfg(any(test, feature = "test-support"))]
pub struct GpuQueueStall(Retained<objc2::runtime::AnyObject>);

#[cfg(any(test, feature = "test-support"))]
unsafe impl Send for GpuQueueStall {}

#[cfg(any(test, feature = "test-support"))]
impl GpuQueueStall {
    #[allow(missing_docs)]
    pub fn release(&self) {
        let _: () = unsafe { objc2::msg_send![&*self.0, setSignaledValue: 1u64] };
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Drop for GpuQueueStall {
    fn drop(&mut self) {
        self.release();
    }
}

const TRANSACTION_SCHEDULE_WAIT_OVERRIDE: &str = "ARDIA_GPUI_TX_WAIT_MS";

fn transaction_schedule_wait(deferred: bool, chrome: bool, refresh_interval: f64) -> Duration {
    static OVERRIDE: OnceLock<Option<Duration>> = OnceLock::new();
    let wait_override = *OVERRIDE.get_or_init(|| {
        parse_transaction_schedule_wait(
            std::env::var(TRANSACTION_SCHEDULE_WAIT_OVERRIDE)
                .ok()
                .as_deref(),
        )
    });
    transaction_wait::budget(deferred, chrome, refresh_interval, wait_override)
}

fn parse_transaction_schedule_wait(value: Option<&str>) -> Option<Duration> {
    let millis = value?.trim().parse::<u64>().ok()?;
    Some(Duration::from_millis(millis.min(1000)))
}

struct TransactionHandoff {
    state: Mutex<HandoffState>,
    changed: Condvar,
}

impl TransactionHandoff {
    fn new(defer_chrome: bool) -> Self {
        Self {
            state: Mutex::new(HandoffState::new(defer_chrome)),
            changed: Condvar::new(),
        }
    }

    fn mark_ready(&self, status: MTLCommandBufferStatus) -> bool {
        let mut state = self.state.lock();
        let notify = state.complete(status == MTLCommandBufferStatus::Error);
        if !notify || *state == HandoffState::Failed {
            self.changed.notify_all();
        }
        notify
    }

    fn failed(&self) -> bool {
        *self.state.lock() == HandoffState::Failed
    }

    fn is_ready_after_hand_off(&self) -> bool {
        *self.state.lock() == HandoffState::ReadyAfterHandOff
    }

    fn wait_for_ready(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut state = self.state.lock();
        while !timeout.is_zero() && *state == HandoffState::Waiting {
            if self.changed.wait_until(&mut state, deadline).timed_out() {
                break;
            }
        }
        state.hand_off()
    }
}

fn initialize<T>(cell: &OnceLock<T>, build: impl FnOnce() -> Result<T>) -> Result<&T> {
    static INITIALIZING: Mutex<()> = Mutex::new(());
    initialize_under(&INITIALIZING, cell, build)
}

fn initialize_under<'a, T>(
    lock: &Mutex<()>,
    cell: &'a OnceLock<T>,
    build: impl FnOnce() -> Result<T>,
) -> Result<&'a T> {
    if let Some(value) = cell.get() {
        return Ok(value);
    }
    let _guard = lock.lock();
    if let Some(value) = cell.get() {
        return Ok(value);
    }
    let value = build()?;
    Ok(cell.get_or_init(|| value))
}

struct EmptyTexture(Retained<ProtocolObject<dyn MTLTexture>>);

unsafe impl Send for EmptyTexture {}
unsafe impl Sync for EmptyTexture {}

struct SharedMetal {
    device: Retained<ProtocolObject<dyn MTLDevice>>,
    library: Retained<ProtocolObject<dyn MTLLibrary>>,
    is_unified_memory: bool,
    is_apple_gpu: bool,
    fallback_texture: EmptyTexture,
    bgra8_pipelines: OnceLock<Arc<Pipelines>>,
    pipelines: Mutex<Vec<(MTLPixelFormat, Arc<Pipelines>)>>,
}

impl SharedMetal {
    fn get() -> Result<&'static Self> {
        static SHARED: OnceLock<SharedMetal> = OnceLock::new();
        initialize(&SHARED, Self::new)
    }

    fn new() -> Result<Self> {
        let device = MetalRenderer::select_device()?;
        #[cfg(feature = "runtime_shaders")]
        let library = device
            .newLibraryWithSource_options_error(
                &NSString::from_str(SHADERS_SOURCE_FILE),
                Some(&objc2_metal::MTLCompileOptions::new()),
            )
            .context("building Metal library")?;
        #[cfg(not(feature = "runtime_shaders"))]
        let library = device
            .newLibraryWithData_error(&dispatch2::DispatchData::from_static_bytes(
                SHADERS_METALLIB,
            ))
            .context("loading Metal library")?;

        let is_unified_memory = cfg!(target_os = "ios") || device.hasUnifiedMemory();
        let is_apple_gpu = device.supportsFamily(MTLGPUFamily::Apple1);

        let descriptor = MTLTextureDescriptor::new();
        descriptor.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        descriptor.setStorageMode(MTLStorageMode::Private);
        descriptor.setUsage(MTLTextureUsage::ShaderRead);
        let fallback_texture = device
            .newTextureWithDescriptor(&descriptor)
            .context("creating empty sprite binding")?;
        Ok(Self {
            fallback_texture: EmptyTexture(fallback_texture),
            device,
            library,
            is_apple_gpu,
            is_unified_memory,
            bgra8_pipelines: OnceLock::new(),
            pipelines: Mutex::new(Vec::new()),
        })
    }

    fn pipelines(&self, format: MTLPixelFormat) -> Result<Arc<Pipelines>> {
        if format == MTLPixelFormat::BGRA8Unorm {
            return Ok(self
                .bgra8_pipelines
                .get_or_init(|| Arc::new(Pipelines::new(format)))
                .clone());
        }
        let mut cache = self.pipelines.lock();
        if let Some((_, pipelines)) = cache.iter().find(|(key, _)| *key == format) {
            return Ok(pipelines.clone());
        }
        let pipelines = Arc::new(Pipelines::new(format));
        cache.push((format, pipelines.clone()));
        Ok(pipelines)
    }

    fn prewarm_optional_pipelines(&self, format: MTLPixelFormat) -> Result<()> {
        let pipelines = self.pipelines(format)?;
        pipelines.groups(self)?;
        pipelines.lazy(self, &pipelines.native_views, "native_view", true, false)?;
        self.prewarm_format(MTLPixelFormat::R8Unorm)
    }

    fn prewarm_format(&self, format: MTLPixelFormat) -> Result<()> {
        self.prewarm_first_frame(format)?;
        self.pipelines(format)?.groups(self)?;
        Ok(())
    }

    fn prewarm_first_frame(&self, format: MTLPixelFormat) -> Result<()> {
        let pipelines = self.pipelines(format)?;
        pipelines.uber_tier(self, UberTier::Solid, false)?;
        pipelines.uber_tier(self, UberTier::Shape, false)?;
        pipelines.uber_tier(self, UberTier::Full, false)?;
        pipelines.lazy(self, &pipelines.native_views, "native_view", true, false)?;
        Ok(())
    }
}

fn prewarm_command_queue(
    device: &ProtocolObject<dyn MTLDevice>,
    library: &ProtocolObject<dyn MTLLibrary>,
    is_unified_memory: bool,
    bgra8_pipelines: &Pipelines,
) {
    let Ok(queue) = crate::fast::dynamic_textures::command_queue(device) else {
        return;
    };
    let Ok(pipeline) = build_pipeline_state(
        device,
        library,
        "solid_uber",
        "solid_uber_vertex",
        "solid_uber_fragment",
        MTLPixelFormat::BGRA8Unorm,
        Blend::SourceOver,
        Some(false),
    ) else {
        return;
    };
    let _ = bgra8_pipelines.solid_uber[0].set(pipeline);
    let Some(pipeline) = bgra8_pipelines.solid_uber[0].get() else {
        return;
    };
    let texture_descriptor = MTLTextureDescriptor::new();
    texture_descriptor.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
    texture_descriptor.setStorageMode(MTLStorageMode::Private);
    texture_descriptor.setUsage(MTLTextureUsage::RenderTarget);
    let Some(texture) = device.newTextureWithDescriptor(&texture_descriptor) else {
        return;
    };
    let buffer_options = if is_unified_memory {
        MTLResourceOptions::StorageModeShared
    } else {
        MTLResourceOptions::StorageModeManaged
    };
    let Some(buffer) = device.newBufferWithLength_options(256, buffer_options) else {
        return;
    };
    let pass_descriptor = MTLRenderPassDescriptor::new();
    let color = unsafe {
        pass_descriptor
            .colorAttachments()
            .objectAtIndexedSubscript(0)
    };
    color.setTexture(Some(&texture));
    color.setLoadAction(MTLLoadAction::Clear);
    color.setStoreAction(MTLStoreAction::Store);
    let uniforms = [0.0f32; 4];
    objc2::rc::autoreleasepool(|_| {
        let mut buffers: [Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>>;
            PREWARM_COMMAND_BUFFERS] = [const { None }; PREWARM_COMMAND_BUFFERS];
        for slot in &mut buffers {
            let Some(command_buffer) = queue.commandBufferWithUnretainedReferences() else {
                break;
            };
            if let Some(encoder) =
                command_buffer.renderCommandEncoderWithDescriptor(&pass_descriptor)
            {
                encoder.setRenderPipelineState(pipeline);
                unsafe {
                    encoder.setVertexBytes_length_atIndex(
                        ptr::NonNull::from(&uniforms).cast(),
                        mem::size_of_val(&uniforms),
                        GlobalInputIndex::ViewportSize as usize,
                    );
                    encoder.setVertexBuffer_offset_atIndex(Some(&buffer), 0, 2);
                    encoder.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                        MTLPrimitiveType::TriangleStrip,
                        0,
                        4,
                        1,
                        0,
                    );
                }
                encoder.endEncoding();
            }
            *slot = Some(command_buffer);
        }
        drop(buffers);
    });
}

#[allow(missing_docs)]
pub fn prewarm() -> Result<()> {
    prewarm_primary()?;
    prewarm_secondary()?;
    prewarm_deep_color()
}

#[allow(missing_docs)]
pub fn prewarm_primary() -> Result<()> {
    let shared = SharedMetal::get()?;
    let format = drawable_pixel_format(false);
    let pipelines = shared.pipelines(format)?;
    prewarm_command_queue(
        &shared.device,
        &shared.library,
        shared.is_unified_memory,
        &pipelines,
    );
    shared.prewarm_first_frame(format)?;
    crate::fast::dynamic_textures::command_queue(&shared.device)?;
    Ok(())
}

#[allow(missing_docs)]
pub fn prewarm_secondary() -> Result<()> {
    let shared = SharedMetal::get()?;
    let pipelines = shared.pipelines(drawable_pixel_format(false))?;
    pipelines.groups(shared)?;
    shared.prewarm_format(MTLPixelFormat::R8Unorm)?;
    pipelines.path_tiles(shared, false)?;
    Ok(())
}

#[allow(missing_docs)]
pub fn prewarm_deep_color() -> Result<()> {
    let shared = SharedMetal::get()?;
    let format = drawable_pixel_format(true);
    shared.prewarm_format(format)?;
    shared.pipelines(format)?.path_tiles(shared, false)?;
    Ok(())
}

#[allow(missing_docs)]
pub struct CompositedTarget {
    pub index: usize,
    pub origin: [f32; 2],
    pub drawable: Retained<ProtocolObject<dyn CAMetalDrawable>>,
    pub texture: Retained<ProtocolObject<dyn MTLTexture>>,
    pub lease: DrawableLease,
}

#[allow(missing_docs)]
pub type DeferredPresentReady = Arc<dyn Fn() + Send + Sync>;

type DisplayTimeHandler = dyn Fn(ptr::NonNull<ProtocolObject<dyn MTLDrawable>>);

struct DisplayTimeObserver {
    submitted: Rc<Cell<Option<usize>>>,
    handler: RcBlock<DisplayTimeHandler>,
}

fn display_time(seconds: f64) -> Option<Duration> {
    Duration::try_from_secs_f64(seconds)
        .ok()
        .filter(|time| !time.is_zero())
}

type ChromeTexture = Retained<ProtocolObject<dyn MTLTexture>>;

struct ChromeImage {
    layer: Retained<CAMetalLayer>,
    texture: ChromeTexture,
}

impl ChromeImage {
    fn allocate(
        layer: &CAMetalLayer,
        source: &ProtocolObject<dyn MTLTexture>,
        apple_gpu: bool,
    ) -> Option<ChromeTexture> {
        use objc2_core_foundation::{CFDictionary, CFNumber};
        use objc2_io_surface::{
            IOSurfaceRef, kIOSurfaceBytesPerElement, kIOSurfaceHeight, kIOSurfacePixelFormat,
            kIOSurfaceWidth,
        };

        let width = source.width();
        let height = source.height();
        let (bytes, format) = drawable_layout(source.pixelFormat()).ok()?;
        let properties = CFDictionary::from_slices(
            &unsafe {
                [
                    kIOSurfaceWidth,
                    kIOSurfaceHeight,
                    kIOSurfaceBytesPerElement,
                    kIOSurfacePixelFormat,
                ]
            },
            &[
                &*CFNumber::new_isize(width as isize),
                &*CFNumber::new_isize(height as isize),
                &*CFNumber::new_isize(bytes as isize),
                &*CFNumber::new_i32(format as i32),
            ],
        );
        let surface = unsafe { IOSurfaceRef::new(properties.as_opaque()) }?;
        let descriptor = MTLTextureDescriptor::new();
        unsafe {
            descriptor.setWidth(width);
            descriptor.setHeight(height);
        }
        descriptor.setPixelFormat(source.pixelFormat());
        descriptor.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
        descriptor.setStorageMode(if apple_gpu {
            MTLStorageMode::Shared
        } else {
            MTLStorageMode::Managed
        });
        layer
            .device()?
            .newTextureWithDescriptor_iosurface_plane(&descriptor, &surface, 0)
    }
}

enum TransactionFrame {
    Queued(Drawable, Vec<Drawable>),
    Chrome(SmallVec<[ChromeImage; 2]>),
}

struct ChromeSurface {
    image: ChromeImage,
    queue: Option<Retained<objc2::runtime::AnyObject>>,
    spares: SmallVec<[ChromeTexture; 2]>,
}

impl Drop for ChromeSurface {
    fn drop(&mut self) {
        unsafe { self.image.layer.setContents(self.queue.as_deref()) };
    }
}

#[derive(Clone, Default)]
struct ChromeSurfaces(Rc<std::cell::RefCell<SmallVec<[ChromeSurface; 2]>>>);

impl ChromeSurfaces {
    fn is_bound(&self) -> bool {
        !self.0.borrow().is_empty()
    }

    fn restore_queues(&self) {
        drop(self.0.take());
    }

    fn target(
        &self,
        layer: &CAMetalLayer,
        source: &ProtocolObject<dyn MTLTexture>,
        apple_gpu: bool,
    ) -> Option<ChromeTexture> {
        let spare = self
            .0
            .borrow_mut()
            .iter_mut()
            .find(|frame| ptr::eq(&*frame.image.layer, layer))
            .and_then(|frame| {
                let index = frame.spares.iter().position(|texture| {
                    texture.width() == source.width()
                        && texture.height() == source.height()
                        && texture.pixelFormat() == source.pixelFormat()
                        && texture
                            .iosurface()
                            .is_some_and(|surface| !surface.is_in_use())
                })?;
                Some(frame.spares.swap_remove(index))
            });
        spare.or_else(|| ChromeImage::allocate(layer, source, apple_gpu))
    }

    fn present_frame(&self, frame: TransactionFrame) {
        let images = match frame {
            TransactionFrame::Queued(drawable, composited) => {
                drawable.present();
                for drawable in composited {
                    drawable.present();
                }
                return;
            }
            TransactionFrame::Chrome(images) => images,
        };
        let mut previous = self.0.take();
        let mut current = SmallVec::new();
        for image in images {
            let surface = image.texture.iosurface().expect("IOSurface render target");
            let frame = match previous
                .iter()
                .position(|frame| ptr::eq(&*frame.image.layer, &*image.layer))
            {
                Some(index) => {
                    let mut frame = previous.swap_remove(index);
                    let old = mem::replace(&mut frame.image, image);
                    if frame.spares.len() == 2 {
                        frame.spares.remove(0);
                    }
                    frame.spares.push(old.texture);
                    frame
                }
                None => ChromeSurface {
                    queue: unsafe { image.layer.contents() },
                    image,
                    spares: SmallVec::new(),
                },
            };
            unsafe { frame.image.layer.setContents(Some((*surface).as_ref())) };
            current.push(frame);
        }
        self.0.replace(current);
    }
}

#[allow(missing_docs)]
pub struct DeferredPresent {
    chrome_surfaces: ChromeSurfaces,
    frame: TransactionFrame,
    handoff: Arc<TransactionHandoff>,
    layer: Retained<CAMetalLayer>,
    layer_opaque: bool,
    format_generation: u64,
    current_format_generation: Arc<AtomicU64>,
}

impl DeferredPresent {
    #[allow(missing_docs)]
    pub fn observable_drawable(&self) -> Option<&ProtocolObject<dyn CAMetalDrawable>> {
        match &self.frame {
            TransactionFrame::Queued(drawable, _) => Some(drawable),
            TransactionFrame::Chrome(_) => None,
        }
    }

    #[allow(missing_docs)]
    pub fn is_ready(&self) -> bool {
        self.handoff.is_ready_after_hand_off()
    }

    #[allow(missing_docs)]
    pub fn is_stale(&self) -> bool {
        self.handoff.failed()
            || self.current_format_generation.load(Ordering::Acquire) != self.format_generation
    }

    #[allow(missing_docs)]
    pub fn present(self) {
        set_layer_opacity(&self.layer, self.layer_opaque);
        self.chrome_surfaces.present_frame(self.frame);
    }
}

fn set_layer_opacity(layer: &CAMetalLayer, opaque: bool) {
    if layer.isOpaque() != opaque {
        layer.setOpaque(opaque);
    }
}

enum DisplayLinkMode {
    Detached,
    Attached {
        drawable: Option<Retained<ProtocolObject<dyn CAMetalDrawable>>>,
    },
}

struct CachedRenderPass {
    descriptor: Retained<MTLRenderPassDescriptor>,
    color: Retained<MTLRenderPassColorAttachmentDescriptor>,
    texture_ptr: *const ProtocolObject<dyn MTLTexture>,
    retained_headless: bool,
    clear_color: [f64; 4],
}

impl CachedRenderPass {
    fn new(clear: MTLClearColor) -> Self {
        let descriptor = MTLRenderPassDescriptor::new();
        let color = unsafe { descriptor.colorAttachments().objectAtIndexedSubscript(0) };
        color.setStoreAction(MTLStoreAction::Store);
        color.setLoadAction(MTLLoadAction::Clear);
        color.setClearColor(clear);
        Self {
            descriptor,
            color,
            texture_ptr: ptr::null(),
            retained_headless: false,
            clear_color: [clear.red, clear.green, clear.blue, clear.alpha],
        }
    }

    fn clear_texture(&mut self) {
        if self.retained_headless || !self.texture_ptr.is_null() {
            self.color.setTexture(None);
            self.texture_ptr = ptr::null();
            self.retained_headless = false;
        }
    }

    fn encoder(
        &mut self,
        command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
        texture: &ProtocolObject<dyn MTLTexture>,
        texture_size: Size<DevicePixels>,
        viewport_size: Size<DevicePixels>,
        clear: MTLClearColor,
        keep_bound: bool,
    ) -> Result<Retained<ProtocolObject<dyn MTLRenderCommandEncoder>>> {
        let tex_ptr = ptr::from_ref(texture);
        if !self.retained_headless || self.texture_ptr != tex_ptr {
            self.color.setTexture(Some(texture));
            self.texture_ptr = tex_ptr;
        }
        let rgba = [clear.red, clear.green, clear.blue, clear.alpha];
        if self.clear_color != rgba {
            self.color.setClearColor(clear);
            self.clear_color = rgba;
        }
        let encoder = command_buffer
            .renderCommandEncoderWithDescriptor(&self.descriptor)
            .context("creating render command encoder")?;
        self.retained_headless = keep_bound;
        if viewport_size != texture_size {
            encoder.setViewport(MTLViewport {
                originX: 0.0,
                originY: 0.0,
                width: i32::from(viewport_size.width) as f64,
                height: i32::from(viewport_size.height) as f64,
                znear: 0.0,
                zfar: 1.0,
            });
        }
        Ok(encoder)
    }
}

struct PendingResources {
    _extra_buffers: SmallVec<[Retained<ProtocolObject<dyn MTLBuffer>>; 1]>,
    _owned_textures: SmallVec<[Retained<ProtocolObject<dyn MTLTexture>>; 4]>,
    _surface_textures: Vec<CFRetained<CVMetalTexture>>,
}

pub struct MetalRenderer {
    pub(crate) device: Retained<ProtocolObject<dyn MTLDevice>>,
    pub(crate) layer: Option<Retained<CAMetalLayer>>,
    #[allow(dead_code)]
    is_apple_gpu: bool,
    pub(crate) is_unified_memory: bool,
    presents_with_transaction: bool,
    chrome_transaction: bool,
    chrome_surfaces: ChromeSurfaces,
    display_link_mode: DisplayLinkMode,
    opaque: bool,
    shows_native_views: bool,
    transaction_presents_handed_off: u64,
    display_refresh_interval: f64,
    display_time_observer: Option<DisplayTimeObserver>,
    deferred_present_ready: Option<DeferredPresentReady>,
    deferred_present: Option<DeferredPresent>,
    composited_targets: Vec<CompositedTarget>,
    composited_rendered: Vec<usize>,
    composited_frames: u64,
    pub(crate) fast_layers: crate::fast::layers::TileCache,
    fast_clip_groups: fast_frame::ClipGroups,
    pub(crate) visible_tiles: smallvec::SmallVec<[(gpui::LayerKey, gpui::TileCoord); 8]>,
    parked: bool,
    pub(crate) command_queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    shared: &'static SharedMetal,
    pub(crate) use_display_p3: bool,
    drawable_format: MTLPixelFormat,
    format_generation: Arc<AtomicU64>,
    pipelines_for_other_formats: Vec<Arc<Pipelines>>,
    pipeline_builds: u64,
    presented_stale_format: bool,
    pipelines: Arc<Pipelines>,
    mask_pipelines: Option<Arc<Pipelines>>,
    render_pass: Option<CachedRenderPass>,
    group_textures: Vec<Retained<ProtocolObject<dyn MTLTexture>>>,
    group_masks: Vec<Option<Retained<ProtocolObject<dyn MTLTexture>>>>,
    #[allow(dead_code)]
    pub(crate) instance_buffer_pool: Arc<Mutex<InstanceBufferPool>>,
    instance_ring: InstanceRing,
    pending_resources: VecDeque<(u64, PendingResources)>,
    unstamped_resources: Vec<PendingResources>,
    last_event_seq: u64,
    submitted_event_frames: bool,
    needs_pending_signal: bool,
    has_untracked_clear: bool,
    pub(crate) sampled_atlas: bool,
    pub(super) frame_caps: AtlasCaps,
    pub(crate) hsla_cache: uber::HslaCache,
    pub(crate) atlas_cache: uber::AtlasTextureCache,
    pub(crate) uber_extras: Vec<uber::UberSlot>,
    pub(crate) sprite_atlas: Arc<MetalAtlas>,
    _atlas_reclaimer: Option<AtlasReclaimer>,
    core_video_texture_cache: Option<CFRetained<CVMetalTextureCache>>,
    #[cfg(any(test, feature = "bench-support", feature = "test-support"))]
    headless_render_target: Option<Retained<ProtocolObject<dyn MTLTexture>>>,
    #[cfg(any(test, feature = "bench-support", feature = "test-support"))]
    headless_target_info: Option<(usize, usize, MTLPixelFormat)>,
    #[cfg(any(test, feature = "test-support"))]
    last_command_buffer: Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>>,
    frame_tap: Option<frame_tap::FrameTap>,
}

impl Drop for MetalRenderer {
    fn drop(&mut self) {
        if self.submitted_event_frames
            && (self.has_untracked_work()
                || self.sprite_atlas.gpu_reads_ref().event_completed() < self.last_event_seq)
            && let Some(fence) = self.command_queue.commandBuffer()
        {
            fence.commit();
            fence.waitUntilCompleted();
        }
    }
}

#[cfg(any(test, feature = "bench-support", feature = "test-support"))]
pub fn wait_until_rendered(frame: &ProtocolObject<dyn MTLCommandBuffer>) -> Result<()> {
    frame.waitUntilCompleted();
    let status = frame.status();
    if status != MTLCommandBufferStatus::Completed {
        anyhow::bail!(
            "the GPU did not render the frame: {status:?}, {:?}",
            frame.error()
        );
    }
    Ok(())
}

impl MetalRenderer {
    /// Creates a new MetalRenderer with a CAMetalLayer for window-based rendering.
    pub fn new(
        instance_buffer_pool: Arc<Mutex<InstanceBufferPool>>,
        transparent: bool,
        use_display_p3: bool,
    ) -> Result<Self> {
        Self::new_with_deep_color(instance_buffer_pool, transparent, use_display_p3, false)
    }

    #[allow(missing_docs)]
    pub fn new_with_deep_color(
        instance_buffer_pool: Arc<Mutex<InstanceBufferPool>>,
        transparent: bool,
        use_display_p3: bool,
        deep_color: bool,
    ) -> Result<Self> {
        let device = Self::create_device()?;
        let layer = CAMetalLayer::new();
        Self::configure_layer(&layer, &device, transparent, use_display_p3, deep_color);
        Self::new_internal(
            device,
            Some(layer),
            !transparent,
            use_display_p3,
            drawable_pixel_format(deep_color),
            instance_buffer_pool,
            None,
        )
    }

    pub fn from_layer(
        instance_buffer_pool: Arc<Mutex<InstanceBufferPool>>,
        layer: &CAMetalLayer,
        transparent: bool,
    ) -> Result<Self> {
        let device = Self::create_device()?;
        let layer = layer.retain();
        Self::configure_layer(&layer, &device, transparent, false, false);
        Self::new_internal(
            device,
            Some(layer),
            !transparent,
            false,
            drawable_pixel_format(false),
            instance_buffer_pool,
            None,
        )
    }

    pub(crate) fn configure_layer(
        layer: &CAMetalLayer,
        device: &ProtocolObject<dyn MTLDevice>,
        transparent: bool,
        use_display_p3: bool,
        deep_color: bool,
    ) {
        layer.setDevice(Some(device));
        layer.setPixelFormat(drawable_pixel_format(deep_color));
        if let Some(name) = layer_color_space_name(use_display_p3, deep_color) {
            if let Some(color_space) = CGColorSpace::with_name(Some(name)) {
                layer.setColorspace(Some(&color_space));
            } else {
                log::error!("unable to create the {name} color space");
            }
        }
        // Support direct-to-display rendering if the window is not transparent
        // https://developer.apple.com/documentation/metal/managing-your-game-window-for-metal-in-macos
        layer.setOpaque(!transparent);
        layer.setMaximumDrawableCount(3);
        // Allow texture reading for visual tests and UI automation screenshots
        // (captures without ScreenCaptureKit). Only debug builds pay the
        // presentation cost, even when `test-support` is compiled in.
        #[cfg(all(feature = "test-support", debug_assertions))]
        layer.setFramebufferOnly(false);
        if gpui::frame_tap::films_hidden_windows() {
            layer.setFramebufferOnly(false);
        }
        layer.setAllowsNextDrawableTimeout(true);
        layer.setNeedsDisplayOnBoundsChange(true);
        // UIKit sizes a view's backing layer itself; only AppKit-hosted
        // layers need to track their superlayer's bounds.
        #[cfg(target_os = "macos")]
        layer.setAutoresizingMask(
            objc2_quartz_core::CAAutoresizingMask::LayerWidthSizable
                | objc2_quartz_core::CAAutoresizingMask::LayerHeightSizable,
        );
    }

    /// Creates a new headless MetalRenderer for offscreen rendering without a window.
    ///
    /// This renderer can render scenes to images without requiring a CAMetalLayer,
    /// window, or AppKit. Use `render_scene_to_image()` to render scenes.
    #[cfg(any(test, feature = "bench-support", feature = "test-support"))]
    pub fn new_headless(instance_buffer_pool: Arc<Mutex<InstanceBufferPool>>) -> Result<Self> {
        let device = Self::create_device()?;
        Self::new_internal(
            device,
            None,
            true,
            false,
            drawable_pixel_format(false),
            instance_buffer_pool,
            None,
        )
    }

    fn set_drawable_format(&mut self, format: MTLPixelFormat) -> Result<bool> {
        if format == self.drawable_format {
            return Ok(false);
        }
        self.drawable_format = format;
        self.format_generation.fetch_add(1, Ordering::AcqRel);
        #[cfg(any(test, feature = "bench-support", feature = "test-support"))]
        {
            if let Some(render_pass) = &mut self.render_pass {
                render_pass.clear_texture();
            }
            if let Some(old_target) = self.headless_render_target.take() {
                let mut owned = SmallVec::new();
                owned.push(old_target);
                self.retire_pending_resources(PendingResources {
                    _extra_buffers: SmallVec::new(),
                    _owned_textures: owned,
                    _surface_textures: Vec::new(),
                });
            }
            self.headless_target_info = None;
        }
        Ok(true)
    }

    fn bind_pipelines_for(&mut self, format: MTLPixelFormat) -> Result<()> {
        if self.pipelines.format == format {
            return Ok(());
        }
        if let Some(previous) = self
            .pipelines_for_other_formats
            .iter_mut()
            .find(|pipelines| pipelines.format == format)
        {
            mem::swap(&mut self.pipelines, previous);
        } else {
            let incoming = self.shared.pipelines(format)?;
            self.pipelines_for_other_formats
                .push(mem::replace(&mut self.pipelines, incoming));
        }
        Ok(())
    }

    fn generation_for(&self, format: MTLPixelFormat) -> u64 {
        let current = self.format_generation.load(Ordering::Acquire);
        if format == self.drawable_format {
            current
        } else {
            current.wrapping_sub(1)
        }
    }

    #[allow(missing_docs)]
    pub fn presented_stale_format(&self) -> bool {
        self.presented_stale_format
    }

    #[allow(missing_docs)]
    pub fn pipeline_builds(&self) -> u64 {
        self.pipeline_builds
    }

    fn track_pipeline_builds<T>(&mut self, body: impl FnOnce(&mut Self) -> T) -> T {
        struct Restore(u64);
        impl Drop for Restore {
            fn drop(&mut self) {
                THREAD_PIPELINE_BUILDS.set(self.0);
            }
        }
        let restore = Restore(THREAD_PIPELINE_BUILDS.replace(0));
        let result = body(self);
        let built = THREAD_PIPELINE_BUILDS.get();
        drop(restore);
        self.pipeline_builds += built;
        result
    }

    #[allow(missing_docs)]
    pub fn drawable_format(&self) -> MTLPixelFormat {
        self.drawable_format
    }

    #[allow(missing_docs)]
    pub fn set_deep_color(&mut self, deep_color: bool) -> Result<bool> {
        self.set_deep_color_with(deep_color, |name| CGColorSpace::with_name(Some(name)))
    }

    fn set_deep_color_with(
        &mut self,
        deep_color: bool,
        color_space_named: impl Fn(&CFString) -> Option<CFRetained<CGColorSpace>>,
    ) -> Result<bool> {
        let format = drawable_pixel_format(deep_color);
        if format == self.drawable_format {
            return Ok(false);
        }
        let color_space = match (
            &self.layer,
            layer_color_space_name(self.use_display_p3, deep_color),
        ) {
            (Some(_), Some(name)) => Some(
                color_space_named(name)
                    .with_context(|| format!("unable to create the {name} color space"))?,
            ),
            _ => None,
        };
        self.set_drawable_format(format)?;
        if let Some(layer) = &self.layer {
            layer.setPixelFormat(format);
            layer.setColorspace(color_space.as_deref());
        }
        Ok(true)
    }

    #[cfg(all(target_os = "macos", not(target_arch = "aarch64")))]
    fn select_device() -> Result<Retained<ProtocolObject<dyn MTLDevice>>> {
        if let Some(device) = MTLCopyAllDevices()
            .iter()
            .min_by_key(|device| (device.isRemovable(), !device.isLowPower()))
        {
            Ok(device)
        } else {
            log::error!(
                "Unable to enumerate Metal devices; attempting to use system default device"
            );
            Self::system_default_device()
        }
    }

    #[cfg(any(target_os = "ios", all(target_os = "macos", target_arch = "aarch64")))]
    fn select_device() -> Result<Retained<ProtocolObject<dyn MTLDevice>>> {
        Self::system_default_device()
    }

    fn create_device() -> Result<Retained<ProtocolObject<dyn MTLDevice>>> {
        Ok(SharedMetal::get()?.device.clone())
    }

    fn system_default_device() -> Result<Retained<ProtocolObject<dyn MTLDevice>>> {
        MTLCreateSystemDefaultDevice().context("accessing a compatible Metal device")
    }

    pub(crate) fn new_internal(
        device: Retained<ProtocolObject<dyn MTLDevice>>,
        layer: Option<Retained<CAMetalLayer>>,
        opaque: bool,
        use_display_p3: bool,
        drawable_format: MTLPixelFormat,
        instance_buffer_pool: Arc<Mutex<InstanceBufferPool>>,
        shared_atlas: Option<Arc<MetalAtlas>>,
    ) -> Result<Self> {
        let shared = SharedMetal::get()?;
        anyhow::ensure!(
            ptr::eq(&*shared.device, &*device),
            "renderer uses a different Metal device"
        );
        let pipelines = shared.pipelines(drawable_format)?;
        let is_unified_memory = shared.is_unified_memory;
        let is_apple_gpu = shared.is_apple_gpu;
        let command_queue = crate::fast::dynamic_textures::command_queue(&device)?;
        let supports_shared_storage = cfg!(target_os = "ios") || is_apple_gpu;
        let (sprite_atlas, atlas_reclaimer) = match shared_atlas {
            Some(atlas) => (atlas, None),
            None => {
                #[expect(
                    clippy::arc_with_non_send_sync,
                    reason = "PlatformWindow::sprite_atlas requires Arc, not Send or Sync"
                )]
                let atlas = Arc::new(MetalAtlas::new(device.clone(), supports_shared_storage));
                let reclaimer = AtlasReclaimer::new(&atlas);
                (atlas, Some(reclaimer))
            }
        };
        crate::fast::dynamic_textures::init(device.clone(), supports_shared_storage);
        let frame_tap = layer
            .as_ref()
            .and(gpui::frame_tap::frame_tap_dir())
            .map(frame_tap::FrameTap::new);
        let instance_ring = InstanceRing::new();
        Ok(Self {
            device,
            layer,
            presents_with_transaction: false,
            chrome_transaction: false,
            chrome_surfaces: ChromeSurfaces::default(),
            display_link_mode: DisplayLinkMode::Detached,
            is_apple_gpu,
            is_unified_memory,
            opaque,
            shows_native_views: false,
            transaction_presents_handed_off: 0,
            display_refresh_interval: 0.,
            display_time_observer: None,
            deferred_present_ready: None,
            deferred_present: None,
            composited_targets: Vec::new(),
            composited_rendered: Vec::new(),
            composited_frames: 0,
            fast_layers: Default::default(),
            fast_clip_groups: Vec::new(),
            visible_tiles: Default::default(),
            parked: false,
            command_queue,
            shared,
            use_display_p3,
            drawable_format,
            format_generation: Arc::default(),
            pipelines_for_other_formats: Vec::new(),
            pipeline_builds: 0,
            presented_stale_format: false,
            pipelines,
            mask_pipelines: None,
            render_pass: None,
            group_textures: Vec::new(),
            group_masks: Vec::new(),
            instance_buffer_pool,
            instance_ring,
            pending_resources: VecDeque::new(),
            unstamped_resources: Vec::new(),
            last_event_seq: 0,
            submitted_event_frames: false,
            needs_pending_signal: false,
            has_untracked_clear: false,
            sampled_atlas: false,
            frame_caps: AtlasCaps::default(),
            hsla_cache: uber::HslaCache::default(),
            atlas_cache: uber::AtlasTextureCache::default(),
            uber_extras: Vec::new(),
            sprite_atlas,
            _atlas_reclaimer: atlas_reclaimer,
            core_video_texture_cache: None,
            #[cfg(any(test, feature = "bench-support", feature = "test-support"))]
            headless_render_target: None,
            #[cfg(any(test, feature = "bench-support", feature = "test-support"))]
            headless_target_info: None,
            #[cfg(any(test, feature = "test-support"))]
            last_command_buffer: None,
            frame_tap,
        })
    }

    pub fn layer(&self) -> Option<&CAMetalLayer> {
        self.layer.as_deref()
    }

    pub fn layer_ptr(&self) -> *mut CAMetalLayer {
        self.layer
            .as_ref()
            .map(|layer| Retained::as_ptr(layer).cast_mut())
            .unwrap_or(ptr::null_mut())
    }

    pub fn sprite_atlas(&self) -> &Arc<MetalAtlas> {
        &self.sprite_atlas
    }

    /// Draw the next frame into `drawable` instead of asking the layer for one.
    ///
    /// A `CAMetalDisplayLink` hands out each frame's drawable early enough for
    /// the frame to reach the display on time; `nextDrawable` would instead
    /// wait for the compositor to release one. Pass `None` once the frame is
    /// done, so a drawable the frame did not use goes back to the layer.
    ///
    /// Returns the drawable this replaces: after a frame, `Some` means the
    /// frame neither drew nor presented.
    ///
    /// This is a setter rather than a guard scoped to one frame because the
    /// window releases its lock on the renderer while GPUI draws.
    pub fn set_frame_drawable(
        &mut self,
        drawable: Option<Retained<ProtocolObject<dyn CAMetalDrawable>>>,
    ) -> Option<Retained<ProtocolObject<dyn CAMetalDrawable>>> {
        match &mut self.display_link_mode {
            DisplayLinkMode::Attached { drawable: current } => mem::replace(current, drawable),
            DisplayLinkMode::Detached => {
                // Only a live link hands out drawables, and a link is detached
                // only after it has been invalidated.
                debug_assert!(
                    drawable.is_none(),
                    "received a display link drawable while detached"
                );
                None
            }
        }
    }

    /// Record whether a `CAMetalDisplayLink` drives the layer. While one
    /// does, frames are drawn only into the drawables it hands out.
    pub fn set_display_link_attached(&mut self, attached: bool) {
        self.display_link_mode = if attached {
            DisplayLinkMode::Attached { drawable: None }
        } else {
            DisplayLinkMode::Detached
        };
    }

    pub fn is_display_link_attached(&self) -> bool {
        matches!(self.display_link_mode, DisplayLinkMode::Attached { .. })
    }

    pub fn presents_with_transaction(&self) -> bool {
        self.presents_with_transaction
    }

    pub fn set_presents_with_transaction(&mut self, presents_with_transaction: bool) {
        self.presents_with_transaction = presents_with_transaction;
        self.sync_transaction_mode();
    }

    #[allow(missing_docs)]
    pub fn set_chrome_transaction(&mut self, enabled: bool) {
        if self.chrome_transaction != enabled {
            self.chrome_transaction = enabled;
            self.sync_transaction_mode();
        }
    }

    fn transaction_enabled(&self) -> bool {
        self.presents_with_transaction || self.chrome_transaction || self.chrome_surfaces.is_bound()
    }

    fn sync_transaction_mode(&self) {
        let transaction = self.transaction_enabled();
        if let Some(layer) = &self.layer
            && layer.presentsWithTransaction() != transaction
        {
            layer.setPresentsWithTransaction(transaction);
        }
    }

    pub fn update_drawable_size(&mut self, size: Size<DevicePixels>) {
        self.set_drawable_size(size, true);
    }

    pub fn set_drawable_size(&mut self, size: Size<DevicePixels>, clear_layers: bool) {
        if clear_layers {
            self.fast_layers.clear();
            self.visible_tiles.clear();
            if size.width.0 == 1 && size.height.0 == 1 {
                self.release_active_caches_for_park();
            }
        }
        if size.width.0 == 1 && size.height.0 == 1 {
            if clear_layers {
                self.chrome_surfaces.restore_queues();
            }
            self.set_purgeable_volatile();
        } else {
            self.restore_non_volatile();
        }
        if let Some(layer) = &self.layer {
            layer.setDrawableSize(CGSize::new(size.width.0 as f64, size.height.0 as f64));
        }
    }

    pub fn trim_unused_memory(&mut self) -> usize {
        for frame in self.chrome_surfaces.0.borrow_mut().iter_mut() {
            frame.spares.clear();
        }
        self.sprite_atlas.trim()
    }

    fn release_active_caches_for_park(&mut self) {
        if self.sprite_atlas.gpu_reads().outstanding_reads() != 0 {
            return;
        }
        let untracked = self.has_untracked_work();
        self.atlas_cache.clear();
        self.release_idle_instance_ring();
        self.release_transient_targets(untracked);
    }

    fn set_purgeable_volatile(&mut self) {
        if self.parked || self.sprite_atlas.gpu_reads().outstanding_reads() != 0 {
            return;
        }
        let untracked = self.has_untracked_work();
        self.parked = true;
        if let Some(render_pass) = &mut self.render_pass {
            render_pass.clear_texture();
        }
        for frame in self.chrome_surfaces.0.borrow_mut().iter_mut() {
            frame.spares.clear();
        }
        self.core_video_texture_cache = None;
        self.release_idle_instance_ring();
        self.release_transient_targets(untracked);
        self.sprite_atlas.trim();
    }

    fn release_transient_targets(&mut self, untracked: bool) {
        self.fast_clip_groups.clear();
        self.visible_tiles.clear();
        if self.group_textures.is_empty()
            && self.group_masks.is_empty()
            && self.fast_layers.is_empty()
        {
            return;
        }
        let fence = if untracked {
            let Some(fence) = self.command_queue.commandBuffer() else {
                return;
            };
            Some(fence)
        } else {
            None
        };
        let released = (
            mem::take(&mut self.group_textures),
            mem::take(&mut self.group_masks),
            self.fast_layers.release_textures(),
        );
        let Some(fence) = fence else {
            return;
        };
        let held = Cell::new(Some(released));
        let release = RcBlock::new(
            move |_: ptr::NonNull<ProtocolObject<dyn MTLCommandBuffer>>| {
                held.take();
            },
        );
        unsafe {
            fence.addCompletedHandler(RcBlock::as_ptr(&release));
        }
        fence.commit();
    }

    fn release_idle_instance_ring(&mut self) {
        if !self.instance_ring.can_release() {
            return;
        }
        let fence = if self.instance_ring.has_untracked() {
            let Some(fence) = self.command_queue.commandBuffer() else {
                return;
            };
            Some(fence)
        } else {
            None
        };
        let Some(buffer) = self.instance_ring.release() else {
            return;
        };
        let Some(fence) = fence else {
            return;
        };
        let held = Cell::new(Some(buffer));
        let release = RcBlock::new(
            move |_: ptr::NonNull<ProtocolObject<dyn MTLCommandBuffer>>| {
                held.take();
            },
        );
        unsafe {
            fence.addCompletedHandler(RcBlock::as_ptr(&release));
        }
        fence.commit();
    }

    fn restore_non_volatile(&mut self) {
        self.parked = false;
    }

    pub fn update_transparency(&mut self, transparent: bool) {
        self.opaque = !transparent;
        if let Some(layer) = &self.layer {
            layer.setOpaque(self.opaque && !self.shows_native_views);
        }
    }

    pub fn destroy(&self) {
        // nothing to do
    }

    #[allow(missing_docs)]
    pub fn draw(
        &mut self,
        scene: &Scene,
    ) -> Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>> {
        let mut composited = mem::take(&mut self.composited_targets);
        let layer = match &self.layer {
            Some(l) => l.clone(),
            None => {
                log::error!(
                    "draw() called on headless renderer - use render_scene_to_image() instead"
                );
                return None;
            }
        };
        // Native views sit beneath the layer, so it can only be opaque, and
        // eligible for direct-to-display presentation, while none are showing.
        let shows_native_views = scene.has_native_views();
        let drawable = match &mut self.display_link_mode {
            DisplayLinkMode::Attached { drawable } => {
                let Some(drawable) = drawable.take() else {
                    log::error!("skipped a frame drawn outside its display link's update");
                    return None;
                };
                drawable
            }
            DisplayLinkMode::Detached => {
                let Some(drawable) = crate::drawable::next_drawable(&layer) else {
                    log::error!(
                        "failed to retrieve next drawable, drawable size: {:?}",
                        layer.drawableSize()
                    );
                    return None;
                };
                drawable
            }
        };
        let chrome = self.uses_chrome_surfaces();
        let mut texture = drawable.texture();
        if chrome {
            texture = self
                .chrome_surfaces
                .target(&layer, &texture, self.is_apple_gpu)?;
            for target in &mut composited {
                target.texture = self.chrome_surfaces.target(
                    &target.drawable.layer(),
                    &target.texture,
                    self.is_apple_gpu,
                )?;
            }
        }
        let viewport_size: Size<DevicePixels> = size(
            (texture.width() as i32).into(),
            (texture.height() as i32).into(),
        );
        let format = texture.pixelFormat();

        let transactional = self.transaction_enabled();
        let use_shared_event = !transactional && self.frame_tap.is_none();
        let command_buffer = match self.render_frame_inner(
            scene,
            &texture,
            viewport_size,
            viewport_size,
            format,
            false,
            use_shared_event,
            &composited,
        ) {
            Ok(command_buffer) => command_buffer,
            Err(error) => {
                log::error!("failed to render: {error:#}");
                return None;
            }
        };
        self.shows_native_views = shows_native_views;
        self.presented_stale_format = format != self.drawable_format;
        let layer_opaque = self.opaque && !shows_native_views;
        if let Some(tap) = self.frame_tap.as_mut() {
            tap.capture(&self.device, &command_buffer, &texture);
        }

        let rendered = mem::take(&mut self.composited_rendered);
        let mut images = SmallVec::new();
        if chrome {
            images.push(ChromeImage {
                layer: layer.clone(),
                texture,
            });
        }
        let (composited, group_leases): (Vec<_>, Vec<_>) = composited
            .into_iter()
            .filter(|target| rendered.contains(&target.index))
            .map(|target| {
                if chrome {
                    images.push(ChromeImage {
                        layer: target.drawable.layer(),
                        texture: target.texture,
                    });
                }
                (target.drawable, target.lease)
            })
            .unzip();
        if !group_leases.is_empty() {
            let group_leases = Cell::new(Some(group_leases));
            let release_group_leases = RcBlock::new(
                move |_: ptr::NonNull<ProtocolObject<dyn MTLCommandBuffer>>| {
                    group_leases.take();
                },
            );
            unsafe {
                command_buffer.addCompletedHandler(RcBlock::as_ptr(&release_group_leases));
            }
            self.composited_frames += 1;
        }
        self.observe_display_time(&drawable);
        if transactional {
            let frame = if chrome {
                TransactionFrame::Chrome(images)
            } else {
                TransactionFrame::Queued(drawable, composited)
            };
            self.present_in_transaction(&command_buffer, frame, layer, layer_opaque, format);
        } else {
            set_layer_opacity(&layer, layer_opaque);
            command_buffer.presentDrawable(ProtocolObject::from_ref(&*drawable));
            for drawable in &composited {
                command_buffer.presentDrawable(ProtocolObject::from_ref(&**drawable));
            }
            command_buffer.commit();
        }
        #[cfg(any(test, feature = "test-support"))]
        {
            self.last_command_buffer = Some(command_buffer.clone());
        }
        Some(command_buffer)
    }

    #[allow(missing_docs)]
    pub fn observable_drawable<'a>(
        &self,
        drawable: &'a ProtocolObject<dyn CAMetalDrawable>,
    ) -> Option<&'a ProtocolObject<dyn CAMetalDrawable>> {
        (!self.uses_chrome_surfaces()).then_some(drawable)
    }

    #[allow(missing_docs)]
    pub fn presents_in_transaction(&self) -> bool {
        self.transaction_enabled()
    }

    #[allow(missing_docs)]
    pub fn release_chrome_surfaces(&mut self) {
        self.chrome_surfaces.restore_queues();
        self.sync_transaction_mode();
    }

    #[allow(missing_docs)]
    pub fn chrome_surfaces_bound(&self) -> bool {
        self.chrome_surfaces.is_bound()
    }

    #[allow(missing_docs)]
    pub fn uses_chrome_surfaces(&self) -> bool {
        (self.chrome_transaction || self.chrome_surfaces.is_bound())
            && self.deferred_present_ready.is_some()
    }

    fn observe_display_time(&self, drawable: &ProtocolObject<dyn CAMetalDrawable>) {
        if let Some(observer) = &self.display_time_observer {
            let observed = self.observable_drawable(drawable);
            observer.submitted.set(observed.map(|d| d.drawableID()));
            if let Some(drawable) = observed {
                unsafe { drawable.addPresentedHandler(RcBlock::as_ptr(&observer.handler)) };
            }
        }
    }

    fn present_in_transaction(
        &mut self,
        command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
        frame: TransactionFrame,
        layer: Retained<CAMetalLayer>,
        layer_opaque: bool,
        format: MTLPixelFormat,
    ) {
        let chrome = matches!(frame, TransactionFrame::Chrome(_));
        let wait = transaction_schedule_wait(
            self.deferred_present_ready.is_some(),
            chrome,
            self.display_refresh_interval,
        );
        let defer_chrome = chrome && wait.is_zero();
        let handoff = Arc::new(TransactionHandoff::new(defer_chrome));
        let ready = self.deferred_present_ready.clone();
        let presents_itself = match &frame {
            TransactionFrame::Queued(drawable, composited) if ready.is_none() => {
                Some((drawable.clone(), composited.clone()))
            }
            _ => None,
        };
        let on_ready = {
            let handoff = handoff.clone();
            RcBlock::new(
                move |buffer: ptr::NonNull<ProtocolObject<dyn MTLCommandBuffer>>| {
                    let status = unsafe { buffer.as_ref() }.status();
                    if !handoff.mark_ready(status) {
                        return;
                    }
                    if let Some(ready) = &ready {
                        ready();
                    } else if status != MTLCommandBufferStatus::Error
                        && let Some((drawable, composited)) = &presents_itself
                    {
                        CATransaction::begin();
                        drawable.present();
                        for drawable in composited {
                            drawable.present();
                        }
                        CATransaction::commit();
                    }
                },
            )
        };
        unsafe {
            if chrome {
                command_buffer.addCompletedHandler(RcBlock::as_ptr(&on_ready));
            } else {
                command_buffer.addScheduledHandler(RcBlock::as_ptr(&on_ready));
            }
        }
        command_buffer.commit();
        if !defer_chrome && handoff.wait_for_ready(wait) {
            set_layer_opacity(&layer, layer_opaque);
            self.chrome_surfaces.present_frame(frame);
        } else {
            self.transaction_presents_handed_off += 1;
            if self.deferred_present_ready.is_some() {
                let format_generation = self.generation_for(format);
                self.deferred_present = Some(DeferredPresent {
                    chrome_surfaces: self.chrome_surfaces.clone(),
                    frame,
                    handoff,
                    layer,
                    layer_opaque,
                    format_generation,
                    current_format_generation: self.format_generation.clone(),
                });
            } else {
                set_layer_opacity(&layer, layer_opaque);
            }
        }
    }

    #[allow(missing_docs)]
    pub fn transaction_presents_handed_off(&self) -> u64 {
        self.transaction_presents_handed_off
    }

    #[allow(missing_docs)]
    pub fn set_display_refresh_interval(&mut self, interval: f64) {
        self.display_refresh_interval = interval;
    }

    #[allow(missing_docs)]
    pub fn set_display_time_callback(
        &mut self,
        callback: Arc<dyn Fn(usize, Duration) + Send + Sync>,
    ) -> Rc<Cell<Option<usize>>> {
        let submitted = Rc::new(Cell::new(None));
        self.display_time_observer = Some(DisplayTimeObserver {
            submitted: submitted.clone(),
            handler: RcBlock::new(
                move |drawable: ptr::NonNull<ProtocolObject<dyn MTLDrawable>>| {
                    let drawable = unsafe { drawable.as_ref() };
                    if let Some(time) = display_time(drawable.presentedTime()) {
                        callback(drawable.drawableID(), time);
                    }
                },
            ),
        });
        submitted
    }

    #[allow(missing_docs)]
    pub fn set_deferred_present_ready(&mut self, ready: Option<DeferredPresentReady>) {
        self.deferred_present_ready = ready;
        if self.deferred_present_ready.is_none() {
            self.deferred_present = None;
        }
    }

    #[allow(missing_docs)]
    pub fn take_deferred_present(&mut self) -> Option<DeferredPresent> {
        self.deferred_present.take()
    }

    #[allow(missing_docs)]
    pub fn set_composited_targets(&mut self, targets: Vec<CompositedTarget>) {
        self.composited_targets = targets;
    }

    #[allow(missing_docs)]
    pub fn composited_frames(&self) -> u64 {
        self.composited_frames
    }

    #[allow(missing_docs)]
    pub fn records_frames(&self) -> bool {
        self.frame_tap.is_some()
    }

    #[allow(missing_docs)]
    pub fn supplied_drawable(&self) -> Option<&ProtocolObject<dyn CAMetalDrawable>> {
        match &self.display_link_mode {
            DisplayLinkMode::Attached { drawable } => drawable.as_deref(),
            _ => None,
        }
    }

    #[allow(missing_docs)]
    pub fn supplied_drawable_format(&self) -> Option<MTLPixelFormat> {
        match &self.display_link_mode {
            DisplayLinkMode::Attached {
                drawable: Some(drawable),
            } => Some(drawable.texture().pixelFormat()),
            _ => None,
        }
    }

    #[allow(missing_docs)]
    pub fn supplied_drawable_size(&self) -> Option<Size<DevicePixels>> {
        match &self.display_link_mode {
            DisplayLinkMode::Attached {
                drawable: Some(drawable),
            } => {
                let texture = drawable.texture();
                Some(size(
                    DevicePixels(texture.width() as i32),
                    DevicePixels(texture.height() as i32),
                ))
            }
            _ => None,
        }
    }

    #[allow(missing_docs)]
    pub fn encode_scene_into(
        &mut self,
        scene: &Scene,
        texture: &ProtocolObject<dyn MTLTexture>,
    ) -> Result<Retained<ProtocolObject<dyn MTLCommandBuffer>>> {
        let viewport_size = size(
            DevicePixels(texture.width() as i32),
            DevicePixels(texture.height() as i32),
        );
        self.render_frame(scene, texture, viewport_size)
    }

    pub(crate) fn render_frame(
        &mut self,
        scene: &Scene,
        texture: &ProtocolObject<dyn MTLTexture>,
        viewport_size: Size<DevicePixels>,
    ) -> Result<Retained<ProtocolObject<dyn MTLCommandBuffer>>> {
        let texture_size = size(
            DevicePixels(texture.width() as i32),
            DevicePixels(texture.height() as i32),
        );
        let format = texture.pixelFormat();
        self.render_frame_inner(
            scene,
            texture,
            texture_size,
            viewport_size,
            format,
            false,
            false,
            &[],
        )
    }

    #[inline(always)]
    fn has_untracked_work(&self) -> bool {
        self.instance_ring.has_untracked() || self.has_untracked_clear
    }

    fn retire_pending_resources(&mut self, resources: PendingResources) {
        if self.has_untracked_work() {
            self.needs_pending_signal = true;
            self.unstamped_resources.push(resources);
        } else if self.last_event_seq > self.sprite_atlas.gpu_reads_ref().event_completed() {
            self.pending_resources
                .push_back((self.last_event_seq, resources));
        }
    }

    fn stamp_unstamped_resources(&mut self, seq: u64) {
        for resources in self.unstamped_resources.drain(..) {
            self.pending_resources.push_back((seq, resources));
        }
    }

    #[inline(always)]
    fn drain_pending_resources(&mut self, completed: u64) {
        while let Some(&(seq, _)) = self.pending_resources.front() {
            if seq > completed {
                break;
            }
            self.pending_resources.pop_front();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_frame_inner(
        &mut self,
        scene: &Scene,
        texture: &ProtocolObject<dyn MTLTexture>,
        texture_size: Size<DevicePixels>,
        viewport_size: Size<DevicePixels>,
        format: MTLPixelFormat,
        keep_bound: bool,
        use_shared_event: bool,
        composited: &[CompositedTarget],
    ) -> Result<Retained<ProtocolObject<dyn MTLCommandBuffer>>> {
        self.track_pipeline_builds(|this| {
            this.render_frame_tracked(
                scene,
                texture,
                texture_size,
                viewport_size,
                format,
                keep_bound,
                use_shared_event,
                composited,
            )
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn render_frame_tracked(
        &mut self,
        scene: &Scene,
        texture: &ProtocolObject<dyn MTLTexture>,
        texture_size: Size<DevicePixels>,
        viewport_size: Size<DevicePixels>,
        format: MTLPixelFormat,
        keep_bound: bool,
        use_shared_event: bool,
        composited: &[CompositedTarget],
    ) -> Result<Retained<ProtocolObject<dyn MTLCommandBuffer>>> {
        if self.parked {
            self.restore_non_volatile();
        }
        self.visible_tiles.clear();
        self.composited_rendered.clear();
        self.sampled_atlas = false;
        self.atlas_cache
            .sync(self.sprite_atlas.texture_generation());

        if use_shared_event && !self.submitted_event_frames {
            self.sprite_atlas.gpu_reads_ref().ensure_event(&self.device);
        }

        let has_dynamic = crate::fast::dynamic_textures::has_textures();
        let has_poly_layers =
            !scene.polychrome_sprites.is_empty() && !scene.layers.frames.is_empty();
        let can_draw_mono = self.sprite_atlas.has_monochrome_textures() || has_dynamic;
        let can_draw_poly_atlas = self.sprite_atlas.has_polychrome_textures() || has_dynamic;
        self.frame_caps = AtlasCaps {
            can_draw_mono,
            can_draw_poly_atlas,
        };
        let est_slots = scene.quads.len()
            + scene.shadows.len() * 2
            + scene.underlines.len()
            + if can_draw_mono {
                scene.monochrome_sprites.len()
            } else {
                0
            }
            + if can_draw_poly_atlas || has_poly_layers {
                scene.polychrome_sprites.len()
            } else {
                0
            };
        let est_bytes = est_slots * size_of::<uber::UberSlot>() + INSTANCE_BUFFER_ALIGNMENT * 4;

        let event_completed = if self.last_event_seq > 0
            && (!self.pending_resources.is_empty()
                || self.instance_ring.needs_event_poll(est_bytes))
        {
            let completed = self.sprite_atlas.gpu_reads_ref().event_completed();
            if !self.pending_resources.is_empty() {
                self.drain_pending_resources(completed);
            }
            Some(completed)
        } else {
            None
        };

        let mut writer = self.instance_ring.begin_frame(
            &self.device,
            self.is_unified_memory,
            event_completed,
        )?;
        let mut surface_textures = Vec::new();
        let mut owned_textures: SmallVec<[Retained<ProtocolObject<dyn MTLTexture>>; 4]> =
            SmallVec::new();

        let encoded = (|| -> Result<Retained<ProtocolObject<dyn MTLCommandBuffer>>> {
            let instance_bindings =
                write_instances(scene, &mut writer, &mut self.hsla_cache).with_context(|| {
                    format!(
                        "writing instance data: {} paths, {} shadows, {} quads, {} underlines, {} mono, {} poly, {} surfaces",
                        scene.paths.len(),
                        scene.shadows.len(),
                        scene.quads.len(),
                        scene.underlines.len(),
                        scene.monochrome_sprites.len(),
                        scene.polychrome_sprites.len(),
                        scene.surfaces.len(),
                    )
                })?;
            self.draw_primitives_to_texture(
                scene,
                &instance_bindings,
                texture,
                texture_size,
                viewport_size,
                format,
                keep_bound,
                use_shared_event,
                &mut surface_textures,
                &mut owned_textures,
                &mut writer,
                composited,
            )
        })();

        let command_buffer = match encoded {
            Ok(command_buffer) => command_buffer,
            Err(error) => {
                let extra = self.instance_ring.abort_frame(writer);
                if !extra.is_empty() {
                    self.retire_pending_resources(PendingResources {
                        _extra_buffers: extra,
                        _owned_textures: SmallVec::new(),
                        _surface_textures: Vec::new(),
                    });
                }
                self.fast_layers.clear();
                return Err(error);
            }
        };

        if use_shared_event {
            let force_signal = self.sampled_atlas
                || self.needs_pending_signal
                || !self.unstamped_resources.is_empty()
                || !owned_textures.is_empty()
                || !surface_textures.is_empty()
                || writer.has_extra_buffers()
                || self.instance_ring.should_signal(&writer);
            if !force_signal {
                self.instance_ring.commit_frame_untracked(writer);
                self.has_untracked_clear = true;
                self.submitted_event_frames = true;
                return Ok(command_buffer);
            }
            if let Some((event, seq)) = self.sprite_atlas.gpu_reads_ref().begin_event(&self.device)
            {
                let cb_obj: &objc2::runtime::AnyObject = command_buffer.as_ref();
                unsafe {
                    let _: () = objc2::msg_send![cb_obj, encodeSignalEvent: event, value: seq];
                }
                let extra_buffers = self.instance_ring.commit_frame_event(writer, seq);
                self.stamp_unstamped_resources(seq);
                if !extra_buffers.is_empty()
                    || !owned_textures.is_empty()
                    || !surface_textures.is_empty()
                {
                    self.pending_resources.push_back((
                        seq,
                        PendingResources {
                            _extra_buffers: extra_buffers,
                            _owned_textures: owned_textures,
                            _surface_textures: surface_textures,
                        },
                    ));
                }
                self.has_untracked_clear = false;
                self.last_event_seq = seq;
                self.submitted_event_frames = true;
                self.needs_pending_signal = false;
                return Ok(command_buffer);
            }
        }

        if (self.has_untracked_work() || !self.unstamped_resources.is_empty())
            && let Some((event, seq)) = self.sprite_atlas.gpu_reads_ref().begin_event(&self.device)
        {
            let cb_obj: &objc2::runtime::AnyObject = command_buffer.as_ref();
            unsafe {
                let _: () = objc2::msg_send![cb_obj, encodeSignalEvent: event, value: seq];
            }
            self.instance_ring.stamp_untracked(seq);
            self.stamp_unstamped_resources(seq);
            self.has_untracked_clear = false;
            self.last_event_seq = seq;
            self.submitted_event_frames = true;
            self.needs_pending_signal = false;
        }

        let (ring_slot, ring_buffer, extra_buffers) = self.instance_ring.commit_frame(writer);
        let atlas_serial = self.sprite_atlas.gpu_reads_ref().begin();
        let completion = FrameCompletion {
            ring_completion: self.instance_ring.completion.clone(),
            ring_slot,
            _ring_buffer: ring_buffer,
            atlas: self.sprite_atlas.clone(),
            atlas_serial,
            _target: texture.retain(),
        };

        let fallback_unstamped = if self.unstamped_resources.is_empty() {
            Vec::new()
        } else {
            self.has_untracked_clear = false;
            self.needs_pending_signal = false;
            mem::take(&mut self.unstamped_resources)
        };
        if extra_buffers.is_empty()
            && owned_textures.is_empty()
            && surface_textures.is_empty()
            && fallback_unstamped.is_empty()
        {
            let guard = Cell::new(Some(completion));
            let block = RcBlock::new(
                move |_: ptr::NonNull<ProtocolObject<dyn MTLCommandBuffer>>| {
                    drop(guard.take());
                },
            );
            unsafe {
                command_buffer.addCompletedHandler(RcBlock::as_ptr(&block));
            }
        } else {
            let guard = Cell::new(Some((
                completion,
                extra_buffers,
                owned_textures,
                surface_textures,
                fallback_unstamped,
            )));
            let block = RcBlock::new(
                move |_: ptr::NonNull<ProtocolObject<dyn MTLCommandBuffer>>| {
                    drop(guard.take());
                },
            );
            unsafe {
                command_buffer.addCompletedHandler(RcBlock::as_ptr(&block));
            }
        }

        Ok(command_buffer)
    }

    /// Renders the scene to a texture and returns the pixel data as an RGBA image.
    /// This does not present the frame to screen - useful for visual testing
    /// where we want to capture what would be rendered without displaying it.
    ///
    /// Note: This requires a layer-backed renderer. For headless rendering,
    /// use `render_scene_to_image()` instead.
    #[cfg(any(test, feature = "test-support"))]
    pub fn render_to_image(&mut self, scene: &Scene) -> Result<RgbaImage> {
        let layer = self
            .layer
            .clone()
            .ok_or_else(|| anyhow::anyhow!("render_to_image requires a layer-backed renderer"))?;
        let viewport_size = layer.drawableSize();
        let viewport_size: Size<DevicePixels> = size(
            (viewport_size.width.ceil() as i32).into(),
            (viewport_size.height.ceil() as i32).into(),
        );
        // CAMetalDisplayLink owns the drawable, so render into a texture we own.
        self.render_offscreen(scene, viewport_size)
    }

    /// Renders a scene to an image without requiring a window or CAMetalLayer.
    ///
    /// This is the primary method for headless rendering. It creates an offscreen
    /// texture, renders the scene to it, and returns the pixel data as an RGBA image.
    #[cfg(any(test, feature = "bench-support", feature = "test-support"))]
    pub fn render_scene_to_image(
        &mut self,
        scene: &Scene,
        size: Size<DevicePixels>,
    ) -> Result<RgbaImage> {
        if size.width.0 <= 0 || size.height.0 <= 0 {
            anyhow::bail!("Invalid size for render_scene_to_image: {:?}", size);
        }

        // Headless callers do not have a Cocoa event-loop pool to release
        // autoreleased command buffers and render-pass descriptors.
        objc2::rc::autoreleasepool(|_| self.render_offscreen(scene, size))
    }

    /// Renders a scene into a new offscreen texture of `size` and reads it
    /// back, without presenting anything.
    #[cfg(any(test, feature = "bench-support", feature = "test-support"))]
    fn render_offscreen(&mut self, scene: &Scene, size: Size<DevicePixels>) -> Result<RgbaImage> {
        let texture = self.render_offscreen_texture(scene, size)?;
        read_texture_to_image(&texture)
    }

    #[allow(missing_docs)]
    #[cfg(any(test, feature = "bench-support", feature = "test-support"))]
    pub fn render_scene_to_float_image(
        &mut self,
        scene: &Scene,
        size: Size<DevicePixels>,
    ) -> Result<Rgba32FImage> {
        if size.width.0 <= 0 || size.height.0 <= 0 {
            anyhow::bail!("Invalid size for render_scene_to_float_image: {:?}", size);
        }
        objc2::rc::autoreleasepool(|_| {
            let texture = self.render_offscreen_texture(scene, size)?;
            read_texture_to_float_image(&texture)
        })
    }

    #[allow(missing_docs)]
    #[cfg(any(test, feature = "test-support"))]
    pub fn stall_gpu_queue(&self) -> Result<GpuQueueStall> {
        let device: &objc2::runtime::AnyObject = self.device.as_ref();
        let event: Option<Retained<objc2::runtime::AnyObject>> =
            unsafe { objc2::msg_send![device, newSharedEvent] };
        let event = event.context("creating a shared event")?;
        let blocker = self
            .command_queue
            .commandBuffer()
            .context("creating the stalling command buffer")?;
        let blocker_object: &objc2::runtime::AnyObject = blocker.as_ref();
        let _: () =
            unsafe { objc2::msg_send![blocker_object, encodeWaitForEvent: &*event, value: 1u64] };
        blocker.commit();
        Ok(GpuQueueStall(event))
    }

    #[allow(missing_docs)]
    #[cfg(any(test, feature = "test-support"))]
    pub fn take_last_command_buffer(
        &mut self,
    ) -> Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>> {
        self.last_command_buffer.take()
    }

    #[cfg(any(test, feature = "bench-support", feature = "test-support"))]
    fn render_offscreen_texture(
        &mut self,
        scene: &Scene,
        size: Size<DevicePixels>,
    ) -> Result<Retained<ProtocolObject<dyn MTLTexture>>> {
        if size.width.0 <= 0 || size.height.0 <= 0 {
            anyhow::bail!("Invalid size for render_offscreen: {:?}", size);
        }

        let texture_descriptor = MTLTextureDescriptor::new();
        // SAFETY: The dimensions are positive and this descriptor creates a 2D texture.
        unsafe {
            texture_descriptor.setWidth(size.width.0 as usize);
            texture_descriptor.setHeight(size.height.0 as usize);
        }
        texture_descriptor.setPixelFormat(self.drawable_format);
        texture_descriptor.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
        // Like the atlas, only Apple GPUs can create shared textures on macOS;
        // Intel Macs cannot, even with unified memory. iOS has no managed storage.
        let uses_shared_storage = cfg!(target_os = "ios") || self.is_apple_gpu;
        texture_descriptor.setStorageMode(if uses_shared_storage {
            MTLStorageMode::Shared
        } else {
            MTLStorageMode::Managed
        });
        let target_texture = self
            .device
            .newTextureWithDescriptor(&texture_descriptor)
            .context("allocating offscreen render target")?;

        let command_buffer = self.render_frame(scene, &target_texture, size)?;

        // Managed textures require an explicit blit synchronize before the CPU
        // can read back the rendered data. Without this, get_bytes returns
        // stale zeros.
        if !uses_shared_storage {
            let blit = command_buffer
                .blitCommandEncoder()
                .context("creating blit command encoder")?;
            blit.synchronizeResource(ProtocolObject::from_ref(&*target_texture));
            blit.endEncoding();
        }

        command_buffer.commit();
        wait_until_rendered(&command_buffer).context("rendering the offscreen frame")?;

        Ok(target_texture)
    }

    #[cfg(any(test, feature = "bench-support", feature = "test-support"))]
    pub fn render_scene(&mut self, scene: &Scene, size: Size<DevicePixels>) -> Result<()> {
        if size.width.0 <= 0 || size.height.0 <= 0 {
            anyhow::bail!("Invalid size for render_scene: {:?}", size);
        }
        objc2::rc::autoreleasepool(|_| {
            let width = size.width.0 as usize;
            let height = size.height.0 as usize;
            let format = self.drawable_format;
            if self.headless_target_info != Some((width, height, format))
                || self.headless_render_target.is_none()
            {
                if let Some(render_pass) = &mut self.render_pass {
                    render_pass.clear_texture();
                }
                if let Some(old_target) = self.headless_render_target.take() {
                    let mut owned = SmallVec::new();
                    owned.push(old_target);
                    self.retire_pending_resources(PendingResources {
                        _extra_buffers: SmallVec::new(),
                        _owned_textures: owned,
                        _surface_textures: Vec::new(),
                    });
                }
                let texture_descriptor = MTLTextureDescriptor::new();
                unsafe {
                    texture_descriptor.setWidth(width);
                    texture_descriptor.setHeight(height);
                }
                texture_descriptor.setPixelFormat(format);
                texture_descriptor.setUsage(MTLTextureUsage::RenderTarget);
                texture_descriptor.setStorageMode(MTLStorageMode::Private);
                self.headless_render_target = Some(
                    self.device
                        .newTextureWithDescriptor(&texture_descriptor)
                        .context("allocating headless render target")?,
                );
                self.headless_target_info = Some((width, height, format));
            }
            let target_ptr = ptr::from_ref(
                self.headless_render_target
                    .as_deref()
                    .context("retrieving headless render target")?,
            );
            let target = unsafe { &*target_ptr };
            let command_buffer =
                self.render_frame_inner(scene, target, size, size, format, true, true, &[])?;
            command_buffer.commit();
            Ok(())
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_primitives_to_texture(
        &mut self,
        scene: &Scene,
        instance_bindings: &InstanceBindings,
        texture: &ProtocolObject<dyn MTLTexture>,
        texture_size: Size<DevicePixels>,
        viewport_size: Size<DevicePixels>,
        format: MTLPixelFormat,
        keep_bound: bool,
        use_shared_event: bool,
        surface_textures: &mut Vec<CFRetained<CVMetalTexture>>,
        owned_textures: &mut SmallVec<[Retained<ProtocolObject<dyn MTLTexture>>; 4]>,
        writer: &mut InstanceBufferWriter,
        composited: &[CompositedTarget],
    ) -> Result<Retained<ProtocolObject<dyn MTLCommandBuffer>>> {
        self.bind_pipelines_for(format)?;
        let has_pending_uploads = crate::fast::dynamic_textures::has_pending_uploads();
        let use_retained = !use_shared_event
            || has_pending_uploads
            || self.frame_tap.is_some()
            || !scene.surfaces.is_empty();
        let mut encode = || -> Result<Retained<ProtocolObject<dyn MTLCommandBuffer>>> {
            let command_buffer = if use_retained {
                self.command_queue
                    .commandBuffer()
                    .context("creating command buffer")?
            } else {
                self.command_queue
                    .commandBufferWithUnretainedReferences()
                    .context("creating command buffer")?
            };
            let upload_batch = if has_pending_uploads {
                crate::fast::dynamic_textures::encode_uploads(&command_buffer)
            } else {
                None
            };
            crate::fast::layers::raster::rasterize_tiles(
                self,
                scene,
                format,
                &command_buffer,
                writer,
                surface_textures,
                owned_textures,
            )?;
            let mut next_group_texture = 0;
            let group_targets = if scene.groups.is_empty() {
                Vec::new()
            } else {
                self.encode_groups(
                    scene,
                    (format, viewport_size),
                    &command_buffer,
                    writer,
                    surface_textures,
                    owned_textures,
                    &mut next_group_texture,
                    composited,
                )?
            };
            if !self.fast_clip_groups.is_empty() {
                self.fast_clip_groups.clear();
            }
            if !scene.layers.frames.is_empty() {
                self.encode_clip_groups(
                    scene,
                    (format, viewport_size),
                    &command_buffer,
                    writer,
                    surface_textures,
                    owned_textures,
                    &mut next_group_texture,
                )?;
            }
            if self.group_textures.len() > next_group_texture {
                self.group_textures.truncate(next_group_texture);
                self.group_masks.truncate(next_group_texture);
            }
            let pipelines_ptr = Arc::as_ptr(&self.pipelines);
            let pipelines = unsafe { &*pipelines_ptr };
            let encoded = self.encode_pass(
                scene,
                instance_bindings,
                texture,
                texture_size,
                viewport_size,
                [0., 0.],
                clear_to(if self.opaque { 1. } else { 0. }),
                keep_bound,
                &group_targets,
                surface_textures,
                owned_textures,
                &command_buffer,
                pipelines,
                writer,
            );
            if !self.fast_clip_groups.is_empty() {
                self.fast_clip_groups.clear();
            }
            encoded?;
            if let Some(batch) = upload_batch {
                batch.commit(&command_buffer);
            }
            Ok(command_buffer)
        };
        if keep_bound {
            encode()
        } else {
            objc2::rc::autoreleasepool(|_| encode())
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_groups(
        &mut self,
        scene: &Scene,
        (format, window): (MTLPixelFormat, Size<DevicePixels>),
        command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
        writer: &mut InstanceBufferWriter,
        surface_textures: &mut Vec<CFRetained<CVMetalTexture>>,
        owned_textures: &mut SmallVec<[Retained<ProtocolObject<dyn MTLTexture>>; 4]>,
        next_group_texture: &mut usize,
        composited: &[CompositedTarget],
    ) -> Result<Vec<Option<GroupTarget>>> {
        let mut targets = Vec::with_capacity(scene.groups.len());
        for (index, group) in scene.groups.iter().enumerate() {
            let Some(bounds) =
                group_pixel_bounds(group.bounds, window).filter(|_| group.alpha > 0.)
            else {
                targets.push(None);
                continue;
            };
            let content = group.content.borrow();
            let inner = if content.groups.is_empty() {
                Vec::new()
            } else {
                self.encode_groups(
                    &content,
                    (format, window),
                    command_buffer,
                    writer,
                    surface_textures,
                    owned_textures,
                    next_group_texture,
                    &[],
                )?
            };
            if let Some(target) = composited
                .iter()
                .find(|target| target.index == index && target.texture.pixelFormat() == format)
            {
                let bindings = write_instances(&content, writer, &mut self.hsla_cache)?;
                let texture = target.texture.clone();
                let texture_size = size(
                    DevicePixels(texture.width() as i32),
                    DevicePixels(texture.height() as i32),
                );
                let pipelines = self.pipelines.clone();
                self.encode_pass(
                    &content,
                    &bindings,
                    &texture,
                    texture_size,
                    texture_size,
                    target.origin,
                    clear_to(0.),
                    false,
                    &inner,
                    surface_textures,
                    owned_textures,
                    command_buffer,
                    &pipelines,
                    writer,
                )?;
                owned_textures.push(texture);
                self.composited_rendered.push(index);
                targets.push(None);
                continue;
            }
            let bindings = write_instances(&content, writer, &mut self.hsla_cache)?;
            let texture = self.group_texture(*next_group_texture, bounds, format)?;
            *next_group_texture += 1;
            let texture_size = size(
                DevicePixels(texture.width() as i32),
                DevicePixels(texture.height() as i32),
            );
            let pass_origin = [bounds.origin.x.0, bounds.origin.y.0];
            let pipelines = self.pipelines.clone();
            self.encode_pass(
                &content,
                &bindings,
                &texture,
                texture_size,
                texture_size,
                pass_origin,
                clear_to(0.),
                false,
                &inner,
                surface_textures,
                owned_textures,
                command_buffer,
                &pipelines,
                writer,
            )?;
            owned_textures.push(texture.clone());
            let needs_mask = !content.native_views.is_empty()
                || inner.iter().flatten().any(|target| target.mask.is_some());
            let mask = if needs_mask {
                let mask = self.group_mask(*next_group_texture - 1, &texture)?;
                let mask_pipelines = self.mask_pipelines()?;
                self.encode_pass(
                    &content,
                    &bindings,
                    &mask,
                    texture_size,
                    texture_size,
                    pass_origin,
                    clear_to(0.),
                    false,
                    &inner,
                    surface_textures,
                    owned_textures,
                    command_buffer,
                    &mask_pipelines,
                    writer,
                )?;
                owned_textures.push(mask.clone());
                Some(mask)
            } else {
                if let Some(mask) = self.group_masks.get_mut(*next_group_texture - 1) {
                    *mask = None;
                }
                None
            };
            targets.push(Some(GroupTarget {
                texture,
                composite: GroupComposite {
                    bounds,
                    alpha: group.alpha.min(1.),
                    has_mask: u32::from(mask.is_some()),
                    edges: group.scroll_blur.map_or([0.; 4], |blur| {
                        [
                            blur.bounds.top().0,
                            blur.bounds.bottom().0,
                            blur.top.0,
                            blur.bottom.0,
                        ]
                    }),
                    blur_radius: group.scroll_blur.map_or(0., |blur| blur.radius.0),
                },
                mask,
            }));
        }
        Ok(targets)
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_pass(
        &mut self,
        scene: &Scene,
        instance_bindings: &InstanceBindings,
        texture: &ProtocolObject<dyn MTLTexture>,
        texture_size: Size<DevicePixels>,
        viewport_size: Size<DevicePixels>,
        origin: [f32; 2],
        clear: MTLClearColor,
        keep_bound: bool,
        group_targets: &[Option<GroupTarget>],
        surface_textures: &mut Vec<CFRetained<CVMetalTexture>>,
        owned_textures: &mut SmallVec<[Retained<ProtocolObject<dyn MTLTexture>>; 4]>,
        command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
        pipelines: &Pipelines,
        writer: &mut InstanceBufferWriter,
    ) -> Result<()> {
        let is_mask = pipelines.format == MTLPixelFormat::R8Unorm;
        let (clear_color, skip_first_quad) =
            self.fold_pass_clear(scene, viewport_size, origin, is_mask, clear);
        let render_pass = self
            .render_pass
            .get_or_insert_with(|| CachedRenderPass::new(clear_color));
        let command_encoder = render_pass.encoder(
            command_buffer,
            texture,
            texture_size,
            viewport_size,
            clear_color,
            keep_bound,
        )?;
        let has_poly_layers =
            !scene.polychrome_sprites.is_empty() && !scene.layers.frames.is_empty();
        let can_draw_mono = self.frame_caps.can_draw_mono;
        let can_draw_poly_atlas = self.frame_caps.can_draw_poly_atlas;
        let can_draw_poly = can_draw_poly_atlas || has_poly_layers;
        let simple_primitives = scene.shadows.is_empty()
            && scene.underlines.is_empty()
            && scene.subpixel_sprites.is_empty()
            && scene.paths.is_empty()
            && scene.surfaces.is_empty()
            && scene.native_views.is_empty()
            && scene.groups.is_empty();
        let encoded = if simple_primitives
            && !has_poly_layers
            && (!can_draw_mono || scene.monochrome_sprites.is_empty())
            && (!can_draw_poly || scene.polychrome_sprites.is_empty())
        {
            if !scene.layers.frames.is_empty() {
                self.fast_layers.note_composited(scene);
            }
            let quads = if skip_first_quad && !scene.quads.is_empty() {
                &scene.quads[1..]
            } else {
                scene.quads.as_slice()
            };
            uber::Run::draw_quads_direct(
                quads,
                &command_encoder,
                writer,
                pipelines,
                self.shared,
                viewport_size,
                origin,
                &mut self.hsla_cache,
                &mut self.uber_extras,
            )
        } else if simple_primitives
            && (!can_draw_mono || scene.monochrome_sprites.is_empty())
            && scene.polychrome_sprites.len() == 1
            && let Some(frame) =
                crate::fast::rounded_clip::group(scene, scene.polychrome_sprites[0].tile.texture_id)
            && let Some(child) = frame.content.scene()
            && child.shadows.is_empty()
            && child.underlines.is_empty()
            && child.subpixel_sprites.is_empty()
            && child.paths.is_empty()
            && child.surfaces.is_empty()
            && child.native_views.is_empty()
            && child.groups.is_empty()
            && (!can_draw_poly_atlas || child.polychrome_sprites.is_empty())
            && (!can_draw_mono || child.monochrome_sprites.is_empty())
            && child.layers.frames.iter().all(|f| f.key.0 == u32::MAX)
            && let Ok(radii) = crate::fast::rounded_clip::vertical_radii(child)
        {
            self.fast_layers.note_composited(scene);
            let quads = if skip_first_quad && !scene.quads.is_empty() {
                &scene.quads[1..]
            } else {
                scene.quads.as_slice()
            };
            let sprite = &scene.polychrome_sprites[0];
            let split = quads.partition_point(|q| q.order <= sprite.order);
            let clip = crate::fast::rounded_clip::Clip::new(sprite, radii);
            uber::Run::draw_single_clip_quads_direct(
                &quads[..split],
                &child.quads,
                &quads[split..],
                clip,
                &command_encoder,
                writer,
                pipelines,
                self.shared,
                viewport_size,
                origin,
                &mut self.hsla_cache,
                &mut self.uber_extras,
            )
        } else {
            let mut state = EncoderState::new(&command_encoder, false);
            let mut clips = SmallVec::new();
            self.encode_batches(
                scene,
                instance_bindings,
                writer,
                (viewport_size, origin),
                &mut state,
                group_targets,
                surface_textures,
                owned_textures,
                pipelines,
                &mut clips,
                skip_first_quad,
            )
        };
        command_encoder.endEncoding();
        if !keep_bound && let Some(render_pass) = &mut self.render_pass {
            render_pass.clear_texture();
        }
        encoded
    }

    fn group_texture(
        &mut self,
        index: usize,
        bounds: Bounds<ScaledPixels>,
        format: MTLPixelFormat,
    ) -> Result<Retained<ProtocolObject<dyn MTLTexture>>> {
        let width = bounds.size.width.0.ceil() as usize;
        let height = bounds.size.height.0.ceil() as usize;
        if let Some(texture) = self.group_textures.get(index)
            && texture.width() >= width
            && texture.height() >= height
            && texture.pixelFormat() == format
            && texture.width() * texture.height()
                <= 4 * width.max(GROUP_TEXTURE_STEP) * height.max(GROUP_TEXTURE_STEP)
        {
            return Ok(texture.clone());
        }
        let descriptor = MTLTextureDescriptor::new();
        unsafe {
            descriptor.setWidth(width.next_multiple_of(GROUP_TEXTURE_STEP));
            descriptor.setHeight(height.next_multiple_of(GROUP_TEXTURE_STEP));
        }
        descriptor.setPixelFormat(format);
        descriptor.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
        descriptor.setStorageMode(MTLStorageMode::Private);
        let texture = self
            .device
            .newTextureWithDescriptor(&descriptor)
            .context("allocating opacity group texture")?;
        if index < self.group_textures.len() {
            self.group_textures[index] = texture.clone();
        } else {
            self.group_textures.push(texture.clone());
        }
        Ok(texture)
    }

    fn draw_group(
        &self,
        pipelines: &GroupPipelines,
        target: &GroupTarget,
        state: &mut EncoderState,
    ) {
        let draws: &[&Retained<ProtocolObject<dyn MTLRenderPipelineState>>] =
            if target.mask.is_some() {
                &[&pipelines.erase, &pipelines.add]
            } else {
                &[&pipelines.single]
            };
        let mask = target.mask.as_ref().unwrap_or(&target.texture);
        state.invalidate_group_state();
        unsafe {
            state.encoder.setVertexBytes_length_atIndex(
                ptr::NonNull::from(&target.composite).cast(),
                mem::size_of::<GroupComposite>(),
                GroupInputIndex::Group as usize,
            );
            state.encoder.setFragmentTexture_atIndex(
                Some(&target.texture),
                GroupInputIndex::Texture as usize,
            );
            state
                .encoder
                .setFragmentTexture_atIndex(Some(mask), GroupInputIndex::Mask as usize);
        }
        for pipeline in draws {
            state.pipeline(pipeline);
            unsafe {
                state.encoder.drawPrimitives_vertexStart_vertexCount(
                    MTLPrimitiveType::TriangleStrip,
                    0,
                    4,
                );
            }
        }
    }

    #[allow(missing_docs)]
    pub fn prewarm_optional_pipelines(&mut self) -> Result<()> {
        self.track_pipeline_builds(|this| {
            this.shared.prewarm_optional_pipelines(this.drawable_format)
        })
    }

    fn mask_pipelines(&mut self) -> Result<Arc<Pipelines>> {
        if let Some(pipelines) = &self.mask_pipelines {
            return Ok(pipelines.clone());
        }
        let pipelines = self.shared.pipelines(MTLPixelFormat::R8Unorm)?;
        self.mask_pipelines = Some(pipelines.clone());
        Ok(pipelines)
    }

    fn group_mask(
        &mut self,
        index: usize,
        texture: &ProtocolObject<dyn MTLTexture>,
    ) -> Result<Retained<ProtocolObject<dyn MTLTexture>>> {
        if let Some(Some(mask)) = self.group_masks.get(index)
            && mask.width() == texture.width()
            && mask.height() == texture.height()
        {
            return Ok(mask.clone());
        }
        let descriptor = MTLTextureDescriptor::new();
        unsafe {
            descriptor.setWidth(texture.width());
            descriptor.setHeight(texture.height());
        }
        descriptor.setPixelFormat(MTLPixelFormat::R8Unorm);
        descriptor.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
        descriptor.setStorageMode(MTLStorageMode::Private);
        let mask = self
            .device
            .newTextureWithDescriptor(&descriptor)
            .context("allocating opacity group mask")?;
        if self.group_masks.len() <= index {
            self.group_masks.resize(index + 1, None);
        }
        self.group_masks[index] = Some(mask.clone());
        Ok(mask)
    }

    fn draw_native_views(
        &self,
        pipelines: &Pipelines,
        native_views: Range<usize>,
        instance_bindings: &InstanceBindings,
        state: &mut EncoderState<'_>,
    ) -> Result<()> {
        if native_views.is_empty() {
            return Ok(());
        }

        state.pipeline(pipelines.lazy(
            self.shared,
            &pipelines.native_views,
            "native_view",
            true,
            state.clipped,
        )?);
        state.vertex(
            SurfaceInputIndex::Surfaces as usize,
            *instance_bindings.native_views,
        );
        state.draw(native_views);
        Ok(())
    }

    fn draw_path_tiles(
        &self,
        pipelines: &Pipelines,
        tiles: Range<usize>,
        instance_bindings: &InstanceBindings,
        state: &mut EncoderState<'_>,
    ) -> Result<()> {
        if tiles.is_empty() {
            return Ok(());
        }

        state.pipeline(pipelines.path_tiles(self.shared, state.clipped)?);
        state.vertex(
            PathTileInputIndex::Tiles as usize,
            *instance_bindings.path_tiles,
        );
        state.vertex(
            PathTileInputIndex::Paints as usize,
            *instance_bindings.path_paints,
        );
        state.fragment(
            PathTileInputIndex::Tiles as usize,
            *instance_bindings.path_tiles,
        );
        state.fragment(
            PathTileInputIndex::Curves as usize,
            *instance_bindings.path_curves,
        );
        state.fragment(
            PathTileInputIndex::Paints as usize,
            *instance_bindings.path_paints,
        );
        state.draw(tiles);
        Ok(())
    }

    fn video_texture_cache(&mut self) -> Result<&CVMetalTextureCache> {
        if let Some(ref cache) = self.core_video_texture_cache {
            return Ok(cache);
        }
        let mut cache = ptr::null_mut();
        let status = unsafe {
            CVMetalTextureCache::create(
                None,
                None,
                &self.device,
                None,
                ptr::NonNull::from(&mut cache),
            )
        };
        anyhow::ensure!(
            status == kCVReturnSuccess,
            "creating CoreVideo Metal texture cache: status {status}"
        );
        let cache = ptr::NonNull::new(cache).context("retrieving CoreVideo Metal texture cache")?;
        Ok(self
            .core_video_texture_cache
            .insert(unsafe { CFRetained::from_raw(cache) }))
    }

    fn draw_surfaces(
        &mut self,
        pipelines: &Pipelines,
        surfaces: &[PaintSurface],
        first_surface: usize,
        instance_bindings: &InstanceBindings,
        state: &mut EncoderState<'_>,
        surface_textures: &mut Vec<CFRetained<CVMetalTexture>>,
    ) -> Result<()> {
        if surfaces.is_empty() {
            return Ok(());
        }

        state.pipeline(pipelines.lazy(
            self.shared,
            &pipelines.surfaces,
            "surface",
            false,
            state.clipped,
        )?);
        state.vertex(
            SurfaceInputIndex::Surfaces as usize,
            *instance_bindings.surfaces,
        );
        state.invalidate_surface_state();

        let cache = self.video_texture_cache()?;
        for (index, surface) in surfaces.iter().enumerate() {
            let image_buffer = &surface.image_buffer;
            let pixel_format = CVPixelBufferGetPixelFormatType(image_buffer);
            anyhow::ensure!(
                pixel_format == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
                "unsupported surface pixel format: {pixel_format:#x}"
            );

            let plane_texture = |plane, format| -> Result<CFRetained<CVMetalTexture>> {
                let width = CVPixelBufferGetWidthOfPlane(image_buffer, plane);
                let height = CVPixelBufferGetHeightOfPlane(image_buffer, plane);
                let mut texture = ptr::null_mut();
                let status = unsafe {
                    CVMetalTextureCache::create_texture_from_image(
                        None,
                        cache,
                        image_buffer,
                        None,
                        format,
                        width,
                        height,
                        plane,
                        ptr::NonNull::from(&mut texture),
                    )
                };
                anyhow::ensure!(
                    status == kCVReturnSuccess,
                    "creating CoreVideo Metal texture for plane {plane}: status {status}"
                );
                let texture =
                    ptr::NonNull::new(texture).context("retrieving CoreVideo Metal texture")?;
                Ok(unsafe { CFRetained::from_raw(texture) })
            };
            let y_texture = plane_texture(0, MTLPixelFormat::R8Unorm)?;
            let cb_cr_texture = plane_texture(1, MTLPixelFormat::RG8Unorm)?;
            let y_metal_texture =
                CVMetalTextureGetTexture(&y_texture).context("retrieving luma Metal texture")?;
            let cb_cr_metal_texture = CVMetalTextureGetTexture(&cb_cr_texture)
                .context("retrieving chroma Metal texture")?;

            unsafe {
                state.encoder.setFragmentTexture_atIndex(
                    Some(&y_metal_texture),
                    SurfaceInputIndex::YTexture as usize,
                );
                state.encoder.setFragmentTexture_atIndex(
                    Some(&cb_cr_metal_texture),
                    SurfaceInputIndex::CbCrTexture as usize,
                );
            }
            surface_textures.extend([y_texture, cb_cr_texture]);

            unsafe {
                state
                    .encoder
                    .drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                        MTLPrimitiveType::TriangleStrip,
                        0,
                        4,
                        1,
                        first_surface + index,
                    );
            }
        }
        Ok(())
    }
}

fn clear_to(alpha: f64) -> MTLClearColor {
    MTLClearColor {
        red: 0.,
        green: 0.,
        blue: 0.,
        alpha,
    }
}

#[cfg(any(test, feature = "bench-support", feature = "test-support"))]
fn read_texture_bytes(texture: &ProtocolObject<dyn MTLTexture>) -> Result<(u32, u32, Vec<u8>)> {
    let width = texture.width() as u32;
    let height = texture.height() as u32;
    let bytes_per_row = width as usize * drawable_bytes_per_pixel(texture.pixelFormat())?;
    let mut pixels = vec![0u8; height as usize * bytes_per_row];

    let region = MTLRegion {
        origin: MTLOrigin { x: 0, y: 0, z: 0 },
        size: MTLSize {
            width: width as usize,
            height: height as usize,
            depth: 1,
        },
    };
    unsafe {
        texture.getBytes_bytesPerRow_fromRegion_mipmapLevel(
            ptr::NonNull::from(pixels.as_mut_slice()).cast(),
            bytes_per_row,
            region,
            0,
        );
    }
    Ok((width, height, pixels))
}

#[cfg(any(test, feature = "bench-support", feature = "test-support"))]
fn read_texture_to_image(texture: &ProtocolObject<dyn MTLTexture>) -> Result<RgbaImage> {
    let (width, height, mut pixels) = read_texture_bytes(texture)?;
    if texture.pixelFormat() == MTLPixelFormat::BGRA8Unorm {
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
    } else {
        pixels = drawable_pixels_to_rgba8(texture.pixelFormat(), &pixels)?;
    }
    RgbaImage::from_raw(width, height, pixels).context("creating RGBA image from pixel data")
}

#[cfg(any(test, feature = "bench-support", feature = "test-support"))]
fn read_texture_to_float_image(texture: &ProtocolObject<dyn MTLTexture>) -> Result<Rgba32FImage> {
    let (width, height, pixels) = read_texture_bytes(texture)?;
    let pixels = drawable_pixels_to_rgba_f32(texture.pixelFormat(), &pixels)?;
    Rgba32FImage::from_raw(width, height, pixels)
        .context("creating a float RGBA image from pixel data")
}

type Pipeline = Retained<ProtocolObject<dyn MTLRenderPipelineState>>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum UberTier {
    Solid,
    Shape,
    Full,
}

struct Pipelines {
    format: MTLPixelFormat,
    building: Mutex<()>,
    path_tiles: [OnceLock<Pipeline>; 2],
    solid_uber: [OnceLock<Pipeline>; 2],
    shape_uber: [OnceLock<Pipeline>; 2],
    uber: [OnceLock<Pipeline>; 2],
    surfaces: [OnceLock<Pipeline>; 2],
    native_views: [OnceLock<Pipeline>; 2],
    groups: OnceLock<GroupPipelines>,
}

struct GroupPipelines {
    single: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    erase: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    add: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
}

impl GroupPipelines {
    fn new(
        device: &ProtocolObject<dyn MTLDevice>,
        library: &ProtocolObject<dyn MTLLibrary>,
        format: MTLPixelFormat,
        mask: bool,
    ) -> Result<Self> {
        let build = |label: &str, fragment: &str, blend: Blend| {
            build_pipeline_state(
                device,
                library,
                label,
                "group_vertex",
                fragment,
                format,
                blend,
                None,
            )
        };
        let erase = build("group_erase", "group_erase_fragment", Blend::Erase)?;
        if mask {
            return Ok(Self {
                single: erase.clone(),
                erase,
                add: build("mask_group_add", "group_mask_add_fragment", Blend::Add)?,
            });
        }
        Ok(Self {
            single: build("groups", "group_fragment", Blend::Premultiplied)?,
            erase,
            add: build("group_add", "group_fragment", Blend::Add)?,
        })
    }
}

impl Pipelines {
    fn new(format: MTLPixelFormat) -> Self {
        Self {
            format,
            building: Mutex::new(()),
            path_tiles: Default::default(),
            solid_uber: Default::default(),
            shape_uber: Default::default(),
            uber: Default::default(),
            surfaces: Default::default(),
            native_views: Default::default(),
            groups: OnceLock::new(),
        }
    }

    #[inline(always)]
    fn uber_tier(&self, shared: &SharedMetal, tier: UberTier, clipped: bool) -> Result<&Pipeline> {
        let idx = usize::from(clipped);
        let (slot, label, vertex, fragment) = match tier {
            UberTier::Solid => (
                &self.solid_uber[idx],
                if clipped {
                    "solid_uber_clipped"
                } else {
                    "solid_uber"
                },
                "solid_uber_vertex",
                "solid_uber_fragment",
            ),
            UberTier::Shape => (
                &self.shape_uber[idx],
                if clipped {
                    "shape_uber_clipped"
                } else {
                    "shape_uber"
                },
                "uber_vertex",
                "shape_uber_fragment",
            ),
            UberTier::Full => (
                &self.uber[idx],
                if clipped { "uber_clipped" } else { "uber" },
                "uber_vertex",
                "uber_fragment",
            ),
        };
        if let Some(pipeline) = slot.get() {
            return Ok(pipeline);
        }
        initialize_under(&self.building, slot, || {
            let blend = if self.format == MTLPixelFormat::R8Unorm {
                Blend::Erase
            } else {
                Blend::SourceOver
            };
            build_pipeline_state(
                &shared.device,
                &shared.library,
                label,
                vertex,
                fragment,
                self.format,
                blend,
                Some(clipped),
            )
        })
    }

    fn path_tiles(&self, shared: &SharedMetal, clipped: bool) -> Result<&Pipeline> {
        self.lazy(shared, &self.path_tiles, "path_tile", false, clipped)
    }

    fn groups(&self, shared: &SharedMetal) -> Result<&GroupPipelines> {
        initialize_under(&self.building, &self.groups, || {
            GroupPipelines::new(
                &shared.device,
                &shared.library,
                self.format,
                self.format == MTLPixelFormat::R8Unorm,
            )
        })
    }

    fn lazy<'a>(
        &self,
        shared: &SharedMetal,
        slot: &'a [OnceLock<Pipeline>; 2],
        name: &str,
        native: bool,
        clipped: bool,
    ) -> Result<&'a Pipeline> {
        initialize_under(&self.building, &slot[usize::from(clipped)], || {
            let mask = self.format == MTLPixelFormat::R8Unorm;
            let blend = if mask == native {
                Blend::SourceOver
            } else {
                Blend::Erase
            };
            build_pipeline_state(
                &shared.device,
                &shared.library,
                name,
                &format!("{name}_vertex"),
                &format!("{name}_fragment"),
                self.format,
                blend,
                Some(clipped),
            )
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Blend {
    Off,
    SourceOver,
    Premultiplied,
    Add,
    Erase,
}

impl Blend {
    fn source_factors(self) -> (MTLBlendFactor, MTLBlendFactor) {
        match self {
            Blend::Off | Blend::SourceOver => (MTLBlendFactor::SourceAlpha, MTLBlendFactor::One),
            Blend::Premultiplied | Blend::Add => (MTLBlendFactor::One, MTLBlendFactor::One),
            Blend::Erase => (MTLBlendFactor::Zero, MTLBlendFactor::Zero),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_pipeline_state(
    device: &ProtocolObject<dyn MTLDevice>,
    library: &ProtocolObject<dyn MTLLibrary>,
    label: &str,
    vertex_fn_name: &str,
    fragment_fn_name: &str,
    pixel_format: MTLPixelFormat,
    blend: Blend,
    clipped: Option<bool>,
) -> Result<Retained<ProtocolObject<dyn MTLRenderPipelineState>>> {
    let vertex_fn = library
        .newFunctionWithName(&NSString::from_str(vertex_fn_name))
        .with_context(|| format!("locating vertex function {vertex_fn_name}"))?;
    let name = NSString::from_str(fragment_fn_name);
    let fragment_fn = if let Some(clipped) = clipped {
        const MTL_DATA_TYPE_BOOL: usize = 53;
        let constants: Retained<objc2::runtime::AnyObject> =
            unsafe { objc2::msg_send![objc2::class!(MTLFunctionConstantValues), new] };
        let _: () = unsafe {
            objc2::msg_send![&*constants, setConstantValue: ptr::from_ref(&clipped).cast::<std::ffi::c_void>(),
                type: MTL_DATA_TYPE_BOOL, atIndex: 0usize]
        };
        let library: &objc2::runtime::AnyObject = library.as_ref();
        let function: Result<
            Retained<ProtocolObject<dyn objc2_metal::MTLFunction>>,
            Retained<objc2_foundation::NSError>,
        > = unsafe {
            objc2::msg_send![library, newFunctionWithName: &*name, constantValues: &*constants, error: _]
        };
        function.with_context(|| {
            format!("specializing {fragment_fn_name} for rounded clips={clipped}")
        })?
    } else {
        library
            .newFunctionWithName(&name)
            .with_context(|| format!("locating fragment function {fragment_fn_name}"))?
    };

    let descriptor = MTLRenderPipelineDescriptor::new();
    descriptor.setLabel(Some(&NSString::from_str(label)));
    descriptor.setVertexFunction(Some(vertex_fn.as_ref()));
    descriptor.setFragmentFunction(Some(fragment_fn.as_ref()));
    // SAFETY: Index zero is within the pipeline's color attachment array.
    let color_attachment = unsafe { descriptor.colorAttachments().objectAtIndexedSubscript(0) };
    color_attachment.setPixelFormat(pixel_format);
    color_attachment.setBlendingEnabled(blend != Blend::Off);
    color_attachment.setRgbBlendOperation(MTLBlendOperation::Add);
    color_attachment.setAlphaBlendOperation(MTLBlendOperation::Add);
    let (source_rgb, source_alpha) = blend.source_factors();
    color_attachment.setSourceRGBBlendFactor(source_rgb);
    color_attachment.setSourceAlphaBlendFactor(source_alpha);
    let destination = if blend == Blend::Add {
        MTLBlendFactor::One
    } else {
        MTLBlendFactor::OneMinusSourceAlpha
    };
    color_attachment.setDestinationRGBBlendFactor(destination);
    color_attachment.setDestinationAlphaBlendFactor(destination);
    crate::fast::rounded_clip::configure_native_hole_blend(label, &color_attachment);

    let pipeline = pipeline_archive::build(device, &descriptor, shader_source())
        .with_context(|| format!("creating {label} render pipeline"))?;
    THREAD_PIPELINE_BUILDS.set(THREAD_PIPELINE_BUILDS.get() + 1);
    Ok(pipeline)
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct PassUniforms {
    pub(crate) inv_viewport: [f32; 2],
    pub(crate) pass_origin: [f32; 2],
    pub(crate) inv_tex_sizes: [[f32; 2]; 9],
    pub(crate) extra_base: u32,
    pub(crate) pad: u32,
}

impl Default for PassUniforms {
    fn default() -> Self {
        Self {
            inv_viewport: [0.; 2],
            pass_origin: [0.; 2],
            inv_tex_sizes: [[1.0, 1.0]; 9],
            extra_base: 0,
            pad: 0,
        }
    }
}

impl PassUniforms {
    pub(crate) fn for_pass(viewport_size: Size<DevicePixels>, origin: [f32; 2]) -> Self {
        Self {
            inv_viewport: [
                2.0 / viewport_size.width.0 as f32,
                -2.0 / viewport_size.height.0 as f32,
            ],
            pass_origin: origin,
            inv_tex_sizes: [[1.0, 1.0]; 9],
            extra_base: 0,
            pad: 0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct BufferBinding {
    pub(crate) buffer: *const ProtocolObject<dyn MTLBuffer>,
    pub(crate) offset: usize,
}

#[derive(Default)]
pub(crate) struct InstanceSlot(Option<BufferBinding>);

impl std::ops::Deref for InstanceSlot {
    type Target = BufferBinding;

    fn deref(&self) -> &Self::Target {
        self.0
            .as_ref()
            .expect("nonempty draw requires uploaded instances")
    }
}

#[derive(Default)]
pub(crate) struct InstanceBindings {
    path_tiles: InstanceSlot,
    path_curves: InstanceSlot,
    path_paints: InstanceSlot,
    surfaces: InstanceSlot,
    native_views: InstanceSlot,
}

pub(crate) fn write_instances(
    scene: &Scene,
    writer: &mut InstanceBufferWriter,
    hsla_cache: &mut uber::HslaCache,
) -> Result<InstanceBindings> {
    if scene.paths.is_empty() && scene.surfaces.is_empty() && scene.native_views.is_empty() {
        return Ok(InstanceBindings::default());
    }
    let (path_paints, path_curves, path_tiles) = writer.write_paths(&scene.paths, hsla_cache)?;
    Ok(InstanceBindings {
        path_tiles,
        path_curves,
        path_paints,
        surfaces: writer.write_iter(scene.surfaces.iter().map(|surface| SurfaceBounds {
            bounds: surface.bounds,
            content_mask: surface.content_mask,
        }))?,
        native_views: writer.write_iter(scene.native_views.iter().map(|native_view| {
            NativeViewBounds {
                bounds: if native_view.round_visible_clip {
                    native_view
                        .bounds
                        .intersect(&native_view.content_mask.bounds)
                } else {
                    native_view.bounds
                },
                content_mask: native_view.content_mask,
                opacity: erased_opacity(native_view.opacity),
                hole_corner_radii: native_view.hole_corner_radii,
            }
        }))?,
    })
}

fn alloc_ring_buffer(
    device: &ProtocolObject<dyn MTLDevice>,
    size: usize,
    unified_memory: bool,
) -> Result<Retained<ProtocolObject<dyn MTLBuffer>>> {
    let options = if unified_memory {
        MTLResourceOptions::StorageModeShared
    } else {
        MTLResourceOptions::StorageModeManaged
    };
    device
        .newBufferWithLength_options(size, options)
        .with_context(|| format!("allocating {size}-byte instance ring buffer"))
}

struct RingCompletion {
    in_flight: [AtomicU64; RING_SLOTS / 64],
}

impl RingCompletion {
    fn new() -> Self {
        Self {
            in_flight: std::array::from_fn(|_| AtomicU64::new(0)),
        }
    }

    #[inline(always)]
    fn set(&self, slot: usize) {
        self.in_flight[slot >> 6].fetch_or(1u64 << (slot & 63), Ordering::Release);
    }

    #[inline(always)]
    fn clear(&self, slot: usize) {
        self.in_flight[slot >> 6].fetch_and(!(1u64 << (slot & 63)), Ordering::Release);
    }

    #[inline(always)]
    fn load_masks(&self) -> ([u64; RING_SLOTS / 64], bool) {
        let mut masks = [0u64; RING_SLOTS / 64];
        let mut any = 0u64;
        for (dst, src) in masks.iter_mut().zip(&self.in_flight) {
            let v = src.load(Ordering::Acquire);
            *dst = v;
            any |= v;
        }
        (masks, any != 0)
    }
}

#[derive(Clone, Copy, Default)]
struct RingSlot {
    start: usize,
    generation: u64,
    event_seq: u64,
}

struct FrameCompletion {
    ring_completion: Arc<RingCompletion>,
    ring_slot: Option<u8>,
    _ring_buffer: Option<Retained<ProtocolObject<dyn MTLBuffer>>>,
    atlas: Arc<MetalAtlas>,
    atlas_serial: u64,
    _target: Retained<ProtocolObject<dyn MTLTexture>>,
}

impl Drop for FrameCompletion {
    fn drop(&mut self) {
        if let Some(slot) = self.ring_slot {
            self.ring_completion.clear(slot as usize);
        }
        self.atlas.gpu_reads_ref().finish(self.atlas_serial);
    }
}

struct InstanceRing {
    buffer: Option<Retained<ProtocolObject<dyn MTLBuffer>>>,
    ptr: *mut u8,
    capacity: usize,
    generation: u64,
    write_offset: usize,
    slots: Box<[RingSlot]>,
    head: usize,
    tail: usize,
    untracked_start: usize,
    untracked_bytes: usize,
    has_classic_in_flight: bool,
    completion: Arc<RingCompletion>,
}

impl InstanceRing {
    fn new() -> Self {
        Self {
            buffer: None,
            ptr: ptr::null_mut(),
            capacity: 0,
            generation: 0,
            write_offset: 0,
            slots: vec![RingSlot::default(); RING_SLOTS].into_boxed_slice(),
            head: 0,
            tail: 0,
            untracked_start: 0,
            untracked_bytes: 0,
            has_classic_in_flight: false,
            completion: Arc::new(RingCompletion::new()),
        }
    }

    #[inline(always)]
    fn has_untracked(&self) -> bool {
        self.untracked_start != self.tail
    }

    fn can_release(&self) -> bool {
        self.buffer.is_some() && !self.completion.load_masks().1
    }

    fn release(&mut self) -> Option<Retained<ProtocolObject<dyn MTLBuffer>>> {
        let buffer = self.buffer.take()?;
        self.ptr = ptr::null_mut();
        self.capacity = 0;
        self.write_offset = 0;
        self.head = self.tail;
        self.untracked_start = self.tail;
        self.untracked_bytes = 0;
        self.has_classic_in_flight = false;
        Some(buffer)
    }

    #[inline(always)]
    fn should_signal(&self, writer: &InstanceBufferWriter) -> bool {
        if writer.overflow
            || writer.generation != self.generation
            || writer.pre_wrap_range.is_some()
        {
            return true;
        }
        let frame_bytes = writer.offset.saturating_sub(writer.cur_start);
        self.tail.wrapping_sub(self.untracked_start) >= 15
            || self.untracked_bytes + frame_bytes >= self.capacity / 2
            || self.tail.wrapping_sub(self.head) >= RING_SLOTS - 8
    }

    #[inline(always)]
    fn stamp_untracked(&mut self, event_seq: u64) {
        let mut cursor = self.untracked_start;
        while cursor != self.tail {
            self.slots[cursor & (RING_SLOTS - 1)].event_seq = event_seq;
            cursor = cursor.wrapping_add(1);
        }
        self.untracked_start = self.tail;
        self.untracked_bytes = 0;
    }

    #[inline(always)]
    fn commit_frame_untracked(&mut self, writer: InstanceBufferWriter) {
        Self::flush_managed(&writer);
        let wrote_current = writer.has_written_current_buffer && writer.offset > writer.cur_start;
        self.buffer = Some(writer.buffer);
        if wrote_current {
            let slot_idx = self.tail & (RING_SLOTS - 1);
            self.slots[slot_idx] = RingSlot {
                start: writer.cur_start,
                generation: writer.generation,
                event_seq: u64::MAX,
            };
            self.tail = self.tail.wrapping_add(1);
            self.untracked_bytes += writer.offset - writer.cur_start;
            self.write_offset = writer.offset;
        }
    }

    #[inline(always)]
    fn needs_event_poll(&self, estimated_bytes: usize) -> bool {
        if self.buffer.is_none() || self.head == self.tail {
            return false;
        }
        if self.tail.wrapping_sub(self.head) >= RING_SLOTS / 2 {
            return true;
        }
        let mut oldest_start = None;
        let mut cursor = self.head;
        while cursor != self.tail {
            let slot = self.slots[cursor & (RING_SLOTS - 1)];
            if slot.generation == self.generation {
                oldest_start = Some(slot.start);
                break;
            }
            cursor = cursor.wrapping_add(1);
        }
        let next = self
            .write_offset
            .next_multiple_of(INSTANCE_BUFFER_ALIGNMENT);
        match oldest_start {
            None => false,
            Some(oldest) if self.write_offset > oldest => {
                next + estimated_bytes > self.capacity && estimated_bytes > oldest
            }
            Some(oldest) => next + estimated_bytes > oldest,
        }
    }

    #[inline(always)]
    fn begin_frame(
        &mut self,
        device: &ProtocolObject<dyn MTLDevice>,
        unified_memory: bool,
        event_completed: Option<u64>,
    ) -> Result<InstanceBufferWriter> {
        if self.buffer.is_none() {
            let buffer = alloc_ring_buffer(device, INITIAL_RING_SIZE, unified_memory)?;
            self.ptr = buffer.contents().as_ptr().cast::<u8>();
            self.capacity = INITIAL_RING_SIZE;
            self.buffer = Some(buffer);
        }
        let classic_sampled = self.has_classic_in_flight;
        let masks = if classic_sampled {
            let (m, any) = self.completion.load_masks();
            if !any {
                self.has_classic_in_flight = false;
            }
            m
        } else {
            [0; RING_SLOTS / 64]
        };
        if event_completed.is_some() || classic_sampled {
            let completed = event_completed.unwrap_or(0);
            while self.head != self.tail {
                let idx = self.head & (RING_SLOTS - 1);
                let slot = self.slots[idx];
                let done = if slot.event_seq != 0 {
                    event_completed.is_some() && slot.event_seq <= completed
                } else {
                    (masks[idx >> 6] & (1u64 << (idx & 63))) == 0
                };
                if !done {
                    break;
                }
                self.head = self.head.wrapping_add(1);
            }
        }

        if self.tail.wrapping_sub(self.head) >= RING_SLOTS {
            let buffer = alloc_ring_buffer(device, self.capacity, unified_memory)?;
            let ptr = buffer.contents().as_ptr().cast::<u8>();
            return Ok(InstanceBufferWriter {
                device: ptr::from_ref(device),
                unified_memory,
                buffer,
                ptr,
                capacity: self.capacity,
                generation: self.generation,
                cur_start: 0,
                offset: 0,
                free_limit: self.capacity,
                wrap_limit: 0,
                pre_wrap_range: None,
                has_written_current_buffer: false,
                extra_buffers: SmallVec::new(),
                overflow: true,
            });
        }

        let mut oldest_start = None;
        let mut cursor = self.head;
        while cursor != self.tail {
            let slot = self.slots[cursor & (RING_SLOTS - 1)];
            if slot.generation == self.generation {
                oldest_start = Some(slot.start);
                break;
            }
            cursor = cursor.wrapping_add(1);
        }

        let (start_offset, free_limit, wrap_limit) = match oldest_start {
            None => {
                self.write_offset = 0;
                (0, self.capacity, 0)
            }
            Some(oldest) if self.write_offset > oldest => {
                (self.write_offset, self.capacity, oldest)
            }
            Some(oldest) => (self.write_offset, oldest, 0),
        };

        let buffer = self.buffer.take().expect("ring buffer present");
        Ok(InstanceBufferWriter {
            device: ptr::from_ref(device),
            unified_memory,
            buffer,
            ptr: self.ptr,
            capacity: self.capacity,
            generation: self.generation,
            cur_start: start_offset,
            offset: start_offset,
            free_limit,
            wrap_limit,
            pre_wrap_range: None,
            has_written_current_buffer: false,
            extra_buffers: SmallVec::new(),
            overflow: false,
        })
    }

    #[inline(always)]
    fn flush_managed(writer: &InstanceBufferWriter) {
        if !writer.unified_memory {
            if let Some((start, end)) = writer.pre_wrap_range {
                writer.buffer.didModifyRange(NSRange {
                    location: start,
                    length: end - start,
                });
            }
            if writer.offset > writer.cur_start {
                writer.buffer.didModifyRange(NSRange {
                    location: writer.cur_start,
                    length: writer.offset - writer.cur_start,
                });
            }
        }
    }

    #[inline(always)]
    fn commit_frame_event(
        &mut self,
        mut writer: InstanceBufferWriter,
        event_seq: u64,
    ) -> SmallVec<[Retained<ProtocolObject<dyn MTLBuffer>>; 1]> {
        Self::flush_managed(&writer);
        let wrote_current = writer.has_written_current_buffer
            && (writer.pre_wrap_range.is_some() || writer.offset > writer.cur_start);

        if writer.overflow {
            if wrote_current {
                writer.extra_buffers.push(writer.buffer);
            }
            return writer.extra_buffers;
        }

        if writer.generation != self.generation {
            self.ptr = writer.ptr;
            self.capacity = writer.capacity;
            self.generation = writer.generation;
            self.write_offset = 0;
        }
        self.buffer = Some(writer.buffer);

        if wrote_current {
            let slot_idx = self.tail & (RING_SLOTS - 1);
            let slot_start = writer
                .pre_wrap_range
                .map_or(writer.cur_start, |(start, _)| start);
            self.slots[slot_idx] = RingSlot {
                start: slot_start,
                generation: writer.generation,
                event_seq,
            };
            self.tail = self.tail.wrapping_add(1);
            self.write_offset = writer.offset;
        }
        self.stamp_untracked(event_seq);

        writer.extra_buffers
    }

    #[allow(clippy::type_complexity)]
    fn commit_frame(
        &mut self,
        writer: InstanceBufferWriter,
    ) -> (
        Option<u8>,
        Option<Retained<ProtocolObject<dyn MTLBuffer>>>,
        SmallVec<[Retained<ProtocolObject<dyn MTLBuffer>>; 1]>,
    ) {
        Self::flush_managed(&writer);
        let wrote_current = writer.has_written_current_buffer
            && (writer.pre_wrap_range.is_some() || writer.offset > writer.cur_start);

        if writer.overflow {
            let retained = wrote_current.then_some(writer.buffer);
            return (None, retained, writer.extra_buffers);
        }

        let retained = wrote_current.then(|| writer.buffer.clone());
        if writer.generation != self.generation {
            self.ptr = writer.ptr;
            self.capacity = writer.capacity;
            self.generation = writer.generation;
            self.write_offset = 0;
        }
        self.buffer = Some(writer.buffer);

        let ring_slot = if wrote_current {
            let slot_idx = self.tail & (RING_SLOTS - 1);
            let slot_start = writer
                .pre_wrap_range
                .map_or(writer.cur_start, |(start, _)| start);
            self.slots[slot_idx] = RingSlot {
                start: slot_start,
                generation: writer.generation,
                event_seq: 0,
            };
            self.has_classic_in_flight = true;
            self.completion.set(slot_idx);
            self.tail = self.tail.wrapping_add(1);
            self.write_offset = writer.offset;
            Some(slot_idx as u8)
        } else {
            None
        };

        (ring_slot, retained, writer.extra_buffers)
    }

    fn abort_frame(
        &mut self,
        writer: InstanceBufferWriter,
    ) -> SmallVec<[Retained<ProtocolObject<dyn MTLBuffer>>; 1]> {
        if writer.overflow {
            return writer.extra_buffers;
        }
        if writer.generation != self.generation {
            self.ptr = writer.ptr;
            self.capacity = writer.capacity;
            self.generation = writer.generation;
            self.write_offset = 0;
        }
        self.buffer = Some(writer.buffer);
        writer.extra_buffers
    }
}

pub(crate) struct InstanceBufferWriter {
    device: *const ProtocolObject<dyn MTLDevice>,
    unified_memory: bool,
    buffer: Retained<ProtocolObject<dyn MTLBuffer>>,
    ptr: *mut u8,
    capacity: usize,
    generation: u64,
    cur_start: usize,
    offset: usize,
    free_limit: usize,
    wrap_limit: usize,
    pre_wrap_range: Option<(usize, usize)>,
    has_written_current_buffer: bool,
    extra_buffers: SmallVec<[Retained<ProtocolObject<dyn MTLBuffer>>; 1]>,
    overflow: bool,
}

impl InstanceBufferWriter {
    #[inline(always)]
    pub(crate) fn has_extra_buffers(&self) -> bool {
        !self.extra_buffers.is_empty()
    }

    #[inline(always)]
    pub(crate) fn allocate<T>(
        &mut self,
        count: usize,
    ) -> Result<(BufferBinding, &mut [MaybeUninit<T>])> {
        let size = mem::size_of::<T>() * count;
        let mut offset = self.offset.next_multiple_of(INSTANCE_BUFFER_ALIGNMENT);
        if offset + size > self.free_limit {
            if size <= self.wrap_limit {
                if self.offset > self.cur_start {
                    self.pre_wrap_range = Some((self.cur_start, self.offset));
                }
                self.cur_start = 0;
                self.free_limit = self.wrap_limit;
                self.wrap_limit = 0;
                offset = 0;
            } else {
                self.grow(size)?;
                offset = 0;
            }
        }
        if self.offset == self.cur_start && self.pre_wrap_range.is_none() {
            self.cur_start = offset;
        }
        self.offset = offset + size;
        if size > 0 {
            self.has_written_current_buffer = true;
        }

        let binding = BufferBinding {
            buffer: ptr::from_ref(&*self.buffer),
            offset,
        };
        let values = unsafe {
            let start = self.ptr.add(offset);
            slice::from_raw_parts_mut(start.cast::<MaybeUninit<T>>(), count)
        };
        Ok((binding, values))
    }

    #[inline(always)]
    pub(crate) fn append_same_buffer_slots<T>(
        &mut self,
        binding: BufferBinding,
        values: &[T],
    ) -> Option<u32> {
        if !ptr::eq(binding.buffer, &*self.buffer) {
            return None;
        }
        let slot_size = mem::size_of::<T>();
        let aligned = self.offset.next_multiple_of(slot_size);
        if aligned < binding.offset {
            return None;
        }
        let byte_len = values.len().checked_mul(slot_size)?;
        if aligned.checked_add(byte_len)? > self.free_limit {
            return None;
        }
        let base = (aligned - binding.offset) / slot_size;
        let base_u32 = u32::try_from(base).ok()?;
        unsafe {
            ptr::copy_nonoverlapping(
                values.as_ptr(),
                self.ptr.add(aligned).cast::<T>(),
                values.len(),
            );
        }
        self.offset = aligned + byte_len;
        if byte_len > 0 {
            self.has_written_current_buffer = true;
        }
        Some(base_u32)
    }

    #[inline(always)]
    pub(crate) fn reclaim_tail(
        &mut self,
        binding: BufferBinding,
        allocated_bytes: usize,
        used_bytes: usize,
    ) {
        if ptr::eq(binding.buffer, &*self.buffer)
            && used_bytes <= allocated_bytes
            && self.offset == binding.offset + allocated_bytes
        {
            self.offset = binding.offset + used_bytes;
        }
    }

    pub(crate) fn write<T>(&mut self, values: &[T]) -> Result<BufferBinding> {
        let (binding, destination) = self.allocate::<T>(values.len())?;
        unsafe {
            ptr::copy_nonoverlapping(
                values.as_ptr(),
                destination.as_mut_ptr().cast::<T>(),
                values.len(),
            );
        }
        Ok(binding)
    }

    fn write_paths(
        &mut self,
        paths: &[PaintedPath],
        hsla_cache: &mut uber::HslaCache,
    ) -> Result<(InstanceSlot, InstanceSlot, InstanceSlot)> {
        if paths.is_empty() {
            return Ok(Default::default());
        }
        let (curve_count, tile_count) = paths.iter().fold((0, 0), |(curves, tiles), path| {
            let (_, c, t) = path.gpu_data();
            (curves + c.len(), tiles + t.len())
        });
        if tile_count == 0 {
            return Ok(Default::default());
        }
        let paints = self.write_iter(
            paths
                .iter()
                .map(|path| uber::GpuPathPaint::from_path(path.gpu_data().0, hsla_cache)),
        )?;
        let (curves, destination) = self.allocate::<gpui::PathCurve>(curve_count.max(1))?;
        let mut start = 0;
        for path in paths {
            let source = path.gpu_data().1;
            destination[start..start + source.len()].write_copy_of_slice(source);
            start += source.len();
        }
        let (tiles, destination) = self.allocate::<gpui::PathTile>(tile_count)?;
        let mut slots = destination.iter_mut();
        let mut curve_start = 0;
        for (paint, path) in paths.iter().enumerate() {
            let (_, curves, tiles) = path.gpu_data();
            for (tile, slot) in tiles.iter().zip(slots.by_ref()) {
                slot.write(gpui::PathTile {
                    paint: paint as u32,
                    curve_start: curve_start + tile.curve_start,
                    ..*tile
                });
            }
            curve_start += curves.len() as u32;
        }
        Ok((
            paints,
            InstanceSlot(Some(curves)),
            InstanceSlot(Some(tiles)),
        ))
    }

    fn write_iter<T>(&mut self, values: impl ExactSizeIterator<Item = T>) -> Result<InstanceSlot> {
        if values.len() == 0 {
            return Ok(InstanceSlot::default());
        }
        let (binding, destination) = self.allocate::<T>(values.len())?;
        for (slot, value) in destination.iter_mut().zip(values) {
            slot.write(value);
        }
        Ok(InstanceSlot(Some(binding)))
    }

    #[cold]
    #[inline(never)]
    fn grow(&mut self, required: usize) -> Result<()> {
        let next_size = (self.capacity * 2)
            .max(required.next_power_of_two())
            .min(MAX_INSTANCE_BUFFER_SIZE);
        anyhow::ensure!(
            next_size >= required,
            "instance buffer needs {required} bytes, above the maximum of {MAX_INSTANCE_BUFFER_SIZE}"
        );
        let device = unsafe { &*self.device };
        let buffer = alloc_ring_buffer(device, next_size, self.unified_memory)?;
        let ptr = buffer.contents().as_ptr().cast::<u8>();
        if !self.unified_memory {
            if let Some((start, end)) = self.pre_wrap_range.take() {
                self.buffer.didModifyRange(NSRange {
                    location: start,
                    length: end - start,
                });
            }
            if self.offset > self.cur_start {
                self.buffer.didModifyRange(NSRange {
                    location: self.cur_start,
                    length: self.offset - self.cur_start,
                });
            }
        } else {
            self.pre_wrap_range = None;
        }
        let old = mem::replace(&mut self.buffer, buffer);
        self.extra_buffers.push(old);
        self.ptr = ptr;
        self.capacity = next_size;
        self.generation += 1;
        self.cur_start = 0;
        self.offset = 0;
        self.free_limit = next_size;
        self.wrap_limit = 0;
        self.has_written_current_buffer = false;
        Ok(())
    }
}

#[repr(C)]
enum GlobalInputIndex {
    ViewportSize = 0,
}

#[repr(C)]
enum SurfaceInputIndex {
    Surfaces = 2,
    YTexture = 4,
    CbCrTexture = 5,
}

#[repr(C)]
enum GroupInputIndex {
    Group = 2,
    Texture = 0,
    Mask = 1,
}

#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct GroupComposite {
    pub bounds: Bounds<ScaledPixels>,
    pub alpha: f32,
    pub has_mask: u32,
    pub edges: [f32; 4],
    pub blur_radius: f32,
}

#[derive(Clone)]
struct GroupTarget {
    texture: Retained<ProtocolObject<dyn MTLTexture>>,
    mask: Option<Retained<ProtocolObject<dyn MTLTexture>>>,
    composite: GroupComposite,
}

fn group_pixel_bounds(
    bounds: Bounds<ScaledPixels>,
    window: Size<DevicePixels>,
) -> Option<Bounds<ScaledPixels>> {
    let left = bounds.left().0.floor().max(0.);
    let top = bounds.top().0.floor().max(0.);
    let right = bounds.right().0.ceil().min(window.width.0 as f32);
    let bottom = bounds.bottom().0.ceil().min(window.height.0 as f32);
    (right > left && bottom > top && right.is_finite() && bottom.is_finite()).then(|| Bounds {
        origin: point(ScaledPixels(left), ScaledPixels(top)),
        size: size(ScaledPixels(right - left), ScaledPixels(bottom - top)),
    })
}

#[repr(C)]
enum PathTileInputIndex {
    Tiles = 2,
    Curves = 3,
    Paints = 4,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[repr(C)]
pub struct SurfaceBounds {
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
}

#[allow(missing_docs)]
#[derive(Clone, Debug, PartialEq)]
#[repr(C)]
pub struct NativeViewBounds {
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub opacity: f32,
    pub hole_corner_radii: Corners<ScaledPixels>,
}

fn erased_opacity(opacity: f32) -> f32 {
    if opacity.is_nan() {
        1.
    } else {
        opacity.clamp(0., 1.)
    }
}

#[cfg(any(test, feature = "bench-support", feature = "test-support"))]
pub struct MetalHeadlessRenderer {
    renderer: MetalRenderer,
}

#[cfg(any(test, feature = "bench-support", feature = "test-support"))]
impl MetalHeadlessRenderer {
    pub fn new() -> Result<Self> {
        let instance_buffer_pool = Arc::new(Mutex::new(InstanceBufferPool::default()));
        let renderer = MetalRenderer::new_headless(instance_buffer_pool)?;
        Ok(Self { renderer })
    }

    #[allow(missing_docs)]
    pub fn drawable_format(&self) -> MTLPixelFormat {
        self.renderer.drawable_format
    }
}

#[cfg(any(test, feature = "bench-support", feature = "test-support"))]
impl gpui::PlatformHeadlessRenderer for MetalHeadlessRenderer {
    fn render_scene_to_image(
        &mut self,
        scene: &Scene,
        size: Size<DevicePixels>,
    ) -> anyhow::Result<image::RgbaImage> {
        self.renderer.render_scene_to_image(scene, size)
    }

    fn render_scene(&mut self, scene: &Scene, size: Size<DevicePixels>) -> anyhow::Result<()> {
        self.renderer.render_scene(scene, size)
    }

    fn render_scene_to_float_image(
        &mut self,
        scene: &Scene,
        size: Size<DevicePixels>,
    ) -> anyhow::Result<image::Rgba32FImage> {
        self.renderer.render_scene_to_float_image(scene, size)
    }

    fn set_deep_color(&mut self, deep_color: bool) -> anyhow::Result<()> {
        self.renderer
            .set_drawable_format(drawable_pixel_format(deep_color))
            .map(|_| ())
    }

    fn sprite_atlas(&self) -> Arc<dyn gpui::PlatformAtlas> {
        self.renderer.sprite_atlas().clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Point;
    use objc2::{AnyThread, DefinedClass};
    use objc2_core_foundation::{CFBoolean, CFDictionary, CFType};
    use objc2_core_video::{
        CVPixelBuffer, CVPixelBufferCreate, CVPixelBufferGetBaseAddressOfPlane,
        CVPixelBufferGetBytesPerRowOfPlane, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
        CVPixelBufferUnlockBaseAddress, kCVPixelBufferIOSurfacePropertiesKey,
        kCVPixelBufferMetalCompatibilityKey, kCVPixelFormatType_32BGRA,
    };
    use objc2_foundation::{NSObject, NSObjectProtocol};

    fn finished(frame: Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>>) -> Result<bool> {
        frame.map_or(Ok(false), |frame| {
            wait_until_rendered(&frame).map(|()| true)
        })
    }

    fn scaled_bounds(x: f32, width: f32, height: f32) -> Bounds<ScaledPixels> {
        Bounds {
            origin: Point {
                x: ScaledPixels(x),
                y: ScaledPixels(0.),
            },
            size: size(ScaledPixels(width), ScaledPixels(height)),
        }
    }

    fn bgra_surface(width: usize, height: usize) -> CFRetained<CVPixelBuffer> {
        let mut image_buffer = ptr::null_mut();
        assert_eq!(
            unsafe {
                CVPixelBufferCreate(
                    None,
                    width,
                    height,
                    kCVPixelFormatType_32BGRA,
                    None,
                    ptr::NonNull::from(&mut image_buffer),
                )
            },
            kCVReturnSuccess
        );
        unsafe { CFRetained::from_raw(ptr::NonNull::new(image_buffer).unwrap()) }
    }

    #[test]
    fn a_frame_drawn_into_an_old_format_drawable_asks_for_one_more_present() -> Result<()> {
        let canvas = scaled_bounds(0., 16., 16.);
        let mut scene = Scene::default();
        scene.insert_primitive(gpui::Quad {
            bounds: canvas,
            content_mask: ContentMask { bounds: canvas },
            background: gpui::red().into(),
            ..Default::default()
        });
        scene.finish();
        let mut renderer = MetalRenderer::new_with_deep_color(
            Arc::new(Mutex::new(InstanceBufferPool::default())),
            false,
            false,
            true,
        )?;
        renderer.update_drawable_size(size(DevicePixels(16), DevicePixels(16)));
        let layer = renderer
            .layer()
            .context("a layer-backed renderer")?
            .retain();
        let Some(supplied) = layer.nextDrawable() else {
            return Ok(());
        };
        renderer.set_display_link_attached(true);
        renderer.set_frame_drawable(Some(supplied));
        renderer.set_deep_color(false)?;
        renderer
            .draw(&scene)
            .context("the supplied drawable draws")
            .and_then(|frame| wait_until_rendered(&frame))?;
        assert!(
            renderer.presented_stale_format(),
            "the glow's last deep color drawable still showed after the switch to 8-bit"
        );
        let Some(replacement) = layer.nextDrawable() else {
            return Ok(());
        };
        renderer.set_frame_drawable(Some(replacement));
        renderer
            .draw(&scene)
            .context("the 8-bit replacement drawable draws")
            .and_then(|frame| wait_until_rendered(&frame))?;
        assert!(!renderer.presented_stale_format());
        Ok(())
    }

    #[test]
    fn prewarm_and_windows_reuse_immutable_state() -> Result<()> {
        prewarm()?;
        let left = MetalRenderer::new_headless(Default::default())?;
        let right = MetalRenderer::new_headless(Default::default())?;
        assert!(Arc::ptr_eq(&left.pipelines, &right.pipelines));
        assert!(ptr::eq(
            &*left.shared.fallback_texture.0,
            &*right.shared.fallback_texture.0
        ));
        assert!(!Arc::ptr_eq(&left.sprite_atlas, &right.sprite_atlas));
        assert!(left.core_video_texture_cache.is_none());
        Ok(())
    }

    #[test]
    fn small_frames_shrink_an_oversized_pool() {
        let mut pool = InstanceBufferPool::default();
        let capacity = DEFAULT_INSTANCE_BUFFER_SIZE * 8;
        pool.reset(capacity);
        for _ in 0..29 {
            pool.note_usage(capacity, 1024);
        }
        assert_eq!(pool.buffer_size(), capacity);
        pool.note_usage(capacity, capacity);
        for _ in 0..30 {
            pool.note_usage(capacity, 1024);
        }
        assert_eq!(pool.buffer_size(), capacity / 2);
    }

    #[test]
    fn scrolling_reuses_four_buffers_until_idle() -> Result<()> {
        let device = MetalRenderer::create_device()?;
        let pool = Arc::new(Mutex::new(InstanceBufferPool::default()));
        let user = InstanceBufferPool::register_user(&pool);
        let mut locked = pool.lock();
        let pending = locked.acquire(&device, true)?;
        let buffers = (0..5)
            .map(|_| locked.acquire(&device, true))
            .collect::<Result<Vec<_>>>()?;
        for buffer in buffers {
            locked.release(buffer);
        }
        assert!(!locked.shrink_if_every_user_idle());
        assert_eq!(locked.buffers.len(), 4);
        user.set_idle(true);
        assert!(locked.shrink_if_every_user_idle());
        locked.release(pending);
        assert!(locked.buffers.is_empty());
        user.set_idle(false);
        let buffer = locked.acquire(&device, true)?;
        locked.release(buffer);
        assert_eq!(locked.buffers.len(), 1);
        Ok(())
    }

    #[test]
    fn the_shared_instance_pool_shrinks_only_once_every_window_is_idle() {
        let pool = Arc::new(Mutex::new(InstanceBufferPool::default()));
        let animating = InstanceBufferPool::register_user(&pool);
        let first_idle = InstanceBufferPool::register_user(&pool);
        let second_idle = InstanceBufferPool::register_user(&pool);
        pool.lock().reset(DEFAULT_INSTANCE_BUFFER_SIZE * 8);

        first_idle.set_idle(true);
        assert!(!pool.lock().shrink_if_every_user_idle());
        second_idle.set_idle(true);
        assert!(!pool.lock().shrink_if_every_user_idle());
        assert_eq!(
            pool.lock().buffer_size(),
            DEFAULT_INSTANCE_BUFFER_SIZE * 8,
            "an animating window keeps the grown buffers"
        );

        drop(animating);
        assert_eq!(
            pool.lock().buffer_size(),
            DEFAULT_INSTANCE_BUFFER_SIZE,
            "the last drawing window closing shrinks the pool with no further park"
        );

        pool.lock().reset(DEFAULT_INSTANCE_BUFFER_SIZE * 4);
        first_idle.set_idle(false);
        drop(second_idle);
        assert_eq!(
            pool.lock().buffer_size(),
            DEFAULT_INSTANCE_BUFFER_SIZE * 4,
            "a window closing leaves the pool alone while another still draws"
        );
    }

    #[test]
    fn a_deferred_frame_in_an_old_format_drawable_is_stale_at_once() -> Result<()> {
        let mut renderer =
            MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())))?;
        renderer.set_drawable_format(drawable_pixel_format(true))?;
        renderer.set_drawable_format(drawable_pixel_format(false))?;
        let current = renderer.format_generation.load(Ordering::Acquire);
        assert_eq!(
            renderer.generation_for(drawable_pixel_format(false)),
            current
        );
        assert_ne!(
            renderer.generation_for(drawable_pixel_format(true)),
            current,
            "a frame drawn into a drawable from before the switch is stamped stale"
        );
        Ok(())
    }

    #[test]
    fn a_color_space_that_cant_be_made_leaves_the_format_for_a_retry() -> Result<()> {
        let mut renderer = MetalRenderer::new_with_deep_color(
            Arc::new(Mutex::new(InstanceBufferPool::default())),
            false,
            false,
            false,
        )?;
        let generation = renderer.format_generation.load(Ordering::Acquire);
        assert!(renderer.set_deep_color_with(true, |_| None).is_err());
        assert_eq!(renderer.drawable_format(), drawable_pixel_format(false));
        assert_eq!(
            renderer.format_generation.load(Ordering::Acquire),
            generation
        );
        assert_eq!(
            renderer.layer().context("a layer")?.pixelFormat(),
            drawable_pixel_format(false)
        );
        assert!(renderer.set_deep_color(true)?, "a later request switches");
        assert_eq!(
            renderer.layer().context("a layer")?.pixelFormat(),
            drawable_pixel_format(true)
        );
        assert!(renderer.layer().context("a layer")?.colorspace().is_some());
        Ok(())
    }

    #[test]
    fn an_encoded_frame_dropped_before_commit_holds_no_atlas_read() -> Result<()> {
        let mut renderer =
            MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())))?;
        let canvas = scaled_bounds(0., 16., 16.);
        let mut scene = Scene::default();
        scene.insert_primitive(gpui::Quad {
            bounds: canvas,
            content_mask: ContentMask { bounds: canvas },
            background: gpui::red().into(),
            ..Default::default()
        });
        scene.finish();
        let descriptor = MTLTextureDescriptor::new();
        unsafe {
            descriptor.setWidth(16);
            descriptor.setHeight(16);
        }
        descriptor.setPixelFormat(drawable_pixel_format(false));
        descriptor.setUsage(MTLTextureUsage::RenderTarget);
        descriptor.setStorageMode(MTLStorageMode::Private);
        let target = renderer
            .device
            .newTextureWithDescriptor(&descriptor)
            .context("a target")?;
        objc2::rc::autoreleasepool(|_| -> Result<()> {
            let never_committed = renderer.encode_scene_into(&scene, &target)?;
            assert_eq!(renderer.sprite_atlas.gpu_reads().outstanding_reads(), 1);
            drop(never_committed);
            Ok(())
        })?;
        assert_eq!(
            renderer.sprite_atlas.gpu_reads().outstanding_reads(),
            0,
            "a frame that never reaches the GPU stops holding retired tiles"
        );
        Ok(())
    }

    #[test]
    fn a_frame_that_fails_to_encode_holds_no_atlas_read() -> Result<()> {
        let mut renderer =
            MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())))?;
        let bounds = scaled_bounds(0., 16., 16.);
        let mut failing = Scene::default();
        failing.insert_primitive(PaintSurface {
            order: 0,
            bounds,
            content_mask: ContentMask { bounds },
            image_buffer: bgra_surface(16, 16),
        });
        failing.finish();
        assert!(
            renderer
                .render_scene_to_image(&failing, size(DevicePixels(16), DevicePixels(16)))
                .is_err()
        );
        assert_eq!(
            renderer.sprite_atlas.gpu_reads().latest_submitted(),
            0,
            "a frame that never reached the GPU leaves nothing for retired tiles to wait on"
        );
        Ok(())
    }

    #[test]
    fn switching_deep_color_back_and_forth_reuses_each_formats_pipelines() -> Result<()> {
        let canvas = scaled_bounds(0., 16., 16.);
        let mut scene = Scene::default();
        scene.insert_primitive(gpui::Quad {
            bounds: canvas,
            content_mask: ContentMask { bounds: canvas },
            background: gpui::red().into(),
            ..Default::default()
        });
        scene.finish();
        let mut renderer =
            MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())))?;
        let generation = renderer.format_generation.clone();
        let mut builds = None;
        for deep_color in [true, false, true, false] {
            renderer.set_drawable_format(drawable_pixel_format(deep_color))?;
            let image =
                renderer.render_scene_to_image(&scene, size(DevicePixels(16), DevicePixels(16)))?;
            assert_eq!(
                *builds.get_or_insert(renderer.pipeline_builds()),
                renderer.pipeline_builds()
            );
            assert_eq!(
                image.get_pixel(8, 8).0,
                [255, 0, 0, 255],
                "deep color {deep_color}"
            );
        }
        assert_eq!(Some(renderer.pipeline_builds()), builds);
        assert_eq!(generation.load(Ordering::Acquire), 4);

        let descriptor = MTLTextureDescriptor::new();
        unsafe {
            descriptor.setWidth(16);
            descriptor.setHeight(16);
        }
        descriptor.setPixelFormat(drawable_pixel_format(true));
        descriptor.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
        descriptor.setStorageMode(MTLStorageMode::Private);
        let drawn_before_the_switch = renderer
            .device
            .newTextureWithDescriptor(&descriptor)
            .context("allocating a deep color target")?;
        let command_buffer = renderer.encode_scene_into(&scene, &drawn_before_the_switch)?;
        command_buffer.commit();
        wait_until_rendered(&command_buffer)?;
        assert_eq!(
            renderer.drawable_format(),
            drawable_pixel_format(false),
            "drawing into a leftover deep color drawable leaves the window's format alone"
        );
        assert_eq!(Some(renderer.pipeline_builds()), builds);
        Ok(())
    }

    #[test]
    fn only_painting_a_surface_creates_the_video_texture_cache() -> Result<()> {
        let mut renderer = MetalRenderer::new_headless(Context::default())?;
        assert!(renderer.core_video_texture_cache.is_none());
        let viewport = size(DevicePixels(16), DevicePixels(16));
        renderer.render_scene_to_image(&Scene::default(), viewport)?;
        assert!(renderer.core_video_texture_cache.is_none());
        let bounds = scaled_bounds(0., 16., 16.);
        let mut scene = Scene::default();
        scene.insert_primitive(PaintSurface {
            order: 0,
            bounds,
            content_mask: ContentMask { bounds },
            image_buffer: nv12_surface(16, 16),
        });
        scene.finish();
        renderer.render_scene_to_image(&scene, viewport)?;
        assert!(renderer.core_video_texture_cache.is_some());
        Ok(())
    }

    #[test]
    fn separate_renderers_share_device_library_and_pipelines_across_windows() -> Result<()> {
        prewarm()?;
        let pool = Arc::new(Mutex::new(InstanceBufferPool::default()));
        let mut first = MetalRenderer::new_headless(pool.clone())?;
        let mut second = MetalRenderer::new_headless(pool.clone())?;
        assert!(ptr::eq(first.shared, second.shared));
        assert!(ptr::eq(&*first.shared.library, &*second.shared.library));
        assert!(ptr::eq(&*first.command_queue, &*second.command_queue));
        assert!(!Arc::ptr_eq(first.sprite_atlas(), second.sprite_atlas()));
        assert!(Arc::ptr_eq(&first.pipelines, &second.pipelines));
        assert!(first.core_video_texture_cache.is_none());
        assert!(second.core_video_texture_cache.is_none());

        assert!(Arc::ptr_eq(
            &first.mask_pipelines()?,
            &second.mask_pipelines()?
        ));

        assert_eq!(first.pipeline_builds(), 0);
        assert_eq!(second.pipeline_builds(), 0);
        let base = MetalRenderer::new(pool.clone(), false, false)?;
        let overlay = new_overlay_renderer(pool, &base)?;
        assert!(ptr::eq(base.shared, overlay.shared));
        assert!(Arc::ptr_eq(&base.pipelines, &overlay.pipelines));
        assert!(Arc::ptr_eq(base.sprite_atlas(), overlay.sprite_atlas()));
        assert!(base._atlas_reclaimer.is_some());
        assert!(overlay._atlas_reclaimer.is_none());
        assert!(overlay.core_video_texture_cache.is_none());
        Ok(())
    }

    #[test]
    fn a_faded_native_view_erases_only_its_share_of_the_content_beneath_it() -> Result<()> {
        for deep_color in [false, true] {
            a_faded_native_view_erases_at(deep_color)?;
        }
        Ok(())
    }

    fn a_faded_native_view_erases_at(deep_color: bool) -> Result<()> {
        let canvas = scaled_bounds(0., 40., 8.);
        let mut scene = Scene::default();
        scene.insert_primitive(gpui::Quad {
            bounds: canvas,
            content_mask: ContentMask { bounds: canvas },
            background: gpui::red().into(),
            ..Default::default()
        });
        for (x, alpha) in [(0., 0.5), (16., 1.)] {
            scene.insert_liquid_glass(gpui::LiquidGlassRegion {
                id: x as u64 + 1,
                order: 0,
                bounds: scaled_bounds(x, 8., 8.),
                content_mask: canvas,
                corner_radius: ScaledPixels(0.),
                tint: None,
                style: Default::default(),
                group_id: None,
                alpha,
                triangle: None,
            });
        }
        let bounds = scaled_bounds(8., 8., 8.);
        scene.insert_primitive(gpui::PaintNativeView {
            opacity: 0.25,
            ..gpui::PaintNativeView::new(
                gpui::NativeViewId::for_test(7),
                gpui::HitboxId::placeholder(),
                bounds,
                ContentMask { bounds },
                gpui::transparent_black(),
            )
        });
        let bounds = scaled_bounds(24., 8., 8.);
        scene.insert_primitive(gpui::PaintNativeView {
            opacity: f32::NAN,
            ..gpui::PaintNativeView::new(
                gpui::NativeViewId::for_test(8),
                gpui::HitboxId::placeholder(),
                bounds,
                ContentMask { bounds },
                gpui::transparent_black(),
            )
        });
        scene.finish();

        let mut renderer =
            MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())))?;
        renderer.set_drawable_format(drawable_pixel_format(deep_color))?;
        let image =
            renderer.render_scene_to_image(&scene, size(DevicePixels(40), DevicePixels(8)))?;
        for (x, kept) in [(4, 128), (12, 191), (20, 0), (28, 0), (36, 255)] {
            let image::Rgba([red, green, blue, alpha]) = *image.get_pixel(x, 4);
            assert!(
                red.abs_diff(kept) <= 2 && alpha.abs_diff(kept) <= 2,
                "deep color {deep_color}, at x {x}: {red} red, {alpha} alpha, expected {kept}"
            );
            assert_eq!((green, blue), (0, 0), "deep color {deep_color}, at x {x}");
        }
        Ok(())
    }

    #[test]
    fn a_native_view_with_hole_corners_keeps_the_content_beneath_its_corners() -> Result<()> {
        for deep_color in [false, true] {
            let square = render_native_view_hole(deep_color, gpui::Corners::default())?;
            let rounded = render_native_view_hole(
                deep_color,
                gpui::Corners {
                    bottom_left: ScaledPixels(16.),
                    bottom_right: ScaledPixels(16.),
                    ..Default::default()
                },
            )?;
            let alpha = |image: &RgbaImage, x: u32, y: u32| image.get_pixel(x, y).0[3];
            for (x, y) in [(1, 1), (30, 30), (16, 62), (62, 16), (1, 62), (62, 62)] {
                assert_eq!(alpha(&square, x, y), 0, "a square hole erases ({x}, {y})");
            }
            for (x, y) in [(1, 1), (62, 1), (30, 30), (32, 62)] {
                assert_eq!(
                    alpha(&rounded, x, y),
                    0,
                    "the rounded hole still erases ({x}, {y})"
                );
            }
            for (x, y) in [(1, 62), (62, 62)] {
                assert_eq!(
                    alpha(&rounded, x, y),
                    255,
                    "a rounded corner keeps ({x}, {y})"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn a_rounded_native_view_hole_inside_an_offset_faded_group_stays_aligned() -> Result<()> {
        for deep_color in [false, true] {
            let canvas = scaled_bounds(0., 96., 96.);
            let inset = gpui::Bounds::new(
                point(ScaledPixels(16.), ScaledPixels(16.)),
                size(ScaledPixels(64.), ScaledPixels(64.)),
            );
            let mut scene = Scene::default();
            scene.insert_primitive(gpui::Quad {
                bounds: canvas,
                content_mask: ContentMask { bounds: canvas },
                background: gpui::red().into(),
                ..Default::default()
            });
            scene.push_group(0.5);
            scene.insert_primitive(gpui::Quad {
                bounds: inset,
                content_mask: ContentMask { bounds: inset },
                background: gpui::blue().into(),
                ..Default::default()
            });
            scene.insert_primitive(gpui::PaintNativeView {
                hole_corner_radii: gpui::Corners {
                    bottom_left: ScaledPixels(16.),
                    bottom_right: ScaledPixels(16.),
                    ..Default::default()
                },
                ..gpui::PaintNativeView::new(
                    gpui::NativeViewId::for_test(11),
                    gpui::HitboxId::placeholder(),
                    inset,
                    ContentMask { bounds: inset },
                    gpui::transparent_black(),
                )
            });
            scene.pop_group();
            scene.finish();
            let mut renderer =
                MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())))?;
            renderer.set_drawable_format(drawable_pixel_format(deep_color))?;
            let image =
                renderer.render_scene_to_image(&scene, size(DevicePixels(96), DevicePixels(96)))?;
            let alpha = |x: u32, y: u32| image.get_pixel(x, y).0[3];
            assert!(
                alpha(48, 48) < 200,
                "deep color {deep_color}: the rounded hole inside the offset group erases its middle (alpha {})",
                alpha(48, 48)
            );
            for (x, y) in [(17, 78), (78, 78)] {
                assert_eq!(
                    alpha(x, y),
                    255,
                    "deep color {deep_color}: the rounded corner at ({x}, {y}) stays opaque"
                );
            }
        }
        Ok(())
    }

    fn render_native_view_hole(
        deep_color: bool,
        hole_corner_radii: gpui::Corners<ScaledPixels>,
    ) -> Result<RgbaImage> {
        let canvas = scaled_bounds(0., 64., 64.);
        let mut scene = Scene::default();
        scene.insert_primitive(gpui::Quad {
            bounds: canvas,
            content_mask: ContentMask { bounds: canvas },
            background: gpui::red().into(),
            ..Default::default()
        });
        scene.insert_primitive(gpui::PaintNativeView {
            hole_corner_radii,
            ..gpui::PaintNativeView::new(
                gpui::NativeViewId::for_test(9),
                gpui::HitboxId::placeholder(),
                canvas,
                ContentMask { bounds: canvas },
                gpui::transparent_black(),
            )
        });
        scene.finish();
        let mut renderer =
            MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())))?;
        renderer.set_drawable_format(drawable_pixel_format(deep_color))?;
        renderer.render_scene_to_image(&scene, size(DevicePixels(64), DevicePixels(64)))
    }

    #[test]
    fn a_gradient_never_dithers_coverage_into_transparent_pixels() -> Result<()> {
        for deep_color in [false, true] {
            a_gradient_keeps_transparent_pixels_clear_at(deep_color)?;
        }
        Ok(())
    }

    fn a_gradient_keeps_transparent_pixels_clear_at(deep_color: bool) -> Result<()> {
        let plum = gpui::hsla(0.9, 0.5, 0.7, 1.);
        let strip = |x: f32, top: f32, bottom: f32| {
            let bounds = scaled_bounds(x, 16., 16.);
            gpui::Quad {
                bounds,
                content_mask: ContentMask { bounds },
                background: gpui::linear_gradient(
                    180.,
                    gpui::linear_color_stop(plum.opacity(top), 0.),
                    gpui::linear_color_stop(plum.opacity(bottom), 1.),
                ),
                ..Default::default()
            }
        };
        let mut scene = Scene::default();
        scene.insert_primitive(strip(0., 0., 0.));
        scene.insert_primitive(strip(16., 0.0005, 0.));
        scene.insert_primitive(strip(32., 0.5, 0.5));
        scene.push_group(0.9);
        scene.insert_primitive(strip(48., 0., 0.));
        scene.pop_group();
        scene.finish();

        let mut renderer =
            MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())))?;
        renderer.update_transparency(true);
        renderer.set_drawable_format(drawable_pixel_format(deep_color))?;
        let image = renderer
            .render_scene_to_float_image(&scene, size(DevicePixels(64), DevicePixels(16)))?;
        let quantum = if deep_color { 0.001 } else { 1. / 255. };
        for y in 0..16 {
            for x in 0..64 {
                let [red, green, blue, alpha] = image.get_pixel(x, y).0;
                let at = format!("deep color {deep_color}, at ({x}, {y})");
                assert!(
                    alpha >= 0.
                        && [red, green, blue]
                            .iter()
                            .all(|c| *c >= 0. && *c <= alpha + quantum),
                    "{at}: {:?} is not a valid premultiplied pixel",
                    [red, green, blue, alpha]
                );
                match x / 16 {
                    1 => assert!(
                        alpha <= 0.0005 * 2. + 0.001,
                        "{at}: alpha {alpha} over twice its ink"
                    ),
                    2 => assert!(
                        (alpha - 0.5).abs() <= 1.5 / 255. + quantum,
                        "{at}: alpha {alpha} strays past the dither from 0.5"
                    ),
                    _ => assert_eq!(alpha, 0., "{at}: a clear gradient gained coverage"),
                }
            }
        }
        Ok(())
    }

    #[test]
    fn scroll_blur_softens_only_the_active_edges() -> Result<()> {
        let mut renderer =
            MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())))?;
        for (top, bottom) in [(16., 16.), (0., 16.), (16., 0.)] {
            let mut scene = Scene::default();
            scene.push_scroll_blur(gpui::ScrollBlur {
                bounds: scaled_bounds(0., 48., 64.),
                top: ScaledPixels(top),
                bottom: ScaledPixels(bottom),
                radius: ScaledPixels(4.),
            });
            for (x, color) in [(0., gpui::white()), (24., gpui::black())] {
                let bounds = scaled_bounds(x, 24., 64.);
                scene.insert_primitive(gpui::Quad {
                    bounds,
                    content_mask: ContentMask { bounds },
                    background: color.into(),
                    ..Default::default()
                });
            }
            scene.pop_group();
            scene.finish();
            let image =
                renderer.render_scene_to_image(&scene, size(DevicePixels(48), DevicePixels(64)))?;
            for (y, blurred) in [(3, top > 0.), (32, false), (60, bottom > 0.)] {
                let left = image.get_pixel(23, y)[0];
                let right = image.get_pixel(24, y)[0];
                assert!(left > right);
                assert_eq!(left < 253 && right > 2, blurred, "y={y}: {left}, {right}");
            }
        }
        Ok(())
    }

    #[test]
    fn a_faded_group_composites_its_overlapping_children_once() -> Result<()> {
        for deep_color in [false, true] {
            a_faded_group_composites_once_at(deep_color)?;
        }
        Ok(())
    }

    fn a_faded_group_composites_once_at(deep_color: bool) -> Result<()> {
        let opaque = |bounds: Bounds<ScaledPixels>, color: gpui::Hsla| gpui::Quad {
            bounds,
            content_mask: ContentMask { bounds },
            background: color.into(),
            ..Default::default()
        };
        let mut scene = Scene::default();
        scene.insert_primitive(opaque(scaled_bounds(0., 48., 8.), gpui::white()));
        scene.push_group(0.5);
        scene.insert_primitive(opaque(scaled_bounds(8., 16., 8.), gpui::red()));
        scene.insert_primitive(opaque(scaled_bounds(16., 16., 8.), gpui::blue()));
        scene.pop_group();
        scene.push_group(0.);
        scene.insert_primitive(opaque(scaled_bounds(40., 8., 8.), gpui::black()));
        scene.pop_group();
        scene.finish();
        assert_eq!(scene.groups.len(), 2);

        let mut renderer =
            MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())))?;
        renderer.set_drawable_format(drawable_pixel_format(deep_color))?;
        let image =
            renderer.render_scene_to_image(&scene, size(DevicePixels(48), DevicePixels(8)))?;
        for (x, expected) in [
            (4, [255, 255, 255]),
            (12, [255, 128, 128]),
            (20, [128, 128, 255]),
            (28, [128, 128, 255]),
            (36, [255, 255, 255]),
            (44, [255, 255, 255]),
        ] {
            let image::Rgba([red, green, blue, alpha]) = *image.get_pixel(x, 4);
            assert!(
                [red, green, blue]
                    .iter()
                    .zip(expected)
                    .all(|(channel, expected)| channel.abs_diff(expected) <= 2)
                    && alpha == 255,
                "deep color {deep_color}, at x {x}: {:?}, expected {expected:?}",
                [red, green, blue, alpha]
            );
        }
        Ok(())
    }

    #[test]
    fn native_glass_in_a_faded_group_opens_the_parent_once_and_only_where_it_shows() -> Result<()> {
        for deep_color in [false, true] {
            native_glass_in_a_faded_group_at(deep_color)?;
        }
        Ok(())
    }

    fn native_glass_in_a_faded_group_at(deep_color: bool) -> Result<()> {
        let canvas = scaled_bounds(0., 48., 8.);
        let glass = |id: u64, x: f32, width: f32| gpui::LiquidGlassRegion {
            id,
            order: 0,
            bounds: scaled_bounds(x, width, 8.),
            content_mask: canvas,
            corner_radius: ScaledPixels(0.),
            tint: None,
            style: Default::default(),
            group_id: None,
            alpha: 1.,
            triangle: None,
        };
        let mut scene = Scene::default();
        scene.insert_primitive(gpui::Quad {
            bounds: canvas,
            content_mask: ContentMask { bounds: canvas },
            background: gpui::red().into(),
            ..Default::default()
        });
        scene.push_group(0.5);
        scene.insert_liquid_glass(glass(1, 0., 16.));
        scene.insert_primitive(gpui::Quad {
            bounds: scaled_bounds(0., 16., 8.),
            content_mask: ContentMask {
                bounds: scaled_bounds(0., 16., 8.),
            },
            background: gpui::green().into(),
            ..Default::default()
        });
        scene.insert_liquid_glass(glass(2, 16., 16.));
        scene.insert_liquid_glass(glass(3, 24., 16.));
        scene.pop_group();
        scene.finish();
        assert_eq!(scene.liquid_glass_regions.len(), 3);
        assert!(
            scene
                .liquid_glass_regions
                .iter()
                .all(|region| region.alpha == 0.5)
        );

        let mut renderer =
            MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())))?;
        renderer.set_drawable_format(drawable_pixel_format(deep_color))?;
        let image =
            renderer.render_scene_to_image(&scene, size(DevicePixels(48), DevicePixels(8)))?;
        assert_eq!(
            renderer.group_masks[0].as_ref().unwrap().pixelFormat(),
            MTLPixelFormat::R8Unorm
        );
        renderer.set_drawable_size(size(DevicePixels(1), DevicePixels(1)), false);
        assert!(renderer.parked);
        assert!(renderer.instance_ring.buffer.is_none());
        assert!(renderer.group_textures.is_empty());
        assert!(renderer.group_masks.is_empty());
        renderer.set_drawable_size(size(DevicePixels(48), DevicePixels(8)), false);
        assert!(!renderer.parked);
        assert_eq!(
            renderer.render_scene_to_image(&scene, size(DevicePixels(48), DevicePixels(8)))?,
            image
        );
        let green = gpui::Rgba::from(gpui::green());
        let half_green = (green.g * 255. / 2.).round() as u8;
        for (x, expected) in [
            (8, [128, half_green, 0, 255]),
            (20, [128, 0, 0, 128]),
            (28, [128, 0, 0, 128]),
            (36, [128, 0, 0, 128]),
            (44, [255, 0, 0, 255]),
        ] {
            let image::Rgba(found) = *image.get_pixel(x, 4);
            assert!(
                found
                    .iter()
                    .zip(expected)
                    .all(|(channel, expected)| channel.abs_diff(expected) <= 2),
                "deep color {deep_color}, at x {x}: {found:?}, expected {expected:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_reused_renderer_keeps_each_group_mask_its_own() -> Result<()> {
        let canvas = scaled_bounds(0., 48., 8.);
        let scene_with = |first_has_glass: bool| {
            let mut scene = Scene::default();
            scene.insert_primitive(gpui::Quad {
                bounds: canvas,
                content_mask: ContentMask { bounds: canvas },
                background: gpui::red().into(),
                ..Default::default()
            });
            for (index, x) in [0., 24.].into_iter().enumerate() {
                scene.push_group(0.5);
                if index == 1 || first_has_glass {
                    scene.insert_liquid_glass(gpui::LiquidGlassRegion {
                        id: index as u64 + 1,
                        order: 0,
                        bounds: scaled_bounds(x, 16., 8.),
                        content_mask: canvas,
                        corner_radius: ScaledPixels(0.),
                        tint: None,
                        style: Default::default(),
                        group_id: None,
                        alpha: 1.,
                        triangle: None,
                    });
                } else {
                    scene.insert_primitive(gpui::Quad {
                        bounds: scaled_bounds(x, 16., 8.),
                        content_mask: ContentMask { bounds: canvas },
                        background: gpui::red().into(),
                        ..Default::default()
                    });
                }
                scene.pop_group();
            }
            scene.finish();
            scene
        };
        let mut renderer =
            MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())))?;
        renderer
            .render_scene_to_image(&scene_with(false), size(DevicePixels(48), DevicePixels(8)))?;
        let image = renderer
            .render_scene_to_image(&scene_with(true), size(DevicePixels(48), DevicePixels(8)))?;
        for x in [8, 32] {
            let image::Rgba([red, _, _, alpha]) = *image.get_pixel(x, 4);
            assert!(
                red.abs_diff(128) <= 2 && alpha.abs_diff(128) <= 2,
                "at x {x}: red {red}, alpha {alpha}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_group_far_from_the_origin_draws_its_shapes_where_they_belong() -> Result<()> {
        let window = size(DevicePixels(96), DevicePixels(48));
        let canvas = Bounds {
            origin: Point::default(),
            size: size(ScaledPixels(96.), ScaledPixels(48.)),
        };
        let card = Bounds {
            origin: Point {
                x: ScaledPixels(41.),
                y: ScaledPixels(19.),
            },
            size: size(ScaledPixels(30.), ScaledPixels(14.)),
        };
        let paint = |alpha: f32| {
            let shadow = gpui::Shadow {
                order: 0,
                blur_radius: ScaledPixels(3.),
                bounds: Bounds {
                    origin: Point {
                        x: ScaledPixels(32.),
                        y: ScaledPixels(12.),
                    },
                    size: size(ScaledPixels(48.), ScaledPixels(32.)),
                },
                corner_radii: gpui::Corners::all(ScaledPixels(6.)),
                content_mask: ContentMask { bounds: canvas },
                color: gpui::black().opacity(0.5 * alpha),
                shape_bounds: card,
                shape_corner_radii: gpui::Corners::all(ScaledPixels(6.)),
                inset: false.into(),
                knockout: 0,
            };
            let quad = gpui::Quad {
                bounds: card,
                content_mask: ContentMask { bounds: canvas },
                background: gpui::blue().opacity(alpha).into(),
                corner_radii: gpui::Corners::all(ScaledPixels(6.)),
                ..Default::default()
            };
            (shadow, quad)
        };
        let background = gpui::Quad {
            bounds: canvas,
            content_mask: ContentMask { bounds: canvas },
            background: gpui::white().into(),
            ..Default::default()
        };
        let mut grouped = Scene::default();
        grouped.insert_primitive(background);
        grouped.push_group(0.5);
        let (shadow, quad) = paint(1.);
        grouped.insert_primitive(shadow);
        grouped.pop_group();
        grouped.push_group(0.5);
        grouped.insert_primitive(quad);
        grouped.pop_group();
        grouped.finish();
        let mut faded = Scene::default();
        faded.insert_primitive(background);
        let (shadow, quad) = paint(0.5);
        faded.insert_primitive(shadow);
        faded.insert_primitive(quad);
        faded.finish();

        let mut renderer =
            MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())))?;
        let grouped_image = renderer.render_scene_to_image(&grouped, window)?;
        assert!(
            renderer
                .group_textures
                .iter()
                .all(|texture| texture.width() < 96 && texture.height() <= 64),
            "group textures are sized to their groups"
        );
        let faded_image = renderer.render_scene_to_image(&faded, window)?;
        let mut worst = 0;
        for (grouped, faded) in grouped_image.pixels().zip(faded_image.pixels()) {
            for (a, b) in grouped.0.iter().zip(faded.0) {
                worst = worst.max(a.abs_diff(b));
            }
        }
        assert!(worst <= 2, "largest channel difference {worst}");
        Ok(())
    }

    fn color_space_name(layer: &CAMetalLayer) -> Option<String> {
        layer
            .colorspace()
            .and_then(|space| CGColorSpace::name(Some(&space)))
            .map(|name| name.to_string())
    }

    #[test]
    fn a_window_layer_without_deep_color_stays_eight_bit() -> Result<()> {
        let today = CAMetalLayer::new();
        today.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        for (use_display_p3, name) in [
            (false, color_space_name(&today)),
            (true, Some(unsafe { kCGColorSpaceDisplayP3 }.to_string())),
        ] {
            let renderer = new_renderer(Default::default(), false, use_display_p3, false)?;
            let layer = renderer.layer().context("a window layer")?;
            assert_eq!(layer.pixelFormat(), MTLPixelFormat::BGRA8Unorm);
            assert_eq!(color_space_name(layer), name);
            assert!(!layer.wantsExtendedDynamicRangeContent());
        }
        Ok(())
    }

    #[test]
    fn a_deep_color_layer_draws_half_floats_in_extended_srgb_without_edr() -> Result<()> {
        for (use_display_p3, name) in [
            (false, unsafe { kCGColorSpaceExtendedSRGB }),
            (true, unsafe { kCGColorSpaceExtendedDisplayP3 }),
        ] {
            let renderer = new_renderer(Default::default(), false, use_display_p3, true)?;
            let layer = renderer.layer().context("a window layer")?;
            assert_eq!(layer.pixelFormat(), MTLPixelFormat::RGBA16Float);
            assert_eq!(color_space_name(layer), Some(name.to_string()));
            assert!(!layer.wantsExtendedDynamicRangeContent());
        }
        Ok(())
    }

    fn grey_steps(levels: &[f32], step: f32, height: f32) -> Scene {
        let mut scene = Scene::default();
        for (index, level) in levels.iter().enumerate() {
            let bounds = scaled_bounds(index as f32 * step, step, height);
            scene.insert_primitive(gpui::Quad {
                bounds,
                content_mask: ContentMask { bounds },
                background: gpui::Rgba {
                    r: *level,
                    g: *level,
                    b: *level,
                    a: 1.,
                }
                .into(),
                ..Default::default()
            });
        }
        scene.finish();
        scene
    }

    #[test]
    fn a_deep_color_drawable_keeps_steps_finer_than_eight_bits() -> Result<()> {
        let levels = [0.3, 0.3005, 0.301, 0.3015, 0.302, 0.3025, 0.303, 0.3035];
        let mut renderer = new_renderer(Default::default(), false, false, true)?;
        let layer = renderer.layer().context("a window layer")?.retain();
        layer.setFramebufferOnly(false);
        let viewport = size(DevicePixels(64), DevicePixels(8));
        renderer.update_drawable_size(viewport);
        let drawable = layer.nextDrawable().context("a drawable")?;
        let texture = drawable.texture();
        assert_eq!(texture.pixelFormat(), MTLPixelFormat::RGBA16Float);

        let command_buffer =
            renderer.render_frame(&grey_steps(&levels, 8., 8.), &texture, viewport)?;
        let bytes_per_row = 64 * drawable_bytes_per_pixel(texture.pixelFormat())?;
        let readback = renderer
            .device
            .newBufferWithLength_options(bytes_per_row * 8, MTLResourceOptions::StorageModeShared)
            .context("a readback buffer")?;
        let blit = command_buffer
            .blitCommandEncoder()
            .context("a blit encoder")?;
        unsafe {
            blit.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toBuffer_destinationOffset_destinationBytesPerRow_destinationBytesPerImage(
                &texture,
                0,
                0,
                MTLOrigin { x: 0, y: 0, z: 0 },
                MTLSize {
                    width: 64,
                    height: 8,
                    depth: 1,
                },
                &readback,
                0,
                bytes_per_row,
                bytes_per_row * 8,
            );
        }
        blit.endEncoding();
        command_buffer.commit();
        wait_until_rendered(&command_buffer)?;

        let bytes = unsafe {
            slice::from_raw_parts(readback.contents().as_ptr().cast::<u8>(), bytes_per_row * 8)
        };
        let pixels = drawable_pixels_to_rgba_f32(texture.pixelFormat(), bytes)?;
        let greens: Vec<f32> = (0..levels.len())
            .map(|index| pixels[(4 * 64 + index * 8 + 4) * 4 + 1])
            .collect();
        assert!(
            greens.windows(2).all(|pair| pair[0] < pair[1]),
            "every step finer than 8 bits reads apart: {greens:?}"
        );
        for (index, level) in levels.iter().enumerate() {
            let at = (4 * 64 + index * 8 + 4) * 4;
            for channel in &pixels[at..at + 3] {
                assert!(
                    (channel - level).abs() < 0.00025,
                    "step {index}: the drawable holds {channel} for {level}"
                );
            }
            assert_eq!(pixels[at + 3], 1.);
        }
        Ok(())
    }

    #[test]
    fn every_pipeline_draws_the_same_into_a_deep_color_target() -> Result<()> {
        let canvas = scaled_bounds(0., 48., 24.);
        let mut scene = Scene::default();
        scene.insert_primitive(gpui::Quad {
            bounds: canvas,
            content_mask: ContentMask { bounds: canvas },
            background: gpui::Rgba {
                r: 0.2,
                g: 0.4,
                b: 0.6,
                a: 1.,
            }
            .into(),
            ..Default::default()
        });
        let card = scaled_bounds(8., 24., 12.);
        scene.insert_primitive(gpui::Shadow {
            order: 0,
            blur_radius: ScaledPixels(6.),
            bounds: card,
            corner_radii: gpui::Corners::all(ScaledPixels(4.)),
            content_mask: ContentMask { bounds: canvas },
            color: gpui::black().opacity(0.5),
            shape_bounds: card,
            shape_corner_radii: gpui::Corners::all(ScaledPixels(4.)),
            inset: Default::default(),
            knockout: 0,
        });
        scene.insert_primitive(gpui::Quad {
            bounds: card,
            content_mask: ContentMask { bounds: canvas },
            background: gpui::Rgba {
                r: 1.,
                g: 0.5,
                b: 0.,
                a: 0.6,
            }
            .into(),
            corner_radii: gpui::Corners::all(ScaledPixels(4.)),
            ..Default::default()
        });
        scene.insert_primitive(gpui::Underline {
            order: 0,
            pad: 0,
            bounds: scaled_bounds(4., 40., 3.),
            content_mask: ContentMask { bounds: canvas },
            color: gpui::white(),
            thickness: ScaledPixels(2.),
            wavy: Default::default(),
        });
        let video = scaled_bounds(32., 16., 16.);
        scene.insert_primitive(PaintSurface {
            order: 0,
            bounds: video,
            content_mask: ContentMask { bounds: video },
            image_buffer: nv12_surface(20, 16),
        });
        scene.insert_primitive(gpui::Quad {
            bounds: video,
            content_mask: ContentMask { bounds: video },
            background: gpui::white().opacity(0.5).into(),
            ..Default::default()
        });
        scene.finish();

        let viewport = size(DevicePixels(48), DevicePixels(24));
        let mut renderer =
            MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())))?;
        let standard = renderer.render_scene_to_image(&scene, viewport)?;
        let standard_video = renderer.render_scene_to_float_image(&scene, viewport)?;
        renderer.set_drawable_format(drawable_pixel_format(true))?;
        let deep = renderer.render_scene_to_image(&scene, viewport)?;
        let deep_video = renderer.render_scene_to_float_image(&scene, viewport)?;
        let (standard_video, deep_video) = (
            standard_video.get_pixel(40, 8).0,
            deep_video.get_pixel(40, 8).0,
        );
        assert!(
            standard_video
                .iter()
                .zip(deep_video)
                .all(|(a, b)| (a - b).abs() < 0.01),
            "saturated video under a half-white quad: {standard_video:?} standard, {deep_video:?} deep"
        );
        let worst = standard
            .pixels()
            .zip(deep.pixels())
            .flat_map(|(a, b)| a.0.into_iter().zip(b.0).map(|(a, b)| a.abs_diff(b)))
            .max();
        assert!(worst.is_some_and(|worst| worst <= 2), "{worst:?}");
        assert!(
            standard
                .pixels()
                .any(|pixel| pixel.0 != standard.get_pixel(0, 0).0),
            "the scene draws more than its background"
        );
        Ok(())
    }

    fn half_bits(value: f32) -> u16 {
        if value == 0. {
            return 0;
        }
        let bits = value.to_bits();
        let exponent = ((bits >> 23) & 0xff) as i32 - 127 + 15;
        assert!(value > 0. && (1..31).contains(&exponent), "{value}");
        (((exponent as u32) << 10) + (((bits & 0x7f_ffff) + 0x1000) >> 13)) as u16
    }

    struct Ramp(Arc<gpui::RenderImage>);

    impl gpui::Render for Ramp {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            use gpui::{ParentElement, Styled, StyledImage, px};
            gpui::div().size_full().bg(gpui::black()).child(
                gpui::img(self.0.clone())
                    .absolute()
                    .left_0()
                    .top_0()
                    .w(px(16.))
                    .h(px(4.))
                    .object_fit(gpui::ObjectFit::Fill),
            )
        }
    }

    #[test]
    fn a_half_float_image_keeps_alpha_steps_finer_than_eight_bits_in_a_deep_window() -> Result<()> {
        use gpui::{AppContext, px};
        let alphas: Vec<f32> = (0..16).map(|step| 0.05 + step as f32 * 0.0005).collect();
        let row: Vec<u16> = alphas
            .iter()
            .flat_map(|&alpha| {
                [
                    half_bits(1.),
                    half_bits(1.),
                    half_bits(1.),
                    half_bits(alpha),
                ]
            })
            .collect();
        let pixels = row.repeat(4);
        let image = Arc::new(gpui::RenderImage::from_rgba_half_floats(16, 4, &pixels)?);
        let mut cx = gpui::HeadlessAppContext::with_platform(
            Arc::new(gpui::NoopTextSystem::new()),
            Arc::new(()),
            || {
                Ok(Some(Box::new(MetalHeadlessRenderer::new()?)
                    as Box<dyn gpui::PlatformHeadlessRenderer>))
            },
        );
        let bounds = Bounds::new(gpui::point(px(0.), px(0.)), size(px(16.), px(4.)));
        let window = cx.update(|cx| {
            cx.open_window(
                gpui::WindowOptions {
                    window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                    focus: false,
                    show: false,
                    deep_color: true,
                    ..Default::default()
                },
                |_, cx| cx.new(|_| Ramp(image)),
            )
        })?;
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, _| window.refresh())?;
        cx.run_until_parked();
        let shot = cx.update_window(window.into(), |_, window, _| {
            window.render_to_float_image(1.)
        })??;
        let scale = shot.width() / 16;
        let read: Vec<f32> = (0..16)
            .map(|step| {
                (0..scale)
                    .map(|dx| shot.get_pixel(step * scale + dx, shot.height() / 2).0[1])
                    .sum::<f32>()
                    / scale as f32
            })
            .collect();
        let inner = &read[1..15];
        assert!(
            inner.windows(2).all(|pair| pair[0] < pair[1]),
            "every alpha step finer than 8 bits reads apart: {read:?}"
        );
        for (read, alpha) in inner.iter().zip(&alphas[1..15]) {
            assert!((read - alpha).abs() < 0.0002, "{read} for alpha {alpha}");
        }
        Ok(())
    }

    fn composited_swatch(
        deep_color: bool,
        use_display_p3: bool,
        swatch: gpui::Rgba,
    ) -> Result<[f32; 3]> {
        use objc2_quartz_core::{
            CACurrentMediaTime, CALayer, CARenderer, CATransaction, kCARendererColorSpace,
            kCARendererMetalCommandQueue,
        };
        let mut renderer = new_renderer(Default::default(), false, use_display_p3, deep_color)?;
        renderer.update_drawable_size(size(DevicePixels(8), DevicePixels(8)));
        let layer = renderer.layer().context("a window layer")?.retain();
        let frame = objc2_core_foundation::CGRect::new(
            objc2_core_foundation::CGPoint::new(0., 0.),
            CGSize::new(8., 8.),
        );
        layer.setFrame(frame);
        let root = CALayer::new();
        root.setFrame(frame);
        root.addSublayer(&layer);
        let bounds = scaled_bounds(0., 8., 8.);
        let mut scene = Scene::default();
        scene.insert_primitive(gpui::Quad {
            bounds,
            content_mask: ContentMask { bounds },
            background: swatch.into(),
            ..Default::default()
        });
        scene.finish();
        renderer
            .draw(&scene)
            .context("the swatch frame")
            .and_then(|frame| wait_until_rendered(&frame))?;

        let descriptor = MTLTextureDescriptor::new();
        unsafe {
            descriptor.setWidth(8);
            descriptor.setHeight(8);
        }
        descriptor.setPixelFormat(MTLPixelFormat::RGBA16Float);
        descriptor.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
        descriptor.setStorageMode(MTLStorageMode::Shared);
        let target = renderer
            .device
            .newTextureWithDescriptor(&descriptor)
            .context("a compositor target")?;
        let display = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceDisplayP3 }))
            .context("the Display P3 colour space")?;
        let display_object: &objc2::runtime::AnyObject =
            unsafe { &*(&*display as *const CGColorSpace).cast() };
        let queue_object: &objc2::runtime::AnyObject = unsafe {
            &*(&*renderer.command_queue as *const ProtocolObject<dyn MTLCommandQueue>).cast()
        };
        let options = objc2_foundation::NSDictionary::from_slices(
            &[unsafe { kCARendererColorSpace }, unsafe {
                kCARendererMetalCommandQueue
            }],
            &[display_object, queue_object],
        );
        let options: &objc2_foundation::NSDictionary =
            unsafe { &*Retained::as_ptr(&options).cast() };
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        let compositor =
            unsafe { CARenderer::rendererWithMTLTexture_options(&target, Some(options)) };
        compositor.setLayer(Some(&root));
        compositor.setBounds(frame);
        CATransaction::commit();
        CATransaction::flush();
        std::thread::sleep(std::time::Duration::from_millis(50));
        unsafe { compositor.beginFrameAtTime_timeStamp(CACurrentMediaTime(), ptr::null_mut()) };
        compositor.addUpdateRect(frame);
        compositor.render();
        compositor.endFrame();
        let done = renderer
            .command_queue
            .commandBuffer()
            .context("a command buffer")?;
        done.commit();
        wait_until_rendered(&done)?;
        let pixels = read_texture_to_float_image(&target)?;
        let [red, green, blue, _] = pixels.get_pixel(4, 4).0;
        Ok([red, green, blue])
    }

    #[test]
    fn turning_deep_color_on_keeps_core_animations_colours() -> Result<()> {
        let swatches = [
            gpui::Rgba {
                r: 1.,
                g: 0.,
                b: 0.,
                a: 1.,
            },
            gpui::Rgba {
                r: 0.565,
                g: 0.808,
                b: 0.004,
                a: 1.,
            },
            gpui::Rgba {
                r: 0.3,
                g: 0.3,
                b: 0.3,
                a: 1.,
            },
        ];
        for use_display_p3 in [false, true] {
            for swatch in swatches {
                let today = composited_swatch(false, use_display_p3, swatch)?;
                let deep = composited_swatch(true, use_display_p3, swatch)?;
                for (today, deep) in today.iter().zip(deep) {
                    assert!(
                        (today - deep).abs() <= 0.003,
                        "Display P3 {use_display_p3}, {swatch:?}: 8-bit layer shows {today}, deep layer {deep}"
                    );
                }
            }
        }
        let red = composited_swatch(true, false, swatches[0])?;
        assert!(
            red[0] < 0.95 && red[1] > 0.1,
            "a deep layer is colour managed as sRGB, as today's layer is: {red:?}"
        );
        Ok(())
    }

    #[test]
    fn half_floats_read_back_exactly() {
        for (bits, value) in [
            (0x0000u16, 0.),
            (0x3c00, 1.),
            (0x3800, 0.5),
            (0x34cd, 0.300_048_83),
            (0xc000, -2.),
            (0x0001, 2f32.powi(-24)),
            (0x7bff, 65504.),
        ] {
            assert_eq!(half_to_f32(bits), value, "{bits:#06x}");
        }
        assert_eq!(half_to_f32(0x7c00), f32::INFINITY);
        assert!(half_to_f32(0x7e00).is_nan());
    }

    #[test]
    fn draw_reports_whether_it_submitted_a_frame() -> Result<()> {
        let mut renderer = MetalRenderer::new(Default::default(), false, false)?;
        renderer.update_drawable_size(size(DevicePixels(16), DevicePixels(16)));
        assert!(finished(renderer.draw(&Scene::default()))?);

        let bounds = scaled_bounds(0., 16., 16.);
        let mut scene = Scene::default();
        scene.insert_primitive(PaintSurface {
            order: 0,
            bounds,
            content_mask: ContentMask { bounds },
            image_buffer: bgra_surface(16, 16),
        });
        scene.finish();
        assert!(
            renderer.draw(&scene).is_none(),
            "a frame that fails to encode is not submitted"
        );

        renderer.set_display_link_attached(true);
        assert!(
            renderer.draw(&Scene::default()).is_none(),
            "an attached renderer without a drawable skips the frame"
        );
        Ok(())
    }

    #[test]
    fn a_frame_that_fails_to_draw_leaves_the_layer_opacity_alone() -> Result<()> {
        let mut renderer = MetalRenderer::new(Default::default(), false, false)?;
        renderer.update_drawable_size(size(DevicePixels(16), DevicePixels(16)));
        let bounds = scaled_bounds(0., 16., 16.);
        let mut glass = Scene::default();
        glass.insert_liquid_glass(gpui::LiquidGlassRegion {
            id: 1,
            order: 0,
            bounds,
            content_mask: bounds,
            corner_radius: ScaledPixels(0.),
            tint: None,
            style: Default::default(),
            group_id: None,
            alpha: 1.,
            triangle: None,
        });
        glass.finish();
        assert!(finished(renderer.draw(&glass))?);
        let is_opaque = |renderer: &MetalRenderer| renderer.layer().unwrap().isOpaque();
        assert!(!is_opaque(&renderer), "glass shows through the layer");

        let mut failing = Scene::default();
        failing.insert_primitive(PaintSurface {
            order: 0,
            bounds,
            content_mask: ContentMask { bounds },
            image_buffer: bgra_surface(16, 16),
        });
        failing.finish();
        assert!(renderer.draw(&failing).is_none());
        assert!(
            !is_opaque(&renderer),
            "the glass frame is still on screen, so the layer stays translucent"
        );

        assert!(finished(renderer.draw(&Scene::default()))?);
        assert!(
            is_opaque(&renderer),
            "the frame without glass made it opaque"
        );
        Ok(())
    }

    #[test]
    fn display_time_rejects_skipped_and_invalid_frames() {
        for value in [0., -1., f64::NAN, f64::INFINITY, f64::MAX] {
            assert_eq!(display_time(value), None);
        }
        assert_eq!(display_time(42.125), Some(Duration::from_millis(42_125)));
    }

    struct RecordedDrawableIvars {
        handlers: Mutex<Vec<RcBlock<DisplayTimeHandler>>>,
        texture: Retained<ProtocolObject<dyn MTLTexture>>,
        presents: Arc<std::sync::atomic::AtomicUsize>,
    }

    objc2::define_class!(
        #[unsafe(super(NSObject))]
        #[name = "GPUIAppleRecordedDrawable"]
        #[ivars = RecordedDrawableIvars]
        struct RecordedDrawable;

        unsafe impl NSObjectProtocol for RecordedDrawable {}

        unsafe impl MTLDrawable for RecordedDrawable {
            #[unsafe(method(present))]
            fn present(&self) {
                self.record_present();
            }

            #[unsafe(method(presentAtTime:))]
            fn present_at_time(&self, _presentation_time: f64) {
                self.record_present();
            }

            #[unsafe(method(presentAfterMinimumDuration:))]
            fn present_after_minimum_duration(&self, _duration: f64) {
                self.record_present();
            }

            #[unsafe(method(addPresentedHandler:))]
            fn add_presented_handler(&self, handler: *mut block2::DynBlock<DisplayTimeHandler>) {
                if let Some(handler) = unsafe { RcBlock::copy(handler) } {
                    self.ivars().handlers.lock().push(handler);
                }
            }

            #[unsafe(method(presentedTime))]
            fn presented_time(&self) -> f64 {
                42.125
            }

            #[unsafe(method(drawableID))]
            fn drawable_id(&self) -> usize {
                73
            }
        }

        unsafe impl CAMetalDrawable for RecordedDrawable {
            #[unsafe(method(texture))]
            fn texture(&self) -> *mut ProtocolObject<dyn MTLTexture> {
                Retained::as_ptr(&self.ivars().texture).cast_mut()
            }

            #[unsafe(method(layer))]
            fn layer(&self) -> *mut CAMetalLayer {
                ptr::null_mut()
            }
        }
    );

    impl RecordedDrawable {
        fn new(
            texture: Retained<ProtocolObject<dyn MTLTexture>>,
            presents: Arc<std::sync::atomic::AtomicUsize>,
        ) -> Retained<Self> {
            let this = Self::alloc().set_ivars(RecordedDrawableIvars {
                handlers: Mutex::default(),
                texture,
                presents,
            });
            unsafe { objc2::msg_send![super(this), init] }
        }

        fn record_present(&self) {
            let handlers = mem::take(&mut *self.ivars().handlers.lock());
            for handler in handlers {
                handler.call((ptr::NonNull::from(ProtocolObject::from_ref(self)),));
            }
            self.ivars()
                .presents
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    #[test]
    fn zero_wait_assigns_each_completed_frame_to_exactly_one_presenter() {
        for completed_first in [false, true] {
            let handoff = TransactionHandoff::new(false);
            if completed_first {
                assert!(!handoff.mark_ready(MTLCommandBufferStatus::Completed));
            }
            let immediate = handoff.wait_for_ready(Duration::ZERO);
            assert_eq!(immediate, completed_first);
            assert!(!handoff.is_ready_after_hand_off());
            if !completed_first {
                assert!(handoff.mark_ready(MTLCommandBufferStatus::Completed));
            }
            assert_ne!(immediate, handoff.is_ready_after_hand_off());
            assert!(!handoff.failed());
        }
    }

    #[test]
    fn a_failed_render_releases_the_handoff_without_publishing_its_image() {
        for deferred in [false, true] {
            let handoff = TransactionHandoff::new(false);
            if deferred {
                assert!(!handoff.wait_for_ready(Duration::ZERO));
            }
            assert!(handoff.mark_ready(MTLCommandBufferStatus::Error));
            assert!(!handoff.wait_for_ready(Duration::ZERO));
            assert!(!handoff.is_ready_after_hand_off());
            assert!(handoff.failed());
        }
    }

    #[test]
    fn consecutive_chrome_frames_share_the_last_available_drawable() -> Result<()> {
        for deep_color in [false, true] {
            let mut renderer =
                MetalRenderer::new_with_deep_color(Default::default(), false, false, deep_color)?;
            renderer.update_drawable_size(size(DevicePixels(37), DevicePixels(17)));
            renderer.set_deferred_present_ready(Some(Arc::new(|| {})));
            renderer.set_chrome_transaction(true);
            let layer = renderer.layer().context("the Metal layer")?.retain();
            let _held = (1..layer.maximumDrawableCount())
                .map(|_| layer.nextDrawable().context("reserve a drawable"))
                .collect::<Result<Vec<_>>>()?;
            for _ in 0..6 {
                objc2::rc::autoreleasepool(|_| -> Result<()> {
                    let previous = unsafe { layer.contents() };
                    assert!(finished(renderer.draw(&Scene::default()))?);
                    if let Some(present) = renderer.take_deferred_present() {
                        assert!(present.observable_drawable().is_none());
                        present.present();
                    }
                    let current = unsafe { layer.contents() }.context("chrome surface")?;
                    assert!(previous.is_none_or(|old| !ptr::eq(&*old, &*current)));
                    Ok(())
                })?;
            }
        }
        Ok(())
    }

    #[test]
    fn idle_parking_preserves_the_displayed_chrome_until_a_steady_draw() -> Result<()> {
        let mut renderer = MetalRenderer::new(Default::default(), false, false)?;
        let full = size(DevicePixels(32), DevicePixels(16));
        renderer.update_drawable_size(full);
        renderer.set_chrome_transaction(true);
        renderer.set_deferred_present_ready(Some(Arc::new(|| {})));
        let layer = renderer.layer().context("the Metal layer")?.retain();
        let submitted = renderer.set_display_time_callback(Arc::new(|_, _| {}));
        let drawable = layer.nextDrawable().context("a chrome drawable")?;
        let surface = drawable.texture().iosurface().context("the chrome image")?;
        let pooled: &objc2::runtime::AnyObject = (*surface).as_ref();
        renderer.set_display_link_attached(true);
        renderer.set_frame_drawable(Some(drawable));
        assert!(finished(renderer.draw(&Scene::default()))?);
        assert_eq!(submitted.take(), None);
        if let Some(present) = renderer.take_deferred_present() {
            assert!(present.observable_drawable().is_none());
            present.present();
        }
        renderer.set_display_link_attached(false);
        let image = unsafe { layer.contents() }.context("displayed chrome")?;
        assert!(!ptr::eq(&*image, pooled));
        let showing = || unsafe { layer.contents() }.is_some_and(|c| ptr::eq(&*c, &*image));
        assert!(showing());
        renderer.set_drawable_size(size(DevicePixels(1), DevicePixels(1)), false);
        assert!(renderer.parked);
        assert_eq!(layer.drawableSize(), CGSize::new(1., 1.));
        assert!(showing(), "idle parking replaced the visible chrome");
        renderer.set_drawable_size(full, false);
        assert!(showing(), "unparking exposed the old queue");
        renderer.set_chrome_transaction(false);
        let stall = renderer.stall_gpu_queue()?;
        let steady = renderer.draw(&Scene::default());
        let held = showing();
        stall.release();
        assert!(
            held,
            "the queue was restored before its replacement rendered"
        );
        assert!(finished(steady)?);
        let present = renderer.take_deferred_present().context("steady frame")?;
        assert!(present.is_ready());
        assert!(showing());
        assert!(present.observable_drawable().is_none());
        present.present();
        assert!(submitted.take().is_none());
        assert!(renderer.uses_chrome_surfaces());
        assert!(!showing());
        Ok(())
    }

    #[test]
    fn chrome_surfaces_clear_the_display_id_without_arming_a_handler() -> Result<()> {
        let mut renderer = MetalRenderer::new(Default::default(), false, false)?;
        renderer.update_drawable_size(size(DevicePixels(16), DevicePixels(16)));
        let backing = renderer
            .layer()
            .unwrap()
            .nextDrawable()
            .context("a drawable")?;
        let recorded = RecordedDrawable::new(backing.texture(), Default::default());
        let drawable = ProtocolObject::<dyn CAMetalDrawable>::from_ref(&*recorded);
        let times = Arc::new(Mutex::new(Vec::new()));
        let submitted = renderer.set_display_time_callback({
            let times = times.clone();
            Arc::new(move |id, at| times.lock().push((id, at)))
        });
        submitted.set(Some(72));
        renderer.set_deferred_present_ready(Some(Arc::new(|| {})));
        renderer.set_chrome_transaction(true);
        renderer.observe_display_time(drawable);
        assert_eq!(submitted.get(), None);
        assert!(recorded.ivars().handlers.lock().is_empty());
        assert!(times.lock().is_empty());

        renderer.set_chrome_transaction(false);
        renderer.observe_display_time(drawable);
        assert_eq!(submitted.take(), Some(73));
        assert_eq!(recorded.ivars().handlers.lock().len(), 1);
        drawable.present();
        assert_eq!(*times.lock(), [(73, Duration::from_millis(42_125))]);
        Ok(())
    }

    #[test]
    fn chrome_keeps_the_layer_transactional_across_frame_driver_changes() -> Result<()> {
        let mut renderer = MetalRenderer::new(Default::default(), false, false)?;
        let layer = renderer.layer().context("the Metal layer")?.retain();
        renderer.set_chrome_transaction(true);
        renderer.set_presents_with_transaction(true);
        renderer.set_presents_with_transaction(false);
        assert!(layer.presentsWithTransaction());
        renderer.set_chrome_transaction(false);
        assert!(!layer.presentsWithTransaction());
        renderer.set_presents_with_transaction(true);
        renderer.set_chrome_transaction(true);
        renderer.set_chrome_transaction(false);
        assert!(layer.presentsWithTransaction());
        Ok(())
    }

    #[test]
    fn a_transaction_present_does_not_hold_the_main_thread_on_a_stalled_gpu() -> Result<()> {
        use std::{
            sync::atomic::{AtomicUsize, Ordering},
            time::{Duration, Instant},
        };
        let mut renderer = MetalRenderer::new(Default::default(), false, false)?;
        renderer.update_drawable_size(size(DevicePixels(16), DevicePixels(16)));
        let texture = renderer
            .layer()
            .and_then(|layer| layer.nextDrawable())
            .context("a drawable")?
            .texture();
        let presents = Arc::new(AtomicUsize::new(0));
        let drawable = RecordedDrawable::new(texture, presents.clone());
        renderer.set_display_link_attached(true);
        renderer.set_presents_with_transaction(true);
        renderer.set_frame_drawable(Some(ProtocolObject::from_retained(drawable)));

        let stall = renderer.stall_gpu_queue()?;
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(3));
            stall.release();
        });
        let started = Instant::now();
        let rendered = renderer.draw(&Scene::default());
        let waited = started.elapsed();
        assert!(
            waited < Duration::from_millis(500),
            "the main thread waited {waited:?} for the GPU to schedule a transaction frame"
        );
        assert_eq!(renderer.transaction_presents_handed_off(), 1);
        let rendered = rendered.context("the frame was submitted")?;
        releaser.join().unwrap();
        wait_until_rendered(&rendered)?;
        let deadline = Instant::now() + Duration::from_secs(2);
        while presents.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(
            presents.load(Ordering::SeqCst),
            1,
            "the frame presents once the GPU schedules it"
        );
        Ok(())
    }

    #[test]
    fn transaction_wait_overrides_are_bounded() {
        assert_eq!(
            parse_transaction_schedule_wait(Some(" 4 ")),
            Some(Duration::from_millis(4))
        );
        assert_eq!(
            parse_transaction_schedule_wait(Some("99999")),
            Some(Duration::from_millis(1000))
        );
        assert_eq!(parse_transaction_schedule_wait(Some("fast")), None);
        assert_eq!(parse_transaction_schedule_wait(None), None);
    }

    #[test]
    fn a_handed_off_present_waits_for_its_owner_to_present_it() -> Result<()> {
        use std::{
            sync::atomic::{AtomicUsize, Ordering},
            time::{Duration, Instant},
        };
        let mut renderer = MetalRenderer::new(Default::default(), false, false)?;
        renderer.update_drawable_size(size(DevicePixels(16), DevicePixels(16)));
        let texture = renderer
            .layer()
            .and_then(|layer| layer.nextDrawable())
            .context("a drawable")?
            .texture();
        let presents = Arc::new(AtomicUsize::new(0));
        let drawable = RecordedDrawable::new(texture, presents.clone());
        let display_times = Arc::new(Mutex::new(Vec::new()));
        let replaced = renderer.set_display_time_callback({
            let display_times = display_times.clone();
            Arc::new(move |id, _| display_times.lock().push((id, Duration::ZERO)))
        });
        let submitted = renderer.set_display_time_callback({
            let display_times = display_times.clone();
            Arc::new(move |id, time| display_times.lock().push((id, time)))
        });
        assert_eq!(submitted.get(), None);
        let readied = Arc::new(AtomicUsize::new(0));
        renderer.set_deferred_present_ready(Some({
            let readied = readied.clone();
            Arc::new(move || {
                readied.fetch_add(1, Ordering::SeqCst);
            })
        }));
        renderer.set_display_link_attached(true);
        renderer.set_presents_with_transaction(true);
        renderer.set_frame_drawable(Some(ProtocolObject::from_retained(drawable)));

        let stall = renderer.stall_gpu_queue()?;
        let started = Instant::now();
        let rendered = renderer
            .draw(&Scene::default())
            .context("a submitted frame")?;
        assert!(started.elapsed() < Duration::from_millis(500));
        assert_eq!(replaced.get(), None);
        let id = submitted.take().context("the submitted drawable ID")?;
        assert_eq!(id, 73);
        assert_eq!(submitted.take(), None);
        assert_eq!(renderer.transaction_presents_handed_off(), 1);
        let deferred = renderer
            .take_deferred_present()
            .context("the handed-off frame waits for its owner")?;
        assert!(renderer.take_deferred_present().is_none());
        assert!(!deferred.is_ready());
        stall.release();
        wait_until_rendered(&rendered)?;
        let deadline = Instant::now() + Duration::from_secs(2);
        while readied.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(readied.load(Ordering::SeqCst), 1);
        assert!(deferred.is_ready());
        assert_eq!(
            presents.load(Ordering::SeqCst),
            0,
            "the scheduled handler leaves the present to the frame's owner"
        );
        assert!(display_times.lock().is_empty());
        deferred.present();
        assert_eq!(*display_times.lock(), [(id, Duration::from_millis(42_125))]);
        assert_eq!(presents.load(Ordering::SeqCst), 1);
        Ok(())
    }

    #[test]
    fn render_to_image_rejects_zero_sized_layer() -> Result<()> {
        let mut renderer = MetalRenderer::new(Default::default(), false, false)?;
        for (width, height) in [(0, 0), (0, 64), (64, 0)] {
            renderer.update_drawable_size(size(DevicePixels(width), DevicePixels(height)));
            assert!(renderer.render_to_image(&Scene::default()).is_err());
        }
        Ok(())
    }

    #[test]
    fn display_link_mode_consumes_and_clears_drawables() -> Result<()> {
        let mut renderer = MetalRenderer::new(Default::default(), false, false)?;
        renderer.update_drawable_size(size(DevicePixels(64), DevicePixels(64)));
        let drawable = renderer
            .layer()
            .and_then(|layer| layer.nextDrawable())
            .context("window renderer must supply a drawable")?;

        renderer.set_display_link_attached(true);
        assert!(matches!(
            renderer.display_link_mode,
            DisplayLinkMode::Attached { drawable: None }
        ));
        assert!(
            renderer
                .set_frame_drawable(Some(drawable.clone()))
                .is_none()
        );
        assert!(matches!(
            renderer.display_link_mode,
            DisplayLinkMode::Attached { drawable: Some(_) }
        ));
        assert!(finished(renderer.draw(&Scene::default()))?);
        assert!(matches!(
            renderer.display_link_mode,
            DisplayLinkMode::Attached { drawable: None }
        ));
        // A frame that drew consumed its drawable; one that didn't hands it back.
        assert!(
            renderer
                .set_frame_drawable(Some(drawable.clone()))
                .is_none()
        );
        assert!(renderer.set_frame_drawable(None).is_some());

        renderer.set_frame_drawable(Some(drawable));
        renderer.set_display_link_attached(false);
        assert!(matches!(
            renderer.display_link_mode,
            DisplayLinkMode::Detached
        ));
        Ok(())
    }

    fn nv12_surface(luma: u8, chroma: u8) -> CFRetained<CVPixelBuffer> {
        let keys = unsafe {
            [
                kCVPixelBufferIOSurfacePropertiesKey,
                kCVPixelBufferMetalCompatibilityKey,
            ]
        };
        let attributes = CFDictionary::<_, CFType>::from_slices(
            &keys,
            &[
                &CFDictionary::<CFType, CFType>::empty(),
                CFBoolean::new(true),
            ],
        );
        let mut image_buffer = ptr::null_mut();
        assert_eq!(
            unsafe {
                CVPixelBufferCreate(
                    None,
                    16,
                    16,
                    kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
                    Some(attributes.as_opaque()),
                    ptr::NonNull::from(&mut image_buffer),
                )
            },
            kCVReturnSuccess
        );
        let image_buffer = ptr::NonNull::new(image_buffer).unwrap();
        let image_buffer = unsafe { CFRetained::from_raw(image_buffer) };
        unsafe {
            assert_eq!(
                CVPixelBufferLockBaseAddress(&image_buffer, CVPixelBufferLockFlags::empty()),
                kCVReturnSuccess
            );
            for (plane, value) in [(0, luma), (1, chroma)] {
                let bytes = CVPixelBufferGetBaseAddressOfPlane(&image_buffer, plane).cast::<u8>();
                let length = CVPixelBufferGetBytesPerRowOfPlane(&image_buffer, plane)
                    * CVPixelBufferGetHeightOfPlane(&image_buffer, plane);
                slice::from_raw_parts_mut(bytes, length).fill(value);
            }
            assert_eq!(
                CVPixelBufferUnlockBaseAddress(&image_buffer, CVPixelBufferLockFlags::empty()),
                kCVReturnSuccess
            );
        }
        image_buffer
    }

    #[test]
    fn render_core_video_surface() {
        let image_buffer = nv12_surface(128, 128);

        let bounds = Bounds {
            origin: Point::default(),
            size: size(ScaledPixels(16.0), ScaledPixels(16.0)),
        };
        let mut scene = Scene::default();
        scene.insert_primitive(PaintSurface {
            order: 0,
            bounds,
            content_mask: ContentMask { bounds },
            image_buffer: image_buffer.clone(),
        });
        drop(image_buffer);
        scene.finish();

        let mut renderer =
            MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())))
                .unwrap();
        let image = renderer
            .render_scene_to_image(&scene, size(DevicePixels(16), DevicePixels(16)))
            .unwrap();
        for image::Rgba([red, green, blue, alpha]) in image.pixels() {
            assert!(red.abs_diff(128) <= 2);
            assert!(green.abs_diff(128) <= 2);
            assert!(blue.abs_diff(128) <= 2);
            assert_eq!(*alpha, 255);
        }

        let descriptor = MTLTextureDescriptor::new();
        unsafe {
            descriptor.setWidth(16);
            descriptor.setHeight(16);
        }
        descriptor.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        descriptor.setUsage(MTLTextureUsage::RenderTarget);
        let uses_shared_storage = cfg!(target_os = "ios") || renderer.is_apple_gpu;
        descriptor.setStorageMode(if uses_shared_storage {
            MTLStorageMode::Shared
        } else {
            MTLStorageMode::Managed
        });
        let target_texture = renderer
            .device
            .newTextureWithDescriptor(&descriptor)
            .unwrap();
        let command_buffer = renderer
            .render_frame(
                &scene,
                &target_texture,
                size(DevicePixels(16), DevicePixels(16)),
            )
            .unwrap();
        if !uses_shared_storage {
            let blit = command_buffer.blitCommandEncoder().unwrap();
            blit.synchronizeResource(ProtocolObject::from_ref(&*target_texture));
            blit.endEncoding();
        }
        drop(scene);
        drop(renderer);
        command_buffer.commit();
        wait_until_rendered(&command_buffer).unwrap();
        assert_eq!(read_texture_to_image(&target_texture).unwrap(), image);
    }

    fn knocked_out_shadow_scene(shadowed: bool, knocked_out: bool) -> Scene {
        let canvas = Bounds {
            origin: Point::default(),
            size: size(ScaledPixels(96.), ScaledPixels(80.)),
        };
        let element = Bounds {
            origin: Point {
                x: ScaledPixels(24.),
                y: ScaledPixels(20.),
            },
            size: size(ScaledPixels(48.), ScaledPixels(36.)),
        };
        let offset = Point {
            x: ScaledPixels(0.),
            y: ScaledPixels(4.),
        };
        let shape_bounds = Bounds {
            origin: Point {
                x: element.origin.x + offset.x,
                y: element.origin.y + offset.y,
            },
            size: element.size,
        };
        let mut scene = Scene::default();
        scene.insert_primitive(gpui::Quad {
            bounds: canvas,
            content_mask: ContentMask { bounds: canvas },
            background: gpui::Rgba {
                r: 0.925,
                g: 0.85,
                b: 0.87,
                a: 1.,
            }
            .into(),
            ..Default::default()
        });
        if shadowed {
            let blur_radius = ScaledPixels(8.);
            scene.insert_primitive(gpui::Shadow {
                order: 0,
                blur_radius,
                bounds: shape_bounds.dilate(blur_radius * 3.),
                corner_radii: gpui::Corners::default(),
                content_mask: ContentMask { bounds: canvas },
                color: gpui::black().opacity(0.4),
                shape_bounds,
                shape_corner_radii: gpui::Corners::all(ScaledPixels(14.)),
                inset: false.into(),
                knockout: if knocked_out {
                    gpui::Shadow::knockout_from_shape(offset)
                } else {
                    0
                },
            });
        }
        scene.finish();
        scene
    }

    #[test]
    fn a_knocked_out_shadow_leaves_its_element_untouched_and_shades_only_outside() -> Result<()> {
        let window = size(DevicePixels(96), DevicePixels(80));
        let mut renderer =
            MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())))?;
        let bare =
            renderer.render_scene_to_image(&knocked_out_shadow_scene(false, false), window)?;
        let full =
            renderer.render_scene_to_image(&knocked_out_shadow_scene(true, false), window)?;
        let knocked =
            renderer.render_scene_to_image(&knocked_out_shadow_scene(true, true), window)?;
        let inside = [(48, 38), (30, 26), (66, 50), (25, 38), (48, 21), (28, 24)];
        for (x, y) in inside {
            assert_eq!(
                knocked.get_pixel(x, y),
                bare.get_pixel(x, y),
                "inside at {x},{y}"
            );
        }
        assert!(
            full.get_pixel(48, 38).0[0] < bare.get_pixel(48, 38).0[0],
            "without the knockout the shadow shows under the element"
        );
        for (x, y) in [(48, 60), (48, 64), (76, 40), (20, 40)] {
            assert_eq!(
                knocked.get_pixel(x, y),
                full.get_pixel(x, y),
                "outside at {x},{y}"
            );
            assert!(
                knocked.get_pixel(x, y).0[0] < bare.get_pixel(x, y).0[0],
                "the shadow still shows outside at {x},{y}"
            );
        }
        assert!(
            knocked.get_pixel(25, 21).0[0] < bare.get_pixel(25, 21).0[0],
            "the rounded corner outside its arc keeps the shadow"
        );
        Ok(())
    }

    #[test]
    fn rounded_border_fast_path_matches_shape_rendering() -> Result<()> {
        let extent = size(DevicePixels(64), DevicePixels(64));
        let canvas = Bounds {
            origin: Point::default(),
            size: size(ScaledPixels(64.), ScaledPixels(64.)),
        };
        let card = Bounds {
            origin: Point {
                x: ScaledPixels(8.),
                y: ScaledPixels(10.),
            },
            size: size(ScaledPixels(48.), ScaledPixels(40.)),
        };
        let mut fast_scene = Scene::default();
        fast_scene.insert_primitive(gpui::Quad {
            bounds: canvas,
            content_mask: ContentMask { bounds: canvas },
            background: gpui::hsla(0.6, 0.12, 0.11, 1.0).into(),
            ..Default::default()
        });
        fast_scene.insert_primitive(gpui::Quad {
            bounds: card,
            content_mask: ContentMask { bounds: canvas },
            background: gpui::hsla(0.6, 0.15, 0.22, 1.0).into(),
            border_color: gpui::hsla(0.08, 0.7, 0.55, 1.0),
            corner_radii: gpui::Corners::all(ScaledPixels(8.0)),
            border_widths: gpui::Edges::all(ScaledPixels(2.0)),
            ..Default::default()
        });
        fast_scene.finish();

        let mut shape_scene = Scene::default();
        shape_scene.insert_primitive(gpui::Quad {
            bounds: canvas,
            content_mask: ContentMask { bounds: canvas },
            background: gpui::hsla(0.6, 0.12, 0.11, 1.0).into(),
            ..Default::default()
        });
        shape_scene.insert_primitive(gpui::Quad {
            bounds: card,
            content_mask: ContentMask { bounds: canvas },
            background: gpui::hsla(0.6, 0.15, 0.22, 1.0).into(),
            border_color: gpui::hsla(0.08, 0.7, 0.55, 1.0),
            corner_radii: gpui::Corners {
                top_left: ScaledPixels(8.0),
                top_right: ScaledPixels(8.0001),
                bottom_right: ScaledPixels(8.0),
                bottom_left: ScaledPixels(8.0),
            },
            border_widths: gpui::Edges::all(ScaledPixels(2.0)),
            ..Default::default()
        });
        shape_scene.finish();

        let mut renderer =
            MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())))?;
        let fast_img = renderer.render_scene_to_image(&fast_scene, extent)?;
        let shape_img = renderer.render_scene_to_image(&shape_scene, extent)?;
        for y in 0..64 {
            for x in 0..64 {
                let a = fast_img.get_pixel(x, y).0;
                let b = shape_img.get_pixel(x, y).0;
                for c in 0..4 {
                    assert!(
                        a[c].abs_diff(b[c]) <= 1,
                        "pixel ({x},{y}) channel {c} mismatch: fast={a:?} shape={b:?}"
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn checkpointed_ring_handles_burst_wrap_around() -> Result<()> {
        let extent = size(DevicePixels(64), DevicePixels(64));
        let canvas = Bounds {
            origin: Point::default(),
            size: size(ScaledPixels(64.), ScaledPixels(64.)),
        };
        let mut scene = Scene::default();
        for i in 0..128 {
            scene.insert_primitive(gpui::Quad {
                bounds: Bounds {
                    origin: Point {
                        x: ScaledPixels((i % 8) as f32 * 8.0),
                        y: ScaledPixels((i / 8) as f32 * 4.0),
                    },
                    size: size(ScaledPixels(8.), ScaledPixels(4.)),
                },
                content_mask: ContentMask { bounds: canvas },
                background: gpui::hsla((i % 16) as f32 / 16.0, 0.4, 0.3, 1.0).into(),
                ..Default::default()
            });
        }
        scene.finish();

        let mut renderer =
            MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())))?;
        for _ in 0..80 {
            renderer.render_scene(&scene, extent)?;
        }
        let img = renderer.render_scene_to_image(&scene, extent)?;
        assert_eq!(img.width(), 64);
        assert_eq!(img.height(), 64);
        Ok(())
    }

    #[test]
    fn single_clip_safe_interior_matches_clipped_pixels() -> Result<()> {
        let extent = size(DevicePixels(64), DevicePixels(64));
        let canvas = Bounds {
            origin: point(ScaledPixels(0.), ScaledPixels(0.)),
            size: size(ScaledPixels(64.), ScaledPixels(64.)),
        };
        let build_scene = |include_corner_quad: bool| {
            let mut child = Scene::default();
            child.quads.push(gpui::Quad {
                order: 1,
                bounds: Bounds {
                    origin: point(ScaledPixels(0.), ScaledPixels(14.)),
                    size: size(ScaledPixels(64.), ScaledPixels(36.)),
                },
                content_mask: ContentMask { bounds: canvas },
                background: gpui::hsla(0.55, 0.7, 0.45, 1.0).into(),
                ..Default::default()
            });
            if include_corner_quad {
                child.quads.push(gpui::Quad {
                    order: 2,
                    bounds: Bounds {
                        origin: point(ScaledPixels(0.), ScaledPixels(0.)),
                        size: size(ScaledPixels(12.), ScaledPixels(12.)),
                    },
                    content_mask: ContentMask { bounds: canvas },
                    background: gpui::hsla(0.05, 0.8, 0.5, 1.0).into(),
                    ..Default::default()
                });
            }
            child.layers.frames.push(gpui::LayerFrame {
                key: gpui::LayerKey(u32::MAX),
                generation: 0,
                background: gpui::Rgba {
                    r: 12.,
                    g: 12.,
                    b: 12.,
                    a: 12.,
                },
                tile_size: 0,
                content: gpui::LayerContent::from(Scene::default()),
                dirty_tiles: Vec::new(),
            });

            let mut scene = Scene::default();
            scene.quads.push(gpui::Quad {
                order: 1,
                bounds: canvas,
                content_mask: ContentMask { bounds: canvas },
                background: gpui::hsla(0.0, 0.0, 0.08, 1.0).into(),
                ..Default::default()
            });
            scene.polychrome_sprites.push(gpui::PolychromeSprite {
                order: 2,
                bounds: canvas,
                content_mask: ContentMask { bounds: canvas },
                corner_radii: Corners::all(ScaledPixels(12.)),
                tile: gpui::AtlasTile {
                    texture_id: gpui::AtlasTextureId {
                        index: 0xF100_0000,
                        kind: gpui::AtlasTextureKind::Polychrome,
                    },
                    tile_id: gpui::TileId(0),
                    padding: 0,
                    bounds: Bounds::default(),
                },
                grayscale: false.into(),
                opacity: 1.0,
                pad: 0,
            });
            scene.layers.frames.push(gpui::LayerFrame {
                key: gpui::LayerKey(0x0100_0000),
                generation: 0,
                background: gpui::Rgba::default(),
                tile_size: 0,
                content: gpui::LayerContent::from(child),
                dirty_tiles: Vec::new(),
            });
            scene
        };

        let mut renderer =
            MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())))?;
        let unclipped_fast = renderer.render_scene_to_image(&build_scene(false), extent)?;
        let clipped_ref = renderer.render_scene_to_image(&build_scene(true), extent)?;

        for y in 14..50 {
            for x in 0..64 {
                assert_eq!(
                    unclipped_fast.get_pixel(x, y),
                    clipped_ref.get_pixel(x, y),
                    "interior pixel mismatch at ({x}, {y})"
                );
            }
        }
        assert_eq!(
            clipped_ref.get_pixel(0, 0),
            unclipped_fast.get_pixel(0, 0),
            "corner pixel outside rounded radius must stay clipped to background"
        );
        assert_ne!(
            clipped_ref.get_pixel(10, 10),
            unclipped_fast.get_pixel(10, 10),
            "pixel inside rounded corner must show the corner quad"
        );
        Ok(())
    }

    #[test]
    fn fold_clear_background_handles_nonzero_order_and_earlier_primitives() -> Result<()> {
        let extent = size(DevicePixels(32), DevicePixels(32));
        let canvas = Bounds {
            origin: point(ScaledPixels(0.), ScaledPixels(0.)),
            size: size(ScaledPixels(32.), ScaledPixels(32.)),
        };
        let bg = gpui::hsla(0.35, 0.6, 0.3, 1.0);
        let fg = gpui::hsla(0.0, 0.8, 0.5, 1.0);

        let mut scene_zero = Scene::default();
        scene_zero.quads.push(gpui::Quad {
            order: 0,
            bounds: canvas,
            content_mask: ContentMask { bounds: canvas },
            background: bg.into(),
            ..Default::default()
        });

        let mut scene_nonzero = Scene::default();
        scene_nonzero.quads.push(gpui::Quad {
            order: 2,
            bounds: canvas,
            content_mask: ContentMask { bounds: canvas },
            background: bg.into(),
            ..Default::default()
        });

        let mut scene_with_earlier = Scene::default();
        scene_with_earlier.underlines.push(gpui::Underline {
            order: 1,
            bounds: Bounds {
                origin: point(ScaledPixels(4.), ScaledPixels(14.)),
                size: size(ScaledPixels(24.), ScaledPixels(4.)),
            },
            content_mask: ContentMask { bounds: canvas },
            color: fg,
            thickness: ScaledPixels(4.),
            wavy: false.into(),
            pad: 0,
        });
        scene_with_earlier.quads.push(gpui::Quad {
            order: 2,
            bounds: canvas,
            content_mask: ContentMask { bounds: canvas },
            background: bg.into(),
            ..Default::default()
        });

        let mut cache = uber::HslaCache::default();
        assert!(
            uber::fold_clear_background(&scene_nonzero, extent, [0., 0.], false, false, &mut cache)
                .is_some()
        );
        assert!(
            uber::fold_clear_background(
                &scene_with_earlier,
                extent,
                [0., 0.],
                false,
                false,
                &mut cache
            )
            .is_none()
        );

        let mut renderer =
            MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())))?;
        let img_zero = renderer.render_scene_to_image(&scene_zero, extent)?;
        let img_nonzero = renderer.render_scene_to_image(&scene_nonzero, extent)?;
        let img_covered = renderer.render_scene_to_image(&scene_with_earlier, extent)?;
        assert_eq!(img_zero, img_nonzero);
        assert_eq!(img_zero, img_covered);
        Ok(())
    }

    #[test]
    fn uber_mono_glyph_at_u32_max_without_quads_completes() -> Result<()> {
        use gpui::PlatformAtlas as _;
        use std::borrow::Cow;

        let mut renderer =
            MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())))?;
        let key = gpui::AtlasKey::Glyph(gpui::RenderGlyphParams {
            font_id: gpui::FontId(0),
            glyph_id: gpui::GlyphId(1),
            font_size: gpui::px(14.),
            subpixel_variant: point(0, 0),
            scale_factor: 1.,
            is_emoji: false,
            subpixel_rendering: false,
            dilation: 0,
        });
        let tile = renderer
            .sprite_atlas
            .get_or_insert_with(key, &mut || {
                Ok(Some((
                    size(DevicePixels(4), DevicePixels(4)),
                    Cow::Owned(vec![255; 16]),
                )))
            })?
            .expect("mono tile");
        let extent = size(DevicePixels(16), DevicePixels(16));
        let bounds = Bounds {
            origin: point(ScaledPixels(2.), ScaledPixels(2.)),
            size: size(ScaledPixels(4.), ScaledPixels(4.)),
        };
        let mut scene = Scene::default();
        scene.monochrome_sprites.push(gpui::MonochromeSprite {
            order: u32::MAX,
            bounds,
            content_mask: ContentMask {
                bounds: Bounds {
                    origin: point(ScaledPixels(0.), ScaledPixels(0.)),
                    size: size(ScaledPixels(16.), ScaledPixels(16.)),
                },
            },
            color: gpui::hsla(0., 0., 1., 1.),
            tile,
            transformation: Default::default(),
            animation: Default::default(),
        });
        let img = renderer.render_scene_to_image(&scene, extent)?;
        assert_eq!(img.width(), 16);
        Ok(())
    }

    #[test]
    fn empty_headless_render_scene_resize_and_classic_ring_reclaim() -> Result<()> {
        let mut renderer =
            MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())))?;
        let empty = Scene::default();
        renderer.render_scene(&empty, size(DevicePixels(16), DevicePixels(16)))?;
        assert!(renderer.has_untracked_work());
        renderer.render_scene(&empty, size(DevicePixels(32), DevicePixels(32)))?;
        assert!(renderer.unstamped_resources.is_empty());
        assert!(!renderer.has_untracked_work());

        let mut quad_scene = Scene::default();
        quad_scene.quads.push(gpui::Quad {
            order: 1,
            bounds: Bounds {
                origin: point(ScaledPixels(0.), ScaledPixels(0.)),
                size: size(ScaledPixels(8.), ScaledPixels(8.)),
            },
            content_mask: ContentMask {
                bounds: Bounds {
                    origin: point(ScaledPixels(0.), ScaledPixels(0.)),
                    size: size(ScaledPixels(16.), ScaledPixels(16.)),
                },
            },
            background: gpui::hsla(0.5, 0.8, 0.5, 1.).into(),
            ..Default::default()
        });
        for _ in 0..(RING_SLOTS + 4) {
            let _ = renderer
                .render_scene_to_image(&quad_scene, size(DevicePixels(16), DevicePixels(16)))?;
        }
        assert!(
            renderer
                .instance_ring
                .tail
                .wrapping_sub(renderer.instance_ring.head)
                < RING_SLOTS
        );
        Ok(())
    }

    #[test]
    fn upgrading_idle_park_to_occlusion_releases_active_caches() -> Result<()> {
        use gpui::PlatformAtlas as _;
        let mut renderer =
            MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())))?;
        let extent = size(DevicePixels(16), DevicePixels(16));
        let key = gpui::AtlasKey::Glyph(gpui::RenderGlyphParams {
            font_id: gpui::FontId(1),
            glyph_id: gpui::GlyphId(42),
            font_size: gpui::px(14.),
            subpixel_variant: Default::default(),
            scale_factor: 2.0,
            is_emoji: false,
            subpixel_rendering: false,
            dilation: 0,
        });
        let tile = renderer
            .sprite_atlas
            .get_or_insert_with(key, &mut || {
                Ok(Some((
                    size(DevicePixels(4), DevicePixels(4)),
                    vec![255u8; 16].into(),
                )))
            })?
            .expect("glyph tile");
        let mut scene = Scene::default();
        scene.monochrome_sprites.push(gpui::MonochromeSprite {
            order: 1,
            bounds: Bounds {
                origin: point(ScaledPixels(0.), ScaledPixels(0.)),
                size: size(ScaledPixels(8.), ScaledPixels(8.)),
            },
            content_mask: ContentMask {
                bounds: Bounds {
                    origin: point(ScaledPixels(0.), ScaledPixels(0.)),
                    size: size(ScaledPixels(16.), ScaledPixels(16.)),
                },
            },
            color: gpui::hsla(0.2, 0.7, 0.5, 1.),
            tile,
            transformation: Default::default(),
            animation: Default::default(),
        });
        let _ = renderer.render_scene_to_image(&scene, extent)?;
        let _ = renderer
            .atlas_cache
            .get(&renderer.sprite_atlas, tile.texture_id);
        assert!(renderer.atlas_cache.len() > 0);

        renderer.set_drawable_size(size(DevicePixels(1), DevicePixels(1)), false);
        assert!(renderer.parked);
        assert!(renderer.atlas_cache.len() > 0);

        renderer.update_drawable_size(size(DevicePixels(1), DevicePixels(1)));
        assert!(renderer.parked);
        assert_eq!(renderer.atlas_cache.len(), 0);
        assert!(renderer.instance_ring.buffer.is_none());
        Ok(())
    }
}
