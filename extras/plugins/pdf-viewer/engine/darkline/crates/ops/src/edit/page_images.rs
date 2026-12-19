//! Images the page's own content draws, as `darkline images` lists them: found by walking the
//! content with the graphics state, into form XObjects (not into patterns, shadings, Type 3
//! glyphs or annotations), and moved, resized or removed by changing that one paint. The image
//! itself is never re-encoded or touched.
//!
//! - A paint moves as a unit with what belongs to it: the outermost `q … Q` block or form around
//!   it that paints nothing else, so a clip or soft mask set in it moves too. An image clipped or
//!   masked (cutting into the page) outside any such unit can be removed but not moved.
//! - Moving wraps the unit in `q cm … Q`, or, when it starts with a `cm` of its own (the usual
//!   `q w 0 0 h x y cm /Im Do Q`), rewrites that matrix, so moving it again rewrites it again.
//! - Removing drops the unit, or just the paint when it has none.
//! - What's inside a form is changed on a page-local copy of it (and of each form around it), and
//!   the page's content is written as a new stream of its own, so other pages, other uses of the
//!   form and pages sharing a content stream are untouched.
//! - A content stream that doesn't parse to its end is never rewritten.

use super::content::{Operation, encode, parse_complete};
use super::stamp::{add_resource, new_stream};
use super::{EditDoc, rect_of};
use crate::pdf::{Data, Dict, Obj, Ref, StreamObj};
use crate::util::invalid;
use kurbo::{Affine, Point};
use reader_core::{Error, ErrorKind, Result};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// An image the page draws.
#[derive(Clone, Debug, PartialEq, serde::Serialize, schemars::JsonSchema)]
pub struct PageImage {
    /// Its place among the images the page draws, in drawing order (0-based).
    pub index: usize,
    /// Page space: its bounding box.
    pub rect: [f64; 4],
    /// The image object (`"12 0"`), or none for an inline image.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub inline: bool,
    /// Drawn inside a form XObject.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub in_form: bool,
    /// The id of an image added by the editor (see [`super::picture`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added: Option<String>,
    /// Why it can be removed but not moved, if so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixed: Option<String>,
    /// Page space: where it can be moved without a clip around it cutting it off (the page, or
    /// less).
    pub room: [f64; 4],
}

/// What to do with an image.
#[derive(Clone, Debug)]
pub enum Change {
    /// Move or resize it to fill this page-space box (its bounding box).
    To([f64; 4]),
    Remove,
    /// New pixels in the same place: a fresh image XObject behind this one `Do`, its matrix,
    /// clipping, z-order and marked-content section left as they are.
    Replace(super::picture::ImageData),
}

/// A content stream walked: the page's (the first) or a form's.
struct Stream {
    ops: Rc<Vec<Operation>>,
    /// Read to its end.
    complete: bool,
    /// For a form: the form, and the stream and `Do` drawing it.
    form: Option<(Box<StreamObj>, usize, usize)>,
    res: Dict,
}

/// A `q … Q` block or a form drawn (its `Do`, start and end).
struct Block {
    stream: usize,
    start: usize,
    /// None when the stream ends before it does.
    end: Option<usize>,
    /// The matrix before it.
    ctm: Affine,
    /// The paint count when it starts and ends.
    paints: (usize, usize),
}

#[derive(Clone)]
struct Gs {
    ctm: Affine,
    /// The clips in force that cut into the page.
    clips: Vec<Clip>,
    /// How many blocks are around the outermost soft mask or text clip in force (`usize::MAX`
    /// with none).
    need: usize,
    tr: i64,
}

/// A clip, in page space.
#[derive(Clone, Copy)]
struct Clip {
    /// How many blocks are around where it's set.
    level: usize,
    /// Its area when it's a rectangle on the page, else its bounding box (None: unknown).
    rect: Option<[f64; 4]>,
    exact: bool,
}

struct Paint {
    stream: usize,
    op: usize,
    ctm: Affine,
    /// The blocks around it, outermost first.
    around: Vec<usize>,
    clips: Vec<Clip>,
    need: usize,
    info: PageImage,
}

/// What moves or goes with an image: operations `start..=end` of a stream, the matrix before
/// them, and where it can go (page space).
struct Unit {
    stream: usize,
    start: usize,
    end: usize,
    ctm: Affine,
    room: [f64; 4],
}

const BUDGET: usize = 5_000_000;
const DEPTH: usize = 12;

struct Walk<'a> {
    d: &'a EditDoc,
    to_page: Affine,
    size: (f64, f64),
    streams: Vec<Stream>,
    blocks: Vec<Block>,
    open: Vec<usize>,
    paints: usize,
    found: Vec<Paint>,
    parsed: HashMap<Ref, (Rc<Vec<Operation>>, bool)>,
    budget: usize,
    /// Optional content off in the default configuration, and whether each marked-content
    /// section open shows (as the renderer decides: images in hidden layers aren't drawn).
    off: HashSet<Ref>,
    shown: Vec<bool>,
}

