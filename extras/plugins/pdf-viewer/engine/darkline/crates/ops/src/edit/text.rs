//! Editing text where it stands, within PDF's limits. A page's text is glyph runs (one text
//! showing operator each: codes in a font, at positions), not paragraphs; there's no reflow.
//! [`runs`] reads each run's text through its font as the renderer does (`hayro-font`: the
//! font's `ToUnicode`, encoding and glyph names). [`edit`] changes one run: the glyphs before and
//! after the change stay exactly as they were (codes and kerning), the changed part is set in
//! the run's own font where its embedded program has the glyphs (a subset often lacks some),
//! then in another subset of the same face the document embeds ([`super::faces`]: the Arm
//! manual's LiberationSerif is eight subsets), then in glyphs a fully embedded program has that
//! the text never used, and otherwise down the font chain ([`super::chain`]: the system's copy
//! of the face when its widths are the PDF's, a bundled font drawn to its widths, one of its
//! kind, the system's font for the script), which the result says ([`Setting::fallbacks`]), so
//! the app can say so.
//!
//! Fonts an edit writes are new objects the file's parser hasn't seen: they're read back from
//! what was written (their ToUnicode map and program), so an edited line previews, reads and
//! edits again before it's saved.

use super::chain::{self, Style};
use super::content::{Operation, parse, parse_spans, splice};
use super::redact::{FontInfo, font_info};
use super::scripts::Setter;
use super::stamp::{add_resource, new_stream, win_ansi};
use super::{EditDoc, PageGeom};
use crate::pdf::{Dict, Obj, Ref};
use crate::util::invalid;
use hayro_font::{FontCache, FontGlyph, FontQuery, GlyphId};
use kurbo::{Affine, Point};
use reader_core::{Error, ErrorKind, Result};
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[cfg(target_arch = "wasm32")]
pub use super::chain::add_bundled;
pub use super::chain::{BUNDLED_FILES, Fallback, Kind as FallbackKind, SERIF_FILES, bundled_ready, bundled_serif_faces};
pub use super::faces::{Search, generation as fonts_generation, ready as fonts_ready, set_font_cache_dir};

/// Build what edits on `page` look fonts up in, ahead (on a worker, as the app does when Edit
/// text starts): the document's index of its fonts ([`super::faces`]), and the font chain's
/// faces for the page's fonts (the system's font list read, the bundled faces inflated: the first
/// look took 36 ms on Linux), so a keystroke waits on neither.
pub fn prepare_fonts(d: &EditDoc, page: usize) {
    super::faces::prepare(d, page);
    let cache = FontCache::new();
    let mut faces = HashMap::new();
    if walk(d, page, &cache, &mut faces).is_ok() {
        for f in faces.values().filter(|f| !f.type3) {
            let _ = chain::candidates(&f.name, f.style(), &f.widths());
        }
    }
}

/// A run of text: one text showing operator.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    /// Its place among the page's text showing operators (what [`edit`] takes).
    pub index: usize,
    pub text: String,
    /// Page space.
    pub rect: [f64; 4],
    /// The font size, in page space points.
    pub size: f64,
    /// The font's name (without a subset's tag).
    pub font: String,
    /// Why it can't be edited, when it can't.
    pub blocked: Option<String>,
}

/// What a run's font can set: the characters of its face (its program's, or for a font that
/// isn't embedded the standard encoding's; the document's other subsets of it; the system's copy
/// of it when its widths are the PDF's), and for a text asked about, where the chain sets the
/// characters the face lacks and which no font has.
#[derive(Clone, Debug, PartialEq)]
pub struct Coverage {
    pub font: String,
    pub chars: HashSet<char>,
    pub embedded: bool,
    /// The text's characters set in other fonts, by font (none of kind `Same`: those are in
    /// `chars`).
    pub fallbacks: Vec<Fallback>,
    /// The text's characters no font has: an edit to it is refused.
    pub refused: Vec<char>,
}

/// How an edit was set: the characters set in a font other than the run's, by font.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Setting {
    pub fallbacks: Vec<Fallback>,
    /// What a paragraph's edit that left a line or more of space below it offers: closing it up.
    pub close_up: Option<CloseUp>,
}

/// Closing up the space an edit left below a paragraph ([`close_up`]): the paragraph's lines as
/// they are now (page space), how far up the text below it comes, and its leading.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct CloseUp {
    pub lines: Vec<[f64; 4]>,
    pub by: f64,
    pub leading: f64,
}

/// A TJ adjustment at least this far right (thousandths of an em) is a word space: TeX and
/// others space words that way, with no space glyph.
const WORD: f64 = -180.0;

#[derive(Clone, Debug)]
enum Kind {
    Code(Vec<u8>),
    Gap(f64),
}

/// One character (or ligature) of a run, with the kerning before it.
#[derive(Clone, Debug)]
struct Piece {
    ch: String,
    kind: Kind,
    pre: f64,
    /// Where it starts on the page (x, page space).
    x: f64,
    /// Which font in a coalesced run this piece belongs to: `None` is `Show::font`, `Some(k)` is
    /// `Show::extra_fonts[k]`.
    kept_font: Option<usize>,
}

#[derive(Clone)]
struct Show {
    op: usize,
    /// Exclusive end operator index in `Walk::ops` (`op + 1` for a single operator; spans
    /// intermediate `Tf` switches and subsequent `Tj`/`TJ` operators when coalesced).
    op_end: usize,
    /// Primary font for new text in this run (for a coalesced run starting in a generated fallback
    /// font, prefers an original non-written font on the line).
    font: Vec<u8>,
    /// Font active entering `op` and leaving `op_end - 1` (both equal `font` until coalesced).
    start_font: Vec<u8>,
    end_font: Vec<u8>,
    /// Additional fonts used by kept pieces in a coalesced run (`Set::Kept(k)`).
    extra_fonts: Vec<Vec<u8>>,
    size: f64,
    pieces: Vec<Piece>,
    trailing: f64,
    rect: [f64; 4],
    page_size: f64,
    blocked: Option<String>,
    /// Each glyph drawn: its program's code and the matrix taking its outline (1000 units to
    /// the em) to page space.
    glyphs: Vec<(u32, Affine)>,
    /// Where it ends (x, page space), and the fill colour it's drawn in.
    end: f64,
    color: [f32; 3],
    /// Where its first glyph is drawn from (page space, raised by its rise), the character, word
    /// and horizontal scaling it's set with, its rise, and its line's matrix (text line space to
    /// page space) as its operator finds them.
    origin: Point,
    tc: f64,
    tw: f64,
    th: f64,
    rise: f64,
    line: Affine,
    /// The operator its fill colour was set by, where that can be set again ([`GState::fill_op`]).
    fill_op: Option<Operation>,
}

/// A run's font: its widths, its program (when it loads), and the map back from characters.
pub(super) struct Face<'a> {
    info: FontInfo,
    /// Its face, as its sibling subsets share it ([`face_key`]), and its object.
    key: String,
    own: Option<Ref>,
    /// The codes its ToUnicode map gives characters for (two-byte fonts).
    mapped: Vec<u32>,
    font: Option<hayro_font::Font<'a>>,
    name: String,
    embedded: bool,
    type3: bool,
    /// Its codes set top to bottom (a vertical CMap: `Identity-V`, `UniJIS-UCS2-V`, or one of
    /// its own with `/WMode 1`).
    vertical: bool,
    flags: i64,
    italic: bool,
    inverse: OnceCell<HashMap<char, Vec<u8>>>,
    /// A font an edit wrote (a new object), read back from what was written.
    written: Option<Written>,
    /// A two-byte TrueType font's embedded program (Identity CIDs as glyph ids), for glyphs its
    /// text never used: read when first asked for.
    full: Option<Obj>,
    program: OnceCell<Option<Vec<u8>>>,
}

/// A font an edit wrote: its codes' text (its ToUnicode map), and its glyphs (a whole TrueType or
/// OpenType program whose glyph ids are its codes, or a Type 3 font's procedures).
struct Written {
    map: HashMap<u32, String>,
    program: Option<Vec<u8>>,
    procs: HashMap<u32, kurbo::BezPath>,
}

impl Written {
    /// Code `code`'s outline, 1000 units to the em.
    fn outline(&self, code: u32) -> Option<kurbo::BezPath> {
        match &self.program {
            Some(p) => glyph_outline(p, code, None),
            None => self.procs.get(&code).cloned(),
        }
    }
}

/// Glyph `gid`'s outline in a TrueType or OpenType program, 1000 units to the em; hinted for
/// `ppem` pixels to the em when given (as the renderer hints the page).
fn glyph_outline(program: &[u8], gid: u32, ppem: Option<f32>) -> Option<kurbo::BezPath> {
    use skrifa::MetadataProvider;
    use skrifa::instance::{LocationRef, Size};
    use skrifa::outline::{DrawSettings, HintingInstance, HintingOptions, OutlinePen};
    use skrifa::raw::TableProvider;
    struct Pen(kurbo::BezPath, f64);
    impl OutlinePen for Pen {
        fn move_to(&mut self, x: f32, y: f32) {
            self.0.move_to((x as f64 * self.1, y as f64 * self.1));
        }
        fn line_to(&mut self, x: f32, y: f32) {
            self.0.line_to((x as f64 * self.1, y as f64 * self.1));
        }
        fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
            self.0.quad_to((cx as f64 * self.1, cy as f64 * self.1), (x as f64 * self.1, y as f64 * self.1));
        }
        fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
            let k = self.1;
            self.0.curve_to((a as f64 * k, b as f64 * k), (c as f64 * k, d as f64 * k), (x as f64 * k, y as f64 * k));
        }
        fn close(&mut self) {
            self.0.close_path();
        }
    }
    let f = skrifa::FontRef::new(program).ok()?;
    let upem = f.head().ok()?.units_per_em().max(16) as f64;
    let outlines = f.outline_glyphs();
    let g = outlines.get(skrifa::GlyphId::new(gid))?;
    let mut pen = Pen(kurbo::BezPath::new(), 1000.0 / upem);
    match ppem.and_then(|p| HintingInstance::new(&outlines, Size::new(p), LocationRef::default(), HintingOptions::default()).ok().map(|h| (h, p))) {
        Some((h, p)) => {
            // Hinted at the pixel size: drawn in pixels, back to thousandths of an em.
            pen.1 = 1000.0 / p as f64;
            g.draw(DrawSettings::hinted(&h, false), &mut pen).ok()?;
        }
        None => {
            g.draw(DrawSettings::unhinted(Size::unscaled(), LocationRef::default()), &mut pen).ok()?;
        }
    }
    Some(pen.0)
}

/// A ToUnicode map's single codes and their text (`bfchar`, which is all an edit writes).
fn cmap_chars(cmap: &[u8]) -> HashMap<u32, String> {
    let mut out = HashMap::new();
    let s = String::from_utf8_lossy(cmap);
    for block in s.split("beginbfchar").skip(1) {
        let body = block.split("endbfchar").next().unwrap_or("");
        let hex: Vec<&str> = body.split(['<', '>']).map(str::trim).filter(|x| !x.is_empty() && x.chars().all(|c| c.is_ascii_hexdigit())).collect();
        for pair in hex.chunks(2) {
            let [code, text] = pair else { continue };
            let units: Vec<u16> = (0..text.len() / 4).filter_map(|i| u16::from_str_radix(&text[i * 4..i * 4 + 4], 16).ok()).collect();
            if let Ok(code) = u32::from_str_radix(code, 16) {
                out.insert(code, String::from_utf16_lossy(&units));
            }
        }
    }
    out
}

/// A Type 3 glyph procedure's path (as an edit writes them: `m l c h`, thousandths of an em).
fn proc_path(ops: &[u8]) -> kurbo::BezPath {
    let mut p = kurbo::BezPath::new();
    let mut nums: Vec<f64> = Vec::new();
    for tok in String::from_utf8_lossy(ops).split_ascii_whitespace() {
        if let Ok(v) = tok.parse::<f64>() {
            nums.push(v);
            continue;
        }
        match (tok, nums.as_slice()) {
            ("m", [.., x, y]) => p.move_to((*x, *y)),
            ("l", [.., x, y]) => p.line_to((*x, *y)),
            ("c", [.., a, b, c, d, x, y]) => p.curve_to((*a, *b), (*c, *d), (*x, *y)),
            ("h", _) => p.close_path(),
            _ => {}
        }
        nums.clear();
    }
    p
}

/// A font an edit wrote, read back from its objects.
fn written(d: &EditDoc, dict: &Dict) -> Written {
    let map = match d.dget(dict, b"ToUnicode") {
        Some(Obj::Stream(s)) => d.stream_decoded(&s).map(|b| cmap_chars(&b)).unwrap_or_default(),
        _ => HashMap::new(),
    };
    let desc = d
        .dget(dict, b"DescendantFonts")
        .and_then(|a| a.as_array().and_then(|a| a.first().cloned()))
        .map(|x| d.resolve(&x))
        .and_then(|x| x.as_dict().cloned())
        .and_then(|df| d.dget(&df, b"FontDescriptor"))
        .and_then(|x| x.as_dict().cloned());
    let program = desc.and_then(|fd| [b"FontFile2".as_slice(), b"FontFile3"].iter().find_map(|k| match d.dget(&fd, k) {
        Some(Obj::Stream(s)) => d.stream_decoded(&s),
        _ => None,
    }));
    let mut procs = HashMap::new();
    if program.is_none()
        && let (Some(Obj::Dict(cp)), Some(Obj::Dict(enc))) = (d.dget(dict, b"CharProcs"), d.dget(dict, b"Encoding"))
        && let Some(Obj::Array(diffs)) = d.dget(&enc, b"Differences")
    {
        let mut code = 0u32;
        for x in diffs.iter().map(|x| d.resolve(x)) {
            match x.as_f64() {
                Some(c) => code = c as u32,
                None => {
                    if let Some(Obj::Stream(s)) = x.as_name().and_then(|n| d.dget(&cp, n))
                        && let Some(b) = d.stream_decoded(&s)
                    {
                        procs.insert(code, proc_path(&b));
                    }
                    code += 1;
                }
            }
        }
    }
    Written { map, program, procs }
}

