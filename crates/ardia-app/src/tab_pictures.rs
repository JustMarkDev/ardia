mod capture;

use std::collections::HashMap;
use std::sync::Arc;

use ardia_state::{BrowserState, TabId};
use ardia_ui::host_data::HostTopics;
use base64::Engine as _;
use gpui::RenderImage;
use serde_json::{Value, json};

use crate::coordinator::AppCoordinator;

pub const KEEP: usize = 40;
pub const DECODED_KEEP: usize =
    ardia_ui::sidebar::tab_switcher::MAX_ASKED_CARDS * ardia_state::splits::MAX_SPLIT_PANES;
pub const PICTURE_SCALE: f64 = 0.25;
pub const PICTURE_QUALITY: u8 = 70;
pub const PICTURE_MAX_WIDTH: u32 = 480;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PictureFit {
    Shrink,
    Cap,
}

pub struct DecodeJob {
    pub tab: TabId,
    pub capture: u64,
    pub bytes: Arc<[u8]>,
    pub fit: PictureFit,
}

struct Shown {
    capture: u64,
    image: Arc<RenderImage>,
    used: u64,
}

struct Kept {
    capture: u64,
    bytes: Option<Arc<[u8]>>,
    fit: PictureFit,
    decoding: Option<u64>,
    shown: Option<Shown>,
    refresh_deferred: bool,
}

#[derive(Default)]
pub struct TabPictures {
    pictures: HashMap<TabId, Kept>,
    taken: u64,
    uses: u64,
    asked: HashMap<TabId, u64>,
    asks: u64,
    retired: Vec<Arc<RenderImage>>,
}

impl TabPictures {
    pub fn ask(&mut self, tab: &TabId) -> u64 {
        if let Some(kept) = self.pictures.get_mut(tab) {
            kept.refresh_deferred = false;
        }
        self.asks += 1;
        self.asked.insert(tab.clone(), self.asks);
        self.asks
    }

    pub fn is_latest_ask(&self, tab: &TabId, ask: u64) -> bool {
        self.asked.get(tab) == Some(&ask)
    }

    pub fn defer_refresh(&mut self, tab: &TabId) -> bool {
        let Some(kept) = self
            .pictures
            .get_mut(tab)
            .filter(|kept| kept.bytes.is_some() || kept.shown.is_some())
        else {
            return false;
        };
        kept.refresh_deferred = true;
        true
    }

    pub fn take_deferred_refresh(&mut self, tab: &TabId) -> bool {
        self.pictures
            .get_mut(tab)
            .is_some_and(|kept| std::mem::take(&mut kept.refresh_deferred))
    }

    pub fn keep_bytes(&mut self, tab: TabId, bytes: Vec<u8>) -> u64 {
        self.keep_fitted_bytes(tab, bytes, PictureFit::Shrink)
    }

    pub fn keep_fitted_bytes(&mut self, tab: TabId, bytes: Vec<u8>, fit: PictureFit) -> u64 {
        self.taken += 1;
        let capture = self.taken;
        let bytes: Arc<[u8]> = bytes.into();
        match self.pictures.get_mut(&tab) {
            Some(kept) => {
                kept.capture = capture;
                kept.bytes = Some(bytes);
                kept.fit = fit;
            }
            None => {
                self.pictures.insert(
                    tab,
                    Kept {
                        capture,
                        bytes: Some(bytes),
                        fit,
                        decoding: None,
                        shown: None,
                        refresh_deferred: false,
                    },
                );
            }
        }
        while self.pictures.len() > KEEP {
            let oldest = self
                .pictures
                .iter()
                .min_by_key(|(_, kept)| kept.capture)
                .map(|(tab, _)| tab.clone());
            match oldest {
                Some(tab) => self.forget(&tab),
                None => break,
            }
        }
        capture
    }

