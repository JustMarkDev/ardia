//! Printing: the print-ready PDF every job sends to the system's print path.
//! Whatever reads it next (CoreGraphics, CUPS's filters, a printer's own
//! interpreter) has nothing left to decide:
//!
//! - only the job's pages, in print order ([`select`]);
//! - annotations flattened into the page by the print rules: drawn when their Print flag is set
//!   and Hidden isn't (NoView doesn't matter); comments and markups can be left out; form fields
//!   drawn with their values ([`forms::ensure_appearances`]);
//! - no interactive structure: no annotations, form, XFA, JavaScript, actions, outline, tags,
//!   attachments or thumbnails, so no filter downstream can drop or redraw form data;
//! - optional content in its print state; a page that would need its reader to hide a layer
//!   (CoreGraphics draws hidden layers) is printed as an image, unless our renderer draws the
//!   job ([`PrintOptions::drawn_by_us`]);
//! - the crop box is the page, its rotation and `UserUnit` baked in;
//! - optionally laid out on a sheet of paper ([`Sheet`], [`place`]), or every page as an image
//!   ("Print as image").
//!
//! The document's print permission is honoured: none refuses, "low quality" prints as images at
//! [`LOW_QUALITY_DPI`]. Writing streams one object at a time, stream data copied as stored, so a
//! job costs about what copying its pages costs.

mod layout;
mod raster;
mod select;

pub use layout::{Placement, Scale, Sheet, place};
pub use select::{PageSet, Subset, select};

use crate::edit::{EditDoc, PageGeom, SaveMode, SaveOptions, forms, rect_of};
use crate::edit::images::fmt;
use crate::pdf::{Dict, Obj, Ref, StreamObj};
use crate::util::invalid;
use kurbo::{Affine, Point};
use reader_core::{Error, ErrorKind, Result};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Print as image: the default resolution.
pub const IMAGE_DPI: f32 = 300.0;
/// A Sound annotation's standard icon is 20 points square (its appearance's `/BBox`).
const SOUND_ICON: f64 = 20.0;
/// What a document that allows only low-quality printing prints at.
pub const LOW_QUALITY_DPI: f32 = 150.0;

#[derive(Clone, Debug, PartialEq)]
pub struct PrintOptions {
    /// 0-based pages of the document (as edited), in print order; see [`select`].
    pub pages: Vec<usize>,
    /// Comments and markups: notes, highlights, drawings, shapes. Off still prints form values,
    /// stamps and watermarks.
    pub markups: bool,
    /// Lay each page out on this paper; `None` keeps every page its own size, for print paths
    /// that lay pages out themselves (macOS).
    pub sheet: Option<Sheet>,
    /// Print every page as an image at this resolution (dots per inch).
    pub as_image: Option<f32>,
    /// Our renderer draws the job's sheets (Windows), and it draws layers in the job's print
    /// state: a page with a layer hidden for printing stays vector, drawn at the printer's
    /// resolution. Every other reader of the job (CoreGraphics on macOS, CUPS's filters on Linux,
    /// whoever opens a saved job) draws hidden layers, so for them such a page is an image.
    pub drawn_by_us: bool,
}

impl PrintOptions {
    pub fn all(count: usize) -> PrintOptions {
        PrintOptions { pages: (0..count).collect(), markups: true, sheet: None, as_image: None, drawn_by_us: false }
    }
}

/// What the document allows (the most restrictive of its files, for a document made of several).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PrintPermission {
    Allowed,
    /// Printing only at low quality: printed as images at [`LOW_QUALITY_DPI`].
    LowQuality,
    Denied,
}