fn affine(o: &[Obj]) -> Option<Affine> {
    let v: Vec<f64> = o.iter().filter_map(|x| x.as_f64()).collect();
    (v.len() == 6).then(|| Affine::new([v[0], v[1], v[2], v[3], v[4], v[5]]))
}

fn nums(m: Affine) -> Vec<Obj> {
    m.as_coeffs().iter().map(|v| Obj::from((v * 1e6).round() / 1e6)).collect()
}

fn bbox(pts: impl IntoIterator<Item = Point>) -> Option<[f64; 4]> {
    pts.into_iter().fold(None, |b, p| {
        Some(match b {
            None => [p.x, p.y, p.x, p.y],
            Some(b) => [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)],
        })
    })
}

/// Whether `m` maps rectangles to rectangles (no turn but by quarters, no slant).
fn upright(m: Affine) -> bool {
    let [a, b, c, d, _, _] = m.as_coeffs();
    (b.abs() < 1e-9 && c.abs() < 1e-9) || (a.abs() < 1e-9 && d.abs() < 1e-9)
}

fn contains(outer: [f64; 4], r: [f64; 4]) -> bool {
    r[0] >= outer[0] - 0.5 && r[1] >= outer[1] - 0.5 && r[2] <= outer[2] + 0.5 && r[3] <= outer[3] + 0.5
}

fn union(a: Option<[f64; 4]>, b: Option<[f64; 4]>) -> Option<[f64; 4]> {
    match (a, b) {
        (Some(a), Some(b)) => Some([a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]),
        (a, b) => a.or(b),
    }
}

/// The optional content groups off in the document's default configuration.
fn layers_off(d: &EditDoc) -> HashSet<Ref> {
    let Some(ocp) = d.catalog().and_then(|c| d.dget(&c, b"OCProperties")).and_then(|o| o.as_dict().cloned()) else { return HashSet::new() };
    let Some(cfg) = d.dget(&ocp, b"D").and_then(|o| o.as_dict().cloned()) else { return HashSet::new() };
    let refs = |o: Option<Obj>| -> Vec<Ref> { o.and_then(|a| a.as_array().map(|a| a.iter().filter_map(|x| x.as_ref()).collect())).unwrap_or_default() };
    let mut off: HashSet<Ref> = if cfg.name(b"BaseState") == Some(b"OFF") { refs(d.dget(&ocp, b"OCGs")).into_iter().collect() } else { HashSet::new() };
    for r in refs(d.dget(&cfg, b"ON")) {
        off.remove(&r);
    }
    off.extend(refs(d.dget(&cfg, b"OFF")));
    off
}

