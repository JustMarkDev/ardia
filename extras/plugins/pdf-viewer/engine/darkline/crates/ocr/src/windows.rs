//! Windows engine: `Windows.Media.Ocr`, the recognizer in Windows 10 and 11. No models to ship;
//! it reads the languages whose OCR component is installed (the user's display languages, as a
//! rule) and gives lines and words with boxes, without confidences.

use std::sync::OnceLock;

use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::core::HSTRING;

use crate::engine::{Engine, RawLine, RawWord};
use crate::types::{Quad, Rect};
use crate::{CancelToken, ImageRef, OcrError, OcrOptions};

/// What every word scores, as Windows reports none: above the bar for one- and two-letter lines
/// (0.8 with the default minimum), below the one that lets mostly-symbol lines through (0.9), so
/// the shared phantom-text filtering still applies.
const CONFIDENCE: f32 = 0.85;

/// The Windows engine. Cheap to create; holds no models.
#[derive(Default)]
pub struct WindowsEngine {
    _private: (),
}

impl WindowsEngine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether Windows can read any language here.
    pub fn available() -> bool {
        !installed().is_empty()
    }
}

fn platform(e: windows::core::Error) -> OcrError {
    OcrError::Platform(e.message())
}

/// BCP-47 tags of the installed recognizers (`en-US`, `de-DE`).
fn installed() -> &'static [String] {
    static LANGS: OnceLock<Vec<String>> = OnceLock::new();
    LANGS.get_or_init(|| {
        OcrEngine::AvailableRecognizerLanguages()
            .map(|v| v.into_iter().filter_map(|l| l.LanguageTag().ok()).map(|t| t.to_string()).collect())
            .unwrap_or_default()
    })
}

/// The installed recognizer for `tag`: the same tag, else one of its language (`de` finds `de-DE`).
fn recognizer_for(tag: &str) -> Option<&'static str> {
    let t = tag.to_ascii_lowercase();
    let primary = t.split(['-', '_']).next().unwrap_or(&t);
    let langs = installed();
    langs
        .iter()
        .find(|l| l.to_ascii_lowercase() == t)
        .or_else(|| langs.iter().find(|l| l.to_ascii_lowercase().split('-').next() == Some(primary)))
        .map(String::as_str)
}

impl Engine for WindowsEngine {
    fn id(&self) -> &str {
        "windows"
    }

    /// The Windows build: the recognizer comes with it.
    fn version(&self) -> String {
        static V: OnceLock<String> = OnceLock::new();
        V.get_or_init(|| {
            let v = windows::System::Profile::AnalyticsInfo::VersionInfo().and_then(|i| i.DeviceFamilyVersion());
            let n: u64 = v.map(|s| s.to_string().parse().unwrap_or(0)).unwrap_or(0);
            format!("{}.{}.{}.{}", n >> 48, (n >> 32) & 0xffff, (n >> 16) & 0xffff, n & 0xffff)
        })
        .clone()
    }

    fn supports(&self, languages: &[String]) -> bool {
        if languages.is_empty() { Self::available() } else { languages.iter().all(|l| recognizer_for(l).is_some()) }
    }

    fn recognize(&self, image: ImageRef<'_>, options: &OcrOptions, cancel: &CancelToken) -> Result<Vec<RawLine>, OcrError> {
        cancel.check()?;
        let engine = match options.languages.iter().find_map(|l| recognizer_for(l)) {
            Some(tag) => OcrEngine::TryCreateFromLanguage(&Language::CreateLanguage(&HSTRING::from(tag)).map_err(platform)?),
            None => OcrEngine::TryCreateFromUserProfileLanguages(),
        }
        .map_err(|_| OcrError::NoEngine("Windows has no OCR language installed for this request".into()))?;
        // Windows reads images up to MaxImageDimension a side: a larger one is averaged down by
        // whole pixels, and the boxes scaled back.
        let max = OcrEngine::MaxImageDimension().map_err(platform)?.max(1);
        let (w, h) = (image.width(), image.height());
        let step = w.max(h).div_ceil(max).max(1);
        let (sw, sh) = (w.div_ceil(step), h.div_ceil(step));
        let mut bgra = Vec::with_capacity(sw as usize * sh as usize * 4);
        for y in 0..sh {
            for x in 0..sw {
                let [r, g, b] = if step == 1 { image.rgb(x, y) } else { average(&image, x * step, y * step, step) };
                bgra.extend_from_slice(&[b, g, r, 255]);
            }
        }
        let writer = DataWriter::new().map_err(platform)?;
        writer.WriteBytes(&bgra).map_err(platform)?;
        let buffer = writer.DetachBuffer().map_err(platform)?;
        drop(bgra);
        let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(&buffer, BitmapPixelFormat::Bgra8, sw as i32, sh as i32, BitmapAlphaMode::Ignore)
            .map_err(platform)?;
        let op = engine.RecognizeAsync(&bitmap).map_err(platform)?;
        let hook = op.clone();
        cancel.on_cancel(move || {
            let _ = hook.Cancel();
        });
        let result = op.join();
        cancel.check()?;
        let result = result.map_err(platform)?;
        let scale = step as f32;
        let mut lines = Vec::new();
        for line in result.Lines().map_err(platform)? {
            let mut words = Vec::new();
            let mut bounds: Option<Rect> = None;
            for word in line.Words().map_err(platform)? {
                let r = word.BoundingRect().map_err(platform)?;
                let rect = Rect { x: r.X * scale, y: r.Y * scale, width: r.Width * scale, height: r.Height * scale };
                bounds = Some(bounds.map_or(rect, |b| b.union(&rect)));
                words.push(RawWord { text: word.Text().map_err(platform)?.to_string(), quad: Quad::from_rect(rect), confidence: CONFIDENCE });
            }
            if let Some(b) = bounds {
                lines.push(RawLine { quad: Quad::from_rect(b), confidence: CONFIDENCE, words });
            }
        }
        Ok(lines)
    }
}

/// The mean colour of the `step` x `step` block at (x, y), clipped to the image.
fn average(image: &ImageRef<'_>, x: u32, y: u32, step: u32) -> [u8; 3] {
    let (mut sum, mut n) = ([0u32; 3], 0u32);
    for yy in y..(y + step).min(image.height()) {
        for xx in x..(x + step).min(image.width()) {
            let p = image.rgb(xx, yy);
            (0..3).for_each(|i| sum[i] += p[i] as u32);
            n += 1;
        }
    }
    sum.map(|s| (s / n.max(1)) as u8)
}
