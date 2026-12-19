//! Output types. They serialise to stable JSON (see the crate README).

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::geom::Affine;

fn round_to(v: f32, digits: i32) -> f64 {
    let m = 10f64.powi(digits);
    ((v as f64) * m).round() / m
}

pub(crate) fn ser_conf<S: Serializer>(v: &f32, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_f64(round_to(*v, 3))
}

/// A point in image pixels (origin top-left, y down) or in page space.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Self {
        Point { x, y }
    }
    pub(crate) fn lerp(self, o: Point, t: f32) -> Point {
        Point::new(self.x + (o.x - self.x) * t, self.y + (o.y - self.y) * t)
    }
    pub(crate) fn dist(self, o: Point) -> f32 {
        ((self.x - o.x).powi(2) + (self.y - o.y).powi(2)).sqrt()
    }
}

/// Serialised as `[x, y]`, rounded to 0.01.
impl Serialize for Point {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        [round_to(self.x, 2), round_to(self.y, 2)].serialize(s)
    }
}

impl<'de> Deserialize<'de> for Point {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let [x, y] = <[f32; 2]>::deserialize(d)?;
        Ok(Point { x, y })
    }
}

/// Four corners in the text's own frame: top-left, top-right, bottom-right,
/// bottom-left as the glyphs are read. For rotated or vertical text the
/// corners rotate with the text, so `[0] -> [1]` is always the writing
/// direction and `[0] -> [3]` points from the top of the glyphs to the bottom.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Quad(pub [Point; 4]);

impl Quad {
    pub fn from_rect(r: Rect) -> Quad {
        Quad([
            Point::new(r.x, r.y),
            Point::new(r.x + r.width, r.y),
            Point::new(r.x + r.width, r.y + r.height),
            Point::new(r.x, r.y + r.height),
        ])
    }

    /// Axis-aligned bounds.
    pub fn bounds(&self) -> Rect {
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in &self.0 {
            x0 = x0.min(p.x);
            y0 = y0.min(p.y);
            x1 = x1.max(p.x);
            y1 = y1.max(p.y);
        }
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }

    pub fn center(&self) -> Point {
        let mut c = Point::default();
        for p in &self.0 {
            c.x += p.x / 4.0;
            c.y += p.y / 4.0;
        }
        c
    }

    pub fn map(&self, f: impl Fn(Point) -> Point) -> Quad {
        Quad(self.0.map(f))
    }

    /// Length along the writing direction.
    pub fn length(&self) -> f32 {
        (self.0[0].dist(self.0[1]) + self.0[3].dist(self.0[2])) / 2.0
    }

    /// Extent across the writing direction (the line height for horizontal text).
    pub fn thickness(&self) -> f32 {
        (self.0[0].dist(self.0[3]) + self.0[1].dist(self.0[2])) / 2.0
    }

    /// Angle of the writing direction in radians (0 = left to right, y down).
    pub fn angle(&self) -> f32 {
        let dx = (self.0[1].x - self.0[0].x) + (self.0[2].x - self.0[3].x);
        let dy = (self.0[1].y - self.0[0].y) + (self.0[2].y - self.0[3].y);
        dy.atan2(dx)
    }

    /// Point at fraction `s` along the writing direction and `t` across it.
    pub fn at(&self, s: f32, t: f32) -> Point {
        let top = self.0[0].lerp(self.0[1], s);
        let bottom = self.0[3].lerp(self.0[2], s);
        top.lerp(bottom, t)
    }

    /// The part of this quad between fractions `s0` and `s1` along the
    /// writing direction and `t0`..`t1` across it.
    pub fn sub(&self, s0: f32, s1: f32, t0: f32, t1: f32) -> Quad {
        Quad([self.at(s0, t0), self.at(s1, t0), self.at(s1, t1), self.at(s0, t1)])
    }

    /// Whether `p` is inside the (convex) quad.
    pub fn contains(&self, p: Point) -> bool {
        let mut sign = 0i32;
        for i in 0..4 {
            let a = self.0[i];
            let b = self.0[(i + 1) % 4];
            let cross = (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
            let s = if cross > 0.0 { 1 } else if cross < 0.0 { -1 } else { 0 };
            if s != 0 {
                if sign != 0 && s != sign {
                    return false;
                }
                sign = s;
            }
        }
        true
    }
}

/// An axis-aligned rectangle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Rect { x, y, width, height }
    }
    pub fn right(&self) -> f32 {
        self.x + self.width
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }
    pub fn area(&self) -> f32 {
        self.width.max(0.0) * self.height.max(0.0)
    }
    pub fn union(&self, o: &Rect) -> Rect {
        let x0 = self.x.min(o.x);
        let y0 = self.y.min(o.y);
        Rect::new(x0, y0, self.right().max(o.right()) - x0, self.bottom().max(o.bottom()) - y0)
    }
    pub fn intersection(&self, o: &Rect) -> Rect {
        let x0 = self.x.max(o.x);
        let y0 = self.y.max(o.y);
        let w = (self.right().min(o.right()) - x0).max(0.0);
        let h = (self.bottom().min(o.bottom()) - y0).max(0.0);
        Rect::new(x0, y0, w, h)
    }
    pub fn iou(&self, o: &Rect) -> f32 {
        let i = self.intersection(o).area();
        let u = self.area() + o.area() - i;
        if u <= 0.0 { 0.0 } else { i / u }
    }
}

/// Writing direction of a line or block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    /// Left to right (Latin, Cyrillic, horizontal CJK, ...).
    #[default]
    Ltr,
    /// Right to left (Arabic, Hebrew).
    Rtl,
    /// Top to bottom (vertical CJK). Columns are read right to left.
    Ttb,
}

