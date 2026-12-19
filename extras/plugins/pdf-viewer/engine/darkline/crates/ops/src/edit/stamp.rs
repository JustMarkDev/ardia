//! Text stamps: watermarks, headers and footers, page and Bates numbers. Drawn with a standard
//! font (no embedding), placed in page space so they sit the same way on rotated pages.

use super::images::fmt;
use super::{EditDoc, PageGeom};
use crate::pdf::{Data, Dict, Obj, Ref, StreamObj};
use crate::util::invalid;
use kurbo::Affine;
use reader_core::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum StampFont {
    Helvetica,
    HelveticaBold,
    Courier,
    CourierBold,
}

impl StampFont {
    fn base(self) -> &'static [u8] {
        match self {
            StampFont::Helvetica => b"Helvetica",
            StampFont::HelveticaBold => b"Helvetica-Bold",
            StampFont::Courier => b"Courier",
            StampFont::CourierBold => b"Courier-Bold",
        }
    }
    /// Advance width of a WinAnsi code, in 1/1000 em.
    fn width(self, c: u8) -> f64 {
        const HELV: [u16; 95] = [
            278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667,
            667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500,
            556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
        ];
        const HELV_BOLD: [u16; 95] = [
            278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 333, 333, 584, 584, 584, 611, 975, 722,
            722, 722, 722, 667, 611, 778, 722, 278, 556, 722, 611, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 333, 278, 333, 584, 556, 333, 556, 611, 556,
            611, 556, 333, 611, 611, 278, 278, 556, 278, 889, 611, 611, 611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, 389, 280, 389, 584,
        ];
        match self {
            StampFont::Courier | StampFont::CourierBold => 600.0,
            f => {
                let t = if f == StampFont::Helvetica { &HELV } else { &HELV_BOLD };
                if (32..127).contains(&c) { t[(c - 32) as usize] as f64 } else { 556.0 }
            }
        }
    }
}

/// Advance width (1/1000 em) of a WinAnsi code in one of the standard fonts, by base font name;
/// None for the others.
pub(crate) fn standard_width(base: &[u8], code: u8) -> Option<f64> {
    use hayro_font::StandardFont as S;
    let b = String::from_utf8_lossy(base);
    let b = b.split('+').next_back().unwrap_or("");
    let font = match b {
        "Helvetica" | "Helvetica-Oblique" | "Arial" | "ArialMT" | "Arial-ItalicMT" => StampFont::Helvetica,
        "Helvetica-Bold" | "Helvetica-BoldOblique" | "Arial-BoldMT" | "Arial,Bold" => StampFont::HelveticaBold,
        x if x.starts_with("Courier") => StampFont::Courier,
        _ => {
            let s = match b {
                "Times-Roman" => S::TimesRoman,
                "Times-Bold" => S::TimesBold,
                "Times-Italic" => S::TimesItalic,
                "Times-BoldItalic" => S::TimesBoldItalic,
                "Symbol" => S::Symbol,
                "ZapfDingbats" => S::ZapfDingBats,
                _ => return None,
            };
            // A code without a glyph advances nothing, as the renderer draws it.
            return Some(s.win_ansi_width(code).unwrap_or(0.0) as f64);
        }
    };
    Some(font.width(code))
}