pub(crate) fn resolver() -> hayro_font::FontResolverFn {
    Arc::new(|q: &FontQuery| match q {
        FontQuery::Standard(s) => s.try_get_font_data(),
        FontQuery::Fallback(_) => None,
    })
}

pub(crate) fn cmaps() -> hayro_font::CMapResolverFn {
    Arc::new(hayro_font::hayro_cmap::load_embedded)
}

/// WinAnsi codes and their characters, for fonts whose program doesn't load.
fn win_ansi_table() -> HashMap<u32, char> {
    let extra = "€‚ƒ„…†‡ˆ‰Š‹ŒŽ‘’“”•–—˜™š›œžŸ";
    (0x20u32..0x7f).chain(0xa0..=0xff).filter_map(char::from_u32).chain(extra.chars()).filter_map(|c| win_ansi(&c.to_string()).ok().filter(|b| b.len() == 1).map(|b| (b[0] as u32, c))).collect()
}

/// A font's name without a subset's tag (`ABCDEF+`).
fn base_name(dict: &Dict) -> String {
    let base = String::from_utf8_lossy(dict.name(b"BaseFont").unwrap_or(b"")).into_owned();
    match base.split_once('+') {
        Some((tag, rest)) if tag.len() == 6 && tag.chars().all(|c| c.is_ascii_uppercase()) => rest.to_string(),
        _ => base,
    }
}

/// The codes a ToUnicode map gives characters for: its `bfchar` and `bfrange` sources, at most
/// 65,536 of them.
fn cmap_codes(cmap: &[u8]) -> Vec<u32> {
    const MAX: usize = 1 << 16;
    let mut out = Vec::new();
    // In a bfchar entry (source, target) or a bfrange one (low, high, target): the items read.
    let (mut per, mut items, mut depth) = (0, Vec::<Option<u32>>::new(), 0usize);
    let mut i = 0;
    while i < cmap.len() && out.len() < MAX {
        let b = cmap[i];
        let item = match b {
            b'<' => {
                let end = cmap[i + 1..].iter().position(|x| *x == b'>').map_or(cmap.len(), |p| i + 1 + p);
                let hex: String = cmap[i + 1..end].iter().filter(|x| !x.is_ascii_whitespace()).map(|x| *x as char).collect();
                i = end + 1;
                (depth == 0).then(|| u32::from_str_radix(&hex, 16).ok())
            }
            b'[' => {
                depth += 1;
                i += 1;
                None
            }
            b']' => {
                depth = depth.saturating_sub(1);
                i += 1;
                (depth == 0).then_some(None)
            }
            b'%' => {
                i += cmap[i..].iter().position(|x| *x == b'\n').unwrap_or(cmap.len() - i);
                None
            }
            b'/' | b'a'..=b'z' | b'A'..=b'Z' => {
                let end = cmap[i + 1..].iter().position(|x| !x.is_ascii_alphanumeric()).map_or(cmap.len(), |p| i + 1 + p);
                let word = &cmap[i..end];
                i = end;
                match word {
                    b"beginbfchar" => (per, items) = (2, Vec::new()),
                    b"beginbfrange" => (per, items) = (3, Vec::new()),
                    b"endbfchar" | b"endbfrange" => per = 0,
                    _ => {}
                }
                (word[0] == b'/' && depth == 0).then_some(None)
            }
            _ => {
                i += 1;
                None
            }
        };
        let Some(item) = item.filter(|_| per > 0) else { continue };
        items.push(item);
        if items.len() < per {
            continue;
        }
        match (per, items[0], items.get(1).copied().flatten()) {
            (2, Some(c), _) => out.push(c),
            (3, Some(lo), Some(hi)) if lo <= hi => out.extend((lo..=hi).take(MAX - out.len())),
            _ => {}
        }
        items.clear();
    }
    out
}

/// What sibling subsets of a face share: its name, its subtype and whether its codes are two
/// bytes (each subset's own codes and widths are its own).
pub(super) fn face_key(dict: &Dict) -> String {
    let subtype = String::from_utf8_lossy(dict.name(b"Subtype").unwrap_or(b"")).into_owned();
    format!("{}\u{0}{subtype}", base_name(dict))
}

impl<'a> Face<'a> {
    pub(super) fn load(d: &'a EditDoc, cache: &FontCache<'a>, entry: &Obj) -> Face<'a> {
        let dict = d.resolve(entry).as_dict().cloned().unwrap_or_default();
        let info = font_info(d, &dict);
        let name = base_name(&dict);
        let key = face_key(&dict);
        let mapped = match d.dget(&dict, b"ToUnicode") {
            Some(Obj::Stream(s)) if info.two_byte => d.stream_decoded(&s).map(|b| cmap_codes(&b)).unwrap_or_default(),
            _ => Vec::new(),
        };
        let fd = d
            .dget(&dict, b"FontDescriptor")
            .or_else(|| d.dget(&dict, b"DescendantFonts").and_then(|a| a.as_array().and_then(|a| a.first().cloned())).map(|x| d.resolve(&x)).and_then(|x| x.as_dict().and_then(|x| d.dget(x, b"FontDescriptor"))))
            .and_then(|x| x.as_dict().cloned())
            .unwrap_or_default();
        let embedded = [b"FontFile".as_slice(), b"FontFile2", b"FontFile3"].iter().any(|k| fd.has(k));
        let flags = d.dget(&fd, b"Flags").and_then(|x| x.as_f64()).unwrap_or(0.0) as i64;
        let italic = d.dget(&fd, b"ItalicAngle").and_then(|x| x.as_f64()).is_some_and(|a| a.abs() > 0.5) || flags & 64 != 0;
        let font = entry
            .as_ref()
            .filter(|r| (r.src as usize) < d.source_count())
            .and_then(|r| d.source(r.src as usize).hayro_dict(r.num, r.gn))
            .and_then(|hd| cache.font(&hd, &resolver(), &cmaps()));
        let type3 = dict.name(b"Subtype") == Some(b"Type3");
        let vertical = match d.dget(&dict, b"Encoding") {
            Some(Obj::Name(n)) => n.ends_with(b"-V"),
            Some(Obj::Stream(s)) => d.dget(&s.dict, b"WMode").and_then(|w| w.as_f64()) == Some(1.0),
            _ => false,
        };
        let new = entry.as_ref().is_some_and(|r| r.is_new());
        // A new font with a ToUnicode map is one an edit set text in (a stamp's standard font,
        // with none, reads as standard fonts do).
        let written = new.then(|| written(d, &dict)).filter(|w| !w.map.is_empty());
        // A two-byte TrueType font whose CIDs are its glyph ids, embedded whole (its name has no
        // subset's tag: a tagged program is one by its own say, ISO 32000 9.6.4): its other glyphs.
        let whole = dict.name(b"BaseFont").is_some_and(|b| b == name.as_bytes());
        let df = d.dget(&dict, b"DescendantFonts").and_then(|a| a.as_array().and_then(|a| a.first().cloned())).map(|x| d.resolve(&x)).and_then(|x| x.as_dict().cloned());
        let full = df
            .filter(|df| whole && !new && info.two_byte && dict.name(b"Encoding") == Some(b"Identity-H") && df.name(b"Subtype") == Some(b"CIDFontType2") && d.dget(df, b"CIDToGIDMap").is_none_or(|m| m.as_name() == Some(b"Identity")))
            .and_then(|_| fd.get(b"FontFile2").cloned());
        Face { info, key, own: entry.as_ref(), mapped, font, name, embedded, type3, vertical, flags, italic, inverse: OnceCell::new(), written, full, program: OnceCell::new() }
    }

    /// Glyph `c` of a fully embedded two-byte TrueType program that its text never used: its
    /// glyph id (the code it takes) and advance (thousandths of an em).
    fn unused_glyph(&self, d: &EditDoc, c: char) -> Option<(u16, f64)> {
        use skrifa::MetadataProvider;
        use skrifa::raw::TableProvider;
        let p = self.program.get_or_init(|| match self.full.as_ref().map(|o| d.resolve(o)) {
            Some(Obj::Stream(s)) => d.stream_decoded(&s),
            _ => None,
        });
        let f = skrifa::FontRef::new(p.as_deref()?).ok()?;
        let gid = f.charmap().map(c)?;
        let k = 1000.0 / f.head().ok()?.units_per_em().max(16) as f64;
        let adv = f.glyph_metrics(skrifa::instance::Size::unscaled(), skrifa::instance::LocationRef::default()).advance_width(gid)? as f64 * k;
        let drawn = c.is_whitespace() || f.glyph_metrics(skrifa::instance::Size::unscaled(), skrifa::instance::LocationRef::default()).bounds(gid).is_some_and(|b| b.x_max > b.x_min);
        (drawn && gid.to_u32() <= 0xffff).then_some((gid.to_u32() as u16, adv))
    }

    /// Each character the font draws and its width, thousandths of an em (for the chain's check
    /// of a system copy of the face).
    fn widths(&self) -> Vec<(char, f64)> {
        self.inverse()
            .iter()
            .map(|(c, b)| {
                let code = b.iter().fold(0u32, |a, &x| a << 8 | x as u32);
                (*c, self.info.widths.get(&code).copied().unwrap_or(self.info.default) * self.info.scale * 1000.0)
            })
            .collect()
    }

    /// The text code `code` stands for.
    fn decode(&self, code: u32) -> Option<String> {
        match &self.font {
            Some(f) => match f.glyph(f.map_code(code), code) {
                FontGlyph::Outline(g) => g.as_unicode().map(|b| match b {
                    hayro_font::hayro_cmap::BfString::Char(c) => c.to_string(),
                    hayro_font::hayro_cmap::BfString::String(s) => s,
                }),
                FontGlyph::Type3(_) => None,
            },
            None => match &self.written {
                Some(w) => w.map.get(&code).cloned(),
                None if !self.info.two_byte && !self.embedded => win_ansi_table().get(&code).map(|c| c.to_string()),
                None => None,
            },
        }
    }

    /// Whether the font's program draws `code` (a subset's missing glyphs map to nothing, or
    /// to an empty outline, or have no width).
    fn draws(&self, code: u32, ch: char) -> bool {
        if self.info.widths.get(&code).is_some_and(|w| *w <= 0.0) && !ch.is_whitespace() {
            return false;
        }
        // A simple font's code outside its widths is drawn at the missing width (none, mostly):
        // a glyph its program has but its text never used isn't to be had that way.
        if !self.info.two_byte && self.embedded && !self.info.widths.contains_key(&code) {
            return false;
        }
        if let Some(w) = &self.written {
            return w.map.contains_key(&code) && (ch.is_whitespace() || w.outline(code).is_some_and(|o| !o.elements().is_empty()));
        }
        match &self.font {
            Some(f) => {
                let gid = f.map_code(code);
                if gid == GlyphId::NOTDEF {
                    return false;
                }
                match f.glyph(gid, code) {
                    FontGlyph::Outline(g) => ch.is_whitespace() || !g.outline().elements().is_empty(),
                    FontGlyph::Type3(_) => false,
                }
            }
            None => !self.embedded,
        }
    }

    fn bytes(&self, code: u32) -> Vec<u8> {
        if self.info.two_byte { vec![(code >> 8) as u8, code as u8] } else { vec![code as u8] }
    }

    /// Each character the font can set, and its code (the first code found for it).
    pub(super) fn inverse(&self) -> &HashMap<char, Vec<u8>> {
        self.inverse.get_or_init(|| {
            // A two-byte font's codes: those with widths, and those its ToUnicode maps (a glyph
            // of the default width isn't in the widths: the Arm manual's LiberationSerif sets
            // its digits and half its lowercase at its default 500).
            let codes: Vec<u32> = if self.info.two_byte {
                let mut c: Vec<u32> = self.info.widths.keys().copied().chain(self.mapped.iter().copied()).filter(|c| *c <= 0xffff).collect();
                c.sort_unstable();
                c.dedup();
                c
            } else {
                (0..=255).collect()
            };
            let mut m = HashMap::new();
            for code in codes {
                let Some(s) = self.decode(code) else { continue };
                let mut chars = s.chars();
                let (Some(ch), None) = (chars.next(), chars.next()) else { continue };
                if !m.contains_key(&ch) && self.draws(code, ch) {
                    m.insert(ch, self.bytes(code));
                }
            }
            m
        })
    }

    /// Its kind (sans, serif, mono), weight and slant, from its flags and name.
    fn style(&self) -> Style {
        let n = self.name.to_ascii_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| n.contains(w));
        let mono = self.flags & 1 != 0 || has(&["courier", "mono", "cmtt", "sftt", "consol", "menlo", "code"]);
        let serif = self.flags & 2 != 0 || has(&["times", "roman", "serif", "cmr", "nimbusrom", "georgia", "garamond", "minion", "cambria", "palatino", "caslon", "baskerville", "sfrm", "lmroman", "libertine", "book"]);
        let bold = self.flags & (1 << 18) != 0 || has(&["bold", "black", "heavy", "semibold", "demi", "medi", "cmbx", "sfbx"]);
        let italic = self.italic || has(&["italic", "oblique", "ital", "cmti", "cmsl", "sfti", "sfsl"]);
        let sans = has(&["sans", "helvetica", "arial", "grotesk", "gothic"]);
        Style { mono, serif: serif && !sans, bold, italic }
    }
}

