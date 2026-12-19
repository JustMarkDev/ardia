//! Compression beyond the lossless rewrite (`options`): images drawn above a resolution, stored
//! without lossy compression, or saved as JPEG at a much finer quality, re-encoded as JPEG.
//! Shared by the CLI's `compress --images` and the app.
//! Reduce File Size (the desktop, the phones, the agent tools) is `reduce`: a level, a checked copy;
//! `reduce_to_target`, the finest copy that fits a size.

use super::{EditDoc, Op, ReplaceImage};
use crate::inspect::{ExtractMode, Inspector, PixelData};
use crate::pdf::{CompressOptions, Data, Obj, Ref, SaveMode, SaveOptions};
use crate::util::{Bytes, par_map};
use reader_core::{CancelToken, Document, Error, ErrorKind, Result};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

/// How a compressed copy is written: a rewrite with object streams, identical streams merged
/// and every Flate stream recompressed at level 9. Lossless.
pub fn options() -> SaveOptions {
    SaveOptions { mode: SaveMode::Rewrite, object_streams: Some(true), compress: Some(CompressOptions { dedupe: true, recompress: true, level: 9 }), ..Default::default() }
}

/// Reduce File Size's levels: the three the apps offer (`ALL`, in their order), and the CLI's own.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Level {
    /// The lossless rewrite (`options`): every page looks exactly the same.
    #[default]
    Lossless,
    /// Also images finer than 150 dpi scaled down, and saved as JPEG at quality 75 (as are JPEGs
    /// saved finer than quality 80).
    Balanced,
    /// Also images finer than 72 dpi scaled down, and saved as JPEG at quality 60 (as are JPEGs
    /// saved finer than quality 65).
    Smallest,
    /// Also images finer than `max_dpi` scaled down, and saved as JPEG at `quality` (1-100), as
    /// are JPEGs saved finer than `quality` + `JPEG_MARGIN`: the CLI's `compress --images
    /// --max-dpi --quality`. Not offered in the apps.
    Custom { max_dpi: f32, quality: u8 },
}

/// The (resolution, JPEG quality) points a search for a target size steps down, finest first,
/// from above Balanced (150 dpi, 75) to Smallest (72 dpi, 60). At each resolution the quality
/// drops to 65 before the resolution does, because the fine print depends on the resolution and
/// hardly on the quality: over the 25 of 53 corpus files the lossy levels change, the share of the
/// smallest text's words OCR reads back at 200% zoom is 0.935 at 150 dpi q75, 0.932 at q65 (2.3%
/// smaller, SSIM 0.9900 against 0.9910) and 0.934 at q60, but 0.92 at 120 dpi, 0.88 at 100 and
/// 0.84-0.85 at 72 whatever the quality. Spending bytes on resolution rather than quality looks
/// better too: 150 dpi at q60 is 0.632 of Lossless at SSIM 0.9896, 100 dpi at q95 0.659 at 0.9864.
/// Mean sizes against Lossless, in order: 0.709, 0.694, 0.647, 0.632, 0.563, 0.549, 0.529, 0.463,
/// 0.444, 0.437. Below 65 a step buys under 2% (0.8% at 150 dpi), so only the last one goes there.
pub const LADDER: &[(f32, u8)] = &[(200.0, 75), (200.0, 65), (150.0, 75), (150.0, 65), (120.0, 75), (120.0, 65), (100.0, 65), (72.0, 75), (72.0, 65), (72.0, 60)];

impl Level {
    pub const ALL: [Level; 3] = [Level::Lossless, Level::Balanced, Level::Smallest];

    /// The resolution images are scaled down to and the JPEG quality they're saved at; none when
    /// images are left as they are.
    pub fn images(self) -> Option<(f32, u8)> {
        match self {
            Level::Lossless => None,
            Level::Balanced => Some((150.0, 75)),
            Level::Smallest => Some((72.0, 60)),
            Level::Custom { max_dpi, quality } => Some((max_dpi, quality)),
        }
    }

    /// Its name in the agent tools' arguments.
    pub fn name(self) -> &'static str {
        match self {
            Level::Lossless => "lossless",
            Level::Balanced => "balanced",
            Level::Smallest => "smallest",
            Level::Custom { .. } => "custom",
        }
    }

    /// One of `ALL` by its name (not Custom).
    pub fn from_name(name: &str) -> Option<Level> {
        Level::ALL.into_iter().find(|l| l.name() == name)
    }
}

/// A reduced copy, written and checked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reduced {
    /// The file's size now, in bytes: the file the document was read from (opened, or last
    /// saved: a save starts the document again from the file), as Finder or Files shows it.
    /// Unsaved edits aren't in it; they are in `after`.
    pub before: u64,
    /// The copy's size, in bytes.
    pub after: u64,
    /// How many images were replaced.
    pub images: usize,
}

impl Reduced {
    /// Whether the copy is smaller than the file: when it isn't, there's nothing worth saving.
    pub fn smaller(&self) -> bool {
        self.after < self.before
    }

    /// How much smaller, in percent of `before` (negative when larger).
    pub fn percent_smaller(&self) -> f64 {
        100.0 - self.after as f64 * 100.0 / self.before.max(1) as f64
    }
}

