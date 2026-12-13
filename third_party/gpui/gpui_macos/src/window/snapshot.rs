use crate::renderer::{self, Renderer};
use anyhow::{Context as _, Result, bail, ensure};
use gpui::Scene;
use image::{ImageBuffer, Pixel, Rgba32FImage, RgbaImage, imageops};
use objc2::{
    rc::{Retained, autoreleasepool},
    runtime::ProtocolObject,
};
use objc2_foundation::NSError;
use objc2_metal::{
    MTLBlitCommandEncoder, MTLBuffer, MTLCommandBuffer, MTLCommandBufferStatus, MTLCommandEncoder,
    MTLDevice, MTLOrigin, MTLPixelFormat, MTLResourceOptions, MTLSize, MTLStorageMode, MTLTexture,
    MTLTextureDescriptor, MTLTextureUsage,
};
use std::{
    slice, thread,
    time::{Duration, Instant},
};

const GPU_DEADLINE: Duration = Duration::from_secs(2);
const GPU_POLL_INTERVAL: Duration = Duration::from_micros(200);

struct Snapshot {
    width: u32,
    height: u32,
    output_width: u32,
    output_height: u32,
    format: MTLPixelFormat,
    bytes: Vec<u8>,
}

impl Snapshot {
    fn fit<P: Pixel + 'static>(
        &self,
        image: Option<ImageBuffer<P, Vec<P::Subpixel>>>,
    ) -> Result<ImageBuffer<P, Vec<P::Subpixel>>> {
        let image = image.context("creating an image from the snapshot")?;
        if image.dimensions() == (self.output_width, self.output_height) {
            Ok(image)
        } else {
            Ok(imageops::resize(
                &image,
                self.output_width,
                self.output_height,
                imageops::FilterType::Triangle,
            ))
        }
    }

    fn fit_float(&self, image: Option<Rgba32FImage>) -> Result<Rgba32FImage> {
        let image = image.context("creating an image from the snapshot")?;
        if image.dimensions() == (self.output_width, self.output_height) {
            return Ok(image);
        }
        let (low, high) = image
            .as_raw()
            .iter()
            .filter(|value| value.is_finite())
            .fold((0f32, 1f32), |(low, high), &value| {
                (low.min(value), high.max(value))
            });
        if (low, high) == (0., 1.) {
            return self.fit(Some(image));
        }
        let span = high - low;
        let (width, height) = image.dimensions();
        let unit = Rgba32FImage::from_raw(
            width,
            height,
            image
                .into_raw()
                .into_iter()
                .map(|value| (value - low) / span)
                .collect(),
        );
        let fitted = self.fit(unit)?;
        let (width, height) = fitted.dimensions();
        Rgba32FImage::from_raw(
            width,
            height,
            fitted
                .into_raw()
                .into_iter()
                .map(|value| value * span + low)
                .collect(),
        )
        .context("restoring the snapshot's extended range")
    }
}

pub(super) fn render_scene_to_image(
    renderer: &mut Renderer,
    scene: &Scene,
    scale: f32,
) -> Result<RgbaImage> {
    let snapshot = render_snapshot(renderer, scene, scale, Instant::now)?;
    let pixels = renderer::drawable_pixels_to_rgba8(snapshot.format, &snapshot.bytes)?;
    snapshot.fit(RgbaImage::from_raw(snapshot.width, snapshot.height, pixels))
}

pub(super) fn render_scene_to_float_image(
    renderer: &mut Renderer,
    scene: &Scene,
    scale: f32,
) -> Result<Rgba32FImage> {
    let snapshot = render_snapshot(renderer, scene, scale, Instant::now)?;
    let pixels = renderer::drawable_pixels_to_rgba_f32(snapshot.format, &snapshot.bytes)?;
    snapshot.fit_float(Rgba32FImage::from_raw(
        snapshot.width,
        snapshot.height,
        pixels,
    ))
}

