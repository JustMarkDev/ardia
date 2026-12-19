//! Redaction (experimental): remove what is under areas of a page, not just cover it.
//!
//! - Text: content streams are rewritten glyph by glyph. A glyph whose centre falls in an area
//!   is taken out of its string and replaced by the equivalent positioning, so the text around
//!   it stays where it was and the removed characters are gone from the file. Text inside form
//!   XObjects is handled on a private copy of the form.
//! - Images: pixels under an area are painted over in the image data itself (callers pass the
//!   decoded pixels; see [`RedactImage`]); inline images touching an area are removed.
//! - Vector graphics (drawings, signatures, text turned to outlines): what a path draws under an
//!   area is cut out of it (`redact_paths`), the rest of the path kept as it looked.
//! - Annotations touching an area are removed.
//! - A filled box is drawn over each area.
//!
//! Only the affected pages' content, fonts and images are read. Saving always rewrites the file
//! (an appended update would leave the old content in it). Callers should verify the result by
//! extracting text again (the CLI does).

use super::content::{Operation, encode, parse};
use super::images::fmt;
use super::stamp::{add_content, new_stream};
use super::{EditDoc, PageGeom, catalog_of, put_sub, rect_of, sub_dict};
use crate::pdf::{Data, Dict, Obj, Ref, StreamObj};
use kurbo::{Affine, Point};
use reader_core::{Error, ErrorKind, Result};
use std::collections::HashMap;

/// Decoded pixels of an image drawn on a redacted page, and where it is drawn (page space).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct RedactImage {
    pub image: Ref,
    pub width: u32,
    pub height: u32,
    /// 1 gray, 2 gray+alpha, 3 RGB, 4 RGBA.
    pub channels: u8,
    #[serde(with = "crate::util::b64")]
    pub data: Vec<u8>,
    /// The image's top-left, top-right, bottom-right, bottom-left pixel corners on the page.
    pub quad: [[f64; 2]; 4],
}

#[derive(Debug, Default, Clone, serde::Serialize, schemars::JsonSchema)]
pub struct RedactReport {
    pub glyphs_removed: usize,
    pub images_redacted: usize,
    pub inline_images_removed: usize,
    pub annotations_removed: usize,
    pub forms_rewritten: usize,
    /// Paths (drawings, outlined text) cut to the outside of the areas.
    #[serde(default)]
    pub paths_redacted: usize,
    /// Regions drawn again as pictures (the areas blank in them): what can't be cut exactly (a
    /// mesh shading, a tiling pattern, forms nested too deep) goes from the content, and the page
    /// around the areas looks as it did.
    #[serde(default)]
    pub regions_rasterised: usize,
    /// Soft masks (an image's shape) painted over the same areas, or dropped when unreadable.
    #[serde(default)]
    pub masks_redacted: usize,
    /// Text in fonts whose glyph widths couldn't be read: whole strings touching an area were removed.
    pub strings_removed_whole: usize,
    /// Form fields whose value went: their widget was under an area, or the value held the text.
    #[serde(default)]
    pub fields_cleared: usize,
    /// The form's XFA (every value again, as XML) went.
    #[serde(default)]
    pub xfa_removed: bool,
    /// Alternate texts (/ActualText, /Alt, /E) that went, in the content and the structure tree.
    #[serde(default)]
    pub alt_texts_removed: usize,
    /// Outline titles, metadata and annotations' text that hold the redacted text: removed when
    /// asked, else listed so the caller can say so.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden: Vec<Hidden>,
    /// Redacted terms under three non-whitespace characters, left out of the sweep of text outside
    /// the pages (a one- or two-letter term matches too much unrelated text): named so the caller
    /// warns, rather than the term being dropped silently.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub short_terms: Vec<String>,
    /// Media annotations removed because they lay over an area (their clips go with them).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub media_removed: Vec<RemovedMedia>,
    /// Actions removed because the annotation they play (`/AN`, `/TA`) was removed.
    #[serde(default)]
    pub actions_removed: usize,
}

/// A media annotation a redaction took out.
#[derive(Debug, Clone, PartialEq, serde::Serialize, schemars::JsonSchema)]
pub struct RemovedMedia {
    /// The annotation's kind: `Screen`, `RichMedia`, `Movie`, `Sound` or `3D`.
    pub kind: String,
    pub page: usize,
    /// The clip's file name, when its dictionary names one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Its declared size, when the document declares one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
}

/// A place outside the pages that holds redacted text.
#[derive(Debug, Clone, PartialEq, serde::Serialize, schemars::JsonSchema)]
pub struct Hidden {
    /// `outline` (a bookmark's title), `info` (a document property), `xmp` (the document's XMP),
    /// `page-xmp` (a page's own `/Metadata`), `pieceinfo` (a `/PieceInfo`), `ocg` (a layer's
    /// name) or `annotation` (a note's or other annotation's text).
    pub place: String,
    /// The bookmark's title, the property's name, "XMP"/"XMP on page 2", "PieceInfo"/"PieceInfo on
    /// page 2", a layer's name, or the annotation's kind and page ("Text on page 2").
    pub name: String,
    /// Whether it was removed (or only found).
    pub removed: bool,
}

#[derive(Clone)]
pub(crate) struct FontInfo {
    pub(crate) two_byte: bool,
    pub(crate) widths: HashMap<u32, f64>,
    pub(crate) default: f64,
    pub(crate) scale: f64,
    pub(crate) ascent: f64,
    pub(crate) descent: f64,
    pub(crate) known: bool,
}

pub(crate) fn font_info(d: &EditDoc, font: &Dict) -> FontInfo {
    let subtype = font.name(b"Subtype").unwrap_or(b"").to_vec();
    let mut f = FontInfo { two_byte: false, widths: HashMap::new(), default: 500.0, scale: 0.001, ascent: 0.8, descent: -0.2, known: true };
    let desc = |x: &Dict| d.dget(x, b"FontDescriptor").and_then(|o| o.as_dict().cloned());
    let metrics = |f: &mut FontInfo, fd: Option<Dict>| {
        if let Some(fd) = fd {
            if let Some(a) = d.dget(&fd, b"Ascent").and_then(|o| o.as_f64()).filter(|a| *a > 0.0) {
                f.ascent = a / 1000.0;
            }
            if let Some(x) = d.dget(&fd, b"Descent").and_then(|o| o.as_f64()).filter(|x| *x < 0.0) {
                f.descent = x / 1000.0;
            }
            if let Some(m) = d.dget(&fd, b"MissingWidth").and_then(|o| o.as_f64()) {
                f.default = m;
            }
        }
    };
    if subtype == b"Type0" {
        f.two_byte = true;
        let Some(df) = d.dget(font, b"DescendantFonts").and_then(|a| a.as_array().and_then(|a| a.first().cloned())).map(|x| d.resolve(&x)).and_then(|x| x.as_dict().cloned()) else {
            f.known = false;
            return f;
        };
        // Codes are two bytes for Identity and the predefined two-byte CMaps; other encodings
        // aren't parsed, so their text is removed by whole strings.
        let enc = font.name(b"Encoding").unwrap_or(b"");
        if !(enc.starts_with(b"Identity") || enc.ends_with(b"-UCS2-H") || enc.ends_with(b"-UCS2-V") || enc.ends_with(b"UTF16-H") || enc.ends_with(b"UTF16-V")) {
            f.known = false;
        }
        f.default = d.dget(&df, b"DW").and_then(|o| o.as_f64()).unwrap_or(1000.0);
        metrics(&mut f, desc(&df));
        if let Some(Obj::Array(w)) = d.dget(&df, b"W") {
            let w: Vec<Obj> = w.iter().map(|x| d.resolve(x)).collect();
            let mut i = 0;
            while i < w.len() {
                let Some(c) = w[i].as_f64() else { break };
                match w.get(i + 1) {
                    Some(Obj::Array(ws)) => {
                        // Codes past u32::MAX have no width (they wrapped to 0 on: the text's codes
                        // took widths the viewer doesn't give them, and it moved out from under an
                        // area, staying in the file).
                        for (k, x) in ws.iter().enumerate() {
                            if let (Some(x), Some(code)) = (d.resolve(x).as_f64(), (c as u32).checked_add(k as u32)) {
                                f.widths.insert(code, x);
                            }
                        }
                        i += 2;
                    }
                    Some(e) => {
                        let (Some(e), Some(x)) = (e.as_f64(), w.get(i + 2).and_then(|x| x.as_f64())) else { break };
                        for code in c as u32..=(e as u32).min((c as u32).saturating_add(65535)) {
                            f.widths.insert(code, x);
                        }
                        i += 3;
                    }
                    None => break,
                }
            }
        }
        return f;
    }
    if subtype == b"Type3"
        && let Some(Obj::Array(m)) = d.dget(font, b"FontMatrix")
    {
        f.scale = m.first().and_then(|x| d.resolve(x).as_f64()).unwrap_or(0.001);
        f.ascent = 0.8 / (f.scale * 1000.0);
        f.descent = -0.2 / (f.scale * 1000.0);
    }
    metrics(&mut f, desc(font));
    let first = d.dget(font, b"FirstChar").and_then(|o| o.as_f64()).unwrap_or(0.0) as u32;
    match d.dget(font, b"Widths") {
        Some(Obj::Array(ws)) => {
            for (k, x) in ws.iter().enumerate() {
                if let (Some(x), Some(code)) = (d.resolve(x).as_f64(), first.checked_add(k as u32)) {
                    f.widths.insert(code, x);
                }
            }
        }
        // Standard fonts may omit Widths: use their metrics where known, else remove whole strings.
        _ => {
            let base = font.name(b"BaseFont").unwrap_or(b"").to_vec();
            if super::stamp::standard_width(&base, b'a').is_some() {
                for c in 0..=255u8 {
                    f.widths.insert(c as u32, super::stamp::standard_width(&base, c).unwrap_or(556.0));
                }
            } else {
                f.known = false;
            }
        }
    }
    f
}

/// A Type 3 font's glyphs: little content streams, drawn through the font matrix.
struct Type3 {
    matrix: Affine,
    /// Each code's glyph procedure.
    procs: HashMap<u32, Ref>,
    resources: Option<Dict>,
    bbox: [f64; 4],
}

fn type3_of(d: &EditDoc, font: &Dict) -> Option<Type3> {
    if font.name(b"Subtype") != Some(b"Type3") {
        return None;
    }
    let matrix = d.dget(font, b"FontMatrix").and_then(|m| m.as_array().cloned()).map(|a| a.iter().map(|x| d.resolve(x)).collect::<Vec<_>>()).and_then(|a| affine_of(&a)).unwrap_or(Affine::new([0.001, 0.0, 0.0, 0.001, 0.0, 0.0]));
    let names = d.dget(font, b"CharProcs").and_then(|c| c.as_dict().cloned()).unwrap_or_default();
    let mut procs = HashMap::new();
    if let Some(Obj::Array(diffs)) = d.dget(font, b"Encoding").and_then(|e| e.as_dict().cloned()).and_then(|e| d.dget(&e, b"Differences")) {
        let mut code = 0u32;
        for x in diffs.iter().map(|x| d.resolve(x)) {
            match x {
                Obj::Int(c) => code = c as u32,
                Obj::Real(c) => code = c as u32,
                Obj::Name(n) => {
                    if let Some(Obj::Ref(r)) = names.get(&n) {
                        procs.insert(code, *r);
                    }
                    code = code.saturating_add(1);
                }
                _ => {}
            }
        }
    }
    let bbox = d.dget(font, b"FontBBox").and_then(|b| rect_of(d, &b)).unwrap_or([0.0, 0.0, 1000.0, 1000.0]);
    let resources = d.dget(font, b"Resources").and_then(|r| r.as_dict().cloned());
    Some(Type3 { matrix, procs, resources, bbox })
}

#[derive(Clone)]
struct GState {
    ctm: Affine,
    /// The text rendering mode (3 and 7 draw nothing).
    tr: f64,
    /// The clipping paths' bounds so far (page user space), when any.
    clip: Option<kurbo::Rect>,
    /// The pattern fills and strokes paint with, when they paint with one.
    fill_pat: Option<Vec<u8>>,
    stroke_pat: Option<Vec<u8>>,
    font: Option<Vec<u8>>,
    size: f64,
    tc: f64,
    tw: f64,
    th: f64,
    tl: f64,
    rise: f64,
}

struct Ctx<'a> {
    rects: &'a [[f64; 4]],
    report: &'a mut RedactReport,
    fonts: HashMap<(Vec<u8>, usize), FontInfo>,
    depth: usize,
    /// The redacted text, normalised (`norm`).
    terms: &'a [String],
    /// Marked-content ids of the page whose content lost something (for the structure tree).
    mcids: Vec<i64>,
    /// The page's user space to its page space (the displayed page), and its visible box (user).
    to_page: Affine,
    page_box: kurbo::Rect,
    /// Pictures to draw for regions that can't be cut exactly: the placeholder image, the region's
    /// pixels on the page at the scale, and the scale.
    raster: Vec<(Ref, reader_core::PixelRect, f32)>,
    /// Type 3 fonts' glyph procedures, by font as `fonts`.
    type3: HashMap<(Vec<u8>, usize), Option<std::rc::Rc<Type3>>>,
}

/// The resolution regions are drawn again at (points to pixels: 300 dpi), and the most pixels one
/// may have.
const RASTER_SCALE: f32 = 300.0 / 72.0;
const RASTER_PIXELS: f64 = 16e6;

/// `b` (a box) through `t`: the bounds of its corners.
fn xbox(t: Affine, b: [f64; 4]) -> kurbo::Rect {
    let pts = [(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])].map(|(x, y)| t * Point::new(x, y));
    pts.iter().fold(kurbo::Rect::new(pts[0].x, pts[0].y, pts[0].x, pts[0].y), |r, p| r.union_pt(*p))
}

fn touches(rects: &[[f64; 4]], b: kurbo::Rect) -> bool {
    rects.iter().any(|r| b.x0 <= r[2] && b.x1 >= r[0] && b.y0 <= r[3] && b.y1 >= r[1])
}

/// Draw `region` (page user space; content written under `ctm`) as a picture of the page as it was
/// there, with the areas blank: the operators drawing it, and the image to register. The picture is
/// made once the page's content is rewritten (`fill_rasters`). None when the region is off the page.
fn raster_patch(d: &mut EditDoc, cx: &mut Ctx, ctm: Affine, region: kurbo::Rect) -> Option<(Vec<Operation>, Added)> {
    let r = region.intersect(cx.page_box);
    if r.width() <= 0.0 || r.height() <= 0.0 || ctm.determinant().abs() < 1e-12 {
        return None;
    }
    let disp = xbox(cx.to_page, [r.x0, r.y0, r.x1, r.y1]);
    let s = RASTER_SCALE.min(((RASTER_PIXELS / (disp.area() * (RASTER_SCALE as f64).powi(2))).sqrt() as f32) * RASTER_SCALE).max(0.25);
    let s64 = s as f64;
    let (x0, y0) = ((disp.x0 * s64).floor().max(0.0), (disp.y0 * s64).floor().max(0.0));
    let (x1, y1) = ((disp.x1 * s64).ceil(), (disp.y1 * s64).ceil());
    let px = reader_core::PixelRect::new(x0 as u32, y0 as u32, (x1 - x0).max(1.0) as u32, (y1 - y0).max(1.0) as u32);
    // The pixels' own box on the page, so the picture lands where it was drawn from.
    let (px0, py0, pw, ph) = (x0 / s64, y0 / s64, (x1 - x0).max(1.0) / s64, (y1 - y0).max(1.0) / s64);
    let place = cx.to_page.inverse() * Affine::new([pw, 0.0, 0.0, -ph, px0, py0 + ph]);
    let id = d.add(Obj::Null);
    cx.raster.push((id, px, s));
    cx.report.regions_rasterised += 1;
    let name = format!("RdrR{}", id.num).into_bytes();
    let m = (ctm.inverse() * place).as_coeffs();
    let ops = vec![
        Operation::new("q", vec![]),
        Operation::new("cm", m.iter().map(|v| Obj::Real((v * 10000.0).round() / 10000.0)).collect()),
        Operation::new("Do", vec![Obj::Name(name.clone())]),
        Operation::new("Q", vec![]),
    ];
    Some((ops, (b"XObject", name, id)))
}