/// Why there's no reduced copy.
#[derive(Debug)]
pub enum Failed {
    /// Compressing or writing it failed (an encrypted document's copy that wouldn't be
    /// encrypted is refused here).
    Write(Error),
    /// The copy was written but doesn't open.
    DoesntOpen(Error),
    /// The copy opens with `got` pages, not the document's `want`.
    PageCount { got: usize, want: usize },
    /// Cancelled (`reduce`'s `cancel`): nothing was left at `to`.
    Cancelled,
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Failed::Write(e) => write!(f, "{e}"),
            Failed::DoesntOpen(e) => write!(f, "the result doesn't open ({e})"),
            Failed::PageCount { got, want } => write!(f, "the result has {got} pages, not {want}"),
            Failed::Cancelled => write!(f, "cancelled"),
        }
    }
}

impl From<Failed> for Error {
    fn from(f: Failed) -> Error {
        match f {
            Failed::Write(e) => e,
            Failed::Cancelled => Error::new(ErrorKind::Cancelled, "cancelled"),
            f => Error::new(ErrorKind::InvalidPdf, f.to_string()),
        }
    }
}

/// `doc` (its unsaved edits with it; `doc` itself doesn't change) reduced at `level` and written
/// whole to `to`, kept encrypted as it is, then opened again and checked: every page there, and
/// still encrypted when it was. Images are read with the password `doc` was opened with.
///
/// `cancel` is checked before each batch of pages the image step reads (at most 256 pages for
/// where images are drawn, then at most 8 decoded at a time), before the write, and before the
/// check: `Failed::Cancelled`, nothing left at `to`. The write itself can't be interrupted
/// (`EditDoc::save` has no cancel; mostly I/O, seconds at most for a big file).
pub fn reduce(doc: &EditDoc, level: Level, to: &Path, cancel: &CancelToken) -> std::result::Result<Reduced, Failed> {
    reduce_with_options(doc, level, false, to, cancel)
}

/// `reduce` with optional Fast Web View linearization.
pub fn reduce_with_options(doc: &EditDoc, level: Level, linearize: bool, to: &Path, cancel: &CancelToken) -> std::result::Result<Reduced, Failed> {
    let (copy, images, mut o) = prepare(doc, level, cancel)?;
    o.linearize = linearize;
    let r = copy.save(to, false, &o).map_err(Failed::Write)?;
    let checked = cancelled(cancel).and_then(|_| check(doc, Document::open_with_password(to, doc.source(0).password())));
    if checked.is_err() {
        let _ = std::fs::remove_file(to);
    }
    checked.map(|_| Reduced { before: before(doc), after: r.bytes, images })
}

/// `reduce` into memory, for a build with no files (the browser's); `cancel` as there.
pub fn reduce_to_bytes(doc: &EditDoc, level: Level, cancel: &CancelToken) -> std::result::Result<(Vec<u8>, Reduced), Failed> {
    reduce_to_bytes_with_options(doc, level, false, cancel)
}

/// `reduce_to_bytes` with optional Fast Web View linearization.
pub fn reduce_to_bytes_with_options(doc: &EditDoc, level: Level, linearize: bool, cancel: &CancelToken) -> std::result::Result<(Vec<u8>, Reduced), Failed> {
    let (copy, images, mut o) = prepare(doc, level, cancel)?;
    o.linearize = linearize;
    let mut out = Vec::new();
    copy.save_to(&mut out, &o).map_err(Failed::Write)?;
    cancelled(cancel)?;
    check(doc, Document::from_bytes(out.clone(), doc.source(0).password()))?;
    let after = out.len() as u64;
    Ok((out, Reduced { before: before(doc), after, images }))
}

fn before(doc: &EditDoc) -> u64 {
    doc.source(0).data().len() as u64
}

/// A copy reduced to fit a size (`reduce_to_target`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Targeted {
    pub reduced: Reduced,
    /// The size asked for, in bytes.
    pub target_bytes: u64,
    /// Whether the copy is no larger than `target_bytes`. When it isn't, the copy is the smallest
    /// readable one: `LADDER`'s last rung, or Lossless when that rung was no smaller.
    pub met: bool,
    /// The `(max_dpi, quality)` rung that produced this copy, or `None` for Lossless.
    pub rung: Option<(f32, u8)>,
}

/// `doc` reduced as finely as fits in `max_bytes`, written whole to `to` as `reduce` writes it
/// (kept encrypted, opened again and checked): Lossless when it fits, else the finest rung of
/// `LADDER` that does, else the smallest readable copy, with `met` false. Never below `LADDER`'s
/// last rung, whose fine print is still legible. Each copy tried is a `reduce` beside `to`, at
/// most two on disk at once; the one kept is renamed to `to`, the others removed.
///
/// `cancel` as `reduce`'s, and between copies: `Failed::Cancelled`, nothing left at `to` or beside it.
pub fn reduce_to_target(doc: &EditDoc, max_bytes: u64, to: &Path, cancel: &CancelToken) -> std::result::Result<Targeted, Failed> {
    reduce_to_target_with_options(doc, max_bytes, false, to, cancel)
}

