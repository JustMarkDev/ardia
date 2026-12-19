//! Text recognition for image content in PDFs (scans, screenshots, figures).
//!
//! Give it an RGBA image, optionally a transform from image pixels to page
//! space, and options; get back a [`TextLayer`] of blocks, lines and words in
//! reading order, each with a quad and a confidence, ready for text selection
//! and copy. No UI dependencies.
//!
//! ```no_run
//! use reader_ocr::{Ocr, OcrRequest, OcrOptions, ImageRef};
//! # let (rgba, w, h) = (vec![255u8; 4 * 100 * 100], 100, 100);
//! let ocr = Ocr::platform_default(None)?;
//! let image = ImageRef::new(&rgba, w, h, w as usize * 4)?;
//! let layer = ocr.recognize(&OcrRequest::new(image))?;
//! println!("{}", layer.text());
//! # Ok::<(), reader_ocr::OcrError>(())
//! ```

mod cancel;
mod engine;
mod geom;
mod hash;
mod image;
mod layout;
mod refine;
mod types;

#[cfg(feature = "paddle")]
pub mod paddle;

#[cfg(all(feature = "vision", target_vendor = "apple"))]
pub mod vision;

#[cfg(all(feature = "windows", windows))]
pub mod windows;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

pub use cancel::CancelToken;
pub use engine::{Engine, RawLine, RawWord};
pub use geom::Affine;
pub use hash::{cache_key, image_hash};
pub use image::{GrayImage, ImageRef, OwnedImage, PixelRect};
pub use types::*;

/// Speed/quality trade-off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    /// Lower resolution detection and faster models. For a first quick pass.
    Fast,
    /// Best results.
    #[default]
    Accurate,
}

/// OCR options.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OcrOptions {
    /// BCP-47 language tags in order of preference (`"en"`, `"de"`,
    /// `"zh-Hans"`, `"ja"`, `"ar"`, ...). Empty means detect automatically.
    pub languages: Vec<String>,
    pub quality: Quality,
    /// Only recognise inside this rectangle, in image pixels.
    pub region: Option<Rect>,
    /// Words below this confidence are dropped. Lines whose words all go are
    /// dropped. This is what keeps photos and charts free of phantom text.
    pub min_confidence: f32,
    /// Force an engine by id (`"vision"`, `"paddle"`). `None` picks the
    /// platform default for the requested languages.
    pub engine: Option<String>,
    /// Snap word and line boxes to the visible glyphs.
    pub refine_boxes: bool,
    /// Detect pages rotated by 90/180/270 degrees.
    pub detect_orientation: bool,
    /// Return nothing for blank images (empty paper, a few specks) without
    /// running the recogniser ([`GrayImage::is_blank`]).
    pub skip_blank: bool,
    /// The longest side PP-OCR looks for text at (its detector's input), in pixels; none: its
    /// own for the quality (`PaddleConfig`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detect_max_side: Option<u32>,
}

impl Default for OcrOptions {
    fn default() -> Self {
        OcrOptions {
            languages: Vec::new(),
            quality: Quality::Accurate,
            region: None,
            min_confidence: 0.5,
            engine: None,
            refine_boxes: true,
            detect_orientation: true,
            skip_blank: true,
            detect_max_side: None,
        }
    }
}

/// One OCR job: an image, an optional pixel-to-page transform, and options.
#[derive(Clone, Debug)]
pub struct OcrRequest<'a> {
    pub image: ImageRef<'a>,
    pub transform: Option<Affine>,
    pub options: OcrOptions,
}

impl<'a> OcrRequest<'a> {
    pub fn new(image: ImageRef<'a>) -> Self {
        OcrRequest { image, transform: None, options: OcrOptions::default() }
    }
    pub fn with_transform(mut self, t: Affine) -> Self {
        self.transform = Some(t);
        self
    }
    pub fn with_options(mut self, o: OcrOptions) -> Self {
        self.options = o;
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum OcrError {
    InvalidImage(String),
    /// No engine is available for the request (e.g. models not found).
    NoEngine(String),
    /// A model failed to load or run.
    Model(String),
    /// The platform OCR API failed.
    Platform(String),
    Cancelled,
}

impl std::fmt::Display for OcrError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OcrError::InvalidImage(s) => write!(f, "invalid image: {s}"),
            OcrError::NoEngine(s) => write!(f, "no OCR engine: {s}"),
            OcrError::Model(s) => write!(f, "model error: {s}"),
            OcrError::Platform(s) => write!(f, "platform OCR error: {s}"),
            OcrError::Cancelled => write!(f, "cancelled"),
        }
    }
}