/// Make the pictures `raster_patch` asked for: page `page` as it is in `d` (its content not yet
/// replaced), drawn over each region, the areas (page space) blank in it.
fn fill_rasters(d: &mut EditDoc, page: usize, patches: &[(Ref, reader_core::PixelRect, f32)], areas: &[[f64; 4]]) -> Result<()> {
    if patches.is_empty() {
        return Ok(());
    }
    let src = d.sources.first().ok_or_else(|| Error::new(ErrorKind::Unsupported, "nothing to draw the page from"))?;
    let doc = reader_core::Document::from_bytes(src.data().to_vec(), src.password())?.with_overlay(d.overlay()?)?;
    for (id, px, s) in patches {
        let req = reader_core::RenderRequest { annotations: false, ..reader_core::RenderRequest::page(page, *s).region(*px) };
        let b = doc.render(&req, &reader_core::CancelToken::new())?;
        let (w, h) = (b.width as usize, b.height as usize);
        let mut rgb = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                // The pixel's centre on the page: blank inside an area.
                let (cx, cy) = ((px.x as f64 + x as f64 + 0.5) / *s as f64, (px.y as f64 + y as f64 + 0.5) / *s as f64);
                let i = (y * w + x) * 4;
                if areas.iter().any(|a| cx >= a[0] && cx <= a[2] && cy >= a[1] && cy <= a[3]) {
                    rgb.extend_from_slice(&[255, 255, 255]);
                } else {
                    rgb.extend_from_slice(&b.data[i..i + 3]);
                }
            }
        }
        let mut nd = Dict::new();
        nd.set("Type", Obj::name(b"XObject"));
        nd.set("Subtype", Obj::name(b"Image"));
        nd.set("Width", Obj::Int(w as i64));
        nd.set("Height", Obj::Int(h as i64));
        nd.set("ColorSpace", Obj::name(b"DeviceRGB"));
        nd.set("BitsPerComponent", Obj::Int(8));
        nd.set("Filter", Obj::name(b"FlateDecode"));
        d.set(*id, Obj::Stream(Box::new(StreamObj { dict: nd, data: Data::Bytes(crate::pdf::write::deflate(&rgb, 6).into()) })));
    }
    Ok(())
}

/// Whether pattern `name` paints what can't be cut as a path's colour can: a tiling pattern (its
/// cell is content), or a shading pattern of a function or a mesh (data, a picture of anything).
fn pattern_is_content(d: &EditDoc, res: &Dict, name: &[u8]) -> bool {
    let Some(p) = d.dget(res, b"Pattern").and_then(|p| p.as_dict().cloned()).and_then(|p| d.dget(&p, name)) else { return false };
    let pd = match &p {
        Obj::Stream(s) => s.dict.clone(),
        Obj::Dict(x) => x.clone(),
        _ => return false,
    };
    match pd.get(b"PatternType").and_then(|t| t.as_f64()) {
        Some(1.0) => true,
        Some(2.0) => !matches!(d.dget(&pd, b"Shading").map(|s| shading_type(&s)), Some(Some(2 | 3))),
        _ => false,
    }
}

fn shading_type(s: &Obj) -> Option<i64> {
    match s {
        Obj::Stream(s) => s.dict.get(b"ShadingType").and_then(|t| t.as_f64()).map(|t| t as i64),
        Obj::Dict(x) => x.get(b"ShadingType").and_then(|t| t.as_f64()).map(|t| t as i64),
        _ => None,
    }
}

/// Lower case, whitespace runs as one space: how redacted text is matched elsewhere.
fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn holds(text: &str, terms: &[String]) -> bool {
    let t = norm(text);
    terms.iter().any(|x| !x.is_empty() && t.contains(x.as_str()))
}

/// Keys of alternate text: what a reader or a search uses in place of the content.
const ALT: [&[u8]; 3] = [b"ActualText", b"Alt", b"E"];

/// Whether `d` has alternate text holding a term.
fn alt_holds(d: &Dict, terms: &[String]) -> bool {
    ALT.iter().any(|k| matches!(d.get(k), Some(Obj::Str(s)) if holds(&crate::util::decode_text(s), terms)))
}

/// Remove `d`'s alternate texts; how many there were.
fn strip_alt(d: &mut Dict) -> usize {
    ALT.iter().filter(|k| d.remove(k).is_some()).count()
}

/// What the gap left by removed glyphs is rounded up to, in thousandths of an em (a quarter em):
/// the exact width of what was removed would tell what it was (Bland et al., PoPETs 2023).
const GAP_QUANTUM: f64 = 250.0;

/// A box drawn over an area, its sides rounded up to a quarter of its shorter side (from its
/// lower-left corner), for the same reason: a box hugging a removed word has the word's width.
fn padded_box(u: &[f64; 4]) -> [f64; 4] {
    let (w, h) = (u[2] - u[0], u[3] - u[1]);
    let q = (w.min(h) / 4.0).max(1.0);
    [u[0], u[1], u[0] + (w / q - 1e-9).ceil() * q, u[1] + (h / q - 1e-9).ceil() * q]
}

fn hit(rects: &[[f64; 4]], p: Point) -> bool {
    rects.iter().any(|r| p.x >= r[0] && p.x <= r[2] && p.y >= r[1] && p.y <= r[3])
}

fn bbox_hits(rects: &[[f64; 4]], t: Affine, b: [f64; 4]) -> bool {
    let pts = [(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])].map(|(x, y)| t * Point::new(x, y));
    let (x0, x1) = (pts.iter().map(|p| p.x).fold(f64::INFINITY, f64::min), pts.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max));
    let (y0, y1) = (pts.iter().map(|p| p.y).fold(f64::INFINITY, f64::min), pts.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max));
    rects.iter().any(|r| x0 <= r[2] && x1 >= r[0] && y0 <= r[3] && y1 >= r[1])
}

fn affine_of(ops: &[Obj]) -> Option<Affine> {
    let v: Vec<f64> = ops.iter().filter_map(|o| o.as_f64()).collect();
    (v.len() == 6).then(|| Affine::new([v[0], v[1], v[2], v[3], v[4], v[5]]))
}

/// New operations and the form copies to register in the stream's resources (name, object).
type Rewritten = (Vec<Operation>, Vec<Added>);

/// A resource the rewritten content draws that its resources don't have yet: category, name, object.
type Added = (&'static [u8], Vec<u8>, Ref);

/// A resource entry the content no longer names: category, name, value.
type Dropped = (&'static [u8], Vec<u8>, Obj);

/// Resource categories whose entries hold what's drawn: kept only while the content still names
/// them, so an original a redaction replaced (a form, a pattern, a soft mask) doesn't stay behind.
const PRUNED: [&[u8]; 6] = [b"XObject", b"Font", b"ExtGState", b"Pattern", b"Shading", b"Properties"];

/// The resource names `ops` uses, by category.
fn names_used(ops: &[Operation]) -> HashMap<&'static [u8], std::collections::HashSet<Vec<u8>>> {
    let mut used: HashMap<&'static [u8], std::collections::HashSet<Vec<u8>>> = HashMap::new();
    let mut add = |cat: &'static [u8], o: Option<&Obj>| {
        if let Some(n) = o.and_then(|x| x.as_name()) {
            used.entry(cat).or_default().insert(n.to_vec());
        }
    };
    for op in ops {
        let o = &op.operands;
        match op.operator.as_str() {
            "Tf" => add(b"Font", o.first()),
            "Do" => add(b"XObject", o.first()),
            "gs" => add(b"ExtGState", o.first()),
            "sh" => add(b"Shading", o.first()),
            "scn" | "SCN" => add(b"Pattern", o.last()),
            "BDC" | "DP" => add(b"Properties", o.get(1)),
            _ => {}
        }
    }
    used
}

/// `res` (resolved) for the rewritten content `ops`, with `added` in, in the pruned categories
/// only what `ops` or `appearance` (the surviving annotations' appearance streams, which may
/// inherit this dictionary) names. Also what was dropped: category, name, value.
fn prune_resources(d: &EditDoc, res: &Dict, ops: &[Operation], added: &[Added], appearance: &[Operation]) -> (Dict, Vec<Dropped>) {
    let mut used = names_used(ops);
    if !appearance.is_empty() {
        for (cat, names) in names_used(appearance) {
            used.entry(cat).or_default().extend(names);
        }
    }
    let mut out = res.clone();
    let mut gone = Vec::new();
    for cat in PRUNED {
        let mut cd = d.dget(res, cat).and_then(|c| c.as_dict().cloned()).unwrap_or_default();
        for (c, n, r) in added.iter().filter(|(c, ..)| *c == cat) {
            let _ = c;
            cd.set(n.clone(), Obj::Ref(*r));
        }
        let keep = used.get(cat);
        let (kept, dropped): (Vec<_>, Vec<_>) = cd.0.into_iter().partition(|(k, _)| keep.is_some_and(|u| u.contains(k)));
        gone.extend(dropped.into_iter().map(|(k, v)| (cat, k, v)));
        if kept.is_empty() {
            out.remove(cat);
        } else {
            out.set(cat, Obj::Dict(Dict(kept)));
        }
    }
    (out, gone)
}

/// Resource names page `page` no longer uses (`gone`): taken out of every resources dictionary in
/// the page tree that maps them to the same thing, unless another page's content still names one,
/// so what they held leaves the file. `contents` keeps the pages' content read so far.
fn retire(d: &mut EditDoc, page: Ref, gone: &[Dropped], contents: &mut HashMap<Ref, Vec<u8>>) {
    if gone.is_empty() {
        return;
    }
    let pages: Vec<Ref> = (0..d.picks().len()).filter_map(|i| d.page(i).ok()).filter(|q| *q != page).collect();
    let entry = |d: &EditDoc, res: Option<Obj>, cat: &[u8], name: &[u8]| -> Option<Obj> {
        let res = d.resolve(&res?);
        let cd = d.resolve(res.as_dict()?.get(cat)?);
        cd.as_dict()?.get(name).cloned()
    };
    for (cat, name, val) in gone {
        let used = pages.iter().any(|q| {
            if entry(d, d.inherited(*q, b"Resources"), cat, name).as_ref() != Some(val) {
                return false;
            }
            let c = contents.entry(*q).or_insert_with(|| page_content(d, *q));
            names_in(c, name)
        });
        if used {
            continue;
        }
        // Every resources dictionary in the tree: the nodes' and the pages', direct or not.
        let Some(root) = d.catalog().and_then(|c| c.get(b"Pages").and_then(|p| p.as_ref())) else { continue };
        let mut stack = vec![root];
        let mut seen = std::collections::HashSet::new();
        while let Some(n) = stack.pop() {
            if !seen.insert(n) || seen.len() > 1_000_000 {
                continue;
            }
            let Some(mut nd) = d.get_dict(n) else { continue };
            if let Some(Obj::Array(kids)) = nd.get(b"Kids").map(|k| d.resolve(k)) {
                stack.extend(kids.iter().filter_map(|k| k.as_ref()));
            }
            let Some(res_obj) = nd.get(b"Resources").cloned() else { continue };
            let mut res = d.resolve(&res_obj).as_dict().cloned().unwrap_or_default();
            let Some(cat_obj) = res.get(cat).cloned() else { continue };
            let mut cd = d.resolve(&cat_obj).as_dict().cloned().unwrap_or_default();
            if cd.get(name) != Some(val) {
                continue;
            }
            cd.remove(name);
            match cat_obj {
                Obj::Ref(r) => d.set(r, Obj::Dict(cd)),
                _ => {
                    res.set(*cat, Obj::Dict(cd));
                    match res_obj {
                        Obj::Ref(r) => d.set(r, Obj::Dict(res)),
                        _ => {
                            nd.set("Resources", Obj::Dict(res));
                            d.set(n, Obj::Dict(nd));
                        }
                    }
                }
            }
        }
    }
}

/// A page's content, its streams decoded and joined.
fn page_content(d: &EditDoc, page: Ref) -> Vec<u8> {
    let parts: Vec<Obj> = match d.get_dict(page).and_then(|p| p.get(b"Contents").map(|c| d.resolve(c))) {
        Some(Obj::Array(a)) => a,
        Some(s @ Obj::Stream(_)) => vec![s],
        _ => vec![],
    };
    let mut out = Vec::new();
    for p in parts {
        if let Obj::Stream(s) = d.resolve(&p) {
            out.extend(d.stream_decoded(&s).unwrap_or_default());
            out.push(b'\n');
        }
    }
    out
}

/// Whether content bytes `c` name `/name` (as a whole name).
fn names_in(c: &[u8], name: &[u8]) -> bool {
    let delim = |b: u8| b.is_ascii_whitespace() || b"/[]()<>{}%".contains(&b);
    let mut pat = vec![b'/'];
    pat.extend_from_slice(name);
    c.windows(pat.len()).enumerate().any(|(i, w)| w == pat.as_slice() && c.get(i + pat.len()).is_none_or(|b| delim(*b)))
}