#[derive(Clone)]
struct GState {
    ctm: Affine,
    font: Option<Vec<u8>>,
    size: f64,
    tc: f64,
    tw: f64,
    th: f64,
    tl: f64,
    rise: f64,
    fill: [f32; 3],
    /// The operator that set the fill colour, where it's a device colour (to set it again); none
    /// after one in a colour space of the page's own.
    fill_op: Option<Operation>,
}

/// A fill colour from gray, RGB or CMYK components.
fn device_color(v: &[f64]) -> Option<[f32; 3]> {
    let c = |x: f64| x.clamp(0.0, 1.0) as f32;
    match v {
        [g] => Some([c(*g); 3]),
        [r, g, b] => Some([c(*r), c(*g), c(*b)]),
        [cy, m, y, k] => Some([c((1.0 - cy) * (1.0 - k)), c((1.0 - m) * (1.0 - k)), c((1.0 - y) * (1.0 - k))]),
        _ => None,
    }
}

fn affine_of(ops: &[Obj]) -> Option<Affine> {
    let v: Vec<f64> = ops.iter().filter_map(|o| o.as_f64()).collect();
    (v.len() == 6).then(|| Affine::new([v[0], v[1], v[2], v[3], v[4], v[5]]))
}

/// A page's content, parsed, with its text runs.
struct Walk {
    ops: Vec<Operation>,
    /// The content as read (its streams decoded, one after another, a newline after each), where
    /// each operation is in it, and where each stream's part is.
    content: Vec<u8>,
    spans: Vec<std::ops::Range<usize>>,
    parts: Vec<std::ops::Range<usize>>,
    /// Whether the content parsed to its end (only then is writing it back safe: what follows a
    /// malformed part would be lost).
    complete: bool,
    shows: Vec<Show>,
    fonts: Dict,
    pid: Ref,
}

fn walk<'a>(d: &'a EditDoc, page: usize, cache: &FontCache<'a>, faces: &mut HashMap<Vec<u8>, Face<'a>>) -> Result<Walk> {
    let pid = d.page(page)?;
    let g = PageGeom::of(d, pid);
    let to_page = g.to_page();
    let to_text = g.to_text();
    let pd = d.get_dict(pid).ok_or_else(|| Error::new(ErrorKind::InvalidPdf, "page object missing"))?;
    let mut content = Vec::new();
    let parts: Vec<Obj> = match pd.get(b"Contents").map(|c| d.resolve(c)) {
        Some(Obj::Array(a)) => a,
        Some(s @ Obj::Stream(_)) => vec![s],
        _ => vec![],
    };
    let mut ranges = Vec::new();
    for part in parts {
        let at = content.len();
        if let Obj::Stream(s) = d.resolve(&part) {
            content.extend(d.stream_decoded(&s).ok_or_else(|| Error::new(ErrorKind::Unsupported, format!("page {}: a content stream doesn't decode", page + 1)))?);
            content.push(b'\n');
        }
        ranges.push(at..content.len());
    }
    let res = d.inherited(pid, b"Resources").map(|o| d.resolve(&o)).and_then(|o| o.as_dict().cloned()).unwrap_or_default();
    let fonts = d.dget(&res, b"Font").and_then(|f| f.as_dict().cloned()).unwrap_or_default();
    let (ops, spans, complete) = parse_spans(&content);
    let mut gs = GState { ctm: Affine::IDENTITY, font: None, size: 0.0, tc: 0.0, tw: 0.0, th: 1.0, tl: 0.0, rise: 0.0, fill: [0.0; 3], fill_op: Some(Operation::new("g", vec![Obj::Int(0)])) };
    let mut stack: Vec<GState> = Vec::new();
    let (mut tm, mut tlm) = (Affine::IDENTITY, Affine::IDENTITY);
    let mut shows = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        let o = op.operands.as_slice();
        let n = |k: usize| o.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0);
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
            "BT" => (tm, tlm) = (Affine::IDENTITY, Affine::IDENTITY),
            "Tf" => {
                gs.font = o.first().and_then(|x| x.as_name()).map(|x| x.to_vec());
                gs.size = n(1);
            }
            "g" | "rg" | "k" | "sc" | "scn" => {
                let v: Vec<f64> = o.iter().filter_map(|x| x.as_f64()).collect();
                if let Some(c) = device_color(&v) {
                    gs.fill = c;
                }
                gs.fill_op = matches!(op.operator.as_str(), "g" | "rg" | "k").then(|| op.clone());
            }
            "cs" => gs.fill_op = None,
            "Tc" => gs.tc = n(0),
            "Tw" => gs.tw = n(0),
            "Tz" => gs.th = n(0) / 100.0,
            "TL" => gs.tl = n(0),
            "Ts" => gs.rise = n(0),
            "Td" | "TD" => {
                if op.operator == "TD" {
                    gs.tl = -n(1);
                }
                tlm *= Affine::translate((n(0), n(1)));
                tm = tlm;
            }
            "Tm" => {
                if let Some(m) = affine_of(o) {
                    (tm, tlm) = (m, m);
                }
            }
            "T*" => {
                tlm *= Affine::translate((0.0, -gs.tl));
                tm = tlm;
            }
            "Tj" | "TJ" | "'" | "\"" => {
                let items: Vec<Obj> = match op.operator.as_str() {
                    "TJ" => o.first().and_then(|a| a.as_array().cloned()).unwrap_or_default(),
                    "Tj" => o.first().cloned().into_iter().collect(),
                    "'" => {
                        tlm *= Affine::translate((0.0, -gs.tl));
                        tm = tlm;
                        o.first().cloned().into_iter().collect()
                    }
                    _ => {
                        (gs.tw, gs.tc) = (n(0), n(1));
                        tlm *= Affine::translate((0.0, -gs.tl));
                        tm = tlm;
                        o.get(2).cloned().into_iter().collect()
                    }
                };
                let fname = gs.font.clone().unwrap_or_default();
                if !faces.contains_key(&fname) {
                    let face = match fonts.get(&fname) {
                        Some(entry) => Face::load(d, cache, entry),
                        None => Face::load(d, cache, &Obj::Null),
                    };
                    faces.insert(fname.clone(), face);
                }
                let f = &faces[&fname];
                let trm = |tm: Affine| gs.ctm * tm * Affine::new([gs.size * gs.th, 0.0, 0.0, gs.size, 0.0, gs.rise]);
                // Read in text space, before the page's `/Rotate`: a page turned a quarter or half
                // turn leaves its text upright where it's set (it's the page that's turned), and
                // still blocks text a producer turned or slanted itself.
                let m = (to_text * trm(tm)).as_coeffs();
                let mut blocked = None;
                if f.type3 {
                    blocked = Some("Text in a Type 3 font (drawn glyph by glyph) can't be edited.".to_string());
                } else if f.vertical {
                    blocked = Some("Text set top to bottom can't be edited yet.".into());
                } else if !f.info.known {
                    blocked = Some("This text's font uses an encoding the editor can't read.".into());
                } else if gs.size == 0.0 || m[1].abs() > 1e-3 * m[0].abs() || m[2].abs() > 1e-3 * m[3].abs() || m[0] <= 0.0 || m[3] >= 0.0 {
                    blocked = Some("Turned or slanted text can't be edited yet.".into());
                }
                let (mut pieces, mut pre, mut glyphs) = (Vec::new(), 0.0, Vec::new());
                let x_at = |tm: Affine| (to_page * trm(tm) * Point::ZERO).x;
                let origin = to_page * trm(tm) * Point::ZERO;
                let mut bb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
                let mut grow = |t: Affine, w: f64| {
                    for (x, y) in [(0.0, f.info.descent), (w, f.info.descent), (0.0, f.info.ascent), (w, f.info.ascent)] {
                        let p = to_page * t * Point::new(x, y);
                        bb = [bb[0].min(p.x), bb[1].min(p.y), bb[2].max(p.x), bb[3].max(p.y)];
                    }
                };
                for it in &items {
                    match it {
                        Obj::Str(bytes) => {
                            let step = if f.info.two_byte { 2 } else { 1 };
                            for cb in bytes.chunks(step) {
                                let code = cb.iter().fold(0u32, |a, &b| a << 8 | b as u32);
                                let w0 = f.info.widths.get(&code).copied().unwrap_or(f.info.default) * f.info.scale;
                                grow(trm(tm), w0);
                                let x = x_at(tm);
                                glyphs.push((code, to_page * trm(tm) * Affine::scale(0.001)));
                                let space = if step == 1 && code == 32 { gs.tw } else { 0.0 };
                                tm *= Affine::translate(((w0 * gs.size + gs.tc + space) * gs.th, 0.0));
                                let ch = f.decode(code).unwrap_or_else(|| {
                                    if blocked.is_none() {
                                        blocked = Some("This text's font doesn't say which characters its glyphs are, so it can't be read to edit.".into());
                                    }
                                    "\u{FFFD}".into()
                                });
                                pieces.push(Piece { ch, kind: Kind::Code(cb.to_vec()), pre: std::mem::take(&mut pre), x, kept_font: None });
                            }
                        }
                        other => {
                            let Some(v) = other.as_f64() else { continue };
                            let x = x_at(tm);
                            tm *= Affine::translate((-v / 1000.0 * gs.size * gs.th, 0.0));
                            if v + pre <= WORD && !pieces.is_empty() {
                                pieces.push(Piece { ch: " ".into(), kind: Kind::Gap(v + pre), pre: 0.0, x, kept_font: None });
                                pre = 0.0;
                            } else {
                                pre += v;
                            }
                        }
                    }
                }
                // Right-to-left text reads here in the order it's drawn, not the order it's
                // written: typing into it would come out reversed.
                let rtl = |c: &char| matches!(*c as u32, 0x0590..=0x08ff | 0xfb1d..=0xfdff | 0xfe70..=0xfefe);
                let (r, l) = pieces.iter().flat_map(|p| p.ch.chars()).fold((0, 0), |(r, l), c| if rtl(&c) { (r + 1, l) } else if c.is_alphabetic() { (r, l + 1) } else { (r, l) });
                if blocked.is_none() && r > l {
                    blocked = Some("Right-to-left text can't be edited yet.".into());
                }
                let page_size = (m[2] * m[2] + m[3] * m[3]).sqrt();
                if bb[0] > bb[2] {
                    bb = [0.0; 4];
                }
                let end = x_at(tm);
                shows.push(Show { op: i, op_end: i + 1, start_font: fname.clone(), end_font: fname.clone(), extra_fonts: Vec::new(), font: fname, size: gs.size, pieces, trailing: pre, rect: bb, page_size, blocked, glyphs, end, color: gs.fill, origin, tc: gs.tc, tw: gs.tw, th: gs.th, rise: gs.rise, line: to_page * gs.ctm * tlm, fill_op: gs.fill_op.clone() });
            }
            _ => {}
        }
    }
    Ok(Walk { ops, content, spans, parts: ranges, complete, shows, fonts, pid })
}

impl Show {
    /// Font resource name that drew piece `p`.
    fn piece_font(&self, p: &Piece) -> &[u8] {
        match p.kept_font {
            Some(k) => &self.extra_fonts[k],
            None => &self.font,
        }
    }
}

/// Coalesce consecutive inline `Tj`/`TJ` runs on the same baseline separated solely by same-size
/// `Tf` font switches (such as a line where an edit switched to a fallback font for Cyrillic or
/// another script and back) so a single line stays one editable run rather than shattering into
/// separate boxes.
fn coalesce_inline(w: &mut Walk, faces: &HashMap<Vec<u8>, Face>) {
    let mut merged: Vec<Show> = Vec::with_capacity(w.shows.len());
    for mut next in std::mem::take(&mut w.shows) {
        let can_merge = merged.last().is_some_and(|cur| {
            let tol = 1e-3 * cur.size.abs().max(1.0);
            cur.blocked.is_none()
                && next.blocked.is_none()
                && matches!(w.ops[next.op].operator.as_str(), "Tj" | "TJ")
                && (next.size - cur.size).abs() <= tol
                && (next.page_size - cur.page_size).abs() <= 1e-2
                && (next.rise - cur.rise).abs() <= 1e-3
                && (next.th - cur.th).abs() <= 1e-4
                && (next.tc - cur.tc).abs() <= 1e-4
                && (next.tw - cur.tw).abs() <= 1e-4
                && next.color == cur.color
                && next.op >= cur.op_end
                && w.ops[cur.op_end..next.op].iter().all(|o| o.operator == "Tf" && o.operands.get(1).and_then(|x| x.as_f64()).is_some_and(|sz| (sz - cur.size).abs() <= tol))
        });
        if !can_merge {
            merged.push(next);
            continue;
        }
        let cur = merged.last_mut().unwrap();
        // If the run began in a generated fallback font and continues in an original font on the
        // line, make the original font the run's primary font so the UI and later edits use it.
        if faces.get(&cur.font).is_some_and(|f| f.written.is_some()) && faces.get(&next.font).is_some_and(|f| f.written.is_none()) {
            let old_font = std::mem::replace(&mut cur.font, next.font.clone());
            let old_idx = match cur.extra_fonts.iter().position(|x| x == &old_font) {
                Some(k) => k,
                None => {
                    cur.extra_fonts.push(old_font);
                    cur.extra_fonts.len() - 1
                }
            };
            for p in &mut cur.pieces {
                if p.kept_font.is_none() {
                    p.kept_font = Some(old_idx);
                } else if p.kept_font.is_some_and(|k| cur.extra_fonts[k] == cur.font) {
                    p.kept_font = None;
                }
            }
        }
        let next_kept = if next.font == cur.font {
            None
        } else {
            let idx = match cur.extra_fonts.iter().position(|x| x == &next.font) {
                Some(k) => k,
                None => {
                    cur.extra_fonts.push(next.font.clone());
                    cur.extra_fonts.len() - 1
                }
            };
            Some(idx)
        };
        if cur.trailing != 0.0 {
            if cur.trailing <= WORD && !cur.pieces.is_empty() && !next.pieces.is_empty() {
                cur.pieces.push(Piece { ch: " ".into(), kind: Kind::Gap(cur.trailing), pre: 0.0, x: cur.end, kept_font: None });
            } else if let Some(first) = next.pieces.first_mut() {
                first.pre += cur.trailing;
            }
        }
        for p in &mut next.pieces {
            p.kept_font = next_kept;
        }
        cur.op_end = next.op_end;
        cur.end_font = next.end_font;
        cur.end = next.end;
        if next.rect[2] > next.rect[0] {
            if cur.rect[2] > cur.rect[0] {
                cur.rect = [cur.rect[0].min(next.rect[0]), cur.rect[1].min(next.rect[1]), cur.rect[2].max(next.rect[2]), cur.rect[3].max(next.rect[3])];
            } else {
                cur.rect = next.rect;
            }
        }
        cur.glyphs.extend(next.glyphs);
        cur.pieces.extend(next.pieces);
        cur.trailing = next.trailing;
    }
    w.shows = merged;
}