/// `reduce_to_target` with optional Fast Web View linearization.
pub fn reduce_to_target_with_options(doc: &EditDoc, max_bytes: u64, linearize: bool, to: &Path, cancel: &CancelToken) -> std::result::Result<Targeted, Failed> {
    let (kept, t) = search(max_bytes, cancel, |level| {
        let trial = Trial(Some(crate::pdf::durable::temp_beside(to, "target")));
        let r = reduce_with_options(doc, level, linearize, trial.path(), cancel)?;
        Ok((trial, r))
    })?;
    cancelled(cancel)?;
    kept.persist(to)?;
    Ok(t)
}

/// `reduce_to_target` into memory, for a build with no files (the browser's); `cancel` as there.
pub fn reduce_to_target_bytes(doc: &EditDoc, max_bytes: u64, cancel: &CancelToken) -> std::result::Result<(Vec<u8>, Targeted), Failed> {
    reduce_to_target_bytes_with_options(doc, max_bytes, false, cancel)
}

/// `reduce_to_target_bytes` with optional Fast Web View linearization.
pub fn reduce_to_target_bytes_with_options(doc: &EditDoc, max_bytes: u64, linearize: bool, cancel: &CancelToken) -> std::result::Result<(Vec<u8>, Targeted), Failed> {
    search(max_bytes, cancel, |level| reduce_to_bytes_with_options(doc, level, linearize, cancel))
}

/// The search behind `reduce_to_target`: `make` makes a copy at a level, and a copy that loses is
/// dropped as soon as it does (a file removed, memory freed), so at most two are held.
///
/// It aims 1% under `max_bytes`, so that a copy made to fit a 2 MiB upload limit isn't a few bytes
/// off it however the limit is counted (2 MiB aims at 2,076,181 bytes), and `met` is against
/// `max_bytes` itself. Lossless first: kept when it fits, a single copy. Then the last rung: when
/// it's no smaller than Lossless (no image it would change, a page of text), Lossless is kept;
/// when it doesn't fit even `max_bytes`, it's the answer. Otherwise the finest rung that fits, by
/// halving `LADDER` (sizes fall down it): four copies more at most, not nine. When only
/// `max_bytes` fits, not the aim, the finest rung under `max_bytes`, Lossless too.
fn search<T>(max_bytes: u64, cancel: &CancelToken, mut make: impl FnMut(Level) -> std::result::Result<(T, Reduced), Failed>) -> std::result::Result<(T, Targeted), Failed> {
    let aim = max_bytes - max_bytes / 100;
    let mut run = |rung: Option<(f32, u8)>| {
        cancelled(cancel)?;
        make(rung.map_or(Level::Lossless, |(max_dpi, quality)| Level::Custom { max_dpi, quality }))
    };
    let done = |(copy, reduced): (T, Reduced), rung| Ok((copy, Targeted { reduced, target_bytes: max_bytes, met: reduced.after <= max_bytes, rung }));
    let lossless = run(None)?;
    if lossless.1.after <= aim {
        return done(lossless, None);
    }
    let last = LADDER.len() - 1;
    let smallest = run(Some(LADDER[last]))?;
    if smallest.1.after >= lossless.1.after {
        return done(lossless, None);
    }
    let goal = if smallest.1.after <= aim { aim } else { max_bytes };
    if lossless.1.after <= goal {
        return done(lossless, None);
    }
    if smallest.1.after > goal {
        return done(smallest, Some(LADDER[last]));
    }
    drop(lossless);
    // `at`: the finest rung known to fit; every rung above `lo` is known not to.
    let (mut best, mut at, mut lo) = (smallest, last, 0);
    while lo < at {
        let mid = (lo + at) / 2;
        let trial = run(Some(LADDER[mid]))?;
        if trial.1.after <= goal {
            (best, at) = (trial, mid);
        } else {
            lo = mid + 1;
        }
    }
    done(best, Some(LADDER[at]))
}

/// A copy `reduce_to_target` is trying, beside where it goes: removed when dropped, unless put
/// in place.
struct Trial(Option<std::path::PathBuf>);

impl Trial {
    fn path(&self) -> &Path {
        self.0.as_deref().expect("a trial not yet put in place")
    }

    fn persist(mut self, to: &Path) -> std::result::Result<(), Failed> {
        let from = self.0.take().expect("a trial put in place once");
        crate::pdf::durable::replace(&from, to).map_err(|e| {
            let _ = std::fs::remove_file(&from);
            Failed::Write(Error::new(ErrorKind::Io, format!("{}: {e}", to.display())))
        })
    }
}