/// Rewrite one content stream. Returns the new operations and form copies to register in its
/// resources (name, object), or None when nothing changed.
fn rewrite(d: &mut EditDoc, ops: Vec<Operation>, res: &Dict, base: Affine, cx: &mut Ctx) -> Option<Rewritten> {
    let font_dict = d.dget(res, b"Font").and_then(|f| f.as_dict().cloned()).unwrap_or_default();
    let xobjects = d.dget(res, b"XObject").and_then(|f| f.as_dict().cloned()).unwrap_or_default();
    let font_scope = cx.depth;
    let mut gs = GState { ctm: base, tr: 0.0, clip: None, fill_pat: None, stroke_pat: None, font: None, size: 0.0, tc: 0.0, tw: 0.0, th: 1.0, tl: 0.0, rise: 0.0 };
    let mut stack: Vec<GState> = Vec::new();
    let (mut tm, mut tlm) = (Affine::IDENTITY, Affine::IDENTITY);
    let mut out = Vec::with_capacity(ops.len());
    let mut changed = false;
    let mut forms: Vec<Added> = Vec::new();
    let mut path = super::redact_paths::PathBuild::default();
    // Patterns whose painting under an area became a picture.
    let mut pictured: std::collections::HashSet<Vec<u8>> = std::collections::HashSet::new();
    // Type 3 glyphs an area cut, drawn as forms after their text object: the form's name, and where
    // (glyph space to this content's space).
    let mut glyph_forms: Vec<(Vec<u8>, Affine)> = Vec::new();
    // Open marked-content spans: where their BDC is in `out` (when it has a dictionary), its MCID,
    // and whether something in the span went.
    let mut spans: Vec<(Option<usize>, Option<i64>, bool)> = Vec::new();
    let mark = |spans: &mut Vec<(Option<usize>, Option<i64>, bool)>| spans.iter_mut().for_each(|s| s.2 = true);
    for op in ops {
        // A path is held until what paints it, then cut to the outside of the areas.
        match op.operator.as_str() {
            "m" | "l" | "c" | "v" | "y" | "h" | "re" | "W" | "W*" => {
                path.push(op);
                continue;
            }
            "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "n" if !path.is_empty() => {
                let p = op.operator.as_str();
                let fills = matches!(p, "f" | "F" | "f*" | "B" | "B*" | "b" | "b*");
                let strokes = matches!(p, "S" | "s" | "B" | "B*" | "b" | "b*");
                let content = |pat: &Option<Vec<u8>>| pat.as_ref().is_some_and(|n| pattern_is_content(d, res, n));
                // Painted with a pattern that is content (a tiling cell, a mesh): drawn again as a
                // picture over the path's bounds, the areas blank; its clip, if any, cut as usual.
                if ((fills && content(&gs.fill_pat)) || (strokes && content(&gs.stroke_pat))) && path.touches(gs.ctm, cx.rects) {
                    pictured.extend([fills.then(|| gs.fill_pat.clone()).flatten(), strokes.then(|| gs.stroke_pat.clone()).flatten()].into_iter().flatten());
                    let mut region = path.bbox(gs.ctm).map(|b| b.inflate(1.0, 1.0));
                    if let (Some(r), Some(c)) = (region, gs.clip) {
                        region = Some(r.intersect(c));
                    }
                    let clip = if path.clips() { path.finish(Operation::new("n", vec![]), gs.ctm, cx.rects).0 } else {
                        // The path itself goes: the picture stands for what it painted.
                        let _ = path.take_ops();
                        Vec::new()
                    };
                    if let Some((ops, add)) = region.and_then(|r| raster_patch(d, cx, gs.ctm, r)) {
                        out.extend(ops);
                        forms.push(add);
                    }
                    out.extend(clip);
                    changed = true;
                    mark(&mut spans);
                    continue;
                }
                if path.clips()
                    && let Some(b) = path.bbox(gs.ctm)
                {
                    gs.clip = Some(gs.clip.map_or(b, |c| c.intersect(b)));
                }
                let (ops, cut) = path.finish(op, gs.ctm, cx.rects);
                if cut {
                    cx.report.paths_redacted += 1;
                    changed = true;
                    mark(&mut spans);
                }
                out.extend(ops);
                continue;
            }
            _ if !path.is_empty() => out.extend(path.take_ops()),
            _ => {}
        }
        // Alternate text of a span: gone when it holds the redacted text, or when its content lost
        // something (at its EMC).
        if op.operator == "BDC" {
            let mut op = op;
            let mut at = None;
            let mut mcid = None;
            // Properties named in the resources (not optional content's, which must stay named):
            // when they have alternate text, the span takes them inline, where it can lose it;
            // the named entry is left to other spans, or goes with the names the page no longer uses.
            if op.operands.first().and_then(|t| t.as_name()) != Some(b"OC")
                && let Some(Obj::Name(n)) = op.operands.get(1)
                && let Some(p) = d.dget(res, b"Properties").and_then(|ps| ps.as_dict().cloned()).and_then(|ps| d.dget(&ps, n)).and_then(|p| p.as_dict().cloned())
                && ALT.iter().any(|k| p.has(k))
                && alt_holds(&p, cx.terms)
            {
                op.operands[1] = Obj::Dict(p);
            }
            if let (Some(Obj::Name(n)), true) = (op.operands.get(1), op.operands.first().and_then(|t| t.as_name()) != Some(b"OC")) {
                let named = d.dget(res, b"Properties").and_then(|ps| ps.as_dict().cloned()).and_then(|ps| d.dget(&ps, n)).and_then(|p| p.as_dict().cloned());
                if let Some(p) = named.filter(|p| ALT.iter().any(|k| p.has(k))) {
                    mcid = p.get(b"MCID").and_then(|m| m.as_f64()).map(|m| m as i64);
                    at = Some(out.len());
                }
            }
            if let Some(Obj::Dict(p)) = op.operands.get_mut(1) {
                mcid = p.get(b"MCID").and_then(|m| m.as_f64()).map(|m| m as i64);
                if alt_holds(p, cx.terms) {
                    cx.report.alt_texts_removed += strip_alt(p);
                    changed = true;
                }
                if ALT.iter().any(|k| p.has(k)) {
                    at = Some(out.len());
                }
            }
            spans.push((at, mcid, false));
            out.push(op);
            continue;
        }
        if op.operator == "BMC" {
            spans.push((None, None, false));
        }
        if op.operator == "EMC"
            && let Some((at, mcid, lost)) = spans.pop()
            && lost
        {
            let named = at.and_then(|i| out.get(i)).and_then(|o| o.operands.get(1)).and_then(|p| p.as_name()).map(|n| n.to_vec());
            if let Some(n) = named
                && let Some(p) = d.dget(res, b"Properties").and_then(|ps| ps.as_dict().cloned()).and_then(|ps| d.dget(&ps, &n)).and_then(|p| p.as_dict().cloned())
                && let Some(o) = at.and_then(|i| out.get_mut(i))
            {
                o.operands[1] = Obj::Dict(p);
            }
            if let Some(Obj::Dict(p)) = at.and_then(|i| out.get_mut(i)).and_then(|o: &mut Operation| o.operands.get_mut(1)) {
                cx.report.alt_texts_removed += strip_alt(p);
                changed = true;
            }
            if let Some(m) = mcid.filter(|_| cx.depth == 0) {
                cx.mcids.push(m);
            }
            // An enclosing span lost what this one did.
            mark(&mut spans);
        }
        let o = op.operands.as_slice();
        let n = |i: usize| o.get(i).and_then(|x| x.as_f64()).unwrap_or(0.0);
        match op.operator.as_str() {
            "q" => stack.push(gs.clone()),
            "Q" => {
                if let Some(s) = stack.pop() {
                    gs = s;
                }
            }
            "cm" => {
                if let Some(m) = affine_of(o) {
                    gs.ctm *= m;
                }
            }
            "BT" => {
                tm = Affine::IDENTITY;
                tlm = Affine::IDENTITY;
            }
            // Which pattern fills and strokes paint with.
            "scn" => gs.fill_pat = o.last().and_then(|x| x.as_name()).map(|x| x.to_vec()),
            "SCN" => gs.stroke_pat = o.last().and_then(|x| x.as_name()).map(|x| x.to_vec()),
            "cs" | "sc" | "g" | "rg" | "k" => gs.fill_pat = None,
            "CS" | "SC" | "G" | "RG" | "K" => gs.stroke_pat = None,
            // A shading paints the clip: an axial or radial one is clipped to the outside of the
            // areas (its colours there follow from those around them); one of a function or a
            // mesh (data, a picture of anything) is drawn again as a picture.
            "sh" => {
                let name = o.first().and_then(|x| x.as_name()).map(|x| x.to_vec()).unwrap_or_default();
                if let Some(sh) = d.dget(res, b"Shading").and_then(|s| s.as_dict().cloned()).and_then(|s| d.dget(&s, &name)) {
                    let sd = match &sh {
                        Obj::Stream(s) => s.dict.clone(),
                        Obj::Dict(x) => x.clone(),
                        _ => Dict::new(),
                    };
                    let mut extent = sd.get(b"BBox").and_then(|b| rect_of(d, b)).map(|b| xbox(gs.ctm, b)).unwrap_or(cx.page_box);
                    if let Some(c) = gs.clip {
                        extent = extent.intersect(c);
                    }
                    if touches(cx.rects, extent) {
                        changed = true;
                        mark(&mut spans);
                        if matches!(shading_type(&sh), Some(2 | 3)) {
                            let back = gs.ctm.inverse();
                            let n = |v: f64| Obj::Real((v * 1000.0).round() / 1000.0);
                            out.push(Operation::new("q", vec![]));
                            for a in cx.rects {
                                let pb = cx.page_box;
                                for b in [[pb.x0, pb.y0, pb.x1, pb.y1], *a] {
                                    let pts = [(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])].map(|(x, y)| back * Point::new(x, y));
                                    for (i, p) in pts.iter().enumerate() {
                                        out.push(Operation::new(if i == 0 { "m" } else { "l" }, vec![n(p.x), n(p.y)]));
                                    }
                                    out.push(Operation::new("h", vec![]));
                                }
                                out.push(Operation::new("W*", vec![]));
                                out.push(Operation::new("n", vec![]));
                            }
                            out.push(op);
                            out.push(Operation::new("Q", vec![]));
                        } else if let Some((ops, add)) = raster_patch(d, cx, gs.ctm, extent) {
                            out.extend(ops);
                            forms.push(add);
                        }
                        continue;
                    }
                }
            }
            // Past the depth the redactor reads, a form under an area is drawn again as a picture.
            "Do" if cx.depth >= 12 => {
                let name = o.first().and_then(|x| x.as_name()).map(|x| x.to_vec()).unwrap_or_default();
                if let Some(Obj::Stream(s)) = d.dget(&xobjects, &name)
                    && s.dict.name(b"Subtype") == Some(b"Form")
                {
                    let m = s.dict.get(b"Matrix").and_then(|x| x.as_array()).and_then(|a| affine_of(a)).unwrap_or(Affine::IDENTITY);
                    let bbox = s.dict.get(b"BBox").and_then(|b| rect_of(d, b)).unwrap_or([-1e9, -1e9, 1e9, 1e9]);
                    let mut region = xbox(gs.ctm * m, bbox);
                    if let Some(c) = gs.clip {
                        region = region.intersect(c);
                    }
                    if touches(cx.rects, region) {
                        if let Some((ops, add)) = raster_patch(d, cx, gs.ctm, region) {
                            out.extend(ops);
                            forms.push(add);
                        }
                        changed = true;
                        mark(&mut spans);
                        continue;
                    }
                }
            }
            "Tf" => {
                gs.font = o.first().and_then(|x| x.as_name()).map(|x| x.to_vec());
                gs.size = n(1);
            }
            "Tc" => gs.tc = n(0),
            "Tw" => gs.tw = n(0),
            "Tz" => gs.th = n(0) / 100.0,
            "TL" => gs.tl = n(0),
            "Ts" => gs.rise = n(0),
            "Tr" => gs.tr = n(0),
            // Type 3 glyphs cut by an area are drawn after their text object (Do isn't allowed
            // inside one).
            "ET" => {
                out.push(op);
                for (name, m) in glyph_forms.drain(..) {
                    out.push(Operation::new("q", vec![]));
                    out.push(Operation::new("cm", m.as_coeffs().iter().map(|v| Obj::Real((v * 10000.0).round() / 10000.0)).collect()));
                    out.push(Operation::new("Do", vec![Obj::Name(name)]));
                    out.push(Operation::new("Q", vec![]));
                }
                continue;
            }
            "Td" => {
                tlm *= Affine::translate((n(0), n(1)));
                tm = tlm;
            }
            "TD" => {
                gs.tl = -n(1);
                tlm *= Affine::translate((n(0), n(1)));
                tm = tlm;
            }
            "Tm" => {
                if let Some(m) = affine_of(o) {
                    tm = m;
                    tlm = m;
                }
            }
            "T*" => {
                tlm *= Affine::translate((0.0, -gs.tl));
                tm = tlm;
            }
            "Tj" | "TJ" | "'" | "\"" => {
                let mut prefix = Vec::new();
                let items: Vec<Obj> = match op.operator.as_str() {
                    "TJ" => o.first().and_then(|a| a.as_array().cloned()).unwrap_or_default(),
                    "Tj" => o.first().cloned().into_iter().collect(),
                    "'" => {
                        tlm *= Affine::translate((0.0, -gs.tl));
                        tm = tlm;
                        prefix.push(Operation::new("T*", vec![]));
                        o.first().cloned().into_iter().collect()
                    }
                    _ => {
                        gs.tw = n(0);
                        gs.tc = n(1);
                        tlm *= Affine::translate((0.0, -gs.tl));
                        tm = tlm;
                        prefix.push(Operation::new("Tw", vec![o.first().cloned().unwrap_or(Obj::Int(0))]));
                        prefix.push(Operation::new("Tc", vec![o.get(1).cloned().unwrap_or(Obj::Int(0))]));
                        prefix.push(Operation::new("T*", vec![]));
                        o.get(2).cloned().into_iter().collect()
                    }
                };
                let fname = gs.font.clone().unwrap_or_default();
                let key = (fname.clone(), font_scope);
                if !cx.fonts.contains_key(&key) {
                    let fi = d.dget(&font_dict, &fname).and_then(|f| f.as_dict().cloned()).map(|f| font_info(d, &f)).unwrap_or(FontInfo { two_byte: false, widths: HashMap::new(), default: 500.0, scale: 0.001, ascent: 0.8, descent: -0.2, known: false });
                    cx.fonts.insert(key.clone(), fi);
                }
                if !cx.type3.contains_key(&key) {
                    let t3 = d.dget(&font_dict, &fname).and_then(|f| f.as_dict().cloned()).and_then(|f| type3_of(d, &f)).map(std::rc::Rc::new);
                    cx.type3.insert(key.clone(), t3);
                }
                let t3 = cx.type3[&key].clone().filter(|_| !matches!(gs.tr as i64, 3 | 7) && gs.size != 0.0);
                let f = &cx.fonts[&key].clone();
                let trm = |tm: Affine| gs.ctm * tm * Affine::new([gs.size * gs.th, 0.0, 0.0, gs.size, 0.0, gs.rise]);
                let mut new_items: Vec<Obj> = Vec::new();
                let mut removed_here = 0;
                let mut whole = false;
                // The shift standing for the run of glyphs being removed (with any kerning inside
                // it), written once the run ends: rounded to a quarter em, so the text after it
                // doesn't keep the removed glyphs' exact width.
                let mut run: Option<f64> = None;
                let end_run = |run: &mut Option<f64>, new_items: &mut Vec<Obj>| {
                    if let Some(adj) = run.take() {
                        let q = -((-adj / GAP_QUANTUM).ceil() * GAP_QUANTUM);
                        match new_items.last_mut() {
                            Some(Obj::Real(v)) => *v += q,
                            _ => new_items.push(Obj::Real(q)),
                        }
                    }
                };
                for it in &items {
                    match it {
                        Obj::Str(bytes) => {
                            let step = if f.two_byte { 2 } else { 1 };
                            let mut keep: Vec<u8> = Vec::new();
                            for code_bytes in bytes.chunks(step) {
                                let code = code_bytes.iter().fold(0u32, |a, &b| a << 8 | b as u32);
                                let w0 = f.widths.get(&code).copied().unwrap_or(f.default) * f.scale;
                                let center = trm(tm) * Point::new(w0 / 2.0, (f.ascent + f.descent) / 2.0);
                                let space = if step == 1 && code == 32 { gs.tw } else { 0.0 };
                                let tx = (w0 * gs.size + gs.tc + space) * gs.th;
                                // A Type 3 glyph reaching into an area (by its own box, not its
                                // advance): its procedure is cut like a form, drawn after the text
                                // object, and the glyph leaves the text.
                                if let Some(t) = &t3
                                    && let Some(pr) = t.procs.get(&code)
                                    && let Some(Obj::Stream(ps)) = d.get(*pr)
                                {
                                    let m = tm * Affine::new([gs.size * gs.th, 0.0, 0.0, gs.size, 0.0, gs.rise]) * t.matrix;
                                    let body = parse(&d.stream_decoded(&ps).unwrap_or_default());
                                    let gbox = body.first().filter(|o| o.operator == "d1").and_then(|o| {
                                        let v: Vec<f64> = o.operands.iter().filter_map(|x| x.as_f64()).collect();
                                        (v.len() == 6).then(|| [v[2].min(v[4]), v[3].min(v[5]), v[2].max(v[4]), v[3].max(v[5])])
                                    });
                                    let gbox = gbox.unwrap_or(t.bbox);
                                    if bbox_hits(cx.rects, gs.ctm * m, gbox) {
                                        let body: Vec<Operation> = body.into_iter().filter(|o| o.operator != "d0" && o.operator != "d1").collect();
                                        let gres = t.resources.clone().unwrap_or_else(|| res.clone());
                                        cx.depth += 1;
                                        let r = rewrite(d, body, &gres, gs.ctm * m, cx);
                                        cx.depth -= 1;
                                        if let Some((new_ops, sub)) = r {
                                            let gres = prune_resources(d, &gres, &new_ops, &sub, &[]).0;
                                            let mut nd = Dict::new();
                                            nd.set("Type", Obj::name(b"XObject"));
                                            nd.set("Subtype", Obj::name(b"Form"));
                                            nd.set("BBox", Obj::Array(gbox.iter().map(|v| Obj::Real(*v)).collect()));
                                            nd.set("Resources", Obj::Dict(gres));
                                            nd.set("Filter", Obj::name(b"FlateDecode"));
                                            let id = d.add(Obj::Stream(Box::new(StreamObj { dict: nd, data: Data::Bytes(crate::pdf::write::deflate(&encode(&new_ops), 6).into()) })));
                                            let name = format!("RdrT{}", id.num).into_bytes();
                                            forms.push((b"XObject", name.clone(), id));
                                            glyph_forms.push((name, m));
                                            if !keep.is_empty() {
                                                new_items.push(Obj::Str(std::mem::take(&mut keep)));
                                            }
                                            let space = if step == 1 && code == 32 { gs.tw } else { 0.0 };
                                            *run.get_or_insert(0.0) += -(w0 * gs.size + gs.tc + space) * 1000.0 / gs.size;
                                            removed_here += 1;
                                            tm *= Affine::translate((tx, 0.0));
                                            continue;
                                        }
                                    }
                                }
                                let inside = hit(cx.rects, center);
                                if inside && !f.known {
                                    whole = true;
                                }
                                if inside && f.known && gs.size != 0.0 {
                                    if !keep.is_empty() {
                                        new_items.push(Obj::Str(std::mem::take(&mut keep)));
                                    }
                                    let adj = -(w0 * gs.size + gs.tc + space) * 1000.0 / gs.size;
                                    *run.get_or_insert(0.0) += adj;
                                    removed_here += 1;
                                } else {
                                    if run.is_some() {
                                        if !keep.is_empty() {
                                            new_items.push(Obj::Str(std::mem::take(&mut keep)));
                                        }
                                        end_run(&mut run, &mut new_items);
                                    }
                                    keep.extend_from_slice(code_bytes);
                                }
                                tm *= Affine::translate((tx, 0.0));
                            }
                            if !keep.is_empty() {
                                new_items.push(Obj::Str(keep));
                            }
                        }
                        other => {
                            if let Some(v) = other.as_f64() {
                                tm *= Affine::translate((-v / 1000.0 * gs.size * gs.th, 0.0));
                                match (&mut run, new_items.last_mut()) {
                                    (Some(r), _) => *r += v,
                                    (None, Some(Obj::Real(x))) => *x += v,
                                    _ => new_items.push(Obj::Real(v)),
                                }
                            }
                        }
                    }
                }
                end_run(&mut run, &mut new_items);
                if whole {
                    cx.report.strings_removed_whole += 1;
                    changed = true;
                    mark(&mut spans);
                    out.extend(prefix);
                    continue;
                }
                if removed_here > 0 {
                    cx.report.glyphs_removed += removed_here;
                    changed = true;
                    mark(&mut spans);
                    out.extend(prefix);
                    out.push(Operation::new("TJ", vec![Obj::Array(new_items)]));
                    continue;
                }
            }
            "BI" => {
                if bbox_hits(cx.rects, gs.ctm, [0.0, 0.0, 1.0, 1.0]) {
                    cx.report.inline_images_removed += 1;
                    changed = true;
                    mark(&mut spans);
                    continue;
                }
            }
            // A soft mask's group is drawn where the mask is set, with the CTM at that moment: what
            // it draws under an area is cut like a form's, in a private copy of the mask and its
            // ExtGState (the original goes with the names the page no longer uses).
            "gs" if cx.depth < 12 => {
                let name = o.first().and_then(|x| x.as_name()).map(|x| x.to_vec()).unwrap_or_default();
                if let Some(eg) = d.dget(res, b"ExtGState").and_then(|e| e.as_dict().cloned()).and_then(|e| d.dget(&e, &name)).and_then(|e| e.as_dict().cloned())
                    && let Some(sm) = d.dget(&eg, b"SMask").and_then(|s| s.as_dict().cloned())
                    && let Some(Obj::Stream(g)) = d.dget(&sm, b"G")
                {
                    let m = g.dict.get(b"Matrix").and_then(|x| x.as_array()).and_then(|a| affine_of(a)).unwrap_or(Affine::IDENTITY);
                    let bbox = g.dict.get(b"BBox").and_then(|b| rect_of(d, b)).unwrap_or([-1e9, -1e9, 1e9, 1e9]);
                    let ctm = gs.ctm * m;
                    if bbox_hits(cx.rects, ctm, bbox)
                        && let Some(content) = d.stream_decoded(&g)
                    {
                        let gres = d.dget(&g.dict, b"Resources").and_then(|r| r.as_dict().cloned()).unwrap_or_else(|| res.clone());
                        cx.depth += 1;
                        let r = rewrite(d, parse(&content), &gres, ctm, cx);
                        cx.depth -= 1;
                        if let Some((new_ops, sub)) = r {
                            let gres = prune_resources(d, &gres, &new_ops, &sub, &[]).0;
                            let mut gd = g.dict.clone();
                            gd.remove(b"DecodeParms");
                            gd.set("Filter", Obj::name(b"FlateDecode"));
                            gd.set("Resources", Obj::Dict(gres));
                            let gid = d.add(Obj::Stream(Box::new(StreamObj { dict: gd, data: Data::Bytes(crate::pdf::write::deflate(&encode(&new_ops), 6).into()) })));
                            let mut sm2 = sm.clone();
                            sm2.set("G", gid);
                            let mut eg2 = eg.clone();
                            eg2.set("SMask", Obj::Dict(sm2));
                            let eid = d.add(Obj::Dict(eg2));
                            let new_name = format!("RdrG{}", eid.num).into_bytes();
                            forms.push((b"ExtGState", new_name.clone(), eid));
                            cx.report.forms_rewritten += 1;
                            changed = true;
                            out.push(Operation::new("gs", vec![Obj::Name(new_name)]));
                            continue;
                        }
                    }
                }
            }
            "Do" if cx.depth < 12 => {
                let name = o.first().and_then(|x| x.as_name()).map(|x| x.to_vec()).unwrap_or_default();
                if let Some(Obj::Stream(s)) = d.dget(&xobjects, &name)
                    && s.dict.name(b"Subtype") == Some(b"Form")
                {
                    let m = s.dict.get(b"Matrix").and_then(|x| x.as_array()).and_then(|a| affine_of(a)).unwrap_or(Affine::IDENTITY);
                    let bbox = s.dict.get(b"BBox").and_then(|b| rect_of(d, b)).unwrap_or([-1e9, -1e9, 1e9, 1e9]);
                    let ctm = gs.ctm * m;
                    if bbox_hits(cx.rects, ctm, bbox)
                        && let Some(content) = d.stream_decoded(&s)
                    {
                        let fres = d.dget(&s.dict, b"Resources").and_then(|r| r.as_dict().cloned()).unwrap_or_else(|| res.clone());
                        cx.depth += 1;
                        let r = rewrite(d, parse(&content), &fres, ctm, cx);
                        cx.depth -= 1;
                        if let Some((new_ops, sub)) = r {
                            // A private copy (the form may be drawn elsewhere too), its resources
                            // only what it still draws: the originals it no longer names go.
                            let fres = prune_resources(d, &fres, &new_ops, &sub, &[]).0;
                            let mut nd = s.dict.clone();
                            nd.remove(b"DecodeParms");
                            nd.set("Filter", Obj::name(b"FlateDecode"));
                            nd.set("Resources", Obj::Dict(fres));
                            let id = d.add(Obj::Stream(Box::new(StreamObj { dict: nd, data: Data::Bytes(crate::pdf::write::deflate(&encode(&new_ops), 6).into()) })));
                            let new_name = format!("RdrX{}", id.num).into_bytes();
                            forms.push((b"XObject", new_name.clone(), id));
                            cx.report.forms_rewritten += 1;
                            changed = true;
                            mark(&mut spans);
                            out.push(Operation::new("Do", vec![Obj::Name(new_name)]));
                            continue;
                        }
                    }
                }
            }
            _ => {}
        }
        out.push(op);
    }
    out.extend(path.take_ops());
    // A pattern still painting elsewhere keeps being named: its cell loses what's under the areas.
    let rects = cx.rects.to_vec();
    for n in unset_pictured(&mut out, &pictured) {
        if let Some(add) = redact_cell(d, res, &n, base, &rects, cx) {
            forms.push(add);
        }
    }
    changed.then_some((out, forms))
}