/// What a job holds.
#[derive(Clone, Debug, Default, Serialize, schemars::JsonSchema)]
pub struct PrintReport {
    pub pages: usize,
    /// Pages printed as images: all of them for Print as image or a low-quality permission,
    /// otherwise those with a layer hidden for printing.
    pub image_pages: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_dpi: Option<f32>,
    /// Annotations drawn into the pages (form fields included).
    pub annotations: usize,
    /// Annotations left out: no Print flag, hidden, a layer off for print, pop-ups, or
    /// comments and markups when those are off.
    pub annotations_skipped: usize,
    /// Form fields with a value and no appearance, drawn for printing.
    pub fields_drawn: usize,
    pub bytes: u64,
    /// Where the time went.
    pub timings: PrintTimings,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// Milliseconds per step of [`print_document`].
#[derive(Clone, Debug, Default, Serialize, schemars::JsonSchema)]
pub struct PrintTimings {
    /// Drawing form fields that have a value and no appearance.
    pub fields_ms: f64,
    /// Building the job's pages (annotations flattened, layout).
    pub pages_ms: f64,
    /// Writing the job (the vector job, before any images).
    pub write_ms: f64,
    /// Rendering pages as images and writing them.
    pub images_ms: f64,
    pub total_ms: f64,
}

fn ms(t: reader_core::par::Instant) -> f64 {
    (t.elapsed().as_secs_f64() * 1e5).round() / 100.0
}

/// Annotation types that are comments and markups (left out with `markups` off).
const MARKUPS: &[&[u8]] = &[
    b"Text", b"FreeText", b"Line", b"Square", b"Circle", b"Polygon", b"PolyLine", b"Highlight", b"Underline", b"Squiggly", b"StrikeOut", b"Caret", b"Ink", b"FileAttachment",
    b"Sound", b"Redact",
];

/// The document's print permission.
pub fn permission(d: &EditDoc) -> PrintPermission {
    let mut worst = PrintPermission::Allowed;
    for s in &d.sources {
        let p = source_permission(s);
        if p == PrintPermission::Denied {
            return p;
        }
        if p == PrintPermission::LowQuality {
            worst = p;
        }
    }
    worst
}

fn source_permission(s: &crate::pdf::Source) -> PrintPermission {
    use hayro_interpret::hayro_syntax::object::Dict as HDict;
    if !s.trailer.encrypted {
        return PrintPermission::Allowed;
    }
    let Some(id) = crate::inspect::find_encrypt_ref(s.data()) else { return PrintPermission::Allowed };
    let Some(e) = s.pdf.xref().get::<HDict<'_>>(id) else { return PrintPermission::Allowed };
    let p = e.get::<i32>(b"P").unwrap_or(-1) as u32;
    let r = e.get::<i32>(b"R").unwrap_or(0);
    let bit = |n: u32| p & (1 << (n - 1)) != 0;
    if !bit(3) {
        PrintPermission::Denied
    } else if r >= 3 && !bit(12) {
        PrintPermission::LowQuality
    } else {
        PrintPermission::Allowed
    }
}

/// Why the document's own file can't go to the print system as it is, or `None` when it prints
/// right untouched (the common case: then the original, or a clone of it, is the job).
/// CoreGraphics and CUPS's filters draw page content only, not annotations or form fields, and
/// draw hidden layers; they print the media box, not the crop box. Reads single dictionary keys,
/// so the 17,150-page Arm manual's 177k link annotations cost little.
pub fn needs_rewrite(d: &EditDoc) -> Option<&'static str> {
    if !d.history().is_empty() || d.source_count() != 1 {
        return Some("edited");
    }
    let s = d.source(0);
    if s.trailer.encrypted {
        return Some("encrypted");
    }
    if s.trailer.startxref.is_none() {
        return Some("cross-reference table repaired");
    }
    if d.has_form_fields(0) {
        return Some("form fields");
    }
    if Layers::read(d).any_off() {
        return Some("layers hidden for printing");
    }
    for (i, &p) in s.page_refs().iter().enumerate() {
        d.relax(i);
        let g = PageGeom::of(d, p);
        if g.visible() != g.media {
            return Some("cropped pages");
        }
        if d.key(p, b"UserUnit").is_some() {
            return Some("UserUnit");
        }
        let Some(annots) = d.key(p, b"Annots").map(|a| d.resolve(&a)) else { continue };
        for a in annots.as_array().into_iter().flatten() {
            let key = |k: &[u8]| match a {
                Obj::Ref(r) => d.key(*r, k).map(|v| d.resolve(&v)),
                other => other.as_dict().and_then(|x| x.get(k).map(|v| d.resolve(v))),
            };
            let subtype = key(b"Subtype");
            let subtype = subtype.as_ref().and_then(|t| t.as_name());
            if matches!(subtype, Some(b"Link" | b"Popup")) {
                continue;
            }
            let flags = key(b"F").and_then(|f| f.as_f64()).unwrap_or(0.0) as i64;
            // A Sound annotation prints its standard icon without an /AP too (ISO 32000-2
            // 12.5.6.16), so the job has to be rebuilt for it as well.
            if flags & 4 != 0 && flags & 2 == 0 && (key(b"AP").is_some() || subtype == Some(b"Sound")) {
                return Some("annotations that print");
            }
        }
    }
    None
}

