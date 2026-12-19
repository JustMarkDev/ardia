//! Scanned pages into a document, and the invisible text layer that makes them searchable.
//!
//! A scanned page is one image, already encoded by the scan pipeline as a PDF holds it (JPEG,
//! lossless JBIG2 or CCITT G4), on a page its size at its resolution, turned upright by the page's
//! `/Rotate` ([`Op::InsertScans`](super::Op::InsertScans)). Its recognised words go over it as
//! invisible text ([`Op::AddTextLayer`](super::Op::AddTextLayer)), so text, selection and search
//! find them in any reader, as OCR software has done since the 1990s.

use crate::pdf::{Data, Dict, EditDoc, Obj, Ref, StreamObj};
use crate::util::invalid;
use reader_core::Result;
use std::collections::BTreeMap;
use std::fmt::Write;

/// How a scanned page's image is encoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ScanEncoding {
    /// `DCTDecode`.
    Jpeg,
    /// `JBIG2Decode`: one page's generic region, no globals.
    Jbig2,
    /// `CCITTFaxDecode`, Group 4 (`K -1`), 0 black.
    G4,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ScanColour {
    Grey,
    Rgb,
    /// One bit a pixel (JBIG2 and G4).
    Bilevel,
}

/// A scanned page.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ScanPage {
    pub encoding: ScanEncoding,
    pub colour: ScanColour,
    pub width: u32,
    pub height: u32,
    /// Its resolution, dots per inch: the page is the image's size at it.
    pub dpi: f32,
    /// The page's `/Rotate` (0, 90, 180, 270), to show it upright.
    pub rotate: u16,
    /// The encoded image (in memory, or a slice of a file kept on disk).
    pub data: Data,
}

/// A recognised word for a text layer, in page space (points from the displayed top-left): its
/// box's corners from the top-left of its first letter, clockwise.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LayerWord {
    pub text: String,
    pub quad: [[f64; 2]; 4],
}

impl From<&reader_core::OcrWord> for LayerWord {
    fn from(w: &reader_core::OcrWord) -> Self {
        LayerWord { text: w.text.clone(), quad: w.quad.points.map(|p| [p.x as f64, p.y as f64]) }
    }
}

impl LayerWord {
    /// The words of an OCR page, in reading order.
    pub fn from_ocr(ocr: &reader_core::OcrPage) -> Vec<Self> {
        ocr.lines.iter().flat_map(|l| &l.words).map(LayerWord::from).collect()
    }
}

/// A new document of scanned pages.
pub fn scans_to_pdf(pages: &[ScanPage]) -> Result<EditDoc> {
    if pages.is_empty() {
        return Err(invalid("no scanned pages"));
    }
    super::images::new_document(pages.len(), |d, i, parent| page(d, &pages[i], parent))
}

pub(crate) fn insert(d: &mut EditDoc, at: usize, pages: &[ScanPage]) -> Result<()> {
    if pages.is_empty() {
        return Err(invalid("no scanned pages"));
    }
    super::images::insert_pages(d, at, pages.len(), |d, i, parent| page(d, &pages[i], parent))
}

fn page(d: &mut EditDoc, p: &ScanPage, parent: Ref) -> Result<Ref> {
    if p.width == 0 || p.height == 0 || p.dpi.is_nan() || p.dpi < 1.0 || !p.rotate.is_multiple_of(90) {
        return Err(invalid("a scanned page needs a size, a resolution and a quarter turn"));
    }
    let mut im = Dict::new();
    im.set("Type", Obj::name(b"XObject"));
    im.set("Subtype", Obj::name(b"Image"));
    im.set("Width", Obj::Int(p.width as i64));
    im.set("Height", Obj::Int(p.height as i64));
    im.set("ColorSpace", Obj::name(if p.colour == ScanColour::Rgb { b"DeviceRGB" } else { b"DeviceGray" }));
    im.set("BitsPerComponent", Obj::Int(if p.colour == ScanColour::Bilevel { 1 } else { 8 }));
    match p.encoding {
        ScanEncoding::Jpeg => im.set("Filter", Obj::name(b"DCTDecode")),
        ScanEncoding::Jbig2 => im.set("Filter", Obj::name(b"JBIG2Decode")),
        ScanEncoding::G4 => {
            im.set("Filter", Obj::name(b"CCITTFaxDecode"));
            let mut parms = Dict::new();
            parms.set("K", Obj::Int(-1));
            parms.set("Columns", Obj::Int(p.width as i64));
            parms.set("Rows", Obj::Int(p.height as i64));
            im.set("DecodeParms", Obj::Dict(parms));
        }
    }
    let image = d.add(Obj::Stream(Box::new(StreamObj { dict: im, data: p.data.clone() })));
    let (w, h) = (p.width as f64 * 72.0 / p.dpi as f64, p.height as f64 * 72.0 / p.dpi as f64);
    let fmt = super::images::fmt;
    let contents = super::stamp::new_stream(d, format!("q {} 0 0 {} 0 0 cm /Im0 Do Q\n", fmt(w), fmt(h)).as_bytes());
    let mut xo = Dict::new();
    xo.set("Im0", image);
    let mut res = Dict::new();
    res.set("XObject", Obj::Dict(xo));
    let mut page = Dict::new();
    page.set("Type", Obj::name(b"Page"));
    page.set("Parent", parent);
    let media = super::rect_obj([0.0, 0.0, w, h]);
    page.set("MediaBox", media.clone());
    page.set("CropBox", media);
    page.set("Rotate", Obj::Int(p.rotate as i64 % 360));
    page.set("Resources", Obj::Dict(res));
    page.set("Contents", contents);
    Ok(d.add(Obj::Dict(page)))
}