/// Tiling pattern `name`, under `areas` (page user space) where content of `base` paints with it:
/// a copy whose cell lost what any tile shows under the areas (each tile repeats the cell, so the
/// cell loses it everywhere), to stand in for it under the same name.
fn redact_cell(d: &mut EditDoc, res: &Dict, name: &[u8], base: Affine, areas: &[[f64; 4]], cx: &mut Ctx) -> Option<Added> {
    let Some(Obj::Stream(p)) = d.dget(res, b"Pattern").and_then(|p| p.as_dict().cloned()).and_then(|p| d.dget(&p, name)) else { return None };
    if p.dict.get(b"PatternType").and_then(|t| t.as_f64()) != Some(1.0) {
        return None;
    }
    let m = p.dict.get(b"Matrix").and_then(|x| x.as_array()).and_then(|a| affine_of(a)).unwrap_or(Affine::IDENTITY);
    let to_user = base * m;
    let bbox = p.dict.get(b"BBox").and_then(|b| rect_of(d, b))?;
    let (xs, ys) = (p.dict.get(b"XStep").and_then(|x| x.as_f64())?.abs(), p.dict.get(b"YStep").and_then(|x| x.as_f64())?.abs());
    if to_user.determinant().abs() < 1e-12 || xs < 1e-6 || ys < 1e-6 {
        return None;
    }
    let cell = kurbo::Rect::new(bbox[0], bbox[1], bbox[2], bbox[3]);
    // The areas in the cell: each one in pattern space, less every tile offset that reaches it.
    let mut rects: Vec<[f64; 4]> = Vec::new();
    for a in areas {
        let ap = xbox(to_user.inverse(), *a);
        let (i0, i1) = (((ap.x0 - cell.x1) / xs).floor() as i64, ((ap.x1 - cell.x0) / xs).ceil() as i64);
        let (j0, j1) = (((ap.y0 - cell.y1) / ys).floor() as i64, ((ap.y1 - cell.y0) / ys).ceil() as i64);
        if (i1 - i0 + 1).saturating_mul(j1 - j0 + 1) > 4096 {
            rects = vec![bbox];
            break;
        }
        for i in i0..=i1 {
            for j in j0..=j1 {
                let r = (ap - kurbo::Vec2::new(i as f64 * xs, j as f64 * ys)).intersect(cell);
                if r.width() > 0.0 && r.height() > 0.0 {
                    rects.push([r.x0, r.y0, r.x1, r.y1]);
                }
            }
        }
    }
    // Many small pieces: the whole cell goes (the pattern paints nothing).
    if rects.len() > 64 {
        rects = vec![bbox];
    }
    let content = d.stream_decoded(&p)?;
    let pres = d.dget(&p.dict, b"Resources").and_then(|r| r.as_dict().cloned()).unwrap_or_default();
    let terms = cx.terms;
    let mut sub = Ctx { rects: &rects, report: &mut *cx.report, fonts: HashMap::new(), depth: cx.depth + 1, terms, mcids: Vec::new(), to_page: Affine::IDENTITY, page_box: kurbo::Rect::ZERO, raster: Vec::new(), type3: HashMap::new() };
    let (ops, added) = rewrite(d, parse(&content), &pres, Affine::IDENTITY, &mut sub)?;
    let pres = prune_resources(d, &pres, &ops, &added, &[]).0;
    let mut nd = p.dict.clone();
    nd.remove(b"DecodeParms");
    nd.set("Filter", Obj::name(b"FlateDecode"));
    nd.set("Resources", Obj::Dict(pres));
    let id = d.add(Obj::Stream(Box::new(StreamObj { dict: nd, data: Data::Bytes(crate::pdf::write::deflate(&encode(&ops), 6).into()) })));
    Some((b"Pattern", name.to_vec(), id))
}

/// A pattern whose painting became a picture and that nothing else in `out` paints with: the
/// operators choosing it choose plain black instead, so it's no longer named (and goes with the
/// names the content doesn't use). Returns those that still paint something.
fn unset_pictured(out: &mut [Operation], pictured: &std::collections::HashSet<Vec<u8>>) -> Vec<Vec<u8>> {
    if pictured.is_empty() {
        return Vec::new();
    }
    let name = |op: &Operation| op.operands.last().and_then(|x| x.as_name()).map(|x| x.to_vec());
    let (mut fill, mut stroke): (Option<Vec<u8>>, Option<Vec<u8>>) = (None, None);
    let mut painted = std::collections::HashSet::new();
    for op in out.iter() {
        match op.operator.as_str() {
            "scn" => fill = name(op),
            "SCN" => stroke = name(op),
            "cs" | "sc" | "g" | "rg" | "k" => fill = None,
            "CS" | "SC" | "G" | "RG" | "K" => stroke = None,
            "f" | "F" | "f*" | "Tj" | "TJ" | "'" | "\"" => painted.extend(fill.clone()),
            "S" | "s" => painted.extend(stroke.clone()),
            "B" | "B*" | "b" | "b*" => painted.extend(fill.clone().into_iter().chain(stroke.clone())),
            _ => {}
        }
    }
    for op in out.iter_mut() {
        let up = match op.operator.as_str() {
            "scn" => "g",
            "SCN" => "G",
            _ => continue,
        };
        if name(op).is_some_and(|n| pictured.contains(&n) && !painted.contains(&n)) {
            *op = Operation::new(up, vec![Obj::Int(0)]);
        }
    }
    pictured.iter().filter(|n| painted.contains(*n)).cloned().collect()
}

/// `img`'s pixels with those under `areas` (page space) set to `value` in each colour channel (the
/// alpha of gray+alpha and RGBA data left), or None when none are.
fn paint_image(img: &RedactImage, areas: &[[f64; 4]], value: u8) -> Option<Vec<u8>> {
    let [tl, tr, _, bl] = img.quad;
    let to_page = Affine::new([(tr[0] - tl[0]) / img.width as f64, (tr[1] - tl[1]) / img.width as f64, (bl[0] - tl[0]) / img.height as f64, (bl[1] - tl[1]) / img.height as f64, tl[0], tl[1]]);
    if to_page.determinant().abs() < 1e-12 {
        return None;
    }
    let inv = to_page.inverse();
    let mut data = img.data.clone();
    let ch = img.channels as usize;
    let mut any = false;
    for r in areas {
        let pts = [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])].map(|(x, y)| inv * Point::new(x, y));
        let x0 = pts.iter().map(|p| p.x).fold(f64::INFINITY, f64::min).floor().max(0.0) as u32;
        let x1 = pts.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max).ceil().min(img.width as f64) as u32;
        let y0 = pts.iter().map(|p| p.y).fold(f64::INFINITY, f64::min).floor().max(0.0) as u32;
        let y1 = pts.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max).ceil().min(img.height as f64) as u32;
        for y in y0..y1 {
            for x in x0..x1 {
                let i = ((y * img.width + x) as usize) * ch;
                for c in 0..ch.clamp(1, 3) {
                    data[i + c] = value;
                }
                any = true;
            }
        }
    }
    any.then_some(data)
}

