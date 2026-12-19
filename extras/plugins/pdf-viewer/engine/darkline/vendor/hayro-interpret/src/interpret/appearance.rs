//! Appearances for annotations that have none (no `/AP`), drawn as PDFium and pdf.js draw them:
//! the basic markup annotations from their geometry and colors (square, circle, line, polyline,
//! polygon, ink, highlight, underline, strikeout, squiggly, a note's icon, free text), and form
//! fields from their values (text and combo box fields, check boxes and radio buttons, with their
//! background and border). Each is a small content stream in default user space, interpreted
//! with the form's resources (`/DR`) or, for fonts it lacks, the standard ones.
//!
//! Two media annotations get their document-defined static look here as well: a Sound annotation
//! its standard Speaker or Mic icon (ISO 32000-2 12.5.6.16), and a Movie annotation its
//! `/Movie /Poster` image when that is a stream (12.5.6.17). Screen and RichMedia have no
//! default appearance: without `/AP` they draw nothing, and an app supplies its own chrome.

use crate::BlendMode;
use crate::context::Context;
use crate::device::Device;
use crate::interpret::interpret;
use crate::interpret::state::TextStateFont;
use crate::util::RectExt;
use crate::x_object::ImageXObject;
use core::fmt::Write;
use hayro_syntax::content::TypedIter;
use hayro_syntax::object::{Array, Dict, Name, Object, Rect};
use hayro_syntax::page::Resources;
use hayro_syntax::reader::{Reader, ReaderContext, ReaderExt};
use kurbo::Affine;

/// Fonts for appearance text the form's resources don't have.
const STANDARD: &[u8] = b"<< /Font << /Helv << /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >> /ZaDb << /Type /Font /Subtype /Type1 /BaseFont /ZapfDingbats >> >> >>";

const MULTILINE: u32 = 1 << 12;
const PASSWORD: u32 = 1 << 13;
const RADIO: u32 = 1 << 15;
const PUSHBUTTON: u32 = 1 << 16;
const COMBO: u32 = 1 << 17;
const COMB: u32 = 1 << 24;

struct Out<'a> {
    s: String,
    resources: Option<Dict<'a>>,
    opacity: f32,
    multiply: bool,
}

/// Draws an appearance for `annot`, which has no `/AP`, if it's a kind drawn without one.
pub(crate) fn draw<'a>(
    annot: &Dict<'a>,
    page_resources: &Resources<'a>,
    context: &mut Context<'a>,
    device: &mut impl Device<'a>,
) {
    let Some(subtype) = annot.get::<Name<'_>>(b"Subtype".as_slice()) else { return };
    let Some(rect) = annot.get::<Rect>(b"Rect".as_slice()).map(|r| r.to_kurbo()) else { return };
    let mut out = Out { s: String::new(), resources: None, opacity: annot.get::<f32>(b"CA".as_slice()).unwrap_or(1.0).clamp(0.0, 1.0), multiply: false };
    match &*subtype {
        b"Square" | b"Circle" => shape(annot, rect, subtype.as_ref() == b"Circle", &mut out.s),
        b"Line" => {
            if let Some(l) = numbers(annot, b"L") && l.len() >= 4 {
                stroke_setup(annot, &mut out.s, false);
                let _ = write!(out.s, "{} {} m {} {} l S\n", l[0], l[1], l[2], l[3]);
            }
        }
        b"PolyLine" | b"Polygon" => {
            if let Some(v) = numbers(annot, b"Vertices") && v.len() >= 4 {
                let closed = subtype.as_ref() == b"Polygon";
                let fill = closed && color(annot, b"IC", true, &mut out.s);
                let stroke = stroke_setup(annot, &mut out.s, false);
                polyline(&v, &mut out.s);
                out.s.push_str(match (closed, fill, stroke) {
                    (true, true, true) => "b\n",
                    (true, true, false) => "f\n",
                    (true, false, _) => "s\n",
                    _ => "S\n",
                });
            }
        }
        b"Ink" => {
            if let Some(list) = annot.get::<Array<'_>>(b"InkList".as_slice()) {
                stroke_setup(annot, &mut out.s, true);
                for stroke in list.iter::<Array<'_>>() {
                    let v: Vec<f32> = stroke.iter::<f32>().collect();
                    if v.len() >= 2 {
                        let v = if v.len() == 2 { [v[0], v[1], v[0], v[1]].to_vec() } else { v };
                        polyline(&v, &mut out.s);
                        out.s.push_str("S\n");
                    }
                }
            }
        }
        b"Highlight" | b"Underline" | b"StrikeOut" | b"Squiggly" => {
            out.multiply = subtype.as_ref() == b"Highlight";
            text_marks(annot, subtype.as_ref(), &mut out.s);
        }
        b"Text" => note(annot, rect, &mut out.s),
        b"FreeText" => free_text(annot, rect, context, &mut out),
        b"Widget" => widget(annot, rect, context, &mut out),
        b"Sound" => sound_icon(annot, rect, &mut out.s),
        b"Movie" => {
            movie_poster(annot, rect, page_resources, context, device, out.opacity);
            return;
        }
        // ISO 32000-2 12.5.6.18 and 13.7.2: no `/AP` means no static appearance at all.
        b"Screen" | b"RichMedia" => return,
        _ => return,
    }
    if out.s.is_empty() {
        return;
    }
    let resources = out.resources.take().or_else(standard);
    let Some(resources) = resources else { return };
    context.save_state();
    context.fill_paint_mut().alpha = out.opacity;
    context.stroke_paint_mut().alpha = out.opacity;
    if out.multiply {
        context.compositing_mut().blend_mode = BlendMode::Multiply;
    }
    interpret(TypedIter::new(out.s.as_bytes()), &Resources::new(resources), context, device);
    context.restore_state(device);
}

