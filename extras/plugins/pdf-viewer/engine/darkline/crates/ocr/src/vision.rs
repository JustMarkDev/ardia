//! Apple Vision engine: `VNRecognizeTextRequest` (revision 3, accurate level,
//! language correction). macOS 13+ / iOS 16+ for automatic language detection.
//!
//! Vision reports lines; word boxes come from `boundingBoxForRange:` and are
//! then snapped to the glyphs by the shared refinement step.

use std::sync::OnceLock;

use objc2::rc::{autoreleasepool, Retained};
use objc2::AnyThread;
use objc2_core_foundation::{CFData, CGPoint};
use objc2_core_graphics::{
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage, CGImageAlphaInfo,
};
use objc2_foundation::{NSArray, NSDictionary, NSRange, NSString};
use objc2_vision::{
    VNImageRequestHandler, VNRecognizeTextRequest, VNRecognizedText, VNRequest, VNRequestTextRecognitionLevel,
};

use crate::engine::{Engine, RawLine, RawWord};
use crate::types::{is_cjk, Point, Quad};
use crate::{CancelToken, ImageRef, OcrError, OcrOptions, Quality};

/// The Apple Vision engine. Cheap to create; holds no models.
#[derive(Default)]
pub struct VisionEngine {
    _private: (),
}

struct SendRequest(Retained<VNRecognizeTextRequest>);
// SAFETY: `-[VNRequest cancel]` may be called from any thread, and the
// object's reference count is thread-safe.
unsafe impl Send for SendRequest {}

fn supported_languages() -> &'static [String] {
    static LANGS: OnceLock<Vec<String>> = OnceLock::new();
    LANGS.get_or_init(|| {
        autoreleasepool(|_| {
            let req = VNRecognizeTextRequest::new();
            req.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
            unsafe { req.supportedRecognitionLanguagesAndReturnError() }
                .map(|a| a.iter().map(|s| s.to_string()).collect())
                .unwrap_or_default()
        })
    })
}

/// Map a BCP-47 tag to a Vision language code (`"en"` -> `"en-US"`).
fn vision_language(tag: &str) -> Option<String> {
    let t = tag.to_ascii_lowercase();
    let langs = supported_languages();
    if let Some(l) = langs.iter().find(|l| l.to_ascii_lowercase() == t) {
        return Some(l.clone());
    }
    let alias = match t.as_str() {
        "zh" | "zh-cn" | "zh-sg" => "zh-hans",
        "zh-tw" | "zh-hk" => "zh-hant",
        _ => t.as_str(),
    };
    let primary = alias.split(['-', '_']).next().unwrap_or(alias);
    langs
        .iter()
        .find(|l| {
            let ll = l.to_ascii_lowercase();
            ll == alias || ll.starts_with(&format!("{alias}-")) || ll.split('-').next() == Some(primary) && !alias.contains('-')
        })
        .cloned()
}

impl VisionEngine {
    pub fn new() -> Self {
        VisionEngine::default()
    }

    /// Languages Vision can read at the accurate level on this OS.
    pub fn languages() -> &'static [String] {
        supported_languages()
    }
}

impl Engine for VisionEngine {
    fn id(&self) -> &str {
        "vision"
    }

    fn name(&self) -> String {
        "vision:VNRecognizeTextRequest-r3".into()
    }

    fn supports(&self, languages: &[String]) -> bool {
        languages.iter().all(|l| vision_language(l).is_some())
    }

    /// Vision's models come with the OS.
    fn version(&self) -> String {
        objc2_foundation::NSProcessInfo::processInfo().operatingSystemVersionString().to_string()
    }