fn render_snapshot(
    renderer: &mut Renderer,
    scene: &Scene,
    scale: f32,
    now: impl FnMut() -> Instant,
) -> Result<Snapshot> {
    ensure!(
        scale.is_finite() && scale > 0. && scale <= 1.,
        "render_to_image scale must be in (0, 1], got {scale}"
    );
    let layer = renderer
        .layer()
        .context("render_to_image requires a layer-backed renderer")?;
    let device = layer.device().context("the window's layer has no device")?;
    let format = layer.pixelFormat();
    let drawable_size = layer.drawableSize();
    let width = drawable_size.width.ceil() as usize;
    let height = drawable_size.height.ceil() as usize;
    ensure!(
        width > 0 && height > 0,
        "render_to_image needs a window with a drawable, got {width}x{height}"
    );
    let output_width = ((width as f32 * scale).floor() as u32).max(1);
    let output_height = ((height as f32 * scale).floor() as u32).max(1);
    let mip_level = mip_level_for(scale, width.max(height));

    let (readback, rendered) = autoreleasepool(|_| -> Result<_> {
        let target = new_render_target(&device, width, height, mip_level + 1, format)?;
        let rendered = renderer
            .encode_scene_into(scene, &target)
            .context("the renderer failed to render the snapshot")?;
        let readback = encode_read_back(&device, &rendered, &target, mip_level)?;
        rendered.commit();
        Ok((readback, rendered))
    })?;
    wait_for_gpu(|| rendered.status(), || rendered.error(), now)?;

    Ok(Snapshot {
        width: readback.width as u32,
        height: readback.height as u32,
        output_width,
        output_height,
        format,
        bytes: readback.bytes(),
    })
}

fn mip_level_for(scale: f32, longest_side: usize) -> usize {
    let wanted = (1. / scale).log2().floor().max(0.) as usize;
    wanted.min(longest_side.ilog2() as usize)
}

fn new_render_target(
    device: &ProtocolObject<dyn MTLDevice>,
    width: usize,
    height: usize,
    mip_levels: usize,
    format: MTLPixelFormat,
) -> Result<Retained<ProtocolObject<dyn MTLTexture>>> {
    let descriptor = MTLTextureDescriptor::new();
    unsafe {
        descriptor.setWidth(width);
        descriptor.setHeight(height);
        descriptor.setMipmapLevelCount(mip_levels);
    }
    descriptor.setPixelFormat(format);
    descriptor.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
    descriptor.setStorageMode(MTLStorageMode::Private);
    device
        .newTextureWithDescriptor(&descriptor)
        .context("allocating the snapshot target")
}

fn wait_for_gpu(
    status: impl Fn() -> MTLCommandBufferStatus,
    error: impl FnOnce() -> Option<Retained<NSError>>,
    mut now: impl FnMut() -> Instant,
) -> Result<()> {
    let deadline = now() + GPU_DEADLINE;
    loop {
        match status() {
            MTLCommandBufferStatus::Completed => return Ok(()),
            MTLCommandBufferStatus::Error => {
                bail!("the GPU failed to render the snapshot: {:?}", error())
            }
            _ if now() >= deadline => {
                bail!("timed out waiting for the GPU to finish the snapshot")
            }
            _ => thread::sleep(GPU_POLL_INTERVAL),
        }
    }
}

struct Readback {
    buffer: Retained<ProtocolObject<dyn MTLBuffer>>,
    width: usize,
    height: usize,
    byte_count: usize,
}

impl Readback {
    fn bytes(&self) -> Vec<u8> {
        unsafe {
            slice::from_raw_parts(
                self.buffer.contents().as_ptr().cast::<u8>(),
                self.byte_count,
            )
        }
        .to_vec()
    }
}

