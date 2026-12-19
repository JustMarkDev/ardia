//! Stamps as annotations: Approved, Draft and the other standard ones, and one's own from words
//! or an image, placed on a page as a `/Stamp` annotation whose appearance is the stamp. Words
//! are glyph outlines, shaped in a font of the system's that has them (Arabic joined, right to
//! left), so no font goes into the document and every reader shows and prints it the same. A
//! stamp turns to any angle: the appearance's matrix, its rectangle the turned box. The library of
//! one's stamps is kept here too, the same on every platform. (`stamp.rs` is another thing: text
//! written into the page, for watermarks, headers and page numbers.)

use super::sign::{self, Seg};
use super::{EditDoc, PageGeom, real, rect_obj};
use crate::pdf::{Data, Dict, Obj, Ref, StreamObj};
use crate::util::{encode_text, invalid};
use reader_core::Result;
use serde::{Deserialize, Serialize};
use std::fmt::Write;
use std::path::{Path, PathBuf};

/// The standard stamps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Standard {
    Approved,
    Rejected,
    Draft,
    Final,
    Confidential,
    Received,
    Reviewed,
    ForComment,
}

/// What a standard stamp's second line holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sub {
    None,
    Date,
    NameDate,
}

impl Standard {
    pub const ALL: [Standard; 8] = [Standard::Approved, Standard::Rejected, Standard::Draft, Standard::Final, Standard::Confidential, Standard::Received, Standard::Reviewed, Standard::ForComment];

    /// Its id in the library and the strings (`stamp-approved`…).
    pub fn id(self) -> &'static str {
        match self {
            Standard::Approved => "approved",
            Standard::Rejected => "rejected",
            Standard::Draft => "draft",
            Standard::Final => "final",
            Standard::Confidential => "confidential",
            Standard::Received => "received",
            Standard::Reviewed => "reviewed",
            Standard::ForComment => "for-comment",
        }
    }

    pub fn from_id(id: &str) -> Option<Standard> {
        Standard::ALL.into_iter().find(|s| s.id() == id)
    }

    /// The `/Name` readers know it by: the spec's standard names where there is one.
    pub fn pdf_name(self) -> &'static [u8] {
        match self {
            Standard::Approved => b"Approved",
            Standard::Rejected => b"NotApproved",
            Standard::Draft => b"Draft",
            Standard::Final => b"Final",
            Standard::Confidential => b"Confidential",
            Standard::Received => b"Received",
            Standard::Reviewed => b"Reviewed",
            Standard::ForComment => b"ForComment",
        }
    }

    /// Green for yes, red for no and keep out, blue for under way, near-black for done.
    pub fn color(self) -> [f32; 3] {
        match self {
            Standard::Approved => GREEN,
            Standard::Rejected | Standard::Confidential => RED,
            Standard::Draft | Standard::Received | Standard::Reviewed | Standard::ForComment => BLUE,
            Standard::Final => DARK,
        }
    }

    pub fn sub(self) -> Sub {
        match self {
            Standard::Approved | Standard::Rejected | Standard::Reviewed => Sub::NameDate,
            Standard::Received => Sub::Date,
            _ => Sub::None,
        }
    }
}

pub const GREEN: [f32; 3] = [0.18, 0.54, 0.24];
pub const RED: [f32; 3] = [0.75, 0.22, 0.17];
pub const BLUE: [f32; 3] = [0.18, 0.39, 0.77];
pub const DARK: [f32; 3] = [0.2, 0.2, 0.2];

/// A text stamp's frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Border {
    None,
    #[default]
    Box,
    Double,
}

/// A stamp as the library keeps it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Design {
    Standard(Standard),
    /// Words of one's own: `{date}`, `{name}`, `{page}` and `{pages}` filled in when placed; lines
    /// after the first set smaller.
    Words { text: String, color: [f32; 3], border: Border },
    /// An image: RGBA as a PNG (kept beside the library's list, not in it), at `opacity`.
    Image {
        #[serde(skip)]
        png: Vec<u8>,
        opacity: f32,
    },
}

/// What a stamp's fields hold when it's placed, in the app's language: a standard stamp's word,
/// the person's name, the date as that language writes it, the page and the page count.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fill {
    pub word: String,
    pub name: String,
    pub date: String,
    pub page: usize,
    pub pages: usize,
}

/// A stamp as placed: its design with its fields filled in, all it takes to draw it again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Look {
    Text {
        lines: Vec<String>,
        color: [f32; 3],
        border: Border,
        /// A standard stamp's `/Name`.
        name: Option<String>,
        /// Words of one's own as typed, their fields not yet filled in: what Save to my stamps
        /// keeps.
        #[serde(default)]
        template: Option<String>,
    },
    Image {
        #[serde(skip)]
        png: Vec<u8>,
        opacity: f32,
        /// What it's called (the library's label): what a screen reader says.
        #[serde(default)]
        label: String,
    },
}

impl Look {
    /// What a screen reader (and `/Subj`) says: its words, or an image's label.
    pub fn words(&self) -> String {
        match self {
            Look::Text { lines, .. } => lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(", "),
            Look::Image { label, .. } => label.trim().to_string(),
        }
    }

    /// Call an image look `label` (a library stamp's), for screen readers.
    pub fn labelled(mut self, name: &str) -> Look {
        if let Look::Image { label, .. } = &mut self {
            *label = name.to_string();
        }
        self
    }
}

