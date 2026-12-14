#[path = "fast/frame.rs"]
mod fast_frame;
use crate::metal_atlas::{AtlasReclaimer, MetalAtlas};

mod frame_tap;
use anyhow::{Context as _, Result};
use block2::RcBlock;
use gpui::{
    AtlasTextureId, Bounds, ContentMask, Corners, DevicePixels, PaintSurface, PaintedPath,
    PrimitiveBatch, ScaledPixels, Scene, SceneBatch, Size, point, quad_depth, quad_depth_scale,
    size,
};
#[cfg(any(test, feature = "bench-support", feature = "test-support"))]
use image::{Rgba32FImage, RgbaImage};
use objc2::{Message, rc::Retained, runtime::ProtocolObject};
use objc2_core_foundation::{CFRetained, CFString, CGSize};
use objc2_core_graphics::{
    CGColorSpace, kCGColorSpaceDisplayP3, kCGColorSpaceExtendedDisplayP3, kCGColorSpaceExtendedSRGB,
};
use objc2_core_video::{
    CVMetalTexture, CVMetalTextureCache, CVMetalTextureGetTexture, CVPixelBufferGetHeight,
    CVPixelBufferGetHeightOfPlane, CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth,
    CVPixelBufferGetWidthOfPlane, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange, kCVReturnSuccess,
};
use objc2_foundation::{NSRange, NSString};
#[cfg(target_os = "macos")]
use objc2_metal::MTLCopyAllDevices;
use objc2_metal::{
    MTLBlendFactor, MTLBlendOperation, MTLBuffer, MTLClearColor, MTLCommandBuffer,
    MTLCommandEncoder, MTLCommandQueue, MTLCompareFunction, MTLCreateSystemDefaultDevice,
    MTLDepthStencilDescriptor, MTLDepthStencilState, MTLDevice, MTLDrawable, MTLGPUFamily,
    MTLLibrary, MTLLoadAction, MTLPixelFormat, MTLPrimitiveType, MTLRenderCommandEncoder,
    MTLRenderPassDescriptor, MTLRenderPipelineDescriptor, MTLRenderPipelineState,
    MTLResourceOptions, MTLStorageMode, MTLStoreAction, MTLTexture, MTLTextureDescriptor,
    MTLTextureUsage, MTLViewport,
};
#[cfg(any(test, feature = "bench-support", feature = "test-support"))]
use objc2_metal::{MTLBlitCommandEncoder, MTLCommandBufferStatus, MTLOrigin, MTLRegion, MTLSize};
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer, CATransaction};
use parking_lot::{Condvar, Mutex};