impl Drop for Trial {
    fn drop(&mut self) {
        if let Some(p) = &self.0 {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// A size as people write an upload limit, in bytes: a number, whole or not, and a unit, in
/// binary multiples as file managers count them (`2M`, `2 MB` and `2MiB` are 2,097,152 bytes):
/// B (or none), K, M or G, with or without B or iB after, in any case. Not zero, and at least a byte.
pub fn parse_target_size(s: &str) -> std::result::Result<u64, String> {
    let bad = |why: &str| format!("`{s}` isn't a size{why}: a number and a unit, B, K, M or G (2M, 500K, 1.5MB)");
    let t = s.trim();
    let (num, unit) = t.split_at(t.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(t.len()));
    let k: u64 = match unit.trim().to_ascii_lowercase().as_str() {
        "" | "b" => 1,
        "k" | "kb" | "kib" => 1 << 10,
        "m" | "mb" | "mib" => 1 << 20,
        "g" | "gb" | "gib" => 1 << 30,
        _ => return Err(bad("")),
    };
    let bytes = if num.contains('.') {
        let n: f64 = num.parse().map_err(|_| bad(""))?;
        let b = (n * k as f64).round();
        // 2^64: the first whole number of bytes a u64 doesn't hold.
        if b >= 18_446_744_073_709_551_616.0 {
            return Err(bad(" (too big)"));
        }
        b as u64
    } else {
        num.parse::<u64>().map_err(|e| if *e.kind() == std::num::IntErrorKind::PosOverflow { bad(" (too big)") } else { bad("") })?.checked_mul(k).ok_or_else(|| bad(" (too big)"))?
    };
    if bytes == 0 {
        return Err(bad(" (it's nothing)"));
    }
    Ok(bytes)
}
/// A copy of `doc` with its images recompressed for `level`, how many were, and how to save it.
fn prepare(doc: &EditDoc, level: Level, cancel: &CancelToken) -> std::result::Result<(EditDoc, usize, SaveOptions), Failed> {
    let mut copy = doc.clone();
    // First, so an image a page's resources no longer draw is gone before any re-encoding and
    // collected by the rewrite: every level writes the copy whole.
    super::page_images::prune_all_pages_xobjects(&mut copy);
    let mut images = 0;
    if let Some((dpi, quality)) = level.images() {
        let bytes = copy.source(0).bytes.clone();
        let insp = Inspector::open(bytes.clone(), doc.source(0).password()).map_err(Failed::Write)?;
        images = recompress_images(&insp, &bytes, &mut copy, dpi, quality, 0, cancel).map_err(|e| if e.kind == ErrorKind::Cancelled { Failed::Cancelled } else { Failed::Write(e) })?.0;
    }
    cancelled(cancel)?;
    let mut o = options();
    o.encrypt = crate::pdf::crypt::kept(copy.source(0)).map_err(Failed::Write)?;
    Ok((copy, images, o))
}

fn cancelled(cancel: &CancelToken) -> std::result::Result<(), Failed> {
    if cancel.is_cancelled() { Err(Failed::Cancelled) } else { Ok(()) }
}

fn check(doc: &EditDoc, written: Result<Document>) -> std::result::Result<(), Failed> {
    let d = written.map_err(Failed::DoesntOpen)?;
    if d.page_count() != doc.page_count() {
        return Err(Failed::PageCount { got: d.page_count(), want: doc.page_count() });
    }
    if doc.source(0).trailer.encrypted && !d.is_encrypted() {
        return Err(Failed::Write(Error::new(ErrorKind::Unsupported, "the copy wouldn't be encrypted as the document is")));
    }
    // A video or a sound is an annotation and its stream: a copy that lost one, or changed its
    // clip, is refused rather than handed to a person who would see a page missing its player.
    // One /Annots walk each side; nothing is decoded.
    if let Some(pdf) = d.engine_pdf() {
        let after = Inspector::from_engine(pdf).media_digest();
        let before = before_media_digest(doc).map_err(Failed::Write)?;
        if before != after {
            return Err(Failed::Write(Error::new(ErrorKind::Unsupported, "the copy's media annotations differ from the document's")));
        }
    }
    Ok(())
}

/// Media digest of `doc` as currently edited (including unsaved page or annotation changes),
/// avoiding a false mismatch against the unmodified source file.
fn before_media_digest(doc: &EditDoc) -> Result<u64> {
    if !doc.has_overlay() && doc.source_count() > 0 {
        return Ok(Inspector::from_engine(doc.source(0).pdf.clone()).media_digest());
    }
    if doc.source_count() > 0
        && let Ok(overlay) = doc.overlay()
        && let Ok(view) = doc.engine_document(0).and_then(|base| base.with_overlay(overlay))
        && let Some(pdf) = view.engine_pdf()
    {
        return Ok(Inspector::from_engine(pdf).media_digest());
    }
    let bytes = Arc::new(Bytes::Owned(doc.to_bytes(&SaveOptions { new_file: true, ..Default::default() })?));
    let pw = (doc.source_count() > 0).then(|| doc.source(0).password()).flatten();
    Ok(Inspector::open(bytes, pw)?.media_digest())
}

/// Downsample `channels`-sample pixels by a box filter to `nw` x `nh`.
///
/// A box filter is an average over the source pixels a destination pixel covers, which is the
/// right filter for scaling down by the factors a level asks for (300 dpi to 150 or 72 is two to
/// four times). Sharper kernels were measured against it over eight scanned and photographed
/// files at both lossy levels: Catmull-Rom and Lanczos-2 cost 1.3% more bytes and 2.8 times the
/// time for 0.0009 of SSIM, and for 0.4% more of the smallest text read back by OCR, a difference
/// whose sign changes from file to file. A triangle filter, done separably in integers, costs the
/// same processor time and memory over the whole 53-file corpus, but takes only 0.7% off what
/// Balanced writes and nothing off Smallest, for SSIM 0.0004 lower: blurring a little more is
/// another point on the size-against-likeness curve the quality already sets, not a better one.
fn downsample(data: &[u8], w: u32, h: u32, ch: usize, nw: u32, nh: u32) -> Vec<u8> {
    let mut out = vec![0u8; (nw * nh) as usize * ch];
    for y in 0..nh {
        let (sy0, sy1) = ((y as u64 * h as u64 / nh as u64) as u32, (((y + 1) as u64 * h as u64).div_ceil(nh as u64) as u32).min(h).max(1));
        for x in 0..nw {
            let (sx0, sx1) = ((x as u64 * w as u64 / nw as u64) as u32, (((x + 1) as u64 * w as u64).div_ceil(nw as u64) as u32).min(w).max(1));
            let mut acc = [0u32; 4];
            let mut n = 0u32;
            for sy in sy0..sy1.max(sy0 + 1) {
                for sx in sx0..sx1.max(sx0 + 1) {
                    let i = ((sy.min(h - 1) * w + sx.min(w - 1)) as usize) * ch;
                    for c in 0..ch {
                        acc[c] += data[i + c] as u32;
                    }
                    n += 1;
                }
            }
            let o = ((y * nw + x) as usize) * ch;
            for c in 0..ch {
                out[o + c] = (acc[c] / n.max(1)) as u8;
            }
        }
    }
    out
}

/// Re-encode images drawn above `max_dpi`, stored without lossy compression, or saved as JPEG
/// finer than `quality` by more than `JPEG_MARGIN` (at their size), as an operation.
/// Pixels are decoded one batch of pages at a time and the JPEGs go to a spill file, so memory
/// stays bounded however many images the document has. Returns (images replaced, bytes saved).
/// `cancel` is checked before each batch of pages: an `ErrorKind::Cancelled` error, `doc` unchanged.
pub fn recompress_images(insp: &Inspector, bytes: &Bytes, doc: &mut EditDoc, max_dpi: f32, quality: u8, threads: usize, cancel: &CancelToken) -> Result<(usize, i64)> {
    let stop = || if cancel.is_cancelled() { Err(Error::new(ErrorKind::Cancelled, "cancelled")) } else { Ok(()) };
    let pages: Vec<usize> = (0..insp.page_count()).collect();
    // Pass 1: placements, for the resolution each image is drawn at.
    let none = Mutex::new(HashSet::new());
    let mut dpi: HashMap<String, f32> = HashMap::new();
    let mut infos = HashMap::new();
    // The page each image is first drawn on: pass 2 decodes it there and skips it after, so that
    // is the page whose batch has to make room for it.
    let mut first: HashMap<String, usize> = HashMap::new();
    for chunk in pages.chunks(256) {
        stop()?;
        for (&page, r) in chunk.iter().zip(par_map(chunk, threads, |&p| insp.page_images(p, None, &none))) {
            let r = r?;
            for pl in r.placements {
                let d = dpi.entry(pl.image.clone()).or_insert(0.0);
                *d = d.max(pl.dpi[0].max(pl.dpi[1]));
                first.entry(pl.image).or_insert(page);
            }
            for i in r.images {
                infos.insert(i.id.clone(), i);
            }
        }
        bytes.release_all();
    }
    let as_ref = |id: &str| id.split_once(' ').and_then(|(n, g)| Some(Ref { src: 0, num: n.parse().ok()?, gn: g.parse().ok()? }));
    // JPEGs coarse enough already but saved finer than `quality`: saved again at their size.
    let finer: HashSet<&str> = infos
        .iter()
        .filter(|(id, i)| i.filters == ["DCTDecode"] && dpi.get(*id).is_some_and(|&d| d <= max_dpi * 1.1))
        .filter(|(id, _)| {
            let raw = as_ref(id).and_then(|r| match doc.get(r) {
                Some(Obj::Stream(s)) => doc.stream_raw(&s.data).and_then(|d| jpeg_quality(&d)),
                _ => None,
            });
            raw.is_some_and(|q| q as u32 > quality as u32 + JPEG_MARGIN)
        })
        .map(|(id, _)| id.as_str())
        .collect();
    let target = |id: &str| -> Option<f32> {
        let i = infos.get(id)?;
        if i.inline || i.stencil || i.width.max(i.height) < 64 || i.bits_per_component.is_some_and(|b| b != 8) && !i.filters.iter().any(|f| f == "JPXDecode") {
            return None;
        }
        let d = *dpi.get(id)?;
        let lossy = i.filters.iter().any(|f| f == "DCTDecode" || f == "JPXDecode");
        if d > max_dpi * 1.1 || !lossy || finer.contains(id) { Some(d) } else { None }
    };
    // A colour key (/Mask as an array: pixels of those colours aren't drawn) doesn't survive JPEG's
    // loss, and dropped, what it hid is drawn: such an image stays as it is.
    let keyed = |id: &str| {
        as_ref(id).and_then(|r| doc.get_dict(r)).and_then(|d| d.get(b"Mask").map(|m| doc.resolve(m).as_array().is_some())).unwrap_or(false)
    };
    let wanted: HashSet<String> = infos.keys().filter(|id| target(id).is_some() && !keyed(id)).cloned().collect();
    if wanted.is_empty() {
        return Ok((0, 0));
    }
    // Pass 2: decode only those, a batch of pages at a time; JPEGs go to the spill file.
    let skip = Mutex::new(infos.keys().filter(|id| !wanted.contains(*id)).cloned().collect::<HashSet<_>>());
    let mut spill = Spill::new()?;
    let mut placed: Vec<(Ref, u32, u32, bool, u64, usize, i64)> = Vec::new();
    let mut off = 0u64;
    // (image, width, height, gray, JPEG bytes)
    type Jpeg = (Ref, u32, u32, bool, Vec<u8>);
    // One page's images decoded, then re-encoded and dropped before the next page is read, so the
    // peak holds only the pages in flight. The pixels an image costs while it is decoded are far
    // more than it weighs stored: a JPEG 2000 image is wavelet coefficients at 32 bits a sample
    // before it is pixels at 8 (an archive scan's 1823 x 2944 foreground, 17 KB stored, measured
    // at ~125 MB a page), so what a batch may hold is counted in decoded bytes, not pages.
    let one = |p: &usize| -> Result<Vec<Jpeg>> {
        let p = *p;
        let px = insp.page_images(p, Some(ExtractMode::Decoded), &skip)?.pixels;
        Ok(px
            .into_iter()
            .filter_map(|(id, px)| {
                let PixelData::Raw { width, height, channels, data } = px else { return None };
                let d = target(&id)?;
                let k = if d > max_dpi { max_dpi / d } else { 1.0 };
                let (nw, nh) = (((width as f32 * k).round() as u32).max(1), ((height as f32 * k).round() as u32).max(1));
                let ch = channels as usize;
                let gray = ch <= 2;
                // Three channels are already what the encoder takes: the pixels move, not a copy.
                let color: Vec<u8> = match ch {
                    2 => data.as_chunks::<2>().0.iter().map(|c| c[0]).collect(),
                    4 => data.as_chunks::<4>().0.iter().flat_map(|c| [c[0], c[1], c[2]]).collect(),
                    _ => data,
                };
                let cc = if gray { 1 } else { 3 };
                let small = if (nw, nh) != (width, height) { downsample(&color, width, height, cc, nw, nh) } else { color };
                let mut jpeg = Vec::new();
                let mut enc = jpeg_encoder::Encoder::new(&mut jpeg, quality.clamp(1, 100));
                // Huffman tables counted from this image's own coefficients rather than the
                // standard ones, as the scanner's encoder does (process/encode.rs). Over a 53-file
                // corpus it takes 1.1% off what Balanced writes and 0.8% off Smallest, 1.6% and
                // 1.0% of the copies it changes at all, and much more of a photographed page: 14%
                // of a scanner's colour pages, 34% of one stored as JPEG 2000. It costs a tenth
                // more processor time, since the coefficients are counted before they are coded.
                enc.set_optimized_huffman_tables(true);
                enc.encode(&small, nw.min(65535) as u16, nh.min(65535) as u16, if gray { jpeg_encoder::ColorType::Luma } else { jpeg_encoder::ColorType::Rgb }).ok()?;
                let (n, gn) = id.split_once(' ')?;
                Some((Ref { src: 0, num: n.parse().ok()?, gn: gn.parse().ok()? }, nw, nh, gray, jpeg))
            })
            .collect())
    };
    let at_once = crate::util::threads_or_default(threads).min(8);
    for chunk in decode_batches(&pages, &first, &wanted, &infos, at_once) {
        stop()?;
        let encoded: Vec<Vec<Jpeg>> = par_map(&chunk, at_once, |p| one(p)).into_iter().collect::<Result<Vec<_>>>()?;
        // The image data just decoded was read through the map: give those pages back.
        bytes.release_all();
        for (r, w, h, gray, jpeg) in encoded.into_iter().flatten() {
            let old = match doc.get(r) {
                Some(Obj::Stream(s)) => doc.stream_raw(&s.data).map_or(0, |d| d.len()) as i64,
                _ => continue,
            };
            if (jpeg.len() as i64) < old * 9 / 10 {
                spill.write(&jpeg)?;
                placed.push((r, w, h, gray, off, jpeg.len(), old - jpeg.len() as i64));
                off += jpeg.len() as u64;
            }
        }
    }
    let bytes = Arc::new(spill.bytes()?);
    let saved = placed.iter().map(|p| p.6).sum();
    let list: Vec<ReplaceImage> = placed.iter().map(|&(image, width, height, gray, off, len, _)| ReplaceImage { image, width, height, gray, data: Data::Shared { bytes: bytes.clone(), off: off as usize, len } }).collect();
    let n = list.len();
    doc.apply(Op::ReplaceImages(list))?;
    Ok((n, saved))
}

/// How much finer than a level's quality a JPEG drawn at or under its resolution must have been
/// saved for the level to save it again, at its size (still only kept when a tenth smaller). Over
/// the 53-file corpus, any margin from 0 to 8 makes the same copies at both levels: at
/// Balanced, a Wikipedia print's 93 photos at quality 87 (15% off the file, SSIM 0.9967 to 0.9914,
/// the fine print OCR reads back unchanged) and a few at 84-95 in slides and magazines (1-3%); at
/// Smallest, a magazine's quality 75 photos already under 72 dpi (2-5%). The one JPEG within 5 of
/// a level's quality (80, under Balanced's 75) came out less than a tenth smaller and was kept,
/// so a margin of 5 doesn't decode such JPEGs for nothing. The other 411 at or under Balanced's
/// resolution, saved at quality 57-75 (an art book, a white paper, magazines), are left as they were.
const JPEG_MARGIN: u32 = 5;

/// IJG's luminance quantization table (ITU T.81 Annex K), which libjpeg and most writers scale by
/// the quality asked for: its sum, since the estimate compares sums.
const LUMA_SUM: u32 = 16 + 11 + 10 + 16 + 24 + 40 + 51 + 61 + 12 + 12 + 14 + 19 + 26 + 58 + 60 + 55 + 14 + 13 + 16 + 24 + 40 + 57 + 69 + 56 + 14 + 17 + 22 + 29 + 51 + 87 + 80 + 62 + 18 + 22 + 37 + 56 + 68 + 109 + 103 + 77 + 24 + 35 + 55 + 64 + 81 + 104 + 113 + 92 + 49 + 64 + 78 + 87 + 103 + 121 + 120 + 101 + 72 + 92 + 95 + 98 + 112 + 100 + 103 + 99;

/// The quality (1-100, IJG's scale) a JPEG was saved at, from its luminance quantization table
/// (table 0, or the first when there's none): IJG scales the standard table by 5000/q below
/// quality 50 and by 200-2q above, so the table's sum against the standard's gives q back, and a
/// writer with tables of its own gets the IJG quality its tables are as coarse as. Read from the
/// header alone, up to the first scan and at most its first 1 MB (a header is ICC profiles and
/// Exif at most): none when it isn't a JPEG, the header is cut short or malformed, or there's no
/// table.
fn jpeg_quality(data: &[u8]) -> Option<u8> {
    let data = &data[..data.len().min(1 << 20)];
    if data.get(..2)? != [0xFF, 0xD8] {
        return None;
    }
    let (mut i, mut sum) = (2, None);
    loop {
        if *data.get(i)? != 0xFF {
            return None;
        }
        match *data.get(i + 1)? {
            // Fill bytes before a marker, and markers that stand alone.
            0xFF => i += 1,
            0x01 | 0xD0..=0xD8 => i += 2,
            0xDA | 0xD9 => break,
            m => {
                let len = u16::from_be_bytes([*data.get(i + 2)?, *data.get(i + 3)?]) as usize;
                if len < 2 {
                    return None;
                }
                let mut seg = data.get(i + 4..i + 2 + len)?;
                // DQT: tables, each a byte of precision (0: 8-bit entries, 1: 16-bit) and id,
                // then 64 entries.
                while m == 0xDB && !seg.is_empty() {
                    let (wide, id) = (seg[0] >> 4, seg[0] & 15);
                    let n = match wide {
                        0 => 64,
                        1 => 128,
                        _ => return None,
                    };
                    let t = seg.get(1..1 + n)?;
                    let s: u32 = if wide == 1 { t.as_chunks::<2>().0.iter().map(|&c| u16::from_be_bytes(c) as u32).sum() } else { t.iter().map(|&v| v as u32).sum() };
                    if id == 0 || sum.is_none() {
                        sum = Some(s);
                    }
                    seg = &seg[1 + n..];
                }
                i += 2 + len;
            }
        }
    }
    let s = sum.filter(|&s| s > 0)? as f64 * 100.0 / LUMA_SUM as f64;
    Some((if s <= 100.0 { (200.0 - s) / 2.0 } else { 5000.0 / s }).round().clamp(1.0, 100.0) as u8)
}

/// What decoding an image is expected to cost in memory, in bytes: its pixels as the interpreter
/// hands them over (at most four channels), and what the decoder holds while it works. JPEG 2000
/// is the dear one, keeping a 32-bit coefficient per sample, so five times the pixels; the others
/// hold about one copy besides the result.
fn decode_cost(i: &crate::inspect::ImageInfo) -> u64 {
    let px = i.width as u64 * i.height as u64 * 4;
    px * if i.filters.iter().any(|f| f == "JPXDecode") { 5 } else { 2 }
}

/// How much a batch of pages may be expected to decode at once. 256 MB holds eight ordinary pages
/// and two of an archive scan whose foreground is a 5.4-megapixel JPEG 2000 image a page; the old
/// eight of those peaked at 1,018 MB of resident memory for a 2.1 MB file.
const DECODE_BUDGET: u64 = 256 << 20;

/// `pages` split into batches of at most `at_once`, each expected to decode at most
/// `DECODE_BUDGET`: an image counts on the page it is first drawn on, since that is where it is
/// decoded, and a page that costs more than the budget on its own is a batch by itself.
fn decode_batches(pages: &[usize], first: &HashMap<String, usize>, wanted: &HashSet<String>, infos: &HashMap<String, crate::inspect::ImageInfo>, at_once: usize) -> Vec<Vec<usize>> {
    let mut cost = HashMap::new();
    for id in wanted {
        if let (Some(&p), Some(i)) = (first.get(id), infos.get(id)) {
            *cost.entry(p).or_insert(0u64) += decode_cost(i);
        }
    }
    let mut out: Vec<Vec<usize>> = Vec::new();
    let mut batch: Vec<usize> = Vec::new();
    let mut held = 0u64;
    for &p in pages {
        let c = cost.get(&p).copied().unwrap_or(0);
        if !batch.is_empty() && (batch.len() >= at_once || held + c > DECODE_BUDGET) {
            out.push(std::mem::take(&mut batch));
            held = 0;
        }
        batch.push(p);
        held += c;
    }
    if !batch.is_empty() {
        out.push(batch);
    }
    out
}

/// Where the re-encoded JPEGs wait for the copy. Images decoded from what may be an encrypted
/// document: a new 0600 file under a random name, mapped back once written, so memory holds only
/// the pages in flight, and removed when dropped (after the copy is made from the map).
#[cfg(not(target_arch = "wasm32"))]
struct Spill {
    out: Option<std::io::BufWriter<std::fs::File>>,
    path: std::path::PathBuf,
}

#[cfg(not(target_arch = "wasm32"))]
impl Spill {
    fn new() -> Result<Self> {
        let (path, f) = reader_core::private::create_in(&std::env::temp_dir(), "reader-images-", ".bin").map_err(io)?;
        #[cfg(test)]
        tests::spilled(&f);
        Ok(Spill { out: Some(std::io::BufWriter::new(f)), path })
    }
    fn write(&mut self, jpeg: &[u8]) -> Result<()> {
        self.out.as_mut().map_or(Ok(()), |o| std::io::Write::write_all(o, jpeg)).map_err(io)
    }
    fn bytes(&mut self) -> Result<Bytes> {
        if let Some(mut o) = self.out.take() {
            std::io::Write::flush(&mut o).map_err(io)?;
        }
        Bytes::open(&self.path)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn io(e: std::io::Error) -> Error {
    Error::new(ErrorKind::Io, e.to_string())
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Spill {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// The browser has no files (std's temp folder panics there): the JPEGs wait in memory, a small
/// part of the peak decoding their pixels takes.
#[cfg(target_arch = "wasm32")]
struct Spill(Vec<u8>);

#[cfg(target_arch = "wasm32")]
impl Spill {
    fn new() -> Result<Self> {
        Ok(Spill(Vec::new()))
    }
    fn write(&mut self, jpeg: &[u8]) -> Result<()> {
        self.0.extend_from_slice(jpeg);
        Ok(())
    }
    fn bytes(&mut self) -> Result<Bytes> {
        Ok(Bytes::Owned(std::mem::take(&mut self.0)))
    }
}

#[cfg(test)]
mod tests {
    // The spill file's test checks Unix permissions; elsewhere only `spilled` is used.
    #[cfg(unix)]
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        /// The permissions of each spill file made on this thread, read from its handle as it's made.
        static SPILLED: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn spilled(f: &std::fs::File) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = f.metadata().map(|m| m.permissions().mode() & 0o777).unwrap_or(0o777);
            SPILLED.with(|s| s.borrow_mut().push(mode));
        }
        #[cfg(not(unix))]
        let _ = f;
    }

    /// One page with a `side` x `side` RGB image, unfiltered, drawn 100 pt wide (so far above 72 dpi).
    #[cfg(unix)]
    fn image_pdf(side: u32) -> Vec<u8> {
        let px: Vec<u8> = (0..side * side * 3).map(|i| (i % 251) as u8).collect();
        let mut image = format!("<< /Type /XObject /Subtype /Image /Width {side} /Height {side} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Length {} >>\nstream\n", px.len()).into_bytes();
        image.extend_from_slice(&px);
        image.extend_from_slice(b"\nendstream");
        let content = b"q 100 0 0 100 50 50 cm /Im1 Do Q";
        let objs: [Vec<u8>; 5] = [
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 300 300] >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /XObject << /Im1 5 0 R >> >> >>".to_vec(),
            [format!("<< /Length {} >>\nstream\n", content.len()).as_bytes(), content, b"\nendstream"].concat(),
            image,
        ];
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offs = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offs.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(o);
            out.extend_from_slice(b"\nendobj\n");
        }
        let x = out.len();
        out.extend_from_slice(b"xref\n0 6\n0000000000 65535 f\r\n");
        for o in offs {
            out.extend_from_slice(format!("{o:010} 00000 n\r\n").as_bytes());
        }
        out.extend_from_slice(format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n").as_bytes());
        out
    }

    /// H-6 (security audit): recompressing images spills the encoded images (decoded from what
    /// may be an encrypted document) to a temporary file that is this user's only from the moment
    /// it's made. Read from the file's handle as it's made, not by watching the temporary folder:
    /// a watcher misses a short-lived file in a crowded folder.
    #[cfg(unix)]
    #[test]
    fn the_image_spill_file_is_never_readable_by_others() {
        let bytes = Arc::new(Bytes::Owned(image_pdf(1600)));
        let insp = Inspector::open(bytes.clone(), None).unwrap();
        let mut doc = crate::edit::open(bytes.clone(), None, None).unwrap();
        SPILLED.with(|s| s.borrow_mut().clear());
        let (n, _) = recompress_images(&insp, &bytes, &mut doc, 72.0, 70, 1, &reader_core::CancelToken::new()).unwrap();
        assert_eq!(n, 1, "the image was recompressed");
        let modes = SPILLED.with(|s| s.borrow().clone());
        assert_eq!(modes.len(), 1, "one spill file");
        assert_eq!(modes[0], 0o600, "the spill file was readable by others: mode {:o}", modes[0]);
    }
}