/// Write the print-ready PDF for `o` to `out`.
pub fn print_document(doc: &EditDoc, o: &PrintOptions, out: &Path) -> Result<PrintReport> {
    write_job(doc, o, Out::File(out))
}

/// Write the print-ready PDF for `o` into `sink` as it is made (a pipe to the print system):
/// nothing is kept on disk, except while pages are made into images.
pub fn print_to(doc: &EditDoc, o: &PrintOptions, sink: &mut dyn std::io::Write) -> Result<PrintReport> {
    write_job(doc, o, Out::Sink(sink))
}

enum Out<'a> {
    File(&'a Path),
    Sink(&'a mut dyn std::io::Write),
}

fn write_job(doc: &EditDoc, o: &PrintOptions, out: Out) -> Result<PrintReport> {
    let perm = permission(doc);
    if perm == PrintPermission::Denied {
        return Err(Error::new(ErrorKind::Unsupported, "the document doesn't allow printing"));
    }
    let n = doc.page_count();
    if o.pages.is_empty() {
        return Err(invalid("no pages to print"));
    }
    if let Some(&p) = o.pages.iter().find(|&&p| p >= n) {
        return Err(Error::page(p, n));
    }
    if let Some(dpi) = o.as_image
        && !(10.0..=2400.0).contains(&dpi)
    {
        return Err(invalid("the image resolution must be between 10 and 2400 dpi"));
    }
    let t0 = reader_core::par::Instant::now();
    let mut d = doc.clone();
    let mut report = PrintReport { pages: o.pages.len(), ..Default::default() };
    match forms::ensure_appearances(&mut d) {
        Ok(k) => report.fields_drawn = k,
        Err(e) => report.warnings.push(format!("form fields without an appearance print blank: {}", e.message)),
    }
    report.timings.fields_ms = ms(t0);
    let t = reader_core::par::Instant::now();
    let layers = Layers::read(&d);
    let refs = d.pages();
    let turns: Vec<i32> = match &d.st.pages {
        Some(picks) => picks.iter().map(|p| p.rotate).collect(),
        None => vec![0; refs.len()],
    };
    let mut kids = Vec::with_capacity(o.pages.len());
    let mut hidden_layers = Vec::new();
    for (i, &p) in o.pages.iter().enumerate() {
        d.relax(i);
        let (page, needs_image) = build_page(&mut d, refs[p], turns[p], o, &layers, &mut report);
        kids.push((d.add(Obj::Dict(page)), 1));
        if needs_image && !o.drawn_by_us {
            hidden_layers.push(i);
        }
    }
    let tree = page_tree(&mut d, kids);
    let mut cat = Dict::new();
    cat.set("Type", Obj::name(b"Catalog"));
    cat.set("Pages", tree);
    if let Some(ocp) = layers.print_config() {
        cat.set("OCProperties", ocp);
    }
    let root = d.add(Obj::Dict(cat));
    d.st.root = Some(root);
    report.timings.pages_ms = ms(t);
    let t = reader_core::par::Instant::now();

    let dpi = match (perm, o.as_image) {
        (PrintPermission::LowQuality, a) => Some(a.unwrap_or(LOW_QUALITY_DPI).min(LOW_QUALITY_DPI)),
        (_, a) => a,
    };
    let save = SaveOptions { mode: SaveMode::Rewrite, object_streams: Some(false), new_file: true, ..Default::default() };
    let io = |e: std::io::Error| Error::new(ErrorKind::Io, e.to_string());
    if dpi.is_none() && hidden_layers.is_empty() {
        let mut n = 0u64;
        let r = match out {
            Out::File(p) => d.save_to(Counted { inner: std::fs::File::create(p).map_err(io)?, n: &mut n }, &save)?,
            Out::Sink(w) => d.save_to(Counted { inner: w, n: &mut n }, &save)?,
        };
        report.bytes = n;
        report.warnings.extend(r.warnings);
        report.timings.write_ms = ms(t);
    } else {
        // Pages as images: the vector job first, then its pages drawn by our renderer (into a
        // file next to the output, or a temporary one copied into the sink).
        let (target, sink) = match out {
            Out::File(p) => (p.to_path_buf(), None),
            Out::Sink(w) => (scratch("job.pdf").map_err(io)?, Some(w)),
        };
        let out = target.as_path();
        let to_sink = sink.is_some();
        let (vector, f) = crate::pdf::durable::create_beside(out, "vector").map_err(io)?;
        let r = d.save_to(f, &save).and_then(|_| {
            report.timings.write_ms = ms(t);
            let t = reader_core::par::Instant::now();
            let which: Vec<usize> = if dpi.is_some() { (0..o.pages.len()).collect() } else { hidden_layers.clone() };
            report.image_dpi = Some(dpi.unwrap_or(IMAGE_DPI));
            report.image_pages = which.len();
            let r = raster::pages_as_images(&vector, out, &which, dpi.unwrap_or(IMAGE_DPI), dpi.is_some(), &mut report.warnings);
            report.timings.images_ms = ms(t);
            r
        });
        let _ = std::fs::remove_file(&vector);
        let r = r.and_then(|_| {
            report.bytes = std::fs::metadata(out).map(|m| m.len()).unwrap_or(0);
            match sink {
                Some(w) => std::fs::File::open(out).and_then(|mut f| std::io::copy(&mut f, w)).map(|_| ()).map_err(io),
                None => Ok(()),
            }
        });
        if to_sink {
            let _ = std::fs::remove_file(out);
        }
        r?;
    }
    report.timings.total_ms = ms(t0);
    Ok(report)
}

/// A writer that counts what goes through it.
struct Counted<'a, W: std::io::Write> {
    inner: W,
    n: &'a mut u64,
}