fn encode_read_back(
    device: &ProtocolObject<dyn MTLDevice>,
    command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
    target: &ProtocolObject<dyn MTLTexture>,
    mip_level: usize,
) -> Result<Readback> {
    let width = (target.width() >> mip_level).max(1);
    let height = (target.height() >> mip_level).max(1);
    let bytes_per_row = width * renderer::drawable_bytes_per_pixel(target.pixelFormat())?;
    let byte_count = bytes_per_row * height;
    let buffer = device
        .newBufferWithLength_options(byte_count, MTLResourceOptions::StorageModeShared)
        .context("allocating the snapshot readback buffer")?;
    let blit = command_buffer
        .blitCommandEncoder()
        .context("creating the snapshot blit encoder")?;
    if mip_level > 0 {
        blit.generateMipmapsForTexture(target);
    }
    unsafe {
        blit.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toBuffer_destinationOffset_destinationBytesPerRow_destinationBytesPerImage(
            target,
            0,
            mip_level,
            MTLOrigin { x: 0, y: 0, z: 0 },
            MTLSize {
                width,
                height,
                depth: 1,
            },
            &buffer,
            0,
            bytes_per_row,
            byte_count,
        );
    }
    blit.endEncoding();
    Ok(Readback {
        buffer,
        width,
        height,
        byte_count,
    })
}

#[cfg(test)]
mod tests {
    use super::{mip_level_for, render_scene_to_float_image, render_scene_to_image, wait_for_gpu};
    use crate::renderer;
    use gpui::{
        Bounds, ContentMask, DevicePixels, PaintSurface, Quad, ScaledPixels, Scene, point, px, size,
    };
    use objc2_core_foundation::CFRetained;
    use objc2_core_video::{CVPixelBufferCreate, kCVPixelFormatType_32BGRA, kCVReturnSuccess};
    use std::ptr::{self, NonNull};
    use std::time::Instant;

    fn bounds(width: f32, height: f32) -> Bounds<ScaledPixels> {
        Bounds::new(point(px(0.), px(0.)), size(px(width), px(height))).scale(1.)
    }

    fn renderer_for(width: i32, height: i32) -> renderer::Renderer {
        deep_renderer_for(width, height, false)
    }

    fn deep_renderer_for(width: i32, height: i32, deep_color: bool) -> renderer::Renderer {
        let mut renderer = renderer::new_renderer(Default::default(), false, false, deep_color)
            .expect("a Metal renderer");
        renderer.update_drawable_size(size(DevicePixels(width), DevicePixels(height)));
        renderer
    }

    #[test]
    fn renders_a_scene_into_an_image() {
        let mut renderer = renderer_for(64, 64);
        let mut scene = Scene::default();
        scene.insert_primitive(Quad {
            bounds: bounds(64., 64.),
            content_mask: ContentMask {
                bounds: bounds(64., 64.),
            },
            background: gpui::red().into(),
            ..Default::default()
        });
        scene.finish();
        let image = render_scene_to_image(&mut renderer, &scene, 1.).expect("a snapshot");
        assert_eq!(image.dimensions(), (64, 64));
        assert_eq!(image.get_pixel(32, 32).0, [255, 0, 0, 255]);
    }

