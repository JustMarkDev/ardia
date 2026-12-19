//! Markup annotations: highlight, underline and strike-through on text, notes, freehand ink,
//! rectangles and arrows. They're written as standard PDF annotations with an appearance stream,
//! so every reader draws them as they look here, and read back, changed and removed. Page space
//! throughout (points from the displayed page's top-left, y down), as everywhere in the editor.

use super::scripts::Setter;
use super::{EditDoc, PageGeom, rect_of, rect_obj, real};
use crate::pdf::{Data, Dict, Obj, Ref, StreamObj};
use crate::util::{decode_text, encode_text, invalid};
use kurbo::{Affine, Point};
use reader_core::Result;
use std::fmt::Write;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Shape {
    /// Text marks: one page-space rectangle per line of marked text.
    Highlight(Vec<[f64; 4]>),
    Underline(Vec<[f64; 4]>),
    StrikeOut(Vec<[f64; 4]>),
    /// A note's icon, by its top-left corner (the note's text is the markup's `contents`).
    Note([f64; 2]),
    /// Freehand strokes.
    Ink(Vec<Vec<[f64; 2]>>),
    /// A rectangle's outline.
    Square([f64; 4]),
    /// An arrow from its tail to its head.
    Arrow([f64; 2], [f64; 2]),
    /// Freehand strokes with a pen's pressure: x, y and pressure 0..1 per point, the line's width
    /// there the markup's times it (a pencil's or stylus's). Written as ink, its pressures kept
    /// beside the standard `/InkList` so they read back.
    PressureInk(Vec<Vec<[f64; 3]>>),
    /// A text box: the markup's `contents` set in `rect`, wrapped at its width, `size` points
    /// high, in the markup's colour (Helvetica; letters it lacks in a font of the system's).
    /// `align`: 0 left, 1 centre, 2 right (`/Q`); `border_color` and `fill_color` draw its frame
    /// and its background.
    FreeText {
        rect: [f64; 4],
        size: f64,
        #[serde(default)]
        align: Option<u8>,
        #[serde(default)]
        border_color: Option<[f64; 3]>,
        #[serde(default)]
        fill_color: Option<[f64; 3]>,
        /// The font its text is set in; none is Helvetica.
        #[serde(default)]
        font: Option<super::fonts::FontSpec>,
    },
    /// A squiggly underline over each line of marked text.
    Squiggly(Vec<[f64; 4]>),
    /// An ellipse inscribed in the rectangle.
    Circle([f64; 4]),
    /// A line from `from` to `to`, with an ending at either end.
    Line { from: [f64; 2], to: [f64; 2], start_end: LineEnding, end_end: LineEnding },
    /// A closed polygon.
    Polygon(Vec<[f64; 2]>),
    /// An open polyline.
    PolyLine(Vec<[f64; 2]>),
    /// An insertion caret (`/Caret`), an inverted V at its rectangle's top.
    Caret([f64; 4]),
}

/// What a line's end draws (`/LE`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum LineEnding {
    #[default]
    None,
    OpenArrow,
    ClosedArrow,
    Square,
    Circle,
    Diamond,
    Butt,
    Slash,
}

impl LineEnding {
    /// One of the names the PDF spec gives, or `none`.
    pub fn parse(s: &str) -> Option<LineEnding> {
        Some(match s.to_ascii_lowercase().replace(['-', '_'], "").as_str() {
            "none" => LineEnding::None,
            "openarrow" => LineEnding::OpenArrow,
            "closedarrow" | "arrow" => LineEnding::ClosedArrow,
            "square" => LineEnding::Square,
            "circle" => LineEnding::Circle,
            "diamond" => LineEnding::Diamond,
            "butt" => LineEnding::Butt,
            "slash" => LineEnding::Slash,
            _ => return None,
        })
    }

    fn name(self) -> &'static [u8] {
        match self {
            LineEnding::None => b"None",
            LineEnding::OpenArrow => b"OpenArrow",
            LineEnding::ClosedArrow => b"ClosedArrow",
            LineEnding::Square => b"Square",
            LineEnding::Circle => b"Circle",
            LineEnding::Diamond => b"Diamond",
            LineEnding::Butt => b"Butt",
            LineEnding::Slash => b"Slash",
        }
    }
}

impl Shape {
    /// The shape moved by `d` (page space); none for text marks, which belong to their text.
    pub fn shifted(&self, d: [f64; 2]) -> Option<Shape> {
        let p = |q: &[f64; 2]| [q[0] + d[0], q[1] + d[1]];
        let r = |q: &[f64; 4]| [q[0] + d[0], q[1] + d[1], q[2] + d[0], q[3] + d[1]];
        Some(match self {
            Shape::Highlight(_) | Shape::Underline(_) | Shape::StrikeOut(_) | Shape::Squiggly(_) => return None,
            Shape::Note(at) => Shape::Note(p(at)),
            Shape::Ink(st) => Shape::Ink(st.iter().map(|s| s.iter().map(p).collect()).collect()),
            Shape::Square(q) => Shape::Square(r(q)),
            Shape::Circle(q) => Shape::Circle(r(q)),
            Shape::Caret(q) => Shape::Caret(r(q)),
            Shape::Arrow(a, b) => Shape::Arrow(p(a), p(b)),
            Shape::Line { from, to, start_end, end_end } => Shape::Line { from: p(from), to: p(to), start_end: *start_end, end_end: *end_end },
            Shape::Polygon(pts) => Shape::Polygon(pts.iter().map(p).collect()),
            Shape::PolyLine(pts) => Shape::PolyLine(pts.iter().map(p).collect()),
            Shape::PressureInk(st) => Shape::PressureInk(st.iter().map(|s| s.iter().map(|q| [q[0] + d[0], q[1] + d[1], q[2]]).collect()).collect()),
            Shape::FreeText { rect, size, align, border_color, fill_color, font } => {
                Shape::FreeText { rect: r(rect), size: *size, align: *align, border_color: *border_color, fill_color: *fill_color, font: font.clone() }
            }
        })
    }