impl<W: std::io::Write> std::io::Write for Counted<'_, W> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let k = self.inner.write(b)?;
        *self.n += k as u64;
        Ok(k)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// A new file in the system's temporary folder, this user's only, under a random name.
fn scratch(name: &str) -> std::io::Result<std::path::PathBuf> {
    reader_core::private::create_in(&std::env::temp_dir(), &format!("reader-print-{}-", std::process::id()), &format!("-{name}")).map(|(p, _)| p)
}

/// A small new stream, stored unfiltered: the few bytes that place a page or an annotation
/// aren't worth a compressor's set-up, once per page.
fn plain_stream(d: &mut EditDoc, data: &[u8]) -> Ref {
    d.add(Obj::Stream(Box::new(StreamObj { dict: Dict::new(), data: crate::pdf::Data::Bytes(data.to_vec().into()) })))
}

/// Kids per page-tree node.
const FANOUT: usize = 32;

/// A balanced page tree over `pages` (each with its page count): a flat one with thousands of
/// kids makes readers that look a page up from the root walk them all for every page
/// (CoreGraphics took minutes for the 17,150-page Arm manual).
fn page_tree(d: &mut EditDoc, mut level: Vec<(Ref, i64)>) -> Ref {
    loop {
        if level.len() <= FANOUT {
            return pages_node(d, &level);
        }
        level = level.chunks(FANOUT).map(|c| (pages_node(d, c), c.iter().map(|k| k.1).sum())).collect();
    }
}

/// A `/Pages` node holding `kids`, which get it as their `/Parent`.
fn pages_node(d: &mut EditDoc, kids: &[(Ref, i64)]) -> Ref {
    let node = d.add(Obj::Null);
    for &(k, _) in kids {
        let mut kd = d.get_dict(k).unwrap_or_default();
        kd.set("Parent", node);
        d.set(k, Obj::Dict(kd));
    }
    let mut pages = Dict::new();
    pages.set("Type", Obj::name(b"Pages"));
    pages.set("Count", Obj::Int(kids.iter().map(|k| k.1).sum()));
    pages.set("Kids", Obj::Array(kids.iter().map(|k| Obj::Ref(k.0)).collect()));
    d.set(node, Obj::Dict(pages));
    node
}

