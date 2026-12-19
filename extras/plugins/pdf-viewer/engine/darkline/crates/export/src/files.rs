//! Figures' images saved as files beside the output (`<name>_images/image-12.png`, by the image's
//! object; `inline-p3-1.png` for one inline in page 3's content), through `reader-ops`' image
//! extraction: JPEG and JPEG 2000 as stored, anything else as PNG. Named by what they are, not by
//! which page got to them first (pages are read in parallel): the same each run.

use crate::ImageWriter;
use reader_core::Rect;
use reader_ops::inspect::{ExtractMode, Inspector, PixelData};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

/// Images smaller than this on their longer side are icons and rules, not figures.
const MIN_PIXELS: u32 = 32;

pub struct ImageFiles<'a> {
    insp: &'a Inspector,
    /// Where the files go.
    dir: PathBuf,
    /// How the output refers to `dir` (relative to the output's folder).
    href: String,
    /// Each image saved once, by id, even when drawn on many pages.
    saved: Mutex<HashSet<String>>,
    errors: Mutex<Vec<String>>,
}

impl<'a> ImageFiles<'a> {
    /// Save into `dir` (made when the first image is saved); the output refers to it as `href`.
    pub fn new(insp: &'a Inspector, dir: impl Into<PathBuf>, href: impl Into<String>) -> Self {
        Self { insp, dir: dir.into(), href: href.into(), saved: Mutex::new(HashSet::new()), errors: Mutex::new(Vec::new()) }
    }

    /// Files that couldn't be written.
    pub fn errors(&self) -> Vec<String> {
        self.errors.lock().unwrap().clone()
    }
}

fn png(w: u32, h: u32, channels: u8, data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, w, h);
    e.set_color(match channels {
        1 => png::ColorType::Grayscale,
        2 => png::ColorType::GrayscaleAlpha,
        3 => png::ColorType::Rgb,
        _ => png::ColorType::Rgba,
    });
    e.set_depth(png::BitDepth::Eight);
    e.set_compression(png::Compression::Fast);
    let mut wr = e.write_header().map_err(|e| e.to_string())?;
    wr.write_image_data(data).map_err(|e| e.to_string())?;
    wr.finish().map_err(|e| e.to_string())?;
    Ok(out)
}

impl ImageWriter for ImageFiles<'_> {
    fn page_images(&self, page: usize) -> Vec<(Rect, String)> {
        // The page's own images, each read here: whether one is linked mustn't depend on another
        // page having saved it yet. The first page to an image writes its file.
        let Ok(mut r) = self.insp.page_images(page, Some(ExtractMode::Original), &Mutex::new(HashSet::new())) else { return Vec::new() };
        let big: HashSet<String> = r.images.iter().filter(|i| i.width.max(i.height) >= MIN_PIXELS).map(|i| i.id.clone()).collect();
        let mut links: HashMap<String, String> = HashMap::new();
        for (id, px) in std::mem::take(&mut r.pixels) {
            if !big.contains(&id) {
                continue;
            }
            let ext = match &px {
                PixelData::Encoded { ext, .. } => ext,
                PixelData::Raw { .. } => "png",
            };
            let name = match id.split_once(' ') {
                Some((obj, "0")) => format!("image-{obj}.{ext}"),
                Some((obj, generation)) => format!("image-{obj}-{generation}.{ext}"),
                None => format!("{id}.{ext}"),
            };
            if self.saved.lock().unwrap().insert(id.clone()) {
                let bytes = match px {
                    PixelData::Encoded { bytes, .. } => Ok(bytes),
                    PixelData::Raw { width, height, channels, data } => png(width, height, channels, &data),
                };
                let written = bytes.and_then(|b| std::fs::create_dir_all(&self.dir).and_then(|_| std::fs::write(self.dir.join(&name), b)).map_err(|e| e.to_string()));
                if let Err(e) = written {
                    self.errors.lock().unwrap().push(format!("{}: {e}", self.dir.join(&name).display()));
                    continue;
                }
            }
            links.insert(id, format!("{}/{name}", self.href.trim_end_matches('/')));
        }
        r.placements
            .iter()
            .filter_map(|p| {
                let [x0, y0, x1, y1] = p.bbox;
                links.get(&p.image).map(|path| (Rect::new(x0, y0, x1, y1), path.clone()))
            })
            .collect()
    }
}