/// Where on the page a stamp sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Anchor {
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl Anchor {
    pub fn parse(s: &str) -> Option<Anchor> {
        Some(match s.to_ascii_lowercase().replace(['_', ' '], "-").as_str() {
            "top-left" => Anchor::TopLeft,
            "top" | "top-center" => Anchor::Top,
            "top-right" => Anchor::TopRight,
            "left" => Anchor::Left,
            "center" | "centre" | "middle" => Anchor::Center,
            "right" => Anchor::Right,
            "bottom-left" => Anchor::BottomLeft,
            "bottom" | "bottom-center" => Anchor::Bottom,
            "bottom-right" => Anchor::BottomRight,
            _ => return None,
        })
    }
    /// Horizontal and vertical alignment: 0 start, 1 middle, 2 end.
    fn align(self) -> (u8, u8) {
        match self {
            Anchor::TopLeft => (0, 0),
            Anchor::Top => (1, 0),
            Anchor::TopRight => (2, 0),
            Anchor::Left => (0, 1),
            Anchor::Center => (1, 1),
            Anchor::Right => (2, 1),
            Anchor::BottomLeft => (0, 2),
            Anchor::Bottom => (1, 2),
            Anchor::BottomRight => (2, 2),
        }
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct StampSpec {
    pub font: StampFont,
    pub size: f64,
    /// RGB, 0..1.
    pub color: [f64; 3],
    pub opacity: f64,
    /// Degrees, counter-clockwise as seen on the page.
    pub rotate: f64,
    pub anchor: Anchor,
    /// Distance from the page edge, points.
    pub margin: f64,
    /// Extra offset in page space (x right, y down).
    pub offset: (f64, f64),
    /// Draw beneath the page content instead of over it.
    pub under: bool,
    /// A font file or system family to set the text in instead of `font` (kept for callers that
    /// only have a standard font name).
    #[serde(default)]
    pub face: Option<super::fonts::FontSpec>,
    /// Where the text's top-left corner goes, page space: it sets the anchor, margin and offset
    /// aside (`--at x,y`).
    #[serde(default)]
    pub origin: Option<[f64; 2]>,
    /// Invisible text (`3 Tr`): found and searched, drawing nothing. Over a scan it names what the
    /// picture shows.
    #[serde(default)]
    pub invisible: bool,
    /// Extra space between characters, points (`Tc`).
    #[serde(default)]
    pub letter_spacing: f64,
    /// An optional content group (layer) the stamp belongs to.
    #[serde(default)]
    pub ocg: Option<Ref>,
    /// Marked-content artifact subtype (`Watermark`, `Header`, `Footer`).
    #[serde(default)]
    pub artifact_subtype: Option<String>,
}

/// A character's code in WinAnsi (what the standard Type 1 fonts take), where it has one.
pub(crate) fn win_ansi_code(c: char) -> Option<u8> {
    Some(match c as u32 {
        0x20..=0x7E | 0xA0..=0xFF => c as u8,
        0x20AC => 0x80,
        0x2022 => 0x95,
        0x2013 => 0x96,
        0x2014 => 0x97,
        0x2018 => 0x91,
        0x2019 => 0x92,
        0x201C => 0x93,
        0x201D => 0x94,
        0x2026 => 0x85,
        0x2122 => 0x99,
        _ => return None,
    })
}

/// Text as WinAnsi bytes (what the standard fonts can show).
pub(crate) fn win_ansi(s: &str) -> Result<Vec<u8>> {
    s.chars()
        .map(|c| win_ansi_code(c).ok_or_else(|| invalid(format!("`{c}` can't be drawn with the standard fonts; stamps support Latin-1 text"))))
        .collect()
}

pub(crate) fn pdf_string(b: &[u8]) -> String {
    let mut s = String::from("(");
    for &c in b {
        match c {
            b'(' | b')' | b'\\' => {
                s.push('\\');
                s.push(c as char);
            }
            0x20..=0x7E => s.push(c as char),
            _ => s.push_str(&format!("\\{c:03o}")),
        }
    }
    s.push(')');
    s
}

/// A new Flate-compressed stream object.
pub(crate) fn new_stream(d: &mut EditDoc, data: &[u8]) -> Ref {
    let mut dict = Dict::new();
    dict.set("Filter", Obj::name(b"FlateDecode"));
    d.add(Obj::Stream(Box::new(StreamObj { dict, data: Data::Bytes(crate::pdf::write::deflate(data, 6).into()) })))
}

/// Add `value` under a fresh name in resource category `cat` (`Font`, `ExtGState`, `XObject`,
/// `Properties` for optional content) of the page; changed objects go to the overlay. Returns the
/// name.
///
/// The page's resources are copied onto it before the name is added when they are an indirect
/// object or inherited from the page tree, so a page that shares them with another page (or with
/// its parent node) never changes that page's resources.
pub(crate) fn add_resource(d: &mut EditDoc, page: Ref, pd: &mut Dict, cat: &[u8], prefix: &str, value: Ref) -> String {
    let mut res = match pd.get(b"Resources").cloned() {
        Some(r) => d.resolve(&r).as_dict().cloned().unwrap_or_default(),
        None => d.inherited(page, b"Resources").map(|o| d.resolve(&o)).and_then(|o| o.as_dict().cloned()).unwrap_or_default(),
    };
    let mut cd = d.dget(&res, cat).and_then(|o| o.as_dict().cloned()).unwrap_or_default();
    // Already there (a resource dictionary another page added it to, inherited here)?
    if let Some((k, _)) = cd.iter().find(|(_, v)| v.as_ref() == Some(value)) {
        return String::from_utf8_lossy(k).into_owned();
    }
    let mut n = 0;
    let name = loop {
        let cand = format!("{prefix}{n}");
        if !cd.has(cand.as_bytes()) {
            break cand;
        }
        n += 1;
    };
    cd.set(name.as_bytes(), value);
    res.set(cat, Obj::Dict(cd));
    pd.set("Resources", Obj::Dict(res));
    name
}

/// Add content after (or before, `under`) the page's own, the original wrapped in q/Q.
pub(crate) fn add_content(d: &mut EditDoc, pd: &mut Dict, content: &[u8], under: bool) {
    let existing: Vec<Obj> = match pd.get(b"Contents").cloned() {
        Some(r @ Obj::Ref(_)) => match d.resolve(&r) {
            Obj::Array(a) => a,
            _ => vec![r],
        },
        Some(Obj::Array(a)) => a,
        _ => vec![],
    };
    let mut list = Vec::new();
    if under {
        list.push(Obj::Ref(new_stream(d, content)));
        list.extend(existing);
    } else {
        list.push(Obj::Ref(new_stream(d, b"q\n")));
        list.extend(existing);
        let mut tail = b"\nQ\n".to_vec();
        tail.extend_from_slice(content);
        list.push(Obj::Ref(new_stream(d, &tail)));
    }
    pd.set("Contents", Obj::Array(list));
}

/// A stamp's text on each of `pages` (0-based) of a `count`-page document: `{page}` (the page's
/// number), `{pages}` (the count), `{file}`/`{filename}`, `{title}` and `{date}` filled in.
pub fn stamp_labels_ex(text: &str, pages: &[usize], count: usize, file: &str, title: &str, date: &str) -> Vec<(usize, String)> {
    let title = if title.is_empty() { file } else { title };
    pages
        .iter()
        .map(|&p| {
            (
                p,
                text.replace("{page}", &(p + 1).to_string())
                    .replace("{pages}", &count.to_string())
                    .replace("{file}", file)
                    .replace("{filename}", file)
                    .replace("{title}", title)
                    .replace("{date}", date),
            )
        })
        .collect()
}

/// A stamp's text on each of `pages` (0-based) of a `count`-page document: `{page}` (the page's
/// number), `{pages}` (the count) and `{file}` filled in.
pub fn stamp_labels(text: &str, pages: &[usize], count: usize, file: &str) -> Vec<(usize, String)> {
    stamp_labels_ex(text, pages, count, file, "", "")
}

/// The first `{...}` token that no stamp macro expands, with its braces.
pub fn unknown_macro(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            let Some(rel) = bytes[i + 1..].iter().position(|&b| b == b'}') else { break };
            let end = i + 1 + rel;
            let name = &text[i + 1..end];
            if !matches!(name, "date" | "page" | "pages" | "title" | "filename" | "file" | "n") {
                return Some(text[i..=end].to_string());
            }
            i = end + 1;
            continue;
        }
        i += 1;
    }
    None
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HeaderFooterSlot {
    pub anchor: Anchor,
    pub text: String,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct HeaderFooterSpec {
    pub slots: Vec<HeaderFooterSlot>,
    pub spec: StampSpec,
    pub date: String,
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub skip_first: bool,
    #[serde(default)]
    pub pages: Option<Vec<usize>>,
}

/// Add each header/footer slot to its pages, marked as a pagination artifact. Returns the number
/// of stamps placed.
pub fn header_footer(d: &mut EditDoc, hf: &HeaderFooterSpec) -> Result<usize> {
    let count = d.page_count();
    let targets: Vec<usize> = match &hf.pages {
        Some(pages) => pages.iter().copied().filter(|&p| !(hf.skip_first && p == 0)).collect(),
        None => (0..count).filter(|&p| !(hf.skip_first && p == 0)).collect(),
    };
    let mut placed = 0;
    for slot in &hf.slots {
        if slot.text.is_empty() {
            continue;
        }
        let items = stamp_labels_ex(&slot.text, &targets, count, &hf.file, &hf.title, &hf.date);
        if items.is_empty() {
            continue;
        }
        let mut spec = hf.spec.clone();
        spec.anchor = slot.anchor;
        spec.artifact_subtype = Some(
            match slot.anchor {
                Anchor::TopLeft | Anchor::Top | Anchor::TopRight => "Header",
                _ => "Footer",
            }
            .to_string(),
        );
        spec.face = Some(hf.spec.face.clone().unwrap_or(
            super::fonts::FontSpec::Standard(match hf.spec.font {
                StampFont::Helvetica => super::fonts::StandardFont::Helvetica,
                StampFont::HelveticaBold => super::fonts::StandardFont::HelveticaBold,
                StampFont::Courier => super::fonts::StandardFont::Courier,
                StampFont::CourierBold => super::fonts::StandardFont::CourierBold,
            }),
        ));
        placed += stamp(d, &items, &spec)?.len();
    }
    Ok(placed)
}

/// Page numbers, or Bates numbers (a prefix and a zero-padded number).
#[derive(Clone, Debug, PartialEq)]
pub struct Numbering {
    /// `{n}` the number, `{pages}` the page count, `{page}` the physical page.
    pub format: String,
    pub start: u64,
    /// Bates: the prefix and the digits of the number.
    pub bates: Option<(String, usize)>,
}

/// The labels `n` puts on `pages` (0-based, counted in that order) of a `count`-page document.
pub fn number_labels(n: &Numbering, pages: &[usize], count: usize) -> Vec<(usize, String)> {
    pages
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            let k = n.start + i as u64;
            let num = match &n.bates {
                Some((prefix, digits)) => format!("{prefix}{k:0digits$}"),
                None => k.to_string(),
            };
            (p, n.format.replace("{n}", &num).replace("{pages}", &count.to_string()).replace("{page}", &(p + 1).to_string()))
        })
        .collect()
}