fn standard<'a>() -> Option<Dict<'a>> {
    Reader::new(STANDARD).read_with_context::<Dict<'static>>(&ReaderContext::dummy())
}

fn numbers(d: &Dict<'_>, key: &[u8]) -> Option<Vec<f32>> {
    Some(d.get::<Array<'_>>(key)?.iter::<f32>().collect())
}

/// Sets the fill (or stroke) color from a color array: false when there's none to paint with.
fn color(d: &Dict<'_>, key: &[u8], fill: bool, s: &mut String) -> bool {
    let Some(c) = numbers(d, key) else { return false };
    let op = match (c.len(), fill) {
        (1, true) => "g",
        (1, false) => "G",
        (3, true) => "rg",
        (3, false) => "RG",
        (4, true) => "k",
        (4, false) => "K",
        _ => return false,
    };
    for v in &c {
        let _ = write!(s, "{v} ");
    }
    let _ = writeln!(s, "{op}");
    true
}

/// The border width: `/BS /W`, else `/Border`'s third entry, else 1.
fn border_width(d: &Dict<'_>) -> f32 {
    d.get::<Dict<'_>>(b"BS".as_slice())
        .and_then(|bs| bs.get::<f32>(b"W".as_slice()))
        .or_else(|| numbers(d, b"Border").and_then(|b| b.get(2).copied()))
        .unwrap_or(1.0)
        .max(0.0)
}

/// Stroke color (black when there's no `/C`), width and, for ink, round caps and joins: false
/// when the stroke paints nothing.
fn stroke_setup(d: &Dict<'_>, s: &mut String, round: bool) -> bool {
    let w = border_width(d);
    let painted = if d.get::<Array<'_>>(b"C".as_slice()).is_some() { color(d, b"C", false, s) } else {
        s.push_str("0 G\n");
        true
    };
    let _ = writeln!(s, "{w} w");
    if round {
        s.push_str("1 J 1 j\n");
    }
    painted && w > 0.0
}

fn polyline(v: &[f32], s: &mut String) {
    for (i, p) in v.chunks_exact(2).enumerate() {
        let _ = writeln!(s, "{} {} {}", p[0], p[1], if i == 0 { "m" } else { "l" });
    }
}