/// A copy of soft mask `sm` (of image `img`) opaque under `areas`: 8-bit gray, at its own size.
fn paint_mask(d: &mut EditDoc, sm: &Obj, img: &RedactImage, areas: &[[f64; 4]]) -> Option<Ref> {
    let Obj::Stream(s) = d.resolve(sm) else { return None };
    let (w, h) = (s.dict.get(b"Width").and_then(|x| x.as_f64())? as u32, s.dict.get(b"Height").and_then(|x| x.as_f64())? as u32);
    if s.dict.get(b"BitsPerComponent").and_then(|x| x.as_f64()) != Some(8.0) || w == 0 || h == 0 {
        return None;
    }
    let data = d.stream_decoded(&s).filter(|x| x.len() == w as usize * h as usize)?;
    // Placed where the image is, at the mask's own resolution.
    let mask = RedactImage { image: img.image, width: w, height: h, channels: 1, data, quad: img.quad };
    let painted = paint_image(&mask, areas, 255).unwrap_or(mask.data);
    let mut nd = Dict::new();
    nd.set("Type", Obj::name(b"XObject"));
    nd.set("Subtype", Obj::name(b"Image"));
    nd.set("Width", Obj::Int(w as i64));
    nd.set("Height", Obj::Int(h as i64));
    nd.set("ColorSpace", Obj::name(b"DeviceGray"));
    nd.set("BitsPerComponent", Obj::Int(8));
    nd.set("Filter", Obj::name(b"FlateDecode"));
    if let Some(m) = s.dict.get(b"Matte") {
        nd.set("Matte", m.clone());
    }
    Some(d.add(Obj::Stream(Box::new(StreamObj { dict: nd, data: Data::Bytes(crate::pdf::write::deflate(&painted, 6).into()) }))))
}

/// What the surviving annotations draw through their appearance streams (N, then R and D as a
/// fallback): a form XObject may inherit the page's resources, so the names it draws with stay
/// when the page's are pruned.
fn appearance_ops(d: &EditDoc, annots: &[Obj]) -> Vec<Operation> {
    let mut out = Vec::new();
    for a in annots.iter().take(1_000) {
        let Some(ad) = d.resolve(a).as_dict().cloned() else { continue };
        let Some(ap) = d.dget(&ad, b"AP").and_then(|o| o.as_dict().cloned()) else { continue };
        for k in [b"N".as_slice(), b"R", b"D"] {
            if let Some(v) = ap.get(k) {
                appearance_stream(d, &d.resolve(v), &mut out, 0);
            }
        }
        if out.len() > 100_000 {
            break;
        }
    }
    out
}

fn appearance_stream(d: &EditDoc, o: &Obj, out: &mut Vec<Operation>, depth: usize) {
    if depth > 4 || out.len() > 100_000 {
        return;
    }
    match o {
        Obj::Stream(s) => {
            if let Some(c) = d.stream_decoded(s) {
                out.extend(parse(&c));
            }
        }
        Obj::Dict(m) => {
            for (_, v) in &m.0 {
                appearance_stream(d, &d.resolve(v), out, depth + 1);
            }
        }
        _ => {}
    }
}

/// The file name and declared size of a media annotation's clip, read from its dictionary alone.
fn media_note(d: &EditDoc, ad: &Dict, subtype: String) -> (String, Option<String>, Option<u64>) {
    let mut file = None;
    let mut bytes = None;
    let spec = |d: &EditDoc, o: &Obj| -> (Option<String>, Option<u64>) {
        let x = d.resolve(o);
        let Some(fs) = x.as_dict() else { return (None, None) };
        let name = fs.get(b"UF").or_else(|| fs.get(b"F")).map(|v| d.resolve(v)).and_then(|v| if let Obj::Str(s) = v { Some(crate::util::decode_text(&s)) } else { None });
        let size = d
            .dget(fs, b"EF")
            .and_then(|ef| ef.as_dict().cloned())
            .and_then(|ef| ef.get(b"UF").or_else(|| ef.get(b"F")).cloned())
            .and_then(|s| match d.resolve(&s) {
                Obj::Stream(s) => Some(s),
                _ => None,
            })
            .and_then(|s| {
                d.dget(&s.dict, b"Params").and_then(|p| p.as_dict().cloned()).and_then(|p| d.dget(&p, b"Size")).and_then(|n| n.as_f64()).map(|n| n.max(0.0) as u64).or_else(|| d.dget(&s.dict, b"Length").and_then(|n| n.as_f64()).map(|n| n.max(0.0) as u64))
            });
        (name, size)
    };
    match subtype.as_str() {
        "Movie" => {
            if let Some(mv) = d.dget(ad, b"Movie").and_then(|m| m.as_dict().cloned())
                && let Some(f) = mv.get(b"F")
            {
                let (n, b) = spec(d, f);
                file = n;
                bytes = b;
            }
        }
        "Screen" => {
            if let Some(a) = d.dget(ad, b"A").and_then(|a| a.as_dict().cloned())
                && let Some(c) = rendition_clip_dict(d, &a)
                && let Some(target) = d.dget(&c, b"D")
            {
                if let Some(dd) = d.resolve(&target).as_dict().cloned() {
                    let (n, b) = spec(d, &Obj::Dict(dd));
                    file = n;
                    bytes = b;
                }
                if let Some(cname) = c.get(b"N").map(|v| d.resolve(v)).and_then(|v| if let Obj::Str(s) = v { Some(crate::util::decode_text(&s)) } else { None }) {
                    file = file.or(Some(cname));
                }
            }
        }
        "RichMedia" => {
            if let Some(rmc) = d.dget(ad, b"RichMediaContent").and_then(|o| o.as_dict().cloned())
                && let Some(inst) = d.dget(&rmc, b"Configurations").and_then(|c| c.as_array().cloned()).and_then(|c| c.first().cloned()).and_then(|c| d.resolve(&c).as_dict().cloned()).and_then(|c| d.dget(&c, b"Instances")).and_then(|i| i.as_array().cloned()).and_then(|i| i.first().cloned()).and_then(|i| d.resolve(&i).as_dict().cloned())
                && let Some(asset) = inst.get(b"Asset")
            {
                let (n, b) = spec(d, asset);
                file = n;
                bytes = b;
            }
        }
        _ => {}
    }
    (subtype, file, bytes)
}

/// A rendition action's first clip dictionary (`/R /S /MR /C`).
fn rendition_clip_dict(d: &EditDoc, a: &Dict) -> Option<Dict> {
    let r = d.dget(a, b"R")?.as_dict().cloned()?;
    match r.name(b"S") {
        Some(b"MR") => d.dget(&r, b"C").and_then(|c| c.as_dict().cloned()),
        _ => None,
    }
}

/// The annotations `removed` plus their popup and reply family, out of every page's `/Annots`;
/// how many entries that took.
fn purge_annots(d: &mut EditDoc, removed: &mut std::collections::HashSet<Ref>) -> usize {
    // A popup names its parent and a reply its /IRT target: add them until nothing new is found
    // (a thread is shallow; the cap stops a crafted cycle).
    for _ in 0..16 {
        let mut added = false;
        for i in 0..d.page_count() {
            let Some(pid) = d.page(i).ok() else { continue };
            let Some(list) = d.get_dict(pid).and_then(|pd| pd.get(b"Annots").map(|a| d.resolve(a))).and_then(|o| o.as_array().cloned()) else { continue };
            for a in list.iter().filter_map(|a| a.as_ref()) {
                let Some(ad) = d.get_dict(a) else { continue };
                let mut link = None;
                if removed.contains(&a) {
                    link = ad.get(b"Popup").and_then(|o| o.as_ref());
                } else if ad.name(b"Subtype") == Some(b"Popup") {
                    link = ad.get(b"Parent").and_then(|o| o.as_ref());
                } else {
                    for k in [b"IRT".as_slice(), b"Popup"] {
                        if ad.get(k).and_then(|o| o.as_ref()).is_some_and(|r| removed.contains(&r)) {
                            link = Some(a);
                        }
                    }
                }
                if let Some(r) = link
                    && removed.insert(r)
                {
                    added = true;
                }
            }
        }
        if !added {
            break;
        }
    }
    let mut n = 0;
    for i in 0..d.page_count() {
        let Some(pid) = d.page(i).ok() else { continue };
        let Some(mut pd) = d.get_dict(pid) else { continue };
        let Some(list) = pd.get(b"Annots").map(|a| d.resolve(a)).and_then(|o| o.as_array().cloned()) else { continue };
        let keep: Vec<Obj> = list
            .into_iter()
            .filter(|a| {
                let hit = a.as_ref().is_some_and(|r| removed.contains(&r));
                if hit {
                    n += 1;
                }
                !hit
            })
            .collect();
        pd.set("Annots", Obj::Array(keep));
        d.set(pid, Obj::Dict(pd));
    }
    n
}

/// Actions on pages and the catalog that name a removed annotation (`/AN`, `/TA`,
/// `/Annotation`) go with it, counted; a page's or annotation's `/AA` loses just that trigger.
fn sweep_actions(d: &mut EditDoc, removed: &std::collections::HashSet<Ref>) -> usize {
    let ids: std::collections::HashSet<(u32, u16)> = removed.iter().map(|r| (r.num, r.gn)).collect();
    let mut n = 0;
    for i in 0..d.page_count() {
        let Some(pid) = d.page(i).ok() else { continue };
        let Some(pd) = d.get_dict(pid) else { continue };
        let mut updates = Vec::new();
        if let Some(list) = pd.get(b"Annots").map(|a| d.resolve(a)).and_then(|o| o.as_array().cloned()) {
            for a in list.iter().filter_map(|a| a.as_ref()) {
                let Some(mut ad) = d.get_dict(a) else { continue };
                let mut changed = false;
                if ad.get(b"A").is_some_and(|a| action_hits(d, a, &ids, 0)) {
                    ad.remove(b"A");
                    n += 1;
                    changed = true;
                }
                if let Some(Obj::Dict(aa)) = ad.get(b"AA").map(|x| d.resolve(x)) {
                    let (kept, k) = prune_aa(d, &aa, &ids);
                    if k > 0 {
                        ad.set("AA", Obj::Dict(kept));
                        n += k;
                        changed = true;
                    }
                }
                if changed {
                    updates.push((a, Obj::Dict(ad)));
                }
            }
        }
        for (r, o) in updates {
            d.set(r, o);
        }
        let mut pd = d.get_dict(pid).unwrap_or_default();
        let mut changed = false;
        if pd.get(b"OpenAction").is_some_and(|a| action_hits(d, a, &ids, 0)) {
            pd.remove(b"OpenAction");
            n += 1;
            changed = true;
        }
        if let Some(Obj::Dict(aa)) = pd.get(b"AA").map(|x| d.resolve(x)) {
            let (kept, k) = prune_aa(d, &aa, &ids);
            if k > 0 {
                pd.set("AA", Obj::Dict(kept));
                n += k;
                changed = true;
            }
        }
        if changed {
            d.set(pid, Obj::Dict(pd));
        }
    }
    if let Some(root) = d.root()
        && let Some(mut cat) = d.get_dict(root)
    {
        let mut changed = false;
        if cat.get(b"OpenAction").is_some_and(|a| action_hits(d, a, &ids, 0)) {
            cat.remove(b"OpenAction");
            n += 1;
            changed = true;
        }
        if let Some(Obj::Dict(aa)) = cat.get(b"AA").map(|x| d.resolve(x)) {
            let (kept, k) = prune_aa(d, &aa, &ids);
            if k > 0 {
                cat.set("AA", Obj::Dict(kept));
                n += k;
                changed = true;
            }
        }
        if changed {
            d.set(root, Obj::Dict(cat));
        }
    }
    n
}

fn prune_aa(d: &EditDoc, aa: &Dict, ids: &std::collections::HashSet<(u32, u16)>) -> (Dict, usize) {
    let mut out = aa.clone();
    let mut n = 0;
    let keys: Vec<Vec<u8>> = aa.0.iter().map(|(k, _)| k.clone()).collect();
    for k in keys {
        if aa.get(&k).is_some_and(|a| action_hits(d, a, ids, 0)) {
            out.remove(&k);
            n += 1;
        }
    }
    (out, n)
}

/// Whether an action names a removed annotation, directly or along its `/Next` chain.
fn action_hits(d: &EditDoc, o: &Obj, ids: &std::collections::HashSet<(u32, u16)>, depth: usize) -> bool {
    if depth > 8 {
        return false;
    }
    let Some(a) = d.resolve(o).as_dict().cloned() else { return false };
    for k in [b"AN".as_slice(), b"TA", b"Annotation"] {
        if let Some(Obj::Ref(r)) = a.get(k)
            && ids.contains(&(r.num, r.gn))
        {
            return true;
        }
    }
    match a.get(b"Next") {
        Some(Obj::Ref(_) | Obj::Dict(_)) => a.get(b"Next").is_some_and(|n| action_hits(d, n, ids, depth + 1)),
        Some(Obj::Array(arr)) => arr.iter().any(|n| action_hits(d, n, ids, depth + 1)),
        _ => false,
    }
}

