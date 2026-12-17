use std::ptr::NonNull;
use std::sync::Arc;

use super::*;
use ardia_ui::ntp::power_up::{
    HALO_INSET, HALO_SECONDS, PAGE_SECONDS, PowerUpFrame, PowerUpRequest,
};
use gpui::RenderImage;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::NSString;
use objc2_metal::{
    MTLBlendFactor, MTLClearColor, MTLCommandBuffer, MTLCommandBufferStatus, MTLCommandEncoder,
    MTLCommandQueue, MTLCreateSystemDefaultDevice, MTLDevice, MTLLibrary, MTLLoadAction, MTLOrigin,
    MTLPixelFormat, MTLPrimitiveType, MTLRegion, MTLRenderCommandEncoder, MTLRenderPassDescriptor,
    MTLRenderPipelineDescriptor, MTLRenderPipelineState, MTLSize, MTLStorageMode, MTLStoreAction,
    MTLTexture, MTLTextureDescriptor, MTLTextureUsage,
};

type Device = Retained<ProtocolObject<dyn MTLDevice>>;
type Queue = Retained<ProtocolObject<dyn MTLCommandQueue>>;
type Pipeline = Retained<ProtocolObject<dyn MTLRenderPipelineState>>;
type Texture = Retained<ProtocolObject<dyn MTLTexture>>;

static DRAWING: Mutex<()> = Mutex::new(());
static EXITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const EXIT_WAIT: Duration = Duration::from_secs(2);

pub(super) fn last_frame_drawn() -> Option<parking_lot::MutexGuard<'static, ()>> {
    DRAWING.try_lock_for(EXIT_WAIT)
}

pub(super) extern "C" fn stop_drawing_once_the_gpu_is_done() {
    EXITING.store(true, std::sync::atomic::Ordering::SeqCst);
    drop(last_frame_drawn());
}

fn finish_the_gpu_frame_before_exit() {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| unsafe {
        libc::atexit(stop_drawing_once_the_gpu_is_done);
    });
}

pub(super) const OLD_DRAWABLE: MTLPixelFormat = MTLPixelFormat::RGBA8Unorm;
const WORKING: MTLPixelFormat = MTLPixelFormat::RGBA16Float;
const DELIVERED: MTLPixelFormat = MTLPixelFormat::RGBA16Float;

pub(super) struct Renderer {
    device: Device,
    queue: Queue,
    page: Pipeline,
    halo: Pipeline,
    blur: Pipeline,
    straight: Pipeline,
    #[cfg(test)]
    library: Retained<ProtocolObject<dyn MTLLibrary>>,
}

const SOURCE: &str = concat!(
    include_str!("fullscreen.metal"),
    include_str!("halo.metal"),
    include_str!("power_up.metal"),
    include_str!("blur.metal"),
);

fn pipeline(
    device: &Device,
    library: &ProtocolObject<dyn MTLLibrary>,
    fragment: &str,
    premultiplied: bool,
    format: MTLPixelFormat,
) -> Option<Pipeline> {
    let vertex = library.newFunctionWithName(&NSString::from_str("fullscreenVertex"))?;
    let fragment = library.newFunctionWithName(&NSString::from_str(fragment))?;
    let desc = MTLRenderPipelineDescriptor::new();
    desc.setVertexFunction(Some(&vertex));
    desc.setFragmentFunction(Some(&fragment));
    let attachment = unsafe { desc.colorAttachments().objectAtIndexedSubscript(0) };
    attachment.setPixelFormat(format);
    attachment.setBlendingEnabled(true);
    attachment.setSourceRGBBlendFactor(if premultiplied {
        MTLBlendFactor::One
    } else {
        MTLBlendFactor::SourceAlpha
    });
    attachment.setDestinationRGBBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
    attachment.setSourceAlphaBlendFactor(MTLBlendFactor::One);
    attachment.setDestinationAlphaBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
    device
        .newRenderPipelineStateWithDescriptor_error(&desc)
        .ok()
}