fn ellipse(r: kurbo::Rect, s: &mut String) {
    const K: f64 = 0.552_284_75;
    let (cx, cy, rx, ry) = (r.center().x, r.center().y, r.width() / 2.0, r.height() / 2.0);
    let _ = writeln!(s, "{} {} m", cx + rx, cy);
    let _ = writeln!(s, "{} {} {} {} {} {} c", cx + rx, cy + ry * K, cx + rx * K, cy + ry, cx, cy + ry);
    let _ = writeln!(s, "{} {} {} {} {} {} c", cx - rx * K, cy + ry, cx - rx, cy + ry * K, cx - rx, cy);
    let _ = writeln!(s, "{} {} {} {} {} {} c", cx - rx, cy - ry * K, cx - rx * K, cy - ry, cx, cy - ry);
    let _ = writeln!(s, "{} {} {} {} {} {} c h", cx + rx * K, cy - ry, cx + rx, cy - ry * K, cx + rx, cy);
}

fn shape(d: &Dict<'_>, rect: kurbo::Rect, circle: bool, s: &mut String) {
    let w = border_width(d) as f64;
    let mut r = rect;
    if let Some(rd) = numbers(d, b"RD") && rd.len() == 4 {
        r = kurbo::Rect::new(r.x0 + rd[0] as f64, r.y0 + rd[3] as f64, r.x1 - rd[2] as f64, r.y1 - rd[1] as f64);
    }
    let r = r.inset(-w / 2.0);
    if r.width() <= 0.0 || r.height() <= 0.0 {
        return;
    }
    let fill = color(d, b"IC", true, s);
    let stroke = stroke_setup(d, s, false);
    if !fill && !stroke {
        s.clear();
        return;
    }
    if circle {
        ellipse(r, s);
    } else {
        let _ = writeln!(s, "{} {} {} {} re", r.x0, r.y0, r.width(), r.height());
    }
    s.push_str(match (fill, stroke) {
        (true, true) => "B\n",
        (true, false) => "f\n",
        _ => "S\n",
    });
}

/// Highlights fill each quadrilateral; underline, strikeout and squiggly draw along it.
fn text_marks(d: &Dict<'_>, kind: &[u8], s: &mut String) {
    let Some(q) = numbers(d, b"QuadPoints") else { return };
    if !color(d, b"C", kind == b"Highlight", s) {
        if kind == b"Highlight" { s.push_str("1 1 0 rg\n") } else { s.push_str("0 G\n") }
    }
    // Patched: a squiggly underline's zigzags share 100000 points (2 MB of content; a page of
    // squiggled lines takes a fifth of that), then the rest are straight: they were up to 2001
    // points a quadrilateral, written out before any is drawn (20000 of them were 1.2 GB).
    let mut points = 100_000_usize;
    for p in q.chunks_exact(8) {
        // Upper left, upper right, lower left, lower right, as written in practice.
        let (ul, ur, ll, lr) = ((p[0], p[1]), (p[2], p[3]), (p[4], p[5]), (p[6], p[7]));
        let h = ((ul.0 - ll.0).powi(2) + (ul.1 - ll.1).powi(2)).sqrt();
        let lerp = |a: (f32, f32), b: (f32, f32), t: f32| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        match kind {
            b"Highlight" => {
                let _ = writeln!(s, "{} {} m {} {} l {} {} l {} {} l h f", ul.0, ul.1, ur.0, ur.1, lr.0, lr.1, ll.0, ll.1);
            }
            b"Squiggly" => {
                let _ = writeln!(s, "{} w", (h / 18.0).max(0.5));
                let (a, b) = (lerp(ll, ul, 0.05), lerp(lr, ur, 0.05));
                let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
                let n = ((len / (h / 4.0).max(1.0)) as usize).clamp(1, 2000).min(points.max(1));
                points = points.saturating_sub(n);
                let up = lerp((0.0, 0.0), (ul.0 - ll.0, ul.1 - ll.1), 0.12);
                for i in 0..=n {
                    let p = lerp(a, b, i as f32 / n as f32);
                    let (x, y) = if i % 2 == 1 { (p.0 + up.0, p.1 + up.1) } else { p };
                    let _ = writeln!(s, "{x} {y} {}", if i == 0 { "m" } else { "l" });
                }
                s.push_str("S\n");
            }
            _ => {
                let t = if kind == b"Underline" { 0.08 } else { 0.5 };
                let (a, b) = (lerp(ll, ul, t), lerp(lr, ur, t));
                let _ = writeln!(s, "{} w {} {} m {} {} l S", (h / 14.0).max(0.75), a.0, a.1, b.0, b.1);
            }
        }
    }
}