/// `design` with its fields filled in from `fill`.
pub fn resolve(design: &Design, fill: &Fill) -> Look {
    match design {
        Design::Standard(s) => {
            let word = if fill.word.trim().is_empty() { s.id().to_string() } else { fill.word.trim().to_string() };
            let mut lines = vec![word];
            let sub = match s.sub() {
                Sub::None => None,
                Sub::Date => Some(fill.date.clone()),
                Sub::NameDate => Some([fill.name.trim(), fill.date.trim()].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ")),
            };
            if let Some(sub) = sub.filter(|l| !l.trim().is_empty()) {
                lines.push(sub);
            }
            Look::Text { lines, color: s.color(), border: Border::Box, name: Some(String::from_utf8_lossy(s.pdf_name()).into_owned()), template: None }
        }
        Design::Words { text, color, border } => {
            let filled = text.replace("{date}", &fill.date).replace("{name}", &fill.name).replace("{page}", &fill.page.to_string()).replace("{pages}", &fill.pages.to_string());
            let lines: Vec<String> = filled.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
            Look::Text { lines, color: color.map(|c| c.clamp(0.0, 1.0)), border: *border, name: None, template: Some(text.clone()) }
        }
        Design::Image { png, opacity } => Look::Image { png: png.clone(), opacity: opacity.clamp(0.05, 1.0), label: String::new() },
    }
}

// ---- Drawing ----

/// The first line's size and the others', in points.
const TITLE: f32 = 22.0;
const SMALL: f32 = 8.5;
const PAD_X: f32 = 10.0;
const PAD_Y: f32 = 5.0;
const GAP: f32 = 2.0;
const LINE: f32 = 2.4;

/// Bold sans faces looked for first, by family (the system's own then common ones); a script
/// none of them has comes from the system's fallback for it.
const FAMILIES: &[&str] = &["Helvetica Neue", "Helvetica", "Arial", "Roboto", "Segoe UI", "Noto Sans", "DejaVu Sans", "Liberation Sans"];

struct Pen {
    segs: Vec<Seg>,
    x: f32,
    base: f32,
    last: [f32; 2],
    k: f32,
}

impl Pen {
    fn p(&self, x: f32, y: f32) -> [f32; 2] {
        [self.x + x * self.k, self.base - y * self.k]
    }
}

impl skrifa::outline::OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.last = self.p(x, y);
        self.segs.push(Seg::M(self.last));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.last = self.p(x, y);
        self.segs.push(Seg::L(self.last));
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (c, e, s) = (self.p(cx, cy), self.p(x, y), self.last);
        let c1 = [s[0] + (c[0] - s[0]) * 2.0 / 3.0, s[1] + (c[1] - s[1]) * 2.0 / 3.0];
        let c2 = [e[0] + (c[0] - e[0]) * 2.0 / 3.0, e[1] + (c[1] - e[1]) * 2.0 / 3.0];
        self.last = e;
        self.segs.push(Seg::C(c1, c2, e));
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.last = self.p(x, y);
        self.segs.push(Seg::C(self.p(cx0, cy0), self.p(cx1, cy1), self.last));
    }
    fn close(&mut self) {
        self.segs.push(Seg::Z);
    }
}

/// A line of text's outlines at `size` points, its baseline at `base` (y down) from x 0, and its
/// width. Each character in the first bold face that has it, else the system's for its script.
fn outline(text: &str, size: f32, base: f32, faces: &mut super::scripts::Faces) -> Result<(Vec<Seg>, f32)> {
    use super::scripts::{Piece, lay};
    use skrifa::MetadataProvider;
    use skrifa::instance::{LocationRef, Size};
    use skrifa::outline::DrawSettings;
    let mut slots = std::collections::HashMap::new();
    for c in text.chars() {
        if let std::collections::hash_map::Entry::Vacant(e) = slots.entry(c) {
            let have = faces.list.iter().position(|f| f.has(c));
            e.insert(have.or_else(|| faces.find(c)));
        }
    }
    if let Some(c) = text.chars().find(|c| !c.is_whitespace() && slots.get(c).is_some_and(|s| s.is_none())) {
        return Err(invalid(format!("no font on this system has “{c}”")));
    }
    let mut pen = Pen { segs: Vec::new(), x: 0.0, base, last: [0.0; 2], k: 1.0 };
    for piece in lay(text, &faces.list, &|c| slots.get(&c).copied().flatten()) {
        let Piece::Set(i, glyphs) = piece else { continue };
        let face = &faces.list[i];
        let Some(f) = face.font() else { continue };
        let scale = size / face.upem as f32;
        let outlines = f.outline_glyphs();
        for g in glyphs {
            if let Some(o) = outlines.get(skrifa::GlyphId::new(g.gid as u32)) {
                let (x, b) = (pen.x, pen.base);
                (pen.x, pen.base, pen.k) = (x + g.dx as f32 * scale, b - g.dy as f32 * scale, scale);
                o.draw(DrawSettings::unhinted(Size::unscaled(), LocationRef::default()), &mut pen).map_err(|e| invalid(format!("a glyph doesn't draw: {e}")))?;
                (pen.x, pen.base, pen.k) = (x, b, 1.0);
            }
            pen.x += g.adv as f32 * scale;
        }
    }
    Ok((pen.segs, pen.x))
}

fn faces_for(text: &str) -> super::scripts::Faces {
    faces_from(text, FAMILIES)
}

/// The faces a stamp's words are drawn in: the first of the system's `families` there is, bold.
/// Where the system has none of them (the browser's build has no system fonts: its stamps drew
/// nothing, so none could be placed), the bold sans the app carries for editing text.
fn faces_from(text: &str, families: &[&str]) -> super::scripts::Faces {
    let mut faces = super::scripts::Faces::new(text, false);
    for fam in families {
        if let Some((data, index)) = reader_core::fonts::family(fam, true, false)
            && faces.seed(data, index)
        {
            break;
        }
    }
    if faces.list.is_empty()
        && let Some(data) = super::chain::sans_bold()
    {
        faces.seed(data, 0);
    }
    faces
}

fn num(v: f32) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn path(s: &mut String, segs: &[Seg], h: f32) {
    let p = |q: [f32; 2]| format!("{} {}", num(q[0]), num(h - q[1]));
    for seg in segs {
        let _ = match seg {
            Seg::M(q) => write!(s, "{} m ", p(*q)),
            Seg::L(q) => write!(s, "{} l ", p(*q)),
            Seg::C(a, b, c) => write!(s, "{} {} {} c ", p(*a), p(*b), p(*c)),
            Seg::Z => write!(s, "h "),
        };
    }
}