    /// The shape stretched from rectangle `from` to `to` (page space): its points mapped across;
    /// none for text marks and notes (a note's icon keeps its size: it moves to `to`'s corner).
    pub fn fitted(&self, from: [f64; 4], to: [f64; 4]) -> Option<Shape> {
        let (fw, fh) = ((from[2] - from[0]).max(1e-6), (from[3] - from[1]).max(1e-6));
        let (sx, sy) = ((to[2] - to[0]) / fw, (to[3] - to[1]) / fh);
        let m = |q: &[f64; 2]| [to[0] + (q[0] - from[0]) * sx, to[1] + (q[1] - from[1]) * sy];
        let r = |q: &[f64; 4]| {
            let (a, b) = (m(&[q[0], q[1]]), m(&[q[2], q[3]]));
            [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])]
        };
        Some(match self {
            Shape::Highlight(_) | Shape::Underline(_) | Shape::StrikeOut(_) | Shape::Squiggly(_) | Shape::Note(_) => return None,
            Shape::Ink(st) => Shape::Ink(st.iter().map(|s| s.iter().map(m).collect()).collect()),
            Shape::Square(q) => Shape::Square(r(q)),
            Shape::Circle(q) => Shape::Circle(r(q)),
            Shape::Caret(q) => Shape::Caret(r(q)),
            Shape::Arrow(a, b) => Shape::Arrow(m(a), m(b)),
            Shape::Line { from, to, start_end, end_end } => Shape::Line { from: m(from), to: m(to), start_end: *start_end, end_end: *end_end },
            Shape::Polygon(pts) => Shape::Polygon(pts.iter().map(m).collect()),
            Shape::PolyLine(pts) => Shape::PolyLine(pts.iter().map(m).collect()),
            Shape::PressureInk(st) => Shape::PressureInk(st.iter().map(|s| s.iter().map(|q| {
                let p = m(&[q[0], q[1]]);
                [p[0], p[1], q[2]]
            }).collect()).collect()),
            Shape::FreeText { rect, size, align, border_color, fill_color, font } => {
                Shape::FreeText { rect: r(rect), size: *size, align: *align, border_color: *border_color, fill_color: *fill_color, font: font.clone() }
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Markup {
    pub shape: Shape,
    /// RGB, 0..1.
    pub color: [f64; 3],
    /// 0..1: highlights are usually translucent, the rest opaque.
    pub opacity: f64,
    /// Line width in points, for ink, rectangles and arrows (text marks take theirs from the
    /// text's height).
    pub width: f64,
    pub contents: Option<String>,
    /// The interior colour of squares, circles, polygons and lines (`/IC`), RGB 0..1.
    #[serde(default)]
    pub fill_color: Option<[f64; 3]>,
    /// A dash pattern in points (`/BS /D`), empty for a solid line.
    #[serde(default)]
    pub dash: Vec<f64>,
    /// `/T`: who made it.
    #[serde(default)]
    pub author: Option<String>,
    /// `/Subj`: its subject.
    #[serde(default)]
    pub subject: Option<String>,
    /// `/IRT`: the annotation this one replies to, with `/RT /R`.
    #[serde(default)]
    pub in_reply_to: Option<Ref>,
    /// `/F`'s flags; left out, an edit keeps the flags the annotation has (4: print).
    #[serde(default)]
    pub flags: Option<u32>,
    /// `/OC`: the layer it belongs to.
    #[serde(default)]
    pub ocg: Option<Ref>,
    /// `/Open`: a note's popup starts open.
    #[serde(default)]
    pub open: bool,
    /// Where it goes in the page's annotation list, when adding it.
    #[serde(default)]
    pub insert_at: Option<usize>,
}

impl Default for Markup {
    fn default() -> Self {
        Self {
            shape: Shape::Note([0.0, 0.0]),
            color: [0.0; 3],
            opacity: 1.0,
            width: 1.0,
            contents: None,
            fill_color: None,
            dash: Vec::new(),
            author: None,
            subject: None,
            in_reply_to: None,
            flags: None,
            ocg: None,
            open: false,
            insert_at: None,
        }
    }
}

/// An annotation on a page, as the editor sees it.
#[derive(Clone, Debug)]
pub struct PageAnnot {
    pub annot: Ref,
    pub subtype: String,
    /// Its rectangle, in page space.
    pub rect: [f64; 4],
    /// What it is, for the kinds the editor makes (any other kind can only be removed).
    pub markup: Option<Markup>,
}

/// A note icon's side, in points.
pub const NOTE: f64 = 20.0;

/// A unique name (`/NM`) and the current time as a PDF date, for a new annotation's operation.
/// They live in the operation, so undo and redo rebuild the same objects.
pub fn stamp() -> (String, String) {
    let mut b = [0u8; 8];
    let _ = getrandom::fill(&mut b);
    (format!("reader-{}", b.iter().map(|x| format!("{x:02x}")).collect::<String>()), super::pages::now_pdf_date())
}

/// A PDF date string from one a caller gave: `D:20240102030405Z` stays as it is, and an ISO
/// date or date-time (`2024-01-02`, `2024-01-02T03:04:05Z`, `2024-01-02 03:04:05+01:00`) becomes
/// one. Text that isn't a date is written as it came, so a caller's own date format survives.
pub fn pdf_date(s: &str) -> String {
    let t = s.trim();
    if t.is_empty() || t.starts_with("D:") {
        return t.to_string();
    }
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.len() < 4 {
        return t.to_string();
    }
    let num = |from: usize, len: usize| -> Option<u32> { t.get(from..from + len).and_then(|x| x.parse().ok()) };
    let sep = t.get(4..5).map(str::to_string).unwrap_or_default();
    if !matches!(sep.as_str(), "-" | "." | "/" | "") {
        return t.to_string();
    }
    let year = num(0, 4);
    let month = num(5, 2).or_else(|| num(4, 2));
    let day = num(8, 2).or_else(|| num(6, 2));
    let (Some(y), Some(m), Some(d)) = (year, month, day) else { return t.to_string() };
    let mut out = format!("D:{y:04}{m:02}{d:02}");
    if let Some(at) = t.find(['T', ' ']) {
        let rest = &t[at + 1..];
        if let Some(h) = rest.get(0..2).and_then(|x| x.parse::<u32>().ok()) {
            let mi = rest.get(3..5).and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
            let se = rest.get(6..8).and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
            out.push_str(&format!("{h:02}{mi:02}{se:02}"));
        }
        if rest.ends_with('Z') {
            out.push('Z');
        } else if let Some(i) = rest.find(['+', '-']) {
            let zone = &rest[i..];
            let sign = &zone[..1];
            let zh = zone.get(1..3).and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
            let zm = zone.get(4..6).and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
            out.push_str(&format!("{sign}{zh:02}'{zm:02}'"));
        }
    }
    out
}

/// The bits of an annotation's `/F` (ISO 32000-1 Table 165), by the names reports use.
pub const ANNOT_FLAGS: [(&str, u32); 10] = [
    ("invisible", 1),
    ("hidden", 2),
    ("print", 4),
    ("no_zoom", 8),
    ("no_rotate", 16),
    ("no_view", 32),
    ("read_only", 64),
    ("locked", 128),
    ("toggle_no_view", 256),
    ("locked_contents", 512),
];

/// `/F` from flag names (`hidden,print`, `hidden print`, `hidden|print`), a number, or both.
pub fn parse_annot_flags(s: &str) -> Result<u32> {
    let mut out = 0u32;
    for part in s.split([',', ' ', '|', '+', ';']).map(str::trim).filter(|p| !p.is_empty()) {
        if let Ok(n) = part.parse::<u32>() {
            out |= n;
            continue;
        }
        let key = part.to_ascii_lowercase().replace('-', "_");
        let bit = ANNOT_FLAGS.iter().find(|(name, _)| *name == key).map(|(_, b)| *b).ok_or_else(|| {
            invalid(format!("no annotation flag `{part}`: {}", ANNOT_FLAGS.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ")))
        })?;
        out |= bit;
    }
    Ok(out)
}

/// The names of `/F`'s set bits.
pub fn flag_names(f: u32) -> Vec<&'static str> {
    ANNOT_FLAGS.iter().filter(|(_, b)| f & *b != 0).map(|(n, _)| *n).collect()
}

/// A standard font's resource name in an annotation's appearance, so text boxes on one
/// annotation's resources don't collide (`Helv` is the default, and what a reader without the
/// named font falls back to).
fn standard_resource(f: super::fonts::StandardFont) -> &'static str {
    use super::fonts::StandardFont as F;
    match f {
        F::Helvetica => "Helv",
        F::HelveticaBold => "HeBo",
        F::HelveticaOblique => "HeOb",
        F::HelveticaBoldOblique => "HeBO",
        F::TimesRoman => "TiRo",
        F::TimesBold => "TiBo",
        F::TimesItalic => "TiIt",
        F::TimesBoldItalic => "TiBI",
        F::Courier => "Cour",
        F::CourierBold => "CoBo",
        F::CourierOblique => "CoOb",
        F::CourierBoldOblique => "CoBO",
        F::Symbol => "Symb",
        F::ZapfDingbats => "Zapf",
    }
}

fn standard_by_resource(name: &str) -> Option<super::fonts::StandardFont> {
    use super::fonts::StandardFont as F;
    Some(match name {
        "Helv" => F::Helvetica,
        "HeBo" => F::HelveticaBold,
        "HeOb" => F::HelveticaOblique,
        "HeBO" => F::HelveticaBoldOblique,
        "TiRo" => F::TimesRoman,
        "TiBo" => F::TimesBold,
        "TiIt" => F::TimesItalic,
        "TiBI" => F::TimesBoldItalic,
        "Cour" => F::Courier,
        "CoBo" => F::CourierBold,
        "CoOb" => F::CourierOblique,
        "CoBO" => F::CourierBoldOblique,
        "Symb" => F::Symbol,
        "Zapf" => F::ZapfDingbats,
        _ => return None,
    })
}

/// A standard font's code for a character (Symbol's and ZapfDingbats' own encodings are the
/// character's code).
fn standard_code(f: super::fonts::StandardFont, c: char) -> Option<u8> {
    if f.own_encoding() {
        ('\u{20}'..='\u{ff}').contains(&c).then_some(c as u8)
    } else {
        super::stamp::win_ansi_code(c)
    }
}

/// A standard font's width for a code, or 556 for one it lacks.
fn standard_width(f: super::fonts::StandardFont, c: u8) -> f64 {
    let w = f.width(c);
    if w > 0.0 { w } else { 556.0 }
}

/// Offer a text box's font face to its setter (a font file's, or a system family's).
fn seed_text_font(set: &mut Setter, font: &super::fonts::FontSpec) -> Result<()> {
    use super::fonts::FontSpec;
    match font {
        FontSpec::Standard(_) => Ok(()),
        FontSpec::Embedded { bytes, index, .. } => {
            let data: std::sync::Arc<dyn AsRef<[u8]> + Send + Sync> = bytes.clone();
            if set.seed(data, *index) {
                Ok(())
            } else {
                Err(unsupported("that font can't be embedded: its licence forbids it, or it has no outlines"))
            }
        }
        FontSpec::System(name) => {
            let (data, index) = reader_core::fonts::family(name, false, false)
                .ok_or_else(|| unsupported(&format!("no font family {name:?} is installed here, or this build has no system fonts: give a font file instead")))?;
            if set.seed(data, index) {
                Ok(())
            } else {
                Err(unsupported(&format!("the system font {name:?} can't be embedded")))
            }
        }
    }
}

fn subtype(s: &Shape) -> &'static [u8] {
    match s {
        Shape::Highlight(_) => b"Highlight",
        Shape::Underline(_) => b"Underline",
        Shape::StrikeOut(_) => b"StrikeOut",
        Shape::Squiggly(_) => b"Squiggly",
        Shape::Note(_) => b"Text",
        Shape::Ink(_) => b"Ink",
        Shape::Square(_) => b"Square",
        Shape::Circle(_) => b"Circle",
        Shape::Arrow(..) => b"Line",
        Shape::Line { .. } => b"Line",
        Shape::Polygon(_) => b"Polygon",
        Shape::PolyLine(_) => b"PolyLine",
        Shape::Caret(_) => b"Caret",
        Shape::PressureInk(_) => b"Ink",
        Shape::FreeText { .. } => b"FreeText",
    }
}

/// A pressure's share of the line's width: a light touch still draws.
fn pressed(p: f64) -> f64 {
    if p.is_finite() { p.clamp(0.1, 1.0) } else { 1.0 }
}

/// Space between a text box's edge and its text, in points.
const TEXT_PAD: f64 = 2.0;

/// `text` broken into lines at `size` points no wider than `width` (a word wider than the line is
/// broken where it must be): in Helvetica, what it lacks in a font of the system's (`set`).
fn wrap(set: &mut Setter, text: &str, size: f64, width: f64) -> Result<Vec<String>> {
    let mut w = |s: &str| set.line(s).map(|l| l.width * size / 1000.0).map_err(no_font);
    let mut lines = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        for word in para.split(' ') {
            let cand = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if w(&cand)? <= width || line.is_empty() && w(word)? <= width {
                line = cand;
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            // A word longer than the line, broken by characters.
            for c in word.chars() {
                if !line.is_empty() && w(&format!("{line}{c}"))? > width {
                    lines.push(std::mem::take(&mut line));
                }
                line.push(c);
            }
        }
        lines.push(line);
    }
    Ok(lines)
}

/// A text box as it will be drawn, worked out while it's typed (`text_box_preview`).
#[derive(Clone, Debug, Default)]
pub struct TextBoxPreview {
    /// Each glyph's outline, in page space.
    pub glyphs: Vec<kurbo::BezPath>,
    pub lines: Vec<TextBoxLine>,
    /// How wide its widest line and how tall its lines are, its padding included (points): the
    /// box that just holds the text.
    pub width: f64,
    pub height: f64,
}

/// A line of a text box: the characters of the text it shows (`start..end`, a character range;
/// the space a line breaks at belongs to neither), its top and bottom (page space), and where
/// the caret goes before each of its characters and after the last (x, page space).
#[derive(Clone, Debug, Default)]
pub struct TextBoxLine {
    pub start: usize,
    pub end: usize,
    pub top: f64,
    pub bottom: f64,
    pub carets: Vec<f64>,
}

/// `text` set in a text box at `rect` (page space), `size` points high, as `appearance` draws
/// it: the same lines, glyphs and places, so a box typed in place looks the same once it's saved.
/// Fails on a character no font has, as saving would.
pub fn text_box_preview(text: &str, rect: [f64; 4], size: f64) -> Result<TextBoxPreview> {
    let mut set = Setter::new(text, &helvetica, &helvetica_width, None);
    let lines = wrap(&mut set, text, size, rect[2] - rect[0] - 2.0 * TEXT_PAD)?;
    let cache = hayro_font::FontCache::new();
    let helv = helvetica_font(&cache);
    let base = |c: u8| match helv.as_ref()?.glyph(helv.as_ref()?.map_code(c as u32), c as u32) {
        hayro_font::FontGlyph::Outline(g) => Some(g.outline()),
        _ => None,
    };
    let em = size / 1000.0;
    let chars: Vec<char> = text.chars().collect();
    let mut p = TextBoxPreview { height: lines.len() as f64 * size * 1.2 + 2.0 * TEXT_PAD, ..Default::default() };
    let mut at = 0;
    let mut widest: f64 = 0.0;
    for (i, l) in lines.iter().enumerate() {
        // Where the line starts in the text: after the line break or the space it wrapped at.
        let n = l.chars().count();
        let starts = |k: usize| k + n <= chars.len() && chars[k..k + n].iter().copied().eq(l.chars());
        if i > 0 && (chars.get(at) == Some(&'\n') || !starts(at) && chars.get(at) == Some(&' ')) {
            at += 1;
        }
        let (x0, top) = (rect[0] + TEXT_PAD, rect[1] + TEXT_PAD + i as f64 * size * 1.2);
        let baseline = top + size * 0.8;
        let line = set.line(l).map_err(no_font)?;
        widest = widest.max(line.width * em);
        let placed = set.placed(&line, &base);
        let to_page = Affine::translate((x0, baseline)) * Affine::scale_non_uniform(em, -em);
        p.glyphs.extend(placed.iter().filter_map(|g| g.outline.as_ref().map(|o| to_page * o.clone())));
        // A caret before each character: where its glyph starts (a cluster's characters share
        // its advance); after the last, where the line ends.
        let mut carets = Vec::with_capacity(n + 1);
        for (k, g) in placed.iter().enumerate().filter(|(_, g)| g.chars > 0) {
            let next = placed[k + 1..].iter().find(|g| g.chars > 0).map_or(line.width, |g| g.x);
            carets.extend((0..g.chars).map(|j| x0 + (g.x + (next - g.x) * j as f64 / g.chars as f64) * em));
        }
        carets.truncate(n);
        while carets.len() < n {
            carets.push(x0 + line.width * em);
        }
        carets.push(x0 + line.width * em);
        p.lines.push(TextBoxLine { start: at, end: at + n, top, bottom: top + size * 1.2, carets });
        at += n;
    }
    p.width = widest + 2.0 * TEXT_PAD;
    Ok(p)
}

/// The characters of `text` no font on this system has for a text box, each once, in the order
/// they first come: what `text_box_preview` and saving refuse.
pub fn text_box_unset(text: &str) -> Vec<char> {
    let mut set = Setter::new(text, &helvetica, &helvetica_width, None);
    let mut out = Vec::new();
    for c in text.chars().filter(|&c| c != '\n') {
        if !out.contains(&c) && !set.can(c) {
            out.push(c);
        }
    }
    out
}

/// Helvetica as a text box's appearance names it (WinAnsi-encoded, not embedded), as the renderer
/// draws it: its glyphs' outlines for the preview.
fn helvetica_font<'a>(cache: &hayro_font::FontCache<'a>) -> Option<hayro_font::Font<'a>> {
    let bytes: &'static [u8] = b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>> BX";
    let mut ops = hayro_interpret::hayro_syntax::content::UntypedIter::new(bytes);
    let dict = match ops.next()?.operands().next()? {
        hayro_interpret::hayro_syntax::object::Object::Dict(d) => d,
        _ => return None,
    };
    cache.font(dict, &super::text::resolver(), &super::text::cmaps())
}