impl std::error::Error for OcrError {}

/// Image pixels per mm, from the pixel-to-page transform (page space in
/// points). With no transform, 100 dpi: the lowest likely resolution, which
/// makes every mark count as larger, so the blank check is at its most cautious.
fn px_per_mm(transform: Option<Affine>) -> f32 {
    let px_per_pt = match transform {
        Some(t) => {
            let s = (t.a * t.d - t.b * t.c).abs().sqrt();
            if s > 0.0 { 1.0 / s } else { 100.0 / 72.0 }
        }
        None => 100.0 / 72.0,
    };
    px_per_pt * 72.0 / 25.4
}

fn wants_cjk(langs: &[String]) -> bool {
    langs.iter().any(|l| matches!(l.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase().as_str(), "zh" | "ja" | "ko" | "yue"))
}

/// Where model files live by default: `$READER_OCR_MODELS`, else
/// `~/.cache/reader-ocr/models`. Apps should pass their own bundle path.
pub fn default_models_dir() -> PathBuf {
    models_dir_from(
        std::env::var_os("READER_OCR_MODELS").as_deref(),
        std::env::var_os("HOME").as_deref(),
        std::env::var_os("USERPROFILE").as_deref(),
    )
}

/// The rule [`default_models_dir`] applies, as a function of the variables, so a test can check
/// it without setting process-wide ones. Windows' profile folder is `USERPROFILE`; a shell
/// (MSYS, Cygwin, an IDE, WSL's interop) may set `HOME` to another folder, and the app that
/// fetches the models and the recogniser that reads them must agree on one.
fn models_dir_from(override_dir: Option<&OsStr>, home: Option<&OsStr>, userprofile: Option<&OsStr>) -> PathBuf {
    if let Some(p) = override_dir {
        return PathBuf::from(p);
    }
    #[cfg(windows)]
    let home = userprofile.or(home);
    #[cfg(not(windows))]
    let home = home.or(userprofile);
    home.map_or_else(|| PathBuf::from("."), PathBuf::from).join(".cache/reader-ocr/models")
}

/// The OCR front end: a list of engines in order of preference, plus the
/// shared post-processing (filtering, box refinement, layout, transform).
#[derive(Clone, Default)]
pub struct Ocr {
    engines: Vec<Arc<dyn Engine>>,
}

impl Ocr {
    pub fn new() -> Self {
        Ocr { engines: Vec::new() }
    }

    /// Add an engine. Engines added first are preferred.
    pub fn with_engine(mut self, e: impl Engine + 'static) -> Self {
        self.engines.push(Arc::new(e));
        self
    }

    pub fn push_engine(&mut self, e: Arc<dyn Engine>) {
        self.engines.push(e);
    }

    pub fn engines(&self) -> impl Iterator<Item = &dyn Engine> {
        self.engines.iter().map(|e| e.as_ref())
    }