/// The output page for source page `page`, and whether it must print as an image.
fn build_page(d: &mut EditDoc, page: Ref, turn: i32, o: &PrintOptions, layers: &Layers, report: &mut PrintReport) -> (Dict, bool) {
    let mut g = PageGeom::of(d, page);
    g.rotate = (g.rotate + turn).rem_euclid(360) / 90 * 90;
    let pd = d.get_dict(page).unwrap_or_default();
    let unit = d.dget(&pd, b"UserUnit").and_then(|u| u.as_f64()).filter(|u| *u > 0.0 && *u <= 75_000.0).unwrap_or(1.0);
    let (w, h) = g.size();
    // User space to the displayed page with y up, in points.
    let shown = Affine::scale(unit) * Affine::new([1.0, 0.0, 0.0, -1.0, 0.0, h]) * g.to_page();
    let (sheet_w, sheet_h, m) = match &o.sheet {
        Some(s) => {
            let p = place((w * unit, h * unit), s);
            (s.width, s.height, Affine::new(p.matrix()) * shown)
        }
        None => (w * unit, h * unit, shown),
    };
    let res_obj = d.inherited(page, b"Resources").unwrap_or(Obj::Dict(Dict::new()));
    let mut res: Option<Dict> = None;
    let mut draw = String::new();
    let annots = d.dget(&pd, b"Annots").and_then(|a| a.as_array().cloned()).unwrap_or_default();
    for a in &annots {
        let Some(ad) = d.resolve(a).as_dict().cloned() else { continue };
        match annotation(d, &ad, &g, o.markups, layers) {
            Some((form, at)) => {
                let r = res.get_or_insert_with(|| d.resolve(&res_obj).as_dict().cloned().unwrap_or_default());
                let name = add_xobject(d, r, form);
                let c = at.as_coeffs();
                draw.push_str(&format!("q {} {} {} {} {} {} cm /{name} Do Q\n", fmt(c[0]), fmt(c[1]), fmt(c[2]), fmt(c[3]), fmt(c[4]), fmt(c[5])));
                report.annotations += 1;
            }
            None => report.annotations_skipped += 1,
        }
    }
    let needs_image = needs_image(d, layers, &res_obj);
    let v = g.visible();
    let c = m.as_coeffs();
    let head = format!(
        "q {} {} {} {} {} {} cm {} {} {} {} re W n q\n",
        fmt(c[0]), fmt(c[1]), fmt(c[2]), fmt(c[3]), fmt(c[4]), fmt(c[5]), fmt(v[0]), fmt(v[1]), fmt(v[2] - v[0]), fmt(v[3] - v[1])
    );
    let mut contents = vec![Obj::Ref(plain_stream(d, head.as_bytes()))];
    match pd.get(b"Contents").cloned() {
        Some(r @ Obj::Ref(_)) => match d.resolve(&r) {
            Obj::Array(a) => contents.extend(a),
            Obj::Stream(_) => contents.push(r),
            _ => {}
        },
        Some(Obj::Array(a)) => contents.extend(a),
        _ => {}
    }
    contents.push(Obj::Ref(plain_stream(d, format!("\nQ\n{draw}Q\n").as_bytes())));
    let mut out = Dict::new();
    out.set("Type", Obj::name(b"Page"));
    out.set("MediaBox", Obj::Array([0.0, 0.0, sheet_w, sheet_h].iter().map(|x| crate::edit::real(*x)).collect()));
    out.set("Resources", res.map(Obj::Dict).unwrap_or(res_obj));
    out.set("Contents", Obj::Array(contents));
    // The page's transparency group decides how its content blends.
    if let Some(gr) = pd.get(b"Group") {
        out.set("Group", gr.clone());
    }
    (out, needs_image)
}