/// A text box's letters in Helvetica (Windows-1252's), and their widths.
fn helvetica(c: char) -> Option<u8> {
    super::stamp::win_ansi(&c.to_string()).ok().and_then(|b| b.first().copied())
}

fn helvetica_width(c: u8) -> f64 {
    super::stamp::standard_width(b"Helvetica", c).unwrap_or(556.0)
}

fn no_font(c: char) -> reader_core::Error {
    unsupported(&format!("no font on this system has {c:?} (U+{:04X}) for a text box", c as u32))
}

fn unsupported(why: &str) -> reader_core::Error {
    reader_core::Error::new(reader_core::ErrorKind::Unsupported, why)
}

fn head_len(w: f64) -> f64 {
    (w * 4.0).max(8.0)
}

/// The page-space area a markup draws in.
pub fn bounds(m: &Markup) -> [f64; 4] {
    let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    let mut add = |p: [f64; 2]| {
        b = [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])];
    };
    let pad = match &m.shape {
        Shape::Highlight(rs) | Shape::Underline(rs) | Shape::StrikeOut(rs) | Shape::Squiggly(rs) => {
            rs.iter().for_each(|r| {
                add([r[0], r[1]]);
                add([r[2], r[3]]);
            });
            1.0
        }
        Shape::Note(at) => {
            add(*at);
            add([at[0] + NOTE, at[1] + NOTE]);
            0.0
        }
        Shape::Ink(strokes) => {
            strokes.iter().flatten().for_each(|p| add(*p));
            m.width / 2.0 + 1.0
        }
        // Exactly half the line: the outline's middle is the shape (read back that way).
        Shape::Square(r) | Shape::Circle(r) | Shape::Caret(r) => {
            add([r[0], r[1]]);
            add([r[2], r[3]]);
            m.width / 2.0
        }
        Shape::Arrow(a, h) => {
            add(*a);
            add(*h);
            head_len(m.width) + m.width
        }
        Shape::Line { from, to, .. } => {
            add(*from);
            add(*to);
            head_len(m.width) + m.width
        }
        Shape::Polygon(pts) | Shape::PolyLine(pts) => {
            pts.iter().for_each(|p| add(*p));
            m.width / 2.0 + 1.0
        }
        Shape::PressureInk(strokes) => {
            strokes.iter().flatten().for_each(|p| add([p[0], p[1]]));
            m.width / 2.0 + 1.0
        }
        Shape::FreeText { rect, .. } => {
            add([rect[0], rect[1]]);
            add([rect[2], rect[3]]);
            0.0
        }
    };
    [b[0] - pad, b[1] - pad, b[2] + pad, b[3] + pad]
}

fn empty(s: &Shape) -> bool {
    match s {
        Shape::Highlight(r) | Shape::Underline(r) | Shape::StrikeOut(r) | Shape::Squiggly(r) => r.is_empty(),
        Shape::Ink(s) => s.iter().all(|s| s.is_empty()),
        Shape::PressureInk(s) => s.iter().all(|s| s.is_empty()),
        Shape::FreeText { rect, size, .. } => !(rect[2] > rect[0] && rect[3] > rect[1] && *size > 0.0),
        Shape::Circle(r) | Shape::Caret(r) => !(r[2] > r[0] && r[3] > r[1]),
        Shape::Line { from, to, .. } => from[0] == to[0] && from[1] == to[1],
        Shape::Polygon(pts) => pts.len() < 3,
        Shape::PolyLine(pts) => pts.len() < 2,
        _ => false,
    }
}

