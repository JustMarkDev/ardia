//! Editing: operations (values) applied to an [`EditDoc`], saved incrementally or rewritten.
//!
//! - Page operations ([`Op::SetPages`]) pick, reorder, duplicate and combine pages of one or more
//!   documents; saving writes only the objects the kept pages reach and carries the outline,
//!   links, form fields, layers, attachments, named destinations, page labels, scripts, document
//!   actions and the open action across.
//! - Object operations (rotate, crop, metadata, stamp, redact, replace images) change a few
//!   objects; an incremental save appends just those.
//! - Authoring ([`Op::InsertBlank`], [`Op::Draw`], [`Op::AddText`], [`Op::AddImage`]): blank
//!   pages ([`blank`]), shapes ([`draw`]), text in a standard or embedded font ([`fonts`]) and
//!   images ([`picture`]) drawn into a page's content, in page space.
//! - Compression and encryption are save options: they rewrite every object, one at a time.
//!
//! Inputs are read lazily from memory-mapped files; stream data is copied as stored unless a
//! command has to change it. Our own writer rather than lopdf, which parsed every object up
//! front and held about 30 times the file's size: memory here follows the object count (the
//! renumbering map, the cross-reference table), not the file's bytes.

pub mod annots;
pub mod artwork;
pub mod assemble;
pub mod attachments;
pub mod blank;
pub mod catalog;
pub mod compress;
pub mod content;
pub mod crop;
pub mod draw;
pub(crate) mod faces;
pub mod fonts;
pub mod form_author;
pub mod forms;
pub mod greyscale;
pub(crate) mod images;
pub mod impose;
pub mod journal;
pub mod layers;
pub mod links;
pub mod media_author;
pub mod ops;
pub mod outline;
mod pages;
pub mod redact;
mod redact_paths;
pub mod repair;
pub mod scan;
pub mod script_author;
pub mod page_images;
pub mod pdfa;
pub mod picture;
pub(crate) mod scripts;
pub mod sign;
pub mod split_merge;
pub mod stamps;
pub mod text;
pub mod transition;
mod chain;
mod verify;
pub(crate) mod stamp;
pub mod watermarks;
pub mod xmp;

pub use crate::pdf::crypt::EncryptOptions;
pub use crate::pdf::{CompressOptions, EditDoc, SaveMode, SaveOptions, SaveReport, Source};
pub use blank::{insert_blank, new_blank};
pub use draw::{DrawItem, PaintStyle, PathOp, ShapeCmd, draw, parse_path};
pub use fonts::{Align, FontSpec, StandardFont, TextBox, add_text, measure as measure_text, write_standard_font};
pub use images::{ImageInput, PageSize, images_to_pdf, natural_page};
pub use ops::{Op, OpResult, ReplaceImage};
pub use picture::PlaceOpts;
pub use pages::{Metadata, get_metadata};
pub use redact::{RedactImage, RedactReport};
pub use scan::{LayerWord, ScanColour, ScanEncoding, ScanPage, scans_to_pdf};
pub use stamp::{Anchor, HeaderFooterSlot, HeaderFooterSpec, Numbering, StampFont, StampSpec, number_labels, stamp_labels, stamp_labels_ex, unknown_macro};

use crate::pdf::{Dict, Obj, Ref};
use crate::util::Bytes;
use kurbo::Affine;
use reader_core::Result;
use std::sync::Arc;

