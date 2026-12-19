//! Flate images repacked with a PNG predictor chosen row by row, as PNG itself does: a row of an
//! image usually differs little from the one above it or the pixel to its left, and Flate alone
//! sees none of that. A scanner's colour pages went from 0.973 of the file to 0.743.
//!
//! Which form to pack is decided before the stream is packed: the first megabyte of samples is
//! packed both ways at the cheapest Flate level and neither kept (`choose`), then only the way
//! that came out smaller is packed in earnest. Packing whole images both ways and keeping the
//! smaller cost 1.8 times the save's processor time for a percent, a level-9 deflate of an image's
//! samples being most of what a compressing save does, and counting bytes instead of packing them
//! chose wrongly where Flate's matching decides it. Prediction is row-local, so a pass holds four
//! rows rather than the whole image: a 500-page book's images are 3.9 MB of samples each, stored
//! as 37 KB.

use super::obj::{Dict, Obj, Ref};
use std::io::{Read, Write};

/// What an image's samples look like: the row length, how many bytes a pixel takes for the
/// predictor's purposes, the number of rows, and whether the stored bytes already carry one.
pub(crate) struct Shape {
    pub row_bytes: usize,
    pub bytes_per_pixel: usize,
    pub rows: usize,
    pub predicted: bool,
}

/// The longest row of samples repacked (see `shape`).
const MAX_ROW_BYTES: usize = 4 << 20;

/// How many samples a pixel of this colour space holds, or none when it can't be told.
fn components(o: &Obj, fetch: &dyn Fn(Ref) -> Option<Obj>, depth: u8) -> Option<usize> {
    if depth > 4 {
        return None;
    }
    match o {
        Obj::Ref(r) => components(&fetch(*r)?, fetch, depth + 1),
        Obj::Name(n) => match n.as_slice() {
            b"DeviceGray" | b"CalGray" | b"G" => Some(1),
            b"DeviceRGB" | b"CalRGB" | b"RGB" => Some(3),
            b"DeviceCMYK" | b"CMYK" => Some(4),
            _ => None,
        },
        Obj::Array(a) => match a.first()?.as_name()? {
            b"Indexed" | b"I" | b"Separation" | b"CalGray" => Some(1),
            b"CalRGB" | b"Lab" => Some(3),
            b"ICCBased" => {
                let s = match a.get(1)? {
                    Obj::Ref(r) => fetch(*r)?,
                    o => o.clone(),
                };
                s.as_dict()?.get(b"N")?.as_f64().map(|n| n as usize).filter(|n| (1..=4).contains(n))
            }
            b"DeviceN" => match a.get(1)? {
                Obj::Ref(r) => fetch(*r)?.as_array().map(|v| v.len()),
                o => o.as_array().map(|v| v.len()),
            },
            _ => None,
        },
        _ => None,
    }
}

