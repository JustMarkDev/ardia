//! Images added to pages: drawn in the page's content (so they print, flatten and stay put in
//! every reader, as PDF editors' Add Image does), each in a marked-content section of its own,
//! `/RdrImage <</Id (…)>> BDC q … cm /Im… Do Q EMC`, which lets them be found again (also in a
//! saved file) to be moved, resized or removed. JPEG is embedded as it is, PNG losslessly with
//! its alpha as a soft mask. An image stands upright on the page as shown, whatever its
//! rotation.

use super::content::{Operation, encode, parse};
use super::stamp::{add_content, add_resource, new_stream};
use super::{EditDoc, PageGeom};
use crate::pdf::Obj;
use crate::util::{encode_text, invalid};
use kurbo::{Affine, Point};
use reader_core::{Error, ErrorKind, Result};
use std::sync::Arc;

/// The marked-content tag of an added image.
pub(crate) const TAG: &[u8] = b"RdrImage";

/// An image file's bytes, as an operation carries them (shared, not copied, by undo and redo).
#[derive(Clone)]
pub struct ImageData {
    pub name: String,
    pub bytes: Arc<Vec<u8>>,
}

impl serde::Serialize for ImageData {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("ImageData", 2)?;
        st.serialize_field("name", &self.name)?;
        st.serialize_field("bytes", &crate::util::b64::encode(&self.bytes))?;
        st.end()
    }
}

impl<'de> serde::Deserialize<'de> for ImageData {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        struct Repr {
            name: String,
            #[serde(with = "crate::util::b64")]
            bytes: Vec<u8>,
        }
        let r = Repr::deserialize(d)?;
        Ok(ImageData { name: r.name, bytes: Arc::new(r.bytes) })
    }
}

impl std::fmt::Debug for ImageData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ImageData({}, {} bytes)", self.name, self.bytes.len())
    }
}

/// An added image on a page.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub id: String,
    /// Page space.
    pub rect: [f64; 4],
}

/// An image's size at the resolution its file records (else 96 dpi), in points.
pub fn natural_size(name: &str, bytes: &[u8]) -> Result<[f64; 2]> {
    let mut scratch = EditDoc::blank();
    let (_, m) = super::images::image_object(&mut scratch, name, bytes)?;
    let dpi = m.dpi.filter(|d| *d > 0.0).unwrap_or(96.0);
    Ok([m.w as f64 * 72.0 / dpi, m.h as f64 * 72.0 / dpi])
}

/// The page's own transform from user space to page space, and the matrix drawing the unit
/// square (an image) upright into page-space `rect` from user space with `ctm` in force.
fn placement(g: &PageGeom, ctm: Affine, rect: [f64; 4]) -> Affine {
    let page = Affine::new([rect[2] - rect[0], 0.0, 0.0, -(rect[3] - rect[1]), rect[0], rect[3]]);
    (g.to_page() * ctm).inverse() * page
}

fn nums(m: Affine) -> Vec<Obj> {
    m.as_coeffs().iter().map(|v| super::real(*v)).collect()
}

/// How an image is placed: turned about its own centre, at constant opacity, beneath the page's
/// content, and in an optional content group (layer).
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct PlaceOpts {
    /// Degrees counter-clockwise, about the image's box centre.
    #[serde(default)]
    pub rotate_deg: f64,
    /// 0 (invisible) to 1 (opaque); none: 1.
    #[serde(default)]
    pub opacity: Option<f64>,
    /// Draw beneath the page's own content.
    #[serde(default)]
    pub under: bool,
    /// An optional content group the image belongs to.
    #[serde(default)]
    pub ocg: Option<crate::pdf::Ref>,
    /// Plain page content: no marked-content section, so no reader (nor `placed`) finds it as an
    /// image to pick up and move. For a logo, a background, stationery.
    #[serde(default)]
    pub locked: bool,
}

impl PlaceOpts {
    /// How opaque it is drawn (1 when nothing is set).
    pub fn alpha(&self) -> f64 {
        self.opacity.unwrap_or(1.0).clamp(0.0, 1.0)
    }
}

/// Put an image on page `page` (0-based) filling `rect` (page space), marked `id`.
pub fn add(d: &mut EditDoc, page: usize, rect: [f64; 4], image: &ImageData, id: &str) -> Result<()> {
    add_with(d, page, rect, image, id, &PlaceOpts::default())
}