/// Redact `areas` (0-based page, page-space rectangles) with a `fill` colour box over each.
/// `terms` is the text removed (what was under the areas, or the searches' matches): form values
/// and alternate texts holding it go too; outline titles, metadata and annotations' text holding it
/// go when `remove_hidden`, and are listed in the report either way.
pub fn redact(d: &mut EditDoc, areas: &[(usize, Vec<[f64; 4]>)], images: &[RedactImage], fill: Option<[f64; 3]>, terms: &[String], remove_hidden: bool) -> Result<RedactReport> {
    let mut report = RedactReport::default();
    // A term under three non-whitespace characters matches too much unrelated text to sweep the
    // document's other channels; it is named in the report rather than dropped without a trace,
    // so the caller can warn that it wasn't looked for outside the pages.
    let mut short = Vec::new();
    let terms: Vec<String> = terms
        .iter()
        .map(|t| norm(t))
        .filter(|t| {
            if t.is_empty() {
                return false;
            }
            if t.chars().filter(|c| !c.is_whitespace()).count() < 3 {
                short.push(t.clone());
                return false;
            }
            true
        })
        .collect();
    short.sort();
    short.dedup();
    report.short_terms = short;
    // What holds the text outside the pages is read before the annotations that name it go.
    report.hidden = hidden(d, &terms);
    // Widgets an area took (their fields' values go too) and, per page, the marked content that
    // lost something (its structure elements' alternate text goes).
    let mut gone: std::collections::HashSet<Ref> = std::collections::HashSet::new();
    // Every annotation an area took, by object: a malformed file can list one on two pages, and
    // the same video must not survive on the other page.
    let mut removed: std::collections::HashSet<Ref> = std::collections::HashSet::new();
    let mut lost: HashMap<Ref, Vec<i64>> = HashMap::new();
    let mut contents: HashMap<Ref, Vec<u8>> = HashMap::new();
    let picks = d.picks();
    for (p, rects) in areas {
        if rects.is_empty() {
            continue;
        }
        let pid = d.page(*p)?;
        let mut g = PageGeom::of(d, pid);
        // With a page list, a turn since is kept in the page's pick, not its /Rotate.
        g.rotate = (g.rotate + picks.get(*p).map_or(0, |k| k.rotate)).rem_euclid(360) / 90 * 90;
        let user: Vec<[f64; 4]> = rects.iter().map(|r| g.user_rect(*r)).collect();
        let mut pd = d.get_dict(pid).ok_or_else(|| Error::new(ErrorKind::InvalidPdf, "page object missing"))?;
        // The page's content, all of its streams decoded and joined.
        let mut content = Vec::new();
        let parts: Vec<Obj> = match pd.get(b"Contents").map(|c| d.resolve(c)) {
            Some(Obj::Array(a)) => a,
            Some(s @ Obj::Stream(_)) => vec![s],
            _ => vec![],
        };
        for part in parts {
            if let Obj::Stream(s) = d.resolve(&part) {
                content.extend(d.stream_decoded(&s).ok_or_else(|| Error::new(ErrorKind::Unsupported, format!("page {}: a content stream doesn't decode; nothing was redacted", p + 1)))?);
                content.push(b'\n');
            }
        }
        let res = d.inherited(pid, b"Resources").map(|o| d.resolve(&o)).and_then(|o| o.as_dict().cloned()).unwrap_or_default();
        let v = g.visible();
        let mut cx = Ctx { rects: &user, report: &mut report, fonts: HashMap::new(), depth: 0, terms: &terms, mcids: Vec::new(), to_page: g.to_page(), page_box: kurbo::Rect::new(v[0], v[1], v[2], v[3]), raster: Vec::new(), type3: HashMap::new() };
        let rewritten = rewrite(d, parse(&content), &res, Affine::IDENTITY, &mut cx);
        lost.insert(pid, std::mem::take(&mut cx.mcids));
        // The pictures of what couldn't be cut, from the page as it still is in `d`.
        let patches = std::mem::take(&mut cx.raster);
        fill_rasters(d, *p, &patches, rects)?;
        // Annotations touching an area go first: the resources of the ones that survive are
        // still needed when the page's are pruned below.
        let t = g.to_page();
        let (w, h) = g.size();
        let mut keep: Vec<Obj> = Vec::new();
        if let Some(Obj::Array(list)) = pd.get(b"Annots").map(|a| d.resolve(a)) {
            for a in list {
                let Some(ad) = d.resolve(&a).as_dict().cloned() else { keep.push(a); continue };
                let subtype = String::from_utf8_lossy(ad.name(b"Subtype").unwrap_or(b"")).into_owned();
                let media = reader_core::media::is_media_subtype(&subtype);
                let r = ad.get(b"Rect").cloned().and_then(|r| rect_of(d, &r));
                let b = r.map(|r| {
                    let pr = [(r[0], r[1]), (r[2], r[3])].map(|(x, y)| t * Point::new(x, y));
                    [pr[0].x.min(pr[1].x), pr[0].y.min(pr[1].y), pr[0].x.max(pr[1].x), pr[0].y.max(pr[1].y)]
                });
                let touches = b.is_some_and(|b| rects.iter().any(|q| b[0] <= q[2] && b[2] >= q[0] && b[1] <= q[3] && b[3] >= q[1]));
                // A media annotation with no area of its own (Rect [0 0 0 0], which writers use)
                // still plays if a click lands on it: it goes when an area covers its point or
                // the whole page.
                let degenerate = b.is_none_or(|b| b[2] - b[0] <= 1e-6 || b[3] - b[1] <= 1e-6);
                let point = media && degenerate && b.is_some_and(|b| rects.iter().any(|q| q[0] <= b[0] && b[0] <= q[2] && q[1] <= b[1] && b[1] <= q[3]));
                let whole_page = media && degenerate && rects.iter().any(|q| q[0] <= 0.5 && q[1] <= 0.5 && q[2] >= w - 0.5 && q[3] >= h - 0.5);
                if touches || point || whole_page {
                    report.annotations_removed += 1;
                    if media {
                        let note = media_note(d, &ad, subtype);
                        report.media_removed.push(RemovedMedia { kind: note.0, page: *p + 1, file: note.1, bytes: note.2 });
                    }
                    if let Obj::Ref(r) = a {
                        removed.insert(r);
                        if d.get_dict(r).is_some_and(|x| x.name(b"Subtype") == Some(b"Widget")) {
                            gone.insert(r);
                        }
                    }
                } else {
                    keep.push(a);
                }
            }
            pd.set("Annots", Obj::Array(keep.clone()));
        }
        // What the surviving annotations' appearances draw: a form may inherit the page's
        // resources, so a name only they use must stay.
        let appearance = appearance_ops(d, &keep);
        if let Some((ops, added)) = rewritten {
            let cid = new_stream(d, &encode(&ops));
            pd.set("Contents", cid);
            // The page's own resources: what its new content draws (the copies made for it in), and
            // nothing it no longer names; those leave shared dictionaries too when no page uses them.
            let (own, gone) = prune_resources(d, &res, &ops, &added, &appearance);
            pd.set("Resources", Obj::Dict(own));
            d.set(pid, Obj::Dict(pd.clone()));
            retire(d, pid, &gone, &mut contents);
        }
        if let Some([r, gg, b]) = fill {
            let mut s = format!("q {} {} {} rg\n", fmt(r), fmt(gg), fmt(b));
            for u in user.iter().map(padded_box) {
                s.push_str(&format!("{} {} {} {} re\n", fmt(u[0]), fmt(u[1]), fmt(u[2] - u[0]), fmt(u[3] - u[1])));
            }
            s.push_str("f Q\n");
            add_content(d, &mut pd, s.as_bytes(), false);
        }
        // The page's thumbnail is a picture of it as it was.
        pd.remove(b"Thumb");
        d.set(pid, Obj::Dict(pd));
    }
    // The removed annotations, their popups and their replies, out of every page (one object
    // can be listed on two pages), then the actions that pointed at them.
    if !removed.is_empty() {
        report.annotations_removed += purge_annots(d, &mut removed);
        report.actions_removed = sweep_actions(d, &removed);
    }
    // Image pixels (the image is changed wherever it is used).
    let all: Vec<[f64; 4]> = areas.iter().flat_map(|(_, r)| r.iter().copied()).collect();
    for img in images {
        let Some(data) = paint_image(img, &all, 0) else { continue };
        let old = d.get_dict(img.image).unwrap_or_default();
        let (cs, ch): (&[u8], usize) = if img.channels <= 2 { (b"DeviceGray", 1) } else { (b"DeviceRGB", 3) };
        let pixels: Vec<u8> = data.chunks_exact(img.channels as usize).flat_map(|px| px[..ch].to_vec()).collect();
        let mut nd = Dict::new();
        nd.set("Type", Obj::name(b"XObject"));
        nd.set("Subtype", Obj::name(b"Image"));
        nd.set("Width", Obj::Int(img.width as i64));
        nd.set("Height", Obj::Int(img.height as i64));
        nd.set("ColorSpace", Obj::name(cs));
        nd.set("BitsPerComponent", Obj::Int(8));
        nd.set("Filter", Obj::name(b"FlateDecode"));
        for k in [b"Interpolate".as_slice(), b"OC"] {
            if let Some(v) = old.get(k) {
                nd.set(k, v.clone());
            }
        }
        // The soft mask is the image's shape (a signature, a logo, text on a transparent ground):
        // painted opaque under the same areas, or dropped when it can't be read. An explicit mask
        // (an image) is dropped; a colour-key mask (numbers) shows nothing and stays.
        if let Some(sm) = old.get(b"SMask") {
            if let Some(r) = paint_mask(d, sm, img, &all) {
                nd.set("SMask", r);
            }
            report.masks_redacted += 1;
        }
        match old.get(b"Mask") {
            Some(Obj::Array(a)) => nd.set("Mask", Obj::Array(a.clone())),
            Some(_) => report.masks_redacted += 1,
            None => {}
        }
        d.set(img.image, Obj::Stream(Box::new(StreamObj { dict: nd, data: Data::Bytes(crate::pdf::write::deflate(&pixels, 6).into()) })));
        report.images_redacted += 1;
    }
    scrub_form(d, &gone, &terms, &mut report);
    scrub_structure(d, &lost, &terms, &mut report);
    if remove_hidden {
        if !report.hidden.is_empty() {
            remove_hidden_text(d, &terms, &report.hidden)?;
        }
        remove_hidden_media(d, &terms)?;
        report.hidden.iter_mut().for_each(|h| h.removed = true);
    }
    Ok(report)
}

/// Form fields whose widget an area took, or whose value holds the redacted text: their values go,
/// with the appearances that draw them; the widgets taken leave the form. The XFA, which holds every
/// value again, goes.
fn scrub_form(d: &mut EditDoc, gone: &std::collections::HashSet<Ref>, terms: &[String], report: &mut RedactReport) {
    let Some(cat_ref) = d.root() else { return };
    let Some(mut cat) = d.get_dict(cat_ref) else { return };
    let Some(af_obj) = cat.get(b"AcroForm").cloned() else { return };
    let mut af = d.resolve(&af_obj).as_dict().cloned().unwrap_or_default();
    let mut af_changed = false;
    if af.remove(b"XFA").is_some() {
        af.remove(b"NeedsRendering");
        report.xfa_removed = true;
        af_changed = true;
    }
    let value_holds = |v: Option<&Obj>, d: &EditDoc| match v.map(|v| d.resolve(v)) {
        Some(Obj::Str(s)) => holds(&crate::util::decode_text(&s), terms),
        Some(Obj::Array(a)) => a.iter().any(|x| matches!(d.resolve(x), Obj::Str(s) if holds(&crate::util::decode_text(&s), terms))),
        _ => false,
    };
    let keep = |list: &[Obj]| -> Vec<Obj> { list.iter().filter(|o| !matches!(o, Obj::Ref(r) if gone.contains(r))).cloned().collect() };
    // A widget taken that is a field of its own (named): the field goes with it, value and all.
    for r in gone {
        if d.get_dict(*r).is_some_and(|w| w.has(b"T")) {
            report.fields_cleared += 1;
        }
    }
    if let Some(Obj::Array(fields)) = af.get(b"Fields").map(|f| d.resolve(f)) {
        let kept = keep(&fields);
        if kept.len() != fields.len() {
            af.set("Fields", Obj::Array(kept.clone()));
            af_changed = true;
        }
        let mut stack: Vec<Ref> = kept.iter().filter_map(|o| o.as_ref()).collect();
        let mut seen = std::collections::HashSet::new();
        while let Some(r) = stack.pop() {
            if !seen.insert(r) || seen.len() > 100_000 {
                continue;
            }
            let Some(mut f) = d.get_dict(r) else { continue };
            let kids: Vec<Obj> = match f.get(b"Kids").map(|k| d.resolve(k)) {
                Some(Obj::Array(k)) => k,
                _ => vec![],
            };
            // Its widgets: itself (a field and widget in one) or its kids without a name of their own.
            let widget_kids: Vec<Ref> = kids.iter().filter_map(|k| k.as_ref()).filter(|k| d.get_dict(*k).is_some_and(|w| !w.has(b"T"))).collect();
            let took = widget_kids.iter().any(|w| gone.contains(w));
            let mut changed = false;
            if !kids.is_empty() {
                let k = keep(&kids);
                if k.len() != kids.len() {
                    f.set("Kids", Obj::Array(k.clone()));
                    changed = true;
                }
                stack.extend(k.iter().filter_map(|o| o.as_ref()));
            }
            if took || value_holds(f.get(b"V"), d) || value_holds(f.get(b"DV"), d) {
                let had = [b"V".as_slice(), b"DV", b"RV"].iter().filter(|k| f.remove(k).is_some()).count();
                // What the remaining widgets draw is the value: drawn again empty by readers.
                for w in widget_kids.iter().filter(|w| !gone.contains(w)) {
                    if let Some(mut wd) = d.get_dict(*w)
                        && (wd.remove(b"AP").is_some() | wd.remove(b"AS").is_some())
                    {
                        d.set(*w, Obj::Dict(wd));
                    }
                }
                if f.name(b"Subtype") == Some(b"Widget") {
                    f.remove(b"AP");
                    f.remove(b"AS");
                }
                if had > 0 || took {
                    report.fields_cleared += 1;
                }
                changed = true;
            }
            if changed {
                d.set(r, Obj::Dict(f));
            }
        }
    }
    if af_changed {
        match af_obj {
            Obj::Ref(ar) => d.set(ar, Obj::Dict(af)),
            _ => {
                cat.set("AcroForm", Obj::Dict(af));
                d.set(cat_ref, Obj::Dict(cat));
            }
        }
    }
}

/// Structure elements whose content lost something (a marked-content id in `lost` for their page),
/// those around them, and those whose alternate text holds the redacted text: their /ActualText,
/// /Alt and /E go.
fn scrub_structure(d: &mut EditDoc, lost: &HashMap<Ref, Vec<i64>>, terms: &[String], report: &mut RedactReport) {
    let Some(root) = d.catalog().and_then(|c| c.get(b"StructTreeRoot").cloned()) else { return };
    /// The walk's state: what it looks for, where it's been, what it took.
    struct Walk<'a> {
        lost: &'a HashMap<Ref, Vec<i64>>,
        terms: &'a [String],
        seen: std::collections::HashSet<Ref>,
        report: &'a mut RedactReport,
    }
    impl Walk<'_> {
        /// Whether `o` (under page `pg`) holds marked content that lost something; the elements in
        /// it that do, or whose alternate text holds the redacted text, lose theirs.
        fn walk(&mut self, d: &mut EditDoc, o: &Obj, pg: Option<Ref>, depth: usize) -> bool {
            if depth > 64 {
                return false;
            }
            let lost_at = |pg: Option<Ref>, m: i64| pg.and_then(|p| self.lost.get(&p)).is_some_and(|l| l.contains(&m));
            match o {
                Obj::Int(m) => lost_at(pg, *m),
                Obj::Array(a) => a.iter().fold(false, |acc, x| self.walk(d, x, pg, depth + 1) | acc),
                Obj::Dict(e) => {
                    let pg = e.get(b"Pg").and_then(|p| p.as_ref()).or(pg);
                    if e.name(b"Type") == Some(b"MCR") {
                        return e.get(b"MCID").and_then(|m| m.as_f64()).is_some_and(|m| lost_at(pg, m as i64));
                    }
                    e.get(b"K").cloned().is_some_and(|k| self.walk(d, &k, pg, depth + 1))
                }
                Obj::Ref(r) => {
                    if !self.seen.insert(*r) {
                        return false;
                    }
                    let Some(mut e) = d.get_dict(*r) else { return false };
                    if e.name(b"Type") == Some(b"OBJR") {
                        return false;
                    }
                    let pg2 = e.get(b"Pg").and_then(|p| p.as_ref()).or(pg);
                    let inner = e.get(b"K").cloned().is_some_and(|k| self.walk(d, &k, pg2, depth + 1));
                    if (inner || alt_holds(&e, self.terms)) && ALT.iter().any(|k| e.has(k)) {
                        self.report.alt_texts_removed += strip_alt(&mut e);
                        d.set(*r, Obj::Dict(e));
                    }
                    inner
                }
                _ => false,
            }
        }
    }
    let root = d.resolve(&root);
    if let Some(k) = root.as_dict().and_then(|r| r.get(b"K").cloned()) {
        Walk { lost, terms, seen: std::collections::HashSet::new(), report }.walk(d, &k, None, 0);
    }
}

/// Whether a value reachable from `o` holds a term: dictionaries, arrays, streams (their
/// dictionary and decoded data) and strings. The visited set and depth guard keep a malformed
/// file's cycle or deep tree from hanging the sweep.
fn value_holds(d: &EditDoc, o: &Obj, terms: &[String], seen: &mut std::collections::HashSet<Ref>, depth: usize) -> bool {
    if depth > 32 {
        return false;
    }
    match o {
        Obj::Str(s) => holds(&crate::util::decode_text(s), terms),
        Obj::Array(a) => a.iter().any(|x| value_holds(d, x, terms, seen, depth + 1)),
        Obj::Dict(x) => x.iter().any(|(_, v)| value_holds(d, v, terms, seen, depth + 1)),
        Obj::Stream(s) => {
            s.dict.iter().any(|(_, v)| value_holds(d, v, terms, seen, depth + 1))
                || d.stream_decoded(s).is_some_and(|b| holds(&String::from_utf8_lossy(&b), terms))
        }
        Obj::Ref(r) => seen.insert(*r) && d.get(*r).is_some_and(|v| value_holds(d, &v, terms, seen, depth + 1)),
        _ => false,
    }
}

/// Whether a /PieceInfo (or what its entries reach) holds a term.
fn piece_holds(d: &EditDoc, o: &Obj, terms: &[String]) -> bool {
    value_holds(d, o, terms, &mut std::collections::HashSet::new(), 0)
}

