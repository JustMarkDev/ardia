//! OCR words as text: what to recognise on a page, and how recognised words join the page's
//! own text so selection, copy and search treat them the same.
//!
//! The core decides *what* to OCR ([`plan`]) and *how the result merges*
//! ([`TextPage::with_ocr`]); recognition itself is a [`Recognizer`]. With the `ocr` feature,
//! [`OcrEngine`] is one, backed by the `reader-ocr` crate (Apple Vision on macOS and iOS,
//! PP-OCR elsewhere). [`crate::Document::recognize`] ties them together.

use crate::error::Result;
use crate::geom::{Point, Quad, Rect, Size};
use crate::render::{Bitmap, CancelToken};
use crate::text::{TextChar, TextLine, TextPage, TextSource, TextWord};

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct OcrWord {
    pub text: String,
    /// In page space; corners in reading order (top-left, top-right, bottom-right,
    /// bottom-left of the text as read), so rotated text keeps its direction.
    pub quad: Quad,
    /// 0..=1.
    pub confidence: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct OcrLine {
    pub words: Vec<OcrWord>,
    pub rtl: bool,
    /// Ends in a hyphen that splits a word continued on the next line.
    pub hyphenated: bool,
    /// Lines of one block (a paragraph or label) share a number.
    pub block: u32,
}

/// Whether a synthetic space belongs between two words: not between CJK characters, which are
/// written without them.
fn needs_space(prev: &str, next: &str) -> bool {
    !(prev.chars().last().is_some_and(crate::text::is_cjk) && next.chars().next().is_some_and(crate::text::is_cjk))
}

impl OcrLine {
    pub fn text(&self) -> String {
        let mut s = String::new();
        for (i, w) in self.words.iter().enumerate() {
            if i > 0 && needs_space(&self.words[i - 1].text, &w.text) {
                s.push(' ');
            }
            s.push_str(&w.text);
        }
        s
    }
    pub fn bbox(&self) -> Rect {
        self.words.iter().fold(Rect::EMPTY, |r, w| r.union(&w.quad.bbox()))
    }
}

/// A part of a page that was (or should be) recognised.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct OcrRegion {
    /// In page space.
    pub rect: Rect,
    /// The whole page (a scan), rather than one image on it.
    pub whole_page: bool,
}

/// Recognised text of one page, in reading order, in page space.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct OcrPage {
    pub lines: Vec<OcrLine>,
    /// The engine that produced it (`"vision"`, `"paddle:…"`).
    pub engine: String,
    pub regions: Vec<OcrRegion>,
    /// Milliseconds spent rendering and recognising.
    pub ms: f32,
}

impl OcrPage {
    pub fn word_count(&self) -> usize {
        self.lines.iter().map(|l| l.words.len()).sum()
    }
}

/// Turns an image into words. The OCR crate implements it (see [`OcrEngine`]); the core only
/// calls it.
pub trait Recognizer: Send + Sync {
    /// `image` is RGBA; `image.page_to_pixel` maps page space to its pixels. Return the words
    /// in page space.
    fn recognize(&self, image: &Bitmap, cancel: &CancelToken) -> Result<OcrPage>;

    /// Everything about this recogniser that changes its output (engine, model and OS
    /// versions, options), for [`OcrCache`] keys. `None`: results are not cached.
    fn cache_id(&self) -> Option<String> {
        None
    }
}

/// The long side, in pixels, past which OCR renders are scaled down.
pub const OCR_MAX_SIDE: f32 = 6000.0;
/// A page is a scan when its images cover more than this share of it.
const SCAN_IMAGE_COVER: f32 = 0.5;
/// ...and its own text covers less than this share of the area its images cover: none at all,
/// or a stamp, a page number or a "Downloaded from" line over the picture of the page.
const SCAN_MAX_TEXT: f32 = 0.10;
/// A page with this many of its own characters beside its images (a caption, a heading, a
/// paragraph next to a screenshot) has a text layer.
const TEXT_BESIDE_IMAGES: usize = 20;
/// Glyphs drawn invisibly (render mode 3) over a page's images: this many or more is an OCR
/// layer a scanner or archive already added, which is used as it is.
const LAYER_MIN_GLYPHS: usize = 5;