/// Walk page `page` and coalesce inline `Tf`-switched runs on the same line.
fn walk_runs<'a>(d: &'a EditDoc, page: usize, cache: &FontCache<'a>, faces: &mut HashMap<Vec<u8>, Face<'a>>) -> Result<Walk> {
    let mut w = walk(d, page, cache, faces)?;
    coalesce_inline(&mut w, faces);
    Ok(w)
}

/// The page's text runs, in content order.
pub fn runs(d: &EditDoc, page: usize) -> Result<Vec<Run>> {
    let cache = FontCache::new();
    let mut faces = HashMap::new();
    let w = walk_runs(d, page, &cache, &mut faces)?;
    Ok(w.shows
        .iter()
        .enumerate()
        .map(|(index, s)| Run { index, text: s.pieces.iter().map(|p| p.ch.as_str()).collect(), rect: s.rect, size: s.page_size, font: faces[&s.font].name.clone(), blocked: s.blocked.clone() })
        .collect())
}

/// What run `index` of page `page` can be set in.
pub fn coverage(d: &EditDoc, page: usize, index: usize) -> Result<Coverage> {
    coverage_for(d, page, index, "", Search::Indexed)
}

/// [`coverage`], with those characters of `text` the run's font lacks that another subset of its
/// face in the document sets ([`super::faces`], looked for as far as `search` goes) counted in:
/// what setting the run to `text` uses the standard font for is what's left out.
pub fn coverage_for(d: &EditDoc, page: usize, index: usize, text: &str, search: Search) -> Result<Coverage> {
    let cache = FontCache::new();
    let mut faces = HashMap::new();
    let w = walk_runs(d, page, &cache, &mut faces)?;
    let s = w.shows.get(index).ok_or_else(|| invalid("there's no such text on the page"))?;
    let f = &faces[&s.font];
    let mut chars: HashSet<char> = f.inverse().keys().copied().collect();
    // Spaces are always possible: as the space glyph, or as a word space between glyphs.
    chars.insert(' ');
    let lacking = |chars: &HashSet<char>| {
        let mut v: Vec<char> = text.chars().filter(|c| !matches!(c, '\n' | '\r') && !chars.contains(c)).collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    let mut lack = lacking(&chars);
    if f.embedded && !f.type3 && !lack.is_empty() {
        chars.extend(super::faces::siblings(d, page, &f.key, f.own, &lack, search).into_keys());
        lack = lacking(&chars);
    }
    lack.retain(|c| f.unused_glyph(d, *c).is_none());
    chars.extend(lacking(&chars).into_iter().filter(|c| !lack.contains(c)));
    let (mut fallbacks, mut refused) = (Vec::new(), Vec::new());
    if !lack.is_empty() {
        let cands = chain::candidates(&f.name, f.style(), &f.widths());
        for c in lack {
            match cands.iter().find(|k| chain::has(&k.data, k.index, c)) {
                Some(k) if k.kind == FallbackKind::Same => {
                    chars.insert(c);
                }
                Some(k) => add_fallback(&mut fallbacks, chain::family_name(&k.data, k.index), k.kind, c),
                None => match super::scripts::covering_family(c) {
                    Some(font) => add_fallback(&mut fallbacks, font, FallbackKind::Script, c),
                    None => refused.push(c),
                },
            }
        }
    }
    Ok(Coverage { font: f.name.clone(), chars, embedded: f.embedded, fallbacks, refused })
}

/// `c` among the characters set in `font`.
fn add_fallback(v: &mut Vec<Fallback>, font: String, kind: FallbackKind, c: char) {
    match v.iter_mut().find(|x| x.font == font && x.kind == kind) {
        Some(x) if !x.chars.contains(&c) => x.chars.push(c),
        Some(_) => {}
        None => v.push(Fallback { font, kind, chars: vec![c] }),
    }
}

/// How run `index` looks set to `text`: what [`edit`] draws, glyph by glyph, worked out by making
/// the edit on a copy, so the line being typed looks as it will on the page.
#[derive(Clone, Debug, Default)]
pub struct Preview {
    /// Each glyph's outline, in page space, and (a paragraph's words in their colours) each one's
    /// fill colour: none, all in `color`.
    pub glyphs: Vec<kurbo::BezPath>,
    pub colors: Vec<[f32; 3]>,
    /// Where the caret goes before each character of the text, and after the last (x, page
    /// space), and the baseline it's on (a paragraph's lines' differ).
    pub carets: Vec<f64>,
    pub baselines: Vec<f64>,
    /// The line's area (page space) and its fill colour.
    pub rect: [f64; 4],
    pub color: [f32; 3],
    pub setting: Setting,
    /// A paragraph too long for the room it can make below it: drawn over what's there (what
    /// setting it smaller would take: [`Editing::fit`]).
    pub overflow: bool,
}

/// What a paragraph's edit does when it grows past the room it can make below it ([`edit_block`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Grow {
    /// The text below it in its column pushed down, where that fits; refused where it doesn't.
    #[default]
    Push,
    /// Set over what's below it, though never off the page.
    Overlap,
    /// Set this much smaller (a fraction of its size, a tenth smaller at most), the text below
    /// pushed down as far as that still needs.
    Fit(f64),
}

/// [`Preview`] glyphs for a screen drawing page space at `scale` device pixels per point: hinted
/// at their size there with the baseline on a whole pixel, as the renderer draws them (horizontal
/// text from 4 to 128 pixels to the em), so the line looks the same while it's typed. Once over:
/// an editor keeps an [`Editing`] while a line is typed, so a keystroke sets only its text.
pub fn preview(d: &EditDoc, page: usize, index: usize, text: &str, scale: f64, search: Search) -> Result<Preview> {
    Editing::run(d, page, index, scale)?.preview(text, search)
}

/// How a block's lines are set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    /// Lines start at one edge (the first may be indented) and end where they end.
    Left,
    Right,
    Center,
    /// Every line but the last reaches both edges.
    Justified,
}

/// A line of a block: its runs (their places among the page's), its baseline (page space from
/// the top) and where its text starts and ends.
#[derive(Clone, Debug, PartialEq)]
pub struct BlockLine {
    pub runs: Vec<usize>,
    pub baseline: f64,
    pub left: f64,
    pub right: f64,
}

/// A block of page text as an edit takes it: its lines' runs and how they're set, and when it
/// can't be edited as a paragraph, why (it's edited a line at a time then).
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub lines: Vec<BlockLine>,
    pub align: Option<Align>,
    /// The distance between its baselines (page space).
    pub leading: f64,
    pub size: f64,
    pub font: String,
    pub line_only: Option<String>,
}

/// A run's text extent on the page: where its first glyph starts and its last (not a space) ends,
/// and its baseline.
struct Extent {
    left: f64,
    right: f64,
    baseline: f64,
    /// Its glyphs' extents along the line (start, end; spaces left out).
    glyphs: Vec<(f64, f64)>,
}

fn extent(s: &Show) -> Option<Extent> {
    let ink: Vec<usize> = (0..s.pieces.len()).filter(|&k| !s.pieces[k].ch.trim().is_empty()).collect();
    let (&first, &last) = (ink.first()?, ink.last()?);
    let end = |k: usize| s.pieces.get(k + 1).map_or(s.end, |n| n.x);
    let baseline = (s.glyphs.first()?.1 * Point::ZERO).y;
    let glyphs = (first..=last).filter(|&k| !s.pieces[k].ch.trim().is_empty()).map(|k| (s.pieces[k].x, end(k))).collect();
    Some(Extent { left: s.pieces[first].x, right: end(last), baseline, glyphs })
}

/// The margin line ends meet at: the innermost of them none is short of by more than `tol`, nor
/// past by more than that, or 0.3 em for a line ending in punctuation (TeX's microtype hangs
/// hyphens and commas out into the margin, by 1.7 pt in attention and 1.8 pt in gqa, where most
/// lines may end in a hyphen); lines ending in the same character hang by the same, though (a
/// ragged paragraph's ends can fall in that window). `tails`: each line's last character.
fn margin(ends: &[f64], tails: &[char], tol: f64, size: f64) -> Option<f64> {
    let pairs = ends.iter().zip(tails);
    if pairs.clone().any(|(&x, c)| pairs.clone().any(|(&y, d)| c == d && (x - y).abs() > tol)) {
        return None;
    }
    let mut sorted = ends.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted.iter().copied().find(|&m| ends.iter().zip(tails).all(|(&x, &c)| x - m >= -tol && x - m <= past(c, tol, size)))
}

/// How far past a margin a line ending in `c` may end (see `margin`).
fn past(c: char, tol: f64, size: f64) -> f64 {
    if matches!(c, '-' | '\u{2010}' | '\u{2013}' | '\u{2014}' | ',' | '.' | ';' | ':' | '!' | '?' | '\'' | '"' | '\u{2019}' | '\u{201D}' | ')' | ']') { 0.3 * size } else { tol }
}

fn median(mut v: Vec<f64>) -> Option<f64> {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied()
}

/// A block of a page's text as an editor outlines it ([`page_blocks`]): its lines' boxes (page space,
/// top to bottom), the box they make, its type's size (page space) and font's name, and why it
/// changes a line at a time, where it does.
#[derive(Clone, Debug, PartialEq)]
pub struct PageBlock {
    pub lines: Vec<[f64; 4]>,
    pub rect: [f64; 4],
    pub size: f64,
    pub font: String,
    pub why: Option<String>,
}

/// A block told wrong, split or joined by hand: split before its line whose top-left is the point
/// (page space), or joined with the one above where its first line's top-left is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Manual {
    Split([f64; 2]),
    Join([f64; 2]),
}

/// Page `page`'s blocks: `found` (reading mode's, each its lines' boxes and why it changes a line at a
/// time, if it does), as `manual`'s splits and joins change them in turn, each checked as a
/// paragraph's edit of `d` is ([`blocks`]).
pub fn page_blocks(d: &EditDoc, page: usize, mut found: Vec<(Vec<[f64; 4]>, Option<String>)>, manual: &[Manual]) -> Result<Vec<PageBlock>> {
    let here = |l: &[f64; 4], at: [f64; 2]| (l[0] - at[0]).abs() < 2.0 && (l[1] - at[1]).abs() < 1.0;
    for m in manual {
        match *m {
            Manual::Split(p) => {
                let at = found.iter().enumerate().find_map(|(g, (ls, _))| ls.iter().skip(1).position(|l| here(l, p)).map(|k| (g, k + 1)));
                if let Some((g, k)) = at {
                    let tail = found[g].0.split_off(k);
                    let why = found[g].1.clone();
                    found.insert(g + 1, (tail, why));
                }
            }
            Manual::Join(p) => {
                let Some(g) = found.iter().position(|(ls, _)| ls.first().is_some_and(|l| here(l, p))) else { continue };
                let (top, x) = (found[g].0[0][1], [found[g].0[0][0], found[g].0[0][2]]);
                // The block above it in its column: its last line's foot nearest above.
                let foot = |ls: &Vec<[f64; 4]>| ls.last().map_or(f64::MIN, |l| l[3]);
                let above = found.iter().enumerate().filter(|(h, (ls, _))| *h != g && ls.last().is_some_and(|l| l[3] <= top + 1.0 && l[0] < x[1] && l[2] > x[0])).max_by(|a, b| foot(&a.1.0).total_cmp(&foot(&b.1.0))).map(|(h, _)| h);
                if let Some(h) = above {
                    let (ls, why) = found.remove(g);
                    let h = if h > g { h - 1 } else { h };
                    found[h].0.extend(ls);
                    found[h].1 = found[h].1.take().or(why);
                }
            }
        }
    }
    let lines: Vec<Vec<[f64; 4]>> = found.iter().map(|g| g.0.clone()).collect();
    let checked = blocks(d, page, &lines)?;
    Ok(found
        .into_iter()
        .zip(checked)
        .map(|((lines, why), b)| {
            let rect = lines.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |r, l| [r[0].min(l[0]), r[1].min(l[1]), r[2].max(l[2]), r[3].max(l[3])]);
            let why = why.or(b.line_only).or_else(|| b.align.is_none().then(|| "It can't be told how its lines are set.".to_string()));
            PageBlock { lines, rect, size: b.size, font: b.font, why }
        })
        .collect())
}