/// The corners of a page-space rectangle, top-left, top-right, bottom-left, bottom-right (the
/// order writers use for QuadPoints).
fn corners(r: &[f64; 4]) -> [[f64; 2]; 4] {
    [[r[0], r[1]], [r[2], r[1]], [r[0], r[3]], [r[2], r[3]]]
}

/// What draws the markup, in user space (`u` maps page space to it), with `/G0` its opacity (and
/// its text box's font `base_font`, whose text reads upright as the page is shown).
fn appearance(m: &Markup, u: &dyn Fn([f64; 2]) -> [f64; 2], set: &mut Setter, base_font: &str) -> Result<String> {
    let mut s = String::from("/G0 gs\n");
    let [r, g, b] = m.color;
    let p = |s: &mut String, q: [f64; 2], op: &str| {
        let q = u(q);
        let _ = writeln!(s, "{:.2} {:.2} {op}", q[0], q[1]);
    };
    let path = |s: &mut String, pts: &[[f64; 2]], close: bool| {
        for (i, q) in pts.iter().enumerate() {
            p(s, *q, if i == 0 { "m" } else { "l" });
        }
        if close {
            s.push_str("h\n");
        }
    };
    match &m.shape {
        Shape::Highlight(rs) => {
            let _ = writeln!(s, "{r:.3} {g:.3} {b:.3} rg");
            for rect in rs {
                let [tl, tr, bl, br] = corners(rect);
                path(&mut s, &[tl, tr, br, bl], true);
            }
            s.push_str("f\n");
        }
        Shape::Underline(rs) | Shape::StrikeOut(rs) => {
            let _ = writeln!(s, "{r:.3} {g:.3} {b:.3} RG");
            for rect in rs {
                let h = rect[3] - rect[1];
                let y = if matches!(m.shape, Shape::Underline(_)) { rect[3] - h * 0.08 } else { (rect[1] + rect[3]) / 2.0 };
                let _ = writeln!(s, "{:.2} w", (h / 14.0).max(0.75));
                path(&mut s, &[[rect[0], y], [rect[2], y]], false);
                s.push_str("S\n");
            }
        }
        Shape::Squiggly(rs) => {
            let _ = writeln!(s, "{r:.3} {g:.3} {b:.3} RG");
            for rect in rs {
                let h = rect[3] - rect[1];
                let _ = writeln!(s, "{:.2} w", (h / 14.0).max(0.75));
                let amp = (h * 0.08).clamp(0.6, 1.5);
                let y = rect[3] - h * 0.12;
                let mut pts = Vec::new();
                let mut x = rect[0];
                let mut up = true;
                while x < rect[2] {
                    pts.push([x, y + if up { amp } else { -amp }]);
                    x += 2.0;
                    up = !up;
                }
                pts.push([rect[2], y]);
                path(&mut s, &pts, false);
                s.push_str("S\n");
            }
        }
        Shape::Note(at) => {
            // A page with a folded corner and three lines of text.
            let [x, y] = *at;
            let n = NOTE;
            let _ = writeln!(s, "{r:.3} {g:.3} {b:.3} rg 0.2 0.2 0.2 RG 0.6 w 1 j");
            path(&mut s, &[[x + 2.0, y + 1.0], [x + n - 6.0, y + 1.0], [x + n - 2.0, y + 5.0], [x + n - 2.0, y + n - 1.0], [x + 2.0, y + n - 1.0]], true);
            s.push_str("B\n");
            for k in 0..3 {
                let ly = y + 7.0 + 3.5 * k as f64;
                path(&mut s, &[[x + 5.0, ly], [x + n - 5.0, ly]], false);
            }
            s.push_str("S\n");
        }
        Shape::Ink(strokes) => {
            let _ = writeln!(s, "{r:.3} {g:.3} {b:.3} RG {:.2} w 1 J 1 j", m.width);
            for st in strokes.iter().filter(|st| !st.is_empty()) {
                // A single point is a dot: a zero-length round-capped segment.
                let pts: Vec<[f64; 2]> = if st.len() == 1 { vec![st[0], st[0]] } else { st.clone() };
                path(&mut s, &pts, false);
            }
            s.push_str("S\n");
        }
        Shape::Square(rect) => {
            let _ = writeln!(s, "{r:.3} {g:.3} {b:.3} RG {:.2} w 0 j{}", m.width, dash(m));
            if let Some([fr, fg, fb]) = m.fill_color {
                let _ = writeln!(s, "{fr:.3} {fg:.3} {fb:.3} rg");
            }
            let [tl, tr, bl, br] = corners(rect);
            path(&mut s, &[tl, tr, br, bl], true);
            s.push_str(if m.fill_color.is_some() { "B\n" } else { "S\n" });
        }
        Shape::Circle(rect) => {
            let _ = writeln!(s, "{r:.3} {g:.3} {b:.3} RG {:.2} w 0 j{}", m.width, dash(m));
            if let Some([fr, fg, fb]) = m.fill_color {
                let _ = writeln!(s, "{fr:.3} {fg:.3} {fb:.3} rg");
            }
            ellipse(&mut s, u, rect);
            s.push_str(if m.fill_color.is_some() { "B\n" } else { "S\n" });
        }
        Shape::Polygon(pts) => {
            let _ = writeln!(s, "{r:.3} {g:.3} {b:.3} RG {:.2} w 0 j{}", m.width, dash(m));
            if let Some([fr, fg, fb]) = m.fill_color {
                let _ = writeln!(s, "{fr:.3} {fg:.3} {fb:.3} rg");
            }
            path(&mut s, pts, true);
            s.push_str(if m.fill_color.is_some() { "B\n" } else { "S\n" });
        }
        Shape::PolyLine(pts) => {
            let _ = writeln!(s, "{r:.3} {g:.3} {b:.3} RG {:.2} w 0 j{}", m.width, dash(m));
            path(&mut s, pts, false);
            s.push_str("S\n");
        }
        Shape::Caret(rect) => {
            let _ = writeln!(s, "{r:.3} {g:.3} {b:.3} RG {:.2} w 1 J", m.width);
            let (x0, y0, x1, y1) = (rect[0], rect[1], rect[2], rect[3]);
            let mid = (x0 + x1) / 2.0;
            path(&mut s, &[[x0, y1], [mid, y0], [x1, y1]], false);
            s.push_str("S\n");
        }
        Shape::Arrow(a, h) => {
            let _ = writeln!(s, "{r:.3} {g:.3} {b:.3} RG {:.2} w 1 J 1 j{}", m.width, dash(m));
            path(&mut s, &[*a, *h], false);
            let (dx, dy) = (a[0] - h[0], a[1] - h[1]);
            let len = (dx * dx + dy * dy).sqrt().max(1e-6);
            let (ux, uy) = (dx / len, dy / len);
            let l = head_len(m.width);
            let (c, sn) = (30f64.to_radians().cos(), 30f64.to_radians().sin());
            let w1 = [h[0] + l * (ux * c - uy * sn), h[1] + l * (ux * sn + uy * c)];
            let w2 = [h[0] + l * (ux * c + uy * sn), h[1] + l * (-ux * sn + uy * c)];
            path(&mut s, &[w1, *h, w2], false);
            s.push_str("S\n");
        }
        Shape::Line { from, to, start_end, end_end } => {
            let _ = writeln!(s, "{r:.3} {g:.3} {b:.3} RG {:.2} w 1 J 1 j{}", m.width, dash(m));
            path(&mut s, &[*from, *to], false);
            s.push_str("S\n");
            let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
            let len = (dx * dx + dy * dy).sqrt();
            if len > 1e-6 {
                let dir = [dx / len, dy / len];
                let l = head_len(m.width);
                // Solid endings paint with the line's interior colour when it has one (/IC),
                // else with its line colour (ISO 32000-1 12.5.6.7).
                let [er, eg, eb] = m.fill_color.unwrap_or(m.color);
                let _ = writeln!(s, "{er:.3} {eg:.3} {eb:.3} rg");
                ending(&mut s, u, *from, [-dir[0], -dir[1]], *start_end, l);
                ending(&mut s, u, *to, dir, *end_end, l);
            }
        }
        Shape::PressureInk(strokes) => {
            // Each segment its own width, round-capped so they join smoothly.
            let _ = writeln!(s, "{r:.3} {g:.3} {b:.3} RG 1 J 1 j");
            for st in strokes.iter().filter(|st| !st.is_empty()) {
                if st.len() == 1 {
                    let q = st[0];
                    let _ = writeln!(s, "{:.2} w", m.width * pressed(q[2]));
                    path(&mut s, &[[q[0], q[1]], [q[0], q[1]]], false);
                    s.push_str("S\n");
                }
                for seg in st.windows(2) {
                    let (a, c) = (seg[0], seg[1]);
                    let _ = writeln!(s, "{:.2} w", m.width * (pressed(a[2]) + pressed(c[2])) / 2.0);
                    path(&mut s, &[[a[0], a[1]], [c[0], c[1]]], false);
                    s.push_str("S\n");
                }
            }
        }
        Shape::FreeText { rect, size, align, border_color, fill_color, .. } => {
            // Its background and frame first, then the words over them.
            if let Some([fr, fg, fb]) = fill_color {
                let _ = writeln!(s, "{fr:.3} {fg:.3} {fb:.3} rg");
                let [tl, tr, bl, br] = corners(rect);
                path(&mut s, &[tl, tr, br, bl], true);
                s.push_str("f\n");
            }
            if let Some([er, eg, eb]) = border_color {
                let _ = writeln!(s, "{er:.3} {eg:.3} {eb:.3} RG 1 w");
                let [tl, tr, bl, br] = corners(rect);
                path(&mut s, &[tl, tr, br, bl], true);
                s.push_str("S\n");
            }
            let avail = rect[2] - rect[0] - 2.0 * TEXT_PAD;
            let lines = wrap(set, m.contents.as_deref().unwrap_or(""), *size, avail)?;
            // The text's directions in user space, from the page-space top-left.
            let base = [rect[0] + TEXT_PAD, rect[1] + TEXT_PAD + size * 0.8];
            let o = u(base);
            let x1 = u([base[0] + 1.0, base[1]]);
            let y1 = u([base[0], base[1] - 1.0]);
            let (a, bb) = (x1[0] - o[0], x1[1] - o[1]);
            let (c, d) = (y1[0] - o[0], y1[1] - o[1]);
            let _ = writeln!(s, "BT {r:.3} {g:.3} {b:.3} rg /{base_font} {size:.2} Tf {a:.4} {bb:.4} {c:.4} {d:.4} {:.2} {:.2} Tm", o[0], o[1]);
            for (i, l) in lines.iter().enumerate() {
                let l = set.line(l).map_err(no_font)?;
                // Aligned within the box's width: left, centred or right (/Q 0, 1, 2).
                let w = l.width * size / 1000.0;
                let dx = match align.unwrap_or(0) {
                    1 => ((avail - w) / 2.0).max(0.0),
                    2 => (avail - w).max(0.0),
                    _ => 0.0,
                };
                let y = base[1] + i as f64 * size * 1.2;
                let o = u([base[0] + dx, y]);
                let _ = writeln!(s, "{a:.4} {bb:.4} {c:.4} {d:.4} {:.2} {:.2} Tm", o[0], o[1]);
                let _ = writeln!(s, "{}", set.show(&l, base_font, *size));
            }
            s.push_str("ET\n");
        }
    }
    Ok(s)
}