/// A rounded rectangle's outline, `r` its corners' radius, in the box's y-up space.
fn rounded(s: &mut String, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) {
    let k = 0.5523 * r;
    let _ = writeln!(
        s,
        "{} {} m {} {} l {} {} {} {} {} {} c {} {} l {} {} {} {} {} {} c {} {} l {} {} {} {} {} {} c {} {} l {} {} {} {} {} {} c h S",
        num(x0 + r), num(y0),
        num(x1 - r), num(y0),
        num(x1 - r + k), num(y0), num(x1), num(y0 + r - k), num(x1), num(y0 + r),
        num(x1), num(y1 - r),
        num(x1), num(y1 - r + k), num(x1 - r + k), num(y1), num(x1 - r), num(y1),
        num(x0 + r), num(y1),
        num(x0 + r - k), num(y1), num(x0), num(y1 - r + k), num(x0), num(y1 - r),
        num(x0), num(y0 + r),
        num(x0), num(y0 + r - k), num(x0 + r - k), num(y0), num(x0 + r), num(y0),
    );
}

/// A look's drawing: its content (y up, in a `size` box), and the image it draws, if any.
pub struct Drawn {
    pub size: [f32; 2],
    content: String,
    image: Option<StreamObj>,
    opacity: Option<f32>,
}

/// Lay `look` out and draw it.
pub fn draw(look: &Look) -> Result<Drawn> {
    match look {
        Look::Text { lines, color, border, .. } => {
            if lines.is_empty() {
                return Err(invalid("a stamp needs some words"));
            }
            let mut faces = faces_for(&lines.concat());
            let mut parts = Vec::new();
            let mut y = PAD_Y + if *border == Border::None { 0.0 } else { LINE };
            let mut width: f32 = 0.0;
            for (i, l) in lines.iter().enumerate() {
                let size = if i == 0 { TITLE } else { SMALL };
                let base = y + size * 0.82;
                let (segs, w) = outline(l, size, base, &mut faces)?;
                width = width.max(w);
                parts.push((segs, w, i));
                y += size * 1.05 + GAP;
            }
            let frame = if *border == Border::None { 0.0 } else { LINE };
            let w = width + 2.0 * (PAD_X + frame);
            let h = y - GAP + PAD_Y + 1.5 + frame;
            let [r, g, b] = color.map(|c| num(c.clamp(0.0, 1.0)));
            let mut s = String::new();
            let _ = writeln!(s, "{r} {g} {b} rg {r} {g} {b} RG");
            for (segs, lw, _) in &parts {
                // Each line centred.
                let dx = (w - lw) / 2.0;
                let moved: Vec<Seg> = segs
                    .iter()
                    .map(|sg| match *sg {
                        Seg::M(p) => Seg::M([p[0] + dx, p[1]]),
                        Seg::L(p) => Seg::L([p[0] + dx, p[1]]),
                        Seg::C(a, b, c) => Seg::C([a[0] + dx, a[1]], [b[0] + dx, b[1]], [c[0] + dx, c[1]]),
                        Seg::Z => Seg::Z,
                    })
                    .collect();
                if !moved.is_empty() {
                    path(&mut s, &moved, h);
                    s.push_str("f\n");
                }
            }
            let half = LINE / 2.0;
            match border {
                Border::None => {}
                Border::Box => {
                    let _ = writeln!(s, "{} w", num(LINE));
                    rounded(&mut s, half, half, w - half, h - half, 5.0);
                }
                Border::Double => {
                    let _ = writeln!(s, "{} w", num(LINE * 0.75));
                    rounded(&mut s, half, half, w - half, h - half, 5.0);
                    let _ = writeln!(s, "{} w", num(LINE * 0.45));
                    let i = LINE * 1.6;
                    rounded(&mut s, i, i, w - i, h - i, 3.5);
                }
            }
            Ok(Drawn { size: [w, h], content: s, image: None, opacity: None })
        }
        Look::Image { png, opacity, .. } => {
            let (pw, ph, _) = sign::decode_png(png)?;
            // At 150 dpi, as a signature's image starts, at most 220 points wide.
            let k = (72.0 / 150.0f32).min(220.0 / pw as f32);
            let size = [pw as f32 * k, ph as f32 * k];
            let sig = sign::Signature { ink: sign::Ink::Image { png: png.clone() }, size, color: [0.0; 3] };
            let (content, image) = sign::content(&sig)?;
            let image = image.map(|o| match o {
                Obj::Stream(s) => *s,
                _ => unreachable!(),
            });
            Ok(Drawn { size, content, image, opacity: (*opacity < 1.0).then_some(*opacity) })
        }
    }
}

/// The turned box's size, in page space: `size` scaled by `k` and turned `angle` degrees.
fn turned(size: [f64; 2], k: f64, angle: f64) -> [f64; 2] {
    let (s, c) = angle.to_radians().sin_cos();
    [k * (size[0] * c.abs() + size[1] * s.abs()), k * (size[0] * s.abs() + size[1] * c.abs())]
}

/// The appearance's matrix: `angle` degrees clockwise as the page shows, against the page's
/// `rotate` so it stands as turned however the page is.
fn matrix(angle: f64, rotate: i32) -> [f64; 6] {
    let a = (rotate as f64 - angle).to_radians();
    let (s, c) = a.sin_cos();
    let clean = |v: f64| if v.abs() < 1e-9 { 0.0 } else { v };
    [clean(c), clean(s), clean(-s), clean(c), 0.0, 0.0]
}