/// What automatic OCR recognises on a page: the whole page when it needs it, nothing otherwise.
///
/// A page needs it when it is mostly image (images cover more than half of it), has no usable
/// text of its own (under 20 characters beside its images, and glyphs over them covering under
/// 10% of their area: none, or a stamp or page number on the picture) and no OCR layer already
/// (fewer than 5 invisible glyphs over its images).
/// Born-digital pages, with a text layer, are never recognised automatically, figures and
/// screenshots on them included; `OcrParams::force` recognises a whole page on request.
/// `invisible`: glyph boxes drawn in render mode 3.
pub fn plan(size: Size, text: &TextPage, images: &[Rect], invisible: &[Rect]) -> Vec<OcrRegion> {
    let page = Rect::new(0.0, 0.0, size.w, size.h);
    // Merge overlapping image placements (a picture drawn as strips, a mask under an image).
    let mut rects: Vec<Rect> = Vec::new();
    for r in images.iter().map(|r| r.intersect(&page)).filter(|r| !r.is_empty()) {
        let mut r = r;
        while let Some(i) = rects.iter().position(|o| o.intersects(&r.inflate(1.0, 1.0))) {
            r = r.union(&rects.remove(i));
        }
        rects.push(r);
    }
    let image_area: f32 = rects.iter().map(|r| r.area()).sum();
    if image_area <= SCAN_IMAGE_COVER * page.area().max(1.0) {
        return Vec::new();
    }
    // The page's own glyphs over its images (invisible ones count too: an OCR layer is text).
    let in_images = |g: &Rect| rects.iter().map(|r| g.intersect(r).area()).sum::<f32>();
    let own: f32 = text.chars.iter().filter(|c| !c.synthetic).map(|c| in_images(&c.quad.bbox())).sum();
    let beside = text.chars.iter().filter(|c| !c.synthetic && !c.c.is_whitespace() && !rects.iter().any(|r| r.contains(c.quad.bbox().center()))).count();
    let layered = invisible.iter().filter(|g| rects.iter().any(|r| r.contains(g.center()))).count() >= LAYER_MIN_GLYPHS;
    if layered || beside >= TEXT_BESIDE_IMAGES || own >= SCAN_MAX_TEXT * image_area {
        return Vec::new();
    }
    vec![OcrRegion { rect: page, whole_page: true }]
}

fn iou(a: &Rect, b: &Rect) -> f32 {
    let i = a.intersect(b).area();
    if i <= 0.0 { 0.0 } else { i / (a.area() + b.area() - i) }
}

/// Split a quad into `n` equal parts along its reading direction.
fn split(q: &Quad, n: usize) -> Vec<Quad> {
    let [tl, tr, br, bl] = q.points;
    let lerp = |a: Point, b: Point, t: f32| Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
    (0..n.max(1))
        .map(|i| {
            let (t0, t1) = (i as f32 / n as f32, (i + 1) as f32 / n as f32);
            Quad { points: [lerp(tl, tr, t0), lerp(tl, tr, t1), lerp(bl, br, t1), lerp(bl, br, t0)] }
        })
        .collect()
}

impl TextPage {
    /// Build a text layer from OCR lines alone.
    pub fn from_ocr(page: usize, size: Size, ocr: &OcrPage) -> TextPage {
        TextPage::empty(page, size).with_ocr(ocr)
    }