/// A dash pattern for a stroke's width line (`/BS /D`'s numbers), empty when solid.
fn dash(m: &Markup) -> String {
    // A dash array's numbers are positive: `[0 0] 0 d` is invalid.
    let d: Vec<String> = m.dash.iter().filter(|v| v.is_finite() && **v > 0.0).map(|v| format!("{:.2}", v.min(240.0))).collect();
    if d.is_empty() { String::new() } else { format!(" [{}] 0 d", d.join(" ")) }
}

/// An ellipse inscribed in `r` (page space), in user space as `u` maps it.
fn ellipse(s: &mut String, u: &dyn Fn([f64; 2]) -> [f64; 2], r: &[f64; 4]) {
    let (cx, cy) = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
    let (rx, ry) = ((r[2] - r[0]) / 2.0, (r[3] - r[1]) / 2.0);
    let k = 0.552_284_75;
    let p = |q: [f64; 2]| u(q);
    let start = p([cx + rx, cy]);
    let _ = writeln!(s, "{:.2} {:.2} m", start[0], start[1]);
    let mut seg = |c1: [f64; 2], c2: [f64; 2], end: [f64; 2]| {
        let (c1, c2, end) = (p(c1), p(c2), p(end));
        let _ = writeln!(s, "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c", c1[0], c1[1], c2[0], c2[1], end[0], end[1]);
    };
    seg([cx + rx, cy + ry * k], [cx + rx * k, cy + ry], [cx, cy + ry]);
    seg([cx - rx * k, cy + ry], [cx - rx, cy + ry * k], [cx - rx, cy]);
    seg([cx - rx, cy - ry * k], [cx - rx * k, cy - ry], [cx, cy - ry]);
    seg([cx + rx * k, cy - ry], [cx + rx, cy - ry * k], [cx + rx, cy]);
    s.push_str("h\n");
}

/// A line's ending at `at`, pointing `dir` (a unit vector away from the line).
fn ending(s: &mut String, u: &dyn Fn([f64; 2]) -> [f64; 2], at: [f64; 2], dir: [f64; 2], e: LineEnding, len: f64) {
    if e == LineEnding::None {
        return;
    }
    let (dx, dy) = (dir[0], dir[1]);
    let (px, py) = (-dy, dx);
    let at_ = |a: f64, p: f64| [at[0] + dx * a + px * p, at[1] + dy * a + py * p];
    let mut line = |pts: &[[f64; 2]], close: bool, paint: &str| {
        for (i, q) in pts.iter().enumerate() {
            let q = u(*q);
            let _ = writeln!(s, "{:.2} {:.2} {}", q[0], q[1], if i == 0 { "m" } else { "l" });
        }
        if close {
            s.push_str("h\n");
        }
        s.push_str(paint);
        s.push('\n');
    };
    match e {
        LineEnding::OpenArrow => {
            line(&[at, at_(-len, len * 0.45)], false, "S");
            line(&[at, at_(-len, -len * 0.45)], false, "S");
        }
        LineEnding::ClosedArrow => line(&[at, at_(-len, len * 0.45), at_(-len, -len * 0.45)], true, "f"),
        LineEnding::Square => line(&[at_(len * 0.35, len * 0.35), at_(len * 0.35, -len * 0.35), at_(-len * 0.35, -len * 0.35), at_(-len * 0.35, len * 0.35)], true, "f"),
        LineEnding::Diamond => line(&[at_(len * 0.4, 0.0), at_(0.0, len * 0.4), at_(-len * 0.7, 0.0), at_(0.0, -len * 0.4)], true, "f"),
        LineEnding::Circle => {
            let r = len * 0.35;
            let b = [at[0] - r, at[1] - r, at[0] + r, at[1] + r];
            ellipse(s, u, &b);
            s.push_str("f\n");
        }
        LineEnding::Butt => line(&[at_(0.0, len * 0.4), at_(0.0, -len * 0.4)], false, "S"),
        LineEnding::Slash => line(&[at_(len * 0.3, len * 0.3), at_(-len * 0.3, -len * 0.3)], false, "S"),
        LineEnding::None => {}
    }
}

fn color_key(d: &EditDoc, a: &Dict, key: &[u8]) -> Option<[f64; 3]> {
    let v: Vec<f64> = d.dget(a, key)?.as_array()?.iter().filter_map(|x| d.resolve(x).as_f64()).collect();
    match v.as_slice() {
        [g] => Some([*g; 3]),
        [r, g, b] => Some([*r, *g, *b]),
        [c, m, y, k] => Some([(1.0 - c) * (1.0 - k), (1.0 - m) * (1.0 - k), (1.0 - y) * (1.0 - k)]),
        _ => None,
    }
}

fn color_of(d: &EditDoc, a: &Dict) -> Option<[f64; 3]> {
    color_key(d, a, b"C")
}

/// A text box's frame colour: ours (the standard ones have no `/C` of their own for a frame,
/// whose `/C` is the background).
const BORDER_COLOR: &[u8] = b"ReaderBorderColor";

fn numbers(d: &EditDoc, o: &Obj) -> Vec<f64> {
    d.resolve(o).as_array().map(|a| a.iter().filter_map(|x| d.resolve(x).as_f64()).collect()).unwrap_or_default()
}

