use crate::{DevicePixels, Pixels, Result, SharedString, Size, size};
use smallvec::SmallVec;

use image::{Delay, Frame};
use std::{
    borrow::Cow,
    fmt,
    hash::Hash,
    sync::atomic::{AtomicUsize, Ordering::SeqCst},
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
    data: SmallVec<[Frame; 1]>,
    half_floats: Option<HalfFloatPixels>,
}

struct HalfFloatPixels {
    size: Size<DevicePixels>,
    bytes: Vec<u8>,
}

fn next_image_id() -> ImageId {
    static NEXT_ID: AtomicUsize = AtomicUsize::new(0);
    ImageId(NEXT_ID.fetch_add(1, SeqCst))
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
        self.count.load(std::sync::atomic::Ordering::Acquire)
    }

    pub(crate) fn push(&self, id: T) {
        let mut entries = self.entries.lock();
        let count = self.count();
        entries[count % DROP_HISTORY] = id;
        self.count
            .store(count.wrapping_add(1), std::sync::atomic::Ordering::Release);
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

impl RenderImage {
    /// Create a new image from the given data.
    pub fn new(data: impl Into<SmallVec<[Frame; 1]>>) -> Self {
        Self {
            id: next_image_id(),
            scale_factor: 1.0,
            data: data.into(),
            half_floats: None,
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
        Ok(Self {
            id: next_image_id(),
            scale_factor: 1.0,
            data: SmallVec::new(),
            half_floats: Some(HalfFloatPixels {
                size: size(DevicePixels(width as i32), DevicePixels(height as i32)),
                bytes: pixels.iter().flat_map(|bits| bits.to_le_bytes()).collect(),
            }),
        })
    }

    #[allow(missing_docs)]
    pub fn is_half_float(&self) -> bool {
        self.half_floats.is_some()
    }

    /// Convert this image into a byte slice.
    pub fn as_bytes(&self, frame_index: usize) -> Option<&[u8]> {
        if let Some(half_floats) = &self.half_floats {
            return (frame_index == 0).then_some(half_floats.bytes.as_slice());
        }
        self.data
            .get(frame_index)
            .map(|frame| frame.buffer().as_raw().as_slice())
    }

    #[allow(missing_docs)]
    pub fn bgra8_bytes(&self, frame_index: usize) -> Option<Cow<'_, [u8]>> {
        let Some(half_floats) = &self.half_floats else {
            return self.as_bytes(frame_index).map(Cow::Borrowed);
        };
        let to_unorm8 = |pair: [u8; 2]| {
            (half_to_f32(u16::from_le_bytes(pair)).clamp(0., 1.) * 255.).round() as u8
        };
        (frame_index == 0).then(|| {
            Cow::Owned(
                half_floats
                    .bytes
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .flat_map(|&[r0, r1, g0, g1, b0, b1, a0, a1]| {
                        [
                            to_unorm8([b0, b1]),
                            to_unorm8([g0, g1]),
                            to_unorm8([r0, r1]),
                            to_unorm8([a0, a1]),
                        ]
                    })
                    .collect(),
            )
        })
    }

    /// Get the size of this image, in pixels.
    pub fn size(&self, frame_index: usize) -> Size<DevicePixels> {
        if let Some(half_floats) = &self.half_floats {
            return if frame_index == 0 {
                half_floats.size
            } else {
                Size::default()
            };
        }
        self.data
            .get(frame_index)
            .map(|frame| {
                let (width, height) = frame.buffer().dimensions();
                size(width.into(), height.into())
            })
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
            .map(|frame| frame.delay())
            .unwrap_or(Delay::from_numer_denom_ms(100, 1))
    }

    /// Get the number of frames for this image.
    pub fn frame_count(&self) -> usize {
        if self.half_floats.is_some() {
            1
        } else {
            self.data.len()
        }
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