/// The blocks of page `page` the caller found (`candidates`: each block's lines' boxes, page
/// space from the top, in reading order: `reader_export::text_blocks`), each mapped to the runs
/// it holds and checked for editing as a paragraph. A block passes only when all of these hold,
/// else it's edited a line at a time and `line_only` says why: two lines or more; every run on
/// its lines editable and within them, none of another block's text over them; one face and size;
/// its baselines evenly spaced; its lines lined up at the left (the first may be indented), the
/// right, or a centre; the page's content readable to its end.
pub fn blocks(d: &EditDoc, page: usize, candidates: &[Vec<[f64; 4]>]) -> Result<Vec<Block>> {
    let cache = FontCache::new();
    let mut faces = HashMap::new();
    let w = walk(d, page, &cache, &mut faces)?;
    let extents: Vec<Option<Extent>> = w.shows.iter().map(extent).collect();
    let mut taken = vec![false; w.shows.len()];
    let mut out = Vec::new();
    // Its lines are read across the page as it's displayed, so on a page turned a quarter or half
    // turn (its text runs down it, up it, or leftwards) paragraphs are edited a line at a time.
    let turned = PageGeom::of(d, w.pid).rotate != 0;
    // Each block's lines' last characters.
    let mut tails: Vec<Vec<char>> = Vec::new();
    for lines in candidates {
        let mut bl: Vec<BlockLine> = Vec::new();
        let mut why: Option<String> = turned.then(|| "The page is turned: its text is edited a line at a time.".into());
        for r in lines {
            let mut runs: Vec<usize> = (0..w.shows.len())
                .filter(|&i| !taken[i])
                .filter(|&i| extents[i].as_ref().is_some_and(|e| e.baseline >= r[1] && e.baseline <= r[3] && e.right.min(r[2]) - e.left.max(r[0]) > 0.5 * (e.right - e.left).max(0.1)))
                .collect();
            runs.sort_by(|&a, &b| extents[a].as_ref().map_or(0.0, |e| e.left).total_cmp(&extents[b].as_ref().map_or(0.0, |e| e.left)));
            for &i in &runs {
                taken[i] = true;
            }
            let Some(e0) = runs.first().and_then(|&i| extents[i].as_ref()) else {
                why.get_or_insert_with(|| "A line of it isn't text the editor reads.".into());
                continue;
            };
            let left = e0.left;
            let right = runs.iter().filter_map(|&i| extents[i].as_ref()).map(|e| e.right).fold(f64::MIN, f64::max);
            bl.push(BlockLine { runs, baseline: e0.baseline, left, right });
        }
        let all: Vec<usize> = bl.iter().flat_map(|l| l.runs.iter().copied()).collect();
        let first = all.first().map(|&i| &w.shows[i]);
        let size = first.map_or(0.0, |s| s.page_size);
        let font = first.map_or(String::new(), |s| faces[&s.font].name.clone());
        // Lines line up within an eighth of an em (a point at least): TeX's microtype hangs a
        // comma 0.9 pt into the margin of a justified line (attention), ragged ends differ by far more.
        let tol = (0.12 * size).max(1.0);
        if why.is_none() {
            why = if bl.len() < 2 {
                Some("It's one line: edited a line at a time.".into())
            } else if !w.complete {
                Some("This page's content can't be read to its end.".into())
            } else if let Some(b) = all.iter().find_map(|&i| w.shows[i].blocked.clone()) {
                Some(b)
            } else if let Some(s0) = first
                && all.iter().any(|&i| (w.shows[i].page_size - size).abs() > 0.1 || (w.shows[i].rise - s0.rise).abs() > 0.01 || (w.shows[i].th - s0.th).abs() > 1e-3)
            {
                Some("Its text changes size, is raised or lowered, or is stretched: edited a line at a time for now.".into())
            } else if let Some(s0) = first
                && all.iter().any(|&i| w.shows[i].color != s0.color)
                && all.iter().any(|&i| w.shows[i].fill_op.is_none())
            {
                // (Its words are set in their fonts and colours again, each switched to and back.)
                Some("Its text is coloured in a way the editor can't set again: edited a line at a time.".into())
            } else if bl.iter().enumerate().any(|(k, l)| {
                // A line set wholly in styles no other line has: another thing's (a heading's last
                // line over a legend), not a paragraph's styled words.
                let style = |i: &usize| (w.shows[*i].font.clone(), w.shows[*i].color.map(f32::to_bits));
                let mine: HashSet<_> = l.runs.iter().map(style).collect();
                let others: HashSet<_> = bl.iter().enumerate().filter(|(j, _)| *j != k).flat_map(|(_, m)| m.runs.iter().map(style)).collect();
                mine.is_disjoint(&others)
            }) && all.iter().any(|&i| first.is_some_and(|s0| w.shows[i].font != s0.font || w.shows[i].color != s0.color))
            {
                Some("A line of it is set in styles none of its other lines has (another heading's or label's): edited a line at a time.".into())
            } else if lines.iter().zip(&bl).any(|(r, l)| l.runs.iter().any(|&i| w.shows[i].rect[0] < r[0] - size || w.shows[i].rect[2] > r[2] + size)) {
                Some("A run of its text reaches beyond it.".into())
            } else {
                None
            };
        }
        // Another block's text over it.
        if why.is_none() {
            let b = lines.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, r| [b[0].min(r[0]), b[1].min(r[1]), b[2].max(r[2]), b[3].max(r[3])]);
            let over = (0..w.shows.len()).any(|i| {
                !all.contains(&i) && extents[i].is_some() && {
                    let r = w.shows[i].rect;
                    r[2].min(b[2]) - r[0].max(b[0]) > 1.0 && r[3].min(b[3]) - r[1].max(b[1]) > 1.0
                }
            });
            if over {
                why = Some("Other text overlaps it.".into());
            }
        }
        // Lines broken where the text runs on, not by hand: a line breaks because the next word
        // wouldn't fit (an address, a list or a stack of labels has room left for it).
        // A line's words, from its glyphs in order however its runs cut them (a map draws a
        // label a glyph at a time): apart where a space or a gap of 0.15 em is between them.
        let words = |l: &BlockLine| -> Vec<(f64, f64)> {
            let mut g: Vec<(f64, f64)> = l.runs.iter().filter_map(|&i| extents[i].as_ref()).flat_map(|e| e.glyphs.iter().copied()).collect();
            g.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut out: Vec<(f64, f64)> = Vec::new();
            for (a, b) in g {
                match out.last_mut() {
                    Some(w) if a - w.1 < 0.15 * size => w.1 = w.1.max(b),
                    _ => out.push((a, b)),
                }
            }
            out
        };
        if why.is_none() && bl.len() >= 2 {
            let widest = bl.iter().map(|l| l.right).fold(f64::MIN, f64::max);
            let space = 0.25 * size;
            let fits = bl.windows(2).any(|p| words(&p[1]).first().is_some_and(|w| w.1 - w.0 + space < widest - p[0].right - tol));
            let few = bl[..bl.len() - 1].iter().map(|l| words(l).len()).sum::<usize>() < 3 * (bl.len() - 1);
            let cjk = all.iter().any(|&i| {
                w.shows[i].pieces.iter().any(|p| p.ch.chars().any(|c| matches!(c as u32, 0x1100..=0x11ff | 0x3040..=0x30ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff)))
            });
            let leaders = all.iter().any(|&i| w.shows[i].pieces.iter().map(|p| p.ch.as_str()).collect::<String>().contains("...."));
            why = if leaders {
                Some("It's set with leader dots (contents, an index or a table): edited a line at a time.".into())
            } else if cjk {
                Some("Chinese, Japanese and Korean paragraphs are edited a line at a time for now.".into())
            } else if few {
                Some("It's a label of a few words: edited a line at a time.".into())
            } else if fits {
                Some("Its lines are broken by hand (an address, a list, a label): edited a line at a time.".into())
            } else {
                None
            };
        }
        let gaps: Vec<f64> = bl.windows(2).map(|p| p[1].baseline - p[0].baseline).collect();
        let leading = median(gaps.clone()).unwrap_or(0.0);
        if why.is_none() && (leading <= 0.0 || gaps.iter().any(|g| (g - leading).abs() > (0.02 * leading).max(0.3))) {
            why = Some("Its lines aren't evenly spaced.".into());
        }
        let lasts: Vec<char> = bl.iter().map(|l| l.runs.iter().flat_map(|&i| w.shows[i].pieces.iter().map(|p| p.ch.as_str())).collect::<String>().trim_end().chars().last().unwrap_or(' ')).collect();
        let mut align = None;
        // A gap inside a line far wider than words have: columns or a table's cells.
        if why.is_none() && bl.iter().any(|l| words(l).windows(2).any(|p| p[1].0 - p[0].1 > 2.5 * size)) {
            why = Some("Its lines have gaps wider than between words (columns or a table): edited a line at a time.".into());
        }
        if why.is_none() && bl.len() >= 3 {
            let agree = |v: &[f64]| v.iter().fold(f64::MAX, |a, &x| a.min(x)) + tol >= v.iter().fold(f64::MIN, |a, &x| a.max(x));
            let lefts: Vec<f64> = bl.iter().map(|l| l.left).collect();
            let rights: Vec<f64> = bl.iter().map(|l| l.right).collect();
            let centres: Vec<f64> = bl.iter().map(|l| (l.left + l.right) / 2.0).collect();
            let n = bl.len();
            // The first line may be indented, or hang, by up to 4 em; lines starting apart around
            // one centre are centred.
            let centred = agree(&centres) && !agree(&lefts);
            let left = agree(&lefts[1..]) && (lefts[0] - lefts[1]).abs() <= 4.0 * size;
            // Justified: the lines but the last end at one margin (`margin`).
            let justified = left && margin(&rights[..n - 1], &lasts[..n - 1], tol, size).is_some();
            align = if justified {
                Some(Align::Justified)
            } else if centred && !left {
                Some(Align::Center)
            } else if left {
                Some(Align::Left)
            } else if agree(&rights) {
                Some(Align::Right)
            } else {
                why = Some("Its lines line up on neither side nor around a centre.".into());
                None
            };
        }
        tails.push(lasts);
        out.push(Block { lines: bl, align, leading, size, font, line_only: why });
    }
    // Two lines can't say how they're set by themselves (a justified paragraph's end and a
    // ragged one's look alike; a scrap of code's spaces look justified): they start together, and
    // the first ends at one of the page's margins (justified), or on a page without margins is
    // at least 70% as wide as its widest line from there and doesn't end a sentence (two
    // captions in a row: "Fig. 1 … / Fig. 2 …") (left); else a line at a time. The
    // page's margins: where the lines but the last of any block of three or more end together
    // (a paragraph edited a line at a time shows its margin too), or where three other blocks'
    // lines but their last end (a paragraph cut in pieces by bold run-in headings).
    let edges: Vec<(f64, f64, f64)> = out
        .iter()
        .zip(&tails)
        .filter(|(b, _)| b.lines.len() >= 3 && b.size > 0.0)
        .filter_map(|(b, t)| {
            let tol = (0.12 * b.size).max(1.0);
            let ends: Vec<f64> = b.lines[..b.lines.len() - 1].iter().map(|l| l.right).collect();
            margin(&ends, &t[..ends.len()], tol, b.size).map(|m| (median(b.lines[1..].iter().map(|l| l.left).collect()).unwrap_or(0.0), m, tol))
        })
        .collect();
    let all_lines: Vec<(f64, f64)> = out.iter().flat_map(|b| b.lines.iter().map(|l| (l.left, l.right))).collect();
    let inner_ends: Vec<(usize, f64)> = out.iter().enumerate().flat_map(|(k, b)| b.lines[..b.lines.len().saturating_sub(1)].iter().map(move |l| (k, l.right))).collect();
    for (k, (b, t)) in out.iter_mut().zip(&tails).enumerate().filter(|(_, (b, _))| b.line_only.is_none() && b.lines.len() == 2) {
        let tol = (0.12 * b.size).max(1.0);
        let (l0, l1) = (&b.lines[0], &b.lines[1]);
        let stop = matches!(t[0], '.' | ':' | ';' | '!' | '?');
        let at_margin = edges.iter().any(|&(l, r, e)| (l1.left - l).abs() <= e && l0.right - r >= -e && l0.right - r <= past(t[0], e, b.size))
            || inner_ends.iter().filter(|&&(j, r)| j != k && (r - l0.right).abs() <= tol).count() >= 3;
        let widest = all_lines.iter().filter(|(l, _)| (l - l0.left).abs() <= tol).map(|(_, r)| *r).fold(f64::MIN, f64::max);
        let margins_here = edges.iter().any(|&(l, _, t)| (l0.left - l).abs() <= t);
        if (l0.left - l1.left).abs() > tol {
            b.line_only = Some("Two lines starting apart: edited a line at a time.".into());
        } else if at_margin {
            b.align = Some(Align::Justified);
        } else if !margins_here && !stop && l0.right - l0.left >= 0.7 * (widest - l0.left) {
            b.align = Some(Align::Left);
        } else {
            b.line_only = Some("Two lines can't say how they're set: edited a line at a time.".into());
        }
    }
    Ok(out)
}

/// Placeholder font names in an edit's new operators, until the fonts are on the page: a sibling
/// subset's (this and its number among the edit's siblings), the run's own program set anew for
/// glyphs its text never used, and the run's own font where the chain's fonts hand back.
const SIB: &str = "RdrTSib";
const FULL: &[u8] = b"RdrTFull";
const BASE: &str = "RdrTBase";

mod block;
mod editing;
pub use block::{block_text, close_up, edit_block};
pub use editing::Editing;

/// What a segment of an edited run is set in.
#[derive(Clone, Copy, PartialEq)]
enum Set {
    Own,
    /// A kept piece from another font already on the coalesced line (`Show::extra_fonts[k]`).
    Kept(usize),
    /// The edit's sibling subset with this number.
    Sibling(usize),
    /// The run's own (fully embedded) program, in glyphs its text never used.
    Full,
    /// The font chain's fonts.
    Chain,
}

/// Set run `index` of page `page` to `text` (see the module's notes), checked ([`super::verify`]):
/// an edit that doesn't read back as typed, draws a glyph its font hasn't, or changes the page
/// beyond the run is undone, and the error says why.
pub fn edit(d: &mut EditDoc, page: usize, index: usize, text: &str) -> Result<Setting> {
    let before = d.clone();
    let setting = edit_with(d, page, index, text, Search::Full)?;
    if let Err(e) = check(&before, d, page, index, text) {
        *d = before;
        return Err(e);
    }
    Ok(setting)
}