/// The markup an annotation is, for the kinds the editor makes.
fn markup_of(d: &EditDoc, g: &PageGeom, a: &Dict) -> Option<Markup> {
    let t = g.to_page();
    let pg = |x: f64, y: f64| {
        let q = t * Point::new(x, y);
        [q.x, q.y]
    };
    let quads = || -> Vec<[f64; 4]> {
        numbers(d, a.get(b"QuadPoints").unwrap_or(&Obj::Null))
            .as_chunks::<8>()
            .0
            .iter()
            .map(|c| {
                let ps = [pg(c[0], c[1]), pg(c[2], c[3]), pg(c[4], c[5]), pg(c[6], c[7])];
                let xs = ps.map(|p| p[0]);
                let ys = ps.map(|p| p[1]);
                [xs.into_iter().fold(f64::INFINITY, f64::min), ys.into_iter().fold(f64::INFINITY, f64::min), xs.into_iter().fold(f64::NEG_INFINITY, f64::max), ys.into_iter().fold(f64::NEG_INFINITY, f64::max)]
            })
            .collect()
    };
    let width = d.dget(a, b"BS").and_then(|bs| bs.as_dict().and_then(|b| d.dget(b, b"W")).and_then(|w| w.as_f64())).unwrap_or(1.0);
    let rect = rect_of(d, a.get(b"Rect")?).map(|r| g_rect(g, r))?;
    let shape = match a.name(b"Subtype")? {
        b"Highlight" => Shape::Highlight(quads()),
        b"Underline" => Shape::Underline(quads()),
        b"StrikeOut" => Shape::StrikeOut(quads()),
        b"Squiggly" => Shape::Squiggly(quads()),
        b"Text" => Shape::Note([rect[0], rect[1]]),
        b"Ink" => {
            let strokes: Vec<Vec<[f64; 2]>> = d.dget(a, b"InkList")?.as_array()?.iter().map(|st| numbers(d, st).as_chunks::<2>().0.iter().map(|c| pg(c[0], c[1])).collect()).collect();
            // Pressures written beside the strokes (`PRESSURE`), when they still match them.
            let pressures: Vec<Vec<f64>> = d.dget(a, PRESSURE).and_then(|p| p.as_array().cloned()).map(|p| p.iter().map(|st| numbers(d, st)).collect()).unwrap_or_default();
            if pressures.len() == strokes.len() && strokes.iter().zip(&pressures).all(|(s, p)| s.len() == p.len()) {
                Shape::PressureInk(strokes.iter().zip(&pressures).map(|(s, p)| s.iter().zip(p).map(|(q, w)| [q[0], q[1], *w]).collect()).collect())
            } else {
                Shape::Ink(strokes)
            }
        }
        b"FreeText" => {
            let da = match d.dget(a, b"DA") {
                Some(Obj::Str(s)) => String::from_utf8_lossy(&s).into_owned(),
                _ => String::new(),
            };
            // Only text boxes made here (named by `stamp`, plain text in one of the fonts a text
            // box can name): another writer's (rich text, its own fonts) would lose what it has if
            // drawn again.
            let ours = matches!(d.dget(a, b"NM"), Some(Obj::Str(n)) if decode_text(&n).starts_with("reader-"));
            if !ours || a.get(b"RC").is_some() {
                return None;
            }
            let words: Vec<&str> = da.split_whitespace().collect();
            let size = words.windows(2).find(|w| w[1] == "Tf").and_then(|w| w[0].parse::<f64>().ok()).filter(|s| *s > 0.0).unwrap_or(12.0);
            let align = d.dget(a, b"Q").and_then(|q| q.as_f64()).map(|q| q.clamp(0.0, 2.0) as u8);
            let font = words.first().and_then(|w| w.strip_prefix('/')).and_then(standard_by_resource).filter(|f| *f != super::fonts::StandardFont::Helvetica).map(super::fonts::FontSpec::Standard);
            Shape::FreeText { rect, size, align, border_color: color_key(d, a, BORDER_COLOR), fill_color: color_key(d, a, b"C"), font }
        }
        b"Square" => {
            let h = width / 2.0;
            Shape::Square([rect[0] + h, rect[1] + h, rect[2] - h, rect[3] - h])
        }
        b"Circle" => {
            let h = width / 2.0;
            Shape::Circle([rect[0] + h, rect[1] + h, rect[2] - h, rect[3] - h])
        }
        b"Caret" => Shape::Caret(rect),
        b"Polygon" | b"PolyLine" => {
            let pts: Vec<[f64; 2]> = d.dget(a, b"Vertices")?.as_array()?.iter().map(|o| d.resolve(o)).collect::<Vec<Obj>>().as_chunks::<2>().0.iter().filter_map(|c| c[0].as_f64().zip(c[1].as_f64())).map(|(x, y)| pg(x, y)).collect();
            if a.name(b"Subtype") == Some(b"Polygon") { Shape::Polygon(pts) } else { Shape::PolyLine(pts) }
        }
        b"Line" => {
            let ends = d.dget(a, b"LE").and_then(|le| le.as_array().cloned()).unwrap_or_default();
            let end = |i: usize| ends.get(i).and_then(|e| d.resolve(e).as_name().map(|n| String::from_utf8_lossy(n).into_owned())).as_deref().and_then(LineEnding::parse).unwrap_or(LineEnding::None);
            let (s, e) = (end(0), end(1));
            let l = numbers(d, a.get(b"L")?);
            if l.len() < 4 {
                return None;
            }
            if s == LineEnding::None && e == LineEnding::OpenArrow {
                Shape::Arrow(pg(l[0], l[1]), pg(l[2], l[3]))
            } else {
                Shape::Line { from: pg(l[0], l[1]), to: pg(l[2], l[3]), start_end: s, end_end: e }
            }
        }
        _ => return None,
    };
    let text_mark = matches!(shape, Shape::Highlight(_) | Shape::Underline(_) | Shape::StrikeOut(_) | Shape::Squiggly(_));
    let opacity = d.dget(a, b"CA").and_then(|o| o.as_f64()).unwrap_or(1.0);
    let contents = match d.dget(a, b"Contents") {
        Some(Obj::Str(s)) => Some(decode_text(&s)).filter(|s| !s.is_empty()),
        _ => None,
    };
    let default = if text_mark { [1.0, 0.85, 0.0] } else { [0.0; 3] };
    // A text box's colour is its text's (`/DA`'s `rg`); `/C` would be its background.
    let color = if matches!(shape, Shape::FreeText { .. }) { da_color(d, a) } else { color_of(d, a) };
    let fill_color = match &shape {
        Shape::FreeText { fill_color, .. } => *fill_color,
        _ => color_key(d, a, b"IC"),
    };
    let dash = d.dget(a, b"BS").and_then(|bs| bs.as_dict().and_then(|b| d.dget(b, b"D"))).map(|o| numbers(d, &o)).unwrap_or_default();
    let string = |key: &[u8]| match d.dget(a, key) {
        Some(Obj::Str(s)) => Some(decode_text(&s)).filter(|s| !s.is_empty()),
        _ => None,
    };
    Some(Markup {
        shape,
        color: color.unwrap_or(default),
        opacity,
        width,
        contents,
        fill_color,
        dash,
        author: string(b"T"),
        subject: string(b"Subj"),
        in_reply_to: d.dget(a, b"IRT").and_then(|o| o.as_ref()),
        flags: d.dget(a, b"F").and_then(|o| o.as_f64()).map(|f| f as u32),
        ocg: d.dget(a, b"OC").and_then(|o| o.as_ref()),
        open: d.dget(a, b"Open").is_some_and(|o| matches!(d.resolve(&o), Obj::Bool(true))),
        insert_at: None,
    })
}

/// The key ink's pressures are kept under, beside its `/InkList` (stroke by stroke, 0..1 a point).
const PRESSURE: &[u8] = b"ReaderPressure";

/// The text colour of a text box's default appearance (`r g b rg` in `/DA`).
fn da_color(d: &EditDoc, a: &Dict) -> Option<[f64; 3]> {
    let Some(Obj::Str(s)) = d.dget(a, b"DA") else { return None };
    let s = String::from_utf8_lossy(&s).into_owned();
    let w: Vec<&str> = s.split_whitespace().collect();
    let i = w.iter().position(|x| *x == "rg")?;
    (i >= 3).then(|| [w[i - 3], w[i - 2], w[i - 1]].map(|x| x.parse::<f64>().unwrap_or(0.0)))
}

/// A user-space rectangle in page space.
pub(crate) fn page_rect(g: &PageGeom, r: [f64; 4]) -> [f64; 4] {
    g_rect(g, r)
}

fn g_rect(g: &PageGeom, r: [f64; 4]) -> [f64; 4] {
    let t: Affine = g.to_page();
    let ps = [(r[0], r[1]), (r[2], r[1]), (r[0], r[3]), (r[2], r[3])].map(|(x, y)| t * Point::new(x, y));
    let xs = ps.map(|p| p.x);
    let ys = ps.map(|p| p.y);
    [xs.into_iter().fold(f64::INFINITY, f64::min), ys.into_iter().fold(f64::INFINITY, f64::min), xs.into_iter().fold(f64::NEG_INFINITY, f64::max), ys.into_iter().fold(f64::NEG_INFINITY, f64::max)]
}

/// The page's annotation list, and the array object holding it when it is one.
fn annots(d: &EditDoc, page: Ref) -> (Option<Ref>, Vec<Obj>) {
    let Some(pd) = d.get_dict(page) else { return (None, vec![]) };
    match pd.get(b"Annots") {
        Some(Obj::Ref(r)) => (Some(*r), d.get(*r).and_then(|o| o.as_array().cloned()).unwrap_or_default()),
        Some(Obj::Array(a)) => (None, a.clone()),
        _ => (None, vec![]),
    }
}

fn set_annots(d: &mut EditDoc, page: Ref, holder: Option<Ref>, list: Vec<Obj>) -> Result<()> {
    match holder {
        Some(r) => d.set(r, Obj::Array(list)),
        None => {
            let mut pd = d.get_dict(page).ok_or_else(|| invalid("page object missing"))?;
            if list.is_empty() {
                pd.remove(b"Annots");
            } else {
                pd.set("Annots", Obj::Array(list));
            }
            d.set(page, Obj::Dict(pd));
        }
    }
    Ok(())
}

/// The page's annotations (those that are objects of their own; popups left out).
pub fn list(d: &EditDoc, page: usize) -> Result<Vec<PageAnnot>> {
    let pr = d.page(page)?;
    let g = PageGeom::of(d, pr);
    let mut out = Vec::new();
    for o in annots(d, pr).1 {
        let Obj::Ref(r) = o else { continue };
        let Some(a) = d.get_dict(r) else { continue };
        let Some((st, rect)) = shown(d, &a) else { continue };
        out.push(PageAnnot { annot: r, subtype: st, rect: g_rect(&g, rect), markup: markup_of(d, &g, &a) });
    }
    Ok(out)
}