/// The appearance stream (a form XObject) for `drawn`, turned.
fn appearance(d: &mut EditDoc, drawn: &Drawn, angle: f64, rotate: i32) -> Obj {
    let (w, h) = (drawn.size[0] as f64, drawn.size[1] as f64);
    let mut f = Dict::new();
    f.set("Type", Obj::name(b"XObject"));
    f.set("Subtype", Obj::name(b"Form"));
    f.set("BBox", rect_obj([0.0, 0.0, w, h]));
    f.set("Matrix", Obj::Array(matrix(angle, rotate).iter().map(|v| real(*v)).collect()));
    let mut res = Dict::new();
    let mut body = String::new();
    if let Some(o) = drawn.opacity {
        let mut gs = Dict::new();
        gs.set("Type", Obj::name(b"ExtGState"));
        gs.set("ca", real(o as f64));
        gs.set("CA", real(o as f64));
        let mut g = Dict::new();
        g.set("GS0", Obj::Dict(gs));
        res.set("ExtGState", Obj::Dict(g));
        body.push_str("/GS0 gs\n");
    }
    body.push_str(&drawn.content);
    if let Some(mut s) = drawn.image.clone() {
        if let Some(Obj::Stream(mask)) = s.dict.remove(b"SMask") {
            let mr = d.add(Obj::Stream(mask));
            s.dict.set("SMask", mr);
        }
        let ir = d.add(Obj::Stream(Box::new(s)));
        let mut xo = Dict::new();
        xo.set("Im0", ir);
        res.set("XObject", Obj::Dict(xo));
    }
    f.set("Resources", Obj::Dict(res));
    let data = body.into_bytes();
    let data = if data.len() > 1024 {
        f.set("Filter", Obj::name(b"FlateDecode"));
        crate::pdf::write::deflate(&data, 6)
    } else {
        data
    };
    Obj::Stream(Box::new(StreamObj { dict: f, data: Data::Bytes(data.into()) }))
}

/// Today as YYYY-MM-DD (the CLI's default date; the apps write it in their language).
pub fn today() -> String {
    let d = super::pages::now_pdf_date();
    format!("{}-{}-{}", &d[2..6], &d[6..8], &d[8..10])
}

/// Page `page`'s size as it's shown (rotated), in points: where a stamp may go.
pub fn page_size(d: &EditDoc, page: usize) -> Result<[f64; 2]> {
    let pr = d.page(page)?;
    let (w, h) = PageGeom::of(d, pr).size();
    Ok([w, h])
}

/// The key a stamp placed here keeps its natural size and angle under, to turn it again.
pub const KEY: &[u8] = b"ReaderStamp";

/// Put `look` on page `page` (0-based), centred on `center` (page space), `width` points wide
/// before it's turned, turned `angle` degrees clockwise. Returns the annotation.
#[allow(clippy::too_many_arguments)]
pub fn add(d: &mut EditDoc, page: usize, center: [f64; 2], width: f64, angle: f64, look: &Look, author: &str, id: &str, date: &str) -> Result<Ref> {
    if !(width.is_finite() && width > 0.0 && angle.is_finite() && center.iter().all(|v| v.is_finite())) {
        return Err(invalid("a stamp needs a place, a size and an angle"));
    }
    let drawn = draw(look)?;
    let pr = d.page(page)?;
    let g = PageGeom::of(d, pr);
    let ap = appearance(d, &drawn, angle, g.rotate);
    let apr = d.add(ap);
    let size = [drawn.size[0] as f64, drawn.size[1] as f64];
    let k = width / size[0];
    let t = turned(size, k, angle);
    let rect = [center[0] - t[0] / 2.0, center[1] - t[1] / 2.0, center[0] + t[0] / 2.0, center[1] + t[1] / 2.0];
    let mut a = Dict::new();
    a.set("Type", Obj::name(b"Annot"));
    a.set("Subtype", Obj::name(b"Stamp"));
    a.set("Rect", rect_obj(g.user_rect(rect)));
    a.set("F", Obj::Int(4));
    a.set("P", pr);
    a.set("NM", Obj::Str(encode_text(id)));
    a.set("M", Obj::Str(date.as_bytes().to_vec()));
    a.set("CreationDate", Obj::Str(date.as_bytes().to_vec()));
    if !author.trim().is_empty() {
        a.set("T", Obj::Str(encode_text(author.trim())));
    }
    // Its words as its subject, for screen readers and comment lists. Not /Contents, which viewers
    // take for a note written on it (a comment marker beside it). Its intent as PDF 2.0 names a
    // stamp's.
    let words = look.words();
    a.set("Subj", Obj::Str(encode_text(if words.is_empty() { "Stamp" } else { &words })));
    a.set("IT", Obj::name(if matches!(look, Look::Image { .. }) { b"StampImage".as_slice() } else { b"Stamp".as_slice() }));
    if let Look::Text { name: Some(n), .. } = look {
        a.set("Name", Obj::name(n.as_bytes()));
    }
    let mut own = Dict::new();
    own.set("W", real(size[0]));
    own.set("H", real(size[1]));
    own.set("Angle", real(angle));
    // What it was made from (an image's pixels stay in the appearance), to keep it again.
    own.set("Look", Obj::Str(serde_json::to_vec(look).map_err(|e| invalid(e.to_string()))?));
    if let Look::Image { opacity, .. } = look
        && *opacity < 1.0
    {
        own.set("Opacity", real(*opacity as f64));
    }
    a.set(KEY, Obj::Dict(own));
    let mut apd = Dict::new();
    apd.set("N", apr);
    a.set("AP", Obj::Dict(apd));
    let r = d.add(Obj::Dict(a));
    super::annots::append(d, pr, r)?;
    Ok(r)
}

/// A stamp placed here, as it stands now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    /// Its natural size, in its own points, before it's scaled and turned.
    pub size: [f64; 2],
    /// Degrees clockwise.
    pub angle: f64,
    pub opacity: f64,
    /// Whether Save to my stamps keeps it (not a standard stamp, which is always there).
    pub keepable: bool,
}

/// `annot`, if it's a stamp placed here.
pub fn placed(d: &EditDoc, annot: Ref) -> Option<Placed> {
    let a = d.get_dict(annot)?;
    let Some(Obj::Dict(own)) = a.get(KEY) else { return None };
    let n = |k: &[u8]| own.get(k).and_then(|v| v.as_f64());
    let keepable = !matches!(look_of(own), Some(Look::Text { name: Some(_), .. }) | None);
    Some(Placed { size: [n(b"W")?, n(b"H")?], angle: n(b"Angle").unwrap_or(0.0), opacity: n(b"Opacity").unwrap_or(1.0).clamp(0.05, 1.0), keepable })
}