/// Glyphs advance half an em; each word is stretched (`Tz`) to its box.
const ADVANCE: f64 = 500.0;

/// Add `words` to page `page` (0-based) as invisible text (render mode 3) in fonts whose glyphs
/// draw nothing (Type 3, each up to 255 characters, mapped to Unicode by a ToUnicode CMap), each
/// word on its box: the baseline a fifth of the way up, the size its height, stretched to its
/// width. Text extraction, selection and search then find the words where the scan shows them.
pub(crate) fn add_text_layer(d: &mut EditDoc, page: usize, words: &[LayerWord]) -> Result<()> {
    let mut words: Vec<LayerWord> = words.iter().filter(|w| !w.text.trim().is_empty()).cloned().collect();
    if words.is_empty() {
        return Ok(());
    }
    untangle(&mut words);
    let id = d.page(page)?;
    let g = super::PageGeom::of(d, id);
    let inv = g.to_page().inverse();
    // The words as drawn on the page, their characters in visual (left-to-right) order so a
    // right-to-left word comes out the way a reader draws it.
    let placed: Vec<Place> = words
        .iter()
        .map(|w| {
            let p = w.quad.map(|[x, y]| inv * kurbo::Point::new(x, y));
            Place { bl: p[3], br: p[2], tl: p[0], text: visual_text(&w.text) }
        })
        .collect();
    // Where a word space belongs between consecutive words (below).
    let gaps: Vec<Option<WordSpace>> = placed.windows(2).map(|w| word_space(&w[0], &w[1])).collect();
    // Codes: each font holds 255 characters.
    let mut codes: BTreeMap<char, (usize, u8)> = BTreeMap::new();
    let mut fonts: Vec<Vec<char>> = Vec::new();
    let mut put = |c: char| {
        if let std::collections::btree_map::Entry::Vacant(e) = codes.entry(c) {
            if fonts.last().is_none_or(|f| f.len() == 255) {
                fonts.push(Vec::new());
            }
            let f = fonts.len() - 1;
            fonts[f].push(c);
            e.insert((f, fonts[f].len() as u8));
        }
    };
    for w in &placed {
        for c in w.text.chars() {
            put(c);
        }
    }
    if gaps.iter().any(Option::is_some) {
        put(' ');
    }
    let mut pd = d.get_dict(id).ok_or_else(|| invalid("page object missing"))?;
    let glyph = super::stamp::new_stream(d, b"500 0 d0\n");
    let mut names = Vec::new();
    for chars in &fonts {
        let font = glyphless_font(d, chars, glyph);
        names.push(super::stamp::add_resource(d, id, &mut pd, b"Font", "RdrOcr", font));
    }
    let mut s = String::from("BT 3 Tr\n");
    for (i, w) in placed.iter().enumerate() {
        if i > 0
            && let Some(space) = &gaps[i - 1]
        {
            draw_space(&mut s, &codes, &names, space);
        }
        // Along the bottom edge (bottom-left to bottom-right), and up to the top.
        let (bl, br, tl) = (w.bl, w.br, w.tl);
        let (along, up) = (br - bl, tl - bl);
        let (width, height) = (along.hypot(), up.hypot());
        if !(width > 0.01 && height > 0.01) {
            continue;
        }
        let n = w.text.chars().count() as f64;
        let tz = 100.0 * width / (n * ADVANCE / 1000.0 * height);
        let (cos, sin) = (along.x / width, along.y / width);
        let origin = bl + up * 0.2;
        let _ = writeln!(s, "{} {} {} {} {} {} Tm {} Tz", r(cos), r(sin), r(-sin), r(cos), r(origin.x), r(origin.y), r(tz));
        // One run a font (a word whose letters span fonts switches between them).
        let mut run: Option<(usize, String)> = None;
        for c in w.text.chars() {
            let (f, code) = codes[&c];
            match &mut run {
                Some((rf, hex)) if *rf == f => {
                    let _ = write!(hex, "{code:02X}");
                }
                _ => {
                    if let Some((rf, hex)) = run.take() {
                        let _ = writeln!(s, "/{} {} Tf <{hex}> Tj", names[rf], r(height));
                    }
                    run = Some((f, format!("{code:02X}")));
                }
            }
        }
        if let Some((rf, hex)) = run {
            let _ = writeln!(s, "/{} {} Tf <{hex}> Tj", names[rf], r(height));
        }
    }
    s.push_str("ET\n");
    super::stamp::add_content(d, &mut pd, s.as_bytes(), false);
    d.set(id, Obj::Dict(pd));
    Ok(())
}