/// [`add`], with the image turned, faded, beneath or in a layer.
pub fn add_with(d: &mut EditDoc, page: usize, rect: [f64; 4], image: &ImageData, id: &str, opts: &PlaceOpts) -> Result<()> {
    if !(rect[2] > rect[0] && rect[3] > rect[1]) {
        return Err(invalid("an image needs some size"));
    }
    let pid = d.page(page)?;
    let g = PageGeom::of(d, pid);
    let (im, _) = super::images::image_object(d, &image.name, &image.bytes)?;
    let mut pd = d.get_dict(pid).ok_or_else(|| invalid("page object missing"))?;
    let name = add_resource(d, pid, &mut pd, b"XObject", "RdrIm", im);
    // About the box's centre: the page-space rectangle the image is drawn into.
    let (cx, cy) = ((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0);
    let turn = Affine::translate((cx, cy)) * Affine::rotate(-opts.rotate_deg.to_radians()) * Affine::translate((-cx, -cy));
    let matrix = g.to_page().inverse() * turn * Affine::new([rect[2] - rect[0], 0.0, 0.0, -(rect[3] - rect[1]), rect[0], rect[3]]);
    let mut ops = Vec::new();
    let alpha = opts.alpha();
    if alpha < 1.0 {
        let mut gs = crate::pdf::Dict::new();
        gs.set("Type", Obj::name(b"ExtGState"));
        gs.set("ca", super::real(alpha));
        gs.set("CA", super::real(alpha));
        let r = d.add(Obj::Dict(gs));
        let gs_name = add_resource(d, pid, &mut pd, b"ExtGState", "RdrGS", r);
        ops.insert(0, Operation::new("gs", vec![Obj::Name(gs_name.into_bytes())]));
    }
    let mut body = vec![Operation::new("q", vec![])];
    body.extend(ops);
    body.extend([
        Operation::new("cm", nums(matrix)),
        Operation::new("Do", vec![Obj::Name(name.into_bytes())]),
        Operation::new("Q", vec![]),
    ]);
    if !opts.locked {
        // The marked-content section stays the image's own; a layer wraps it. A locked image is
        // plain page content: no section, so nothing finds it as an image to move or remove.
        let mut props = crate::pdf::Dict::new();
        props.set("Id", Obj::Str(encode_text(id)));
        body.insert(0, Operation::new("BDC", vec![Obj::Name(TAG.to_vec()), Obj::Dict(props)]));
        body.push(Operation::new("EMC", vec![]));
    }
    if let Some(ocg) = opts.ocg {
        let oc = add_resource(d, pid, &mut pd, b"Properties", "RdrOC", ocg);
        body.insert(0, Operation::new("BDC", vec![Obj::Name(b"OC".to_vec()), Obj::Name(oc.into_bytes())]));
        body.push(Operation::new("EMC", vec![]));
    }
    add_content(d, &mut pd, &encode(&body), opts.under);
    d.set(pid, Obj::Dict(pd));
    Ok(())
}

/// One added image found in the content: where its section is and the matrix in force at it.
struct Section {
    id: String,
    begin: usize,
    end: usize,
    /// The section's own `cm` (its index), and the matrix before it.
    cm: Option<usize>,
    ctm: Affine,
}

/// The page's content, joined and parsed, and its added images.
fn sections(d: &EditDoc, page: usize) -> Result<(crate::pdf::Ref, PageGeom, Vec<Operation>, Vec<Section>)> {
    let pid = d.page(page)?;
    let g = PageGeom::of(d, pid);
    let pd = d.get_dict(pid).ok_or_else(|| invalid("page object missing"))?;
    let mut content = Vec::new();
    let parts: Vec<Obj> = match pd.get(b"Contents").map(|c| d.resolve(c)) {
        Some(Obj::Array(a)) => a,
        Some(s @ Obj::Stream(_)) => vec![s],
        _ => vec![],
    };
    for part in parts {
        if let Obj::Stream(s) = d.resolve(&part) {
            content.extend(d.stream_decoded(&s).ok_or_else(|| Error::new(ErrorKind::Unsupported, format!("page {}: a content stream doesn't decode", page + 1)))?);
            content.push(b'\n');
        }
    }
    let ops = parse(&content);
    let (mut ctm, mut stack) = (Affine::IDENTITY, Vec::new());
    let mut open: Vec<(usize, Option<String>, Affine)> = Vec::new();
    let mut found: Vec<Section> = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        match op.operator.as_str() {
            "q" => stack.push(ctm),
            "Q" => ctm = stack.pop().unwrap_or(ctm),
            "cm" => {
                let v: Vec<f64> = op.operands.iter().filter_map(|o| o.as_f64()).collect();
                if v.len() == 6 {
                    // The first cm in an image's section is its own.
                    if let Some((_, Some(id), at)) = open.last()
                        && let Some(s) = found.iter_mut().find(|s| &s.id == id && s.cm.is_none())
                    {
                        s.cm = Some(i);
                        s.ctm = *at;
                    }
                    ctm *= Affine::new([v[0], v[1], v[2], v[3], v[4], v[5]]);
                }
            }
            "BDC" | "BMC" => {
                let id = (op.operator == "BDC" && op.operands.first().and_then(|o| o.as_name()) == Some(TAG))
                    .then(|| op.operands.get(1).and_then(|p| d.resolve(p).as_dict().cloned()).and_then(|p| match d.resolve(p.get(b"Id")?) {
                        Obj::Str(s) => Some(crate::util::decode_text(&s)),
                        _ => None,
                    }))
                    .flatten();
                if let Some(id) = &id {
                    found.push(Section { id: id.clone(), begin: i, end: i, cm: None, ctm });
                }
                open.push((i, id, ctm));
            }
            "EMC" => {
                if let Some((begin, Some(id), _)) = open.pop()
                    && let Some(s) = found.iter_mut().find(|s| s.id == id && s.begin == begin)
                {
                    s.end = i;
                }
            }
            _ => {}
        }
    }
    found.retain(|s| s.end > s.begin && s.cm.is_some());
    Ok((pid, g, ops, found))
}

