//! Artwork placed as vectors: an SVG (its shapes, fills and strokes written as PDF operators, no
//! rasterization) and a page of another PDF (its content and resources as a Form XObject, its
//! text still text). Both land in a page-space rectangle like a placed image, turned, faded,
//! beneath the page or in a layer.

use super::images::fmt;
use super::picture::PlaceOpts;
use super::stamp::{add_content, add_resource};
use super::{EditDoc, PageGeom};
use crate::pdf::{Data, Dict, Obj, Ref, StreamObj};
use crate::util::invalid;
use kurbo::Affine;
use reader_core::Result;
use std::fmt::Write as _;
use std::sync::Arc;

/// What kind of file artwork `bytes` holds, by its name and its first bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Artwork {
    Svg,
    Pdf,
}

/// The artwork `bytes` holds, if it is SVG or PDF (else an image, which [`super::picture`] places).
pub fn kind(name: &str, bytes: &[u8]) -> Option<Artwork> {
    let ext = std::path::Path::new(name).extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase());
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(2048)]);
    if matches!(ext.as_deref(), Some("svg")) || text.contains("<svg") {
        return Some(Artwork::Svg);
    }
    if matches!(ext.as_deref(), Some("pdf")) || bytes.starts_with(b"%PDF-") {
        return Some(Artwork::Pdf);
    }
    None
}

/// The size artwork is placed at by default, in points: an SVG's own size, or a PDF page's as
/// displayed. `None` when `bytes` is neither.
pub fn natural_size(name: &str, bytes: &[u8], src_page: usize) -> Result<Option<[f64; 2]>> {
    match kind(name, bytes) {
        Some(Artwork::Svg) => {
            #[cfg(feature = "svg")]
            {
                let tree = usvg::Tree::from_data(bytes, &usvg::Options::default()).map_err(|e| invalid(format!("{name}: the SVG can't be read ({e})")))?;
                let s = tree.size();
                Ok(Some([s.width() as f64, s.height() as f64]))
            }
            #[cfg(not(feature = "svg"))]
            {
                Err(invalid(format!("{name}: SVG artwork is not enabled in this build")))
            }
        }
        Some(Artwork::Pdf) => {
            let src = super::source(Arc::new(crate::util::Bytes::Owned(bytes.to_vec())), None, None, 0)?;
            let doc = EditDoc::open(Arc::new(src));
            if src_page >= doc.page_count() {
                return Err(invalid(format!("{name} has {} pages; there's no page {}", doc.page_count(), src_page + 1)));
            }
            let g = PageGeom::of(&doc, doc.page(src_page)?);
            let (w, h) = g.size();
            Ok(Some([w, h]))
        }
        None => Ok(None),
    }
}

/// A Form XObject of `bbox` (its own space) around `content`, with `resources`.
pub(crate) fn form(d: &mut EditDoc, bbox: [f64; 4], content: &[u8], resources: Dict) -> Ref {
    let mut dict = Dict::new();
    dict.set("Type", Obj::name(b"XObject"));
    dict.set("Subtype", Obj::name(b"Form"));
    dict.set("FormType", Obj::Int(1));
    dict.set("BBox", super::rect_obj(bbox));
    dict.set("Resources", Obj::Dict(resources));
    dict.set("Filter", Obj::name(b"FlateDecode"));
    d.add(Obj::Stream(Box::new(StreamObj { dict, data: Data::Bytes(crate::pdf::write::deflate(content, 6).into()) })))
}