/// An annotation to print: its appearance (a form or image XObject) and where it goes in user
/// space (ISO 32000 §12.5.5), or `None` when it doesn't print. Only a real `/AP /N` (or a
/// Sound's standard icon) is drawn: never a UI fallback (`/MK /I`) or a video frame.
fn annotation(d: &mut EditDoc, ad: &Dict, g: &PageGeom, markups: bool, layers: &Layers) -> Option<(Ref, Affine)> {
    let sub = ad.name(b"Subtype").unwrap_or(b"");
    let flags = d.dget(ad, b"F").and_then(|f| f.as_f64()).unwrap_or(0.0) as i64;
    // Hidden (bit 2) never prints; Print (bit 3) must be set. NoView doesn't stop printing.
    if sub == b"Popup" || flags & 2 != 0 || flags & 4 == 0 {
        return None;
    }
    if !markups && MARKUPS.contains(&sub) {
        return None;
    }
    if let Some(oc) = ad.get(b"OC")
        && !layers.visible(d, oc)
    {
        return None;
    }
    let rect = rect_of(d, ad.get(b"Rect")?)?;
    if rect[2] - rect[0] <= 1e-9 || rect[3] - rect[1] <= 1e-9 {
        return None;
    }
    let Some(normal) = d.dget(ad, b"AP").and_then(|ap| ap.as_dict().and_then(|a| a.get(b"N").cloned())) else {
        // A Sound annotation prints the icon a reader supplies when it has no appearance
        // (ISO 32000-2 12.5.6.16); the other media types have no defined one, so they print
        // nothing. Screen and RichMedia likewise must not be printed without an appearance.
        if sub != b"Sound" {
            return None;
        }
        return Some((sound_icon(d, ad), Affine::translate((rect[0], rect[3] - SOUND_ICON))));
    };
    let state = match d.resolve(&normal) {
        Obj::Stream(_) => None,
        Obj::Dict(states) => Some(appearance_state(ad, &states)?),
        _ => return None,
    };
    let form = match state {
        Some(state) => d.resolve(&normal).as_dict()?.get(&state)?.as_ref()?,
        None => normal.as_ref()?,
    };
    let Some(Obj::Stream(s)) = d.get(form) else { return None };
    let is_image = s.dict.name(b"Subtype") == Some(b"Image");
    let mut at = if is_image {
        // An image XObject draws into the unit square; the rect is the whole of it.
        Affine::translate((rect[0], rect[1])) * Affine::scale_non_uniform(rect[2] - rect[0], rect[3] - rect[1])
    } else {
        let bbox = rect_of(d, s.dict.get(b"BBox")?)?;
        let matrix = d.dget(&s.dict, b"Matrix").and_then(|m| {
            let v: Vec<f64> = m.as_array()?.iter().filter_map(|x| d.resolve(x).as_f64()).collect();
            (v.len() == 6).then(|| Affine::new([v[0], v[1], v[2], v[3], v[4], v[5]]))
        });
        let t = matrix.unwrap_or(Affine::IDENTITY).transform_rect_bbox(kurbo::Rect::new(bbox[0], bbox[1], bbox[2], bbox[3]));
        if t.width() <= 1e-9 || t.height() <= 1e-9 {
            return None;
        }
        Affine::translate((rect[0], rect[1])) * Affine::scale_non_uniform((rect[2] - rect[0]) / t.width(), (rect[3] - rect[1]) / t.height()) * Affine::translate((-t.x0, -t.y0))
    };
    // NoRotate (bit 5): upright on the turned page, pivoting on its top-left corner as shown.
    if flags & 16 != 0 && g.rotate != 0 {
        let to_page = g.to_page();
        let corners = [(rect[0], rect[1]), (rect[2], rect[1]), (rect[0], rect[3]), (rect[2], rect[3])].map(|(x, y)| Point::new(x, y));
        let pivot = corners.into_iter().min_by(|a, b| {
            let (pa, pb) = (to_page * *a, to_page * *b);
            (pa.x + pa.y).total_cmp(&(pb.x + pb.y))
        })?;
        let turn = Affine::rotate((g.rotate as f64).to_radians());
        at = Affine::translate(pivot.to_vec2()) * turn * Affine::translate(-pivot.to_vec2()) * at;
    }
    // A form appearance must be a form XObject to be drawn with `Do`; some files leave its type
    // out. An image XObject's type is its appearance's, and `Do` draws it as it is.
    if !is_image && s.dict.name(b"Subtype") != Some(b"Form") {
        let mut s = *s;
        s.dict.set("Type", Obj::name(b"XObject"));
        s.dict.set("Subtype", Obj::name(b"Form"));
        d.set(form, Obj::Stream(Box::new(StreamObj { dict: s.dict, data: s.data })));
    }
    Some((form, at))
}

/// The state an appearance state subdictionary's normal appearance comes from, picked in the same
/// order as the renderer (hayro-interpret): `/AS`, the only state that isn't `Off`, `Off`, then
/// the first state by name.
fn appearance_state(ad: &Dict, states: &Dict) -> Option<Vec<u8>> {
    if let Some(name) = ad.name(b"AS")
        && states.has(name)
    {
        return Some(name.to_vec());
    }
    let mut off = None;
    let mut on = Vec::new();
    for (key, _) in states.iter() {
        if key == b"Off" {
            off = Some(key.clone());
        } else {
            on.push(key.clone());
        }
    }
    if on.len() == 1 {
        return on.pop();
    }
    on.sort();
    off.or_else(|| on.into_iter().next())
}