/// The marked-content operators an artifact subtype wraps a stamp's content in.
fn artifact_markers(sub: Option<&str>) -> Option<(String, &'static str)> {
    let sub = sub?;
    let open = if sub == "Watermark" {
        "/Artifact << /Subtype /Watermark >> BDC\n".to_string()
    } else {
        format!("/Artifact << /Type /Pagination /Subtype /{sub} >> BDC\n")
    };
    Some((open, "EMC\n"))
}

/// Wrap the stream `super::fonts::draw_line` just appended (or prepended, `under`) in the page's
/// marked-content artifact operators, keeping the closing `Q` of the page's own content outside
/// the mark.
fn wrap_artifact_stream(d: &mut EditDoc, id: Ref, under: bool, open: &str, close: &str) {
    let Some(mut pd) = d.get_dict(id) else { return };
    let Some(Obj::Array(mut list)) = pd.get(b"Contents").cloned() else { return };
    let idx = if under { 0 } else { list.len().saturating_sub(1) };
    let Some(Obj::Ref(r)) = list.get(idx).cloned() else { return };
    let stored = match d.resolve(&Obj::Ref(r)) {
        Obj::Stream(s) => match &s.data {
            Data::Bytes(b) => b.to_vec(),
            Data::Shared { bytes, off, len } => bytes.as_ref().as_ref().get(*off..off + len).unwrap_or_default().to_vec(),
            Data::Source { .. } => return,
        },
        _ => return,
    };
    let mut decoded = Vec::new();
    if std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(&stored[..]), &mut decoded).is_err() {
        return;
    }
    // `add_content` prefixes the closing `Q` of the original content to the appended stream.
    let (lead, body): (&[u8], &[u8]) = if !under && decoded.starts_with(b"\nQ\n") {
        (&decoded[..3], &decoded[3..])
    } else {
        (&[], &decoded[..])
    };
    let mut wrapped = Vec::with_capacity(lead.len() + open.len() + body.len() + close.len());
    wrapped.extend_from_slice(lead);
    wrapped.extend_from_slice(open.as_bytes());
    wrapped.extend_from_slice(body);
    wrapped.extend_from_slice(close.as_bytes());
    let new = new_stream(d, &wrapped);
    list[idx] = Obj::Ref(new);
    pd.set("Contents", Obj::Array(list));
    d.set(id, Obj::Dict(pd));
}