/// [`edit`], setting the run in `face` instead: the run's own glyphs are emptied (they're drawn
/// in a font the caller doesn't want), and the text is set at the run's left edge and baseline,
/// at its size, in the face. For changing a document's typeface, an accent, or a script the run's
/// font has no glyphs for.
pub fn edit_in(d: &mut EditDoc, page: usize, index: usize, text: &str, face: &super::fonts::FontSpec) -> Result<Setting> {
    let before = d.clone();
    match edit_in_with(d, page, index, text, face) {
        Ok(s) => Ok(s),
        Err(e) => {
            *d = before;
            Err(e)
        }
    }
}

fn edit_in_with(d: &mut EditDoc, page: usize, index: usize, text: &str, face: &super::fonts::FontSpec) -> Result<Setting> {
    let run = runs(d, page)?.into_iter().find(|r| r.index == index).ok_or_else(|| invalid("there's no such text on the page"))?;
    if !(run.size.is_finite() && run.size > 0.0) {
        return Err(invalid("that text has no size to set the new font at"));
    }
    // Where it starts and its baseline, and the colour it's drawn in, as the line is now.
    let (x, baseline, color) = match preview(d, page, index, &run.text, 1.0, Search::Full) {
        Ok(p) if !p.carets.is_empty() && !p.baselines.is_empty() => ([p.carets[0], p.baselines[0]], p.baselines[0], [p.color[0] as f64, p.color[1] as f64, p.color[2] as f64]),
        _ => {
            let ascent = super::fonts::vertical_metrics(face, run.size).0;
            ([run.rect[0], run.rect[1] + ascent], run.rect[1] + ascent, [0.0, 0.0, 0.0])
        }
    };
    // The old glyphs go (its own font can't set the new text), then the new face sets it there.
    edit(d, page, index, "")?;
    let ascent = super::fonts::vertical_metrics(face, run.size).0;
    let item = super::fonts::TextBox {
        text: text.to_string(),
        rect: [x[0], baseline - ascent, x[0], 0.0],
        font: face.clone(),
        size: run.size,
        line_height: 1.2,
        color,
        opacity: 1.0,
        align: super::fonts::Align::Left,
        rotate_deg: 0.0,
        under: false,
        ocg: None,
        invisible: false,
        letter_spacing: 0.0,
    };
    super::fonts::add_text(d, page, &item)?;
    Ok(Setting::default())
}

/// Spaces in a row as one: an edit sets them as one word space, as PDF text has them.
fn spaced(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if !(c == ' ' && out.ends_with(' ')) {
            out.push(c);
        }
    }
    out
}

/// [`edit`]'s check of what it wrote over run `index` of page `page`.
fn check(before: &EditDoc, after: &EditDoc, page: usize, index: usize, text: &str) -> Result<()> {
    let undone = |why: String| Error::new(ErrorKind::Unsupported, format!("the edit was undone: {why}"));
    let (ca, cb) = (FontCache::new(), FontCache::new());
    let (mut fa, mut fb) = (HashMap::new(), HashMap::new());
    let wa = walk_runs(before, page, &ca, &mut fa)?;
    let wb = walk_runs(after, page, &cb, &mut fb)?;
    let old = wa.shows.get(index).ok_or_else(|| invalid("there's no such text on the page"))?;
    // The run's logical lines now: one for a single-line edit (inline font switches coalesce),
    // one per non-empty line for a multiline edit, or none when emptied.
    let n = (wb.shows.len() + 1).checked_sub(wa.shows.len()).ok_or_else(|| undone("runs of text went missing".into()))?;
    let new = wb.shows.get(index..index + n).ok_or_else(|| undone("runs of text went missing".into()))?;
    let want: Vec<String> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).filter(|l| !l.is_empty()).map(spaced).collect();
    let got: Vec<String> = new.iter().map(|s| spaced(&s.pieces.iter().map(|p| p.ch.as_str()).collect::<String>())).collect();
    if got != want {
        return Err(undone(format!("it would read “{}”, not “{}”", got.join("\n"), want.join("\n"))));
    }
    // Each glyph the edit put there (not the run's own it kept) drawn by its font.
    let kept: HashSet<(&[u8], &[u8])> = old.pieces.iter().filter_map(|p| if let Kind::Code(b) = &p.kind { Some((old.piece_font(p), b.as_slice())) } else { None }).collect();
    for s in new {
        for p in &s.pieces {
            let Kind::Code(b) = &p.kind else { continue };
            let pf = s.piece_font(p);
            let f = &fb[pf];
            let code = b.iter().fold(0u32, |a, &x| a << 8 | x as u32);
            if !kept.contains(&(pf, b.as_slice())) && !f.draws(code, p.ch.chars().next().unwrap_or(' ')) {
                return Err(undone(format!("“{}” would be drawn as nothing", p.ch)));
            }
        }
    }
    if super::verify::structure(&wa.ops) != super::verify::structure(&wb.ops) {
        return Err(undone("the page's marked content (what its tags point at) would change".into()));
    }
    // Drawn the same outside the line, as it was and as it is (a glyph's ink past its box: a
    // quarter of the line's height up and down, half of it each side).
    let mut r = old.rect;
    for s in new {
        r = [r[0].min(s.rect[0]), r[1].min(s.rect[1]), r[2].max(s.rect[2]), r[3].max(s.rect[3])];
    }
    let h = r[3] - r[1];
    let area = [r[0] - h / 2.0, r[1] - h / 4.0, r[2] + h / 2.0, r[3] + h / 4.0];
    if let Some(px) = super::verify::changed_outside(before, after, page, area)?
        && px > 0
    {
        return Err(undone(format!("it would change the page outside the line ({px} pixels)")));
    }
    Ok(())
}

/// A new Type0 font that sets glyphs of a run's fully embedded two-byte TrueType program its text
/// never used (`glyphs`: glyph id, its character and width): the font's own descriptor (so its
/// program, unchanged and not copied), with widths and a ToUnicode map of its own. Nothing the
/// file has changes.
fn full_font(d: &mut EditDoc, font: &Dict, glyphs: &FullGlyphs) -> Option<Ref> {
    let mut df = d.dget(font, b"DescendantFonts").and_then(|a| a.as_array().and_then(|a| a.first().cloned())).map(|x| d.resolve(&x)).and_then(|x| x.as_dict().cloned())?;
    let mut w = Vec::new();
    for (g, (_, width)) in glyphs {
        w.push(Obj::Int(*g as i64));
        w.push(Obj::Array(vec![super::real(*width)]));
    }
    df.set("W", Obj::Array(w));
    let df = d.add(Obj::Dict(df));
    let text: std::collections::BTreeMap<u16, String> = glyphs.iter().map(|(g, (c, _))| (*g, c.to_string())).collect();
    let cmap = new_stream(d, super::scripts::to_unicode(&text, 2).as_bytes());
    let mut t0 = font.clone();
    t0.set("DescendantFonts", Obj::Array(vec![Obj::Ref(df)]));
    t0.set("ToUnicode", Obj::Ref(cmap));
    Some(d.add(Obj::Dict(t0)))
}

/// The setter's standard font, where page text edits have none: the chain's faces set all it sets.
fn no_code(_: char) -> Option<u8> {
    None
}

fn no_width(_: u8) -> f64 {
    0.0
}

/// Glyphs of a run's own program set anew: glyph id, its character and width.
type FullGlyphs = std::collections::BTreeMap<u16, (char, f64)>;

/// Where an edit sets the characters a run's font lacks: other subsets of its face in the
/// document, glyphs of its own (fully embedded) program its text never used, and the font chain.
struct Sources<'a> {
    setter: Setter<'static>,
    /// What each of the chain's faces is to the run's font, in the setter's order.
    kinds: Vec<FallbackKind>,
    found: HashMap<char, Ref>,
    siblings: Vec<Ref>,
    sibling_faces: Vec<Face<'a>>,
    /// The run's program's glyphs set anew (glyph id, its character and width), and the run's font.
    full: FullGlyphs,
    font: Option<Dict>,
    /// The word space (a TJ adjustment) where the run's font has no space glyph: the run's own.
    gap: f64,
    /// Word spacing (`Tw`) on the run: when zero, spaces inside a chain run stay in that run.
    tw: f64,
    setting: Setting,
    /// What its fonts' placeholder names start with: sources for several fonts in one edit (a
    /// paragraph's styles) each name theirs apart.
    tag: String,
}

/// What [`Sources`] took, for [`write_set`] to make the page's.
struct Taken {
    tag: String,
    setter: Setter<'static>,
    siblings: Vec<Ref>,
    full: Option<(Option<Dict>, FullGlyphs)>,
    setting: Setting,
}