/// One recognised word. CJK text has one word per character.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub text: String,
    pub quad: Quad,
    #[serde(serialize_with = "ser_conf")]
    pub confidence: f32,
    /// Range of this word in the line's `text`, in Unicode scalar values
    /// (Rust `char`s), end exclusive.
    pub range: [u32; 2],
}

/// One line of text, with its words in reading order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub text: String,
    pub quad: Quad,
    #[serde(serialize_with = "ser_conf")]
    pub confidence: f32,
    pub direction: Direction,
    /// The line ends in a hyphen that splits a word across lines. Copying
    /// drops the hyphen and joins the two halves.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hyphenated: bool,
    pub words: Vec<Word>,
}

/// A block of lines that belong together (a paragraph, a label, a column
/// fragment), in reading order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub quad: Quad,
    pub direction: Direction,
    pub lines: Vec<Line>,
}

/// Which space quads are in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Space {
    /// Image pixels, origin top-left, y down.
    Image,
    /// Page space: image pixels mapped through the request's transform.
    Page,
}

/// Address of a word in a [`TextLayer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct WordRef {
    pub block: usize,
    pub line: usize,
    pub word: usize,
}

/// The result of OCR on one image: blocks, lines and words in reading order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextLayer {
    /// JSON schema version. Bumped on incompatible changes.
    pub schema: u32,
    /// Engine id and model, e.g. `"vision"` or `"paddle:PP-OCRv6_small"`.
    pub engine: String,
    /// Size of the input image in pixels.
    pub width: u32,
    pub height: u32,
    pub space: Space,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transform: Option<Affine>,
    pub blocks: Vec<Block>,
}

pub const SCHEMA_VERSION: u32 = 1;

pub(crate) fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3040..=0x30FF | 0x3100..=0x312F | 0x3190..=0x31FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF
        | 0xF900..=0xFAFF | 0xFF00..=0xFFEF | 0x20000..=0x2FA1F | 0x3000..=0x303F)
}

pub(crate) fn is_rtl(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}

/// Separator to put between two lines of the same block when copying.
fn line_join(prev: &Line, next: &str) -> (bool, &'static str) {
    if prev.hyphenated {
        return (true, "");
    }
    let a = prev.text.chars().last();
    let b = next.chars().next();
    match (a, b) {
        (Some(a), Some(b)) if is_cjk(a) && is_cjk(b) => (false, ""),
        _ => (false, " "),
    }
}

fn char_slice(s: &str, start: usize, end: usize) -> &str {
    let mut it = s.char_indices().map(|(i, _)| i).chain(std::iter::once(s.len()));
    let b0 = it.by_ref().nth(start).unwrap_or(s.len());
    let b1 = if end > start { it.nth(end - start - 1).unwrap_or(s.len()) } else { b0 };
    &s[b0..b1]
}

impl TextLayer {
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    /// All words in reading order.
    pub fn words(&self) -> impl Iterator<Item = (WordRef, &Word)> {
        self.blocks.iter().enumerate().flat_map(|(bi, b)| {
            b.lines.iter().enumerate().flat_map(move |(li, l)| {
                l.words
                    .iter()
                    .enumerate()
                    .map(move |(wi, w)| (WordRef { block: bi, line: li, word: wi }, w))
            })
        })
    }

    pub fn word(&self, r: WordRef) -> Option<&Word> {
        self.blocks.get(r.block)?.lines.get(r.line)?.words.get(r.word)
    }

    /// Plain text for copying: lines joined with spaces (hyphenated breaks
    /// joined, CJK joined without spaces), blocks separated by newlines.
    pub fn text(&self) -> String {
        match (self.words().next(), self.words().last()) {
            (Some((a, _)), Some((b, _))) => self.text_range(a, b),
            _ => String::new(),
        }
    }

    /// Text for copying a selection from word `a` to word `b` (inclusive, in
    /// either order), with the same joining rules as [`TextLayer::text`].
    pub fn text_range(&self, a: WordRef, b: WordRef) -> String {
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        let mut out = String::new();
        // Block, line and whether the previous piece ran to the line's end.
        let mut prev: Option<(usize, &Line, bool)> = None;
        for bi in a.block..=b.block.min(self.blocks.len().saturating_sub(1)) {
            let block = &self.blocks[bi];
            let l0 = if bi == a.block { a.line } else { 0 };
            let l1 = if bi == b.block { b.line } else { block.lines.len().saturating_sub(1) };
            for li in l0..=l1.min(block.lines.len().saturating_sub(1)) {
                let line = &block.lines[li];
                if line.words.is_empty() {
                    continue;
                }
                let w0 = if bi == a.block && li == a.line { a.word } else { 0 };
                let w1 = if bi == b.block && li == b.line { b.word } else { line.words.len() - 1 };
                let w1 = w1.min(line.words.len() - 1);
                if w0 > w1 {
                    continue;
                }
                let start = line.words[w0].range[0] as usize;
                let end = line.words[w1].range[1] as usize;
                let piece = char_slice(&line.text, start, end);
                if let Some((pb, pl, to_end)) = prev {
                    if pb != bi {
                        out.push('\n');
                    } else {
                        let (drop_hyphen, sep) = line_join(pl, piece);
                        if drop_hyphen && to_end {
                            out.pop();
                        }
                        out.push_str(if drop_hyphen && !to_end { " " } else { sep });
                    }
                }
                out.push_str(piece);
                prev = Some((bi, line, w1 == line.words.len() - 1));
            }
        }
        out
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("TextLayer serialises")
    }

    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(self).expect("TextLayer serialises")
    }

    pub fn from_json(s: &str) -> Result<TextLayer, serde_json::Error> {
        serde_json::from_str(s)
    }
}