/// A word as drawn on the page: its bottom-left, bottom-right and top-left corners, and its text
/// in visual (left-to-right) order.
struct Place {
    bl: kurbo::Point,
    br: kurbo::Point,
    tl: kurbo::Point,
    text: String,
}

/// An invisible word space: where it goes, on which baseline direction, and how big.
struct WordSpace {
    at: kurbo::Point,
    dir: (f64, f64),
    size: f64,
    width: f64,
}

/// Where a word space goes between consecutive words on one line: in the gap between the visually
/// left word's last letter and the visually right word's first, or, with a gap of 0.02 pt or less,
/// just inside the right word's start. `None` for words on different lines or far apart, for
/// both-CJK words (written without spaces), or when the boxes overlap past the left word's last
/// letter.
fn word_space(a: &Place, b: &Place) -> Option<WordSpace> {
    let along = a.br - a.bl;
    let width = along.hypot();
    let height = (a.tl - a.bl).hypot();
    let b_width = (b.br - b.bl).hypot();
    if !(width > 0.01 && height > 0.01 && b_width > 0.01) {
        return None;
    }
    let u = along / width;
    if u.dot((b.br - b.bl) / b_width) < 0.95 {
        return None;
    }
    // b's span on a's baseline, and how far off that baseline it sits.
    let rel = |p: kurbo::Point| {
        let d = p - a.bl;
        (d.dot(u), d.x * -u.y + d.y * u.x)
    };
    let (b0, across) = rel(b.bl);
    let (b1, _) = rel(b.br);
    if across.abs() > 0.5 * height {
        return None;
    }
    // The visually left and right words, with the left word's start and end and the right word's
    // start on a's baseline.
    let right_of = (b0 + b1) * 0.5 > width * 0.5;
    let (left, right, l_start, l_end, r_start) = if right_of { (a, b, 0.0, width, b0) } else { (b, a, b0, b1, 0.0) };
    let gap = r_start - l_end;
    if gap > 3.0 * height {
        return None;
    }
    if left.text.chars().last().is_some_and(reader_core::text::is_cjk) && right.text.chars().next().is_some_and(reader_core::text::is_cjk) {
        return None;
    }
    // The left word's last letter starts here; a space is only possible between it and the right
    // word's start.
    let l_last = l_end - (l_end - l_start) / left.text.chars().count().max(1) as f64;
    if r_start <= l_last {
        return None;
    }
    let up = a.tl - a.bl;
    let at = if gap > 0.02 { (l_end + r_start) * 0.5 } else { (l_last + r_start) * 0.5 };
    Some(WordSpace {
        at: a.bl + u * at + up * 0.2,
        dir: (u.x, u.y),
        size: height,
        width: gap.clamp(0.01, 0.25 * height),
    })
}

/// `text` in visual order, left to right: right-to-left runs reversed character by character (the
/// way a reader draws them), left-to-right runs as they are.
fn visual_text(text: &str) -> String {
    let info = unicode_bidi::BidiInfo::new(text, None);
    let mut out = String::with_capacity(text.len());
    for para in &info.paragraphs {
        let (levels, runs) = info.visual_runs(para, para.range.clone());
        for run in runs {
            if levels[run.start].is_rtl() {
                out.extend(text[run.clone()].chars().rev());
            } else {
                out.push_str(&text[run]);
            }
        }
    }
    out
}

/// Draw the invisible space glyph on the words' baseline, stretched to fit inside the gap.
fn draw_space(s: &mut String, codes: &BTreeMap<char, (usize, u8)>, names: &[String], space: &WordSpace) {
    let (f, code) = codes[&' '];
    let (cos, sin) = space.dir;
    let (at, size) = (space.at, space.size);
    let tz = 100.0 * space.width / (ADVANCE / 1000.0 * size);
    let _ = writeln!(s, "{} {} {} {} {} {} Tm {} Tz /{} {} Tf <{code:02X}> Tj", r(cos), r(sin), r(-sin), r(cos), r(at.x), r(at.y), r(tz), names[f], r(size));
}