/// A note's icon: a page with a folded corner and three lines, at the top left of its rect.
fn note(d: &Dict<'_>, r: kurbo::Rect, s: &mut String) {
    let (x, y, n) = (r.x0, r.y1 - 20.0, 20.0);
    if !color(d, b"C", true, s) {
        s.push_str("1 0.9 0.3 rg\n");
    }
    let _ = writeln!(s, "0.2 G 0.6 w 1 j {} {} m {} {} l {} {} l {} {} l {} {} l h B", x + 2.0, y + n - 1.0, x + n - 6.0, y + n - 1.0, x + n - 2.0, y + n - 5.0, x + n - 2.0, y + 1.0, x + 2.0, y + 1.0);
    for k in 0..3 {
        let ly = y + n - 7.0 - 3.5 * k as f64;
        let _ = writeln!(s, "{} {} m {} {} l S", x + 5.0, ly, x + n - 5.0, ly);
    }
}

/// ISO 32000-2 12.5.6.16: a Sound annotation without an appearance gets the reader's icon for
/// its `/Name`, `Mic` for a microphone and Speaker (the default) otherwise, at its top left.
fn sound_icon(d: &Dict<'_>, r: kurbo::Rect, s: &mut String) {
    if r.width() <= 0.0 || r.height() <= 0.0 {
        return;
    }
    let (x, y) = (r.x0, r.y1 - 20.0);
    s.push_str("0 g 0 G\n");
    if d.get::<Name<'_>>(b"Name".as_slice()).as_deref() == Some(b"Mic") {
        // Capsule, cradle and stand.
        ellipse(kurbo::Rect::new(x + 7.0, y + 10.0, x + 13.0, y + 18.0), s);
        s.push_str("f\n");
        let _ = writeln!(s, "0.8 w 1 J {} {} m {} {} {} {} {} {} c S", x + 6.0, y + 9.0, x + 6.0, y + 5.0, x + 14.0, y + 5.0, x + 14.0, y + 9.0);
        let _ = writeln!(s, "{} {} m {} {} l S", x + 10.0, y + 5.0, x + 10.0, y + 2.0);
        let _ = writeln!(s, "{} {} m {} {} l S", x + 7.0, y + 2.0, x + 13.0, y + 2.0);
    } else {
        // Box, cone and two sound waves.
        let _ = writeln!(s, "{} {} 4 4 re f", x + 2.0, y + 8.0);
        let _ = writeln!(s, "{} {} m {} {} l {} {} l {} {} l h f", x + 6.0, y + 8.0, x + 11.0, y + 4.0, x + 11.0, y + 16.0, x + 6.0, y + 12.0);
        let _ = writeln!(s, "0.8 w 1 J {} {} m {} {} l {} {} l S", x + 13.0, y + 7.0, x + 15.0, y + 10.0, x + 13.0, y + 13.0);
        let _ = writeln!(s, "{} {} m {} {} l {} {} l S", x + 15.0, y + 5.0, x + 18.0, y + 10.0, x + 15.0, y + 15.0);
    }
}