/// An annotation `list` gives: its subtype and rectangle (none for a popup, media, or one without
/// a rectangle).
fn shown(d: &EditDoc, a: &Dict) -> Option<(String, [f64; 4])> {
    let st = a.name(b"Subtype").map(|n| String::from_utf8_lossy(n).into_owned()).unwrap_or_default();
    // Media has its own surface: a poster must never be offered as editable markup.
    if st == "Popup" || reader_core::media::is_media_subtype(&st) {
        return None;
    }
    let rect = a.get(b"Rect").and_then(|x| rect_of(d, x))?;
    Some((st, rect))
}

/// The objects page `page`'s `/Annots` names, in its order, none of them read: what tells the
/// annotations an operation added from those before it (a page of hundreds of ink strokes is read
/// in milliseconds; this, in microseconds).
pub fn refs(d: &EditDoc, page: usize) -> Vec<Ref> {
    d.page(page).map(|pr| annots(d, pr).1.into_iter().filter_map(|o| if let Obj::Ref(r) = o { Some(r) } else { None }).collect()).unwrap_or_default()
}

/// Whether `list` gives annotation `r`.
pub fn listed(d: &EditDoc, r: Ref) -> bool {
    d.get_dict(r).is_some_and(|a| shown(d, &a).is_some())
}

/// The annotation at place `index` of page `page`'s `/Annots`: the one a shown document's
/// `reader_core::outline::PageAnnot` with that index is (the shown document is this one's list
/// written out, in its order, where new objects take other numbers).
pub fn at(d: &EditDoc, page: usize, index: usize) -> Option<Ref> {
    match annots(d, d.page(page).ok()?).1.get(index)? {
        Obj::Ref(r) => Some(*r),
        _ => None,
    }
}

/// Where annotation `annot` is in page `page`'s `/Annots` (`at`'s `index`).
pub fn place(d: &EditDoc, page: usize, annot: Ref) -> Option<usize> {
    annots(d, d.page(page).ok()?).1.iter().position(|o| matches!(o, Obj::Ref(r) if *r == annot))
}

/// The annotation under page point `pt` of page `page`, topmost first: a text mark by its lines,
/// anything else by its rectangle, with a little slack (the desktop's and the mobile apps' pick).
/// A reply (`/IRT`) isn't on the page: it's read with what it answers.
pub fn pick(d: &EditDoc, page: usize, pt: [f64; 2]) -> Option<Ref> {
    let inside = |r: &[f64; 4], pad: f64| pt[0] >= r[0] - pad && pt[0] <= r[2] + pad && pt[1] >= r[1] - pad && pt[1] <= r[3] + pad;
    list(d, page).ok()?.into_iter().rev().filter(|a| d.get_dict(a.annot).is_none_or(|x| x.get(b"IRT").is_none())).find(|a| match &a.markup {
        Some(Markup { shape: Shape::Highlight(rs) | Shape::Underline(rs) | Shape::StrikeOut(rs), .. }) => rs.iter().any(|r| inside(r, 1.0)),
        _ => inside(&a.rect, 2.0),
    }).map(|a| a.annot)
}

/// The annotation dictionary for `m` on page `page` (starting from `base`, so an edit keeps the
/// author, name, popup and the rest), and its appearance stream.
fn build(d: &mut EditDoc, page: Ref, m: &Markup, mut base: Dict, date: &str) -> Result<(Dict, Obj)> {
    if empty(&m.shape) {
        return Err(invalid("nothing to mark"));
    }
    let date = pdf_date(date);
    let g = PageGeom::of(d, page);
    let inv = g.to_page().inverse();
    let u = |p: [f64; 2]| {
        let q = inv * Point::new(p[0], p[1]);
        [q.x, q.y]
    };
    let rect = g.user_rect(bounds(m));
    // A note keeps the icon it was given (another app's Comment, Key, Help …).
    let icon = base.get(b"Name").cloned().filter(|_| matches!(m.shape, Shape::Note(_)));
    for k in [b"QuadPoints".as_slice(), b"InkList", b"L", b"LE", b"Vertices", b"AP", b"Name", b"Open", b"BS", b"RD", b"IC", b"AS", b"Border", b"DA", b"Q", BORDER_COLOR, PRESSURE] {
        base.remove(k);
    }
    base.set("Type", Obj::name(b"Annot"));
    base.set("Subtype", Obj::name(subtype(&m.shape)));
    base.set("Rect", rect_obj(rect));
    base.set("C", Obj::Array(m.color.iter().map(|c| real(c.clamp(0.0, 1.0))).collect()));
    base.set("CA", real(m.opacity.clamp(0.0, 1.0)));
    // An edit keeps the flags the annotation has unless the markup names them: a locked or
    // no-print annotation must not become printable because its colour changed, and one without
    // an /F doesn't gain the print bit. New ones get it in `add`.
    if let Some(f) = m.flags {
        base.set("F", Obj::Int(i64::from(f)));
    }
    base.set("P", page);
    base.set("M", Obj::Str(date.as_bytes().to_vec()));
    if matches!(m.shape, Shape::Note(_)) {
        base.set("Open", Obj::Bool(m.open));
    }
    match &m.contents {
        Some(c) if !c.is_empty() => base.set("Contents", Obj::Str(encode_text(c))),
        _ => {
            base.remove(b"Contents");
        }
    }
    if let Some(t) = &m.author {
        base.set("T", Obj::Str(encode_text(t)));
    }
    if let Some(s) = &m.subject {
        base.set("Subj", Obj::Str(encode_text(s)));
    }
    if let Some(r) = m.in_reply_to {
        base.set("IRT", Obj::Ref(r));
        base.set("RT", Obj::name(b"R"));
    }
    if let Some(r) = m.ocg {
        base.set("OC", Obj::Ref(r));
    }
    let mut bs = Dict::new();
    bs.set("W", real(m.width));
    let dashes: Vec<f64> = m.dash.iter().copied().filter(|d| d.is_finite() && *d > 0.0).map(|d| d.min(240.0)).collect();
    if !dashes.is_empty() {
        bs.set("S", Obj::name(b"D"));
        bs.set("D", Obj::Array(dashes.iter().map(|d| real(*d)).collect()));
    } else {
        bs.set("S", Obj::name(b"S"));
    }
    let fill = |base: &mut Dict| match m.fill_color {
        Some(c) => base.set("IC", Obj::Array(c.iter().map(|v| real(v.clamp(0.0, 1.0))).collect())),
        None => {
            base.remove(b"IC");
        }
    };
    match &m.shape {
        Shape::Highlight(rs) | Shape::Underline(rs) | Shape::StrikeOut(rs) | Shape::Squiggly(rs) => {
            let q: Vec<Obj> = rs.iter().flat_map(|r| corners(r).into_iter().flat_map(&u).map(real).collect::<Vec<_>>()).collect();
            base.set("QuadPoints", Obj::Array(q));
        }
        Shape::Note(_) => base.set("Name", icon.unwrap_or_else(|| Obj::name(b"Note"))),
        Shape::Ink(strokes) => {
            base.set("InkList", Obj::Array(strokes.iter().map(|st| Obj::Array(st.iter().flat_map(|p| u(*p)).map(real).collect())).collect()));
            base.set("BS", Obj::Dict(bs));
        }
        Shape::Square(_) | Shape::Circle(_) | Shape::Caret(_) => {
            fill(&mut base);
            base.set("BS", Obj::Dict(bs));
        }
        Shape::Arrow(a, h) => {
            base.set("L", Obj::Array(u(*a).into_iter().chain(u(*h)).map(real).collect()));
            base.set("LE", Obj::Array(vec![Obj::name(b"None"), Obj::name(b"OpenArrow")]));
            fill(&mut base);
            base.set("BS", Obj::Dict(bs));
        }
        Shape::Line { from, to, start_end, end_end } => {
            base.set("L", Obj::Array(u(*from).into_iter().chain(u(*to)).map(real).collect()));
            base.set("LE", Obj::Array(vec![Obj::name(start_end.name()), Obj::name(end_end.name())]));
            fill(&mut base);
            base.set("BS", Obj::Dict(bs));
        }
        Shape::Polygon(pts) | Shape::PolyLine(pts) => {
            base.set("Vertices", Obj::Array(pts.iter().flat_map(|p| u(*p)).map(real).collect()));
            fill(&mut base);
            base.set("BS", Obj::Dict(bs));
        }
        Shape::PressureInk(strokes) => {
            base.set("InkList", Obj::Array(strokes.iter().map(|st| Obj::Array(st.iter().flat_map(|p| u([p[0], p[1]])).map(real).collect())).collect()));
            base.set(PRESSURE, Obj::Array(strokes.iter().map(|st| Obj::Array(st.iter().map(|p| real(pressed(p[2]))).collect())).collect()));
            base.set("BS", Obj::Dict(bs));
        }
        Shape::FreeText { size, align, border_color, fill_color, font, .. } => {
            let [r, g, b] = m.color.map(|c| c.clamp(0.0, 1.0));
            let name = match font {
                Some(super::fonts::FontSpec::Standard(f)) => standard_resource(*f),
                _ => "Helv",
            };
            base.set("DA", Obj::Str(format!("/{name} {size:.2} Tf {r:.3} {g:.3} {b:.3} rg").into_bytes()));
            match fill_color {
                Some(c) => base.set("C", Obj::Array(c.iter().map(|v| real(v.clamp(0.0, 1.0))).collect())),
                None => {
                    base.remove(b"C");
                }
            }
            match border_color {
                Some(c) => base.set(BORDER_COLOR, Obj::Array(c.iter().map(|v| real(v.clamp(0.0, 1.0))).collect())),
                None => {
                    base.remove(BORDER_COLOR);
                }
            }
            if let Some(q) = align {
                base.set("Q", Obj::Int((*q).min(2) as i64));
            } else {
                base.remove(b"Q");
            }
            let mut bs = Dict::new();
            bs.set("W", Obj::Int(0));
            base.set("BS", Obj::Dict(bs));
        }
    }
    // A text box's own font: a standard one by its name, or a caller's face embedded (subsetted,
    // with its ToUnicode map) in the box's appearance. The standard fallback keeps what the face
    // lacks (and the operators' state between runs) readable.
    let text_font = match &m.shape {
        Shape::FreeText { font, .. } => font.clone(),
        _ => None,
    };
    let base_std = match &text_font {
        Some(super::fonts::FontSpec::Standard(f)) => *f,
        _ => super::fonts::StandardFont::Helvetica,
    };
    let embedded = text_font.as_ref().is_some_and(|f| !matches!(f, super::fonts::FontSpec::Standard(_)));
    let encode = |c: char| if embedded { None } else { standard_code(base_std, c) };
    let width = |c: u8| standard_width(base_std, c);
    let mut set = Setter::new(m.contents.as_deref().unwrap_or(""), &encode, &width, None);
    if let Some(f) = &text_font {
        seed_text_font(&mut set, f)?;
    }
    let base_name = if embedded { "Helv".to_string() } else { standard_resource(base_std).to_string() };
    let content = appearance(m, &u, &mut set, &base_name)?.into_bytes();
    let fallbacks = set.fonts(d);
    let mut gs = Dict::new();
    gs.set("CA", real(m.opacity.clamp(0.0, 1.0)));
    gs.set("ca", real(m.opacity.clamp(0.0, 1.0)));
    if matches!(m.shape, Shape::Highlight(_)) {
        gs.set("BM", Obj::name(b"Multiply"));
    }
    let mut ext = Dict::new();
    ext.set("G0", Obj::Dict(gs));
    let mut res = Dict::new();
    res.set("ExtGState", Obj::Dict(ext));
    if matches!(m.shape, Shape::FreeText { .. }) {
        let mut base = Dict::new();
        base.set("Type", Obj::name(b"Font"));
        base.set("Subtype", Obj::name(b"Type1"));
        base.set("BaseFont", Obj::name(base_std.pdf_name()));
        if !base_std.own_encoding() {
            base.set("Encoding", Obj::name(b"WinAnsiEncoding"));
        }
        let mut fonts = Dict::new();
        fonts.set(base_name, Obj::Dict(base));
        for (name, r) in fallbacks {
            fonts.set(name, Obj::Ref(r));
        }
        res.set("Font", Obj::Dict(fonts));
    }
    let mut f = Dict::new();
    f.set("Type", Obj::name(b"XObject"));
    f.set("Subtype", Obj::name(b"Form"));
    f.set("BBox", rect_obj(rect));
    f.set("Resources", Obj::Dict(res));
    let data = if content.len() > 1024 {
        f.set("Filter", Obj::name(b"FlateDecode"));
        crate::pdf::write::deflate(&content, 6)
    } else {
        content
    };
    Ok((base, Obj::Stream(Box::new(StreamObj { dict: f, data: Data::Bytes(data.into()) }))))
}