    pub fn wanted(&mut self, tab: &TabId) -> (Option<Arc<RenderImage>>, Option<DecodeJob>) {
        self.uses += 1;
        let used = self.uses;
        let Some(kept) = self.pictures.get_mut(tab) else {
            return (None, None);
        };
        if let Some(shown) = kept.shown.as_mut() {
            shown.used = used;
        }
        let current = kept
            .shown
            .as_ref()
            .is_some_and(|shown| shown.capture == kept.capture);
        let job = match &kept.bytes {
            Some(bytes) if !current && kept.decoding != Some(kept.capture) => {
                kept.decoding = Some(kept.capture);
                Some(DecodeJob {
                    tab: tab.clone(),
                    capture: kept.capture,
                    bytes: Arc::clone(bytes),
                    fit: kept.fit,
                })
            }
            _ => None,
        };
        let shown = kept.shown.as_ref().map(|shown| Arc::clone(&shown.image));
        (shown, job)
    }

    pub fn decode_not_started(&mut self, tab: &TabId, capture: u64) {
        if let Some(kept) = self.pictures.get_mut(tab)
            && kept.decoding == Some(capture)
        {
            kept.decoding = None;
        }
    }

    pub fn decoded(&mut self, tab: &TabId, capture: u64, image: Option<Arc<RenderImage>>) -> bool {
        let Some(kept) = self.pictures.get_mut(tab) else {
            return false;
        };
        if kept.decoding == Some(capture) {
            kept.decoding = None;
        }
        if kept.capture != capture {
            return false;
        }
        let Some(image) = image else {
            kept.bytes = None;
            if kept.shown.is_none() {
                self.pictures.remove(tab);
            }
            return false;
        };
        self.uses += 1;
        let replaced = kept.shown.replace(Shown {
            capture,
            image,
            used: self.uses,
        });
        if let Some(replaced) = replaced {
            self.retired.push(replaced.image);
        }
        self.keep_decoded_within_bounds(tab);
        true
    }

    fn keep_decoded_within_bounds(&mut self, newest: &TabId) {
        while self.decoded_len() > DECODED_KEEP {
            let least_used = self
                .pictures
                .iter()
                .filter(|(tab, _)| *tab != newest)
                .filter_map(|(tab, kept)| kept.shown.as_ref().map(|shown| (tab, shown.used)))
                .min_by_key(|(_, used)| *used)
                .map(|(tab, _)| tab.clone());
            let Some(tab) = least_used else {
                break;
            };
            let Some(kept) = self.pictures.get_mut(&tab) else {
                break;
            };
            if let Some(shown) = kept.shown.take() {
                self.retired.push(shown.image);
            }
            if kept.bytes.is_none() {
                self.pictures.remove(&tab);
            }
        }
    }

    fn forget(&mut self, tab: &TabId) {
        if let Some(shown) = self.pictures.remove(tab).and_then(|kept| kept.shown) {
            self.retired.push(shown.image);
        }
    }

    pub fn retain_open(&mut self, open: &impl Fn(&TabId) -> bool) -> bool {
        let closed: Vec<TabId> = self
            .pictures
            .keys()
            .filter(|tab| !open(tab))
            .cloned()
            .collect();
        for tab in &closed {
            self.forget(tab);
        }
        self.asked.retain(|tab, _| open(tab));
        !closed.is_empty()
    }

    pub fn forget_closed(&mut self, state: &BrowserState) -> bool {
        self.retain_open(&|tab| state.tab(tab.as_str()).is_some())
    }

    pub fn has_retired(&self) -> bool {
        !self.retired.is_empty()
    }

    pub fn release_unpainted(&mut self, browser_windows_left: bool) {
        if !browser_windows_left {
            self.retired.clear();
        }
    }

    pub fn take_retired(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.retired)
    }

    pub fn decoded_len(&self) -> usize {
        self.pictures
            .values()
            .filter(|kept| kept.shown.is_some())
            .count()
    }

    pub fn len(&self) -> usize {
        self.pictures.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pictures.is_empty()
    }
}

pub fn may_picture(state: &BrowserState, tab: &TabId) -> bool {
    let Some(tab) = state.tab(tab.as_str()) else {
        return false;
    };
    if tab.profile_id.is_incognito() || tab.url.is_empty() {
        return false;
    }
    state
        .window(tab.window_id.as_str())
        .is_some_and(|window| window.kind != ardia_state::windows::WindowKind::Incognito)
}