/// A Movie annotation's `/Movie /Poster` when it is an image XObject stream (ISO 32000-2
/// 12.5.6.17 and 13.4): the still shown without an `/AP`. `Poster true` means "take it from the
/// movie file", which the player does; this renderer doesn't decode video frames.
fn movie_poster<'a>(
    d: &Dict<'a>,
    rect: kurbo::Rect,
    resources: &Resources<'a>,
    context: &mut Context<'a>,
    device: &mut impl Device<'a>,
    opacity: f32,
) {
    let Some(Object::Stream(stream)) = d
        .get::<Dict<'a>>(b"Movie".as_slice())
        .and_then(|m| m.get::<Object<'a>>(b"Poster".as_slice()))
    else {
        return;
    };
    let (w, h) = (rect.width(), rect.height());
    if !(w > 0.0 && h > 0.0) {
        return;
    }
    let warning_sink = context.settings.warning_sink.clone();
    let transfer_function = context.compositing().transfer_function.clone();
    let cache = context.interpreter_cache.object_cache.clone();
    let Some(image) = ImageXObject::new(
        &stream,
        |name| context.get_color_space(resources, name),
        &warning_sink,
        &cache,
        transfer_function,
    ) else {
        return;
    };
    // The poster keeps its aspect ratio in the annotation's rect, centred; `contain` never
    // overflows, so it needs no clip.
    let (iw, ih) = (image.width() as f64, image.height() as f64);
    if !(iw > 0.0 && ih > 0.0) {
        return;
    }
    let scale = (w / iw).min(h / ih);
    let (pw, ph) = (iw * scale, ih * scale);
    let affine = Affine::new([
        pw,
        0.0,
        0.0,
        ph,
        rect.x0 + (w - pw) / 2.0,
        rect.y0 + (h - ph) / 2.0,
    ]);
    context.save_state();
    context.fill_paint_mut().alpha = opacity;
    context.pre_concat_affine(affine);
    context.push_root_transform();
    image.draw(context, device);
    context.pop_root_transform();
    context.restore_state(device);
}

/// A `/DA` string's font name, size and color operator.
struct Da {
    font: Vec<u8>,
    size: f32,
    color: String,
}

fn parse_da(da: &[u8]) -> Da {
    let text = String::from_utf8_lossy(da);
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let mut out = Da { font: b"Helv".to_vec(), size: 0.0, color: String::from("0 g") };
    for (i, t) in tokens.iter().enumerate() {
        match *t {
            "Tf" if i >= 2 => {
                out.font = tokens[i - 2].trim_start_matches('/').as_bytes().to_vec();
                out.size = tokens[i - 1].parse().unwrap_or(0.0);
            }
            "g" | "rg" | "k" => {
                let n = match *t { "g" => 1, "rg" => 3, _ => 4 };
                if i >= n && tokens[i - n..i].iter().all(|x| x.parse::<f32>().is_ok()) {
                    out.color = tokens[i - n..=i].join(" ");
                }
            }
            _ => {}
        }
    }
    out
}

/// A text string's characters (UTF-16 with its byte order mark, else PDFDocEncoding as Latin-1).
fn decode(b: &[u8]) -> String {
    if b.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = b[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        char::decode_utf16(units).map(|c| c.unwrap_or('?')).collect()
    } else {
        b.iter().map(|&c| c as char).collect()
    }
}

/// Characters as a simple font's codes (Latin-1; others as `?`).
fn codes(t: &str) -> Vec<u8> {
    t.chars().map(|c| if (c as u32) < 0x100 && (c >= ' ' || c == '\t') { c as u8 } else { b'?' }).collect()
}

fn pdf_string(codes: &[u8], s: &mut String) {
    s.push('(');
    for &c in codes {
        match c {
            b'(' | b')' | b'\\' => {
                s.push('\\');
                s.push(c as char);
            }
            0x20..=0x7E => s.push(c as char),
            _ => {
                let _ = write!(s, "\\{c:03o}");
            }
        }
    }
    s.push(')');
}

/// The value of `key` on the field or the nearest ancestor that has it.
fn inherited<'a>(d: &Dict<'a>, key: &[u8]) -> Option<Object<'a>> {
    let mut cur = Some(d.clone());
    for _ in 0..64 {
        let c = cur?;
        if let Some(v) = c.get::<Object<'a>>(key) {
            return Some(v);
        }
        cur = c.get::<Dict<'a>>(b"Parent".as_slice());
    }
    None
}

fn inherited_bytes(d: &Dict<'_>, key: &[u8]) -> Option<Vec<u8>> {
    match inherited(d, key)? {
        Object::String(s) => Some(s.as_bytes().to_vec()),
        Object::Name(n) => Some(n.to_vec()),
        _ => None,
    }
}