/// Stamp `items` (0-based page, text) with `spec`. Returns each stamp's page-space box.
pub fn stamp(d: &mut EditDoc, items: &[(usize, String)], spec: &StampSpec) -> Result<Vec<[f64; 4]>> {
    if !(spec.size > 0.0 && spec.size < 2000.0) {
        return Err(invalid("the font size must be between 0 and 2000 points"));
    }
    // The standard-font path writes its font and opacity state once for every page; a caller's
    // face needs its subset per page (the page's resources are), which `fonts::draw_line` makes.
    let legacy = spec.face.is_none();
    let font_id = legacy.then(|| {
        let mut font = Dict::new();
        font.set("Type", Obj::name(b"Font"));
        font.set("Subtype", Obj::name(b"Type1"));
        font.set("BaseFont", Obj::name(spec.font.base()));
        font.set("Encoding", Obj::name(b"WinAnsiEncoding"));
        d.add(Obj::Dict(font))
    });
    let gs_id = (legacy && spec.opacity < 1.0).then(|| {
        let mut gs = Dict::new();
        gs.set("Type", Obj::name(b"ExtGState"));
        gs.set("ca", Obj::Real(spec.opacity.clamp(0.0, 1.0)));
        gs.set("CA", Obj::Real(spec.opacity.clamp(0.0, 1.0)));
        d.add(Obj::Dict(gs))
    });
    let artifact = artifact_markers(spec.artifact_subtype.as_deref());
    let mut boxes = Vec::new();
    for (i, (p, text)) in items.iter().enumerate() {
        d.relax(i);
        let id = d.page(*p)?;
        let size = spec.size;
        let bytes = legacy.then(|| win_ansi(text)).transpose()?;
        let spacing = if spec.letter_spacing.is_finite() { spec.letter_spacing } else { 0.0 };
        // Between the characters, not after the last: what the line's drawn width gains.
        let gaps = text.chars().count().saturating_sub(1) as f64 * spacing;
        let (w, cap, desc) = match &spec.face {
            Some(face) => {
                let w = super::fonts::measure(face, text, size)? + gaps;
                let (cap, desc) = super::fonts::vertical_metrics(face, size);
                (w, cap, desc)
            }
            None => {
                let bytes = bytes.as_ref().expect("read for the standard font");
                (bytes.iter().map(|&c| spec.font.width(c)).sum::<f64>() * size / 1000.0 + gaps, stamp_ascent(spec.font, size), stamp_descent(spec.font, size))
            }
        };
        let g = PageGeom::of(d, id);
        let (pw, ph) = g.size();
        let (ha, va) = spec.anchor.align();
        let m = spec.margin;
        let (ax, ay, dx, dy) = match spec.origin {
            // An explicit top-left: the text starts there, its cap below it.
            Some([x, y]) => (x, y, 0.0, cap),
            None => {
                let ax = [m, pw / 2.0, pw - m][ha as usize] + spec.offset.0;
                let ay = [m, ph / 2.0, ph - m][va as usize] + spec.offset.1;
                (ax, ay, [0.0, -w / 2.0, -w][ha as usize], [cap, cap / 2.0, -desc][va as usize])
            }
        };
        let local = Affine::translate((ax, ay)) * Affine::rotate(-spec.rotate.to_radians()) * Affine::translate((dx, dy));
        let corners = [(0.0, desc), (w, desc), (w, -cap), (0.0, -cap)].map(|(x, y)| local * kurbo::Point::new(x, y));
        boxes.push([
            corners.iter().map(|p| p.x).fold(f64::INFINITY, f64::min),
            corners.iter().map(|p| p.y).fold(f64::INFINITY, f64::min),
            corners.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max),
            corners.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max),
        ]);
        match (&spec.face, &bytes) {
            (Some(face), _) => {
                // The text starts where it did, turned about the anchor as before.
                let o = local * kurbo::Point::new(0.0, 0.0);
                let place = super::fonts::LinePlace {
                    origin: [o.x, o.y],
                    rotate: spec.rotate,
                    color: spec.color,
                    opacity: spec.opacity,
                    under: spec.under,
                    invisible: spec.invisible,
                    letter_spacing: spacing,
                    ocg: spec.ocg,
                };
                super::fonts::draw_line(d, id, face, text, size, &place)?;
                if let Some((open, close)) = &artifact {
                    wrap_artifact_stream(d, id, spec.under, open, close);
                }
            }
            (None, Some(bytes)) => {
                let mut pd = d.get_dict(id).ok_or_else(|| invalid("page object missing"))?;
                let fname = add_resource(d, id, &mut pd, b"Font", "RdrF", font_id.expect("made for the standard font"));
                let gs = match gs_id {
                    Some(g) => format!("/{} gs ", add_resource(d, id, &mut pd, b"ExtGState", "RdrGS", g)),
                    None => String::new(),
                };
                let oc = spec.ocg.map(|r| add_resource(d, id, &mut pd, b"Properties", "RdrOC", r));
                let layer = match &oc {
                    Some(n) => format!("/OC /{n} BDC "),
                    None => String::new(),
                };
                let layer_end = if oc.is_some() { "EMC " } else { "" };
                // A stamp's text state: its spacing, and invisible (drawn by nothing, read the same).
                // `Tc` is in unscaled text space, and the size baked into `Tm` multiplies it.
                let tc = if spacing != 0.0 && size > 0.0 { format!("{} Tc ", fmt(spacing / size)) } else { String::new() };
                let tr = if spec.invisible { "3 Tr " } else { "" };
                let tr_end = if spec.invisible { " 0 Tr" } else { "" };
                let [r, gg, b] = spec.color;
                let user = g.to_page().inverse() * local * Affine::new([size, 0.0, 0.0, -size, 0.0, 0.0]);
                let c = user.as_coeffs();
                let (a_open, a_close) = match &artifact {
                    Some((open, close)) => (open.as_str(), *close),
                    None => ("", ""),
                };
                let content = format!(
                    "{a_open}q {layer}{gs}{} {} {} rg BT /{fname} 1 Tf {tc}{tr}{} {} {} {} {} {} Tm {} Tj{tr_end} ET {layer_end}Q\n{a_close}",
                    fmt(r), fmt(gg), fmt(b), fmt(c[0]), fmt(c[1]), fmt(c[2]), fmt(c[3]), fmt(c[4]), fmt(c[5]), pdf_string(bytes)
                );
                add_content(d, &mut pd, content.as_bytes(), spec.under);
                d.set(id, Obj::Dict(pd));
            }
            (None, None) => unreachable!("the standard font's text was read"),
        }
    }
    Ok(boxes)
}

/// A standard stamp font's ascent (points at `size`).
fn stamp_ascent(font: StampFont, size: f64) -> f64 {
    match font {
        StampFont::Courier | StampFont::CourierBold => 0.57 * size,
        _ => 0.718 * size,
    }
}

/// A standard stamp font's descent (points at `size`).
fn stamp_descent(font: StampFont, size: f64) -> f64 {
    match font {
        StampFont::Courier | StampFont::CourierBold => 0.157 * size,
        _ => 0.207 * size,
    }
}