pub fn capture_params() -> Value {
    json!({
        "format": "jpeg",
        "quality": PICTURE_QUALITY,
        "optimizeForSpeed": true,
    })
}

pub fn shrunk(image: image::RgbaImage) -> image::RgbaImage {
    let (width, height) = (image.width(), image.height());
    let scale = PICTURE_SCALE.min(f64::from(PICTURE_MAX_WIDTH) / f64::from(width.max(1)));
    let to = |side: u32| ((f64::from(side) * scale).round() as u32).max(1);
    if to(width) >= width {
        return image;
    }
    image::imageops::resize(
        &image,
        to(width),
        to(height),
        image::imageops::FilterType::Triangle,
    )
}

pub fn picture_bytes(reply: &Value) -> Option<Vec<u8>> {
    let data = reply.get("data")?.as_str()?;
    base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()
        .filter(|bytes| !bytes.is_empty())
}

pub fn capped(image: image::RgbaImage) -> image::RgbaImage {
    let (width, height) = (image.width(), image.height());
    if width <= PICTURE_MAX_WIDTH {
        return image;
    }
    let scale = f64::from(PICTURE_MAX_WIDTH) / f64::from(width);
    let to_height = ((f64::from(height) * scale).round() as u32).max(1);
    image::imageops::resize(
        &image,
        PICTURE_MAX_WIDTH,
        to_height,
        image::imageops::FilterType::Triangle,
    )
}