fn r(v: f64) -> String {
    super::images::fmt(v)
}

/// Words on one line whose boxes overlap: Vision's box for a word sometimes takes in the word beside
/// it ("things" from where "more" starts, "simplify" over "the"), and the letters, spread evenly
/// over each box, then interleave ("tmohreings"). The overlap goes to the word whose letters are
/// narrower; the other's box starts (or ends) a word space (0.3 of the line's height) past it.
fn untangle(words: &mut [LayerWord]) {
    for i in 1..words.len() {
        let (a, b) = (&words[i - 1], &words[i]);
        let (bl, br, tl) = (a.quad[3], a.quad[2], a.quad[0]);
        let width = (br[0] - bl[0]).hypot(br[1] - bl[1]);
        let height = (tl[0] - bl[0]).hypot(tl[1] - bl[1]);
        if !(width > 0.01 && height > 0.01) {
            continue;
        }
        let u = [(br[0] - bl[0]) / width, (br[1] - bl[1]) / width];
        // Along a's baseline from its start, and across it.
        let rel = |p: [f64; 2]| ((p[0] - bl[0]) * u[0] + (p[1] - bl[1]) * u[1], (p[1] - bl[1]) * u[0] - (p[0] - bl[0]) * u[1]);
        let ((b0, across), (b1, _)) = (rel(b.quad[3]), rel(b.quad[2]));
        if across.abs() > 0.5 * height || b0 < 0.0 || b0 >= width || b1 <= b0 {
            continue;
        }
        let (na, nb) = (a.text.chars().count().max(1) as f64, b.text.chars().count().max(1) as f64);
        let (wa, wb) = (width / na, (b1 - b0) / nb);
        let space = 0.3 * height;
        if wb > wa {
            let d = width + space - b0;
            if b0 + d < b1 - wa / 2.0 {
                let w = &mut words[i];
                for k in [0, 3] {
                    w.quad[k] = [w.quad[k][0] + u[0] * d, w.quad[k][1] + u[1] * d];
                }
            }
        } else {
            let d = width - (b0 - space);
            if width - d > wb / 2.0 {
                let w = &mut words[i - 1];
                for k in [1, 2] {
                    w.quad[k] = [w.quad[k][0] - u[0] * d, w.quad[k][1] - u[1] * d];
                }
            }
        }
    }
}

/// A Type 3 font of `chars` (codes 1 to 255 in order), every glyph `glyph` (it draws nothing),
/// with their Unicode in a ToUnicode CMap.
fn glyphless_font(d: &mut EditDoc, chars: &[char], glyph: Ref) -> Ref {
    let mut procs = Dict::new();
    procs.set("g", glyph);
    let mut diffs = vec![Obj::Int(1)];
    diffs.extend(chars.iter().map(|_| Obj::name(b"g")));
    let mut enc = Dict::new();
    enc.set("Type", Obj::name(b"Encoding"));
    enc.set("Differences", Obj::Array(diffs));
    let mut cmap = String::from("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<00> <FF>\nendcodespacerange\n");
    for (block, cs) in chars.chunks(100).enumerate() {
        let _ = writeln!(cmap, "{} beginbfchar", cs.len());
        for (i, c) in cs.iter().enumerate() {
            let mut units = [0u16; 2];
            let hex: String = c.encode_utf16(&mut units).iter().map(|u| format!("{u:04X}")).collect();
            let _ = writeln!(cmap, "<{:02X}> <{hex}>", block * 100 + i + 1);
        }
        cmap.push_str("endbfchar\n");
    }
    cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    let to_unicode = super::stamp::new_stream(d, cmap.as_bytes());
    let mut f = Dict::new();
    f.set("Type", Obj::name(b"Font"));
    f.set("Subtype", Obj::name(b"Type3"));
    f.set("FontBBox", super::rect_obj([0.0, -200.0, ADVANCE, 800.0]));
    f.set("FontMatrix", Obj::Array([0.001, 0.0, 0.0, 0.001, 0.0, 0.0].map(Obj::Real).to_vec()));
    f.set("CharProcs", Obj::Dict(procs));
    f.set("Encoding", Obj::Dict(enc));
    f.set("FirstChar", Obj::Int(1));
    f.set("LastChar", Obj::Int(chars.len() as i64));
    f.set("Widths", Obj::Array(chars.iter().map(|_| Obj::Int(ADVANCE as i64)).collect()));
    f.set("Resources", Obj::Dict(Dict::new()));
    f.set("ToUnicode", to_unicode);
    d.add(Obj::Dict(f))
}
