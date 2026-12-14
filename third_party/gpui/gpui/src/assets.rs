use crate::{DevicePixels, Pixels, Result, SharedString, Size, size};
use smallvec::SmallVec;

use image::{Delay, Frame};
use parking_lot::Mutex;
use std::{
    borrow::Cow,
    cell::RefCell,
    fmt,
    hash::Hash,
    sync::{
        Arc, OnceLock, Weak,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

/// A source of assets for this app to use.
pub trait AssetSource: 'static + Send + Sync {
    /// Load the given asset from the source path.
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>>;

    /// List the assets at the given path.
    fn list(&self, path: &str) -> Result<Vec<SharedString>>;
}

impl AssetSource for () {
    fn load(&self, _path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(None)
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(vec![])
    }
}

/// A unique identifier for the image cache
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct ImageId(pub usize);

#[derive(PartialEq, Eq, Hash, Clone)]
#[expect(missing_docs)]
pub struct RenderImageParams {
    pub image_id: ImageId,
    pub frame_index: usize,
    pub half_float: bool,
}

/// A cached and processed image, in BGRA format
pub struct RenderImage {
    /// The ID associated with this image
    pub id: ImageId,
    /// The scale factor of this image on render.
    pub(crate) scale_factor: f32,
    data: SmallVec<[ImageFrame; 1]>,
    half_float: bool,
}

struct FrameBacking {
    backing: Mutex<Backing>,
    cpu_released: AtomicBool,
}

struct ImageFrame {
    size: Size<DevicePixels>,
    delay: Delay,
    backing: Arc<FrameBacking>,
    borrowed: OnceLock<Vec<u8>>,
}

#[allow(missing_docs)]
pub type ImageReadback = Box<dyn Fn() -> Vec<u8> + Send>;

#[allow(missing_docs)]
pub struct ImageEviction(Weak<FrameBacking>);

impl ImageEviction {
    #[allow(missing_docs)]
    pub fn restore_pixels(self) {
        if let Some(frame) = self.0.upgrade() {
            let mut backing = frame.backing.lock();
            if let Backing::Gpu(readback) = &*backing {
                *backing = Backing::Cpu(readback());
                frame.cpu_released.store(false, Ordering::Release);
            }
        }
    }
}

enum Backing {
    Cpu(Vec<u8>),
    Gpu(ImageReadback),
    Borrowed,
}

impl ImageFrame {
    #[inline]
    fn new(size: Size<DevicePixels>, delay: Delay, bytes: Vec<u8>) -> Self {
        Self {
            size,
            delay,
            backing: Arc::new(FrameBacking {
                backing: Mutex::new(Backing::Cpu(bytes)),
                cpu_released: AtomicBool::new(false),
            }),
            borrowed: OnceLock::new(),
        }
    }

    fn bytes(&self) -> &[u8] {
        self.borrowed.get_or_init(|| {
            let mut backing = self.backing.backing.lock();
            let bytes = match &mut *backing {
                Backing::Cpu(bytes) => std::mem::take(bytes),
                Backing::Gpu(readback) => readback(),
                Backing::Borrowed => unreachable!(),
            };
            *backing = Backing::Borrowed;
            self.backing.cpu_released.store(false, Ordering::Release);
            bytes
        })
    }
}

thread_local! {
    static UPLOADING_IMAGE: RefCell<Option<Arc<RenderImage>>> = const { RefCell::new(None) };
}

#[cfg(target_vendor = "apple")]
struct ImageUploadScope(Option<Arc<RenderImage>>);

#[cfg(target_vendor = "apple")]
impl Drop for ImageUploadScope {
    fn drop(&mut self) {
        UPLOADING_IMAGE.replace(self.0.take());
    }
}

fn next_image_id() -> ImageId {
    static NEXT_ID: AtomicUsize = AtomicUsize::new(0);
    ImageId(NEXT_ID.fetch_add(1, Ordering::Relaxed))
}

fn half_to_unorm8(bits: u16) -> u8 {
    if !(0x0400..=0x7c00).contains(&bits) {
        return 0;
    }
    if bits >= 0x3c00 {
        return 255;
    }
    let value = f32::from_bits((u32::from(bits) << 13) + ((127 - 15) << 23));
    (value * 255.).round() as u8
}

const DROP_HISTORY: usize = 4096;

pub(crate) struct ImageDrops<T> {
    count: AtomicUsize,
    entries: parking_lot::Mutex<[T; DROP_HISTORY]>,
}

impl<T: Copy> ImageDrops<T> {
    const fn new(empty: T) -> Self {
        Self {
            count: AtomicUsize::new(0),
            entries: parking_lot::Mutex::new([empty; DROP_HISTORY]),
        }
    }

    pub(crate) fn count(&self) -> usize {
        self.count.load(Ordering::Acquire)
    }

    pub(crate) fn push(&self, id: T) {
        let mut entries = self.entries.lock();
        let count = self.count();
        entries[count % DROP_HISTORY] = id;
        self.count.store(count.wrapping_add(1), Ordering::Release);
    }

    pub(crate) fn since(&self, cursor: &mut usize) -> Option<SmallVec<[T; 16]>> {
        if *cursor == self.count() {
            return Some(SmallVec::new());
        }
        let entries = self.entries.lock();
        let count = self.count();
        let start = std::mem::replace(cursor, count);
        let len = count.wrapping_sub(start);
        (len <= DROP_HISTORY).then(|| {
            (0..len)
                .map(|i| entries[start.wrapping_add(i) % DROP_HISTORY])
                .collect()
        })
    }
}

pub(crate) static IMAGE_DROPS: ImageDrops<u64> = ImageDrops::new(0);
pub(crate) static RENDER_IMAGE_DROPS: ImageDrops<ImageId> = ImageDrops::new(ImageId(0));

impl Drop for RenderImage {
    fn drop(&mut self) {
        RENDER_IMAGE_DROPS.push(self.id);
    }
}

impl PartialEq for RenderImage {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for RenderImage {}

impl crate::Background {
    #[allow(missing_docs)]
    #[inline(always)]
    pub fn gpu_data(
        &self,
    ) -> (
        u32,
        crate::ColorSpace,
        crate::Hsla,
        f32,
        [crate::LinearColorStop; 2],
    ) {
        (
            self.tag as u32,
            self.color_space,
            self.solid,
            self.gradient_angle_or_pattern_height,
            self.colors,
        )
    }
}

impl crate::PaintedPath {
    #[allow(missing_docs)]
    pub fn gpu_data(&self) -> (&crate::PathPaint, &[crate::PathCurve], &[crate::PathTile]) {
        (&self.paint, self.tiles.curves(), self.tiles.tiles())
    }
}

impl RenderImage {
    #[allow(missing_docs)]
    pub fn new(data: impl Into<SmallVec<[Frame; 1]>>) -> Self {
        let mut frames = data.into();
        let data = if frames.len() == 1 {
            let frame = frames.pop().unwrap();
            let (width, height) = frame.buffer().dimensions();
            smallvec::smallvec![ImageFrame::new(
                size(width.into(), height.into()),
                frame.delay(),
                frame.into_buffer().into_raw(),
            )]
        } else {
            frames
                .into_iter()
                .map(|frame| {
                    let (width, height) = frame.buffer().dimensions();
                    ImageFrame::new(
                        size(width.into(), height.into()),
                        frame.delay(),
                        frame.into_buffer().into_raw(),
                    )
                })
                .collect()
        };
        Self {
            id: next_image_id(),
            scale_factor: 1.0,
            data,
            half_float: false,
        }
    }

    #[allow(missing_docs)]
    pub fn from_rgba_half_floats(width: u32, height: u32, pixels: &[u16]) -> Result<Self> {
        anyhow::ensure!(
            width > 0
                && height > 0
                && i32::try_from(width).is_ok()
                && i32::try_from(height).is_ok()
                && pixels.len() == width as usize * height as usize * 4,
            "a {width}x{height} half-float image needs {} channels, got {}",
            width as usize * height as usize * 4,
            pixels.len()
        );
        #[cfg(target_endian = "little")]
        let bytes = {
            let byte_len = pixels.len() * 2;
            let mut bytes = Vec::with_capacity(byte_len);
            let src = unsafe { std::slice::from_raw_parts(pixels.as_ptr().cast::<u8>(), byte_len) };
            bytes.extend_from_slice(src);
            bytes
        };
        #[cfg(not(target_endian = "little"))]
        let bytes = pixels
            .iter()
            .map(|bits| bits.to_le_bytes())
            .collect::<Vec<_>>()
            .into_flattened();
        Ok(Self {
            id: next_image_id(),
            scale_factor: 1.0,
            data: smallvec::smallvec![ImageFrame::new(
                size(DevicePixels(width as i32), DevicePixels(height as i32)),
                Delay::from_numer_denom_ms(100, 1),
                bytes,
            )],
            half_float: true,
        })
    }

    #[allow(missing_docs)]
    pub fn is_half_float(&self) -> bool {
        self.half_float
    }

    #[allow(missing_docs)]
    pub fn with_gpu_upload<T>(self: Arc<Self>, paint: impl FnOnce(Arc<Self>) -> T) -> T {
        #[cfg(target_vendor = "apple")]
        let _scope = ImageUploadScope(UPLOADING_IMAGE.replace(Some(self.clone())));
        paint(self)
    }

    #[allow(missing_docs)]
    pub fn uploading(params: &RenderImageParams) -> Option<Arc<Self>> {
        UPLOADING_IMAGE.with_borrow(|image| {
            image
                .as_ref()
                .filter(|image| {
                    image.id == params.image_id && image.half_float == params.half_float
                })
                .cloned()
        })
    }

    #[allow(missing_docs)]
    pub fn release_cpu_pixels_after_upload<T>(
        &self,
        index: usize,
        upload: impl FnOnce(&[u8]) -> Result<(T, ImageReadback)>,
    ) -> Result<(T, Option<ImageEviction>)> {
        let frame = self
            .data
            .get(index)
            .ok_or_else(|| anyhow::anyhow!("invalid image frame {index}"))?;
        let mut backing = frame.backing.backing.lock();
        match &*backing {
            Backing::Cpu(bytes) => {
                let (result, readback) = upload(bytes)?;
                let stride = if self.half_float { 8 } else { 4 };
                let exact = bytes.len()
                    == frame.size.width.0 as usize * frame.size.height.0 as usize * stride;
                if exact {
                    *backing = Backing::Gpu(readback);
                    frame.backing.cpu_released.store(true, Ordering::Release);
                }
                Ok((
                    result,
                    exact.then(|| ImageEviction(Arc::downgrade(&frame.backing))),
                ))
            }
            Backing::Gpu(readback) => {
                let bytes = readback();
                drop(backing);
                upload(&bytes).map(|(result, _)| (result, None))
            }
            Backing::Borrowed => {
                drop(backing);
                upload(frame.bytes()).map(|(result, _)| (result, None))
            }
        }
    }

    #[allow(missing_docs)]
    pub fn has_cpu_pixels(&self, index: usize) -> bool {
        self.data
            .get(index)
            .is_some_and(|frame| !frame.backing.cpu_released.load(Ordering::Acquire))
    }

    #[allow(missing_docs)]
    pub fn as_bytes(&self, frame_index: usize) -> Option<&[u8]> {
        self.data.get(frame_index).map(ImageFrame::bytes)
    }

    #[allow(missing_docs)]
    pub fn bgra8_bytes(&self, frame_index: usize) -> Option<Cow<'_, [u8]>> {
        if !self.half_float {
            return self.as_bytes(frame_index).map(Cow::Borrowed);
        };
        let to_unorm8 = |pair| half_to_unorm8(u16::from_le_bytes(pair));
        (frame_index == 0).then(|| {
            Cow::Owned(
                self.data[0]
                    .bytes()
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|&[r0, r1, g0, g1, b0, b1, a0, a1]| {
                        [
                            to_unorm8([b0, b1]),
                            to_unorm8([g0, g1]),
                            to_unorm8([r0, r1]),
                            to_unorm8([a0, a1]),
                        ]
                    })
                    .collect::<Vec<_>>()
                    .into_flattened(),
            )
        })
    }

    /// Get the size of this image, in pixels.
    pub fn size(&self, frame_index: usize) -> Size<DevicePixels> {
        self.data
            .get(frame_index)
            .map(|frame| frame.size)
            .unwrap_or_default()
    }

    /// Get the size of this image, in pixels for display, adjusted for the scale factor.
    pub(crate) fn render_size(&self, frame_index: usize) -> Size<Pixels> {
        self.size(frame_index)
            .map(|v| (v.0 as f32 / self.scale_factor).into())
    }

    /// Get the delay of this frame from the previous
    pub fn delay(&self, frame_index: usize) -> Delay {
        self.data
            .get(frame_index)
            .map(|frame| frame.delay)
            .unwrap_or(Delay::from_numer_denom_ms(100, 1))
    }

    /// Get the number of frames for this image.
    pub fn frame_count(&self) -> usize {
        self.data.len()
    }
}