#[cfg(target_os = "macos")]
fn decode_thumbnail_bgra(bytes: &[u8], fit: PictureFit) -> Option<image::RgbaImage> {
    use std::ffi::c_void;
    use std::ptr;

    use objc2_core_foundation::{CGPoint, CGRect, CGSize};

    #[link(name = "ImageIO", kind = "framework")]
    unsafe extern "C" {
        static kCGImageSourceCreateThumbnailFromImageAlways: *const c_void;
        static kCGImageSourceCreateThumbnailWithTransform: *const c_void;
        static kCGImageSourceThumbnailMaxPixelSize: *const c_void;
        static kCGImagePropertyPixelWidth: *const c_void;
        static kCGImagePropertyPixelHeight: *const c_void;
        fn CGImageSourceCreateWithData(data: *const c_void, options: *const c_void) -> *mut c_void;
        fn CGImageSourceCopyPropertiesAtIndex(
            source: *const c_void,
            index: usize,
            options: *const c_void,
        ) -> *mut c_void;
        fn CGImageSourceCreateThumbnailAtIndex(
            source: *const c_void,
            index: usize,
            options: *const c_void,
        ) -> *mut c_void;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFBooleanTrue: *const c_void;
        static kCFTypeDictionaryKeyCallBacks: c_void;
        static kCFTypeDictionaryValueCallBacks: c_void;
        fn CFDataCreateWithBytesNoCopy(
            allocator: *const c_void,
            bytes: *const u8,
            length: isize,
            bytes_deallocator: *const c_void,
        ) -> *mut c_void;
        static kCFAllocatorNull: *const c_void;
        fn CFDictionaryCreate(
            allocator: *const c_void,
            keys: *const *const c_void,
            values: *const *const c_void,
            num_values: isize,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> *mut c_void;
        fn CFDictionaryGetValue(dict: *const c_void, key: *const c_void) -> *const c_void;
        fn CFNumberCreate(
            allocator: *const c_void,
            the_type: isize,
            value_ptr: *const c_void,
        ) -> *mut c_void;
        fn CFNumberGetValue(number: *const c_void, the_type: isize, value_ptr: *mut c_void)
        -> bool;
        fn CFRelease(cf: *const c_void);
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    #[allow(clashing_extern_declarations)]
    unsafe extern "C" {
        fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
        fn CGColorSpaceRelease(space: *mut c_void);
        fn CGImageGetWidth(image: *mut c_void) -> usize;
        fn CGImageGetHeight(image: *mut c_void) -> usize;
        fn CGImageRelease(image: *mut c_void);
        fn CGBitmapContextCreate(
            data: *mut c_void,
            width: usize,
            height: usize,
            bits_per_component: usize,
            bytes_per_row: usize,
            space: *mut c_void,
            bitmap_info: u32,
        ) -> *mut c_void;
        fn CGContextDrawImage(ctx: *mut c_void, rect: CGRect, image: *mut c_void);
        fn CGContextRelease(ctx: *mut c_void);
    }

    const K_CF_NUMBER_SINT32: isize = 3;
    const K_CF_NUMBER_FLOAT64: isize = 6;
    const BGRA8_PREMULTIPLIED: u32 = 2 | (2 << 12);

    unsafe {
        let cf_data = CFDataCreateWithBytesNoCopy(
            ptr::null(),
            bytes.as_ptr(),
            bytes.len() as isize,
            kCFAllocatorNull,
        );
        if cf_data.is_null() {
            return None;
        }
        let source = CGImageSourceCreateWithData(cf_data, ptr::null());
        CFRelease(cf_data);
        if source.is_null() {
            return None;
        }
        let props = CGImageSourceCopyPropertiesAtIndex(source, 0, ptr::null());
        let mut src_w = 0.0f64;
        let mut src_h = 0.0f64;
        if !props.is_null() {
            let w_val = CFDictionaryGetValue(props, kCGImagePropertyPixelWidth);
            let h_val = CFDictionaryGetValue(props, kCGImagePropertyPixelHeight);
            if !w_val.is_null() {
                CFNumberGetValue(w_val, K_CF_NUMBER_FLOAT64, (&raw mut src_w).cast());
            }
            if !h_val.is_null() {
                CFNumberGetValue(h_val, K_CF_NUMBER_FLOAT64, (&raw mut src_h).cast());
            }
            CFRelease(props);
        }
        if src_w <= 0.0 || src_h <= 0.0 {
            CFRelease(source);
            return None;
        }
        let max_scale = match fit {
            PictureFit::Shrink => PICTURE_SCALE,
            PictureFit::Cap => 1.0,
        };
        let scale = max_scale.min(f64::from(PICTURE_MAX_WIDTH) / src_w.max(1.0));
        let target_w = ((src_w * scale).round() as u32).max(1);
        let target_h = ((src_h * scale).round() as u32).max(1);
        let max_side = target_w.max(target_h) as i32;
        let max_num = CFNumberCreate(
            ptr::null(),
            K_CF_NUMBER_SINT32,
            (&raw const max_side).cast(),
        );
        if max_num.is_null() {
            CFRelease(source);
            return None;
        }
        let keys = [
            kCGImageSourceCreateThumbnailFromImageAlways,
            kCGImageSourceCreateThumbnailWithTransform,
            kCGImageSourceThumbnailMaxPixelSize,
        ];
        let vals = [kCFBooleanTrue, kCFBooleanTrue, max_num.cast()];
        let opts = CFDictionaryCreate(
            ptr::null(),
            keys.as_ptr(),
            vals.as_ptr(),
            3,
            &raw const kCFTypeDictionaryKeyCallBacks,
            &raw const kCFTypeDictionaryValueCallBacks,
        );
        CFRelease(max_num);
        if opts.is_null() {
            CFRelease(source);
            return None;
        }
        let thumb = CGImageSourceCreateThumbnailAtIndex(source, 0, opts);
        CFRelease(opts);
        CFRelease(source);
        if thumb.is_null() {
            return None;
        }
        let w = CGImageGetWidth(thumb) as u32;
        let h = CGImageGetHeight(thumb) as u32;
        if w == 0 || h == 0 {
            CGImageRelease(thumb);
            return None;
        }
        let mut pixels = vec![0u8; (w as usize).checked_mul(h as usize)?.checked_mul(4)?];
        let space = CGColorSpaceCreateDeviceRGB();
        if space.is_null() {
            CGImageRelease(thumb);
            return None;
        }
        let ctx = CGBitmapContextCreate(
            pixels.as_mut_ptr().cast(),
            w as usize,
            h as usize,
            8,
            (w as usize) * 4,
            space,
            BGRA8_PREMULTIPLIED,
        );
        CGColorSpaceRelease(space);
        if ctx.is_null() {
            CGImageRelease(thumb);
            return None;
        }
        CGContextDrawImage(
            ctx,
            CGRect::new(
                CGPoint::new(0.0, 0.0),
                CGSize::new(f64::from(w), f64::from(h)),
            ),
            thumb,
        );
        CGContextRelease(ctx);
        CGImageRelease(thumb);
        image::RgbaImage::from_raw(w, h, pixels)
    }
}

pub fn picture_fitted(bytes: &[u8], fit: PictureFit) -> Option<Arc<RenderImage>> {
    #[cfg(target_os = "macos")]
    if let Some(bgra) = decode_thumbnail_bgra(bytes, fit) {
        return Some(Arc::new(RenderImage::new([image::Frame::new(bgra)])));
    }
    let image = image::load_from_memory(bytes).ok()?.to_rgba8();
    if image.width() == 0 || image.height() == 0 {
        return None;
    }
    let image = match fit {
        PictureFit::Shrink => shrunk(image),
        PictureFit::Cap => capped(image),
    };
    Some(Arc::new(RenderImage::new([image::Frame::new(
        ardia_ui::content::drag_card::bgra_from_rgba(image),
    )])))
}

pub fn picture_from_bytes(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    picture_fitted(bytes, PictureFit::Shrink)
}

pub fn picture_from_webkit(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    picture_fitted(bytes, PictureFit::Cap)
}

pub fn picture_from_reply(reply: &Value) -> Option<Arc<RenderImage>> {
    picture_from_bytes(&picture_bytes(reply)?)
}

impl AppCoordinator {
    pub(crate) fn picture_of(&self, tab: &TabId) -> Option<Arc<RenderImage>> {
        let (shown, job, refresh) = {
            let mut bridge = self.bridge.lock();
            let (shown, job) = bridge.tab_pictures.wanted(tab);
            (shown, job, bridge.tab_pictures.take_deferred_refresh(tab))
        };
        if let Some(job) = job {
            self.decode_picture(job);
        }
        if refresh {
            let tab = tab.clone();
            self.post(move |me| me.refresh_deferred_picture(&tab));
        }
        shown
    }

    fn decode_picture(&self, job: DecodeJob) {
        let DecodeJob {
            tab,
            capture,
            bytes,
            fit,
        } = job;
        let me = self.weak();
        let decoding = tab.clone();
        let started =
            crate::counted::thread_under("ardia-tab-picture", crate::counted::token(), move || {
                let image = picture_fitted(&bytes, fit);
                if let Some(me) = me.upgrade() {
                    me.post(move |me| me.switcher_picture_decoded(&tab, capture, image));
                }
            });
        if let Err(problem) = started {
            log::debug!("the tab picture's decoder didn't start: {problem}");
            self.bridge
                .lock()
                .tab_pictures
                .decode_not_started(&decoding, capture);
        }
    }

    fn switcher_picture_decoded(&self, tab: &TabId, capture: u64, image: Option<Arc<RenderImage>>) {
        if image.is_none() {
            log::debug!("a tab's switcher picture didn't decode");
        }
        let state = self.store.snapshot();
        let (shown, retired) = {
            let mut bridge = self.bridge.lock();
            bridge.tab_pictures.forget_closed(&state);
            let shown = bridge.tab_pictures.decoded(tab, capture, image);
            (shown, bridge.tab_pictures.has_retired())
        };
        if shown || retired {
            self.signal.emit(HostTopics::PICTURES);
        }
    }

    pub(crate) fn has_retired_pictures(&self) -> bool {
        self.bridge.lock().tab_pictures.has_retired()
    }

    pub(crate) fn take_retired_pictures(&self) -> Vec<Arc<RenderImage>> {
        self.bridge.lock().tab_pictures.take_retired()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture() -> Arc<RenderImage> {
        Arc::new(RenderImage::new([image::Frame::new(
            image::RgbaImage::new(2, 2),
        )]))
    }

    fn jpeg() -> Vec<u8> {
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            4,
            3,
            image::Rgba([10, 20, 30, 255]),
        ))
        .to_rgb8()
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Jpeg,
        )
        .expect("jpeg");
        bytes
    }

    fn shown_now(pictures: &mut TabPictures, tab: &TabId) -> Arc<RenderImage> {
        let (_, job) = pictures.wanted(tab);
        let job = job.expect("a decode is asked for");
        let image = picture();
        assert!(pictures.decoded(&job.tab, job.capture, Some(Arc::clone(&image))));
        image
    }

    fn has_bytes(pictures: &mut TabPictures, tab: &TabId) -> bool {
        let (shown, job) = pictures.wanted(tab);
        shown.is_some() || job.is_some()
    }

    #[test]
    fn retired_pictures_are_let_go_once_no_browser_window_can_sweep_them() {
        let mut pictures = TabPictures::default();
        let tab = TabId::new("t");
        pictures.keep_bytes(tab.clone(), jpeg());
        shown_now(&mut pictures, &tab);
        pictures.retain_open(&|_| false);
        assert!(pictures.has_retired());
        pictures.release_unpainted(true);
        assert!(
            pictures.has_retired(),
            "a browser window left will sweep them from its atlas"
        );
        pictures.release_unpainted(false);
        assert!(
            !pictures.has_retired(),
            "with no browser window left nothing paints them, so the images are freed"
        );
    }

    #[test]
    fn the_last_forty_pictures_are_kept() {
        let mut pictures = TabPictures::default();
        for n in 0..45 {
            pictures.keep_bytes(TabId::new(format!("t{n}")), vec![n as u8]);
        }
        assert_eq!(pictures.len(), KEEP);
        assert!(!has_bytes(&mut pictures, &TabId::new("t0")));
        assert!(has_bytes(&mut pictures, &TabId::new("t44")));
        pictures.keep_bytes(TabId::new("t5"), vec![5]);
        pictures.keep_bytes(TabId::new("t45"), vec![45]);
        assert!(
            has_bytes(&mut pictures, &TabId::new("t5")),
            "a retaken picture is fresh again"
        );
        assert!(!has_bytes(&mut pictures, &TabId::new("t6")));
    }

    #[test]
    fn only_the_tabs_asked_for_are_decoded_and_only_once() {
        let mut pictures = TabPictures::default();
        let (seen, unseen) = (TabId::new("seen"), TabId::new("unseen"));
        pictures.keep_bytes(seen.clone(), jpeg());
        pictures.keep_bytes(unseen, jpeg());
        let (shown, job) = pictures.wanted(&seen);
        assert!(shown.is_none(), "nothing is decoded on the caller's thread");
        let job = job.expect("the asked tab is decoded");
        assert_eq!(job.tab, seen);
        assert!(
            pictures.wanted(&seen).1.is_none(),
            "a pending decode isn't started again"
        );
        assert_eq!(pictures.decoded_len(), 0);
        assert!(pictures.decoded(&job.tab, job.capture, picture_from_bytes(&job.bytes)));
        assert_eq!(pictures.decoded_len(), 1, "the unasked tab stays encoded");
        assert!(pictures.wanted(&seen).0.is_some());
        assert!(
            pictures.wanted(&seen).1.is_none(),
            "a shown picture isn't decoded again"
        );
    }

    #[test]
    fn bytes_that_dont_decode_keep_the_last_good_picture_and_are_not_retried() {
        let mut pictures = TabPictures::default();
        let tab = TabId::new("t");
        pictures.keep_bytes(tab.clone(), jpeg());
        let good = shown_now(&mut pictures, &tab);
        pictures.keep_bytes(tab.clone(), b"not a picture".to_vec());
        let (shown, job) = pictures.wanted(&tab);
        assert!(shown.is_some_and(|shown| Arc::ptr_eq(&shown, &good)));
        let job = job.expect("the new capture is decoded");
        let failed = picture_from_bytes(&job.bytes);
        assert!(failed.is_none());
        assert!(!pictures.decoded(&job.tab, job.capture, failed));
        for _ in 0..3 {
            let (shown, job) = pictures.wanted(&tab);
            assert!(
                shown.is_some_and(|shown| Arc::ptr_eq(&shown, &good)),
                "the last good picture stays"
            );
            assert!(job.is_none(), "bytes that failed aren't decoded again");
        }
        assert!(!pictures.has_retired());
    }

    #[test]
    fn a_decode_of_an_older_capture_is_never_shown() {
        let mut pictures = TabPictures::default();
        let tab = TabId::new("t");
        pictures.keep_bytes(tab.clone(), jpeg());
        let older = pictures.wanted(&tab).1.expect("first decode");
        pictures.keep_bytes(tab.clone(), jpeg());
        let newer = pictures
            .wanted(&tab)
            .1
            .expect("the newer capture is decoded");
        assert_ne!(older.capture, newer.capture);
        assert!(!pictures.decoded(&older.tab, older.capture, Some(picture())));
        assert!(
            pictures.wanted(&tab).0.is_none(),
            "the stale picture isn't shown"
        );
        let image = picture();
        assert!(pictures.decoded(&newer.tab, newer.capture, Some(Arc::clone(&image))));
        assert!(
            pictures
                .wanted(&tab)
                .0
                .is_some_and(|shown| Arc::ptr_eq(&shown, &image))
        );
    }

    #[test]
    fn replaced_evicted_and_closed_pictures_are_handed_back_for_the_atlas() {
        let mut pictures = TabPictures::default();
        let tab = TabId::new("t");
        pictures.keep_bytes(tab.clone(), jpeg());
        let first = shown_now(&mut pictures, &tab);
        pictures.keep_bytes(tab.clone(), jpeg());
        assert!(
            !pictures.has_retired(),
            "a new capture shows the old picture until it decodes"
        );
        let second = shown_now(&mut pictures, &tab);
        let retired = pictures.take_retired();
        assert_eq!(retired.len(), 1);
        assert!(Arc::ptr_eq(&retired[0], &first));
        assert!(pictures.retain_open(&|open: &TabId| *open != tab));
        let retired = pictures.take_retired();
        assert_eq!(retired.len(), 1);
        assert!(Arc::ptr_eq(&retired[0], &second));
        for n in 0..=KEEP {
            let tab = TabId::new(format!("t{n}"));
            pictures.keep_bytes(tab.clone(), jpeg());
            if n == 0 {
                shown_now(&mut pictures, &tab);
            }
        }
        assert_eq!(pictures.take_retired().len(), 1, "the oldest is evicted");
    }

    #[test]
    fn only_a_few_decoded_pictures_are_kept() {
        let mut pictures = TabPictures::default();
        let tabs: Vec<TabId> = (0..KEEP).map(|n| TabId::new(format!("t{n}"))).collect();
        for tab in &tabs {
            pictures.keep_bytes(tab.clone(), jpeg());
        }
        for tab in &tabs {
            shown_now(&mut pictures, tab);
        }
        assert_eq!(pictures.decoded_len(), DECODED_KEEP);
        assert_eq!(pictures.len(), KEEP, "the encoded copies all stay");
        assert_eq!(pictures.take_retired().len(), KEEP - DECODED_KEEP);
        assert!(pictures.wanted(&tabs[KEEP - 1]).0.is_some());
        assert!(
            pictures.wanted(&tabs[0]).1.is_some(),
            "a dropped decoded copy decodes again when asked"
        );
    }

    #[test]
    fn every_pane_of_every_split_card_the_switcher_asks_for_stays_decoded() {
        let mut pictures = TabPictures::default();
        let panes: Vec<TabId> = (0..ardia_ui::sidebar::tab_switcher::MAX_ASKED_CARDS
            * ardia_state::splits::MAX_SPLIT_PANES)
            .map(|n| TabId::new(format!("pane{n}")))
            .collect();
        assert!(panes.len() <= DECODED_KEEP && DECODED_KEEP <= KEEP);
        for tab in &panes {
            pictures.keep_bytes(tab.clone(), jpeg());
        }
        for tab in &panes {
            shown_now(&mut pictures, tab);
        }
        assert!(!pictures.has_retired(), "no pane pushes another out");
        for frame in 0..3 {
            for tab in &panes {
                let (shown, job) = pictures.wanted(tab);
                assert!(shown.is_some(), "frame {frame}: {tab} stays shown");
                assert!(job.is_none(), "frame {frame}: {tab} is never decoded again");
            }
        }
        assert_eq!(pictures.decoded_len(), panes.len());
        assert!(!pictures.has_retired());
    }

    #[test]
    fn only_the_latest_request_for_a_tab_may_land() {
        let mut pictures = TabPictures::default();
        let tab = TabId::new("t");
        let settle = pictures.ask(&tab);
        let opening = pictures.ask(&tab);
        assert!(
            !pictures.is_latest_ask(&tab, settle),
            "an older reply is dropped"
        );
        assert!(pictures.is_latest_ask(&tab, opening));
        assert!(!pictures.is_latest_ask(&TabId::new("other"), opening));
    }

    #[test]
    fn the_capture_never_asks_chromium_to_resize_the_live_page() {
        let params = capture_params();
        assert!(
            params.get("clip").is_none(),
            "a clip with a scale shrinks the live page while it is taken"
        );
        assert!(params.get("captureBeyondViewport").is_none());
        assert_eq!(params["optimizeForSpeed"], true);
        assert_eq!(params["format"], "jpeg");
    }

    #[test]
    fn a_picture_is_shrunk_to_a_quarter_and_never_wider_than_the_limit() {
        let page = shrunk(image::RgbaImage::new(1600, 1000));
        assert_eq!((page.width(), page.height()), (400, 250));
        let retina = shrunk(image::RgbaImage::new(2720, 1700));
        assert_eq!((retina.width(), retina.height()), (PICTURE_MAX_WIDTH, 300));
        let tiny = shrunk(image::RgbaImage::new(3, 2));
        assert_eq!((tiny.width(), tiny.height()), (1, 1));
        let webkit = capped(image::RgbaImage::new(680, 425));
        assert_eq!((webkit.width(), webkit.height()), (PICTURE_MAX_WIDTH, 300));
        let small = capped(image::RgbaImage::new(400, 250));
        assert_eq!((small.width(), small.height()), (400, 250));
    }

    #[test]
    fn a_jpeg_reply_becomes_a_picture() {
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            4,
            3,
            image::Rgba([10, 20, 30, 255]),
        ))
        .to_rgb8()
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Jpeg,
        )
        .expect("jpeg");
        let reply = json!({"data": base64::engine::general_purpose::STANDARD.encode(&bytes)});
        let shown = picture_from_reply(&reply).expect("a picture");
        assert_eq!(shown.size(0).width.0, 1);
        assert!(picture_from_reply(&json!({"data": ""})).is_none());
        assert!(picture_from_reply(&json!({})).is_none());
    }

    #[test]
    fn webkit_pictures_are_capped_without_double_shrinking() {
        let mut small_jpeg = Vec::new();
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            400,
            250,
            image::Rgba([10, 20, 30, 255]),
        ))
        .to_rgb8()
        .write_to(
            &mut std::io::Cursor::new(&mut small_jpeg),
            image::ImageFormat::Jpeg,
        )
        .expect("jpeg");
        let mut pictures = TabPictures::default();
        let tab = TabId::new("webkit");
        pictures.keep_fitted_bytes(tab.clone(), small_jpeg, PictureFit::Cap);
        let (_, job) = pictures.wanted(&tab);
        let job = job.expect("webkit decode job");
        assert_eq!(job.fit, PictureFit::Cap);
        let shown = picture_fitted(&job.bytes, job.fit).expect("webkit picture");
        assert_eq!((shown.size(0).width.0, shown.size(0).height.0), (400, 250));

        let mut wide_jpeg = Vec::new();
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            680,
            425,
            image::Rgba([10, 20, 30, 255]),
        ))
        .to_rgb8()
        .write_to(
            &mut std::io::Cursor::new(&mut wide_jpeg),
            image::ImageFormat::Jpeg,
        )
        .expect("jpeg");
        let capped_shown = picture_from_webkit(&wide_jpeg).expect("capped webkit picture");
        assert_eq!(
            (capped_shown.size(0).width.0, capped_shown.size(0).height.0),
            (PICTURE_MAX_WIDTH as i32, 300)
        );
    }
}
