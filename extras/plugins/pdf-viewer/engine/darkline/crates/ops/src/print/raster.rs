//! Pages as images: our renderer draws pages of the vector job, and each becomes one image on
//! a page of the same size. For Print as image (a printer that mis-draws a file), a low-quality
//! print permission, and pages with a layer hidden for printing. Pages render a few at a time,
//! in bands, and their compressed images go to a spill file, so memory stays bounded whatever
//! the page count.

use crate::edit::{self, stamp::new_stream};
use crate::pdf::{Data, Dict, Obj, StreamObj};
use crate::util::Bytes;
use flate2::write::ZlibEncoder;
use reader_core::{CancelToken, Document, Error, ErrorKind, PixelRect, RenderRequest, Result};
#[cfg(feature = "threads")]
use rayon::prelude::*;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

/// Bytes of RGBA one band holds while it is compressed.
const BAND_BYTES: usize = 16 << 20;
/// Pixels a page image may have (a 1 m map at 300 dpi would be 140 M): past it the page's
/// resolution drops.
const MAX_PIXELS: f64 = 100e6;

struct Image {
    width: u32,
    height: u32,
    gray: bool,
    data: Vec<u8>,
}

/// Rewrite `vector` (a print-ready job) to `out` with `which` pages (0-based) as images.
/// `all`: every page, so the job's vector content is left out entirely.
pub(super) fn pages_as_images(vector: &Path, out: &Path, which: &[usize], dpi: f32, all: bool, warnings: &mut Vec<String>) -> Result<()> {
    let io = |e: std::io::Error| Error::new(ErrorKind::Io, format!("{}: {e}", out.display()));
    let doc = Document::open(vector)?;
    let mut d = edit::open(Arc::new(Bytes::open(vector)?), None, Some(vector))?;
    let (spill_path, spill) = crate::pdf::durable::create_beside(out, "images").map_err(io)?;
    let mut spill = std::io::BufWriter::new(spill);
    let mut placed = Vec::with_capacity(which.len());
    let mut off = 0usize;
    let mut truncated = 0;
    // A few pages at a time: each holds its compressed image until it is spilled. Without
    // `threads` (the browser) each page renders in this thread, one at a time.
    #[cfg(feature = "threads")]
    let batch = rayon::current_num_threads().clamp(1, 4);
    #[cfg(not(feature = "threads"))]
    let batch = 1;
    let r = (|| -> Result<()> {
        for chunk in which.chunks(batch) {
            #[cfg(feature = "threads")]
            let images: Vec<Result<(Image, bool)>> = chunk.par_iter().map(|&p| render(&doc, p, dpi)).collect();
            #[cfg(not(feature = "threads"))]
            let images: Vec<Result<(Image, bool)>> = chunk.iter().map(|&p| render(&doc, p, dpi)).collect();
            for (&p, img) in chunk.iter().zip(images) {
                let (img, cut) = img?;
                truncated += cut as usize;
                spill.write_all(&img.data).map_err(io)?;
                placed.push((p, img.width, img.height, img.gray, off, img.data.len()));
                off += img.data.len();
            }
        }
        spill.flush().map_err(io)?;
        Ok(())
    })();
    drop(spill);
    if let Err(e) = r {
        let _ = std::fs::remove_file(&spill_path);
        return Err(e);
    }
    let shared = Arc::new(Bytes::open(&spill_path)?);
    let _ = std::fs::remove_file(&spill_path);
    for (i, (p, w, h, gray, off, len)) in placed.into_iter().enumerate() {
        d.relax(i);
        let page = d.page(p)?;
        let mut pd = d.get_dict(page).unwrap_or_default();
        let mb = pd.get(b"MediaBox").and_then(|m| edit::rect_of(&d, m)).unwrap_or([0.0, 0.0, 612.0, 792.0]);
        let mut im = Dict::new();
        im.set("Type", Obj::name(b"XObject"));
        im.set("Subtype", Obj::name(b"Image"));
        im.set("Width", Obj::Int(w as i64));
        im.set("Height", Obj::Int(h as i64));
        im.set("ColorSpace", Obj::name(if gray { b"DeviceGray" } else { b"DeviceRGB" }));
        im.set("BitsPerComponent", Obj::Int(8));
        im.set("Filter", Obj::name(b"FlateDecode"));
        let im = d.add(Obj::Stream(Box::new(StreamObj { dict: im, data: Data::Shared { bytes: shared.clone(), off, len } })));
        let content = format!("q {} 0 0 {} {} {} cm /Im0 Do Q\n", super::fmt(mb[2] - mb[0]), super::fmt(mb[3] - mb[1]), super::fmt(mb[0]), super::fmt(mb[1]));
        let c = new_stream(&mut d, content.as_bytes());
        let mut xo = Dict::new();
        xo.set("Im0", im);
        let mut res = Dict::new();
        res.set("XObject", Obj::Dict(xo));
        pd.set("Resources", Obj::Dict(res));
        pd.set("Contents", c);
        pd.remove(b"Group");
        d.set(page, Obj::Dict(pd));
    }
    if all
        && let Some(root) = d.root()
        && let Some(mut cat) = d.get_dict(root)
        && cat.remove(b"OCProperties").is_some()
    {
        d.set(root, Obj::Dict(cat));
    }
    if truncated > 0 {
        warnings.push(format!("{truncated} page(s) stopped drawing at the renderer's limit and print as far as they were drawn"));
    }
    let save = edit::SaveOptions { mode: edit::SaveMode::Rewrite, object_streams: Some(false), new_file: true, ..Default::default() };
    let f = std::fs::File::create(out).map_err(io)?;
    d.save_to(f, &save)?;
    Ok(())
}