    fn recognize(&self, image: ImageRef<'_>, options: &OcrOptions, cancel: &CancelToken) -> Result<Vec<RawLine>, OcrError> {
        cancel.check()?;
        let (w, h) = (image.width() as usize, image.height() as usize);
        // Opaque RGBX (alpha over white). Not 8-bit grey, though it is a quarter of
        // the size: on macOS 27 a grey CGImage makes Vision prepare extra models the
        // first time a program uses it (a cold first page took 35.5 s against
        // 24.3 s for RGB, M4 Max, macOS 27.2).
        let mut buf = Vec::with_capacity(w * h * 4);
        for y in 0..h as u32 {
            for x in 0..w as u32 {
                let [r, g, b] = image.rgb(x, y);
                buf.extend_from_slice(&[r, g, b, 255]);
            }
        }
        autoreleasepool(|_| {
            let data = CFData::from_bytes(&buf);
            let provider = CGDataProvider::with_cf_data(Some(&data)).ok_or_else(|| OcrError::Platform("CGDataProvider".into()))?;
            let space = CGColorSpace::new_device_rgb().ok_or_else(|| OcrError::Platform("CGColorSpace".into()))?;
            let cg = unsafe {
                CGImage::new(
                    w,
                    h,
                    8,
                    32,
                    w * 4,
                    Some(&space),
                    CGBitmapInfo(CGImageAlphaInfo::NoneSkipLast.0),
                    Some(&provider),
                    std::ptr::null(),
                    false,
                    CGColorRenderingIntent::RenderingIntentDefault,
                )
            }
            .ok_or_else(|| OcrError::Platform("CGImageCreate failed".into()))?;

            let req = VNRecognizeTextRequest::new();
            // Vision's own fast level is Latin-only and falls apart on photos,
            // rotated pages and CJK (see the README), so Quality::Fast keeps
            // the accurate recogniser and only skips language correction.
            req.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
            req.setUsesLanguageCorrection(options.quality == Quality::Accurate);
            let langs: Vec<String> = options.languages.iter().filter_map(|l| vision_language(l)).collect();
            if langs.is_empty() {
                req.setAutomaticallyDetectsLanguage(true);
            } else {
                let ns: Vec<Retained<NSString>> = langs.iter().map(|l| NSString::from_str(l)).collect();
                req.setRecognitionLanguages(&NSArray::from_retained_slice(&ns));
            }
            unsafe { req.setRevision(3) };
            let hook = SendRequest(req.clone());
            cancel.on_cancel(move || {
                let hook = hook;
                unsafe { hook.0.cancel() }
            });

            let handler = unsafe {
                VNImageRequestHandler::initWithCGImage_options(VNImageRequestHandler::alloc(), &cg, &NSDictionary::new())
            };
            let as_req: &VNRequest = &req;
            let reqs = NSArray::from_slice(&[as_req]);
            if let Err(e) = handler.performRequests_error(&reqs) {
                cancel.check()?;
                return Err(OcrError::Platform(e.localizedDescription().to_string()));
            }
            cancel.check()?;
            let Some(results) = req.results() else { return Ok(Vec::new()) };
            let to_px = |p: CGPoint| Point::new(p.x as f32 * w as f32, (1.0 - p.y as f32) * h as f32);
            let mut lines = Vec::new();
            for obs in results.iter() {
                let Some(top) = obs.topCandidates(1).firstObject() else { continue };
                let text = top.string().to_string();
                let quad = unsafe { Quad([to_px(obs.topLeft()), to_px(obs.topRight()), to_px(obs.bottomRight()), to_px(obs.bottomLeft())]) };
                let conf = top.confidence();
                let words = split_words(&text)
                    .into_iter()
                    .map(|(s, u16_start, u16_len)| {
                        let q = word_quad(&top, u16_start, u16_len, &to_px).unwrap_or(quad);
                        RawWord { text: s, quad: q, confidence: conf }
                    })
                    .collect();
                lines.push(RawLine { quad, confidence: conf, words });
            }
            Ok(lines)
        })
    }
}

fn word_quad(t: &VNRecognizedText, start: usize, len: usize, to_px: &impl Fn(CGPoint) -> Point) -> Option<Quad> {
    let r = unsafe { t.boundingBoxForRange_error(NSRange::new(start, len)) }.ok()?;
    unsafe { Some(Quad([to_px(r.topLeft()), to_px(r.topRight()), to_px(r.bottomRight()), to_px(r.bottomLeft())])) }
}

/// Split a line into words: whitespace-separated runs, with each CJK
/// character on its own. Returns (text, UTF-16 start, UTF-16 length).
fn split_words(s: &str) -> Vec<(String, usize, usize)> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut cur_start = 0usize;
    let mut pos = 0usize;
    for c in s.chars() {
        let n = c.len_utf16();
        if c.is_whitespace() || is_cjk(c) {
            if !cur.is_empty() {
                let l = cur.encode_utf16().count();
                out.push((std::mem::take(&mut cur), cur_start, l));
            }
            if is_cjk(c) && !c.is_whitespace() {
                out.push((c.to_string(), pos, n));
            }
        } else {
            if cur.is_empty() {
                cur_start = pos;
            }
            cur.push(c);
        }
        pos += n;
    }
    if !cur.is_empty() {
        let l = cur.encode_utf16().count();
        out.push((cur, cur_start, l));
    }
    out
}