/// A Sound annotation's standard icon (ISO 32000-2 12.5.6.16) as a form XObject: its `/Name`,
/// `Mic` for a microphone and the default Speaker otherwise, drawn at the annotation's top left.
fn sound_icon(d: &mut EditDoc, ad: &Dict) -> Ref {
    // Same geometry as the renderer's icon (vendor/hayro-interpret's appearance.rs), in a
    // 20 x 20 box: a filled capsule with a cradle and stand for `Mic`, a box and cone with two
    // waves otherwise.
    let s = if ad.name(b"Name") == Some(b"Mic") {
        "0 g 0 G 10 10 m 12.65 10 12.65 18 10 18 c 7.35 18 7.35 10 10 10 c h f 1 w 1 J 6 9 m 6 5 14 5 14 9 c S 10 5 m 10 2 l S 7 2 m 13 2 l S"
    } else {
        "0 g 0 G 2 8 4 4 re f 6 8 m 11 4 l 11 16 l 6 12 l h f 0.8 w 1 J 13 7 m 15 10 l 13 13 l S 15 5 m 18 10 l 15 15 l S"
    };
    let mut form = Dict::new();
    form.set("Type", Obj::name(b"XObject"));
    form.set("Subtype", Obj::name(b"Form"));
    form.set("BBox", Obj::Array([0.0, 0.0, SOUND_ICON, SOUND_ICON].iter().map(|x| crate::edit::real(*x)).collect()));
    d.add(Obj::Stream(Box::new(StreamObj { dict: form, data: crate::pdf::Data::Bytes(s.as_bytes().to_vec().into()) })))
}

/// Put `form` in the page's (copied) resources under a fresh name.
fn add_xobject(d: &EditDoc, res: &mut Dict, form: Ref) -> String {
    let mut xo = res.get(b"XObject").map(|x| d.resolve(x)).and_then(|x| x.as_dict().cloned()).unwrap_or_default();
    if let Some((k, _)) = xo.iter().find(|(_, v)| v.as_ref() == Some(form)) {
        return String::from_utf8_lossy(k).into_owned();
    }
    let name = (0..).map(|i| format!("RdrAnnot{i}")).find(|n| !xo.has(n.as_bytes())).unwrap_or_default();
    xo.set(name.as_bytes(), form);
    res.set("XObject", Obj::Dict(xo));
    name
}

/// Whether a page with these resources prints as an image: a layer is hidden for printing and
/// its content may be in one.
fn needs_image(d: &EditDoc, layers: &Layers, res: &Obj) -> bool {
    layers.any_off() && uses_layers(d, &d.resolve(res))
}

/// Whether content under these resources can be marked optional (a `/Properties` entry, or
/// an XObject with `/OC`, two levels deep).
fn uses_layers(d: &EditDoc, res: &Obj) -> bool {
    fn walk(d: &EditDoc, res: &Obj, depth: usize, seen: &mut HashSet<Ref>) -> bool {
        let Some(r) = res.as_dict() else { return false };
        if d.dget(r, b"Properties").and_then(|p| p.as_dict().map(|p| !p.0.is_empty())).unwrap_or(false) {
            return true;
        }
        let Some(Obj::Dict(xo)) = d.dget(r, b"XObject") else { return false };
        for (_, x) in xo.iter() {
            let Some(xr) = x.as_ref() else { continue };
            if !seen.insert(xr) {
                continue;
            }
            let Some(xd) = d.get_dict(xr) else { continue };
            if xd.has(b"OC") {
                return true;
            }
            if depth < 2
                && xd.name(b"Subtype") == Some(b"Form")
                && let Some(inner) = d.dget(&xd, b"Resources")
                && walk(d, &inner, depth + 1, seen)
            {
                return true;
            }
        }
        false
    }
    walk(d, res, 0, &mut HashSet::new())
}

/// Optional content as printed: the default configuration, with the print usage applied where
/// the document asks for it (`/AS` with the Print event).
struct Layers {
    all: Vec<Obj>,
    off: HashSet<Ref>,
}