fn inherited_number(d: &Dict<'_>, key: &[u8]) -> Option<f64> {
    match inherited(d, key)? {
        Object::Number(n) => Some(n.as_f64()),
        _ => None,
    }
}

fn acro_form<'a>(context: &Context<'a>) -> Option<Dict<'a>> {
    context.xref.get::<Dict<'a>>(context.xref.root_id())?.get::<Dict<'a>>(b"AcroForm".as_slice())
}

/// A text measurer for a font of `resources` (or the standard ones), in points at `size`.
struct Measure<'a> {
    font: Option<TextStateFont<'a>>,
    size: f32,
}

impl Measure<'_> {
    fn width(&self, codes: &[u8]) -> f32 {
        self.scaled(self.advances(0.0, codes))
    }

    /// `codes`' advances added to `sum` one by one, as `width` adds them: a line measured a word
    /// at a time comes to what measuring it whole does.
    fn advances(&self, sum: f32, codes: &[u8]) -> f32 {
        match &self.font {
            Some(f) => codes.iter().fold(sum, |s, &c| s + f.code_advance(u32::from(c)).x as f32),
            None => sum + codes.len() as f32,
        }
    }

    fn scaled(&self, advances: f32) -> f32 {
        match &self.font {
            Some(_) => advances * self.size / 1000.0,
            None => advances * self.size * 0.5,
        }
    }
}