/// The strings in a layer order array: writers nest arrays, and an element can be an indirect
/// string (or array) a bypass would use. A reference to a dictionary names a group, whose /Name
/// the OCGs walk already reads, so it is not descended into here.
fn order_strings(d: &EditDoc, o: &Obj, out: &mut Vec<String>, seen: &mut std::collections::HashSet<Ref>, depth: usize) {
    if depth > 32 {
        return;
    }
    match o {
        Obj::Str(s) => out.push(crate::util::decode_text(s)),
        Obj::Array(a) => a.iter().for_each(|x| order_strings(d, x, out, seen, depth + 1)),
        Obj::Ref(r) => {
            if !seen.insert(*r) {
                return;
            }
            match d.get(*r) {
                Some(v @ Obj::Str(_)) | Some(v @ Obj::Array(_)) => order_strings(d, &v, out, seen, depth + 1),
                _ => {}
            }
        }
        _ => {}
    }
}

/// Outline titles, document properties, XMP metadata, /PieceInfo, layer names and annotations'
/// text that hold the redacted text.
pub fn hidden(d: &EditDoc, terms: &[String]) -> Vec<Hidden> {
    let terms: Vec<String> = terms.iter().map(|t| norm(t)).filter(|t| t.chars().filter(|c| !c.is_whitespace()).count() >= 3).collect();
    let mut out = Vec::new();
    if terms.is_empty() {
        return out;
    }
    for (_, title) in outline_items(d) {
        if holds(&title, &terms) {
            out.push(Hidden { place: "outline".into(), name: title, removed: false });
        }
    }
    if let Some(info) = d.info_ref().and_then(|r| d.get_dict(r)) {
        for (k, v) in info.iter() {
            if let Obj::Str(s) = d.resolve(v)
                && holds(&crate::util::decode_text(&s), &terms)
            {
                out.push(Hidden { place: "info".into(), name: String::from_utf8_lossy(k).into_owned(), removed: false });
            }
        }
    }
    if let Some(Obj::Stream(x)) = d.catalog().and_then(|c| c.get(b"Metadata").cloned()).map(|m| d.resolve(&m))
        && d.stream_decoded(&x).is_some_and(|b| holds(&String::from_utf8_lossy(&b), &terms))
    {
        out.push(Hidden { place: "xmp".into(), name: "XMP".into(), removed: false });
    }
    // Every reachable string that can hold page text must be swept (or listed): /PieceInfo, OCG
    // names and page /Metadata mirror what the pages say.
    if let Some(cat) = d.catalog()
        && cat.get(b"PieceInfo").is_some_and(|p| piece_holds(d, p, &terms))
    {
        out.push(Hidden { place: "pieceinfo".into(), name: "PieceInfo".into(), removed: false });
    }
    if let Some(cat) = d.catalog()
        && let Some(ocp) = d.dget(&cat, b"OCProperties").and_then(|o| o.as_dict().cloned())
    {
        if let Some(ocgs) = d.dget(&ocp, b"OCGs").and_then(|o| o.as_array().cloned()) {
            for o in ocgs {
                let Some(g) = d.resolve(&o).as_dict().cloned() else { continue };
                if let Some(Obj::Str(name)) = d.dget(&g, b"Name") {
                    let name = crate::util::decode_text(&name);
                    if holds(&name, &terms) {
                        out.push(Hidden { place: "ocg".into(), name, removed: false });
                    }
                }
            }
        }
        // A configuration's own name, and order strings when a writer put text there.
        if let Some(cfg) = d.dget(&ocp, b"D").and_then(|o| o.as_dict().cloned()) {
            if let Some(Obj::Str(name)) = d.dget(&cfg, b"Name") {
                let name = crate::util::decode_text(&name);
                if holds(&name, &terms) {
                    out.push(Hidden { place: "ocg".into(), name, removed: false });
                }
            }
            if let Some(order) = d.dget(&cfg, b"Order") {
                let mut names = Vec::new();
                order_strings(d, &order, &mut names, &mut std::collections::HashSet::new(), 0);
                for name in names.into_iter().filter(|n| holds(n, &terms)) {
                    out.push(Hidden { place: "ocg".into(), name, removed: false });
                }
            }
        }
    }
    for (p, r) in d.pages().iter().enumerate() {
        let Some(pd) = d.get_dict(*r) else { continue };
        if pd.get(b"PieceInfo").is_some_and(|x| piece_holds(d, x, &terms)) {
            out.push(Hidden { place: "pieceinfo".into(), name: format!("PieceInfo on page {}", p + 1), removed: false });
        }
        if let Some(Obj::Stream(x)) = pd.get(b"Metadata").map(|m| d.resolve(m))
            && d.stream_decoded(&x).is_some_and(|b| holds(&String::from_utf8_lossy(&b), &terms))
        {
            out.push(Hidden { place: "page-xmp".into(), name: format!("XMP on page {}", p + 1), removed: false });
        }
    }
    let (shared_specs, shared_streams) = shared_media(d);
    for (p, _, a) in annot_items(d) {
        if ANNOT_TEXT.iter().any(|k| annot_text(d, &a, k).is_some_and(|t| holds(&t, &terms))) {
            let kind = String::from_utf8_lossy(a.name(b"Subtype").unwrap_or(b"Annot")).into_owned();
            out.push(Hidden { place: "annotation".into(), name: format!("{kind} on page {}", p + 1), removed: false });
        }
        // A clip's file name, title or /Alt names the person or the document as plainly as a
        // note does, and the same bytes may sit in the attachment list, where removing the
        // annotation leaves them.
        let subtype = String::from_utf8_lossy(a.name(b"Subtype").unwrap_or(b"Annot")).into_owned();
        if reader_core::media::is_media_subtype(&subtype) {
            let (names, refs) = media_clip(d, &a);
            let also = refs.iter().any(|r| shared_specs.contains(r) || shared_streams.contains(r));
            let named = names.iter().find(|n| holds(n, &terms));
            if named.is_some() || also {
                let what = named.or_else(|| names.first()).cloned().unwrap_or_else(|| "a clip".into());
                let tail = if also { " (also an attachment)" } else { "" };
                out.push(Hidden { place: "media".into(), name: format!("{subtype} on page {}: {what}{tail}", p + 1), removed: false });
            }
        }
    }
    out
}

/// What an annotation says besides its look: the note, its author, its subject, its rich text,
/// and the words another editor's redaction mark carries.
const ANNOT_TEXT: [&[u8]; 5] = [b"Contents", b"T", b"Subj", b"RC", b"OverlayText"];

/// The file specifications and streams of `/Names /EmbeddedFiles` and `/AF`.
fn shared_media(d: &EditDoc) -> (std::collections::HashSet<Ref>, std::collections::HashSet<Ref>) {
    let mut specs = std::collections::HashSet::new();
    let mut streams = std::collections::HashSet::new();
    for (_, v) in embedded_files(d) {
        if let Some(r) = v.as_ref() {
            specs.insert(r);
        }
        if let Some(ef) = d.dget(&d.resolve(&v).as_dict().cloned().unwrap_or_default(), b"EF").and_then(|e| e.as_dict().cloned()) {
            for k in [b"UF".as_slice(), b"F", b"Unix", b"DOS", b"Mac"] {
                if let Some(r) = ef.get(k).and_then(|s| s.as_ref()) {
                    streams.insert(r);
                }
            }
        }
    }
    if let Some(cat) = d.catalog()
        && let Some(af) = d.dget(&cat, b"AF").and_then(|a| a.as_array().cloned())
    {
        specs.extend(af.iter().filter_map(|o| o.as_ref()));
    }
    (specs, streams)
}

/// Every `/Names /EmbeddedFiles` entry as (key, file specification), name trees walked.
fn embedded_files(d: &EditDoc) -> Vec<(Vec<u8>, Obj)> {
    let mut out = Vec::new();
    let Some(cat) = d.catalog() else { return out };
    let Some(tree) = d.dget(&cat, b"Names").and_then(|n| n.as_dict().cloned()).and_then(|n| n.get(b"EmbeddedFiles").cloned()) else { return out };
    let mut stack = vec![(tree, 0)];
    let mut seen = std::collections::HashSet::new();
    while let Some((node, depth)) = stack.pop() {
        if depth > 32 {
            continue;
        }
        if let Some(r) = node.as_ref()
            && !seen.insert(r)
        {
            continue;
        }
        let Some(nd) = d.resolve(&node).as_dict().cloned() else { continue };
        if let Some(arr) = nd.get(b"Names").and_then(|a| d.resolve(a).as_array().cloned()) {
            for pair in arr.chunks(2) {
                if let [k, v] = pair
                    && let Some(key) = match d.resolve(k) {
                        Obj::Str(s) => Some(crate::util::decode_text(&s)),
                        _ => None,
                    }
                {
                    out.push((key.into_bytes(), v.clone()));
                }
            }
        }
        if let Some(kids) = nd.get(b"Kids").and_then(|a| d.resolve(a).as_array().cloned()) {
            stack.extend(kids.into_iter().rev().map(|k| (k, depth + 1)));
        }
    }
    out
}

/// A media annotation's clip names (file, `/N`, `/Alt`) and references (its file specification
/// and embedded stream), read from dictionaries alone.
fn media_clip(d: &EditDoc, ad: &Dict) -> (Vec<String>, Vec<Ref>) {
    let mut names = Vec::new();
    let mut refs = Vec::new();
    let subtype = ad.name(b"Subtype").unwrap_or(b"");
    match subtype {
        b"Movie" => {
            if let Some(mv) = d.dget(ad, b"Movie").and_then(|m| m.as_dict().cloned())
                && let Some(f) = mv.get(b"F")
            {
                spec_names(d, f, &mut names, &mut refs);
            }
        }
        b"Screen" => {
            if let Some(a) = d.dget(ad, b"A").and_then(|a| a.as_dict().cloned())
                && let Some(c) = rendition_clip_dict(d, &a)
            {
                clip_names(d, &c, &mut names, &mut refs);
            }
        }
        b"RichMedia" => {
            if let Some(rmc) = d.dget(ad, b"RichMediaContent").and_then(|o| o.as_dict().cloned()) {
                let first = d.dget(&rmc, b"Configurations").and_then(|c| c.as_array().cloned()).and_then(|c| c.first().cloned()).and_then(|c| d.resolve(&c).as_dict().cloned()).and_then(|c| d.dget(&c, b"Instances")).and_then(|i| i.as_array().cloned()).and_then(|i| i.first().cloned()).and_then(|i| d.resolve(&i).as_dict().cloned());
                if let Some(inst) = first
                    && let Some(asset) = inst.get(b"Asset")
                {
                    spec_names(d, asset, &mut names, &mut refs);
                }
            }
        }
        _ => {}
    }
    (names, refs)
}

/// A file specification's names and the references a shared clip may be known by.
fn spec_names(d: &EditDoc, o: &Obj, names: &mut Vec<String>, refs: &mut Vec<Ref>) {
    if let Some(r) = o.as_ref() {
        refs.push(r);
    }
    let x = d.resolve(o);
    let Some(fs) = x.as_dict() else { return };
    for k in [b"UF".as_slice(), b"F"] {
        if let Some(v) = fs.get(k)
            && let Obj::Str(s) = d.resolve(v)
        {
            names.push(crate::util::decode_text(&s));
        }
    }
    if let Some(ef) = d.dget(fs, b"EF").and_then(|e| e.as_dict().cloned()) {
        for k in [b"UF".as_slice(), b"F", b"Unix", b"DOS", b"Mac"] {
            if let Some(r) = ef.get(k).and_then(|s| s.as_ref()) {
                refs.push(r);
            }
        }
    }
}

/// A media clip dictionary's names and references.
fn clip_names(d: &EditDoc, c: &Dict, names: &mut Vec<String>, refs: &mut Vec<Ref>) {
    for k in [b"N".as_slice(), b"CT"] {
        if let Some(Obj::Str(s)) = c.get(k).map(|v| d.resolve(v)) {
            names.push(crate::util::decode_text(&s));
        }
    }
    if let Some(alt) = c.get(b"Alt").and_then(|a| d.resolve(a).as_array().cloned()).and_then(|a| a.first().cloned())
        && let Obj::Str(s) = d.resolve(&alt)
    {
        names.push(crate::util::decode_text(&s));
    }
    if let Some(data) = c.get(b"D") {
        match d.resolve(data) {
            Obj::Dict(_) => spec_names(d, data, names, refs),
            Obj::Str(s) => names.push(crate::util::decode_text(&s)),
            Obj::Stream(_) => {
                if let Some(r) = data.as_ref() {
                    refs.push(r);
                }
            }
            _ => {}
        }
    }
}

fn annot_text(d: &EditDoc, a: &Dict, key: &[u8]) -> Option<String> {
    match a.get(key).map(|v| d.resolve(v)) {
        Some(Obj::Str(s)) => Some(crate::util::decode_text(&s)),
        _ => None,
    }
}

/// The pages' annotations (page, reference, dictionary), each once. Widgets aside: their text is
/// the form's (`scrub_form`).
fn annot_items(d: &EditDoc) -> Vec<(usize, Ref, Dict)> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for p in 0..d.page_count() {
        let Some(pd) = d.page(p).ok().and_then(|r| d.get_dict(r)) else { continue };
        let Some(Obj::Array(list)) = pd.get(b"Annots").map(|a| d.resolve(a)) else { continue };
        for r in list.iter().filter_map(|a| a.as_ref()) {
            if let Some(a) = d.get_dict(r).filter(|a| a.name(b"Subtype") != Some(b"Widget"))
                && seen.insert(r)
            {
                out.push((p, r, a));
            }
        }
    }
    out
}

/// `text` with each match of a term as written (case aside) made "█"; a match with other spacing
/// takes the whole text.
fn blot(text: &str, terms: &[String]) -> String {
    let mut t = text.to_string();
    for term in terms {
        while let Some(i) = t.to_lowercase().find(term.as_str()).filter(|i| t.is_char_boundary(*i) && t.is_char_boundary(i + term.len())) {
            t.replace_range(i..i + term.len(), "█");
        }
    }
    if holds(&t, terms) {
        t = "█".into();
    }
    t
}

/// The outline's items (reference, title), depth first.
fn outline_items(d: &EditDoc) -> Vec<(Ref, String)> {
    let mut out = Vec::new();
    let Some(first) = d.catalog().and_then(|c| c.get(b"Outlines").cloned()).and_then(|o| d.resolve(&o).as_dict().cloned()).and_then(|o| o.get(b"First").and_then(|f| f.as_ref())) else { return out };
    let mut stack = vec![first];
    let mut seen = std::collections::HashSet::new();
    while let Some(r) = stack.pop() {
        if !seen.insert(r) || seen.len() > 100_000 {
            continue;
        }
        let Some(item) = d.get_dict(r) else { continue };
        if let Some(Obj::Str(t)) = item.get(b"Title").map(|t| d.resolve(t)) {
            out.push((r, crate::util::decode_text(&t)));
        }
        stack.extend(item.get(b"Next").and_then(|n| n.as_ref()));
        stack.extend(item.get(b"First").and_then(|n| n.as_ref()));
    }
    out
}