    /// This page's text with OCR words joined in:
    /// - OCR words that overlap the page's own words (IoU > 0.5) or whose middle falls on one
    ///   of its glyphs are dropped, so live text over an image isn't doubled;
    /// - each OCR block goes into reading order where it sits: before the first native line
    ///   that starts below its top and overlaps it horizontally (else the first line below it,
    ///   else the end).
    pub fn with_ocr(&self, ocr: &OcrPage) -> TextPage {
        let native_words: Vec<Rect> = self.words.iter().map(|w| w.bbox).collect();
        let glyphs: Vec<Rect> = self.chars.iter().filter(|c| !c.synthetic).map(|c| c.quad.bbox()).collect();
        let lines: Vec<OcrLine> = ocr
            .lines
            .iter()
            .map(|l| OcrLine {
                words: l
                    .words
                    .iter()
                    .filter(|w| !w.text.trim().is_empty())
                    .filter(|w| {
                        let b = w.quad.bbox();
                        let c = b.center();
                        !native_words.iter().any(|n| iou(n, &b) > 0.5) && !glyphs.iter().any(|g| g.contains(c))
                    })
                    .cloned()
                    .collect(),
                ..l.clone()
            })
            .filter(|l| !l.words.is_empty())
            .collect();
        if lines.is_empty() {
            return self.clone();
        }
        // Where each block goes: an index into the native lines (len = after the last).
        let mut blocks: Vec<(u32, Rect, usize)> = Vec::new();
        for l in &lines {
            match blocks.iter_mut().find(|(b, ..)| *b == l.block) {
                Some((_, r, _)) => *r = r.union(&l.bbox()),
                None => blocks.push((l.block, l.bbox(), 0)),
            }
        }
        for (_, r, at) in &mut blocks {
            // Prefer a line in the same column; else any line below; else the end.
            *at = self
                .lines
                .iter()
                .position(|n| n.bbox.y0 >= r.y0 - 1.0 && n.bbox.x0 < r.x1 && n.bbox.x1 > r.x0)
                .or_else(|| self.lines.iter().position(|n| n.bbox.y0 >= r.y0 - 1.0))
                .unwrap_or(self.lines.len());
        }
        let anchor = |l: &OcrLine| blocks.iter().find(|(b, ..)| *b == l.block).map_or(self.lines.len(), |b| b.2);
        let mut tp = TextPage::empty(self.page, self.size);
        tp.styles = self.styles.clone();
        for i in 0..=self.lines.len() {
            for l in lines.iter().filter(|l| anchor(l) == i) {
                tp.push_ocr_line(l);
            }
            if let Some(n) = self.lines.get(i) {
                tp.push_line_from(self, n);
            }
        }
        tp.source = if self.chars.is_empty() { TextSource::Ocr } else { TextSource::Mixed };
        tp
    }

    fn push_line_from(&mut self, src: &TextPage, line: &TextLine) {
        let (c0, w0) = (self.chars.len(), self.words.len());
        self.chars.extend_from_slice(&src.chars[line.chars.clone()]);
        let shift = c0 as isize - line.chars.start as isize;
        let at = |i: usize| (i as isize + shift) as usize;
        self.words.extend(src.words[line.words.clone()].iter().map(|w| TextWord { chars: at(w.chars.start)..at(w.chars.end), bbox: w.bbox }));
        self.lines.push(TextLine { chars: c0..self.chars.len(), words: w0..self.words.len(), ..line.clone() });
    }

    fn push_ocr_line(&mut self, l: &OcrLine) {
        let (c0, w0) = (self.chars.len(), self.words.len());
        let mut bbox = Rect::EMPTY;
        let mut prev: Option<&OcrWord> = None;
        for w in &l.words {
            let size = {
                let [tl, _, _, bl] = w.quad.points;
                ((tl.x - bl.x).powi(2) + (tl.y - bl.y).powi(2)).sqrt().max(1.0) / 1.1
            };
            if let Some(p) = prev
                && needs_space(&p.text, &w.text)
            {
                let [_, ptr, pbr, _] = p.quad.points;
                let [wtl, _, _, wbl] = w.quad.points;
                self.chars.push(TextChar { c: ' ', quad: Quad { points: [ptr, wtl, wbl, pbr] }, size, synthetic: true, style: 0 });
            }
            let chars: Vec<char> = w.text.chars().filter(|c| !c.is_whitespace()).collect();
            let start = self.chars.len();
            for (c, q) in chars.iter().zip(split(&w.quad, chars.len())) {
                self.chars.push(TextChar { c: *c, quad: q, size, synthetic: false, style: 0 });
            }
            let wb = w.quad.bbox();
            bbox = bbox.union(&wb);
            self.words.push(TextWord { chars: start..self.chars.len(), bbox: wb });
            prev = Some(w);
        }
        self.lines.push(TextLine { chars: c0..self.chars.len(), words: w0..self.words.len(), bbox, rtl: l.rtl, hyphenated: l.hyphenated, ocr: true });
    }
}