    fn grey_steps(width: f32, height: f32, levels: &[f32]) -> Scene {
        let step = width / levels.len() as f32;
        let mut scene = Scene::default();
        for (index, level) in levels.iter().enumerate() {
            let bounds = Bounds::new(
                point(px(index as f32 * step), px(0.)),
                size(px(step), px(height)),
            )
            .scale(1.);
            scene.insert_primitive(Quad {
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

    const FINE_STEPS: [f32; 8] = [0.3, 0.3005, 0.301, 0.3015, 0.302, 0.3025, 0.303, 0.3035];

    #[test]
    fn a_deep_color_window_snapshots_its_drawable_in_float() {
        let mut renderer = deep_renderer_for(64, 8, true);
        let scene = grey_steps(64., 8., &FINE_STEPS);
        let image = render_scene_to_float_image(&mut renderer, &scene, 1.).expect("a snapshot");
        assert_eq!(image.dimensions(), (64, 8));
        let greens: Vec<f32> = (0..FINE_STEPS.len() as u32)
            .map(|index| image.get_pixel(index * 8 + 4, 4).0[1])
            .collect();
        assert!(
            greens.windows(2).all(|pair| pair[0] < pair[1]),
            "every step finer than 8 bits reads apart: {greens:?}"
        );
        for (index, level) in FINE_STEPS.iter().enumerate() {
            let [red, green, blue, alpha] = image.get_pixel(index as u32 * 8 + 4, 4).0;
            for channel in [red, green, blue] {
                assert!(
                    (channel - level).abs() < 0.00025,
                    "step {index}: {channel} for {level}"
                );
            }
            assert_eq!(alpha, 1.);
        }
        let half = render_scene_to_float_image(&mut renderer, &scene, 0.5).expect("a snapshot");
        assert_eq!(half.dimensions(), (32, 4));
        let [_, green, _, _] = half.get_pixel(6, 2).0;
        assert!((green - FINE_STEPS[1]).abs() < 0.00025, "{green}");
        let eight_bit = render_scene_to_image(&mut renderer, &scene, 1.).expect("a snapshot");
        for (index, green) in greens.iter().enumerate() {
            let level = (green * 255.).round() as u8;
            assert_eq!(
                eight_bit.get_pixel(index as u32 * 8 + 4, 4).0,
                [level, level, level, 255]
            );
        }
    }

    #[test]
    fn a_standard_window_snapshots_in_float_at_eight_bits() {
        let mut renderer = renderer_for(64, 8);
        let scene = grey_steps(64., 8., &FINE_STEPS);
        let image = render_scene_to_float_image(&mut renderer, &scene, 1.).expect("a snapshot");
        for index in 0..FINE_STEPS.len() as u32 {
            let [_, green, _, _] = image.get_pixel(index * 8 + 4, 4).0;
            let level = green * 255.;
            assert!(
                (level - level.round()).abs() < 1e-3,
                "{green} is an 8-bit level"
            );
        }
    }

    #[test]
    fn a_scene_the_renderer_fails_to_draw_is_an_error() {
        let mut renderer = renderer_for(64, 64);
        let mut buffer = ptr::null_mut();
        let status = unsafe {
            CVPixelBufferCreate(
                None,
                16,
                16,
                kCVPixelFormatType_32BGRA,
                None,
                NonNull::from(&mut buffer),
            )
        };
        assert_eq!(status, kCVReturnSuccess);
        let image_buffer =
            unsafe { CFRetained::from_raw(NonNull::new(buffer).expect("a pixel buffer")) };
        let mut scene = Scene::default();
        scene.insert_primitive(PaintSurface {
            order: 0,
            bounds: bounds(16., 16.),
            content_mask: ContentMask {
                bounds: bounds(64., 64.),
            },
            image_buffer,
        });
        scene.finish();
        assert!(
            render_scene_to_image(&mut renderer, &scene, 1.).is_err(),
            "a surface in a pixel format the renderer rejects fails the snapshot"
        );
    }

    #[test]
    fn a_snapshot_waits_for_its_render_and_fails_when_the_gpu_does() {
        use objc2_metal::MTLCommandBufferStatus;
        use std::cell::Cell;
        let polls = Cell::new(0);
        let finishing = || {
            polls.set(polls.get() + 1);
            if polls.get() < 3 {
                MTLCommandBufferStatus::Scheduled
            } else {
                MTLCommandBufferStatus::Completed
            }
        };
        assert!(wait_for_gpu(finishing, || None, Instant::now).is_ok());
        assert_eq!(polls.get(), 3);
        assert!(
            wait_for_gpu(|| MTLCommandBufferStatus::Error, || None, Instant::now).is_err(),
            "a render the GPU failed is not a snapshot"
        );
        assert!(
            wait_for_gpu(
                || MTLCommandBufferStatus::Committed,
                || None,
                deadline_clock()
            )
            .is_err()
        );
    }

    fn deadline_clock() -> impl FnMut() -> Instant {
        let start = Instant::now();
        let mut times = [start, start + super::GPU_DEADLINE].into_iter();
        move || times.next().expect("no polling past the snapshot deadline")
    }

    #[test]
    fn a_snapshot_gives_up_on_a_stalled_gpu_at_its_deadline() {
        let mut renderer = renderer_for(16, 16);
        let mut scene = Scene::default();
        scene.insert_primitive(Quad {
            bounds: bounds(16., 16.),
            content_mask: ContentMask {
                bounds: bounds(16., 16.),
            },
            background: gpui::red().into(),
            ..Default::default()
        });
        scene.finish();
        let stall = renderer.stall_gpu_queue().expect("a stalled queue");
        let result = super::render_snapshot(&mut renderer, &scene, 1., deadline_clock());
        drop(stall);
        let recovered = renderer
            .render_scene_to_image(&scene, size(DevicePixels(16), DevicePixels(16)))
            .expect("the released queue finishes the timed-out frame and the offscreen render");
        assert_eq!(recovered.get_pixel(8, 8).0, [255, 0, 0, 255]);
        let error = result
            .err()
            .expect("a stalled GPU cannot return a snapshot");
        assert_eq!(
            error.to_string(),
            "timed out waiting for the GPU to finish the snapshot"
        );
    }

    #[test]
    fn a_fractional_float_snapshot_keeps_extended_values() {
        let snapshot = super::Snapshot {
            width: 4,
            height: 4,
            output_width: 3,
            output_height: 3,
            format: objc2_metal::MTLPixelFormat::RGBA16Float,
            bytes: Vec::new(),
        };
        let pixel = image::Rgba([1.25f32, -0.25, 0.5, 1.0]);
        let image = image::Rgba32FImage::from_pixel(4, 4, pixel);
        let fitted = snapshot.fit_float(Some(image)).expect("a fitted image");
        assert_eq!(fitted.dimensions(), (3, 3));
        let [red, green, blue, alpha] = fitted.get_pixel(1, 1).0;
        assert!(
            (red - 1.25).abs() < 1e-5
                && (green + 0.25).abs() < 1e-5
                && (blue - 0.5).abs() < 1e-5
                && (alpha - 1.).abs() < 1e-5,
            "resizing {:?} to 3x3 gave {:?}",
            pixel.0,
            [red, green, blue, alpha]
        );
    }

    #[test]
    fn an_unscaled_float_snapshot_keeps_its_pixels_with_mixed_range() {
        let snapshot = super::Snapshot {
            width: 4,
            height: 4,
            output_width: 4,
            output_height: 4,
            format: objc2_metal::MTLPixelFormat::RGBA16Float,
            bytes: Vec::new(),
        };
        let pixel = image::Rgba([-65504f32, 0.000_05, 2., 0.255_126_95]);
        let image = image::Rgba32FImage::from_pixel(4, 4, pixel);
        let fitted = snapshot.fit_float(Some(image)).expect("a fitted image");
        assert_eq!(*fitted.get_pixel(1, 1), pixel);
    }

    #[test]
    fn picks_the_smallest_mip_level_at_least_as_large_as_the_scale() {
        assert_eq!(mip_level_for(1., 1600), 0);
        assert_eq!(mip_level_for(0.75, 1600), 0);
        assert_eq!(mip_level_for(0.5, 1600), 1);
        assert_eq!(mip_level_for(0.3, 1600), 1);
        assert_eq!(mip_level_for(0.25, 1600), 2);
        assert_eq!(mip_level_for(0.001, 4), 2);
        assert_eq!(mip_level_for(0.5, 1), 0);
    }
}