    /// The default set for this platform (see the README for why):
    /// Apple Vision first on macOS/iOS, then PP-OCR if its models are in
    /// `models_dir` (default [`default_models_dir`]).
    pub fn platform_default(models_dir: Option<&Path>) -> Result<Ocr, OcrError> {
        #[allow(unused_mut)]
        let mut ocr = Ocr::new();
        #[cfg(all(feature = "vision", target_vendor = "apple"))]
        ocr.push_engine(Arc::new(vision::VisionEngine::new()));
        #[allow(unused_mut)]
        let mut missing: Option<OcrError> = None;
        #[cfg(feature = "paddle")]
        {
            let dir = models_dir.map(Path::to_path_buf).unwrap_or_else(default_models_dir);
            match paddle::PaddleEngine::from_models_dir(&dir) {
                Ok(p) => ocr.push_engine(Arc::new(p)),
                Err(e) => missing = Some(e),
            }
        }
        // Windows' own recognizer comes after PP-OCR, which reads bad scans, turned pages and more
        // languages far better (the benchmark's word F1 on an i5-10210U: hard scans 78 against
        // 98.5%, pages turned 90-270 degrees 25 against 99.8%; CJK and Arabic only with Windows'
        // optional language features), though 10-25x slower and at 4x the memory. Without
        // PP-OCR's models it's that or none.
        #[cfg(all(feature = "windows", windows))]
        if windows::WindowsEngine::available() {
            ocr.push_engine(Arc::new(windows::WindowsEngine::new()));
        }
        let _ = models_dir;
        if ocr.engines.is_empty() {
            return Err(missing.unwrap_or_else(|| OcrError::NoEngine("no engine compiled in for this platform".into())));
        }
        Ok(ocr)
    }

    /// The engine a request would use.
    pub fn pick(&self, options: &OcrOptions) -> Result<&Arc<dyn Engine>, OcrError> {
        if let Some(id) = &options.engine {
            return self
                .engines
                .iter()
                .find(|e| e.id() == id || e.name() == *id)
                .ok_or_else(|| OcrError::NoEngine(format!("engine {id:?} not available")));
        }
        self.engines
            .iter()
            .find(|e| e.supports(&options.languages))
            .ok_or_else(|| OcrError::NoEngine(format!("no engine supports {:?}", options.languages)))
    }

    /// Everything that decides what a request with `options` returns, apart from the
    /// image: this crate's version, the engine it would use, its model and version (the OS
    /// for Vision) and the options. For caches of results.
    pub fn fingerprint(&self, options: &OcrOptions) -> Result<String, OcrError> {
        let e = self.pick(options)?;
        Ok(format!("{}/{}|{}|{}", env!("CARGO_PKG_VERSION"), e.name_for(options), e.version(), serde_json::to_string(options).unwrap_or_default()))
    }

    /// Cache key for this request with the engine it would use.
    pub fn cache_key(&self, req: &OcrRequest<'_>) -> Result<String, OcrError> {
        let e = self.pick(&req.options)?;
        Ok(cache_key(&image_hash(&req.image), &req.options, &e.name_for(&req.options)))
    }

    pub fn recognize(&self, req: &OcrRequest<'_>) -> Result<TextLayer, OcrError> {
        self.recognize_cancellable(req, &CancelToken::new())
    }

    pub fn recognize_cancellable(&self, req: &OcrRequest<'_>, cancel: &CancelToken) -> Result<TextLayer, OcrError> {
        let engine = self.pick(&req.options)?.clone();
        let image = req.image;
        let opts = &req.options;
        let region = match opts.region {
            Some(r) => {
                let x0 = r.x.max(0.0).floor() as u32;
                let y0 = r.y.max(0.0).floor() as u32;
                let x1 = (r.right().ceil() as u32).min(image.width());
                let y1 = (r.bottom().ceil() as u32).min(image.height());
                if x1 <= x0 || y1 <= y0 {
                    return Err(OcrError::InvalidImage("region is outside the image".into()));
                }
                PixelRect { x: x0, y: y0, width: x1 - x0, height: y1 - y0 }
            }
            None => PixelRect { x: 0, y: 0, width: image.width(), height: image.height() },
        };
        let sub = image.crop(region);
        let mut engine = engine;
        // One grayscale copy serves the blank check and box refinement.
        let gray = sub.to_gray();
        let blank = opts.skip_blank && gray.is_blank(px_per_mm(req.transform));
        let mut raw = if blank { Vec::new() } else { engine.recognize(sub, opts, cancel)? };
        cancel.check()?;
        // Vision cannot read vertical CJK and returns nothing for it. When the
        // caller says the page is Chinese, Japanese or Korean, try the next
        // engine that supports the request.
        if raw.is_empty() && !blank && opts.engine.is_none() && wants_cjk(&opts.languages)
            && let Some(next) = self.engines.iter().find(|e| !Arc::ptr_eq(e, &engine) && e.supports(&opts.languages)) {
                engine = next.clone();
                raw = engine.recognize(sub, opts, cancel)?;
                cancel.check()?;
            }
        Ok(finish_text_layer(image, opts.refine_boxes.then_some(&gray), region, raw, opts, req.transform, engine.name_for(opts)))
    }
}

