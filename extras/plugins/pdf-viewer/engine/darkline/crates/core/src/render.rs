//! Render requests, bitmaps and cancellation.

use crate::geom::{PixelRect, Size, Transform};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// What to rasterise: a region of one page at a scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderRequest {
    pub page: usize,
    /// Device pixels per page-space point (zoom × display scale; 1.0 is 72 dpi).
    pub scale: f32,
    /// The pixels to produce, in the page's pixel grid at `scale`. `None` renders the whole page.
    pub region: Option<PixelRect>,
    /// Draw annotation appearances (form fields, stamps). On by default.
    pub annotations: bool,
    /// Draw the annotations a viewer shows at one size at any zoom: notes (`/Text`) and their
    /// pop-ups. On by default (printing, export); off where the app draws its own markers for
    /// them, on screen (`tiles`).
    pub no_zoom: bool,
    /// Rasteriser threads inside this one render (0: the calling thread only). Worth it for a
    /// whole heavy page; tiles already render in parallel with each other.
    pub threads: u16,
    /// Draw a region from the page's cached display list (interpreted once per page and scale)
    /// instead of interpreting the page again. On by default; whole pages always draw directly.
    pub display_list: bool,
    /// While another thread records this scale's display list, return a placeholder from a
    /// recorded scale (`Bitmap::provisional`) instead of waiting. Off by default.
    pub provisional_ok: bool,
    /// The paper: straight-alpha sRGB the page is drawn onto. Opaque white by default; with
    /// alpha below 255 the bitmap carries that alpha where nothing is drawn.
    pub background: [u8; 4],
    /// An annotation left out, by its place in the page's `/Annots` (`PageAnnot::index`): one an
    /// editor draws itself while it's moved or typed in. Drawn directly, not from a display list.
    pub hidden_annot: Option<usize>,
}

impl RenderRequest {
    pub fn page(page: usize, scale: f32) -> Self {
        Self { page, scale, region: None, annotations: true, no_zoom: true, threads: 0, display_list: true, provisional_ok: false, background: [255, 255, 255, 255], hidden_annot: None }
    }
    pub fn threads(mut self, threads: u16) -> Self {
        self.threads = threads;
        self
    }
    pub fn region(mut self, region: PixelRect) -> Self {
        self.region = Some(region);
        self
    }
    /// The whole page's pixel size at `scale`.
    pub fn full_pixels(page_size: Size, scale: f32) -> (u32, u32) {
        ((page_size.w * scale).ceil().max(1.0) as u32, (page_size.h * scale).ceil().max(1.0) as u32)
    }
    /// Whether one render can draw `w` x `h` pixels: 2^28 at most, 16384 x 16384 or 1 GiB of RGBA
    /// (each side within `u16` let a page ask for 17 GB; the fidelity sweep's largest whole page is
    /// 80 million), and 65532 a side, past which vello's tile grid, in fours, overflows `u16`. Tiles
    /// are far smaller.
    pub fn fits(w: u32, h: u32) -> bool {
        w <= u16::MAX as u32 - 3 && h <= u16::MAX as u32 - 3 && u64::from(w) * u64::from(h) <= 1 << 28
    }
    /// The largest scale up to `scale` at which the whole page fits one render ([`Self::fits`]):
    /// a page printed too large for one is drawn less sharp, not left blank.
    pub fn fitting_scale(page_size: Size, scale: f32) -> f32 {
        let area = f64::from(page_size.w.max(1.0)) * f64::from(page_size.h.max(1.0));
        let side = f64::from(page_size.w.max(page_size.h).max(1.0));
        let mut s = f64::from(scale).min(((1u64 << 28) as f64 / area).sqrt()).min(f64::from(u16::MAX - 3) / side) as f32;
        while s > 0.0 && !{
            let (w, h) = Self::full_pixels(page_size, s);
            Self::fits(w, h)
        } {
            s *= 0.999;
        }
        s
    }
    /// The region this request covers, clamped to the page.
    pub fn resolved_region(&self, page_size: Size) -> PixelRect {
        let (fw, fh) = Self::full_pixels(page_size, self.scale);
        match self.region {
            None => PixelRect::new(0, 0, fw, fh),
            Some(r) => {
                let x = r.x.min(fw);
                let y = r.y.min(fh);
                PixelRect::new(x, y, r.w.min(fw - x), r.h.min(fh - y))
            }
        }
    }
}

/// An RGBA8 image: straight alpha, sRGB, rows top first, `width * height * 4` bytes.
/// Pages render onto the request's background (opaque white unless asked otherwise).
#[derive(Clone)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
    /// Maps page space to this bitmap's pixels (for OCR: pixel quads back to page space with
    /// the inverse).
    pub page_to_pixel: Transform,
    /// Drawing stopped at the render's budget (a hostile or absurdly heavy page): the bitmap
    /// shows what was drawn until then.
    pub truncated: bool,
    /// Drawn from the page's display list at another scale while its list at this scale is
    /// still being recorded: sharp paths, resampled images. Asking again gives the exact tile.
    pub provisional: bool,
}

impl std::fmt::Debug for Bitmap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Bitmap({}x{})", self.width, self.height)
    }
}

impl Bitmap {
    pub fn byte_len(&self) -> usize {
        self.data.len()
    }
}

/// A flag a caller sets to stop work it no longer needs. Clone it freely.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}