impl Layers {
    fn read(d: &EditDoc) -> Layers {
        let none = Layers { all: vec![], off: HashSet::new() };
        let Some(cat) = d.catalog() else { return none };
        let Some(Obj::Dict(ocp)) = d.dget(&cat, b"OCProperties") else { return none };
        let all = d.dget(&ocp, b"OCGs").and_then(|g| g.as_array().cloned()).unwrap_or_default();
        let dd = d.dget(&ocp, b"D").and_then(|x| x.as_dict().cloned()).unwrap_or_default();
        let refs = |o: Option<Obj>| -> Vec<Ref> { o.and_then(|a| a.as_array().map(|a| a.iter().filter_map(|x| x.as_ref()).collect())).unwrap_or_default() };
        let base_on = dd.name(b"BaseState") != Some(b"OFF");
        let mut state: HashMap<Ref, bool> = all.iter().filter_map(|x| x.as_ref()).map(|r| (r, base_on)).collect();
        for r in refs(d.dget(&dd, b"ON")) {
            state.insert(r, true);
        }
        for r in refs(d.dget(&dd, b"OFF")) {
            state.insert(r, false);
        }
        for a in d.dget(&dd, b"AS").and_then(|a| a.as_array().cloned()).unwrap_or_default() {
            let Some(ad) = d.resolve(&a).as_dict().cloned() else { continue };
            let print = d.dget(&ad, b"Category").and_then(|c| c.as_array().map(|c| c.iter().any(|x| x.as_name() == Some(b"Print")))).unwrap_or(false);
            if d.dget(&ad, b"Event").and_then(|e| e.as_name().map(|n| n == b"Print")) != Some(true) || !print {
                continue;
            }
            for g in refs(d.dget(&ad, b"OCGs")) {
                let ps = d.get_dict(g).and_then(|gd| d.dget(&gd, b"Usage")).and_then(|u| u.as_dict().and_then(|u| d.dget(u, b"Print"))).and_then(|p| p.as_dict().and_then(|p| p.name(b"PrintState").map(|n| n.to_vec())));
                match ps.as_deref() {
                    Some(b"ON") => {
                        state.insert(g, true);
                    }
                    Some(b"OFF") => {
                        state.insert(g, false);
                    }
                    _ => {}
                }
            }
        }
        Layers { all, off: state.into_iter().filter(|(_, on)| !on).map(|(r, _)| r).collect() }
    }

    fn any_off(&self) -> bool {
        !self.off.is_empty()
    }

    /// Whether content marked with `oc` (a group or a membership dictionary) prints.
    fn visible(&self, d: &EditDoc, oc: &Obj) -> bool {
        let on = |r: Ref| !self.off.contains(&r);
        let Some(od) = d.resolve(oc).as_dict().cloned() else { return true };
        if od.name(b"Type") != Some(b"OCMD") {
            return oc.as_ref().is_none_or(on);
        }
        let groups: Vec<Ref> = match od.get(b"OCGs") {
            Some(Obj::Ref(r)) if d.resolve(&Obj::Ref(*r)).as_array().is_none() => vec![*r],
            Some(x) => d.resolve(x).as_array().map(|a| a.iter().filter_map(|x| x.as_ref()).collect()).unwrap_or_default(),
            None => return true,
        };
        if groups.is_empty() {
            return true;
        }
        match od.name(b"P").unwrap_or(b"AnyOn") {
            b"AllOn" => groups.iter().all(|g| on(*g)),
            b"AnyOff" => groups.iter().any(|g| !on(*g)),
            b"AllOff" => groups.iter().all(|g| !on(*g)),
            _ => groups.iter().any(|g| on(*g)),
        }
    }

    /// The output's optional content: every group, those off for printing off.
    fn print_config(&self) -> Option<Obj> {
        if self.all.is_empty() {
            return None;
        }
        let mut dd = Dict::new();
        dd.set("BaseState", Obj::name(b"ON"));
        let mut off: Vec<Ref> = self.off.iter().copied().collect();
        off.sort();
        dd.set("OFF", Obj::Array(off.into_iter().map(Obj::Ref).collect()));
        let mut ocp = Dict::new();
        ocp.set("OCGs", Obj::Array(self.all.clone()));
        ocp.set("D", Obj::Dict(dd));
        Some(Obj::Dict(ocp))
    }
}