fn look_of(own: &Dict) -> Option<Look> {
    match own.get(b"Look") {
        Some(Obj::Str(s)) => serde_json::from_slice(s).ok(),
        _ => None,
    }
}

/// A placed stamp as the library would keep it: words of one's own as typed (their fields
/// filled in again when next placed), or its image at its opacity. None for a standard stamp or
/// one placed elsewhere.
pub fn design_of_placed(d: &EditDoc, annot: Ref) -> Option<Design> {
    let a = d.get_dict(annot)?;
    let Some(Obj::Dict(own)) = a.get(KEY) else { return None };
    let opacity = placed(d, annot)?.opacity as f32;
    match look_of(own)? {
        Look::Text { name: Some(_), .. } => None,
        Look::Text { lines, color, border, template, .. } => Some(Design::Words { text: template.unwrap_or_else(|| lines.join("\n")), color, border }),
        Look::Image { .. } => {
            // The pixels back from the appearance's image and its soft mask.
            let get = |o: Option<&Obj>| -> Option<StreamObj> {
                match o? {
                    Obj::Ref(r) => match d.get(*r)? {
                        Obj::Stream(s) => Some(*s),
                        _ => None,
                    },
                    Obj::Stream(s) => Some((**s).clone()),
                    _ => None,
                }
            };
            let ap = get(match a.get(b"AP") {
                Some(Obj::Dict(apd)) => apd.get(b"N"),
                _ => None,
            })?;
            let im = match ap.dict.get(b"Resources") {
                Some(Obj::Dict(res)) => match res.get(b"XObject") {
                    Some(Obj::Dict(xo)) => get(xo.get(b"Im0"))?,
                    _ => return None,
                },
                _ => return None,
            };
            let mask = get(im.dict.get(b"SMask"))?;
            let dim = |k: &[u8]| im.dict.get(k).and_then(|v| v.as_f64()).map(|v| v as u32);
            let (w, h) = (dim(b"Width")?, dim(b"Height")?);
            let (rgb, alpha) = (d.stream_decoded(&im)?, d.stream_decoded(&mask)?);
            let n = w as usize * h as usize;
            if rgb.len() < n * 3 || alpha.len() < n {
                return None;
            }
            let rgba: Vec<u8> = (0..n).flat_map(|i| [rgb[i * 3], rgb[i * 3 + 1], rgb[i * 3 + 2], alpha[i]]).collect();
            Some(Design::Image { png: encode_png(w, h, &rgba).ok()?, opacity })
        }
    }
}

/// A placed stamp's words (its `/Subj`, or `/Contents` for one placed before), for a screen reader.
pub fn words_of(d: &EditDoc, annot: Ref) -> String {
    match d.get_dict(annot).and_then(|a| a.get(b"Subj").or_else(|| a.get(b"Contents")).cloned()) {
        Some(Obj::Str(s)) => crate::util::decode_text(&s),
        _ => String::new(),
    }
}