fn with_appearance(d: &mut EditDoc, mut a: Dict, ap: Obj) -> Dict {
    let r = d.add(ap);
    let mut apd = Dict::new();
    apd.set("N", r);
    a.set("AP", Obj::Dict(apd));
    a
}

/// Add annotation `r` to the end of page `pr`'s list.
pub(crate) fn append(d: &mut EditDoc, pr: Ref, r: Ref) -> Result<()> {
    let (holder, mut list) = annots(d, pr);
    list.push(Obj::Ref(r));
    set_annots(d, pr, holder, list)
}

/// Add a markup annotation to page `page` (0-based). Returns it.
pub fn add(d: &mut EditDoc, page: usize, m: &Markup, id: &str, date: &str) -> Result<Ref> {
    let pr = d.page(page)?;
    let date = pdf_date(date);
    let mut base = Dict::new();
    base.set("NM", Obj::Str(encode_text(id)));
    if !date.is_empty() {
        base.set("CreationDate", Obj::Str(date.as_bytes().to_vec()));
    }
    let (mut a, ap) = build(d, pr, m, base, &date)?;
    if m.flags.is_none() {
        a.set("F", Obj::Int(4));
    }
    let a = with_appearance(d, a, ap);
    let r = d.add(Obj::Dict(a));
    let (holder, mut list) = annots(d, pr);
    let at = m.insert_at.unwrap_or(list.len()).min(list.len());
    list.insert(at, Obj::Ref(r));
    set_annots(d, pr, holder, list)?;
    Ok(r)
}

/// The page-space rectangles of a text mark (each line of marked text), when `s` is one.
fn text_rects(s: &Shape) -> Option<&Vec<[f64; 4]>> {
    match s {
        Shape::Highlight(v) | Shape::Underline(v) | Shape::StrikeOut(v) | Shape::Squiggly(v) => Some(v),
        _ => None,
    }
}

/// Change annotation `annot` on page `page` to `m`.
pub fn edit(d: &mut EditDoc, page: usize, annot: Ref, m: &Markup, date: &str) -> Result<()> {
    let pr = d.page(page)?;
    if !annots(d, pr).1.contains(&Obj::Ref(annot)) {
        return Err(invalid(format!("that annotation isn't on page {}", page + 1)));
    }
    let old = d.get_dict(annot).ok_or_else(|| invalid("annotation object missing"))?;
    // A text mark's quads keep their lines' directions (a rotated page's text runs across them):
    // when the markup's lines are where they were, the file's own QuadPoints stay rather than
    // the axis-aligned boxes the editor works in.
    let g = PageGeom::of(d, pr);
    let old_markup = markup_of(d, &g, &old);
    let same_quads = match (text_rects(&m.shape), old_markup.as_ref().and_then(|o| text_rects(&o.shape))) {
        (Some(a), Some(b)) if a.len() == b.len() => a.iter().zip(b).all(|(x, y)| (0..4).all(|i| (x[i] - y[i]).abs() < 0.5)),
        _ => false,
    };
    let kept_quads = old.get(b"QuadPoints").cloned().filter(|_| same_quads);
    // Another app's note icon (not our Note) keeps its drawing while its colour does: its text
    // isn't drawn, and a move maps the drawing onto the new rectangle (ISO 32000-2 12.5.5).
    let foreign = matches!(m.shape, Shape::Note(_)) && old.name(b"Name").is_some_and(|n| n != b"Note") && color_of(d, &old).is_some_and(|c| (0..3).all(|i| (c[i] - m.color[i]).abs() < 0.002));
    let kept = old.get(b"AP").cloned().filter(|_| foreign);
    let (a, ap) = build(d, pr, m, old, date)?;
    let mut a = match kept {
        Some(ap) => {
            let mut a = a;
            a.set("AP", ap);
            a
        }
        None => with_appearance(d, a, ap),
    };
    if let Some(q) = kept_quads {
        a.set("QuadPoints", q);
    }
    d.set(annot, Obj::Dict(a));
    Ok(())
}

/// The page's raw annotation list, for [links](super::links): the array object holding it when it
/// is one, and its entries.
pub(crate) fn annots_on(d: &EditDoc, page: Ref) -> (Option<Ref>, Vec<Obj>) {
    annots(d, page)
}

/// Write a page's annotation list back (see [`annots_on`]).
pub(crate) fn set_annots_on(d: &mut EditDoc, page: Ref, holder: Option<Ref>, list: Vec<Obj>) -> Result<()> {
    set_annots(d, page, holder, list)
}

/// Remove annotations from their pages, each with its replies (`/IRT`, replies to those too,
/// review states among them) and their popups: a thread goes as a whole, as other apps delete it.
pub fn delete(d: &mut EditDoc, items: &[(usize, Ref)]) -> Result<()> {
    for &(page, annot) in items {
        let pr = d.page(page)?;
        let (holder, mut list) = annots(d, pr);
        if !list.contains(&Obj::Ref(annot)) {
            return Err(invalid(format!("that annotation isn't on page {}", page + 1)));
        }
        let irt = |r: Ref| d.get_dict(r).and_then(|a| a.get(b"IRT").and_then(Obj::as_ref));
        let mut gone = vec![annot];
        let mut i = 0;
        while i < gone.len() {
            let parent = gone[i];
            gone.extend(list.iter().filter_map(Obj::as_ref).filter(|&r| irt(r) == Some(parent) && !gone.contains(&r)).collect::<Vec<_>>());
            i += 1;
        }
        let popups: Vec<Ref> = gone.iter().filter_map(|&r| d.get_dict(r).and_then(|a| a.get(b"Popup").and_then(Obj::as_ref))).collect();
        list.retain(|o| o.as_ref().is_none_or(|r| !gone.contains(&r) && !popups.contains(&r)));
        set_annots(d, pr, holder, list)?;
    }
    Ok(())
}