/// Blot every string reachable from `o` that holds a term, following references (whose objects
/// are written back) through dictionaries, arrays and streams; guarded like `value_holds`.
/// Returns whether anything changed.
fn blot_value(d: &mut EditDoc, o: &mut Obj, terms: &[String], seen: &mut std::collections::HashSet<Ref>, depth: usize) -> bool {
    if depth > 32 {
        return false;
    }
    match o {
        Obj::Str(s) => {
            let text = crate::util::decode_text(s);
            if holds(&text, terms) {
                *s = crate::util::encode_text(&blot(&text, terms));
                true
            } else {
                false
            }
        }
        Obj::Array(a) => a.iter_mut().fold(false, |changed, x| blot_value(d, x, terms, seen, depth + 1) | changed),
        Obj::Dict(x) => {
            let keys: Vec<Vec<u8>> = x.iter().map(|(k, _)| k.clone()).collect();
            keys.into_iter().fold(false, |changed, k| x.get_mut(&k).is_some_and(|v| blot_value(d, v, terms, seen, depth + 1)) | changed)
        }
        Obj::Stream(s) => {
            let keys: Vec<Vec<u8>> = s.dict.iter().map(|(k, _)| k.clone()).collect();
            keys.into_iter().fold(false, |changed, k| s.dict.get_mut(&k).is_some_and(|v| blot_value(d, v, terms, seen, depth + 1)) | changed)
        }
        Obj::Ref(r) => {
            let r = *r;
            if !seen.insert(r) {
                return false;
            }
            let Some(mut v) = d.get(r) else { return false };
            if blot_value(d, &mut v, terms, seen, depth + 1) {
                d.set(r, v);
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

/// Drop a catalog or page /PieceInfo that holds a term: the application's private data (and any
/// stream it reaches) is gone, not blotched, since it is optional.
fn remove_piece_info(d: &mut EditDoc, terms: &[String]) -> Result<()> {
    if let Ok((root, mut cat)) = catalog_of(d)
        && cat.get(b"PieceInfo").is_some_and(|p| piece_holds(d, p, terms))
    {
        cat.remove(b"PieceInfo");
        d.set(root, Obj::Dict(cat));
    }
    for p in d.pages() {
        let Some(mut pd) = d.get_dict(p) else { continue };
        if pd.get(b"PieceInfo").is_some_and(|x| piece_holds(d, x, terms)) {
            pd.remove(b"PieceInfo");
            d.set(p, Obj::Dict(pd));
        }
    }
    Ok(())
}

/// Drop a page's own /Metadata stream when it holds a term (the document's is handled with the
/// other XMP).
fn remove_page_metadata(d: &mut EditDoc, terms: &[String]) -> Result<()> {
    for p in d.pages() {
        let Some(mut pd) = d.get_dict(p) else { continue };
        let holds_text = match pd.get(b"Metadata").map(|m| d.resolve(m)) {
            Some(Obj::Stream(x)) => d.stream_decoded(&x).is_some_and(|b| holds(&String::from_utf8_lossy(&b), terms)),
            _ => false,
        };
        if holds_text {
            pd.remove(b"Metadata");
            d.set(p, Obj::Dict(pd));
        }
    }
    Ok(())
}

/// Blot the layer names (and any strings in the default configuration's order) holding a term.
fn remove_ocg_names(d: &mut EditDoc, terms: &[String]) -> Result<()> {
    let Ok((root, mut cat)) = catalog_of(d) else { return Ok(()) };
    let (ocp_ref, mut ocp) = sub_dict(d, &cat, b"OCProperties");
    if ocp.0.is_empty() {
        return Ok(());
    }
    let mut value = Obj::Dict(ocp);
    let changed = blot_value(d, &mut value, terms, &mut std::collections::HashSet::new(), 0);
    if changed && let Obj::Dict(new) = value {
        ocp = new;
        put_sub(d, &mut cat, b"OCProperties", ocp_ref, ocp);
        d.set(root, Obj::Dict(cat));
    }
    Ok(())
}

/// Take the redacted text out of what `hidden` found: out of outline titles and annotations' text
/// (each match becomes "█"), the properties holding it, the XMP metadata, /PieceInfo, layer names
/// and page metadata.
fn remove_hidden_text(d: &mut EditDoc, terms: &[String], found: &[Hidden]) -> Result<()> {
    for (r, title) in outline_items(d) {
        if !holds(&title, terms) {
            continue;
        }
        if let Some(mut item) = d.get_dict(r) {
            item.set("Title", Obj::Str(crate::util::encode_text(&blot(&title, terms))));
            d.set(r, Obj::Dict(item));
        }
    }
    for (_, r, mut a) in annot_items(d) {
        let mut changed = false;
        for k in ANNOT_TEXT {
            if let Some(t) = annot_text(d, &a, k).filter(|t| holds(t, terms)) {
                a.set(k, Obj::Str(crate::util::encode_text(&blot(&t, terms))));
                changed = true;
            }
        }
        // A text box's appearance draws its text: readers draw it again from what's left.
        if changed && a.name(b"Subtype") == Some(b"FreeText") {
            a.remove(b"AP");
        }
        if changed {
            d.set(r, Obj::Dict(a));
        }
    }
    if found.iter().any(|h| h.place == "pieceinfo") {
        remove_piece_info(d, terms)?;
    }
    if found.iter().any(|h| h.place == "page-xmp") {
        remove_page_metadata(d, terms)?;
    }
    if found.iter().any(|h| h.place == "ocg") {
        remove_ocg_names(d, terms)?;
    }
    let keys: Vec<(String, Option<String>)> = found.iter().filter(|h| h.place == "info").map(|h| (h.name.clone(), None)).collect();
    let xmp = found.iter().any(|h| h.place == "xmp");
    if !keys.is_empty() || xmp {
        super::pages::set_metadata(d, &keys, false, xmp)?;
    }
    Ok(())
}


/// The images drawn under `areas` (pages of `d` as edited, page space), decoded, for
/// [`super::Op::Redact`] to paint their pixels over. They're found in each page's own file and placed
/// through the page as it is now (turned or cropped since); an image an earlier redaction already
/// painted is taken as painted, so painting again keeps what that one removed. Inline images
/// aren't listed (the redactor removes them).
pub fn images_under(d: &EditDoc, areas: &[(usize, Vec<[f64; 4]>)]) -> Result<Vec<RedactImage>> {
    use crate::inspect::{ExtractMode, Inspector, PixelData};
    use std::collections::HashSet;
    use std::sync::Mutex;
    let picks = d.picks();
    let mut inspectors: HashMap<usize, Inspector> = HashMap::new();
    let mut out: Vec<RedactImage> = Vec::new();
    let mut seen: HashSet<Ref> = HashSet::new();
    for (p, rects) in areas {
        let Some(pick) = picks.get(*p).copied() else { return Err(Error::page(*p, picks.len())) };
        let src = d.sources[pick.source].clone();
        if let std::collections::hash_map::Entry::Vacant(e) = inspectors.entry(pick.source) {
            e.insert(Inspector::open(src.bytes.clone(), src.password())?);
        }
        let insp = &inspectors[&pick.source];
        // From the file's own page space to the page's as edited. A page inserted since opening
        // (from images) isn't in the file the inspector reads: refused rather than leave its
        // pixels unpainted.
        let page_ref = d.source_pages(pick.source)[pick.page];
        let file_ref = d.st.copy_of.get(&page_ref).copied().unwrap_or(page_ref);
        let Some(file_page) = src.page_refs().iter().position(|r| *r == file_ref) else {
            return Err(Error::new(reader_core::ErrorKind::Unsupported, format!("page {} was added since the document was opened: save it before redacting there", p + 1)));
        };
        let was = PageGeom::of(&EditDoc::open(src.clone()), file_ref);
        let mut now = PageGeom::of(d, page_ref);
        now.rotate = (now.rotate + pick.rotate).rem_euclid(360) / 90 * 90;
        let map = now.to_page() * was.to_page().inverse();
        let none = Mutex::new(HashSet::new());
        let found = insp.page_images(file_page, None, &none)?;
        let mut wanted: HashMap<String, [[f64; 2]; 4]> = HashMap::new();
        for pl in found.placements.iter().filter(|pl| !pl.image.starts_with("inline")) {
            let quad = pl.quad.map(|q| {
                let t = map * Point::new(q[0] as f64, q[1] as f64);
                [t.x, t.y]
            });
            let (xs, ys) = (quad.map(|q| q[0]), quad.map(|q| q[1]));
            let b = [xs.iter().copied().fold(f64::INFINITY, f64::min), ys.iter().copied().fold(f64::INFINITY, f64::min), xs.iter().copied().fold(f64::NEG_INFINITY, f64::max), ys.iter().copied().fold(f64::NEG_INFINITY, f64::max)];
            if rects.iter().any(|r| b[0] < r[2] && b[2] > r[0] && b[1] < r[3] && b[3] > r[1]) {
                wanted.insert(pl.image.clone(), quad);
            }
        }
        if wanted.is_empty() {
            continue;
        }
        let id_ref = |id: &str| -> Option<Ref> {
            let (n, g) = id.split_once(' ')?;
            Some(Ref { src: pick.source as u16, num: n.parse().ok()?, gn: g.parse().ok()? })
        };
        // Painted by an earlier redaction: its pixels as they are now (8-bit gray or RGB).
        let mut fresh = HashSet::new();
        for (id, quad) in &wanted {
            let Some(r) = id_ref(id) else { continue };
            if !seen.insert(r) {
                continue;
            }
            match d.st.objs.get(&r) {
                Some(Obj::Stream(s)) => {
                    let (Some(w), Some(h)) = (s.dict.get(b"Width").and_then(|x| x.as_f64()), s.dict.get(b"Height").and_then(|x| x.as_f64())) else { continue };
                    let channels = if s.dict.name(b"ColorSpace") == Some(b"DeviceGray") { 1 } else { 3 };
                    if let Some(data) = d.stream_decoded(s).filter(|x| x.len() == w as usize * h as usize * channels as usize) {
                        out.push(RedactImage { image: r, width: w as u32, height: h as u32, channels, data, quad: *quad });
                    }
                }
                _ => {
                    fresh.insert(id.clone());
                }
            }
        }
        if fresh.is_empty() {
            continue;
        }
        let skip: HashSet<String> = found.images.iter().map(|i| i.id.clone()).filter(|i| !fresh.contains(i)).collect();
        for (id, px) in insp.page_images(file_page, Some(ExtractMode::Decoded), &Mutex::new(skip))?.pixels {
            let (Some(r), Some(quad), PixelData::Raw { width, height, channels, data }) = (id_ref(&id), wanted.get(&id), px) else { continue };
            out.push(RedactImage { image: r, width, height, channels, data, quad: *quad });
        }
    }
    Ok(out)
}

/// The text under each area of `doc` (characters whose centres fall in it, in reading order), one
/// string per area: what a redaction takes away, for finding it elsewhere in the file (`terms`).
pub fn text_under(doc: &reader_core::Document, areas: &[(usize, Vec<[f64; 4]>)]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for (p, rects) in areas {
        let tp = doc.text_page(*p)?;
        for a in rects {
            let mut s = String::new();
            for c in &tp.chars {
                if c.synthetic || c.c.is_whitespace() {
                    if !s.is_empty() && !s.ends_with(' ') {
                        s.push(' ');
                    }
                    continue;
                }
                let m = c.quad.bbox().center();
                if (m.x as f64) >= a[0] && (m.x as f64) <= a[2] && (m.y as f64) >= a[1] && (m.y as f64) <= a[3] {
                    s.push(c.c);
                } else if !s.is_empty() && !s.ends_with(' ') {
                    s.push(' ');
                }
            }
            let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
            if !s.is_empty() && !out.contains(&s) {
                out.push(s);
            }
        }
    }
    Ok(out)
}

/// Media annotations named by the text that went, and the attachment entries that are the same
/// clips: taken out whole (a name can't be blotted safely), so `--remove-hidden` leaves neither.
fn remove_hidden_media(d: &mut EditDoc, terms: &[String]) -> Result<()> {
    let mut rm = std::collections::HashSet::new();
    for (_, r, a) in annot_items(d) {
        let subtype = a.name(b"Subtype").unwrap_or(b"");
        if reader_core::media::is_media_subtype(&String::from_utf8_lossy(subtype)) {
            let (names, _) = media_clip(d, &a);
            if names.iter().any(|n| holds(n, terms)) {
                rm.insert(r);
            }
        }
    }
    if !rm.is_empty() {
        purge_annots(d, &mut rm);
        sweep_actions(d, &rm);
    }
    let files = embedded_files(d);
    let total = files.len();
    let kept: Vec<(Vec<u8>, Obj)> = files.into_iter().filter(|(k, v)| {
        let key = crate::util::decode_text(k);
        if holds(&key, terms) {
            return false;
        }
        let mut names = Vec::new();
        let mut refs = Vec::new();
        spec_names(d, v, &mut names, &mut refs);
        !names.iter().any(|n| holds(n, terms))
    }).collect();
    if kept.len() != total {
        set_embedded_files(d, &kept)?;
    }
    if let Some(root) = d.root()
        && let Some(mut cat) = d.get_dict(root)
        && let Some(af) = cat.get(b"AF").cloned().and_then(|a| d.resolve(&a).as_array().cloned())
    {
        let kept: Vec<Obj> = af.into_iter().filter(|v| {
            let mut names = Vec::new();
            let mut refs = Vec::new();
            spec_names(d, v, &mut names, &mut refs);
            !names.iter().any(|n| holds(n, terms))
        }).collect();
        cat.set("AF", Obj::Array(kept));
        d.set(root, Obj::Dict(cat));
    }
    Ok(())
}

/// Rebuild `/Names /EmbeddedFiles` flat from `entries` (its other name trees stay).
fn set_embedded_files(d: &mut EditDoc, entries: &[(Vec<u8>, Obj)]) -> Result<()> {
    let Some(root) = d.root() else { return Ok(()) };
    let Some(mut cat) = d.get_dict(root) else { return Ok(()) };
    let Some(names_obj) = cat.get(b"Names").cloned() else { return Ok(()) };
    let mut names = d.resolve(&names_obj).as_dict().cloned().unwrap_or_default();
    let mut arr = Vec::new();
    for (k, v) in entries {
        arr.push(Obj::Str(k.clone()));
        arr.push(v.clone());
    }
    let mut tree = Dict::new();
    tree.set("Names", Obj::Array(arr));
    match names.get(b"EmbeddedFiles").cloned() {
        Some(Obj::Ref(r)) => d.set(r, Obj::Dict(tree)),
        _ => {
            names.set("EmbeddedFiles", Obj::Dict(tree));
            match names_obj {
                Obj::Ref(r) => d.set(r, Obj::Dict(names)),
                _ => {
                    cat.set("Names", Obj::Dict(names));
                    d.set(root, Obj::Dict(cat));
                }
            }
        }
    }
    Ok(())
}

/// Re-opening proof for redaction: media annotations left on a redacted page whose area touches
/// theirs, or whose area covers a media annotation with no area of its own.
pub fn leftover_media(doc: &reader_core::Document, areas: &[(usize, Vec<[f64; 4]>)]) -> Result<usize> {
    let Some(pdf) = doc.engine_pdf() else { return Ok(0) };
    let insp = crate::inspect::Inspector::from_engine(pdf);
    let report = insp.media(&[])?;
    let mut n = 0;
    for it in &report.items {
        if it.kind == "3d" {
            continue;
        }
        let Some((_, rects)) = areas.iter().find(|(p, _)| p + 1 == it.page) else { continue };
        let b = it.rect.map(|v| v as f64);
        let touches = rects.iter().any(|r| b[0] <= r[2] && b[2] >= r[0] && b[1] <= r[3] && b[3] >= r[1]);
        let degenerate = b[2] - b[0] <= 1e-6 || b[3] - b[1] <= 1e-6;
        let point = degenerate && rects.iter().any(|r| r[0] <= b[0] && b[0] <= r[2] && r[1] <= b[1] && b[1] <= r[3]);
        if touches || point {
            n += 1;
        }
    }
    Ok(n)
}

/// Re-extraction: the characters of `doc` (the redacted document) whose centres fall in an area,
/// whitespace left out: how many, and the first few. Zero proves the text under the areas is gone.
pub fn leftover(doc: &reader_core::Document, areas: &[(usize, Vec<[f64; 4]>)]) -> Result<(usize, String)> {
    let (mut n, mut sample) = (0usize, String::new());
    for (p, rects) in areas {
        let tp = doc.text_page(*p)?;
        for c in tp.chars.iter().filter(|c| !c.synthetic && !c.c.is_whitespace()) {
            let m = c.quad.bbox().center();
            let (x, y) = (m.x as f64, m.y as f64);
            if rects.iter().any(|a| x >= a[0] && x <= a[2] && y >= a[1] && y <= a[3]) {
                n += 1;
                if sample.chars().count() < 40 {
                    sample.push(c.c);
                }
            }
        }
    }
    Ok((n, sample))
}