/// Draw `form` (whose content fills `bbox` in its own space) into page-space `rect`, turned,
/// faded, beneath or in a layer.
pub(crate) fn draw_form(d: &mut EditDoc, page: usize, form: Ref, bbox: [f64; 4], rect: [f64; 4], opts: &PlaceOpts) -> Result<()> {
    if !(rect[2] > rect[0] && rect[3] > rect[1]) {
        return Err(invalid("artwork needs some size"));
    }
    let (bw, bh) = (bbox[2] - bbox[0], bbox[3] - bbox[1]);
    if !(bw > 0.0 && bh > 0.0) {
        return Err(invalid("the artwork has no size"));
    }
    let pid = d.page(page)?;
    let g = PageGeom::of(d, pid);
    let mut pd = d.get_dict(pid).ok_or_else(|| invalid("page object missing"))?;
    let name = add_resource(d, pid, &mut pd, b"XObject", "RdrArt", form);
    // The form's own box mapped onto the unit square, then the page-space rectangle: the same
    // upright placement a picture takes.
    let to_unit = Affine::new([1.0 / bw, 0.0, 0.0, 1.0 / bh, -bbox[0] / bw, -bbox[1] / bh]);
    let (cx, cy) = ((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0);
    let turn = Affine::translate((cx, cy)) * Affine::rotate(-opts.rotate_deg.to_radians()) * Affine::translate((-cx, -cy));
    let page_rect = Affine::new([rect[2] - rect[0], 0.0, 0.0, -(rect[3] - rect[1]), rect[0], rect[3]]);
    let m = (g.to_page().inverse() * turn * page_rect * to_unit).as_coeffs();
    let mut body = String::from("q\n");
    let alpha = opts.alpha();
    if alpha < 1.0 {
        let mut gs = Dict::new();
        gs.set("Type", Obj::name(b"ExtGState"));
        gs.set("ca", super::real(alpha));
        gs.set("CA", super::real(alpha));
        let r = d.add(Obj::Dict(gs));
        let gs_name = add_resource(d, pid, &mut pd, b"ExtGState", "RdrGS", r);
        let _ = writeln!(body, "/{gs_name} gs");
    }
    let oc = opts.ocg.map(|r| add_resource(d, pid, &mut pd, b"Properties", "RdrOC", r));
    if let Some(n) = &oc {
        let _ = writeln!(body, "/OC /{n} BDC");
    }
    let _ = writeln!(body, "{} {} {} {} {} {} cm", fmt(m[0]), fmt(m[1]), fmt(m[2]), fmt(m[3]), fmt(m[4]), fmt(m[5]));
    let _ = writeln!(body, "/{name} Do");
    if oc.is_some() {
        body.push_str("EMC\n");
    }
    body.push_str("Q\n");
    add_content(d, &mut pd, body.as_bytes(), opts.under);
    d.set(pid, Obj::Dict(pd));
    Ok(())
}

/// Page `src_page` (0-based) of the PDF `src_bytes` as a Form XObject filling its own
/// `[0 0 w h]` box, and that box (the page's size as displayed): its vectors and text stay
/// exactly as they are.
pub(crate) fn form_of_pdf_page(d: &mut EditDoc, src_bytes: Arc<Vec<u8>>, src_page: usize) -> Result<(Ref, [f64; 4])> {
    let index = u16::try_from(d.source_count()).map_err(|_| invalid("too many documents in one edit"))?;
    let src = super::source(Arc::new(crate::util::Bytes::Owned(Arc::unwrap_or_clone(src_bytes))), None, None, index)?;
    if src_page >= src.page_refs().len() {
        return Err(invalid(format!("the placed document has {} pages; there's no page {}", src.page_refs().len(), src_page + 1)));
    }
    let sidx = d.add_source(Arc::new(src));
    let spid = d.source_pages(sidx)[src_page];
    let g = PageGeom::of(d, spid);
    let (w, h) = g.size();
    // The page as it shows: its content through its crop, rotation and origin, then flipped into
    // the form's y-up box.
    let to_form = Affine::translate((0.0, h)) * Affine::scale_non_uniform(1.0, -1.0) * g.to_page();
    let c = to_form.as_coeffs();
    let mut content = format!("q\n{} {} {} {} {} {} cm\n", fmt(c[0]), fmt(c[1]), fmt(c[2]), fmt(c[3]), fmt(c[4]), fmt(c[5])).into_bytes();
    let pd = d.get_dict(spid).ok_or_else(|| invalid("page object missing"))?;
    let parts: Vec<Obj> = match pd.get(b"Contents").map(|c| d.resolve(c)) {
        Some(Obj::Array(a)) => a,
        Some(s @ Obj::Stream(_)) => vec![s],
        _ => vec![],
    };
    for part in parts {
        if let Obj::Stream(s) = d.resolve(&part) {
            content.extend(d.stream_decoded(&s).ok_or_else(|| invalid(format!("the placed page ({}) can't be read: its content doesn't decode", src_page + 1)))?);
            content.push(b'\n');
        }
    }
    content.extend_from_slice(b"\nQ\n");
    let resources = d.inherited(spid, b"Resources").and_then(|o| d.resolve(&o).as_dict().cloned()).unwrap_or_default();
    let f = form(d, [0.0, 0.0, w, h], &content, resources);
    Ok((f, [0.0, 0.0, w, h]))
}

/// Place page `src_page` (0-based) of the PDF `src_bytes` on page `page` (0-based), filling
/// `rect` (page space). The page's content and resources become a Form XObject: its vectors and
/// text stay exactly as they are.
pub fn place_pdf_page(d: &mut EditDoc, page: usize, src_bytes: Arc<Vec<u8>>, src_page: usize, rect: [f64; 4], opts: &PlaceOpts) -> Result<()> {
    let (f, bbox) = form_of_pdf_page(d, src_bytes, src_page)?;
    draw_form(d, page, f, bbox, rect, opts)
}

/// `svg_bytes` as a Form XObject filling its own `[0 0 w h]` box (its size as displayed), and
/// that box: its shapes, fills and strokes written as PDF operators, no rasterization.
#[cfg(feature = "svg")]
pub(crate) fn form_of_svg(d: &mut EditDoc, svg_bytes: &[u8]) -> Result<(Ref, [f64; 4])> {
    let tree = usvg::Tree::from_data(svg_bytes, &usvg::Options::default()).map_err(|e| invalid(format!("the SVG can't be read ({e})")))?;
    let size = tree.size();
    let (w, h) = (size.width() as f64, size.height() as f64);
    if !(w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite()) {
        return Err(invalid("the SVG has no size"));
    }
    let mut svg = Svg { ops: String::new(), gs: Dict::new(), n: 0 };
    // SVG is y-down; the form's box is y-up.
    let _ = writeln!(svg.ops, "q 1 0 0 -1 0 {} cm", fmt(h));
    svg.group(tree.root(), 0, 1.0);
    svg.ops.push_str("Q\n");
    let mut resources = Dict::new();
    if !svg.gs.0.is_empty() {
        resources.set("ExtGState", Obj::Dict(svg.gs));
    }
    let f = form(d, [0.0, 0.0, w, h], svg.ops.as_bytes(), resources);
    Ok((f, [0.0, 0.0, w, h]))
}

/// The browser build has no SVG parser (`svg` off): asking for one says so.
#[cfg(not(feature = "svg"))]
pub(crate) fn form_of_svg(_d: &mut EditDoc, _svg_bytes: &[u8]) -> Result<(Ref, [f64; 4])> {
    Err(invalid("SVG artwork is not enabled in this build"))
}

/// Place `svg_bytes` on page `page` (0-based), filling `rect` (page space), as PDF vectors and
/// fills: no image is made.
#[cfg(feature = "svg")]
pub fn place_svg(d: &mut EditDoc, page: usize, svg_bytes: &[u8], rect: [f64; 4], opts: &PlaceOpts) -> Result<()> {
    let (f, bbox) = form_of_svg(d, svg_bytes)?;
    draw_form(d, page, f, bbox, rect, opts)
}

/// The browser build has no SVG parser (`svg` off): placing one says so.
#[cfg(not(feature = "svg"))]
pub fn place_svg(_d: &mut EditDoc, _page: usize, _svg_bytes: &[u8], _rect: [f64; 4], _opts: &PlaceOpts) -> Result<()> {
    Err(invalid("SVG artwork is not enabled in this build"))
}

/// Writing an SVG tree as operators, with a resource for each opacity below 1.
#[cfg(feature = "svg")]
struct Svg {
    ops: String,
    gs: Dict,
    n: usize,
}

#[cfg(feature = "svg")]
impl Svg {
    fn alpha(&mut self, a: f64) -> Option<String> {
        if !a.is_finite() || a >= 0.999 {
            return None;
        }
        let name = format!("RdrGS{}", self.n);
        self.n += 1;
        let mut d = Dict::new();
        d.set("Type", Obj::name(b"ExtGState"));
        d.set("ca", super::real(a.clamp(0.0, 1.0)));
        d.set("CA", super::real(a.clamp(0.0, 1.0)));
        self.gs.set(name.as_bytes(), Obj::Dict(d));
        Some(name)
    }

    /// `group_alpha` is what the groups around this one multiply to: PDF's `/ca` and `/CA` replace
    /// the current alpha rather than multiply it, so each paint below carries the product.
    fn group(&mut self, g: &usvg::Group, depth: usize, group_alpha: f64) {
        if depth > 24 {
            return;
        }
        let group_alpha = group_alpha * g.opacity().get() as f64;
        self.ops.push_str("q\n");
        if let Some(clip) = g.clip_path() {
            let mut any = false;
            for node in clip.root().children() {
                if let usvg::Node::Path(p) = node
                    && p.is_visible()
                {
                    self.path_data(p);
                    self.ops.push_str("W n\n");
                    any = true;
                }
            }
            if !any {
                self.ops.push_str("Q\n");
                return;
            }
        }
        for node in g.children() {
            match node {
                usvg::Node::Group(child) => self.group(child, depth + 1, group_alpha),
                usvg::Node::Path(p) => self.path(p, group_alpha),
                // Text needs the font engine the tree wasn't parsed with, and an image is pixels;
                // neither is drawn here.
                usvg::Node::Text(_) | usvg::Node::Image(_) => {}
            }
        }
        self.ops.push_str("Q\n");
    }

    fn path(&mut self, p: &usvg::Path, group_alpha: f64) {
        if !p.is_visible() {
            return;
        }
        let fill = p.fill().and_then(|f| paint(f.paint()).map(|(c, a)| (c, a * f.opacity().get() as f64, f.rule())));
        let stroke = p.stroke().and_then(|s| paint(s.paint()).map(|(c, a)| (c, a * s.opacity().get() as f64, s)));
        match p.paint_order() {
            usvg::PaintOrder::StrokeAndFill => {
                self.stroke(p, stroke.as_ref(), group_alpha);
                self.fill(p, fill.as_ref(), group_alpha);
            }
            usvg::PaintOrder::FillAndStroke => {
                self.fill(p, fill.as_ref(), group_alpha);
                self.stroke(p, stroke.as_ref(), group_alpha);
            }
        }
    }

    fn fill(&mut self, p: &usvg::Path, fill: Option<&([f64; 3], f64, usvg::FillRule)>, group_alpha: f64) {
        let Some((c, a, rule)) = fill else { return };
        self.ops.push_str("q\n");
        if let Some(name) = self.alpha(*a * group_alpha) {
            let _ = writeln!(self.ops, "/{name} gs");
        }
        let _ = writeln!(self.ops, "{} {} {} rg", fmt(c[0]), fmt(c[1]), fmt(c[2]));
        self.path_data(p);
        self.ops.push_str(if *rule == usvg::FillRule::EvenOdd { "f*\n" } else { "f\n" });
        self.ops.push_str("Q\n");
    }

    fn stroke(&mut self, p: &usvg::Path, stroke: Option<&([f64; 3], f64, &usvg::Stroke)>, group_alpha: f64) {
        let Some((c, a, s)) = stroke else { return };
        self.ops.push_str("q\n");
        if let Some(name) = self.alpha(*a * group_alpha) {
            let _ = writeln!(self.ops, "/{name} gs");
        }
        let _ = writeln!(self.ops, "{} {} {} RG", fmt(c[0]), fmt(c[1]), fmt(c[2]));
        // The path's points go through its absolute transform; a stroke's width, dashes and their
        // offset are in the path's own space, so they scale by the transform's linear factor.
        let t = p.abs_transform();
        let area = (t.sx as f64 * t.sy as f64 - t.kx as f64 * t.ky as f64).abs();
        let scale = if area.sqrt() > 1e-6 { area.sqrt() } else { 1.0 };
        let width = s.width().get() as f64 * scale;
        let _ = writeln!(self.ops, "{} w", fmt(if width > 0.0 { width } else { 1.0 }));
        let cap = match s.linecap() {
            usvg::LineCap::Butt => 0,
            usvg::LineCap::Round => 1,
            usvg::LineCap::Square => 2,
        };
        let join = match s.linejoin() {
            usvg::LineJoin::Miter | usvg::LineJoin::MiterClip => 0,
            usvg::LineJoin::Round => 1,
            usvg::LineJoin::Bevel => 2,
        };
        let _ = writeln!(self.ops, "{cap} J {join} j {} M", fmt(s.miterlimit().get() as f64));
        let dash: Vec<f64> = s
            .dasharray()
            .map(|d| d.iter().map(|v| *v as f64 * scale).filter(|v| v.is_finite() && *v > 0.0).collect())
            .unwrap_or_default();
        if dash.is_empty() {
            self.ops.push_str("[] 0 d\n");
        } else {
            let list = dash.iter().map(|v| fmt(*v)).collect::<Vec<_>>().join(" ");
            let _ = writeln!(self.ops, "[{list}] {} d", fmt(s.dashoffset() as f64 * scale));
        }
        self.path_data(p);
        self.ops.push_str("S\n");
        self.ops.push_str("Q\n");
    }

    /// The path's segments through its absolute transform, in the SVG's coordinates.
    fn path_data(&mut self, p: &usvg::Path) {
        let t = p.abs_transform();
        let map = |x: f32, y: f32| {
            let (x, y) = (x as f64, y as f64);
            (t.sx as f64 * x + t.kx as f64 * y + t.tx as f64, t.ky as f64 * x + t.sy as f64 * y + t.ty as f64)
        };
        let (mut cur, mut start) = ((0.0, 0.0), (0.0, 0.0));
        for seg in p.data().segments() {
            match seg {
                usvg::tiny_skia_path::PathSegment::MoveTo(q) => {
                    let q = map(q.x, q.y);
                    let _ = writeln!(self.ops, "{} {} m", fmt(q.0), fmt(q.1));
                    cur = q;
                    start = q;
                }
                usvg::tiny_skia_path::PathSegment::LineTo(q) => {
                    let q = map(q.x, q.y);
                    let _ = writeln!(self.ops, "{} {} l", fmt(q.0), fmt(q.1));
                    cur = q;
                }
                usvg::tiny_skia_path::PathSegment::QuadTo(c, end) => {
                    let c = map(c.x, c.y);
                    let e = map(end.x, end.y);
                    let c1 = (cur.0 + 2.0 / 3.0 * (c.0 - cur.0), cur.1 + 2.0 / 3.0 * (c.1 - cur.1));
                    let c2 = (e.0 + 2.0 / 3.0 * (c.0 - e.0), e.1 + 2.0 / 3.0 * (c.1 - e.1));
                    let _ = writeln!(self.ops, "{} {} {} {} {} {} c", fmt(c1.0), fmt(c1.1), fmt(c2.0), fmt(c2.1), fmt(e.0), fmt(e.1));
                    cur = e;
                }
                usvg::tiny_skia_path::PathSegment::CubicTo(a, b, end) => {
                    let (a, b, e) = (map(a.x, a.y), map(b.x, b.y), map(end.x, end.y));
                    let _ = writeln!(self.ops, "{} {} {} {} {} {} c", fmt(a.0), fmt(a.1), fmt(b.0), fmt(b.1), fmt(e.0), fmt(e.1));
                    cur = e;
                }
                usvg::tiny_skia_path::PathSegment::Close => {
                    self.ops.push_str("h\n");
                    cur = start;
                }
            }
        }
    }
}

/// A paint's colour (and its own opacity): a solid colour, or a gradient's first stop (a close
/// approximation, kept rather than refused). A pattern has no constant colour and is skipped.
#[cfg(feature = "svg")]
fn paint(p: &usvg::Paint) -> Option<([f64; 3], f64)> {
    let (c, a) = match p {
        usvg::Paint::Color(c) => (*c, 1.0),
        usvg::Paint::LinearGradient(g) => {
            let s = g.stops().first()?;
            (s.color(), s.opacity().get() as f64)
        }
        usvg::Paint::RadialGradient(g) => {
            let s = g.stops().first()?;
            (s.color(), s.opacity().get() as f64)
        }
        usvg::Paint::Pattern(_) => return None,
    };
    Some(([c.red as f64 / 255.0, c.green as f64 / 255.0, c.blue as f64 / 255.0], a))
}