/// The shape of a stream that may be repacked this way: an eight-bit image, its colour space
/// known, and either no predictor or a PNG one (which is undone first). A TIFF predictor, other
/// bit depths and anything whose colour space can't be read are left alone.
pub(crate) fn shape(d: &Dict, fetch: &dyn Fn(Ref) -> Option<Obj>) -> Option<Shape> {
    if d.name(b"Subtype") != Some(b"Image") || matches!(d.get(b"ImageMask"), Some(Obj::Bool(true))) {
        return None;
    }
    // Only a stream already compressed, never one stored with no filter: that is the image the
    // lossy levels re-encode as a JPEG, and a predictor can pack flat artwork smaller than any
    // JPEG of it, which would leave Lossless smaller than Balanced. No file of the corpus stores
    // an eight-bit image unfiltered, so this costs nothing measured.
    if !d.has(b"Filter") {
        return None;
    }
    let num = |k: &[u8]| d.get(k).and_then(|v| v.as_f64()).map(|v| v as i64);
    if num(b"BitsPerComponent") != Some(8) {
        return None;
    }
    let parms = match d.get(b"DecodeParms") {
        None | Some(Obj::Null) => None,
        Some(Obj::Dict(p)) => Some(p.clone()),
        Some(Obj::Array(a)) if a.len() == 1 => match &a[0] {
            Obj::Null => None,
            Obj::Dict(p) => Some(p.clone()),
            _ => return None,
        },
        _ => return None,
    };
    let predictor = parms.as_ref().and_then(|p| p.get(b"Predictor")).and_then(|v| v.as_f64()).unwrap_or(1.0) as i64;
    if predictor != 1 && predictor < 10 {
        return None;
    }
    let comps = components(d.get(b"ColorSpace")?, fetch, 0)?;
    let (w, h) = (num(b"Width")?, num(b"Height")?);
    if w <= 0 || h <= 0 {
        return None;
    }
    // A predictor's own row length may differ from the image's, and then the rows wouldn't line
    // up: such a stream stays as it is.
    if let Some(p) = &parms {
        let cols = p.get(b"Columns").and_then(|v| v.as_f64()).unwrap_or(1.0) as i64;
        let pc = p.get(b"Colors").and_then(|v| v.as_f64()).unwrap_or(1.0) as i64;
        let pb = p.get(b"BitsPerComponent").and_then(|v| v.as_f64()).unwrap_or(8.0) as i64;
        if predictor >= 10 && (cols != w || pc != comps as i64 || pb != 8) {
            return None;
        }
    }
    // `walk` sizes four row buffers from the header before a byte of the stream is read: a crafted
    // /Width made them gigabytes, or more than can be asked for, and a colour space of no
    // components made rows of nothing to walk without end. 4 MB is a CMYK row 2^20 pixels wide,
    // a 1,200 dpi image 74 feet wide.
    let row_bytes = usize::try_from(w).ok()?.checked_mul(comps).filter(|rb| (1..=MAX_ROW_BYTES).contains(rb))?;
    Some(Shape { row_bytes, bytes_per_pixel: comps, rows: usize::try_from(h).ok()?, predicted: predictor >= 10 })
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = a as i16 + b as i16 - c as i16;
    let (pa, pb, pc) = ((p - a as i16).abs(), (p - b as i16).abs(), (p - c as i16).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// One sample filtered by `f`, against the pixel to its left (`a`), the one above (`b`) and the
/// one above that one (`c`).
fn filtered(f: u8, v: u8, a: u8, b: u8, c: u8) -> u8 {
    match f {
        1 => v.wrapping_sub(a),
        2 => v.wrapping_sub(b),
        3 => v.wrapping_sub(((a as u16 + b as u16) / 2) as u8),
        4 => v.wrapping_sub(paeth(a, b, c)),
        _ => v,
    }
}

/// Every fourth sample is enough to tell the filters apart, and the row is then filtered once
/// rather than five times: choosing over every sample of the row cost a fifth of the save's time
/// and gained at most a quarter of a percent of a file.
const STRIDE: usize = 4;

/// The filter whose bytes come out smallest in sum, as libpng chooses: the nearer a byte is to
/// zero the less Flate spends on it. Writes the filtered row into `out` and returns its number.
fn filter_row(cur: &[u8], up: &[u8], bpp: usize, out: &mut [u8]) -> u8 {
    let at = |row: &[u8], x: usize| if x < row.len() { row[x] } else { 0 };
    let mut best = (u64::MAX, 0u8);
    for f in 0..5u8 {
        let mut sum = 0u64;
        let mut x = 0;
        while x < cur.len() {
            let a = if x >= bpp { cur[x - bpp] } else { 0 };
            let (b, c) = (at(up, x), if x >= bpp { at(up, x - bpp) } else { 0 });
            sum += (filtered(f, cur[x], a, b, c) as i8).unsigned_abs() as u64;
            x += STRIDE;
        }
        best = best.min((sum, f));
    }
    let f = best.1;
    for x in 0..cur.len() {
        let a = if x >= bpp { cur[x - bpp] } else { 0 };
        let (b, c) = (at(up, x), if x >= bpp { at(up, x - bpp) } else { 0 });
        out[x] = filtered(f, cur[x], a, b, c);
    }
    f
}

/// Counts what is written to it and keeps none of it: a trial packing only needs its length.
struct Counter(u64);

impl Write for Counter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 += buf.len() as u64;
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// `stored` (Flate-compressed when `flate`) packed the better of two ways, and the predictor's
/// parameters when that is the way chosen; none when neither is worth writing.
pub(crate) fn repack(stored: &[u8], flate: bool, s: &Shape, level: u32) -> Option<(Vec<u8>, Option<Dict>)> {
    let predict = choose(stored, flate, s)?;
    // A stream stored with no predictor packs as it stands in the save's own recompression, which
    // is those same bytes for one deflate less: it is only worth taking over to filter the rows.
    if !predict && !s.predicted {
        return None;
    }
    let packed = pack(stored, flate, s, level, predict)?;
    let parms = predict.then(|| {
        let mut p = Dict::new();
        p.set("Predictor", Obj::Int(15));
        p.set("Colors", Obj::Int(s.bytes_per_pixel as i64));
        p.set("BitsPerComponent", Obj::Int(8));
        p.set("Columns", Obj::Int((s.row_bytes / s.bytes_per_pixel) as i64));
        p
    });
    (packed.len() + 16 < stored.len()).then_some((packed, parms))
}

/// How many samples the trial packs before it decides. A megabyte is a 600 by 600 colour page:
/// enough for the two forms to separate, and a fraction of a scanned page's. Four megabytes chose
/// a little better on two files of the corpus (half a percent) and cost a tenth more time.
const TRIAL_BYTES: usize = 1 << 20;

/// The deepest Flate level the filtered samples are packed at (see `pack`).
const FILTERED_LEVEL: u32 = 7;

/// Packs the first rows both ways at the cheapest level, keeping neither: which way comes out
/// smaller. Level 1 packs several times faster than level 9 and puts the two in the same order,
/// both having Flate's matching behind them, where counting bytes alone does not: a 500-page
/// book's images pack 8% smaller unfiltered, and their entropy says otherwise.
///
/// Rows of one colour throughout (a scan's blank margin) go to neither: they pack to nothing
/// either way and would decide an image by its edge.
fn choose(stored: &[u8], flate: bool, s: &Shape) -> Option<bool> {
    let cheap = flate2::Compression::new(1);
    let mut plain = flate2::write::ZlibEncoder::new(Counter(0), cheap);
    let mut rows = flate2::write::ZlibEncoder::new(Counter(0), cheap);
    let mut failed = false;
    let mut fed = 0usize;
    walk(stored, flate, s, |cur, up, bpp, out| {
        if fed >= TRIAL_BYTES {
            return false;
        }
        if cur.iter().all(|&v| v == cur[0]) {
            return true;
        }
        let f = filter_row(cur, up, bpp, out);
        failed |= plain.write_all(cur).is_err();
        failed |= rows.write_all(&[f]).and_then(|()| rows.write_all(&out[..cur.len()])).is_err();
        fed += cur.len();
        true
    })?;
    if failed {
        return None;
    }
    let (rows, plain) = (rows.finish().ok()?.0, plain.finish().ok()?.0);
    // Nothing to tell them apart (a blank image): leave the stream to the save's own packing.
    (plain > 0).then_some(rows < plain)
}

/// Walks the samples once and packs each row, filtered afresh when `predict`.
fn pack(stored: &[u8], flate: bool, s: &Shape, level: u32, predict: bool) -> Option<Vec<u8>> {
    // A level-9 deflate of filtered samples thrashes Flate's match chains: a scanner's colour
    // pages cost 19.8 seconds of processor time at 9 and 3.9 at 7, for 8% more. Samples written as
    // they are don't, and deep matching is what earns their place, so they keep the level asked for.
    let level = if predict { level.min(FILTERED_LEVEL) } else { level };
    let mut enc = flate2::write::ZlibEncoder::new(Vec::with_capacity(64 << 10), flate2::Compression::new(level.clamp(1, 9)));
    let mut failed = false;
    walk(stored, flate, s, |cur, up, bpp, out| {
        let r = if predict {
            let f = filter_row(cur, up, bpp, out);
            enc.write_all(&[f]).and_then(|()| enc.write_all(&out[..cur.len()]))
        } else {
            enc.write_all(cur)
        };
        failed |= r.is_err();
        true
    })?;
    if failed {
        return None;
    }
    enc.finish().ok()
}

/// Reads `stored` a row at a time, undoing the source's own predictor as it goes, and hands each
/// row of samples to `each` with the row above it and a buffer to work in. `each` returning false
/// stops the walk, so a trial reads no more of the stream than it needs.
fn walk(stored: &[u8], flate: bool, s: &Shape, mut each: impl FnMut(&[u8], &[u8], usize, &mut [u8]) -> bool) -> Option<()> {
    let (rb, bpp) = (s.row_bytes, s.bytes_per_pixel);
    let mut src: Box<dyn Read> = if flate { Box::new(flate2::read::ZlibDecoder::new(stored)) } else { Box::new(stored) };
    let mut read = vec![0u8; if s.predicted { rb + 1 } else { rb }];
    let mut cur = vec![0u8; rb];
    let mut up = vec![0u8; rb];
    let mut out = vec![0u8; rb];
    for y in 0..s.rows {
        src.read_exact(&mut read).ok()?;
        if s.predicted {
            let f = read[0];
            if f > 4 {
                return None;
            }
            for x in 0..rb {
                let a = if x >= bpp { cur[x - bpp] } else { 0 };
                let (b, c) = (if y > 0 { up[x] } else { 0 }, if y > 0 && x >= bpp { up[x - bpp] } else { 0 });
                let v = read[x + 1];
                cur[x] = match f {
                    1 => v.wrapping_add(a),
                    2 => v.wrapping_add(b),
                    3 => v.wrapping_add(((a as u16 + b as u16) / 2) as u8),
                    4 => v.wrapping_add(paeth(a, b, c)),
                    _ => v,
                };
            }
        } else {
            cur.copy_from_slice(&read);
        }
        let more = each(&cur, if y > 0 { &up } else { &[] }, bpp, &mut out);
        std::mem::swap(&mut up, &mut cur);
        if !more {
            return Some(());
        }
    }
    Some(())
}