/// One output page: page `page` (0-based) of source `source`, rotated by `rotate` degrees more.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Pick {
    pub source: usize,
    pub page: usize,
    pub rotate: i32,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum OutlineMode {
    /// Keep each source's outline entries that point at kept pages (and their parents).
    #[default]
    Keep,
    /// One top-level entry per source, titled with these names, holding that source's outline.
    Files(Vec<String>),
    /// No outline.
    None,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct AssembleOptions {
    pub outline: OutlineMode,
    /// Carry form fields whose widgets are on kept pages.
    pub forms: bool,
    /// Carry the documents' attachment lists.
    pub attachments: bool,
    /// The source whose metadata (info dictionary, XMP) and viewer settings the result takes.
    pub metadata_from: usize,
}

impl Default for AssembleOptions {
    fn default() -> Self {
        Self { outline: OutlineMode::Keep, forms: true, attachments: true, metadata_from: 0 }
    }
}

/// Open a document for editing (lazily: nothing but the cross-reference table is read).
pub fn open(bytes: Arc<Bytes>, password: Option<&str>, path: Option<&std::path::Path>) -> Result<EditDoc> {
    Ok(EditDoc::open(Arc::new(source(bytes, password, path, 0)?)))
}

/// Editing the file reader-core has open (`Document::engine_file`), without reading it again.
pub fn open_engine(pdf: Arc<hayro_interpret::hayro_syntax::Pdf>, password: Option<&str>, path: Option<&std::path::Path>) -> Result<EditDoc> {
    let mut s = Source::from_engine(pdf, password, 0)?;
    s.path = path.map(|p| p.to_path_buf());
    Ok(EditDoc::open(Arc::new(s)))
}

pub fn source(bytes: Arc<Bytes>, password: Option<&str>, path: Option<&std::path::Path>, index: u16) -> Result<Source> {
    let mut s = Source::open(bytes, password, index)?;
    s.path = path.map(|p| p.to_path_buf());
    Ok(s)
}

/// A one-page PDF with nothing on its page, `w` by `h` points: a blank page to insert (as a source
/// of its own).
pub fn blank_pdf(w: f64, h: f64) -> Vec<u8> {
    let objs = [
        "<</Type/Catalog/Pages 2 0 R>>".to_string(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_string(),
        format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 {w:.2} {h:.2}]/Resources<<>>>>"),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut at = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        at.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let x = out.len();
    // Each entry 20 bytes, its end of line two (ISO 32000-2, 7.5.4): 19 read as a broken table.
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f\r\n", objs.len() + 1).as_bytes());
    for o in at {
        out.extend_from_slice(format!("{o:010} 00000 n\r\n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<</Size {}/Root 1 0 R>>\nstartxref\n{x}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

pub(crate) fn rect_of(doc: &EditDoc, o: &Obj) -> Option<[f64; 4]> {
    let a = doc.resolve(o);
    let v: Vec<f64> = a.as_array()?.iter().filter_map(|x| doc.resolve(x).as_f64()).collect();
    (v.len() >= 4).then(|| [v[0].min(v[2]), v[1].min(v[3]), v[0].max(v[2]), v[1].max(v[3])])
}

pub(crate) fn real(v: f64) -> Obj {
    let r = (v * 1000.0).round() / 1000.0;
    Obj::from(r)
}

/// A catalog and the object it lives in, to change.
pub(crate) fn catalog_of(d: &EditDoc) -> Result<(Ref, Dict)> {
    let root = d.root().ok_or_else(|| crate::util::invalid("the document has no catalog"))?;
    Ok((root, d.get_dict(root).unwrap_or_default()))
}

/// A dictionary entry of `parent`, for changing: the object it lives in when it is an indirect
/// object (the writer keeps one entry for a dictionary pages share), else `None` and the value.
pub(crate) fn sub_dict(d: &EditDoc, parent: &Dict, key: &[u8]) -> (Option<Ref>, Dict) {
    match parent.get(key) {
        Some(Obj::Ref(r)) => (Some(*r), d.get_dict(*r).unwrap_or_default()),
        Some(Obj::Dict(x)) => (None, x.clone()),
        _ => (None, Dict::new()),
    }
}

/// Put a dictionary back where `sub_dict` read it.
pub(crate) fn put_sub(d: &mut EditDoc, parent: &mut Dict, key: &[u8], reference: Option<Ref>, dict: Dict) {
    match reference {
        Some(r) => d.set(r, Obj::Dict(dict)),
        None => parent.set(key, Obj::Dict(dict)),
    }
}
/// A child tree of `/Catalog /Names` (`Dests`, `EmbeddedFiles`...), as its entries.
pub(crate) fn names_child(d: &EditDoc, cat: &Dict, key: &[u8]) -> Vec<(Vec<u8>, Obj)> {
    let Some(names) = d.dget(cat, b"Names").and_then(|o| o.as_dict().cloned()) else { return Vec::new() };
    match names.get(key) {
        Some(o) => crate::pdf::trees::read_name_tree_obj(d, o),
        None => Vec::new(),
    }
}

/// Put a child tree of `/Catalog /Names` back, leaving its other children (and entries) alone.
pub(crate) fn put_names_child(d: &mut EditDoc, cat: &mut Dict, key: &[u8], entries: Vec<(Vec<u8>, Obj)>) {
    let (names_ref, mut names) = sub_dict(d, cat, b"Names");
    if entries.is_empty() {
        names.remove(key);
    } else {
        let root = crate::pdf::trees::write_name_tree(d, entries);
        names.set(key, Obj::Ref(root));
    }
    if names.0.is_empty() {
        cat.remove(b"Names");
    } else {
        put_sub(d, cat, b"Names", names_ref, names);
    }
}

pub(crate) fn rect_obj(r: [f64; 4]) -> Obj {
    Obj::Array(r.iter().map(|v| real(*v)).collect())
}

/// A page's boxes and rotation, resolved through inheritance.
#[derive(Clone, Copy, Debug)]
pub struct PageGeom {
    pub media: [f64; 4],
    pub crop: [f64; 4],
    pub rotate: i32,
}

impl PageGeom {
    pub fn of(doc: &EditDoc, page: Ref) -> PageGeom {
        let media = doc.inherited(page, b"MediaBox").and_then(|o| rect_of(doc, &o)).unwrap_or([0.0, 0.0, 612.0, 792.0]);
        let crop = doc.inherited(page, b"CropBox").and_then(|o| rect_of(doc, &o)).unwrap_or(media);
        let rotate = doc.inherited(page, b"Rotate").and_then(|o| doc.resolve(&o).as_f64()).unwrap_or(0.0) as i32;
        PageGeom { media, crop, rotate: rotate.rem_euclid(360) / 90 * 90 }
    }

    /// The visible box: the crop box clipped to the media box.
    pub fn visible(&self) -> [f64; 4] {
        let (m, c) = (self.media, self.crop);
        let b = [c[0].max(m[0]), c[1].max(m[1]), c[2].min(m[2]), c[3].min(m[3])];
        if b[2] - b[0] < 1.0 || b[3] - b[1] < 1.0 { m } else { b }
    }

    /// Displayed width and height (after rotation).
    pub fn size(&self) -> (f64, f64) {
        let v = self.visible();
        let (w, h) = (v[2] - v[0], v[3] - v[1]);
        if self.rotate % 180 == 90 { (h, w) } else { (w, h) }
    }

    /// PDF user space to text space: the page as its content is set, before `/Rotate`: origin at
    /// the visible box's top-left, y down, the width and height it has in user space. Text set
    /// upright runs left to right here however the page is displayed ([`to_page`]).
    pub fn to_text(&self) -> Affine {
        let v = self.visible();
        Affine::new([1.0, 0.0, 0.0, -1.0, 0.0, v[3] - v[1]]) * Affine::translate((-v[0], -v[1]))
    }

    /// PDF user space to page space (the displayed page, origin top-left, y down), the same
    /// transform the reader uses.
    pub fn to_page(&self) -> Affine {
        let v = self.visible();
        let base_h = v[3] - v[1];
        let (w, h) = self.size();
        let cw90 = Affine::new([0.0, 1.0, -1.0, 0.0, 0.0, 0.0]);
        let ccw90 = Affine::new([0.0, -1.0, 1.0, 0.0, 0.0, 0.0]);
        let rot = match self.rotate {
            90 => cw90 * Affine::translate((0.0, -w)),
            180 => Affine::scale(-1.0) * Affine::translate((-w, -h)),
            270 => Affine::translate((0.0, h)) * ccw90,
            _ => Affine::IDENTITY,
        };
        rot * Affine::new([1.0, 0.0, 0.0, -1.0, 0.0, base_h]) * Affine::translate((-v[0], -v[1]))
    }

    /// A page-space rectangle in user space.
    pub fn user_rect(&self, r: [f64; 4]) -> [f64; 4] {
        let inv = self.to_page().inverse();
        let pts = [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])].map(|(x, y)| inv * kurbo::Point::new(x, y));
        let xs = pts.map(|p| p.x);
        let ys = pts.map(|p| p.y);
        [xs.iter().cloned().fold(f64::INFINITY, f64::min), ys.iter().cloned().fold(f64::INFINITY, f64::min), xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max), ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max)]
    }
}