/// The font a `/DA` names, from `dr` or the standard fonts: its resources, the name to use and a
/// measurer for it.
fn da_font<'a>(da: &Da, dr: Option<Dict<'a>>, context: &mut Context<'a>) -> (Option<Dict<'a>>, Vec<u8>, Option<TextStateFont<'a>>) {
    let in_dr = dr.as_ref().and_then(|r| r.get::<Dict<'a>>(b"Font".as_slice())).and_then(|f| f.get::<Dict<'a>>(da.font.as_slice()));
    // A simple font only: the codes written are Latin-1.
    let simple = in_dr.as_ref().is_some_and(|f| matches!(f.get::<Name<'_>>(b"Subtype".as_slice()).as_deref(), Some(b"Type1" | b"TrueType" | b"MMType1")));
    if simple && let (Some(dr), Some(f)) = (dr, in_dr) {
        let font = context.resolve_font(&f);
        return (Some(dr), da.font.clone(), font);
    }
    let std = standard();
    let f = std.as_ref().and_then(|r| r.get::<Dict<'a>>(b"Font".as_slice())).and_then(|f| f.get::<Dict<'a>>(b"Helv".as_slice()));
    let font = f.and_then(|f| context.resolve_font(&f));
    (std, b"Helv".to_vec(), font)
}

/// Lines of `text` broken to fit `width` at word boundaries (and at its own line breaks).
// Patched: the line's measure is kept as it grows, a word's advances added to it, and the line
// grows in place: it was copied and measured again with each word, quadratic in a line's length,
// before any of it was drawn (one line of 40000 words: still going after 10 s; now 22 ms).
fn wrap(text: &str, width: f32, m: &Measure<'_>) -> Vec<String> {
    let mut lines = Vec::new();
    for para in text.split(['\r', '\n']) {
        let mut line = String::new();
        let mut advances = 0.0;
        for word in para.split(' ') {
            let word_codes = codes(word);
            if line.is_empty() {
                line.push_str(word);
                advances = m.advances(0.0, &word_codes);
                continue;
            }
            let with = m.advances(m.advances(advances, b" "), &word_codes);
            if m.scaled(with) > width {
                lines.push(core::mem::replace(&mut line, String::from(word)));
                advances = m.advances(0.0, &word_codes);
            } else {
                line.push(' ');
                line.push_str(word);
                advances = with;
            }
        }
        lines.push(line);
    }
    lines
}

fn free_text<'a>(d: &Dict<'a>, r: kurbo::Rect, context: &mut Context<'a>, out: &mut Out<'a>) {
    let s = &mut out.s;
    let w = d.get::<Dict<'_>>(b"BS".as_slice()).and_then(|bs| bs.get::<f32>(b"W".as_slice())).unwrap_or(0.0);
    if w > 0.0 {
        if !color(d, b"C", false, s) {
            s.push_str("0 G\n");
        }
        let _ = writeln!(s, "{w} w {} {} {} {} re S", r.x0 + w as f64 / 2.0, r.y0 + w as f64 / 2.0, r.width() - w as f64, r.height() - w as f64);
    }
    let text = d.get::<hayro_syntax::object::String<'_>>(b"Contents".as_slice()).map(|t| decode(t.as_bytes())).unwrap_or_default();
    if text.is_empty() {
        return;
    }
    let da = parse_da(&d.get::<hayro_syntax::object::String<'_>>(b"DA".as_slice()).map(|t| t.as_bytes().to_vec()).unwrap_or_default());
    let dr = acro_form(context).and_then(|a| a.get::<Dict<'a>>(b"DR".as_slice()));
    let (res, name, font) = da_font(&da, dr, context);
    out.resources = res;
    let size = if da.size > 0.0 { da.size } else { 12.0 };
    let m = Measure { font, size };
    let pad = 2.0 + w;
    let q = d.get::<i32>(b"Q".as_slice()).unwrap_or(0);
    let s = &mut out.s;
    let _ = writeln!(s, "q {} {} {} {} re W n BT /{} {size} Tf {}", r.x0, r.y0, r.width(), r.height(), String::from_utf8_lossy(&name), da.color);
    let inner = r.width() as f32 - 2.0 * pad;
    let mut y = r.y1 as f32 - pad - size * 0.8;
    for line in wrap(&text, inner, &m) {
        let c = codes(&line);
        let x = r.x0 as f32 + pad + match q { 1 => (inner - m.width(&c)) / 2.0, 2 => inner - m.width(&c), _ => 0.0 };
        let _ = write!(s, "1 0 0 1 {x} {y} Tm ");
        pdf_string(&c, s);
        s.push_str(" Tj\n");
        y -= size * 1.15;
    }
    s.push_str("ET Q\n");
}

fn widget<'a>(d: &Dict<'a>, r: kurbo::Rect, context: &mut Context<'a>, out: &mut Out<'a>) {
    let (w, h) = (r.width() as f32, r.height() as f32);
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let mk = d.get::<Dict<'a>>(b"MK".as_slice());
    let bw = mk.as_ref().filter(|m| m.get::<Array<'_>>(b"BC".as_slice()).is_some()).map(|_| border_width(d)).unwrap_or(0.0);
    let ft = inherited_bytes(d, b"FT").unwrap_or_default();
    let ff = inherited_number(d, b"Ff").unwrap_or(0.0) as u32;
    let form = acro_form(context);
    let mut s = String::new();
    let _ = writeln!(s, "q 1 0 0 1 {} {} cm", r.x0, r.y0);
    // Background and border.
    if let Some(mk) = &mk {
        if color(mk, b"BG", true, &mut s) {
            let _ = writeln!(s, "0 0 {w} {h} re f");
        }
        if bw > 0.0 && color(mk, b"BC", false, &mut s) {
            let _ = writeln!(s, "{bw} w {} {} {} {} re S", bw / 2.0, bw / 2.0, w - bw, h - bw);
        }
    }
    let pad = 2.0 * bw.max(1.0);
    match ft.as_slice() {
        b"Btn" if ff & PUSHBUTTON == 0 => {
            let on = d.get::<Name<'_>>(b"AS".as_slice()).is_some_and(|n| n.as_ref() != b"Off");
            if on {
                let radio = ff & RADIO != 0;
                let ch = mk.as_ref().and_then(|m| m.get::<hayro_syntax::object::String<'_>>(b"CA".as_slice())).and_then(|c| c.as_bytes().first().copied()).unwrap_or(if radio { b'l' } else { b'4' });
                let da = parse_da(&inherited_bytes(d, b"DA").unwrap_or_default());
                let res = standard();
                let font = res.as_ref().and_then(|r| r.get::<Dict<'a>>(b"Font".as_slice())).and_then(|f| f.get::<Dict<'a>>(b"ZaDb".as_slice())).and_then(|f| context.resolve_font(&f));
                let size = if da.size > 0.0 { da.size } else { (w.min(h) - 2.0 * pad).max(1.0) * 0.8 };
                let m = Measure { font, size };
                let x = (w - m.width(&[ch])) / 2.0;
                let y = (h - size * 0.7) / 2.0;
                let _ = write!(s, "BT /ZaDb {size} Tf {} 1 0 0 1 {x} {y} Tm ", da.color);
                pdf_string(&[ch], &mut s);
                s.push_str(" Tj ET\n");
                out.resources = res;
            }
        }
        b"Tx" | b"Ch" if ft.as_slice() == b"Tx" || ff & COMBO != 0 => {
            let value = match inherited(d, b"V") {
                Some(Object::String(t)) => decode(t.as_bytes()),
                Some(Object::Array(a)) => a.iter::<hayro_syntax::object::String<'_>>().next().map(|t| decode(t.as_bytes())).unwrap_or_default(),
                Some(Object::Name(n)) => decode(n.as_ref()),
                _ => String::new(),
            };
            if !value.is_empty() {
                let da_bytes = inherited_bytes(d, b"DA").or_else(|| form.as_ref().and_then(|f| f.get::<hayro_syntax::object::String<'_>>(b"DA".as_slice())).map(|t| t.as_bytes().to_vec())).unwrap_or_default();
                let da = parse_da(&da_bytes);
                let dr = form.as_ref().and_then(|f| f.get::<Dict<'a>>(b"DR".as_slice()));
                let (res, name, font) = da_font(&da, dr, context);
                out.resources = res;
                let multiline = ft.as_slice() == b"Tx" && ff & MULTILINE != 0;
                let size = if da.size > 0.0 { da.size } else if multiline { 12.0 } else { ((h - 2.0 * pad) * 0.7).clamp(1.0, 12.0) };
                let m = Measure { font, size };
                let q = inherited_number(d, b"Q").map(|q| q as i32).or_else(|| form.as_ref().and_then(|f| f.get::<i32>(b"Q".as_slice()))).unwrap_or(0);
                let text = if ft.as_slice() == b"Tx" && ff & PASSWORD != 0 { value.chars().map(|_| '*').collect() } else { value };
                let inner = w - 2.0 * pad;
                let _ = writeln!(s, "{bw} {bw} {} {} re W n BT /{} {size} Tf {}", w - 2.0 * bw, h - 2.0 * bw, String::from_utf8_lossy(&name), da.color);
                let max_len = inherited_number(d, b"MaxLen").unwrap_or(0.0).max(0.0) as u32;
                if ft.as_slice() == b"Tx" && ff & COMB != 0 && max_len > 0 && !multiline {
                    // One character a cell.
                    let cell = w / max_len as f32;
                    let y = (h - size * 0.78) / 2.0 + size * 0.1;
                    for (i, c) in codes(&text).into_iter().take(max_len as usize).enumerate() {
                        let x = cell * i as f32 + (cell - m.width(&[c])) / 2.0;
                        let _ = write!(s, "1 0 0 1 {x} {y} Tm ");
                        pdf_string(&[c], &mut s);
                        s.push_str(" Tj\n");
                    }
                } else {
                    let lines = if multiline { wrap(&text, inner, &m) } else { vec![text.replace(['\r', '\n'], " ")] };
                    let mut y = if multiline { h - pad - size * 0.8 } else { (h - size * 0.78) / 2.0 + size * 0.1 };
                    for line in lines {
                        let c = codes(&line);
                        let x = pad + match q { 1 => (inner - m.width(&c)) / 2.0, 2 => inner - m.width(&c), _ => 0.0 };
                        let _ = write!(s, "1 0 0 1 {x} {y} Tm ");
                        pdf_string(&c, &mut s);
                        s.push_str(" Tj\n");
                        y -= size * 1.15;
                    }
                }
                s.push_str("ET\n");
            }
        }
        _ => {}
    }
    s.push_str("Q\n");
    // Nothing but the frame and restore: nothing to draw.
    if s.lines().count() > 2 {
        out.s = s;
    }
}