#[cfg(feature = "ocr")]
pub use cache::OcrCache;

/// What [`crate::Document::recognize_cached`] takes: [`OcrCache`] with the `ocr` feature
/// (without it there is nothing to cache and only `None` can be passed).
#[cfg(feature = "ocr")]
pub type OcrCacheRef = OcrCache;
#[cfg(not(feature = "ocr"))]
pub enum OcrCacheRef {}

#[cfg(feature = "ocr")]
mod cache {
    use super::OcrPage;
    use crate::store::Store;
    use std::path::{Path, PathBuf};

    const FORMAT: &str = "reader-ocr-cache/1";

    /// Recognised pages on disk, so a reopened scan isn't recognised again ([`crate::store`]:
    /// its entries' checks, private writes and size bound).
    ///
    /// One small file per page result, named by its key: a BLAKE3 hash of the file's bytes,
    /// the page, the render settings and the recogniser's [`super::Recognizer::cache_id`]
    /// (engine, model, OS and crate versions, options). An entry that doesn't parse is deleted
    /// and the page recognised again. Call it from a worker thread.
    #[derive(Clone, Debug)]
    pub struct OcrCache {
        store: Store,
    }

    impl OcrCache {
        /// The default bound: about 1,000 dense pages.
        pub const DEFAULT_MAX_BYTES: u64 = 128 << 20;

        pub fn new(dir: impl Into<PathBuf>, max_bytes: u64) -> Self {
            Self { store: Store::new(dir, FORMAT, max_bytes, None) }
        }

        pub fn dir(&self) -> &Path {
            self.store.dir()
        }

        /// The cache folder an app with this id uses ([`crate::store::app_cache_dir`]), then
        /// `ocr` inside.
        pub fn default_dir(app_id: &str) -> Option<PathBuf> {
            crate::store::app_cache_dir(app_id).map(|d| d.join("ocr"))
        }

        /// The key of one page's result.
        pub(crate) fn key(file: &[u8; 32], page: usize, settings: &str, recognizer: &str) -> String {
            let mut h = blake3::Hasher::new();
            h.update(FORMAT.as_bytes());
            h.update(file);
            h.update(&(page as u64).to_le_bytes());
            h.update(settings.as_bytes());
            h.update(&[0]);
            h.update(recognizer.as_bytes());
            h.finalize().to_hex().to_string()
        }

        /// The stored result for `key`, if there is a sound one.
        pub fn get(&self, key: &str) -> Option<OcrPage> {
            let page = serde_json::from_str(&self.store.get(key)?).ok();
            if page.is_none() {
                self.store.remove(key);
            }
            page
        }

        /// Store a result. Failures are ignored: the cache only ever saves work.
        pub fn put(&self, key: &str, page: &OcrPage) {
            if let Ok(json) = serde_json::to_string(page) {
                self.store.put(key, &json);
            }
        }
    }
}

#[cfg(feature = "ocr")]
pub use engine::OcrEngine;

#[cfg(feature = "ocr")]
mod engine {
    use super::{OcrLine, OcrPage, OcrWord, Recognizer};
    use crate::error::{Error, ErrorKind, Result};
    use crate::geom::{Point, Quad};
    use crate::render::{Bitmap, CancelToken};
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// The `reader-ocr` crate as a [`Recognizer`]: Apple Vision on macOS and iOS, PP-OCR
    /// elsewhere (and as Apple's fallback when its models are installed).
    #[derive(Clone)]
    pub struct OcrEngine {
        ocr: reader_ocr::Ocr,
        options: reader_ocr::OcrOptions,
    }