/// Turn stamp `annot` on page `page` to `angle` degrees clockwise, about its centre, its size kept.
pub fn turn(d: &mut EditDoc, page: usize, annot: Ref, angle: f64, date: &str) -> Result<()> {
    if !angle.is_finite() {
        return Err(invalid("an angle is a number"));
    }
    let pr = d.page(page)?;
    let found = super::annots::list(d, page)?.into_iter().find(|a| a.annot == annot).ok_or_else(|| invalid(format!("that annotation isn't on page {}", page + 1)))?;
    let Placed { size, angle: old, .. } = placed(d, annot).ok_or_else(|| invalid("only a stamp placed here turns"))?;
    let g = PageGeom::of(d, pr);
    let r = found.rect;
    let k = (r[2] - r[0]) / turned(size, 1.0, old)[0];
    let c = [(r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0];
    let t = turned(size, k, angle);
    let mut a = d.get_dict(annot).ok_or_else(|| invalid("annotation object missing"))?;
    a.set("Rect", rect_obj(g.user_rect([c[0] - t[0] / 2.0, c[1] - t[1] / 2.0, c[0] + t[0] / 2.0, c[1] + t[1] / 2.0])));
    a.set("M", Obj::Str(date.as_bytes().to_vec()));
    if let Some(Obj::Dict(mut own)) = a.get(KEY).cloned() {
        own.set("Angle", real(angle));
        a.set(KEY, Obj::Dict(own));
    }
    // A new appearance object (the old one stays for undo), its matrix the new angle.
    let ap = match a.get(b"AP") {
        Some(Obj::Dict(apd)) => match apd.get(b"N") {
            Some(Obj::Ref(r)) => Some(*r),
            _ => None,
        },
        _ => None,
    };
    if let Some(apr) = ap
        && let Some(Obj::Stream(mut s)) = d.get(apr)
    {
        s.dict.set("Matrix", Obj::Array(matrix(angle, g.rotate).iter().map(|v| real(*v)).collect()));
        let nr = d.add(Obj::Stream(s));
        let mut apd = Dict::new();
        apd.set("N", nr);
        a.set("AP", Obj::Dict(apd));
    }
    d.set(annot, Obj::Dict(a));
    Ok(())
}

/// Draw stamp `annot` on page `page` at `opacity` (0.05 to 1), whatever it was.
pub fn set_opacity(d: &mut EditDoc, page: usize, annot: Ref, opacity: f64, date: &str) -> Result<()> {
    if !(0.05..=1.0).contains(&opacity) {
        return Err(invalid("a stamp's opacity is 5% to 100%"));
    }
    d.page(page)?;
    super::annots::list(d, page)?.into_iter().find(|a| a.annot == annot).ok_or_else(|| invalid(format!("that annotation isn't on page {}", page + 1)))?;
    placed(d, annot).ok_or_else(|| invalid("only a stamp placed here changes its opacity"))?;
    let mut a = d.get_dict(annot).ok_or_else(|| invalid("annotation object missing"))?;
    a.set("M", Obj::Str(date.as_bytes().to_vec()));
    if let Some(Obj::Dict(mut own)) = a.get(KEY).cloned() {
        own.set("Opacity", real(opacity));
        a.set(KEY, Obj::Dict(own));
    }
    // A new appearance (the old one stays for undo), its graphics state GS0 the new opacity.
    let ap = match a.get(b"AP") {
        Some(Obj::Dict(apd)) => match apd.get(b"N") {
            Some(Obj::Ref(r)) => Some(*r),
            _ => None,
        },
        _ => None,
    };
    let Some(Obj::Stream(mut s)) = ap.and_then(|r| d.get(r)) else { return Err(invalid("the stamp has no appearance")) };
    let mut body = d.stream_decoded(&s).ok_or_else(|| invalid("the stamp's appearance doesn't decode"))?;
    if !body.starts_with(b"/GS0 gs") {
        body.splice(0..0, b"/GS0 gs\n".iter().copied());
    }
    let mut res = match s.dict.get(b"Resources") {
        Some(Obj::Dict(r)) => r.clone(),
        _ => Dict::new(),
    };
    let mut gs = Dict::new();
    gs.set("Type", Obj::name(b"ExtGState"));
    gs.set("ca", real(opacity));
    gs.set("CA", real(opacity));
    let mut states = match res.get(b"ExtGState") {
        Some(Obj::Dict(g)) => g.clone(),
        _ => Dict::new(),
    };
    states.set("GS0", Obj::Dict(gs));
    res.set("ExtGState", Obj::Dict(states));
    s.dict.set("Resources", Obj::Dict(res));
    s.dict.remove(b"DecodeParms");
    s.dict.remove(b"Length");
    s.dict.set("Filter", Obj::name(b"FlateDecode"));
    s.data = Data::Bytes(crate::pdf::write::deflate(&body, 6).into());
    let nr = d.add(Obj::Stream(s));
    let mut apd = Dict::new();
    apd.set("N", nr);
    a.set("AP", Obj::Dict(apd));
    d.set(annot, Obj::Dict(a));
    Ok(())
}

/// `look` drawn on its own, `height` pixels tall (RGBA, transparent around it): the library's
/// pictures and what placing shows.
pub fn render(look: &Look, height: u32) -> Result<(u32, u32, Vec<u8>)> {
    let drawn = draw(look)?;
    let (w, h) = (drawn.size[0] as f64, drawn.size[1] as f64);
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!("<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 {w:.2} {h:.2}] >>"),
        "<< /Type /Page /Parent 2 0 R >>".into(),
    ];
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offs = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let x = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f\r\n", objs.len() + 1).as_bytes());
    for o in offs {
        out.extend_from_slice(format!("{o:010} 00000 n\r\n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n", objs.len() + 1).as_bytes());
    let mut d = super::open(std::sync::Arc::new(crate::Bytes::Owned(out)), None, None)?;
    add(&mut d, 0, [w / 2.0, h / 2.0], w, 0.0, look, "", "preview", "D:20260101000000Z")?;
    let doc = reader_core::Document::from_bytes(d.to_bytes(&Default::default())?, None)?;
    let mut req = reader_core::RenderRequest::page(0, height as f32 / h as f32);
    req.background = [0, 0, 0, 0];
    let b = doc.render(&req, &reader_core::CancelToken::new())?;
    Ok((b.width, b.height, b.data))
}

// ---- Making image stamps ----

/// The most pixels an image stamp keeps a side.
const MAX_SIDE: f32 = 1200.0;

/// An image stamp from `bytes`: a PNG or JPEG, or a PDF's first page. `paper_out`: the paper taken
/// out (a photo or scan of a seal on paper), as signatures' images; else the image as it is (a
/// PNG's own transparency kept). Cropped to what's drawn.
pub fn image_design(name: &str, bytes: &[u8], paper_out: bool, opacity: f32) -> Result<Design> {
    if bytes.len() > 40 << 20 {
        return Err(invalid("that image is too large for a stamp"));
    }
    let png = if paper_out {
        if bytes.starts_with(b"%PDF") {
            let (w, h, rgba) = pdf_page(bytes, true)?;
            match sign::image("page.png", &encode_png(w, h, &rgba)?)?.ink {
                sign::Ink::Image { png } => png,
                _ => unreachable!(),
            }
        } else {
            match sign::image(name, bytes)?.ink {
                sign::Ink::Image { png } => png,
                _ => unreachable!(),
            }
        }
    } else {
        let (w, h, rgba) = if bytes.starts_with(b"%PDF") { pdf_page(bytes, false)? } else { as_rgba(name, bytes)? };
        let (w, h, rgba) = crop(w, h, &rgba);
        encode_png(w, h, &rgba)?
    };
    Ok(Design::Image { png, opacity: opacity.clamp(0.05, 1.0) })
}

/// A PDF's first page drawn at most `MAX_SIDE` pixels a side (on white for the paper to come out,
/// else on nothing).
fn pdf_page(bytes: &[u8], white: bool) -> Result<(u32, u32, Vec<u8>)> {
    let doc = reader_core::Document::from_bytes(bytes.to_vec(), None)?;
    let sz = doc.page_size(0)?;
    let scale = (MAX_SIDE / sz.w).min(MAX_SIDE / sz.h).min(4.0);
    let mut req = reader_core::RenderRequest::page(0, scale);
    if !white {
        req.background = [0, 0, 0, 0];
    }
    let b = doc.render(&req, &reader_core::CancelToken::new())?;
    Ok((b.width, b.height, b.data))
}

/// A PNG's pixels with its own transparency, or a JPEG's (opaque), at most `MAX_SIDE` a side.
fn as_rgba(name: &str, bytes: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    if bytes.starts_with(b"\x89PNG") {
        let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
        dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA);
        let mut r = dec.read_info().map_err(|e| invalid(e.to_string()))?;
        let mut buf = vec![0; r.output_buffer_size().ok_or_else(|| invalid("image too large"))?];
        let info = r.next_frame(&mut buf).map_err(|e| invalid(e.to_string()))?;
        buf.truncate(info.buffer_size());
        let rgba: Vec<u8> = match info.color_type {
            png::ColorType::Rgba => buf,
            png::ColorType::GrayscaleAlpha => buf.as_chunks::<2>().0.iter().flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
            _ => return Err(invalid("that PNG's colours can't be read")),
        };
        if info.width as f32 > MAX_SIDE * 2.0 || info.height as f32 > MAX_SIDE * 2.0 {
            return Err(invalid("that image is too large for a stamp"));
        }
        return Ok((info.width, info.height, rgba));
    }
    // A JPEG (or anything else images_to_pdf takes), drawn.
    let doc = super::images_to_pdf(&[super::ImageInput { name: name.into(), bytes: bytes.to_vec() }], super::PageSize::Fit { dpi: Some(72.0) })?;
    let pdf = reader_core::Document::from_bytes(doc.to_bytes(&Default::default())?, None)?;
    let sz = pdf.page_sizes()[0];
    let scale = (MAX_SIDE / sz.w).min(MAX_SIDE / sz.h).min(1.0);
    let b = pdf.render(&reader_core::RenderRequest::page(0, scale), &reader_core::CancelToken::new())?;
    Ok((b.width, b.height, b.data))
}