/// Filter and refine recognised lines, move them into `image`'s space from the cropped
/// `region`, lay them out into blocks and build the layer, mapping quads through `transform`
/// when given.
pub fn finish_text_layer(image: ImageRef<'_>, gray: Option<&GrayImage>, region: PixelRect, raw: Vec<RawLine>, options: &OcrOptions, transform: Option<Affine>, engine: String) -> TextLayer {
    let lines = refine::finish_lines(raw, gray, options.min_confidence);
    let offset = Point::new(region.x as f32, region.y as f32);
    let lines = lines
        .into_iter()
        .map(|mut l| {
            let shift = |p: Point| Point::new(p.x + offset.x, p.y + offset.y);
            l.quad = l.quad.map(shift);
            for w in &mut l.words {
                w.quad = w.quad.map(shift);
            }
            l
        })
        .collect();
    let blocks = layout::build_blocks(lines);
    let mut layer = TextLayer {
        schema: SCHEMA_VERSION,
        engine,
        width: image.width(),
        height: image.height(),
        space: Space::Image,
        transform: None,
        blocks,
    };
    if let Some(t) = transform {
        layer = layer.with_transform(t);
    }
    layer
}

impl TextLayer {
    /// Map every quad through `t` (image pixels to page space). Only valid on
    /// a layer in image space.
    pub fn with_transform(mut self, t: Affine) -> TextLayer {
        if self.space == Space::Page {
            return self;
        }
        for b in &mut self.blocks {
            b.quad = b.quad.map(|p| t.apply(p));
            for l in &mut b.lines {
                l.quad = l.quad.map(|p| t.apply(p));
                for w in &mut l.words {
                    w.quad = w.quad.map(|p| t.apply(p));
                }
            }
        }
        self.space = Space::Page;
        self.transform = Some(t);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::models_dir_from;
    use std::ffi::OsStr;
    use std::path::PathBuf;

    /// The models go where reader-ocr reads them: `$READER_OCR_MODELS` first, then the profile
    /// folder (`USERPROFILE` on Windows, `HOME` elsewhere), the same function the app's
    /// downloader calls. A shell's `HOME` differs from `USERPROFILE` on Windows (the bug: the app
    /// downloaded into one and the recogniser looked in the other, so it found no models).
    #[test]
    fn models_dir_precedence_matches_the_recogniser() {
        let home = OsStr::new("/home/person");
        let profile = OsStr::new("/profile/person");
        let tail = PathBuf::from(".cache/reader-ocr/models");
        assert_eq!(models_dir_from(Some(OsStr::new("/models")), Some(home), Some(profile)), PathBuf::from("/models"));
        #[cfg(windows)]
        assert_eq!(models_dir_from(None, Some(home), Some(profile)), PathBuf::from(profile).join(&tail));
        #[cfg(not(windows))]
        assert_eq!(models_dir_from(None, Some(home), Some(profile)), PathBuf::from(home).join(&tail));
        // The other is the fallback when the platform's own isn't set.
        #[cfg(windows)]
        assert_eq!(models_dir_from(None, Some(home), None), PathBuf::from(home).join(&tail));
        #[cfg(not(windows))]
        assert_eq!(models_dir_from(None, None, Some(profile)), PathBuf::from(profile).join(&tail));
    }

    #[test]
    fn cache_key_preserves_language_preference_order() {
        let a = crate::OcrOptions { languages: vec!["de".into(), "en".into()], ..Default::default() };
        let b = crate::OcrOptions { languages: vec!["en".into(), "de".into()], ..Default::default() };
        assert_ne!(crate::cache_key("img", &a, "windows"), crate::cache_key("img", &b, "windows"));
    }
}