impl<'a> Sources<'a> {
    /// For setting `lacking`'s characters in a run's font on page `page` (`f`; its dictionary
    /// `font`; `gap`, the word space its run sets where it has no space glyph; `tw`, its word
    /// spacing), the chain's setter shaping `text`.
    #[allow(clippy::too_many_arguments)]
    fn new(d: &'a EditDoc, page: usize, cache: &FontCache<'a>, font: Option<Dict>, gap: f64, tw: f64, f: &Face, text: &str, lacking: &str, search: Search) -> Sources<'a> {
        let mut setter = Setter::new(text, &no_code, &no_width, None);
        setter.opentype = true;
        let mut lack: Vec<char> = lacking.chars().filter(|c| !matches!(*c, ' ' | '\n' | '\r') && !f.inverse().contains_key(c)).collect();
        lack.sort_unstable();
        lack.dedup();
        let found = if f.embedded && !f.type3 { super::faces::siblings(d, page, &f.key, f.own, &lack, search) } else { HashMap::new() };
        let mut siblings: Vec<Ref> = found.values().copied().collect();
        siblings.sort_unstable();
        siblings.dedup();
        let sibling_faces = siblings.iter().map(|r| Face::load(d, cache, &Obj::Ref(*r))).collect();
        // The chain's faces, in order, for what neither has (the setter adds the system's font
        // for a script last).
        let mut kinds = Vec::new();
        if lack.iter().any(|c| !found.contains_key(c)) {
            for k in chain::candidates(&f.name, f.style(), &f.widths()) {
                if setter.seed(k.data.clone(), k.index) {
                    kinds.push(k.kind);
                }
            }
        }
        Sources { setter, kinds, found, siblings, sibling_faces, full: Default::default(), font, gap, tw, setting: Setting::default(), tag: String::new() }
    }

    /// Character `ch`'s glyph after a segment set in `cur`: what it's set in, and its code (the
    /// chain's: none here, the setter's); none when nothing has it.
    fn glyph(&mut self, d: &EditDoc, f: &Face, ch: char, cur: Set) -> Option<(Set, Kind)> {
        let sibling = |k: usize| self.sibling_faces[k].inverse().get(&ch).cloned();
        if ch == ' ' {
            // A space stays a sibling's where it has one, or the chain's when word spacing isn't
            // active (switching back to the run's font on every space shatters a multi-word
            // phrase in another script into one operator per word); else the run's own (its
            // glyph, or a word space) so word spacing applies as it did.
            return Some(match cur {
                Set::Sibling(k) if sibling(k).is_some() => (cur, Kind::Code(sibling(k).unwrap_or_default())),
                Set::Chain if self.tw == 0.0 && self.setter.can(' ') => (Set::Chain, Kind::Code(Vec::new())),
                _ => match f.inverse().get(&' ') {
                    Some(b) => (Set::Own, Kind::Code(b.clone())),
                    None => (Set::Own, Kind::Gap(self.gap)),
                },
            });
        }
        if let Some(b) = f.inverse().get(&ch) {
            Some((Set::Own, Kind::Code(b.clone())))
        } else if let Some(k) = self.found.get(&ch).and_then(|r| self.siblings.iter().position(|x| x == r)) {
            sibling(k).map(|b| (Set::Sibling(k), Kind::Code(b)))
        } else if let Some((gid, width)) = f.unused_glyph(d, ch) {
            self.full.insert(gid, (ch, width));
            Some((Set::Full, Kind::Code(gid.to_be_bytes().to_vec())))
        } else if self.setter.can(ch) {
            Some((Set::Chain, Kind::Code(Vec::new())))
        } else {
            None
        }
    }

    /// Emit one line's `segs` onto `new_ops`, tracking the active font `active`.
    fn emit_line_segs(&mut self, s: &Show, segs: &[(Set, Vec<Piece>)], trailing: f64, active: &mut Vec<u8>, new_ops: &mut Vec<Operation>) -> Result<()> {
        let last = segs.len().saturating_sub(1);
        for (k, (set, pieces)) in segs.iter().enumerate() {
            if *set == Set::Chain {
                // The chain's glyphs, shaped, each font switched to and back (the setter's own
                // names, made the page's below); the font size exactly the run's.
                let run: String = pieces.iter().map(|p| p.ch.as_str()).collect();
                if run.is_empty() {
                    continue;
                }
                let line = self.setter.line(&run).map_err(|c| invalid(format!("“{c}” can't be set")))?;
                for mut o in parse(self.setter.show(&line, BASE, s.size).as_bytes()) {
                    if o.operator == "Tf" && o.operands.len() == 2 {
                        o.operands[1] = Obj::from(s.size);
                        if let Some(n) = o.operands[0].as_name().filter(|n| *n != BASE.as_bytes()) {
                            o.operands[0] = Obj::Name([self.tag.as_bytes(), n].concat());
                        }
                    }
                    new_ops.push(o);
                }
                *active = s.font.clone();
                self.note(&run);
                continue;
            }
            let mut items: Vec<Obj> = Vec::new();
            let num = |items: &mut Vec<Obj>, v: f64| {
                if v == 0.0 {
                    return;
                }
                match items.last_mut() {
                    Some(Obj::Real(x)) => *x += v,
                    _ => items.push(Obj::Real(v)),
                }
            };
            for p in pieces {
                num(&mut items, p.pre);
                match &p.kind {
                    Kind::Gap(v) => num(&mut items, *v),
                    Kind::Code(b) => match items.last_mut() {
                        Some(Obj::Str(x)) => x.extend_from_slice(b),
                        _ => items.push(Obj::Str(b.clone())),
                    },
                }
            }
            if k == last {
                num(&mut items, trailing);
            }
            if items.is_empty() {
                continue;
            }
            // A segment's leading word space (after words another font set, in a font with no
            // space glyph) goes after the glyphs before it, where it reads as a space: ahead of a
            // run's first glyph it reads as kerning, and alone, as nothing.
            let lead = items.iter().take_while(|i| !matches!(i, Obj::Str(_))).count();
            if lead > 0
                && let Some(Obj::Array(arr)) = new_ops.iter_mut().rev().find(|o| o.operator == "TJ").and_then(|o| o.operands.first_mut())
            {
                arr.extend(items.drain(..lead));
            }
            if items.is_empty() {
                continue;
            }
            match set {
                Set::Own => {
                    if *active != s.font {
                        new_ops.push(Operation::new("Tf", vec![Obj::Name(s.font.clone()), Obj::from(s.size)]));
                        *active = s.font.clone();
                    }
                    new_ops.push(Operation::new("TJ", vec![Obj::Array(items)]));
                }
                Set::Kept(idx) => {
                    let target = &s.extra_fonts[*idx];
                    if active != target {
                        new_ops.push(Operation::new("Tf", vec![Obj::Name(target.clone()), Obj::from(s.size)]));
                        *active = target.clone();
                    }
                    new_ops.push(Operation::new("TJ", vec![Obj::Array(items)]));
                }
                Set::Full => {
                    let n = [FULL, self.tag.as_bytes()].concat();
                    new_ops.push(Operation::new("Tf", vec![Obj::Name(n), Obj::from(s.size)]));
                    new_ops.push(Operation::new("TJ", vec![Obj::Array(items)]));
                    new_ops.push(Operation::new("Tf", vec![Obj::Name(s.font.clone()), Obj::from(s.size)]));
                    *active = s.font.clone();
                }
                Set::Sibling(n) => {
                    let n = format!("{SIB}{}{n}", self.tag).into_bytes();
                    new_ops.push(Operation::new("Tf", vec![Obj::Name(n), Obj::from(s.size)]));
                    new_ops.push(Operation::new("TJ", vec![Obj::Array(items)]));
                    new_ops.push(Operation::new("Tf", vec![Obj::Name(s.font.clone()), Obj::from(s.size)]));
                    *active = s.font.clone();
                }
                Set::Chain => unreachable!(),
            }
        }
        Ok(())
    }

    /// The operators setting `segs` (pieces, and what each segment is set in) in run `s`'s place
    /// (its operator `op`'s own line move kept), `trailing` after the last, `set` ahead of them and
    /// `reset` after: the font names placeholders until [`write_set`].
    fn emit(&mut self, s: &Show, op: &Operation, segs: &[(Set, Vec<Piece>)], trailing: f64, set: &[Operation], reset: &[Operation]) -> Result<Vec<Operation>> {
        self.emit_lines(s, op, std::slice::from_ref(&segs.to_vec()), trailing, set, reset)
    }

    /// The operators setting one or more lines (`lines`, separated by hard breaks in a run edit) in
    /// run `s`'s place, advancing down by `1.2 * s.size` per line break and restoring `tlm` and the
    /// active font afterward so later operators in the text block stay put.
    fn emit_lines(&mut self, s: &Show, op: &Operation, lines: &[Vec<(Set, Vec<Piece>)>], trailing: f64, set: &[Operation], reset: &[Operation]) -> Result<Vec<Operation>> {
        // The operator's own line moves (' and ") stay, as their operators.
        let mut new_ops = Vec::new();
        match op.operator.as_str() {
            "'" => new_ops.push(Operation::new("T*", vec![])),
            "\"" => {
                new_ops.push(Operation::new("Tw", vec![op.operands.first().cloned().unwrap_or(Obj::Int(0))]));
                new_ops.push(Operation::new("Tc", vec![op.operands.get(1).cloned().unwrap_or(Obj::Int(0))]));
                new_ops.push(Operation::new("T*", vec![]));
            }
            _ => {}
        }
        new_ops.extend(set.iter().cloned());
        let leading = run_leading(s);
        let (dx0, dy0) = run_origin_offset(s);
        let mut active = s.start_font.clone();
        let mut cur_line = 0usize;
        let last_line = lines.len().saturating_sub(1);
        for (k, segs) in lines.iter().enumerate() {
            let has_pieces = segs.iter().any(|(_, ps)| !ps.is_empty());
            if !has_pieces {
                continue;
            }
            if k > 0 {
                let (tx, ty) = if cur_line == 0 {
                    (dx0, dy0 - k as f64 * leading)
                } else {
                    (0.0, -((k - cur_line) as f64 * leading))
                };
                new_ops.push(Operation::new("Td", vec![super::real(tx), super::real(ty)]));
                cur_line = k;
            }
            let trail = if k == last_line { trailing } else { 0.0 };
            self.emit_line_segs(s, segs, trail, &mut active, &mut new_ops)?;
        }
        // Own font name where the chain hands back.
        for o in &mut new_ops {
            if o.operator == "Tf" && o.operands.first().and_then(|x| x.as_name()) == Some(BASE.as_bytes()) {
                o.operands[0] = Obj::Name(s.font.clone());
            }
        }
        if active != s.end_font {
            new_ops.push(Operation::new("Tf", vec![Obj::Name(s.end_font.clone()), Obj::from(s.size)]));
        }
        if cur_line > 0 {
            new_ops.push(Operation::new("Td", vec![super::real(-dx0), super::real(cur_line as f64 * leading - dy0)]));
        }
        new_ops.extend(reset.iter().cloned());
        Ok(new_ops)
    }

    /// What the chain set `run`'s characters in, for the report.
    fn note(&mut self, run: &str) {
        for c in run.chars() {
            if c == ' ' {
                continue;
            }
            let i = self.setter.face_of(c).unwrap_or(usize::MAX);
            let (font, kind) = self.setter.face(i).map_or(("a system font".to_string(), FallbackKind::Script), |face| {
                let (data, index) = face.data();
                (chain::family_name(data, index), self.kinds.get(i).copied().unwrap_or(FallbackKind::Script))
            });
            add_fallback(&mut self.setting.fallbacks, font, kind, c);
        }
    }

    fn taken(self) -> Taken {
        let full = (!self.full.is_empty()).then_some((self.font, self.full));
        Taken { tag: self.tag, setter: self.setter, siblings: self.siblings, full, setting: self.setting }
    }
}

/// Line spacing (text space) when a single-line run is broken into multiple lines with Return.
fn run_leading(s: &Show) -> f64 {
    1.2 * s.size.abs()
}

/// Page-space offset from one line to the next in a multiline single-run edit.
fn run_line_step(s: &Show) -> (f64, f64) {
    let p0 = s.line * Point::ZERO;
    let p1 = s.line * Point::new(0.0, -run_leading(s));
    (p1.x - p0.x, p1.y - p0.y)
}

/// Text-space offset from `s.line`'s origin to `s.origin`.
fn run_origin_offset(s: &Show) -> (f64, f64) {
    let m = s.line.as_coeffs();
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() <= 1e-12 {
        return (0.0, 0.0);
    }
    let o0 = s.line * Point::ZERO;
    let (rx, ry) = (s.origin.x - o0.x, s.origin.y - o0.y);
    ((m[3] * rx - m[2] * ry) / det, (m[0] * ry - m[1] * rx) / det)
}

/// Kept prefix/suffix bounds of an edited run: `(head, at, tail, end)`.
type KeptEnds = (usize, usize, usize, usize);

/// Split `text` on `'\n'` for editing run `s`: returns each line (without trailing `'\r'`), its
/// kept prefix/suffix bounds in `s.pieces`, and the concatenated non-kept text needing font lookup.
fn split_run_lines<'a>(s: &Show, text: &'a str) -> (Vec<&'a str>, Vec<KeptEnds>, String) {
    let lines: Vec<&'a str> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    if lines.len() == 1 {
        let k = ends(s, lines[0]);
        let lack = lines[0][k.1..k.3].to_string();
        return (lines, vec![k], lack);
    }
    let mut kept = Vec::with_capacity(lines.len());
    let mut lack = String::new();
    let (mut head, mut at0) = (0, 0);
    while head < s.pieces.len() && lines[0][at0..].starts_with(s.pieces[head].ch.as_str()) {
        at0 += s.pieces[head].ch.len();
        head += 1;
    }
    kept.push((head, at0, 0, lines[0].len()));
    lack.push_str(&lines[0][at0..]);
    let last = lines.len() - 1;
    for &mid in &lines[1..last] {
        kept.push((0, 0, 0, mid.len()));
        lack.push_str(mid);
    }
    let (mut tail, mut end_last) = (0, lines[last].len());
    while tail < s.pieces.len() - head && lines[last][..end_last].ends_with(s.pieces[s.pieces.len() - 1 - tail].ch.as_str()) {
        end_last -= s.pieces[s.pieces.len() - 1 - tail].ch.len();
        tail += 1;
    }
    kept.push((0, 0, tail, end_last));
    lack.push_str(&lines[last][..end_last]);
    (lines, kept, lack)
}

/// [`edit`], looking for what the run's font lacks in its siblings as far as `search` goes.
fn edit_with(d: &mut EditDoc, page: usize, index: usize, text: &str, search: Search) -> Result<Setting> {
    let (content, pid, taken, edit) = {
        let cache = FontCache::new();
        let mut faces = HashMap::new();
        let w = walk_runs(d, page, &cache, &mut faces)?;
        let s = w.shows.get(index).ok_or_else(|| invalid("there's no such text on the page"))?;
        if let Some(b) = &s.blocked {
            return Err(invalid(b.clone()));
        }
        if !w.complete {
            return Err(invalid("This page's content can't be read to its end, so its text can't be changed without losing what follows."));
        }
        let f = &faces[&s.font];
        let (lines, kept, lack) = split_run_lines(s, text);
        let font = w.fonts.get(&s.font).map(|e| d.resolve(e)).and_then(|o| o.as_dict().cloned());
        let mut sources = Sources::new(d, page, &cache, font, word_gap(s), s.tw, f, text, &lack, search);
        let mut segs_per_line = Vec::with_capacity(lines.len());
        for (line, k) in lines.iter().zip(kept) {
            segs_per_line.push(run_segs(d, f, &mut sources, s, line, k)?);
        }
        let new_ops = sources.emit_lines(s, &w.ops[s.op], &segs_per_line, s.trailing, &[], &[])?;
        let edit = (s.op..s.op_end, new_ops);
        ((w.content, w.spans, w.parts), w.pid, sources.taken(), edit)
    };
    write_set(d, content, pid, vec![taken], vec![edit])
}

/// How much of run `s` an edit to `text` keeps at each end as it was (its pieces, their kerning
/// too): the pieces kept at the start, where the text after them starts, the pieces kept at the
/// end, and where the text before them ends.
fn ends(s: &Show, text: &str) -> (usize, usize, usize, usize) {
    let (mut head, mut at) = (0, 0);
    while head < s.pieces.len() && text[at..].starts_with(s.pieces[head].ch.as_str()) {
        at += s.pieces[head].ch.len();
        head += 1;
    }
    let (mut tail, mut end) = (0, text.len());
    while tail < s.pieces.len() - head && text[at..end].ends_with(s.pieces[s.pieces.len() - 1 - tail].ch.as_str()) {
        end -= s.pieces[s.pieces.len() - 1 - tail].ch.len();
        tail += 1;
    }
    (head, at, tail, end)
}

/// Run `s` set to `text` (its ends as [`ends`] keeps them): segments by what each is set in, the
/// text between the kept ends in the run's font `f` or from `sources`.
fn run_segs(d: &EditDoc, f: &Face, sources: &mut Sources, s: &Show, text: &str, (head, at, tail, end): (usize, usize, usize, usize)) -> Result<Vec<(Set, Vec<Piece>)>> {
    let mut segs: Vec<(Set, Vec<Piece>)> = Vec::new();
    let push_kept = |segs: &mut Vec<(Set, Vec<Piece>)>, pieces: &[Piece]| {
        for p in pieces {
            let set = p.kept_font.map_or(Set::Own, Set::Kept);
            match segs.last_mut() {
                Some((x, v)) if *x == set => v.push(p.clone()),
                _ => segs.push((set, vec![p.clone()])),
            }
        }
    };
    push_kept(&mut segs, &s.pieces[..head]);
    let mut impossible = Vec::new();
    for ch in text[at..end].chars() {
        let cur = segs.last().map_or(Set::Own, |x| x.0);
        let Some((set, kind)) = sources.glyph(d, f, ch, cur) else {
            impossible.push(ch);
            continue;
        };
        let p = Piece { ch: ch.to_string(), kind, pre: 0.0, x: 0.0, kept_font: None };
        match segs.last_mut() {
            Some((x, v)) if *x == set => v.push(p),
            _ => segs.push((set, vec![p])),
        }
    }
    if !impossible.is_empty() {
        return Err(unsettable(&mut impossible));
    }
    push_kept(&mut segs, &s.pieces[s.pieces.len() - tail..]);
    Ok(segs)
}