/// Cropped to what isn't transparent (a few pixels' margin kept).
fn crop(w: u32, h: u32, rgba: &[u8]) -> (u32, u32, Vec<u8>) {
    let (w, h) = (w as usize, h as usize);
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if rgba[(y * w + x) * 4 + 3] > 8 {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return (w as u32, h as u32, rgba.to_vec());
    }
    let m = 2;
    let (x0, y0, x1, y1) = (x0.saturating_sub(m), y0.saturating_sub(m), (x1 + m).min(w), (y1 + m).min(h));
    let mut out = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
    for y in y0..y1 {
        out.extend_from_slice(&rgba[(y * w + x0) * 4..(y * w + x1) * 4]);
    }
    ((x1 - x0) as u32, (y1 - y0) as u32, out)
}

fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Result<Vec<u8>> {
    let mut png = Vec::new();
    {
        let mut e = png::Encoder::new(&mut png, w, h);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        let mut wr = e.write_header().map_err(|e| invalid(e.to_string()))?;
        wr.write_image_data(rgba).map_err(|e| invalid(e.to_string()))?;
    }
    Ok(png)
}

// ---- The library ----

/// A stamp of one's own in the library.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub id: String,
    pub label: String,
    pub design: Design,
}

#[derive(Default, Serialize, Deserialize)]
struct ListFile {
    #[serde(default)]
    name: String,
    #[serde(default)]
    stamps: Vec<Saved>,
}

/// Where a stamp library keeps its named blobs (`stamps.json` and `<id>.png`).
/// Implemented by a folder on disk (`Library::open`) and by browser storage (`Library::open_with`).
pub trait Store {
    fn read(&self, name: &str) -> Option<Vec<u8>>;
    /// Writes every `(name, bytes)` pair in order (`stamps.json` last on `add` so a crash never
    /// leaves a dangling reference) and removes every name in `remove`. A transactional backend
    /// applies the whole batch atomically.
    fn commit(&self, writes: &[(&str, &[u8])], remove: &[&str]) -> Result<()>;
}

struct DiskStore(PathBuf);

impl Store for DiskStore {
    fn read(&self, name: &str) -> Option<Vec<u8>> {
        std::fs::read(self.0.join(name)).ok()
    }

    fn commit(&self, writes: &[(&str, &[u8])], remove: &[&str]) -> Result<()> {
        if !writes.is_empty() {
            make_dir(&self.0)?;
            for (name, bytes) in writes {
                write_private(&self.0.join(name), bytes)?;
            }
        }
        for name in remove {
            let _ = std::fs::remove_file(self.0.join(name));
        }
        Ok(())
    }
}

/// The stamps one has made, and the name standard stamps carry, kept in a [`Store`] (one per
/// device): `stamps.json`, and each image stamp's pixels as `<id>.png` beside it.
pub struct Library {
    /// Where it's kept; nowhere for one that lasts as long as it's open (`in_memory`).
    store: Option<Box<dyn Store>>,
    pub name: String,
    pub stamps: Vec<Saved>,
}

/// An exported library: one file with the stamps and their images.
#[derive(Serialize, Deserialize)]
struct Export {
    #[serde(rename = "reader-stamps")]
    version: u32,
    stamps: Vec<Exported>,
}

#[derive(Serialize, Deserialize)]
struct Exported {
    label: String,
    design: Design,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    png: Option<String>,
}

/// At most this many stamps in a library, and this large an image, read or imported.
const MAX_STAMPS: usize = 500;
const MAX_PNG: usize = 8 << 20;

impl Library {
    /// The library in `dir` (made if it's not there; an unreadable list reads as empty).
    pub fn open(dir: &Path) -> Library {
        Self::open_with(Box::new(DiskStore(dir.to_path_buf())))
    }

    /// The library backed by `store` (an unreadable list reads as empty, and any image whose PNG
    /// is missing, oversized or corrupt is skipped).
    pub fn open_with(store: Box<dyn Store>) -> Library {
        let list: ListFile = store.read("stamps.json").and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let mut stamps: Vec<Saved> = list.stamps.into_iter().take(MAX_STAMPS).filter(|s| valid_id(&s.id)).collect();
        stamps.retain_mut(|s| match &mut s.design {
            Design::Image { png, .. } => match store.read(&format!("{}.png", s.id)) {
                Some(b) if b.len() <= MAX_PNG && sign::decode_png(&b).is_ok() => {
                    *png = b;
                    true
                }
                _ => false,
            },
            _ => true,
        });
        Library { store: Some(store), name: list.name, stamps }
    }