impl Walk<'_> {
    /// Whether optional content `oc` (an OCG or a membership dictionary, as a reference) shows.
    fn layer_on(&self, oc: &Obj) -> bool {
        let r = oc.as_ref();
        let dict = self.d.resolve(oc).as_dict().cloned().unwrap_or_default();
        if dict.name(b"Type") != Some(b"OCMD") {
            return r.is_none_or(|r| !self.off.contains(&r));
        }
        let ids: Vec<Ref> = match dict.get(b"OCGs") {
            Some(Obj::Ref(r)) if !matches!(self.d.resolve(&Obj::Ref(*r)), Obj::Array(_)) => vec![*r],
            Some(o) => self.d.resolve(o).as_array().map(|a| a.iter().filter_map(|x| x.as_ref()).collect()).unwrap_or_default(),
            None => vec![],
        };
        if ids.is_empty() {
            return true;
        }
        let on = |r: &Ref| !self.off.contains(r);
        match dict.name(b"P") {
            Some(b"AllOn") => ids.iter().all(on),
            Some(b"AnyOff") => ids.iter().any(|r| !on(r)),
            Some(b"AllOff") => ids.iter().all(|r| !on(r)),
            _ => ids.iter().any(on),
        }
    }

    fn visible(&self) -> bool {
        self.shown.last().copied().unwrap_or(true)
    }

    /// Whether a clip (page space) leaves the whole page showing.
    fn covers(&self, r: Option<[f64; 4]>) -> bool {
        r.is_some_and(|r| r[0] <= 1.0 && r[1] <= 1.0 && r[2] >= self.size.0 - 1.0 && r[3] >= self.size.1 - 1.0)
    }

    fn stream(&mut self, s: usize, mut gs: Gs, depth: usize) {
        let ops = self.streams[s].ops.clone();
        let res = self.streams[s].res.clone();
        let d = self.d;
        let xobjects = d.dget(&res, b"XObject").and_then(|x| x.as_dict().cloned()).unwrap_or_default();
        let states = d.dget(&res, b"ExtGState").and_then(|x| x.as_dict().cloned()).unwrap_or_default();
        let props = d.dget(&res, b"Properties").and_then(|x| x.as_dict().cloned()).unwrap_or_default();
        let base = self.open.len();
        let shown_base = self.shown.len();
        let mut stack: Vec<Gs> = Vec::new();
        let (mut path, mut clip, mut text_clip) = (None, false, false);
        // The path so far is one rectangle, drawn upright.
        let mut one_rect = false;
        let mut marked: Vec<Option<String>> = Vec::new();
        for (i, op) in ops.iter().enumerate() {
            if self.budget == 0 {
                self.streams[s].complete = false;
                break;
            }
            self.budget -= 1;
            let o = op.operands.as_slice();
            let n = |k: usize| o.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0);
            let m = self.to_page * gs.ctm;
            match op.operator.as_str() {
                "q" => {
                    stack.push(gs.clone());
                    self.open.push(self.blocks.len());
                    self.blocks.push(Block { stream: s, start: i, end: None, ctm: gs.ctm, paints: (self.paints, self.paints) });
                }
                "Q" => {
                    if let Some(g) = stack.pop() {
                        gs = g;
                        if self.open.len() > base
                            && let Some(b) = self.open.pop()
                        {
                            self.blocks[b].end = Some(i);
                            self.blocks[b].paints.1 = self.paints;
                        }
                    }
                }
                "cm" => {
                    if let Some(c) = affine(o) {
                        gs.ctm *= c;
                    }
                }
                "m" | "l" => {
                    one_rect = false;
                    path = union(path, bbox([m * Point::new(n(0), n(1))]));
                }
                "c" => {
                    one_rect = false;
                    path = union(path, bbox([(0, 1), (2, 3), (4, 5)].map(|(a, b)| m * Point::new(n(a), n(b)))));
                }
                "v" | "y" => {
                    one_rect = false;
                    path = union(path, bbox([(0, 1), (2, 3)].map(|(a, b)| m * Point::new(n(a), n(b)))));
                }
                "re" => {
                    let (x, y, w, h) = (n(0), n(1), n(2), n(3));
                    one_rect = path.is_none() && upright(m);
                    path = union(path, bbox([(x, y), (x + w, y), (x, y + h), (x + w, y + h)].map(|(a, b)| m * Point::new(a, b))));
                }
                "W" | "W*" => clip = true,
                "n" | "f" | "F" | "f*" | "S" | "s" | "B" | "B*" | "b" | "b*" => {
                    if op.operator != "n" {
                        self.paints += 1;
                    }
                    if clip && !self.covers(path) {
                        gs.clips.push(Clip { level: self.open.len(), rect: path, exact: one_rect });
                    }
                    (path, clip, one_rect) = (None, false, false);
                }
                "sh" => self.paints += 1,
                "Tr" => gs.tr = n(0) as i64,
                "BT" => text_clip = false,
                "Tj" | "TJ" | "'" | "\"" => {
                    self.paints += 1;
                    text_clip |= gs.tr >= 4;
                }
                "ET" => {
                    if text_clip {
                        gs.need = gs.need.min(self.open.len());
                    }
                }
                "gs" => {
                    let st = o.first().and_then(|x| x.as_name()).and_then(|k| d.dget(&states, k)).and_then(|x| x.as_dict().cloned());
                    if st.is_some_and(|st| d.dget(&st, b"SMask").is_some_and(|m| m.as_name() != Some(b"None"))) {
                        gs.need = gs.need.min(self.open.len());
                    }
                }
                "BDC" | "BMC" => {
                    let tag = o.first().and_then(|x| x.as_name());
                    let id = (s == 0 && op.operator == "BDC" && tag == Some(super::picture::TAG))
                        .then(|| {
                            o.get(1).and_then(|p| d.resolve(p).as_dict().cloned()).and_then(|p| match d.dget(&p, b"Id") {
                                Some(Obj::Str(v)) => Some(crate::util::decode_text(&v)),
                                _ => None,
                            })
                        })
                        .flatten();
                    marked.push(id);
                    // Optional content: a name in the resources' Properties (or the dictionary itself).
                    let oc = (op.operator == "BDC" && tag == Some(b"OC".as_slice())).then(|| o.get(1).cloned()).flatten().map(|p| match p.as_name() {
                        Some(k) => props.get(k).cloned().unwrap_or(Obj::Null),
                        None => p,
                    });
                    let on = oc.is_none_or(|oc| self.layer_on(&oc));
                    self.shown.push(self.visible() && on);
                }
                "EMC" => {
                    marked.pop();
                    if self.shown.len() > shown_base {
                        self.shown.pop();
                    }
                }
                "BI" if self.visible() => self.image(s, i, &gs, None, true, marked.iter().rev().find_map(|m| m.clone())),
                "BI" => self.paints += 1,
                "Do" if self.visible() => {
                    let name = o.first().and_then(|x| x.as_name()).unwrap_or_default();
                    let raw = xobjects.get(name).cloned();
                    if let Some(Obj::Stream(st)) = raw.as_ref().map(|r| d.resolve(r))
                        && st.dict.get(b"OC").is_none_or(|oc| self.layer_on(oc))
                    {
                        match st.dict.name(b"Subtype") {
                            Some(b"Image") => self.image(s, i, &gs, raw.and_then(|r| r.as_ref()), false, marked.iter().rev().find_map(|m| m.clone())),
                            Some(b"Form") if depth < DEPTH => self.form(s, i, &gs, st, raw.and_then(|r| r.as_ref()), &res, depth),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        self.shown.truncate(shown_base);
        // Blocks still open when the stream ends are never units.
        while self.open.len() > base {
            if let Some(b) = self.open.pop() {
                self.blocks[b].paints.1 = self.paints;
            }
        }
    }

    fn image(&mut self, s: usize, i: usize, gs: &Gs, object: Option<Ref>, inline: bool, added: Option<String>) {
        self.paints += 1;
        let m = self.to_page * gs.ctm;
        let rect = bbox([(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].map(|(x, y)| m * Point::new(x, y))).unwrap_or_default();
        let room = [0.0, 0.0, self.size.0, self.size.1];
        let info = PageImage { index: self.found.len(), rect, object: object.map(|r| format!("{} {}", r.num, r.gn)), inline, in_form: s != 0, added, fixed: None, room };
        self.found.push(Paint { stream: s, op: i, ctm: gs.ctm, around: self.open.clone(), clips: gs.clips.clone(), need: gs.need, info });
    }

    #[allow(clippy::too_many_arguments)]
    fn form(&mut self, s: usize, i: usize, gs: &Gs, st: Box<StreamObj>, r: Option<Ref>, parent: &Dict, depth: usize) {
        let cached = r.and_then(|r| self.parsed.get(&r).cloned());
        let (ops, complete) = match cached {
            Some(p) => p,
            None => {
                let Some(content) = self.d.stream_decoded(&st) else {
                    return;
                };
                let (ops, complete) = parse_complete(&content);
                let p = (Rc::new(ops), complete);
                if let Some(r) = r {
                    self.parsed.insert(r, p.clone());
                }
                p
            }
        };
        let res = self.d.dget(&st.dict, b"Resources").and_then(|x| x.as_dict().cloned()).unwrap_or_else(|| parent.clone());
        let mut g = gs.clone();
        g.ctm *= st.dict.get(b"Matrix").and_then(|x| x.as_array()).and_then(|a| affine(a)).unwrap_or(Affine::IDENTITY);
        let b = self.blocks.len();
        self.blocks.push(Block { stream: s, start: i, end: Some(i), ctm: gs.ctm, paints: (self.paints, self.paints) });
        self.open.push(b);
        // Its box clips it.
        let m = self.to_page * g.ctm;
        let clip = st.dict.get(b"BBox").and_then(|x| rect_of(self.d, x)).and_then(|bb| bbox([(bb[0], bb[1]), (bb[2], bb[1]), (bb[0], bb[3]), (bb[2], bb[3])].map(|(x, y)| m * Point::new(x, y))));
        if !self.covers(clip) {
            g.clips.push(Clip { level: self.open.len(), rect: clip, exact: upright(m) });
        }
        let ns = self.streams.len();
        self.streams.push(Stream { ops, complete, form: Some((st, s, i)), res });
        self.stream(ns, g, depth + 1);
        self.open.pop();
        self.blocks[b].paints.1 = self.paints;
    }

    /// What moves with paint `p`, or why nothing can. A clip that cuts into the image (or isn't
    /// a rectangle) has to move with it, so it must be set in the unit; a rectangle around the
    /// image set outside the unit only limits where it can go.
    fn unit(&self, p: &Paint) -> std::result::Result<Unit, &'static str> {
        if p.ctm.determinant().abs() < 1e-12 {
            return Err("It's drawn flat, so it can't be moved.");
        }
        let around = |c: &Clip| c.exact && c.rect.is_some_and(|r| contains(r, p.info.rect));
        let need = p.clips.iter().filter(|c| !around(c)).map(|c| c.level).fold(p.need, usize::min);
        let reach = need.min(p.around.len());
        let unit = p.around[..reach].iter().enumerate().find_map(|(k, &b)| {
            let bl = &self.blocks[b];
            let end = bl.end.filter(|_| bl.paints.1 - bl.paints.0 == 1)?;
            Some((k, Unit { stream: bl.stream, start: bl.start, end, ctm: bl.ctm, room: p.info.room }))
        });
        let (outside, mut unit) = match unit {
            Some(u) => u,
            None if need == usize::MAX => (p.around.len(), Unit { stream: p.stream, start: p.op, end: p.op, ctm: p.ctm, room: p.info.room }),
            None => return Err(if reach == 0 { "Clipped by the page's drawing: it can be removed, not moved." } else { "Clipped with other content: it can be removed, not moved." }),
        };
        // Clips set outside the unit (around fewer blocks than it) stay where they are.
        for c in p.clips.iter().filter(|c| c.level <= outside) {
            if let Some(r) = c.rect {
                let m = &mut unit.room;
                *m = [m[0].max(r[0]), m[1].max(r[1]), m[2].min(r[2]), m[3].min(r[3])];
            }
        }
        // A clip (not the page's edge) holding it where it is.
        let (m, r) = (unit.room, p.info.rect);
        if m != p.info.room && m[2] - m[0] < r[2] - r[0] + 1.0 && m[3] - m[1] < r[3] - r[1] + 1.0 {
            return Err("Clipped to where it is: it can be removed, not moved.");
        }
        Ok(unit)
    }

    /// Whether the streams from `s` up to the page's all read to their end.
    fn complete(&self, mut s: usize) -> bool {
        loop {
            if !self.streams[s].complete {
                return false;
            }
            match &self.streams[s].form {
                Some((_, parent, _)) => s = *parent,
                None => return true,
            }
        }
    }
}

/// Stream `s` with operations `ops` instead: a copy of each form from it up to the page, and the
/// page's content a new stream.
fn write(streams: &[Stream], d: &mut EditDoc, pid: Ref, mut s: usize, mut ops: Vec<Operation>) -> Result<()> {
    let mut copy: Option<(Ref, usize)> = None;
    loop {
        match &streams[s].form {
            None => {
                let mut pd = d.get_dict(pid).ok_or_else(|| invalid("page object missing"))?;
                if let Some((f, at)) = copy {
                    let name = add_resource(d, pid, &mut pd, b"XObject", "RdrF", f);
                    ops[at].operands = vec![Obj::Name(name.into_bytes())];
                }
                let cid = new_stream(d, &encode(&ops));
                pd.set("Contents", cid);
                d.set(pid, Obj::Dict(pd));
                return Ok(());
            }
            Some((form, parent, at)) => {
                let mut res = streams[s].res.clone();
                if let Some((f, child)) = copy {
                    let mut xo = d.dget(&res, b"XObject").and_then(|x| x.as_dict().cloned()).unwrap_or_default();
                    let name = (0..).map(|k| format!("RdrF{k}").into_bytes()).find(|k| !xo.has(k)).unwrap_or_default();
                    xo.set(name.clone(), Obj::Ref(f));
                    res.set("XObject", Obj::Dict(xo));
                    ops[child].operands = vec![Obj::Name(name)];
                }
                // The copy is this page's own: names its content no longer draws (the image just
                // replaced or removed, or the old form it was drawn through) go with it, so the
                // rewrite can collect those objects. Shared forms are never changed.
                if let Some(used) = used_in(d, &ops, &res, None)
                    && let Some(xo) = d.dget(&res, b"XObject").and_then(|o| o.as_dict().cloned())
                    && let Some(pruned) = pruned_res(&res, &xo, &used)
                {
                    res = pruned;
                }
                let mut dict = form.dict.clone();
                dict.remove(b"DecodeParms");
                dict.set("Filter", Obj::name(b"FlateDecode"));
                dict.set("Resources", Obj::Dict(res));
                let f = d.add(Obj::Stream(Box::new(StreamObj { dict, data: Data::Bytes(crate::pdf::write::deflate(&encode(&ops), 6).into()) })));
                copy = Some((f, *at));
                ops = (*streams[*parent].ops).clone();
                s = *parent;
            }
        }
    }
}

fn walk(d: &EditDoc, page: usize) -> Result<(Ref, Walk<'_>)> {
    let pid = d.page(page)?;
    let g = super::PageGeom::of(d, pid);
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
    let (ops, complete) = parse_complete(&content);
    let res = d.inherited(pid, b"Resources").map(|o| d.resolve(&o)).and_then(|o| o.as_dict().cloned()).unwrap_or_default();
    let mut w = Walk {
        d,
        to_page: g.to_page(),
        size: g.size(),
        streams: vec![Stream { ops: Rc::new(ops), complete, form: None, res }],
        blocks: Vec::new(),
        open: Vec::new(),
        paints: 0,
        found: Vec::new(),
        parsed: HashMap::new(),
        budget: BUDGET,
        off: layers_off(d),
        shown: Vec::new(),
    };
    w.stream(0, Gs { ctm: Affine::IDENTITY, clips: Vec::new(), need: usize::MAX, tr: 0 }, 0);
    Ok((pid, w))
}

/// The XObject names a page's content, and what that content draws, reaches. Counted against
/// the XObject dictionary in force: the page's own, or a form's when it has one.
struct NameScan<'a> {
    d: &'a EditDoc,
    used: HashSet<Vec<u8>>,
    /// The streams being walked, so a form that draws itself ends.
    stack: Vec<Ref>,
    budget: usize,
    /// False as soon as something can't be read to its end: nothing may be pruned then.
    complete: bool,
}

impl NameScan<'_> {
    fn ops(&mut self, ops: &[Operation], xo: &Dict, root: bool, depth: usize) {
        if depth > DEPTH {
            self.complete = false;
            return;
        }
        for op in ops {
            if self.budget == 0 {
                self.complete = false;
                return;
            }
            self.budget -= 1;
            if op.operator != "Do" {
                continue;
            }
            let Some(name) = op.operands.first().and_then(|o| o.as_name()) else { continue };
            if root {
                self.used.insert(name.to_vec());
            }
            let Some(v) = xo.get(name) else { continue };
            let resolved = self.d.resolve(v);
            let Obj::Stream(st) = resolved else { continue };
            if st.dict.name(b"Subtype") == Some(b"Form") {
                self.form(&st, v.as_ref(), xo, root, depth);
            }
        }
    }

    /// A form drawn from a resource dictionary: its own `/Resources` replace the inherited ones,
    /// but a form without one (or without `/XObject` in it) draws the caller's XObjects.
    fn form(&mut self, st: &StreamObj, r: Option<Ref>, inherited: &Dict, root: bool, depth: usize) {
        if r.is_some_and(|r| self.stack.contains(&r)) {
            return;
        }
        if let Some(r) = r {
            self.stack.push(r);
        }
        self.stream(st, inherited, root, depth + 1);
        if r.is_some() {
            self.stack.pop();
        }
    }

    fn stream(&mut self, st: &StreamObj, inherited: &Dict, root: bool, depth: usize) {
        let Some(bytes) = self.d.stream_decoded(st) else {
            self.complete = false;
            return;
        };
        let (ops, complete) = parse_complete(&bytes);
        if !complete {
            self.complete = false;
        }
        let own = self.d.dget(&st.dict, b"Resources").and_then(|o| o.as_dict().cloned());
        let (xo, root) = match &own {
            Some(res) => match self.d.dget(res, b"XObject").and_then(|o| o.as_dict().cloned()) {
                Some(xo) => (xo, false),
                None => (inherited.clone(), root),
            },
            None => (inherited.clone(), root),
        };
        self.ops(&ops, &xo, root, depth);
        if let Some(res) = &own {
            self.resources(res, &xo, root, depth);
        }
    }

    /// A resource dictionary's other content: tiling patterns (drawn with `scn`), Type 3 glyphs
    /// (drawn with `Tj`) and soft mask groups (drawn with `gs`), each of which paints through
    /// content streams of its own.
    fn resources(&mut self, res: &Dict, xo: &Dict, root: bool, depth: usize) {
        if depth > DEPTH {
            self.complete = false;
            return;
        }
        if let Some(patterns) = self.d.dget(res, b"Pattern").and_then(|o| o.as_dict().cloned()) {
            for (_, v) in patterns.iter() {
                let resolved = self.d.resolve(v);
                let Obj::Stream(st) = resolved else { continue };
                if st.dict.get(b"PatternType").and_then(|n| n.as_f64()) != Some(1.0) {
                    continue;
                }
                self.form(&st, v.as_ref(), xo, root, depth);
            }
        }
        if let Some(fonts) = self.d.dget(res, b"Font").and_then(|o| o.as_dict().cloned()) {
            for (_, v) in fonts.iter() {
                let resolved = self.d.resolve(v);
                let Obj::Dict(fd) = resolved else { continue };
                if fd.name(b"Subtype") != Some(b"Type3") {
                    continue;
                }
                // A Type 3 font's resources are its own (`/Resources` in the font dictionary, not
                // the glyph streams), so its glyphs draw its XObjects, or the caller's when it
                // has none of its own.
                let own = self.d.dget(&fd, b"Resources").and_then(|o| o.as_dict().cloned());
                let (font_xo, font_root) = match &own {
                    Some(res) => match self.d.dget(res, b"XObject").and_then(|o| o.as_dict().cloned()) {
                        Some(xo) => (xo, false),
                        None => (xo.clone(), root),
                    },
                    None => (xo.clone(), root),
                };
                let Some(procs) = self.d.dget(&fd, b"CharProcs").and_then(|o| o.as_dict().cloned()) else { continue };
                for (_, g) in procs.iter() {
                    let resolved = self.d.resolve(g);
                    let Obj::Stream(st) = resolved else { continue };
                    self.form(&st, g.as_ref(), &font_xo, font_root, depth);
                }
                if let Some(res) = &own {
                    self.resources(res, &font_xo, font_root, depth);
                }
            }
        }
        if let Some(states) = self.d.dget(res, b"ExtGState").and_then(|o| o.as_dict().cloned()) {
            for (_, v) in states.iter() {
                let resolved = self.d.resolve(v);
                let Obj::Dict(gs) = resolved else { continue };
                let Some(mask) = self.d.dget(&gs, b"SMask").and_then(|o| o.as_dict().cloned()) else { continue };
                let Some(g) = mask.get(b"G") else { continue };
                let resolved = self.d.resolve(g);
                let Obj::Stream(st) = resolved else { continue };
                self.form(&st, g.as_ref(), xo, root, depth);
            }
        }
    }

    /// One annotation appearance: a form XObject to walk, or an image XObject drawn as it is.
    /// An image has no content stream — its bytes decoded as operators would fail the walk — and
    /// the annotation's `/AP` reference keeps its object alive without a name to count.
    fn appearance(&mut self, st: &StreamObj, r: Option<Ref>, xo: &Dict) {
        if st.dict.name(b"Subtype") != Some(b"Image") {
            self.form(st, r, xo, true, 0);
        }
    }

    /// Annotation appearance streams: a form XObject drawn as an annotation's `/AP`, which draws
    /// the page's XObjects too when it has no `/Resources` (or no `/XObject` in it) of its own.
    fn annots(&mut self, pd: &Dict, xo: &Dict) {
        let Some(list) = self.d.dget(pd, b"Annots") else { return };
        let annots: Vec<Obj> = match list {
            Obj::Array(a) => a,
            other => vec![other],
        };
        for a in annots {
            let Obj::Dict(ad) = self.d.resolve(&a) else { continue };
            let Some(ap) = self.d.dget(&ad, b"AP").and_then(|o| o.as_dict().cloned()) else { continue };
            for key in [b"N".as_slice(), b"R".as_slice(), b"D".as_slice()] {
                let Some(entry) = ap.get(key) else { continue };
                let resolved = self.d.resolve(entry);
                match resolved {
                    Obj::Stream(st) => self.appearance(&st, entry.as_ref(), xo),
                    Obj::Dict(states) => {
                        for (_, v) in states.iter() {
                            let resolved = self.d.resolve(v);
                            let Obj::Stream(st) = resolved else { continue };
                            self.appearance(&st, v.as_ref(), xo);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

/// The page's content read to its end, or none when a stream doesn't decode or doesn't parse to
/// its end (nothing may then be dropped).
fn page_content(d: &EditDoc, pid: Ref) -> Option<Vec<Operation>> {
    let pd = d.get_dict(pid)?;
    let parts: Vec<Obj> = match pd.get(b"Contents").map(|c| d.resolve(c)) {
        Some(Obj::Array(a)) => a,
        Some(s @ Obj::Stream(_)) => vec![s],
        _ => vec![],
    };
    let mut content = Vec::new();
    for part in parts {
        let Obj::Stream(s) = d.resolve(&part) else { continue };
        content.extend(d.stream_decoded(&s)?);
        content.push(b'\n');
    }
    let (ops, complete) = parse_complete(&content);
    complete.then_some(ops)
}

/// The names in `res`'s `/XObject` that `ops`, and everything they draw, reach. `None` when a
/// stream can't be read to its end: pruning must not run then.
fn used_in(d: &EditDoc, ops: &[Operation], res: &Dict, pd: Option<&Dict>) -> Option<HashSet<Vec<u8>>> {
    let xo = d.dget(res, b"XObject").and_then(|o| o.as_dict().cloned()).unwrap_or_default();
    let mut s = NameScan { d, used: HashSet::new(), stack: Vec::new(), budget: BUDGET, complete: true };
    s.ops(ops, &xo, true, 0);
    s.resources(res, &xo, true, 0);
    if let Some(pd) = pd {
        s.annots(pd, &xo);
    }
    s.complete.then_some(s.used)
}

/// `res` with the `xo` names not in `used` dropped, or `None` when there was nothing to drop.
/// The caller owns `res` (a copy), so this changes no shared dictionary.
fn pruned_res(res: &Dict, xo: &Dict, used: &HashSet<Vec<u8>>) -> Option<Dict> {
    let mut kept = Dict::new();
    let mut dropped = false;
    for (name, v) in xo.iter() {
        if used.contains(name) {
            kept.set(name.clone(), v.clone());
        } else {
            dropped = true;
        }
    }
    if !dropped {
        return None;
    }
    let mut res = res.clone();
    if kept.iter().next().is_none() {
        res.remove(b"XObject");
    } else {
        res.set("XObject", Obj::Dict(kept));
    }
    Some(res)
}

/// Drop XObject names from page `pid`'s resources that nothing on it draws (or that a form it
/// draws no longer draws), so that a rewritten save garbage-collects their objects. Nothing is
/// dropped when any content stream can't be read to its end. A resource dictionary shared with
/// another page (or with the page tree) is copied onto this page before it is changed, so the
/// other page keeps its own.
pub(crate) fn prune_page_xobjects(d: &mut EditDoc, pid: Ref) {
    let Some(pd) = d.get_dict(pid) else { return };
    let Some(res) = d.inherited(pid, b"Resources").map(|o| d.resolve(&o)).and_then(|o| o.as_dict().cloned()) else { return };
    let Some(xo) = d.dget(&res, b"XObject").and_then(|o| o.as_dict().cloned()) else { return };
    let Some(ops) = page_content(d, pid) else { return };
    let Some(used) = used_in(d, &ops, &res, Some(&pd)) else { return };
    let Some(res) = pruned_res(&res, &xo, &used) else { return };
    let mut pd = pd;
    pd.set("Resources", Obj::Dict(res));
    d.set(pid, Obj::Dict(pd));
}

/// [`prune_page_xobjects`] on every page, before compressing images: an image whose XObject name
/// was already orphaned in a page's resources is then dropped by the rewrite, at every level.
pub(crate) fn prune_all_pages_xobjects(d: &mut EditDoc) {
    for pid in d.pages() {
        prune_page_xobjects(d, pid);
    }
}

/// The images page `page` (0-based) draws, in drawing order.
pub fn list(d: &EditDoc, page: usize) -> Result<Vec<PageImage>> {
    let (_, w) = walk(d, page)?;
    Ok(w.found
        .iter()
        .map(|p| {
            let mut info = p.info.clone();
            match w.unit(p) {
                _ if !w.complete(p.stream) => info.fixed = Some("Its page's content doesn't read cleanly, so it can't be changed.".into()),
                Ok(u) => info.room = u.room,
                Err(e) => info.fixed = Some(e.into()),
            }
            info
        })
        .collect())
}

/// Move, resize or remove image `index` of [`list`] on page `page`.
pub fn change(d: &mut EditDoc, page: usize, index: usize, c: Change) -> Result<()> {
    let (pid, w) = walk(d, page)?;
    let n = w.found.len();
    let p = w.found.get(index).ok_or_else(|| invalid(format!("page {} draws {n} images; there's no image {}", page + 1, index + 1)))?;
    if !w.complete(p.stream) {
        return Err(invalid(format!("page {}: its content doesn't read cleanly, so it isn't changed", page + 1)));
    }
    if let Change::Replace(image) = &c {
        // Its pixels only: the same `Do`, matrix, clip and section, through a new XObject under a
        // name of its own in that stream's resources, so another use of the old image (another
        // page, another paint here) keeps it.
        if p.info.inline {
            return Err(invalid("an inline image can't be replaced; it can be removed"));
        }
        let (stream, at) = (p.stream, p.op);
        let mut streams = w.streams;
        let (im, _) = super::images::image_object(d, &image.name, &image.bytes)?;
        let mut ops = (*streams[stream].ops).clone();
        let name = if streams[stream].form.is_none() {
            let mut pd = d.get_dict(pid).ok_or_else(|| invalid("page object missing"))?;
            let name = add_resource(d, pid, &mut pd, b"XObject", "RdrIm", im);
            d.set(pid, Obj::Dict(pd));
            name
        } else {
            // A form's own resources (or the ones it inherits, copied into it): the name goes in
            // the copy `write` makes of it.
            let mut res = streams[stream].res.clone();
            let mut xo = d.dget(&res, b"XObject").and_then(|x| x.as_dict().cloned()).unwrap_or_default();
            let mut n = 0;
            let name = loop {
                let cand = format!("RdrIm{n}").into_bytes();
                if !xo.has(&cand) {
                    break cand;
                }
                n += 1;
            };
            xo.set(name.clone(), Obj::Ref(im));
            res.set("XObject", Obj::Dict(xo));
            streams[stream].res = res;
            String::from_utf8_lossy(&name).into_owned()
        };
        if let Some(op) = ops.get_mut(at) {
            op.operands = vec![Obj::Name(name.into_bytes())];
        }
        write(&streams, d, pid, stream, ops)?;
        prune_page_xobjects(d, pid);
        return Ok(());
    }
    let removing = matches!(&c, Change::Remove);
    let unit = w.unit(p);
    let (s, ops) = match c {
        Change::To(r) => {
            if !(r.iter().all(|v| v.is_finite()) && r[2] > r[0] && r[3] > r[1]) {
                return Err(invalid("an image needs some size"));
            }
            let u = unit.map_err(invalid)?;
            if !contains(u.room, r) {
                return Err(invalid(format!("a clip around the image would cut it off there; it stays within {:?}", u.room.map(|v| v.round()))));
            }
            let old = p.info.rect;
            let a = Affine::translate((r[0], r[1]))
                * Affine::scale_non_uniform((r[2] - r[0]) / (old[2] - old[0]).max(1e-9), (r[3] - r[1]) / (old[3] - old[1]).max(1e-9))
                * Affine::translate((-old[0], -old[1]));
            let base = w.to_page * u.ctm;
            let x = base.inverse() * a * base;
            let mut ops = (*w.streams[u.stream].ops).clone();
            let own = (u.end > u.start && ops[u.start].operator == "q" && ops[u.start + 1].operator == "cm").then(|| affine(&ops[u.start + 1].operands)).flatten();
            match own {
                Some(m) => ops[u.start + 1].operands = nums(x * m),
                None => {
                    ops.insert(u.end + 1, Operation::new("Q", vec![]));
                    ops.insert(u.start, Operation::new("cm", nums(x)));
                    ops.insert(u.start, Operation::new("q", vec![]));
                }
            }
            (u.stream, ops)
        }
        Change::Remove => {
            let (s, a, b) = match unit {
                Ok(u) => (u.stream, u.start, u.end),
                Err(_) => (p.stream, p.op, p.op),
            };
            let mut ops = (*w.streams[s].ops).clone();
            ops.drain(a..=b);
            (s, ops)
        }
        Change::Replace(_) => unreachable!("replaced above"),
    };
    let streams = w.streams;
    write(&streams, d, pid, s, ops)?;
    if removing {
        prune_page_xobjects(d, pid);
    }
    Ok(())
}