impl fmt::Debug for RenderImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImageData")
            .field("id", &self.id)
            .field("size", &self.size(0))
            .field("half_float", &self.is_half_float())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smallvec::SmallVec;
    use std::sync::atomic::Ordering::SeqCst;

    #[test]
    fn an_exposed_slice_survives_upload_and_failed_uploads_keep_the_source() {
        let image = RenderImage::new(vec![Frame::new(image::RgbaImage::from_pixel(
            4,
            2,
            image::Rgba([1, 2, 3, 4]),
        ))]);
        let failed =
            image.release_cpu_pixels_after_upload::<()>(0, |_| anyhow::bail!("upload failed"));
        assert!(failed.is_err());
        assert!(image.has_cpu_pixels(0));
        let before = image.as_bytes(0).unwrap();
        image
            .release_cpu_pixels_after_upload(0, |pixels| {
                assert_eq!(pixels, before);
                Ok((
                    (),
                    Box::new(|| panic!("a borrowed image cannot discard its source")),
                ))
            })
            .unwrap();
        assert_eq!(before.as_ptr(), image.as_bytes(0).unwrap().as_ptr());
        assert!(image.has_cpu_pixels(0));
    }

    #[test]
    fn metadata_and_concurrent_reads_survive_a_single_frame_upload() {
        let delay = Delay::from_numer_denom_ms(17, 1);
        let frame = Frame::from_parts(
            image::RgbaImage::from_pixel(3, 2, image::Rgba([4, 3, 2, 1])),
            0,
            0,
            delay,
        );
        let image = RenderImage::new(vec![frame.clone(), frame]);
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = reads.clone();
        image
            .release_cpu_pixels_after_upload(1, |bytes| {
                assert_eq!(bytes, [4, 3, 2, 1].repeat(6));
                Ok((
                    (),
                    Box::new(move || {
                        count.fetch_add(1, SeqCst);
                        [4, 3, 2, 1].repeat(6)
                    }),
                ))
            })
            .unwrap();
        assert_eq!(image.frame_count(), 2);
        assert_eq!(image.delay(1), delay);
        assert_eq!(image.size(1), size(DevicePixels(3), DevicePixels(2)));
        assert!(image.has_cpu_pixels(0));
        assert!(!image.has_cpu_pixels(1));
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    assert_eq!(image.as_bytes(1).unwrap(), [4, 3, 2, 1].repeat(6));
                });
            }
        });
        assert_eq!(reads.load(SeqCst), 1);
        assert!(image.has_cpu_pixels(1));
    }

    #[test]
    fn empty_render_image_does_not_panic() {
        let image = RenderImage::new(SmallVec::new());
        assert_eq!(image.frame_count(), 0);
        assert_eq!(image.size(0), Size::default());
        assert_eq!(image.as_bytes(0), None);
        assert_eq!(image.render_size(0), Size::default());
        assert_eq!(image.delay(0), Delay::from_numer_denom_ms(100, 1));
        let _ = format!("{image:?}");
    }

    #[test]
    fn half_float_fallback_matches_every_channel_value() {
        for bits in 0..=u16::MAX {
            let exponent = i32::from((bits >> 10) & 0x1f);
            let fraction = f32::from(bits & 0x3ff);
            let value = match exponent {
                0 => fraction * 2f32.powi(-24),
                31 if fraction == 0. => f32::INFINITY,
                31 => f32::NAN,
                _ => (1. + fraction / 1024.) * 2f32.powi(exponent - 15),
            };
            let value = if bits & 0x8000 == 0 { value } else { -value };
            assert_eq!(
                half_to_unorm8(bits),
                (value.clamp(0., 1.) * 255.).round() as u8
            );
        }
    }

    #[test]
    fn a_half_float_image_keeps_its_channels_and_reads_as_bgra8() {
        let pixels = [
            0x3c00u16, 0x3800, 0x0000, 0x3c00, 0x2e66, 0x0000, 0x3c00, 0x2c00,
        ];
        let image = RenderImage::from_rgba_half_floats(2, 1, &pixels).expect("an image");
        assert!(image.is_half_float());
        assert_eq!(image.frame_count(), 1);
        assert_eq!(image.size(0), size(DevicePixels(2), DevicePixels(1)));
        assert_eq!(image.size(1), Size::default());
        let bytes = image.as_bytes(0).expect("the half floats");
        assert_eq!(bytes.len(), 16);
        assert_eq!(&bytes[..4], &[0x00, 0x3c, 0x00, 0x38]);
        assert_eq!(image.as_bytes(1), None);
        assert_eq!(
            image.bgra8_bytes(0).expect("8-bit pixels").as_ref(),
            &[0, 128, 255, 255, 255, 0, 25, 16]
        );
        assert!(RenderImage::from_rgba_half_floats(2, 2, &pixels).is_err());
        assert!(RenderImage::from_rgba_half_floats(0, 1, &[]).is_err());
    }

    #[test]
    fn eviction_restores_cpu_pixel_tracking_flag() {
        let image = RenderImage::new(vec![Frame::new(image::RgbaImage::from_pixel(
            2,
            2,
            image::Rgba([9, 8, 7, 6]),
        ))]);
        assert!(image.has_cpu_pixels(0));
        let (_, eviction) = image
            .release_cpu_pixels_after_upload(0, |bytes| {
                let copy = bytes.to_vec();
                Ok(((), Box::new(move || copy.clone())))
            })
            .unwrap();
        assert!(!image.has_cpu_pixels(0));
        eviction.expect("eviction handle").restore_pixels();
        assert!(image.has_cpu_pixels(0));
        assert_eq!(image.as_bytes(0).unwrap(), [9, 8, 7, 6].repeat(4));
        assert!(image.has_cpu_pixels(0));
    }
}

#[test]
fn retired_image_history_is_independent_per_app_and_reports_overflow() {
    let drops = ImageDrops::new(0);
    let (mut a, mut b) = (0, 0);
    drops.push(42);
    assert_eq!(&drops.since(&mut a).unwrap()[..], &[42]);
    assert!(drops.since(&mut a).unwrap().is_empty());
    assert_eq!(&drops.since(&mut b).unwrap()[..], &[42]);
    for id in 0..=DROP_HISTORY {
        drops.push(id);
    }
    assert!(drops.since(&mut a).is_none());
    drops.push(7);
    assert_eq!(&drops.since(&mut a).unwrap()[..], &[7]);
}