use std::{
    cell::Cell,
    collections::HashMap,
    mem,
    mem::MaybeUninit,
    ops::Range,
    ptr, slice,
    sync::{
        Arc, LazyLock, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

#[cfg(not(feature = "runtime_shaders"))]
const SHADERS_METALLIB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shaders.metallib"));
#[cfg(feature = "runtime_shaders")]
const SHADERS_SOURCE_FILE: &str = include_str!(concat!(env!("OUT_DIR"), "/stitched_shaders.metal"));
/// Metal requires the offset a buffer is bound at to be 256-byte aligned.
const INSTANCE_BUFFER_ALIGNMENT: usize = 256;
const MAX_INSTANCE_BUFFER_SIZE: usize = 256 * 1024 * 1024;
const GROUP_TEXTURE_STEP: usize = 64;
const GROUP_DEPTH_CACHE: usize = 4;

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

pub fn prewarm() -> Result<()> {
    let device = MetalRenderer::cached_device()?;
    let shared = SharedMetalState::for_device(&device)?;
    let mut builds = 0;
    for deep_color in [false, true] {
        let format = drawable_pixel_format(deep_color);
        shared.pipelines(&device, format, &mut builds)?;
        shared.prewarm_optional_pipelines(&device, format, &mut builds)?;
    }
    Ok(())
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
    match format {
        MTLPixelFormat::BGRA8Unorm => Ok(4),
        MTLPixelFormat::RGBA16Float => Ok(8),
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
        MTLPixelFormat::BGRA8Unorm => Ok(drawable_pixels_to_rgba8(format, bytes)?
            .into_iter()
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
}

const MAX_POOLED_INSTANCE_BUFFERS: usize = 4;
const DEFAULT_INSTANCE_BUFFER_SIZE: usize = 256 * 1024;

impl Default for InstanceBufferPool {
    fn default() -> Self {
        Self {
            buffer_size: DEFAULT_INSTANCE_BUFFER_SIZE,
            buffers: Vec::new(),
            idle: false,
            users: Vec::new(),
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

pub(crate) struct InstanceBuffer {
    metal_buffer: Retained<ProtocolObject<dyn MTLBuffer>>,
    size: usize,
}

// SAFETY: Each buffer has one CPU writer and returns to the mutex-protected pool only after GPU completion.
unsafe impl Send for InstanceBuffer {}

impl InstanceBufferPool {
    pub(crate) fn reset(&mut self, buffer_size: usize) {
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
                // Buffers are write only which can benefit from the combined cache
                // https://developer.apple.com/documentation/metal/mtlresourceoptions/cpucachemodewritecombined
                | MTLResourceOptions::CPUCacheModeWriteCombined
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

    pub(crate) fn release(&mut self, buffer: InstanceBuffer) {
        if !self.idle
            && buffer.size == self.buffer_size
            && self.buffers.len() < MAX_POOLED_INSTANCE_BUFFERS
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

const TRANSACTION_SCHEDULE_WAIT: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, PartialEq)]
enum HandoffState {
    Waiting,
    Scheduled,
    HandedOff,
    ScheduledAfterHandOff,
}

struct TransactionHandoff {
    state: Mutex<HandoffState>,
    changed: Condvar,
}

impl Default for TransactionHandoff {
    fn default() -> Self {
        Self {
            state: Mutex::new(HandoffState::Waiting),
            changed: Condvar::new(),
        }
    }
}

impl TransactionHandoff {
    fn mark_scheduled(&self) -> bool {
        let mut state = self.state.lock();
        if *state == HandoffState::HandedOff {
            *state = HandoffState::ScheduledAfterHandOff;
            return true;
        }
        *state = HandoffState::Scheduled;
        self.changed.notify_all();
        false
    }

    fn is_scheduled_after_hand_off(&self) -> bool {
        *self.state.lock() == HandoffState::ScheduledAfterHandOff
    }

    fn wait_for_schedule(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut state = self.state.lock();
        while *state == HandoffState::Waiting {
            if self.changed.wait_until(&mut state, deadline).timed_out() {
                break;
            }
        }
        if *state == HandoffState::Scheduled {
            true
        } else {
            *state = HandoffState::HandedOff;
            false
        }
    }
}

#[allow(missing_docs)]
#[derive(Clone, Default)]
pub struct DrawablesInUse(Arc<std::sync::atomic::AtomicUsize>);

#[allow(missing_docs)]
impl DrawablesInUse {
    pub fn count(&self) -> usize {
        self.0.load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn has_free_drawable(&self, maximum: usize) -> bool {
        self.count() + 2 <= maximum
    }

    pub fn lease(&self) -> DrawableLease {
        self.0.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        DrawableLease(self.0.clone())
    }
}

#[allow(missing_docs)]
pub struct DrawableLease(Arc<std::sync::atomic::AtomicUsize>);

impl Drop for DrawableLease {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

struct PipelineSet {
    pipelines: Arc<Pipelines>,
    mask: Option<Arc<Pipelines>>,
    group: Option<Arc<GroupPipelines>>,
    mask_group: Option<Arc<GroupPipelines>>,
}

#[derive(Default)]
struct FormatPipelines {
    pipelines: Mutex<Option<Arc<Pipelines>>>,
    mask: Mutex<Option<Arc<Pipelines>>>,
    group: Mutex<Option<Arc<GroupPipelines>>>,
    mask_group: Mutex<Option<Arc<GroupPipelines>>>,
}

struct SharedMetalState {
    device: Retained<ProtocolObject<dyn MTLDevice>>,
    command_queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    library: Retained<ProtocolObject<dyn MTLLibrary>>,
    depth_write_state: Retained<ProtocolObject<dyn MTLDepthStencilState>>,
    depth_test_state: Retained<ProtocolObject<dyn MTLDepthStencilState>>,
}

impl SharedMetalState {
    fn for_device(device: &Retained<ProtocolObject<dyn MTLDevice>>) -> Result<Arc<Self>> {
        static SHARED: OnceLock<Mutex<Vec<Arc<SharedMetalState>>>> = OnceLock::new();
        let registry_id = device.registryID();
        let mut shared = SHARED.get_or_init(Default::default).lock();
        if let Some(existing) = shared
            .iter()
            .find(|entry| entry.device.registryID() == registry_id)
        {
            return Ok(existing.clone());
        }
        let library = build_shader_library(device)?;
        let depth_write_state = build_depth_stencil_state(device, true)?;
        let depth_test_state = build_depth_stencil_state(device, false)?;
        let resources = Arc::new(Self {
            device: device.clone(),
            command_queue: crate::fast::dynamic_textures::command_queue(device)?,
            library,
            depth_write_state,
            depth_test_state,
        });
        shared.push(resources.clone());
        Ok(resources)
    }

    fn format_entry(&self, format: MTLPixelFormat) -> Arc<FormatPipelines> {
        type Formats = HashMap<(u64, MTLPixelFormat), Arc<FormatPipelines>>;
        static FORMATS: LazyLock<Mutex<Formats>> = LazyLock::new(Default::default);
        FORMATS
            .lock()
            .entry((self.device.registryID(), format))
            .or_default()
            .clone()
    }

    fn prewarm_optional_pipelines(
        &self,
        device: &ProtocolObject<dyn MTLDevice>,
        format: MTLPixelFormat,
        builds: &mut u64,
    ) -> Result<()> {
        self.mask_pipelines(device, format, builds)?;
        self.group_pipelines(device, format, false, builds)?;
        self.group_pipelines(device, format, true, builds)?;
        Ok(())
    }

    fn pipelines(
        &self,
        device: &ProtocolObject<dyn MTLDevice>,
        format: MTLPixelFormat,
        builds: &mut u64,
    ) -> Result<Arc<Pipelines>> {
        let entry = self.format_entry(format);
        let mut slot = entry.pipelines.lock();
        if let Some(pipelines) = slot.as_ref() {
            return Ok(pipelines.clone());
        }
        let pipelines = Arc::new(Pipelines::new(device, &self.library, format)?);
        *builds += 1;
        *slot = Some(pipelines.clone());
        Ok(pipelines)
    }

    fn mask_pipelines(
        &self,
        device: &ProtocolObject<dyn MTLDevice>,
        format: MTLPixelFormat,
        builds: &mut u64,
    ) -> Result<Arc<Pipelines>> {
        let entry = self.format_entry(format);
        let mut slot = entry.mask.lock();
        if let Some(pipelines) = slot.as_ref() {
            return Ok(pipelines.clone());
        }
        let pipelines = Arc::new(Pipelines::new_mask(device, &self.library, format)?);
        *builds += 1;
        *slot = Some(pipelines.clone());
        Ok(pipelines)
    }

    fn group_pipelines(
        &self,
        device: &ProtocolObject<dyn MTLDevice>,
        format: MTLPixelFormat,
        mask: bool,
        builds: &mut u64,
    ) -> Result<Arc<GroupPipelines>> {
        let entry = self.format_entry(format);
        let mut slot = if mask {
            entry.mask_group.lock()
        } else {
            entry.group.lock()
        };
        if let Some(pipelines) = slot.as_ref() {
            return Ok(pipelines.clone());
        }
        let pipelines = Arc::new(GroupPipelines::new(device, &self.library, format, mask)?);
        *builds += 1;
        *slot = Some(pipelines.clone());
        Ok(pipelines)
    }
}

fn build_shader_library(
    device: &ProtocolObject<dyn MTLDevice>,
) -> Result<Retained<ProtocolObject<dyn MTLLibrary>>> {
    #[cfg(feature = "runtime_shaders")]
    {
        device
            .newLibraryWithSource_options_error(
                &NSString::from_str(SHADERS_SOURCE_FILE),
                Some(&objc2_metal::MTLCompileOptions::new()),
            )
            .context("building Metal library")
    }
    #[cfg(not(feature = "runtime_shaders"))]
    {
        device
            .newLibraryWithData_error(&dispatch2::DispatchData::from_static_bytes(
                SHADERS_METALLIB,
            ))
            .context("loading Metal library")
    }
}

#[allow(missing_docs)]
pub struct CompositedTarget {
    pub index: usize,
    pub origin: [f32; 2],
    pub drawable: Retained<ProtocolObject<dyn CAMetalDrawable>>,
    pub lease: DrawableLease,
}

#[allow(missing_docs)]
pub type DeferredPresentReady = Arc<dyn Fn() + Send + Sync>;

#[allow(missing_docs)]
pub struct DeferredPresent {
    drawable: Retained<ProtocolObject<dyn CAMetalDrawable>>,
    composited: Vec<Retained<ProtocolObject<dyn CAMetalDrawable>>>,
    handoff: Arc<TransactionHandoff>,
    layer: Retained<CAMetalLayer>,
    layer_opaque: bool,
    format_generation: u64,
    current_format_generation: Arc<AtomicU64>,
}

impl DeferredPresent {
    #[allow(missing_docs)]
    pub fn is_ready(&self) -> bool {
        self.handoff.is_scheduled_after_hand_off()
    }

    #[allow(missing_docs)]
    pub fn is_stale(&self) -> bool {
        self.current_format_generation.load(Ordering::Acquire) != self.format_generation
    }

    #[allow(missing_docs)]
    pub fn present(self) {
        set_layer_opacity(&self.layer, self.layer_opaque);
        self.drawable.present();
        for drawable in &self.composited {
            drawable.present();
        }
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

pub struct MetalRenderer {
    pub(crate) device: Retained<ProtocolObject<dyn MTLDevice>>,
    pub(crate) layer: Option<Retained<CAMetalLayer>>,
    is_apple_gpu: bool,
    pub(crate) is_unified_memory: bool,
    presents_with_transaction: bool,
    display_link_mode: DisplayLinkMode,
    /// For headless rendering, tracks whether output should be opaque
    opaque: bool,
    /// Whether the last scene drawn to the layer let native views show through it.
    shows_native_views: bool,
    transaction_presents_handed_off: u64,
    deferred_present_ready: Option<DeferredPresentReady>,
    deferred_present: Option<DeferredPresent>,
    composited_targets: Vec<CompositedTarget>,
    composited_rendered: Vec<usize>,
    composited_frames: u64,
    pub(crate) fast_layers: crate::fast::layers::TileCache,
    fast_clip_groups: fast_frame::ClipGroups,
    pub(crate) command_queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    shared: Arc<SharedMetalState>,
    pub(crate) use_display_p3: bool,
    drawable_format: MTLPixelFormat,
    format_generation: Arc<AtomicU64>,
    pipeline_format: MTLPixelFormat,
    pipelines_for_other_formats: Vec<(MTLPixelFormat, PipelineSet)>,
    pipeline_builds: u64,
    presented_stale_format: bool,
    pipelines: Arc<Pipelines>,
    mask_pipelines: Option<Arc<Pipelines>>,
    group_pipelines: Option<Arc<GroupPipelines>>,
    mask_group_pipelines: Option<Arc<GroupPipelines>>,
    depth_write_state: Retained<ProtocolObject<dyn MTLDepthStencilState>>,
    depth_test_state: Retained<ProtocolObject<dyn MTLDepthStencilState>>,
    depth_texture: Option<Retained<ProtocolObject<dyn MTLTexture>>>,
    group_depth_textures: Vec<Retained<ProtocolObject<dyn MTLTexture>>>,
    group_textures: Vec<Retained<ProtocolObject<dyn MTLTexture>>>,
    group_masks: Vec<Option<Retained<ProtocolObject<dyn MTLTexture>>>>,
    pub(crate) instance_buffer_pool: Arc<Mutex<InstanceBufferPool>>,
    pub(crate) sprite_atlas: Arc<MetalAtlas>,
    _atlas_reclaimer: Option<AtlasReclaimer>,
    core_video_texture_cache: Option<CFRetained<CVMetalTextureCache>>,
    /// Offscreen render target reused across `render_scene` calls when
    /// rendering headlessly without reading pixels back.
    #[cfg(any(test, feature = "bench-support", feature = "test-support"))]
    headless_render_target: Option<Retained<ProtocolObject<dyn MTLTexture>>>,
    frame_tap: Option<frame_tap::FrameTap>,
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
        let device = Self::cached_device()?;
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
        let device = Self::cached_device()?;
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
        let device = Self::cached_device()?;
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
            self.headless_render_target = None;
        }
        Ok(true)
    }

    fn bind_pipelines_for(&mut self, format: MTLPixelFormat) -> Result<()> {
        if format == self.pipeline_format {
            return Ok(());
        }
        let incoming = match self
            .pipelines_for_other_formats
            .iter()
            .position(|(cached, _)| *cached == format)
        {
            Some(index) => self.pipelines_for_other_formats.swap_remove(index).1,
            None => {
                let pipelines =
                    self.shared
                        .pipelines(&self.device, format, &mut self.pipeline_builds)?;
                PipelineSet {
                    pipelines,
                    mask: None,
                    group: None,
                    mask_group: None,
                }
            }
        };
        let outgoing = PipelineSet {
            pipelines: mem::replace(&mut self.pipelines, incoming.pipelines),
            mask: mem::replace(&mut self.mask_pipelines, incoming.mask),
            group: mem::replace(&mut self.group_pipelines, incoming.group),
            mask_group: mem::replace(&mut self.mask_group_pipelines, incoming.mask_group),
        };
        self.pipelines_for_other_formats
            .push((self.pipeline_format, outgoing));
        self.pipeline_format = format;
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

    #[cfg(target_os = "macos")]
    fn create_device() -> Result<Retained<ProtocolObject<dyn MTLDevice>>> {
        // Prefer low‐power integrated GPUs on Intel Mac. On Apple
        // Silicon, there is only ever one GPU, so this is equivalent to
        // `metal::Device::system_default()`.
        if let Some(device) = MTLCopyAllDevices()
            .iter()
            .min_by_key(|device| (device.isRemovable(), !device.isLowPower()))
        {
            Ok(device)
        } else {
            // For some reason `all()` can return an empty list, see https://github.com/zed-industries/zed/issues/37689
            // In that case, we fall back to the system default device.
            log::error!(
                "Unable to enumerate Metal devices; attempting to use system default device"
            );
            Self::system_default_device()
        }
    }

    #[cfg(target_os = "ios")]
    fn create_device() -> Result<Retained<ProtocolObject<dyn MTLDevice>>> {
        Self::system_default_device()
    }

    fn system_default_device() -> Result<Retained<ProtocolObject<dyn MTLDevice>>> {
        MTLCreateSystemDefaultDevice().context("accessing a compatible Metal device")
    }

    fn cached_device() -> Result<Retained<ProtocolObject<dyn MTLDevice>>> {
        static SHARED_DEVICE: Mutex<Option<Retained<ProtocolObject<dyn MTLDevice>>>> =
            Mutex::new(None);
        let mut cached = SHARED_DEVICE.lock();
        if let Some(device) = cached.as_ref() {
            return Ok(device.clone());
        }
        let device = Self::create_device()?;
        *cached = Some(device.clone());
        Ok(device)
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
        let shared = SharedMetalState::for_device(&device)?;
        let is_unified_memory = cfg!(target_os = "ios") || device.hasUnifiedMemory();
        let is_apple_gpu = device.supportsFamily(MTLGPUFamily::Apple1);

        let mut pipeline_builds = 0;
        let pipelines = shared.pipelines(&device, drawable_format, &mut pipeline_builds)?;
        let depth_write_state = shared.depth_write_state.clone();
        let depth_test_state = shared.depth_test_state.clone();

        let command_queue = shared.command_queue.clone();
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
        Ok(Self {
            device,
            layer,
            presents_with_transaction: false,
            display_link_mode: DisplayLinkMode::Detached,
            is_apple_gpu,
            is_unified_memory,
            opaque,
            shows_native_views: false,
            transaction_presents_handed_off: 0,
            deferred_present_ready: None,
            deferred_present: None,
            composited_targets: Vec::new(),
            composited_rendered: Vec::new(),
            composited_frames: 0,
            fast_layers: Default::default(),
            fast_clip_groups: Vec::new(),
            command_queue,
            shared,
            use_display_p3,
            drawable_format,
            format_generation: Arc::default(),
            pipeline_format: drawable_format,
            pipelines_for_other_formats: Vec::new(),
            pipeline_builds,
            presented_stale_format: false,
            pipelines,
            mask_pipelines: None,
            group_pipelines: None,
            mask_group_pipelines: None,
            depth_write_state,
            depth_test_state,
            depth_texture: None,
            group_depth_textures: Vec::new(),
            group_textures: Vec::new(),
            group_masks: Vec::new(),
            instance_buffer_pool,
            sprite_atlas,
            _atlas_reclaimer: atlas_reclaimer,
            core_video_texture_cache: None,
            #[cfg(any(test, feature = "bench-support", feature = "test-support"))]
            headless_render_target: None,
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
        if let Some(layer) = &self.layer {
            layer.setPresentsWithTransaction(presents_with_transaction);
        }
    }

    pub fn update_drawable_size(&mut self, size: Size<DevicePixels>) {
        self.set_drawable_size(size, true);
    }

    pub fn set_drawable_size(&mut self, size: Size<DevicePixels>, clear_layers: bool) {
        if clear_layers {
            crate::fast::layers::TileCache::clear(&mut self.fast_layers);
        }
        if let Some(layer) = &self.layer {
            layer.setDrawableSize(CGSize::new(size.width.0 as f64, size.height.0 as f64));
        }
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
        let composited = mem::take(&mut self.composited_targets);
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
                let Some(drawable) = layer.nextDrawable() else {
                    log::error!(
                        "failed to retrieve next drawable, drawable size: {:?}",
                        layer.drawableSize()
                    );
                    return None;
                };
                drawable
            }
        };
        // A display link's drawable was sized when the link handed it out,
        // which can be before a resize the layer has since taken.
        let texture = drawable.texture();
        let viewport_size: Size<DevicePixels> = size(
            (texture.width() as i32).into(),
            (texture.height() as i32).into(),
        );

        let command_buffer =
            match self.render_frame_with(scene, &drawable.texture(), viewport_size, &composited) {
                Ok(command_buffer) => command_buffer,
                Err(error) => {
                    log::error!("failed to render: {error:#}");
                    return None;
                }
            };
        self.shows_native_views = shows_native_views;
        self.presented_stale_format = texture.pixelFormat() != self.drawable_format;
        let layer_opaque = self.opaque && !shows_native_views;
        if let Some(tap) = self.frame_tap.as_mut() {
            tap.capture(&self.device, &command_buffer, &texture);
        }

        let rendered = mem::take(&mut self.composited_rendered);
        let (composited, group_leases): (Vec<_>, Vec<_>) = composited
            .into_iter()
            .filter(|target| rendered.contains(&target.index))
            .map(|target| (target.drawable, target.lease))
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
        if self.presents_with_transaction {
            self.present_in_transaction(&command_buffer, drawable, composited, layer, layer_opaque);
        } else {
            set_layer_opacity(&layer, layer_opaque);
            command_buffer.presentDrawable(ProtocolObject::from_ref(&*drawable));
            for drawable in &composited {
                command_buffer.presentDrawable(ProtocolObject::from_ref(&**drawable));
            }
            command_buffer.commit();
        }
        Some(command_buffer)
    }

    fn present_in_transaction(
        &mut self,
        command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
        drawable: Retained<ProtocolObject<dyn CAMetalDrawable>>,
        composited: Vec<Retained<ProtocolObject<dyn CAMetalDrawable>>>,
        layer: Retained<CAMetalLayer>,
        layer_opaque: bool,
    ) {
        let handoff = Arc::new(TransactionHandoff::default());
        let ready = self.deferred_present_ready.clone();
        let presents_itself = ready
            .is_none()
            .then(|| (drawable.clone(), composited.clone()));
        let scheduled = {
            let handoff = handoff.clone();
            RcBlock::new(
                move |_: ptr::NonNull<ProtocolObject<dyn MTLCommandBuffer>>| {
                    if !handoff.mark_scheduled() {
                        return;
                    }
                    if let Some(ready) = &ready {
                        ready();
                    } else if let Some((drawable, composited)) = &presents_itself {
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
            command_buffer.addScheduledHandler(RcBlock::as_ptr(&scheduled));
        }
        command_buffer.commit();
        if handoff.wait_for_schedule(TRANSACTION_SCHEDULE_WAIT) {
            set_layer_opacity(&layer, layer_opaque);
            drawable.present();
            for drawable in &composited {
                drawable.present();
            }
        } else {
            self.transaction_presents_handed_off += 1;
            if self.deferred_present_ready.is_some() {
                let format_generation = self.generation_for(drawable.texture().pixelFormat());
                self.deferred_present = Some(DeferredPresent {
                    drawable,
                    composited,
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
        self.render_frame_with(scene, texture, viewport_size, &[])
    }

    fn render_frame_with(
        &mut self,
        scene: &Scene,
        texture: &ProtocolObject<dyn MTLTexture>,
        viewport_size: Size<DevicePixels>,
        composited: &[CompositedTarget],
    ) -> Result<Retained<ProtocolObject<dyn MTLCommandBuffer>>> {
        self.composited_rendered.clear();
        let mut writer = InstanceBufferWriter::new(
            &self.device,
            &self.instance_buffer_pool,
            self.is_unified_memory,
        )?;
        let instance_bindings = write_instances(scene, &mut writer).with_context(|| {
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
        let mut surface_textures = Vec::new();
        let command_buffer = self.draw_primitives_to_texture(
            scene,
            &instance_bindings,
            texture,
            viewport_size,
            &mut surface_textures,
            &mut writer,
            composited,
        )?;
        let atlas_read = Cell::new(Some(self.sprite_atlas.gpu_reads().read()));

        let instance_buffer_pool = self.instance_buffer_pool.clone();
        let frame_resources = Cell::new(Some((writer.finish(), surface_textures)));
        let block = RcBlock::new(
            move |_: ptr::NonNull<ProtocolObject<dyn MTLCommandBuffer>>| {
                if let Some((instance_buffer, _surface_textures)) = frame_resources.take() {
                    instance_buffer_pool.lock().release(instance_buffer);
                }
                drop(atlas_read.take());
            },
        );
        // SAFETY: Metal copies the live block and invokes it once after this frame completes.
        // Its captures own the frame resources and use the pool mutex when returning the buffer.
        unsafe {
            command_buffer.addCompletedHandler(RcBlock::as_ptr(&block));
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

    /// Renders a scene to a reused offscreen texture without reading pixels
    /// back or blocking on GPU completion.
    ///
    /// This mirrors the CPU cost of presenting a frame to a window (scene
    /// encoding, instance buffer writes, command submission) and is used by
    /// headless benchmark rendering, where the produced pixels are never
    /// inspected.
    #[cfg(any(test, feature = "bench-support", feature = "test-support"))]
    pub fn render_scene(&mut self, scene: &Scene, size: Size<DevicePixels>) -> Result<()> {
        if size.width.0 <= 0 || size.height.0 <= 0 {
            anyhow::bail!("Invalid size for render_scene: {:?}", size);
        }

        objc2::rc::autoreleasepool(|_| {
            let needs_new_target = self.headless_render_target.as_ref().is_none_or(|texture| {
                texture.width() != size.width.0 as usize
                    || texture.height() != size.height.0 as usize
                    || texture.pixelFormat() != self.drawable_format
            });
            if needs_new_target {
                let texture_descriptor = MTLTextureDescriptor::new();
                unsafe {
                    texture_descriptor.setWidth(size.width.0 as usize);
                    texture_descriptor.setHeight(size.height.0 as usize);
                }
                texture_descriptor.setPixelFormat(self.drawable_format);
                texture_descriptor
                    .setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
                texture_descriptor.setStorageMode(MTLStorageMode::Private);
                self.headless_render_target = Some(
                    self.device
                        .newTextureWithDescriptor(&texture_descriptor)
                        .context("allocating headless render target")?,
                );
            }
            let target_texture = self
                .headless_render_target
                .clone()
                .context("retrieving headless render target")?;

            let command_buffer = self.render_frame(scene, &target_texture, size)?;

            // Commit without waiting, mirroring presentation to a real window where
            // the CPU doesn't block on the GPU.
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
        viewport_size: Size<DevicePixels>,
        surface_textures: &mut Vec<CFRetained<CVMetalTexture>>,
        writer: &mut InstanceBufferWriter,
        composited: &[CompositedTarget],
    ) -> Result<Retained<ProtocolObject<dyn MTLCommandBuffer>>> {
        self.bind_pipelines_for(texture.pixelFormat())?;
        if scene.groups.is_empty() && !crate::fast::rounded_clip::has_child_groups(scene) {
            self.group_textures.clear();
            self.group_masks.clear();
            self.group_depth_textures.clear();
        }
        crate::fast::layers::raster::rasterize_tiles(self, scene, texture.pixelFormat());
        let command_queue = self.command_queue.clone();
        let command_buffer = command_queue
            .commandBuffer()
            .context("creating command buffer")?;
        crate::fast::dynamic_textures::encode_uploads(&command_buffer);
        let mut next_group_texture = 0;
        let group_targets = self.encode_groups(
            scene,
            (texture.pixelFormat(), viewport_size),
            &command_buffer,
            writer,
            surface_textures,
            &mut next_group_texture,
            composited,
        )?;
        self.fast_clip_groups.clear();
        self.encode_clip_groups(
            scene,
            (texture.pixelFormat(), viewport_size),
            &command_buffer,
            writer,
            surface_textures,
            &mut next_group_texture,
        )?;
        let depth_texture = self.depth_texture_matching(texture)?;
        let pipelines = self.pipelines.clone();
        let groups = if scene.groups.is_empty() && self.fast_clip_groups.is_empty() {
            None
        } else {
            Some(self.group_pipelines(texture.pixelFormat(), false)?)
        };
        let encoded = self.encode_pass(
            scene,
            instance_bindings,
            texture,
            viewport_size,
            [0., 0.],
            clear_to(if self.opaque { 1. } else { 0. }),
            &depth_texture,
            &group_targets,
            surface_textures,
            &command_buffer,
            (&pipelines, groups.as_deref()),
            writer,
        );
        self.fast_clip_groups.clear();
        encoded?;
        Ok(command_buffer)
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_groups(
        &mut self,
        scene: &Scene,
        (format, window): (MTLPixelFormat, Size<DevicePixels>),
        command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
        writer: &mut InstanceBufferWriter,
        surface_textures: &mut Vec<CFRetained<CVMetalTexture>>,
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
            let inner = self.encode_groups(
                &content,
                (format, window),
                command_buffer,
                writer,
                surface_textures,
                next_group_texture,
                &[],
            )?;
            if let Some(target) = composited.iter().find(|target| {
                target.index == index && target.drawable.texture().pixelFormat() == format
            }) {
                let bindings = write_instances(&content, writer)?;
                let texture = target.drawable.texture();
                let texture_size = size(
                    DevicePixels(texture.width() as i32),
                    DevicePixels(texture.height() as i32),
                );
                let depth_texture = self.group_depth_texture_matching(&texture)?;
                let pipelines = self.pipelines.clone();
                let groups = if content.groups.is_empty() {
                    None
                } else {
                    Some(self.group_pipelines(format, false)?)
                };
                self.encode_pass(
                    &content,
                    &bindings,
                    &texture,
                    texture_size,
                    target.origin,
                    clear_to(0.),
                    &depth_texture,
                    &inner,
                    surface_textures,
                    command_buffer,
                    (&pipelines, groups.as_deref()),
                    writer,
                )?;
                self.composited_rendered.push(index);
                targets.push(None);
                continue;
            }
            let bindings = write_instances(&content, writer)?;
            let texture = self.group_texture(*next_group_texture, bounds, format)?;
            *next_group_texture += 1;
            let texture_size = size(
                DevicePixels(texture.width() as i32),
                DevicePixels(texture.height() as i32),
            );
            let pass_origin = [bounds.origin.x.0, bounds.origin.y.0];
            let depth_texture = self.group_depth_texture_matching(&texture)?;
            let pipelines = self.pipelines.clone();
            let groups = if content.groups.is_empty() {
                None
            } else {
                Some(self.group_pipelines(format, false)?)
            };
            self.encode_pass(
                &content,
                &bindings,
                &texture,
                texture_size,
                pass_origin,
                clear_to(0.),
                &depth_texture,
                &inner,
                surface_textures,
                command_buffer,
                (&pipelines, groups.as_deref()),
                writer,
            )?;
            let needs_mask = !content.native_views.is_empty()
                || inner.iter().flatten().any(|target| target.mask.is_some());
            let mask = if needs_mask {
                let mask = self.group_mask(*next_group_texture - 1, &texture)?;
                let mask_pipelines = self.mask_pipelines(format)?;
                let mask_groups = if content.groups.is_empty() {
                    None
                } else {
                    Some(self.group_pipelines(format, true)?)
                };
                self.encode_pass(
                    &content,
                    &bindings,
                    &mask,
                    texture_size,
                    pass_origin,
                    clear_to(0.),
                    &depth_texture,
                    &inner,
                    surface_textures,
                    command_buffer,
                    (&mask_pipelines, mask_groups.as_deref()),
                    writer,
                )?;
                Some(mask)
            } else {
                None
            };
            targets.push(Some(GroupTarget {
                texture,
                composite: GroupComposite {
                    bounds,
                    alpha: group.alpha.min(1.),
                    has_mask: u32::from(mask.is_some()),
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
        viewport_size: Size<DevicePixels>,
        origin: [f32; 2],
        clear: MTLClearColor,
        depth_texture: &ProtocolObject<dyn MTLTexture>,
        group_targets: &[Option<GroupTarget>],
        surface_textures: &mut Vec<CFRetained<CVMetalTexture>>,
        command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
        pipelines: (&Pipelines, Option<&GroupPipelines>),
        writer: &mut InstanceBufferWriter,
    ) -> Result<()> {
        let command_encoder = new_command_encoder_for_texture(
            command_buffer,
            texture,
            depth_texture,
            viewport_size,
            clear,
        )?;
        crate::fast::rounded_clip::default_mask(&command_encoder);
        let encoded = self.encode_batches(
            scene,
            instance_bindings,
            writer,
            (viewport_size, origin),
            &command_encoder,
            group_targets,
            surface_textures,
            pipelines,
            &mut Vec::new(),
            None,
        );
        command_encoder.endEncoding();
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

    fn group_depth_texture_matching(
        &mut self,
        target: &ProtocolObject<dyn MTLTexture>,
    ) -> Result<Retained<ProtocolObject<dyn MTLTexture>>> {
        if let Some(depth) = self
            .group_depth_textures
            .iter()
            .find(|depth| depth.width() == target.width() && depth.height() == target.height())
        {
            return Ok(depth.clone());
        }
        let main = self.depth_texture.take();
        let result = self.depth_texture_matching(target);
        let created = mem::replace(&mut self.depth_texture, main);
        if let Some(depth) = created {
            if self.group_depth_textures.len() >= GROUP_DEPTH_CACHE {
                self.group_depth_textures.remove(0);
            }
            self.group_depth_textures.push(depth);
        }
        result
    }

    fn draw_group(
        &self,
        pipelines: &GroupPipelines,
        target: &GroupTarget,
        command_encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
    ) {
        let draws: &[&Retained<ProtocolObject<dyn MTLRenderPipelineState>>] =
            if target.mask.is_some() {
                &[&pipelines.erase, &pipelines.add]
            } else {
                &[&pipelines.single]
            };
        let mask = target.mask.as_ref().unwrap_or(&target.texture);
        for pipeline in draws {
            command_encoder.setRenderPipelineState(pipeline);
            unsafe {
                command_encoder.setVertexBytes_length_atIndex(
                    ptr::NonNull::from(&target.composite).cast(),
                    mem::size_of::<GroupComposite>(),
                    GroupInputIndex::Group as usize,
                );
                command_encoder.setFragmentTexture_atIndex(
                    Some(&target.texture),
                    GroupInputIndex::Texture as usize,
                );
                command_encoder
                    .setFragmentTexture_atIndex(Some(mask), GroupInputIndex::Mask as usize);
                command_encoder.drawPrimitives_vertexStart_vertexCount(
                    MTLPrimitiveType::TriangleStrip,
                    0,
                    4,
                );
            }
        }
    }

    #[allow(missing_docs)]
    pub fn prewarm_optional_pipelines(&mut self) -> Result<()> {
        self.shared.prewarm_optional_pipelines(
            &self.device,
            self.drawable_format,
            &mut self.pipeline_builds,
        )
    }

    fn mask_pipelines(&mut self, format: MTLPixelFormat) -> Result<Arc<Pipelines>> {
        if let Some(pipelines) = &self.mask_pipelines {
            return Ok(pipelines.clone());
        }
        let pipelines =
            self.shared
                .mask_pipelines(&self.device, format, &mut self.pipeline_builds)?;
        self.mask_pipelines = Some(pipelines.clone());
        Ok(pipelines)
    }

    fn group_pipelines(
        &mut self,
        format: MTLPixelFormat,
        mask: bool,
    ) -> Result<Arc<GroupPipelines>> {
        let cached = if mask {
            &mut self.mask_group_pipelines
        } else {
            &mut self.group_pipelines
        };
        if let Some(pipelines) = cached {
            return Ok(pipelines.clone());
        }
        let pipelines =
            self.shared
                .group_pipelines(&self.device, format, mask, &mut self.pipeline_builds)?;
        *cached = Some(pipelines.clone());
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
            && mask.pixelFormat() == texture.pixelFormat()
        {
            return Ok(mask.clone());
        }
        let descriptor = MTLTextureDescriptor::new();
        unsafe {
            descriptor.setWidth(texture.width());
            descriptor.setHeight(texture.height());
        }
        descriptor.setPixelFormat(texture.pixelFormat());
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

    fn depth_texture_matching(
        &mut self,
        target: &ProtocolObject<dyn MTLTexture>,
    ) -> Result<Retained<ProtocolObject<dyn MTLTexture>>> {
        if let Some(depth_texture) = &self.depth_texture
            && depth_texture.width() == target.width()
            && depth_texture.height() == target.height()
        {
            return Ok(depth_texture.clone());
        }
        let descriptor = MTLTextureDescriptor::new();
        // SAFETY: The size is the size of an existing render target, which the device supports.
        unsafe {
            descriptor.setWidth(target.width());
            descriptor.setHeight(target.height());
        }
        descriptor.setPixelFormat(MTLPixelFormat::Depth32Float);
        descriptor.setUsage(MTLTextureUsage::RenderTarget);
        // The depth buffer never leaves its render pass, so Apple GPUs can keep
        // it in tile memory without allocating any backing store.
        descriptor.setStorageMode(if self.is_apple_gpu {
            MTLStorageMode::Memoryless
        } else {
            MTLStorageMode::Private
        });
        let depth_texture = self
            .device
            .newTextureWithDescriptor(&descriptor)
            .context("allocating depth texture")?;
        self.depth_texture = Some(depth_texture.clone());
        Ok(depth_texture)
    }

    fn draw_opaque_quads(
        &self,
        pipelines: &Pipelines,
        quad_count: usize,
        instance_bindings: &InstanceBindings,
        command_encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
    ) {
        if quad_count == 0 {
            return;
        }
        let quad_count_value = quad_count as u32;

        command_encoder.setRenderPipelineState(&pipelines.opaque_quads);
        command_encoder.setDepthStencilState(Some(&self.depth_write_state));
        // SAFETY: The scene's quads and the copied count match the shader layouts and slots.
        // Metal retains the buffer, and writer.finish publishes its writes.
        unsafe {
            command_encoder.setVertexBuffer_offset_atIndex(
                Some(&instance_bindings.quads.buffer),
                instance_bindings.quads.offset,
                QuadInputIndex::Quads as usize,
            );
            command_encoder.setVertexBytes_length_atIndex(
                ptr::NonNull::from(&quad_count_value).cast(),
                mem::size_of_val(&quad_count_value),
                QuadInputIndex::QuadCount as usize,
            );
            command_encoder.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                MTLPrimitiveType::TriangleStrip,
                0,
                4,
                quad_count,
                0,
            );
        }
    }

    fn draw_native_views(
        &self,
        pipelines: &Pipelines,
        native_views: Range<usize>,
        instance_bindings: &InstanceBindings,
        command_encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
    ) {
        if native_views.is_empty() {
            return;
        }

        command_encoder.setRenderPipelineState(&pipelines.native_views);
        // SAFETY: The NativeViewBounds instances match the shader layout and slot.
        // Metal retains the buffer, and writer.finish publishes its writes.
        unsafe {
            command_encoder.setVertexBuffer_offset_atIndex(
                Some(&instance_bindings.native_views.buffer),
                instance_bindings.native_views.offset,
                SurfaceInputIndex::Surfaces as usize,
            );
            command_encoder.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                MTLPrimitiveType::TriangleStrip,
                0,
                4,
                native_views.len(),
                native_views.start,
            );
        }
    }

    fn draw_path_tiles(
        &self,
        pipelines: &Pipelines,
        tiles: Range<usize>,
        instance_bindings: &InstanceBindings,
        command_encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
    ) {
        if tiles.is_empty() {
            return;
        }

        command_encoder.setRenderPipelineState(&pipelines.path_tiles);
        // SAFETY: The scene's tile range and its curves and paints match the uploaded shader layouts and slots.
        // Metal retains the buffers, and writer.finish publishes their writes.
        unsafe {
            command_encoder.setVertexBuffer_offset_atIndex(
                Some(&instance_bindings.path_tiles.buffer),
                instance_bindings.path_tiles.offset,
                PathTileInputIndex::Tiles as usize,
            );
            command_encoder.setVertexBuffer_offset_atIndex(
                Some(&instance_bindings.path_paints.buffer),
                instance_bindings.path_paints.offset,
                PathTileInputIndex::Paints as usize,
            );
            command_encoder.setFragmentBuffer_offset_atIndex(
                Some(&instance_bindings.path_tiles.buffer),
                instance_bindings.path_tiles.offset,
                PathTileInputIndex::Tiles as usize,
            );
            command_encoder.setFragmentBuffer_offset_atIndex(
                Some(&instance_bindings.path_curves.buffer),
                instance_bindings.path_curves.offset,
                PathTileInputIndex::Curves as usize,
            );
            command_encoder.setFragmentBuffer_offset_atIndex(
                Some(&instance_bindings.path_paints.buffer),
                instance_bindings.path_paints.offset,
                PathTileInputIndex::Paints as usize,
            );
            command_encoder.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                MTLPrimitiveType::TriangleStrip,
                0,
                4,
                tiles.len(),
                tiles.start,
            );
        }
    }

    fn draw_shadows(
        &self,
        pipelines: &Pipelines,
        shadows: Range<usize>,
        instance_bindings: &InstanceBindings,
        command_encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
    ) {
        if shadows.is_empty() {
            return;
        }

        command_encoder.setRenderPipelineState(&pipelines.shadows);
        // SAFETY: The scene's shadow range matches the uploaded shader layouts and slots.
        // Metal retains the buffers, and writer.finish publishes their writes.
        unsafe {
            command_encoder.setVertexBuffer_offset_atIndex(
                Some(&instance_bindings.shadows.buffer),
                instance_bindings.shadows.offset,
                ShadowInputIndex::Shadows as usize,
            );
            command_encoder.setFragmentBuffer_offset_atIndex(
                Some(&instance_bindings.shadows.buffer),
                instance_bindings.shadows.offset,
                ShadowInputIndex::Shadows as usize,
            );
            command_encoder.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                MTLPrimitiveType::TriangleStrip,
                0,
                4,
                shadows.len(),
                shadows.start,
            );
        }
    }

    fn draw_quads(
        &self,
        pipelines: &Pipelines,
        quads: Range<usize>,
        instance_bindings: &InstanceBindings,
        command_encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
    ) {
        if quads.is_empty() {
            return;
        }

        command_encoder.setRenderPipelineState(&pipelines.quads);
        // SAFETY: The scene's quad range matches the uploaded shader layouts and slots.
        // Metal retains the buffers, and writer.finish publishes their writes.
        unsafe {
            command_encoder.setVertexBuffer_offset_atIndex(
                Some(&instance_bindings.quads.buffer),
                instance_bindings.quads.offset,
                QuadInputIndex::Quads as usize,
            );
            command_encoder.setFragmentBuffer_offset_atIndex(
                Some(&instance_bindings.quads.buffer),
                instance_bindings.quads.offset,
                QuadInputIndex::Quads as usize,
            );
            command_encoder.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                MTLPrimitiveType::TriangleStrip,
                0,
                4,
                quads.len(),
                quads.start,
            );
        }
    }

    fn draw_underlines(
        &self,
        pipelines: &Pipelines,
        underlines: Range<usize>,
        instance_bindings: &InstanceBindings,
        command_encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
    ) {
        if underlines.is_empty() {
            return;
        }

        command_encoder.setRenderPipelineState(&pipelines.underlines);
        // SAFETY: The scene's underline range matches the uploaded shader layouts and slots.
        // Metal retains the buffers, and writer.finish publishes their writes.
        unsafe {
            command_encoder.setVertexBuffer_offset_atIndex(
                Some(&instance_bindings.underlines.buffer),
                instance_bindings.underlines.offset,
                UnderlineInputIndex::Underlines as usize,
            );
            command_encoder.setFragmentBuffer_offset_atIndex(
                Some(&instance_bindings.underlines.buffer),
                instance_bindings.underlines.offset,
                UnderlineInputIndex::Underlines as usize,
            );
            command_encoder.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                MTLPrimitiveType::TriangleStrip,
                0,
                4,
                underlines.len(),
                underlines.start,
            );
        }
    }

    fn draw_monochrome_sprites(
        &self,
        pipelines: &Pipelines,
        texture_id: AtlasTextureId,
        sprites: Range<usize>,
        instance_bindings: &InstanceBindings,
        command_encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
    ) {
        if sprites.is_empty() {
            return;
        }

        let Some(texture) = crate::fast::dynamic_textures::metal_texture(&self.device, texture_id)
            .or_else(|| self.sprite_atlas.metal_texture(texture_id))
        else {
            return;
        };
        let texture_size = size(
            DevicePixels(texture.width() as i32),
            DevicePixels(texture.height() as i32),
        );
        command_encoder.setRenderPipelineState(&pipelines.monochrome_sprites);
        // SAFETY: The scene's sprite range and copied sizes match the shader layouts and slots.
        // Metal retains the buffers and texture, and writer.finish publishes the instance writes.
        unsafe {
            command_encoder.setVertexBuffer_offset_atIndex(
                Some(&instance_bindings.monochrome_sprites.buffer),
                instance_bindings.monochrome_sprites.offset,
                SpriteInputIndex::Sprites as usize,
            );
            command_encoder.setVertexBytes_length_atIndex(
                ptr::NonNull::from(&texture_size).cast(),
                mem::size_of_val(&texture_size),
                SpriteInputIndex::AtlasTextureSize as usize,
            );
            command_encoder.setFragmentBuffer_offset_atIndex(
                Some(&instance_bindings.monochrome_sprites.buffer),
                instance_bindings.monochrome_sprites.offset,
                SpriteInputIndex::Sprites as usize,
            );
            command_encoder.setFragmentTexture_atIndex(
                Some(&texture),
                SpriteInputIndex::AtlasTexture as usize,
            );
            command_encoder.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                MTLPrimitiveType::TriangleStrip,
                0,
                4,
                sprites.len(),
                sprites.start,
            );
        }
    }

    fn draw_polychrome_sprites(
        &self,
        pipelines: &Pipelines,
        texture_id: AtlasTextureId,
        sprites: Range<usize>,
        instance_bindings: &InstanceBindings,
        command_encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
    ) {
        if sprites.is_empty() {
            return;
        }

        if crate::fast::layers::composite::draw_tiles(
            self,
            &pipelines.polychrome_sprites,
            texture_id,
            &sprites,
            instance_bindings,
            command_encoder,
        ) {
            return;
        }
        let Some(texture) = crate::fast::dynamic_textures::metal_texture(&self.device, texture_id)
            .or_else(|| self.sprite_atlas.metal_texture(texture_id))
        else {
            return;
        };
        let texture_size = size(
            DevicePixels(texture.width() as i32),
            DevicePixels(texture.height() as i32),
        );
        command_encoder.setRenderPipelineState(&pipelines.polychrome_sprites);
        // SAFETY: The scene's sprite range and copied sizes match the shader layouts and slots.
        // Metal retains the buffers and texture, and writer.finish publishes the instance writes.
        unsafe {
            command_encoder.setVertexBuffer_offset_atIndex(
                Some(&instance_bindings.polychrome_sprites.buffer),
                instance_bindings.polychrome_sprites.offset,
                SpriteInputIndex::Sprites as usize,
            );
            command_encoder.setVertexBytes_length_atIndex(
                ptr::NonNull::from(&texture_size).cast(),
                mem::size_of_val(&texture_size),
                SpriteInputIndex::AtlasTextureSize as usize,
            );
            command_encoder.setFragmentBuffer_offset_atIndex(
                Some(&instance_bindings.polychrome_sprites.buffer),
                instance_bindings.polychrome_sprites.offset,
                SpriteInputIndex::Sprites as usize,
            );
            command_encoder.setFragmentTexture_atIndex(
                Some(&texture),
                SpriteInputIndex::AtlasTexture as usize,
            );
            command_encoder.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                MTLPrimitiveType::TriangleStrip,
                0,
                4,
                sprites.len(),
                sprites.start,
            );
        }
    }

    fn core_video_texture_cache(&mut self) -> Result<CFRetained<CVMetalTextureCache>> {
        if let Some(cache) = &self.core_video_texture_cache {
            return Ok(cache.clone());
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
        let cache = unsafe { CFRetained::from_raw(cache) };
        self.core_video_texture_cache = Some(cache.clone());
        Ok(cache)
    }

    fn draw_surfaces(
        &mut self,
        pipelines: &Pipelines,
        surfaces: &[PaintSurface],
        first_surface: usize,
        instance_bindings: &InstanceBindings,
        command_encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
        surface_textures: &mut Vec<CFRetained<CVMetalTexture>>,
    ) -> Result<()> {
        if surfaces.is_empty() {
            return Ok(());
        }
        let texture_cache = self.core_video_texture_cache()?;

        command_encoder.setRenderPipelineState(&pipelines.surfaces);
        unsafe {
            command_encoder.setVertexBuffer_offset_atIndex(
                Some(&instance_bindings.surfaces.buffer),
                instance_bindings.surfaces.offset,
                SurfaceInputIndex::Surfaces as usize,
            );
        }

        for (index, surface) in surfaces.iter().enumerate() {
            let image_buffer = &surface.image_buffer;
            let texture_size = size(
                DevicePixels::from(CVPixelBufferGetWidth(image_buffer) as i32),
                DevicePixels::from(CVPixelBufferGetHeight(image_buffer) as i32),
            );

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
                        &texture_cache,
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
                // SAFETY: The successful create call transfers ownership of this non-null texture.
                Ok(unsafe { CFRetained::from_raw(texture) })
            };
            let y_texture = plane_texture(0, MTLPixelFormat::R8Unorm)?;
            let cb_cr_texture = plane_texture(1, MTLPixelFormat::RG8Unorm)?;
            let y_metal_texture =
                CVMetalTextureGetTexture(&y_texture).context("retrieving luma Metal texture")?;
            let cb_cr_metal_texture = CVMetalTextureGetTexture(&cb_cr_texture)
                .context("retrieving chroma Metal texture")?;

            // SAFETY: The size is copied from a live value, and both planes match their shader texture slots.
            // The frame completion handler retains the CoreVideo wrappers until GPU reads finish.
            unsafe {
                command_encoder.setVertexBytes_length_atIndex(
                    ptr::NonNull::from(&texture_size).cast(),
                    mem::size_of_val(&texture_size),
                    SurfaceInputIndex::TextureSize as usize,
                );
                command_encoder.setFragmentTexture_atIndex(
                    Some(&y_metal_texture),
                    SurfaceInputIndex::YTexture as usize,
                );
                command_encoder.setFragmentTexture_atIndex(
                    Some(&cb_cr_metal_texture),
                    SurfaceInputIndex::CbCrTexture as usize,
                );
            }
            surface_textures.extend([y_texture, cb_cr_texture]);

            // SAFETY: This draws one instance within the uploaded scene's surface range.
            unsafe {
                command_encoder.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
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

fn new_command_encoder_for_texture(
    command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
    texture: &ProtocolObject<dyn MTLTexture>,
    depth_texture: &ProtocolObject<dyn MTLTexture>,
    viewport_size: Size<DevicePixels>,
    clear_color: MTLClearColor,
) -> Result<Retained<ProtocolObject<dyn MTLRenderCommandEncoder>>> {
    let render_pass_descriptor = MTLRenderPassDescriptor::new();
    // SAFETY: Index zero is within the render pass's color attachment array.
    let color_attachment = unsafe {
        render_pass_descriptor
            .colorAttachments()
            .objectAtIndexedSubscript(0)
    };
    color_attachment.setTexture(Some(texture));
    color_attachment.setStoreAction(MTLStoreAction::Store);
    color_attachment.setLoadAction(MTLLoadAction::Clear);
    color_attachment.setClearColor(clear_color);

    let depth_attachment = render_pass_descriptor.depthAttachment();
    depth_attachment.setTexture(Some(depth_texture));
    depth_attachment.setLoadAction(MTLLoadAction::Clear);
    depth_attachment.setClearDepth(0.0);
    // The depth buffer is only needed within this pass.
    depth_attachment.setStoreAction(MTLStoreAction::DontCare);

    let command_encoder = command_buffer
        .renderCommandEncoderWithDescriptor(&render_pass_descriptor)
        .context("creating render command encoder")?;
    command_encoder.setViewport(MTLViewport {
        originX: 0.0,
        originY: 0.0,
        width: i32::from(viewport_size.width) as f64,
        height: i32::from(viewport_size.height) as f64,
        znear: 0.0,
        zfar: 1.0,
    });
    Ok(command_encoder)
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
    let (width, height, pixels) = read_texture_bytes(texture)?;
    let pixels = drawable_pixels_to_rgba8(texture.pixelFormat(), &pixels)?;
    RgbaImage::from_raw(width, height, pixels).context("creating RGBA image from pixel data")
}

#[cfg(any(test, feature = "bench-support", feature = "test-support"))]
fn read_texture_to_float_image(texture: &ProtocolObject<dyn MTLTexture>) -> Result<Rgba32FImage> {
    let (width, height, pixels) = read_texture_bytes(texture)?;
    let pixels = drawable_pixels_to_rgba_f32(texture.pixelFormat(), &pixels)?;
    Rgba32FImage::from_raw(width, height, pixels)
        .context("creating a float RGBA image from pixel data")
}

#[derive(Clone)]
struct Pipelines {
    path_tiles: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    shadows: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    quads: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    opaque_quads: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    underlines: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    monochrome_sprites: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    polychrome_sprites: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    surfaces: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    native_views: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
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
    fn new(
        device: &ProtocolObject<dyn MTLDevice>,
        library: &ProtocolObject<dyn MTLLibrary>,
        format: MTLPixelFormat,
    ) -> Result<Self> {
        let build = |label: &str, shader: &str, blend: Blend| {
            build_pipeline_state(
                device,
                library,
                label,
                &format!("{shader}_vertex"),
                &format!("{shader}_fragment"),
                format,
                blend,
            )
        };
        Ok(Self {
            path_tiles: build("path_tiles", "path_tile", Blend::SourceOver)?,
            shadows: build("shadows", "shadow", Blend::SourceOver)?,
            quads: build("quads", "quad", Blend::SourceOver)?,
            opaque_quads: build("opaque_quads", "opaque_quad", Blend::Off)?,
            underlines: build("underlines", "underline", Blend::SourceOver)?,
            monochrome_sprites: build(
                "monochrome_sprites",
                "monochrome_sprite",
                Blend::SourceOver,
            )?,
            polychrome_sprites: build(
                "polychrome_sprites",
                "polychrome_sprite",
                Blend::SourceOver,
            )?,
            surfaces: build("surfaces", "surface", Blend::SourceOver)?,
            native_views: build("native_views", "native_view", Blend::Erase)?,
        })
    }

    fn new_mask(
        device: &ProtocolObject<dyn MTLDevice>,
        library: &ProtocolObject<dyn MTLLibrary>,
        format: MTLPixelFormat,
    ) -> Result<Self> {
        let build = |label: &str, shader: &str, blend: Blend| {
            build_pipeline_state(
                device,
                library,
                label,
                &format!("{shader}_vertex"),
                &format!("{shader}_fragment"),
                format,
                blend,
            )
        };
        Ok(Self {
            path_tiles: build("mask_path_tiles", "path_tile", Blend::Erase)?,
            shadows: build("mask_shadows", "shadow", Blend::Erase)?,
            quads: build("mask_quads", "quad", Blend::Erase)?,
            opaque_quads: build("mask_opaque_quads", "opaque_quad", Blend::Erase)?,
            underlines: build("mask_underlines", "underline", Blend::Erase)?,
            monochrome_sprites: build(
                "mask_monochrome_sprites",
                "monochrome_sprite",
                Blend::Erase,
            )?,
            polychrome_sprites: build(
                "mask_polychrome_sprites",
                "polychrome_sprite",
                Blend::Erase,
            )?,
            surfaces: build("mask_surfaces", "surface", Blend::Erase)?,
            native_views: build("mask_native_views", "native_view", Blend::SourceOver)?,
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

fn build_pipeline_state(
    device: &ProtocolObject<dyn MTLDevice>,
    library: &ProtocolObject<dyn MTLLibrary>,
    label: &str,
    vertex_fn_name: &str,
    fragment_fn_name: &str,
    pixel_format: MTLPixelFormat,
    blend: Blend,
) -> Result<Retained<ProtocolObject<dyn MTLRenderPipelineState>>> {
    let vertex_fn = library
        .newFunctionWithName(&NSString::from_str(vertex_fn_name))
        .with_context(|| format!("locating vertex function {vertex_fn_name}"))?;
    let fragment_fn = library
        .newFunctionWithName(&NSString::from_str(fragment_fn_name))
        .with_context(|| format!("locating fragment function {fragment_fn_name}"))?;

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
    descriptor.setDepthAttachmentPixelFormat(MTLPixelFormat::Depth32Float);

    device
        .newRenderPipelineStateWithDescriptor_error(&descriptor)
        .with_context(|| format!("creating {label} render pipeline"))
}

fn build_depth_stencil_state(
    device: &ProtocolObject<dyn MTLDevice>,
    write_depth: bool,
) -> Result<Retained<ProtocolObject<dyn MTLDepthStencilState>>> {
    let descriptor = MTLDepthStencilDescriptor::new();
    descriptor.setDepthCompareFunction(MTLCompareFunction::Greater);
    descriptor.setDepthWriteEnabled(write_depth);
    device
        .newDepthStencilStateWithDescriptor(&descriptor)
        .context("creating depth stencil state")
}

#[derive(Clone)]
pub(crate) struct InstanceBinding {
    pub(crate) buffer: Retained<ProtocolObject<dyn MTLBuffer>>,
    pub(crate) offset: usize,
}

pub(crate) struct InstanceBindings {
    quads: InstanceBinding,
    path_tiles: InstanceBinding,
    path_curves: InstanceBinding,
    path_paints: InstanceBinding,
    shadows: InstanceBinding,
    underlines: InstanceBinding,
    monochrome_sprites: InstanceBinding,
    pub(crate) polychrome_sprites: InstanceBinding,
    surfaces: InstanceBinding,
    native_views: InstanceBinding,
}

// Shared by fast layer tiles and clipped child scenes.
pub(crate) fn write_instances(
    scene: &Scene,
    writer: &mut InstanceBufferWriter,
) -> Result<InstanceBindings> {
    let mut path_paints = Vec::with_capacity(scene.paths.len());
    let mut path_curves = Vec::new();
    let mut path_tiles = Vec::new();
    for path in &scene.paths {
        path.append_to(&mut path_paints, &mut path_curves, &mut path_tiles);
    }
    Ok(InstanceBindings {
        quads: writer.write(&scene.quads)?,
        path_tiles: writer.write(&path_tiles)?,
        path_curves: writer.write(&path_curves)?,
        path_paints: writer.write(&path_paints)?,
        shadows: writer.write(&scene.shadows)?,
        underlines: writer.write(&scene.underlines)?,
        monochrome_sprites: writer.write(&scene.monochrome_sprites)?,
        polychrome_sprites: writer.write(&scene.polychrome_sprites)?,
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

pub(crate) struct InstanceBufferWriter {
    device: Retained<ProtocolObject<dyn MTLDevice>>,
    pool: Arc<Mutex<InstanceBufferPool>>,
    unified_memory: bool,
    filled: Vec<(InstanceBuffer, usize)>,
    current: InstanceBuffer,
    offset: usize,
}

impl InstanceBufferWriter {
    pub(crate) fn new(
        device: &ProtocolObject<dyn MTLDevice>,
        pool: &Arc<Mutex<InstanceBufferPool>>,
        unified_memory: bool,
    ) -> Result<Self> {
        let current = pool.lock().acquire(device, unified_memory)?;
        Ok(Self {
            device: device.retain(),
            pool: pool.clone(),
            unified_memory,
            filled: Vec::new(),
            current,
            offset: 0,
        })
    }

    fn allocate<T>(&mut self, count: usize) -> Result<(InstanceBinding, &mut [MaybeUninit<T>])> {
        let size = mem::size_of::<T>() * count;
        let mut offset = self.offset.next_multiple_of(INSTANCE_BUFFER_ALIGNMENT);
        if offset + size > self.current.size {
            self.grow(size)?;
            offset = 0;
        }
        self.offset = offset + size;

        let binding = InstanceBinding {
            buffer: self.current.metal_buffer.clone(),
            offset,
        };
        // SAFETY: The aligned reservation lies within this frame's exclusively owned buffer and does not overlap prior writes.
        let values = unsafe {
            let start = self
                .current
                .metal_buffer
                .contents()
                .as_ptr()
                .cast::<u8>()
                .add(offset);
            slice::from_raw_parts_mut(start.cast::<MaybeUninit<T>>(), count)
        };
        Ok((binding, values))
    }

    fn write<T>(&mut self, values: &[T]) -> Result<InstanceBinding> {
        let (binding, destination) = self.allocate::<T>(values.len())?;
        // SAFETY: The disjoint source and destination hold the same number of T values, and the destination stays MaybeUninit.
        unsafe {
            ptr::copy_nonoverlapping(
                values.as_ptr(),
                destination.as_mut_ptr().cast::<T>(),
                values.len(),
            );
        }
        Ok(binding)
    }

    fn write_iter<T>(
        &mut self,
        values: impl ExactSizeIterator<Item = T>,
    ) -> Result<InstanceBinding> {
        let (binding, destination) = self.allocate::<T>(values.len())?;
        for (slot, value) in destination.iter_mut().zip(values) {
            slot.write(value);
        }
        Ok(binding)
    }

    fn grow(&mut self, required: usize) -> Result<()> {
        let mut pool = self.pool.lock();
        let buffer_size = (pool.buffer_size * 2)
            .max(required.next_power_of_two())
            .min(MAX_INSTANCE_BUFFER_SIZE);
        anyhow::ensure!(
            buffer_size >= required,
            "instance buffer needs {required} bytes, above the maximum of {MAX_INSTANCE_BUFFER_SIZE}"
        );
        anyhow::ensure!(
            buffer_size > self.current.size,
            "frame instance data exceeds the {MAX_INSTANCE_BUFFER_SIZE}-byte maximum"
        );
        if buffer_size != pool.buffer_size {
            log::info!("increased instance buffer size to {buffer_size}");
            pool.reset(buffer_size);
        }
        let buffer = pool.acquire(&self.device, self.unified_memory)?;
        drop(pool);

        let filled = mem::replace(&mut self.current, buffer);
        self.filled.push((filled, self.offset));
        self.offset = 0;
        Ok(())
    }

    pub(crate) fn finish(self) -> InstanceBuffer {
        let Self {
            unified_memory,
            filled,
            current,
            offset,
            ..
        } = self;

        if !unified_memory {
            for (buffer, written) in &filled {
                if *written == 0 {
                    continue;
                }
                buffer.metal_buffer.didModifyRange(NSRange {
                    location: 0,
                    length: *written,
                });
            }
            if offset > 0 {
                current.metal_buffer.didModifyRange(NSRange {
                    location: 0,
                    length: offset,
                });
            }
        }

        // Metal retains encoded resources until the command buffer completes.
        // Only the final, largest buffer is worth keeping in the pool.
        drop(filled);
        current
    }
}

/// Vertex buffer slots bound once per render pass and shared by every
/// pipeline. Each primitive's own slots start after these.
#[repr(C)]
enum GlobalInputIndex {
    ViewportSize = 0,
    DepthScale = 1,
    PassOrigin = 6,
}

#[repr(C)]
enum ShadowInputIndex {
    Shadows = 2,
}

#[repr(C)]
enum QuadInputIndex {
    Quads = 2,
    QuadCount = 3,
}

#[repr(C)]
enum UnderlineInputIndex {
    Underlines = 2,
}

#[repr(C)]
// Shared by atlas sprites and fast layer tile sprites.
pub(crate) enum SpriteInputIndex {
    Sprites = 2,
    AtlasTextureSize = 3,
    AtlasTexture = 4,
}

#[repr(C)]
enum SurfaceInputIndex {
    Surfaces = 2,
    TextureSize = 3,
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
    use objc2_core_foundation::{CFDictionary, CFType};
    use objc2_core_video::{
        CVPixelBuffer, CVPixelBufferCreate, CVPixelBufferGetBaseAddressOfPlane,
        CVPixelBufferGetBytesPerRowOfPlane, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
        CVPixelBufferUnlockBaseAddress, kCVPixelBufferIOSurfacePropertiesKey,
        kCVPixelFormatType_32BGRA,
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

    struct RecordedDrawableIvars {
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
            fn add_presented_handler(
                &self,
                _handler: *mut block2::DynBlock<
                    dyn Fn(ptr::NonNull<ProtocolObject<dyn MTLDrawable>>),
                >,
            ) {
            }

            #[unsafe(method(presentedTime))]
            fn presented_time(&self) -> f64 {
                0.
            }

            #[unsafe(method(drawableID))]
            fn drawable_id(&self) -> usize {
                0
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
            let this = Self::alloc().set_ivars(RecordedDrawableIvars { texture, presents });
            unsafe { objc2::msg_send![super(this), init] }
        }

        fn record_present(&self) {
            self.ivars()
                .presents
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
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
        deferred.present();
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
        let surface_properties_key = unsafe { kCVPixelBufferIOSurfacePropertiesKey };
        let attributes = CFDictionary::from_slices(
            &[surface_properties_key],
            &[&*CFDictionary::<CFType, CFType>::empty()],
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
    fn separate_renderers_share_device_library_and_pipelines_across_windows() -> Result<()> {
        prewarm()?;
        let pool = Arc::new(Mutex::new(InstanceBufferPool::default()));
        let mut first = MetalRenderer::new_headless(pool.clone())?;
        let mut second = MetalRenderer::new_headless(pool.clone())?;
        assert!(Arc::ptr_eq(&first.shared, &second.shared));
        assert!(ptr::eq(&*first.shared.library, &*second.shared.library));
        assert!(ptr::eq(&*first.command_queue, &*second.command_queue));
        assert!(!Arc::ptr_eq(first.sprite_atlas(), second.sprite_atlas()));
        assert!(Arc::ptr_eq(&first.pipelines, &second.pipelines));
        assert!(first.core_video_texture_cache.is_none());
        assert!(second.core_video_texture_cache.is_none());

        let format = drawable_pixel_format(false);
        assert!(Arc::ptr_eq(
            &first.mask_pipelines(format)?,
            &second.mask_pipelines(format)?
        ));
        assert!(Arc::ptr_eq(
            &first.group_pipelines(format, false)?,
            &second.group_pipelines(format, false)?
        ));
        assert!(Arc::ptr_eq(
            &first.group_pipelines(format, true)?,
            &second.group_pipelines(format, true)?
        ));

        assert_eq!(first.pipeline_builds(), 0);
        assert_eq!(second.pipeline_builds(), 0);
        let base = MetalRenderer::new(pool.clone(), false, false)?;
        let overlay = new_overlay_renderer(pool, &base)?;
        assert!(Arc::ptr_eq(&base.shared, &overlay.shared));
        assert!(Arc::ptr_eq(&base.pipelines, &overlay.pipelines));
        assert!(Arc::ptr_eq(base.sprite_atlas(), overlay.sprite_atlas()));
        assert!(base._atlas_reclaimer.is_some());
        assert!(overlay._atlas_reclaimer.is_none());
        assert!(overlay.core_video_texture_cache.is_none());
        Ok(())
    }
}