impl Renderer {
    pub(super) fn new() -> Option<Self> {
        finish_the_gpu_frame_before_exit();
        let device = MTLCreateSystemDefaultDevice()?;
        let queue = device.newCommandQueue()?;
        let library = device
            .newLibraryWithSource_options_error(&NSString::from_str(SOURCE), None)
            .map_err(|problem| log::warn!("power-up shaders didn't compile: {problem:?}"))
            .ok()?;
        Some(Renderer {
            page: pipeline(&device, &library, "powerUpFragment", true, OLD_DRAWABLE)?,
            halo: pipeline(&device, &library, "haloFragment", true, OLD_DRAWABLE)?,
            blur: pipeline(&device, &library, "blurFragment", true, WORKING)?,
            straight: pipeline(&device, &library, "straightFragment", true, DELIVERED)?,
            #[cfg(test)]
            library,
            device,
            queue,
        })
    }

    fn texture(&self, width: usize, height: usize, format: MTLPixelFormat) -> Option<Texture> {
        let desc = unsafe {
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                format, width, height, false,
            )
        };
        desc.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
        desc.setStorageMode(MTLStorageMode::Shared);
        self.device.newTextureWithDescriptor(&desc)
    }

    fn pass(
        &self,
        target: &Texture,
        pipeline: &Pipeline,
        bind: impl FnOnce(&ProtocolObject<dyn MTLRenderCommandEncoder>),
    ) -> Option<()> {
        let pass = MTLRenderPassDescriptor::renderPassDescriptor();
        let color = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
        color.setTexture(Some(target));
        color.setLoadAction(MTLLoadAction::Clear);
        color.setClearColor(MTLClearColor {
            red: 0.0,
            green: 0.0,
            blue: 0.0,
            alpha: 0.0,
        });
        color.setStoreAction(MTLStoreAction::Store);
        let buffer = self.queue.commandBuffer()?;
        let encoder = buffer.renderCommandEncoderWithDescriptor(&pass)?;
        encoder.setRenderPipelineState(pipeline);
        bind(&encoder);
        unsafe {
            encoder.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::TriangleStrip, 0, 4)
        };
        encoder.endEncoding();
        let _drawing = DRAWING.lock();
        if EXITING.load(std::sync::atomic::Ordering::SeqCst) {
            return None;
        }
        buffer.commit();
        buffer.waitUntilCompleted();
        (buffer.status() == MTLCommandBufferStatus::Completed).then_some(())
    }
}

fn bytes<T>(encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>, value: &T, index: usize) {
    if let Some(pointer) = NonNull::new(value as *const T as *mut std::ffi::c_void) {
        unsafe { encoder.setFragmentBytes_length_atIndex(pointer, size_of::<T>(), index) };
    }
}

fn slice<T>(encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>, values: &[T], index: usize) {
    if let Some(pointer) = NonNull::new(values.as_ptr() as *mut std::ffi::c_void) {
        unsafe {
            encoder.setFragmentBytes_length_atIndex(pointer, std::mem::size_of_val(values), index)
        };
    }
}

fn read(texture: &Texture, width: usize, height: usize) -> Option<Arc<RenderImage>> {
    image(&read_halves(texture, width, height)?, width, height)
}

fn read_halves(texture: &Texture, width: usize, height: usize) -> Option<Vec<u16>> {
    let mut pixels = vec![0u16; width * height * 4];
    let region = MTLRegion {
        origin: MTLOrigin { x: 0, y: 0, z: 0 },
        size: MTLSize {
            width,
            height,
            depth: 1,
        },
    };
    let pointer = NonNull::new(pixels.as_mut_ptr().cast::<std::ffi::c_void>())?;
    unsafe { texture.getBytes_bytesPerRow_fromRegion_mipmapLevel(pointer, width * 8, region, 0) };
    Some(pixels)
}

fn image(pixels: &[u16], width: usize, height: usize) -> Option<Arc<RenderImage>> {
    RenderImage::from_rgba_half_floats(width as u32, height as u32, pixels)
        .map_err(|problem| log::warn!("power-up frame didn't convert: {problem:?}"))
        .ok()
        .map(Arc::new)
}