    /// An empty library kept nowhere, for a host with no folder to keep one in.
    pub fn in_memory() -> Library {
        Library { store: None, name: String::new(), stamps: Vec::new() }
    }

    fn list_json(&self) -> Result<Vec<u8>> {
        let list = ListFile { name: self.name.clone(), stamps: self.stamps.clone() };
        serde_json::to_vec_pretty(&list).map_err(|e| invalid(e.to_string()))
    }

    fn commit(&self, extra_write: Option<(&str, &[u8])>, remove: &[&str]) -> Result<()> {
        let Some(store) = &self.store else { return Ok(()) };
        let json = self.list_json()?;
        match extra_write {
            Some(pair) => store.commit(&[pair, ("stamps.json", &json)], remove),
            None => store.commit(&[("stamps.json", &json)], remove),
        }
    }

    /// Keep `design` as `label`; its id.
    pub fn add(&mut self, label: &str, design: Design) -> Result<String> {
        if self.stamps.len() >= MAX_STAMPS {
            return Err(invalid("the library is full"));
        }
        if let Design::Words { text, .. } = &design
            && text.trim().is_empty()
        {
            return Err(invalid("a stamp needs some words"));
        }
        if let Design::Image { png, .. } = &design {
            sign::decode_png(png)?;
        }
        let id = super::annots::stamp().0;
        let label = label.trim();
        let label = if label.is_empty() { default_label(&design) } else { label.to_string() };
        self.stamps.push(Saved { id: id.clone(), label, design });
        let png_name = format!("{id}.png");
        let saved = match &self.stamps.last().unwrap().design {
            Design::Image { png, .. } => self.commit(Some((&png_name, png)), &[]),
            _ => self.commit(None, &[]),
        };
        if let Err(e) = saved {
            self.stamps.pop();
            return Err(e);
        }
        Ok(id)
    }

    pub fn remove(&mut self, id: &str) -> Result<()> {
        let n = self.stamps.len();
        self.stamps.retain(|s| s.id != id);
        if self.stamps.len() == n {
            return Err(invalid("no such stamp"));
        }
        let png_name = format!("{id}.png");
        let remove = if valid_id(id) { &[png_name.as_str()][..] } else { &[] };
        self.commit(None, remove)
    }

    pub fn set_name(&mut self, name: &str) -> Result<()> {
        self.name = name.trim().chars().take(120).collect();
        self.commit(None, &[])
    }

    pub fn get(&self, id: &str) -> Option<&Saved> {
        self.stamps.iter().find(|s| s.id == id)
    }

    /// All the library's stamps in one file at `path`.
    pub fn export(&self, path: &Path) -> Result<()> {
        let json = self.export_bytes()?;
        std::fs::write(path, json).map_err(|e| invalid(format!("couldn't write the stamps: {e}")))
    }

    /// All the library's stamps as one file's contents.
    pub fn export_bytes(&self) -> Result<Vec<u8>> {
        let stamps = self
            .stamps
            .iter()
            .map(|s| Exported {
                label: s.label.clone(),
                design: s.design.clone(),
                png: match &s.design {
                    Design::Image { png, .. } => Some(crate::util::b64::encode(png)),
                    _ => None,
                },
            })
            .collect();
        serde_json::to_vec_pretty(&Export { version: 1, stamps }).map_err(|e| invalid(e.to_string()))
    }

    /// The stamps in an exported file added (those already here, the same, skipped); how many.
    pub fn import(&mut self, path: &Path) -> Result<usize> {
        let bytes = std::fs::read(path).map_err(|e| invalid(format!("couldn't read the stamps: {e}")))?;
        self.import_bytes(&bytes)
    }

    /// `import` from an exported file's contents.
    pub fn import_bytes(&mut self, bytes: &[u8]) -> Result<usize> {
        if bytes.len() > 200 << 20 {
            return Err(invalid("that file is too large to be stamps"));
        }
        let ex: Export = serde_json::from_slice(bytes).map_err(|_| invalid("that isn't a stamps file"))?;
        if ex.version != 1 {
            return Err(invalid("that stamps file is from a newer version"));
        }
        let mut added = 0;
        for e in ex.stamps.into_iter().take(MAX_STAMPS) {
            let mut design = e.design;
            if let Design::Image { png, .. } = &mut design {
                let Some(b) = e.png.as_deref().and_then(crate::util::b64::decode).filter(|b| b.len() <= MAX_PNG && sign::decode_png(b).is_ok()) else { continue };
                *png = b;
            }
            if self.stamps.iter().any(|s| s.label == e.label && s.design == design) {
                continue;
            }
            if self.add(&e.label, design).is_ok() {
                added += 1;
            }
        }
        Ok(added)
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn default_label(d: &Design) -> String {
    match d {
        Design::Standard(s) => s.id().to_string(),
        Design::Words { text, .. } => text.lines().next().unwrap_or("").chars().take(40).collect(),
        Design::Image { .. } => "Image".into(),
    }
}

fn make_dir(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir).map_err(|e| invalid(format!("couldn't make the stamps' folder: {e}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

/// Written whole or not at all, readable by this user only.
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes).map_err(|e| invalid(format!("couldn't keep the stamps: {e}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path).map_err(|e| invalid(format!("couldn't keep the stamps: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stamp's words have a face to be drawn in where the system gives none (the browser's
    /// build, which has no system fonts): the bundled bold sans, and they draw from it.
    #[test]
    fn a_stamp_draws_without_the_systems_fonts() {
        let mut faces = faces_from("APPROVED", &[]);
        assert!(faces.list.first().is_some_and(|f| "APPROVED".chars().all(|c| f.has(c))), "no face of our own for a stamp's words");
        let (outlines, width) = outline("APPROVED", TITLE, 0.0, &mut faces).unwrap();
        assert!(!outlines.is_empty() && width > 0.0);
        // Still one face: nothing was asked of the system.
        assert_eq!(faces.list.len(), 1);
    }
}