fn rect_of(g: &PageGeom, s: &Section, ops: &[Operation]) -> [f64; 4] {
    let v: Vec<f64> = s.cm.map(|i| ops[i].operands.iter().filter_map(|o| o.as_f64()).collect()).unwrap_or_default();
    let m = g.to_page() * s.ctm * Affine::new([v[0], v[1], v[2], v[3], v[4], v[5]]);
    let ps = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].map(|(x, y)| m * Point::new(x, y));
    let xs = ps.map(|p| p.x);
    let ys = ps.map(|p| p.y);
    [xs.iter().copied().fold(f64::INFINITY, f64::min), ys.iter().copied().fold(f64::INFINITY, f64::min), xs.iter().copied().fold(f64::NEG_INFINITY, f64::max), ys.iter().copied().fold(f64::NEG_INFINITY, f64::max)]
}

/// The images added to page `page`, in drawing order.
pub fn placed(d: &EditDoc, page: usize) -> Result<Vec<Placed>> {
    let (_, g, ops, found) = sections(d, page)?;
    Ok(found.iter().map(|s| Placed { id: s.id.clone(), rect: rect_of(&g, s, &ops) }).collect())
}

fn rewrite(d: &mut EditDoc, pid: crate::pdf::Ref, ops: &[Operation]) -> Result<()> {
    let mut pd = d.get_dict(pid).ok_or_else(|| invalid("page object missing"))?;
    let cid = new_stream(d, &encode(ops));
    pd.set("Contents", cid);
    d.set(pid, Obj::Dict(pd));
    Ok(())
}

/// Move or resize added image `id` on page `page` to fill `rect` (page space).
pub fn set_rect(d: &mut EditDoc, page: usize, id: &str, rect: [f64; 4]) -> Result<()> {
    if !(rect[2] > rect[0] && rect[3] > rect[1]) {
        return Err(invalid("an image needs some size"));
    }
    let (pid, g, mut ops, found) = sections(d, page)?;
    let s = found.iter().find(|s| s.id == id).ok_or_else(|| invalid(format!("that image isn't on page {}", page + 1)))?;
    let i = s.cm.expect("kept only with a cm");
    ops[i].operands = nums(placement(&g, s.ctm, rect));
    rewrite(d, pid, &ops)
}

/// Remove added image `id` from page `page` (its section; the image object goes with
/// the next rewrite).
pub fn remove(d: &mut EditDoc, page: usize, id: &str) -> Result<()> {
    let (pid, _, mut ops, found) = sections(d, page)?;
    let s = found.iter().find(|s| s.id == id).ok_or_else(|| invalid(format!("that image isn't on page {}", page + 1)))?;
    ops.drain(s.begin..=s.end);
    rewrite(d, pid, &ops)?;
    // Its XObject name was the section's `Do`: gone with it, the rewrite can collect the image.
    super::page_images::prune_page_xobjects(d, pid);
    Ok(())
}