fn render_page(
    renderer: &Renderer,
    request: &PowerUpRequest,
    colors: &[[f32; 4]],
    time: f32,
) -> Option<Arc<RenderImage>> {
    let (width, height, pixels) = page_halves(renderer, request, colors, time)?;
    image(&pixels, width, height)
}

fn page_halves(
    renderer: &Renderer,
    request: &PowerUpRequest,
    colors: &[[f32; 4]],
    time: f32,
) -> Option<(usize, usize, Vec<u16>)> {
    let width = ((request.page[0] * PAGE_SCALE).ceil() as usize).max(1);
    let height = ((request.page[1] * PAGE_SCALE).ceil() as usize).max(1);
    let drawn = renderer.texture(width, height, OLD_DRAWABLE)?;
    let across = renderer.texture(width, height, WORKING)?;
    let done = renderer.texture(width, height, DELIVERED)?;
    let count = colors.len() as i32;
    let direction = 0i32;
    renderer.pass(&drawn, &renderer.page, |e| {
        bytes(e, &direction, 0);
        bytes(e, &count, 1);
        slice(e, colors, 2);
        bytes(e, &time, 3);
        bytes(e, &request.speed, 4);
        bytes(e, &PAGE_DELAY, 5);
        bytes(e, &PAGE_FADE_START, 6);
        bytes(e, &PAGE_FADE_DURATION, 7);
        bytes(e, &request.origin, 8);
    })?;
    let sigma = PAGE_BLUR_POINTS * PAGE_SCALE;
    for (source, target, pipeline, step) in [
        (&drawn, &across, &renderer.blur, [1.0 / width as f32, 0.0]),
        (
            &across,
            &done,
            &renderer.straight,
            [0.0, 1.0 / height as f32],
        ),
    ] {
        renderer.pass(target, pipeline, |e| {
            unsafe { e.setFragmentTexture_atIndex(Some(source), 0) };
            bytes(e, &step, 0);
            bytes(e, &sigma, 1);
        })?;
    }
    Some((width, height, read_halves(&done, width, height)?))
}

fn render_halo(
    renderer: &Renderer,
    request: &PowerUpRequest,
    colors: &[[f32; 4]; 2],
    time: f32,
) -> Option<Arc<RenderImage>> {
    let frame = request.halo_frame();
    let width = ((frame.w * HALO_SCALE).ceil() as usize).max(1);
    let height = ((frame.h * HALO_SCALE).ceil() as usize).max(1);
    let drawn = renderer.texture(width, height, OLD_DRAWABLE)?;
    let done = renderer.texture(width, height, DELIVERED)?;
    let resolution = [frame.w, frame.h];
    let direction = 0i32;
    let dark = u8::from(request.dark);
    renderer.pass(&drawn, &renderer.halo, |e| {
        bytes(e, &resolution, 0);
        bytes(e, &direction, 1);
        slice(e, colors, 2);
        bytes(e, &dark, 3);
        bytes(e, &time, 4);
        bytes(e, &request.speed, 5);
        bytes(e, &HALO_DELAY, 6);
        bytes(e, &HALO_FADE_START, 7);
        bytes(e, &HALO_FADE_DURATION, 8);
        bytes(e, &HALO_INSET, 9);
        bytes(e, &request.corner_radius, 10);
    })?;
    let unblurred = 0f32;
    let still = [0f32; 2];
    renderer.pass(&done, &renderer.straight, |e| {
        unsafe { e.setFragmentTexture_atIndex(Some(&drawn), 0) };
        bytes(e, &still, 0);
        bytes(e, &unblurred, 1);
    })?;
    read(&done, width, height)
}

#[cfg(test)]
pub(super) fn delivered_page_image(
    request: &PowerUpRequest,
    time: f32,
) -> Option<Arc<RenderImage>> {
    let renderer = Renderer::new()?;
    let colors: Vec<[f32; 4]> = request.palette.iter().copied().map(oklab).collect();
    render_page(&renderer, request, &colors, time)
}

#[cfg(test)]
pub(super) fn delivered_halo_image(
    request: &PowerUpRequest,
    time: f32,
) -> Option<Arc<RenderImage>> {
    let renderer = Renderer::new()?;
    render_halo(&renderer, request, &halo_colors(&request.palette), time)
}