    impl OcrEngine {
        /// The platform's default engines; `models_dir` holds PP-OCR models (default
        /// `$READER_OCR_MODELS` or `~/.cache/reader-ocr/models`). `languages` are BCP-47 tags
        /// (empty: automatic); `fast` trades accuracy for speed.
        pub fn platform_default(models_dir: Option<&Path>, languages: Vec<String>, fast: bool) -> Result<Self> {
            let ocr = reader_ocr::Ocr::platform_default(models_dir).map_err(|e| Error::new(ErrorKind::Unsupported, e.to_string()))?;
            let options = reader_ocr::OcrOptions {
                languages,
                quality: if fast { reader_ocr::Quality::Fast } else { reader_ocr::Quality::Accurate },
                ..Default::default()
            };
            Ok(Self { ocr, options })
        }

        /// Use this engine (`"vision"`, `"paddle"`) instead of the platform default.
        pub fn with_engine(mut self, id: Option<String>) -> Self {
            self.options.engine = id;
            self
        }

        /// Look for text at no more than `side` pixels on the image's longest side (PP-OCR's).
        pub fn with_detect_max_side(mut self, side: u32) -> Self {
            self.options.detect_max_side = Some(side);
            self
        }

    }

    impl Recognizer for OcrEngine {
        fn recognize(&self, image: &Bitmap, cancel: &CancelToken) -> Result<OcrPage> {
            let img = reader_ocr::ImageRef::new(&image.data, image.width, image.height, image.width as usize * 4)
                .map_err(|e| Error::new(ErrorKind::InvalidArgument, e.to_string()))?;
            let inv = image.page_to_pixel.invert().ok_or_else(|| Error::new(ErrorKind::InvalidArgument, "singular page transform"))?;
            let t = reader_ocr::Affine { a: inv.a, b: inv.b, c: inv.c, d: inv.d, e: inv.e, f: inv.f };
            let req = reader_ocr::OcrRequest::new(img).with_transform(t).with_options(self.options.clone());
            // Bridge our cancel flag to the OCR crate's token.
            let token = reader_ocr::CancelToken::new();
            let done = Arc::new(AtomicBool::new(false));
            let watcher = {
                let (token, done, cancel) = (token.clone(), done.clone(), cancel.clone());
                std::thread::spawn(move || {
                    while !done.load(Ordering::Acquire) {
                        if cancel.is_cancelled() {
                            token.cancel();
                            return;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(15));
                    }
                })
            };
            let layer = self.ocr.recognize_cancellable(&req, &token);
            done.store(true, Ordering::Release);
            let _ = watcher.join();
            let layer = layer.map_err(|e| match e {
                reader_ocr::OcrError::Cancelled => Error::cancelled(),
                e => Error::new(ErrorKind::Unsupported, format!("OCR failed: {e}")),
            })?;
            let quad = |q: &reader_ocr::Quad| Quad { points: q.0.map(|p| Point::new(p.x, p.y)) };
            let mut lines = Vec::new();
            for (bi, block) in layer.blocks.iter().enumerate() {
                for l in &block.lines {
                    lines.push(OcrLine {
                        words: l.words.iter().map(|w| OcrWord { text: w.text.clone(), quad: quad(&w.quad), confidence: w.confidence }).collect(),
                        rtl: matches!(l.direction, reader_ocr::Direction::Rtl),
                        hyphenated: l.hyphenated,
                        block: bi as u32,
                    });
                }
            }
            Ok(OcrPage { lines, engine: layer.engine.clone(), regions: Vec::new(), ms: 0.0 })
        }

        fn cache_id(&self) -> Option<String> {
            self.ocr.fingerprint(&self.options).ok()
        }
    }
}