/// Page `p` at `dpi`, compressed: grey when nothing on it has colour. Returns whether the
/// renderer stopped at its limit.
fn render(doc: &Document, p: usize, dpi: f32) -> Result<(Image, bool)> {
    let size = doc.page_size(p)?;
    let mut scale = dpi / 72.0;
    let px = size.w as f64 * size.h as f64 * (scale as f64).powi(2);
    if px > MAX_PIXELS {
        scale *= (MAX_PIXELS / px).sqrt() as f32;
    }
    let (w, h) = RenderRequest::full_pixels(size, scale);
    let rows = (BAND_BYTES / (w as usize * 4)).clamp(1, h as usize) as u32;
    let mut rgb = ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
    let mut gray = Some(ZlibEncoder::new(Vec::new(), flate2::Compression::new(6)));
    let mut line = Vec::with_capacity(w as usize * 3);
    let mut cut = false;
    let cancel = CancelToken::new();
    let mut y = 0;
    while y < h {
        let bh = rows.min(h - y);
        let req = RenderRequest::page(p, scale).region(PixelRect::new(0, y, w, bh));
        let b = doc.render(&req, &cancel)?;
        cut |= b.truncated;
        for row in b.data.chunks_exact(b.width as usize * 4) {
            line.clear();
            let mut colour = false;
            for px in row.as_chunks::<4>().0 {
                line.extend_from_slice(&px[..3]);
                colour |= px[0] != px[1] || px[1] != px[2];
            }
            let _ = rgb.write_all(&line);
            if colour {
                gray = None;
            }
            if let Some(g) = &mut gray {
                let luma: Vec<u8> = line.as_chunks::<3>().0.iter().map(|c| c[0]).collect();
                let _ = g.write_all(&luma);
            }
        }
        y += bh;
    }
    let (data, is_gray) = match gray {
        Some(g) => (g.finish().map_err(|e| Error::new(ErrorKind::Io, e.to_string()))?, true),
        None => (rgb.finish().map_err(|e| Error::new(ErrorKind::Io, e.to_string()))?, false),
    };
    Ok((Image { width: w, height: h, gray: is_gray, data }, cut))
}