#[cfg(test)]
pub(super) fn reference_page(
    request: &PowerUpRequest,
    time: f32,
) -> Option<(usize, usize, Vec<[f32; 4]>)> {
    let (width, height, mut pixels) =
        page_through_core_animation(request, time, OLD_DRAWABLE, PAGE_SCALE)?;
    for px in &mut pixels {
        let alpha = px[3];
        for channel in &mut px[..3] {
            *channel = if alpha > 0.0 { *channel / alpha } else { 0.0 };
        }
    }
    Some((width, height, pixels))
}

#[cfg(test)]
pub(super) fn page_through_core_animation(
    request: &PowerUpRequest,
    time: f32,
    drawable: MTLPixelFormat,
    density: f32,
) -> Option<(usize, usize, Vec<[f32; 4]>)> {
    let renderer = Renderer::new()?;
    let colors: Vec<[f32; 4]> = request.palette.iter().copied().map(oklab).collect();
    let format = MTLPixelFormat::RGBA32Float;
    let page = pipeline(
        &renderer.device,
        &renderer.library,
        "powerUpFragment",
        true,
        drawable,
    )?;
    let blur = pipeline(
        &renderer.device,
        &renderer.library,
        "blurFragment",
        true,
        format,
    )?;
    let width = ((request.page[0] * density).ceil() as usize).max(1);
    let height = ((request.page[1] * density).ceil() as usize).max(1);
    let drawn = renderer.texture(width, height, drawable)?;
    let across = renderer.texture(width, height, format)?;
    let done = renderer.texture(width, height, format)?;
    let count = colors.len() as i32;
    let direction = 0i32;
    renderer.pass(&drawn, &page, |e| {
        bytes(e, &direction, 0);
        bytes(e, &count, 1);
        slice(e, &colors, 2);
        bytes(e, &time, 3);
        bytes(e, &request.speed, 4);
        bytes(e, &PAGE_DELAY, 5);
        bytes(e, &PAGE_FADE_START, 6);
        bytes(e, &PAGE_FADE_DURATION, 7);
        bytes(e, &request.origin, 8);
    })?;
    let sigma = PAGE_BLUR_POINTS * density;
    for (source, target, step) in [
        (&drawn, &across, [1.0 / width as f32, 0.0]),
        (&across, &done, [0.0, 1.0 / height as f32]),
    ] {
        renderer.pass(target, &blur, |e| {
            unsafe { e.setFragmentTexture_atIndex(Some(source), 0) };
            bytes(e, &step, 0);
            bytes(e, &sigma, 1);
        })?;
    }
    let mut pixels = vec![[0f32; 4]; width * height];
    let region = MTLRegion {
        origin: MTLOrigin { x: 0, y: 0, z: 0 },
        size: MTLSize {
            width,
            height,
            depth: 1,
        },
    };
    let pointer = NonNull::new(pixels.as_mut_ptr().cast::<std::ffi::c_void>())?;
    unsafe { done.getBytes_bytesPerRow_fromRegion_mipmapLevel(pointer, width * 16, region, 0) };
    Some((width, height, pixels))
}

pub fn play(renderer: &Renderer, request: &PowerUpRequest, clip: &Clip) {
    let colors: Vec<[f32; 4]> = request.palette.iter().copied().map(oklab).collect();
    let halo_colors = halo_colors(&request.palette);
    for index in 0u32.. {
        if !clip.wait_for_room() {
            return;
        }
        let time = shader_time(index);
        let page_live = time < PAGE_SECONDS;
        let halo_live = time <= HALO_SECONDS;
        if !page_live && !halo_live {
            clip.finish(time);
            return;
        }
        let page = page_live
            .then(|| render_page(renderer, request, &colors, time))
            .flatten();
        let halo = halo_live
            .then(|| render_halo(renderer, request, &halo_colors, time))
            .flatten();
        clip.push(PowerUpFrame {
            page,
            halo,
            done: false,
            time,
        });
    }
}