/// Glyph `code` of a font (`font`, or one an edit wrote: `written`) drawn by `m` (glyph space, a
/// thousand units to the em, to page space) for a screen at `scale` device pixels per point:
/// hinted at its size there with the baseline on a whole pixel, as the renderer draws it
/// (horizontal text from 4 to 128 pixels to the em).
fn outline_at(font: Option<&hayro_font::Font>, written: Option<&Written>, code: u32, m: Affine, scale: f64, hinting: &hayro_font::HintingCache) -> Option<kurbo::BezPath> {
    let device = Affine::scale(scale) * m;
    let [a, b, c, dd, e, ty] = device.as_coeffs();
    let ppem = dd.abs() * 1000.0;
    let hint = scale > 0.0 && b == 0.0 && (4.0..=128.0).contains(&ppem);
    let snapped = |h: kurbo::BezPath| Affine::scale(1.0 / scale) * Affine::new([a, b, c, dd, e, ty.round()]) * h;
    match (font, written) {
        (Some(font), _) => match font.glyph(font.map_code(code), code) {
            FontGlyph::Outline(g) => Some(match hint.then(|| g.hinted_outline(ppem as f32, hinting)).flatten() {
                Some(h) => snapped(h),
                None => m * g.outline(),
            }),
            FontGlyph::Type3(_) => None,
        },
        (None, Some(w)) => match (&w.program, hint) {
            (Some(prog), true) => glyph_outline(prog, code, Some(ppem as f32)).map(snapped),
            _ => w.outline(code).map(|o| m * o),
        },
        (None, None) => None,
    }
}

/// [`outline_at`] for glyph `gid` of a whole program.
fn program_outline_at(program: &[u8], gid: u32, m: Affine, scale: f64) -> Option<kurbo::BezPath> {
    let device = Affine::scale(scale) * m;
    let [a, b, c, dd, e, ty] = device.as_coeffs();
    let ppem = dd.abs() * 1000.0;
    if scale > 0.0 && b == 0.0 && (4.0..=128.0).contains(&ppem) {
        glyph_outline(program, gid, Some(ppem as f32)).map(|h| Affine::scale(1.0 / scale) * Affine::new([a, b, c, dd, e, ty.round()]) * h)
    } else {
        glyph_outline(program, gid, None).map(|o| m * o)
    }
}

/// Where a line's glyphs are drawn: from page point (`x`, `y`) on its baseline, along `dir` (a
/// unit vector: right on a page as it is, down on one turned a quarter turn); `shape`, a glyph's
/// matrix as the line's runs draw them (glyph space to page space, its size, scaling and slant)
/// with no move; `along`, page space per text space unit along the line; and its font size,
/// horizontal scaling, and character and word spacing.
struct Pen {
    x: f64,
    y: f64,
    dir: (f64, f64),
    shape: Affine,
    along: f64,
    size: f64,
    th: f64,
    tc: f64,
    tw: f64,
}

impl Pen {
    /// A pen drawing as run `s` does, from page point (`x`, `y`) on its baseline.
    fn of(s: &Show, x: f64, y: f64) -> Pen {
        let m = (s.line * Affine::new([s.size * s.th, 0.0, 0.0, s.size, 0.0, s.rise]) * Affine::scale(0.001)).as_coeffs();
        let c = s.line.as_coeffs();
        let along = (c[0] * c[0] + c[1] * c[1]).sqrt().max(1e-9);
        Pen { x, y, dir: (c[0] / along, c[1] / along), shape: Affine::new([m[0], m[1], m[2], m[3], 0.0, 0.0]), along, size: s.size, th: s.th, tc: s.tc, tw: s.tw }
    }

    /// Where text space `u` along the line is, in page space.
    fn at(&self, u: f64) -> Point {
        Point::new(self.x + u * self.along * self.dir.0, self.y + u * self.along * self.dir.1)
    }
}

/// Draws `segs` (what each segment is set in, its pieces) with `pen`, as a page's walk would read
/// the operators [`Sources::emit`] writes for them, for a screen at `scale`: each glyph's outline
/// onto `glyphs`, each character with where its glyph starts onto `at`; where it ends (page space).
#[allow(clippy::too_many_arguments)]
fn place(pen: &Pen, segs: &[(Set, Vec<Piece>)], f: &Face, extra_faces: &[Face], sources: &mut Sources, scale: f64, hinting: &hayro_font::HintingCache, glyphs: &mut Vec<kurbo::BezPath>, at: &mut Vec<(char, Point)>) -> Result<Point> {
    let mut u = 0.0;
    let spread = |at: &mut Vec<(char, Point)>, text: &str, from: Point, to: Point| {
        let n = text.chars().count().max(1);
        at.extend(text.chars().enumerate().map(|(i, c)| (c, Point::new(from.x + (to.x - from.x) * i as f64 / n as f64, from.y + (to.y - from.y) * i as f64 / n as f64))));
    };
    for (set, pieces) in segs {
        if *set == Set::Chain {
            // The chain's glyphs, shaped, from their faces' programs.
            let run: String = pieces.iter().map(|p| p.ch.as_str()).collect();
            if run.is_empty() {
                continue;
            }
            let shaped = sources.setter.shaped(&run).map_err(|c| invalid(format!("“{c}” can't be set")))?;
            sources.note(&run);
            let from = pen.at(u);
            let in_order = shaped.iter().map(|g| g.text.as_str()).collect::<String>() == run;
            let mut cluster: Option<(String, Point)> = None;
            for g in shaped {
                let here = pen.at(u);
                if in_order && !g.text.is_empty() {
                    if let Some((text, start)) = cluster.take() {
                        spread(at, &text, start, here);
                    }
                    cluster = Some((g.text.clone(), here));
                }
                let m = Affine::translate((here.x, here.y)) * pen.shape * Affine::translate((g.dx, g.dy));
                if let Some(face) = sources.setter.face(g.face) {
                    glyphs.extend(program_outline_at(face.bytes(), g.gid as u32, m, scale).filter(|p| !p.elements().is_empty()));
                }
                u += (g.adv / 1000.0 * pen.size + pen.tc) * pen.th;
            }
            if let Some((text, start)) = cluster {
                spread(at, &text, start, pen.at(u));
            } else if !in_order {
                spread(at, &run, from, pen.at(u));
            }
            continue;
        }
        for p in pieces {
            u -= p.pre / 1000.0 * pen.size * pen.th;
            match &p.kind {
                Kind::Gap(v) => {
                    let here = pen.at(u);
                    spread(at, &p.ch, here, here);
                    u -= v / 1000.0 * pen.size * pen.th;
                }
                Kind::Code(b) => {
                    let code = b.iter().fold(0u32, |a, &x| a << 8 | x as u32);
                    let here = pen.at(u);
                    let m = Affine::translate((here.x, here.y)) * pen.shape;
                    let (info, path) = match set {
                        Set::Kept(k) => {
                            let kf = &extra_faces[*k];
                            (&kf.info, outline_at(kf.font.as_ref(), kf.written.as_ref(), code, m, scale, hinting))
                        }
                        Set::Sibling(k) => {
                            let s = &sources.sibling_faces[*k];
                            (&s.info, outline_at(s.font.as_ref(), s.written.as_ref(), code, m, scale, hinting))
                        }
                        Set::Full => (&f.info, f.program.get().and_then(|p| p.as_deref()).and_then(|p| program_outline_at(p, code, m, scale))),
                        _ => (&f.info, outline_at(f.font.as_ref(), f.written.as_ref(), code, m, scale, hinting)),
                    };
                    glyphs.extend(path.filter(|p| !p.elements().is_empty()));
                    let w = match set {
                        Set::Full => sources.full.get(&(code as u16)).map_or(0.0, |g| g.1) / 1000.0,
                        _ => info.widths.get(&code).copied().unwrap_or(info.default) * info.scale,
                    };
                    // Word spacing applies to a one-byte font's code 32 only.
                    let space = if !info.two_byte && b.as_slice() == [32] { pen.tw } else { 0.0 };
                    u += (w * pen.size + pen.tc + space) * pen.th;
                    spread(at, &p.ch, here, pen.at(u));
                }
            }
        }
    }
    Ok(pen.at(u))
}

/// Carets before each character of `text` (and after its last) where `drawn` (characters, where
/// each starts, and its baseline) puts them: a character drawn as typed takes its place; one not
/// drawn (spaces in a row, a line's end, a soft hyphen mid-line) takes the next one's.
fn carets(text: &str, drawn: &[(char, f64, f64)], end: (f64, f64)) -> (Vec<f64>, Vec<f64>) {
    let (mut xs, mut ys) = (Vec::new(), Vec::new());
    let mut k = 0;
    for ch in text.chars() {
        let g = drawn.get(k).map_or(end, |g| (g.1, g.2));
        xs.push(g.0);
        ys.push(g.1);
        if drawn.get(k).is_some_and(|g| g.0 == ch || (ch == '\u{AD}' && g.0 == '-')) {
            k += 1;
        }
    }
    xs.push(end.0);
    ys.push(end.1);
    (xs, ys)
}

/// The word space run `s` sets where its font has no space glyph (a TJ adjustment): its own, else
/// 0.28 em.
fn word_gap(s: &Show) -> f64 {
    let gaps: Vec<f64> = s.pieces.iter().filter_map(|p| if let Kind::Gap(v) = p.kind { Some(v) } else { None }).collect();
    if gaps.is_empty() { -280.0 } else { gaps.iter().sum::<f64>() / gaps.len() as f64 }
}

/// The error for characters nothing can set.
fn unsettable(chars: &mut Vec<char>) -> Error {
    chars.dedup();
    let list: String = chars.iter().map(|c| format!("“{c}”")).collect::<Vec<_>>().join(", ");
    invalid(format!("{list} isn't in this text's font or in any font the editor has, so it can't be set"))
}

/// Page `pid` (its content as walked) with `edits` spliced in ([`write_content`]), and what they
/// took made the page's: the chain's fonts and the run's program set anew as new objects, the
/// sibling subsets, each under a name of the page's (the one it has, if it's there already), the
/// edits' placeholders named so.
fn write_set(d: &mut EditDoc, content: (Vec<u8>, Vec<std::ops::Range<usize>>, Vec<std::ops::Range<usize>>), pid: Ref, takens: Vec<Taken>, edits: Vec<(std::ops::Range<usize>, Vec<Operation>)>) -> Result<Setting> {
    let mut pd = d.get_dict(pid).ok_or_else(|| invalid("page object missing"))?;
    let mut names: HashMap<Vec<u8>, Vec<u8>> = HashMap::new();
    let mut setting = Setting::default();
    for taken in takens {
        let tag = taken.tag.as_bytes();
        for (name, r) in taken.setter.fonts(d) {
            names.insert([tag, &name].concat(), add_resource(d, pid, &mut pd, b"Font", "RdrE", r).into_bytes());
        }
        if let Some((dict, glyphs)) = &taken.full {
            let r = dict.as_ref().and_then(|dict| full_font(d, dict, glyphs)).ok_or_else(|| invalid("the font's program can't be set anew"))?;
            names.insert([FULL, tag].concat(), add_resource(d, pid, &mut pd, b"Font", "RdrF", r).into_bytes());
        }
        for (k, r) in taken.siblings.iter().enumerate() {
            names.insert(format!("{SIB}{}{k}", taken.tag).into_bytes(), add_resource(d, pid, &mut pd, b"Font", "RdrF", *r).into_bytes());
        }
        for f in taken.setting.fallbacks {
            for c in f.chars {
                add_fallback(&mut setting.fallbacks, f.font.clone(), f.kind, c);
            }
        }
    }
    let edits: Vec<(std::ops::Range<usize>, Vec<Operation>)> = edits
        .into_iter()
        .map(|(r, ops)| {
            let ops = ops
                .into_iter()
                .map(|mut o| {
                    if o.operator == "Tf"
                        && let Some(n) = o.operands.first().and_then(|x| x.as_name()).and_then(|n| names.get(n))
                    {
                        o.operands[0] = Obj::Name(n.clone());
                    }
                    o
                })
                .collect();
            (r, ops)
        })
        .collect();
    let (content, spans, parts) = content;
    write_content(d, &mut pd, &content, &spans, &parts, &edits);
    d.set(pid, Obj::Dict(pd));
    Ok(setting)
}

/// Page `pd`'s content (`content`, parsed to `spans`, its streams' `parts`) with `edits` spliced in
/// (ranges of its operations, in order, and what goes in each's place): of its streams only the
/// one the edits are in is written anew (all as one when they're in several), and every byte of
/// it but theirs as it was.
fn write_content(d: &mut EditDoc, pd: &mut Dict, content: &[u8], spans: &[std::ops::Range<usize>], parts: &[std::ops::Range<usize>], edits: &[(std::ops::Range<usize>, Vec<Operation>)]) {
    // Where each edit starts and ends in the content (an operation may run from one stream on
    // into the next).
    let ends = |r: &std::ops::Range<usize>| {
        let s = spans.get(r.start).map_or(content.len(), |s| s.start);
        let e = r.end.checked_sub(1).and_then(|e| spans.get(e)).map_or(s, |x| x.end.max(s));
        [s, e.saturating_sub(1).max(s)]
    };
    let touched: Vec<usize> = (0..parts.len()).filter(|&k| edits.iter().any(|(r, _)| ends(r).iter().any(|x| parts[k].contains(x)))).collect();
    if let [k] = touched[..]
        && parts.len() > 1
        && let Some(Obj::Array(mut a)) = pd.get(b"Contents").map(|c| d.resolve(c))
        && a.len() == parts.len()
    {
        // The part as it was decoded, without the newline the walk put after it.
        let p = parts[k].start..parts[k].end - 1;
        let local: Vec<std::ops::Range<usize>> = spans.iter().map(|s| s.start.saturating_sub(p.start)..s.end.saturating_sub(p.start)).collect();
        a[k] = Obj::Ref(new_stream(d, &splice(&content[p], &local, edits)));
        pd.set("Contents", Obj::Array(a));
        return;
    }
    let cid = new_stream(d, &splice(content, spans, edits));
    pd.set("Contents", cid);
}
