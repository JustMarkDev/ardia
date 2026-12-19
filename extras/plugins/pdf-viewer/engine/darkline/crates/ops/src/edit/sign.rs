//! Signatures for filling and signing (not certificate signatures, which sign a `/Sig` field
//! and come later; nothing here is in their way): drawn strokes, typed text as glyph outlines,
//! or an imported image with its paper taken out, placed on a page as a `/Stamp` annotation
//! whose appearance is the signature, which every reader shows and prints. Moving or resizing
//! one is a change of its `/Rect` (readers fit the appearance to it), for any stamp.

use super::{EditDoc, PageGeom, real, rect_obj};
use crate::pdf::{Data, Dict, Obj, Ref, StreamObj};
use crate::util::{encode_text, invalid};
use reader_core::Result;
use serde::{Deserialize, Serialize};
use std::fmt::Write;

/// A path segment, in the signature's box (points, y down).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Seg {
    M([f32; 2]),
    L([f32; 2]),
    C([f32; 2], [f32; 2], [f32; 2]),
    Z,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Ink {
    /// Drawn: strokes of points, drawn smooth with round ends at `width`.
    Strokes { strokes: Vec<Vec<[f32; 2]>>, width: f32 },
    /// Typed: the glyphs' outlines, filled.
    Outlines { segs: Vec<Seg> },
    /// Imported: RGBA pixels as a PNG (kept beside the signature's description, not in it).
    Image {
        #[serde(skip)]
        png: Vec<u8>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Signature {
    pub ink: Ink,
    /// The box the ink is in, in points (its aspect is kept when placed).
    pub size: [f32; 2],
    /// Strokes' and outlines' colour, RGB 0..1 (an image keeps its own).
    pub color: [f32; 3],
}

// ---- Making signatures ----

/// Strokes drawn in a `w` x `h` pad, cropped to the ink (with half a stroke's margin).
pub fn drawn(strokes: &[Vec<[f32; 2]>], width: f32, color: [f32; 3]) -> Result<Signature> {
    let pts: Vec<[f32; 2]> = strokes.iter().flatten().copied().collect();
    if pts.is_empty() {
        return Err(invalid("nothing was drawn"));
    }
    let m = width;
    let (x0, y0) = (pts.iter().map(|p| p[0]).fold(f32::MAX, f32::min) - m, pts.iter().map(|p| p[1]).fold(f32::MAX, f32::min) - m);
    let (x1, y1) = (pts.iter().map(|p| p[0]).fold(f32::MIN, f32::max) + m, pts.iter().map(|p| p[1]).fold(f32::MIN, f32::max) + m);
    let strokes = strokes.iter().filter(|s| !s.is_empty()).map(|s| s.iter().map(|p| [p[0] - x0, p[1] - y0]).collect()).collect();
    Ok(Signature { ink: Ink::Strokes { strokes, width }, size: [x1 - x0, y1 - y0], color })
}

/// `text` set in `font` (TrueType or OpenType bytes) at 48 points, as outlines.
pub fn typed(text: &str, font: &[u8], color: [f32; 3]) -> Result<Signature> {
    use skrifa::MetadataProvider;
    use skrifa::instance::{LocationRef, Size};
    use skrifa::outline::{DrawSettings, OutlinePen};
    let text = text.trim();
    if text.is_empty() {
        return Err(invalid("nothing was typed"));
    }
    let f = skrifa::FontRef::new(font).map_err(|e| invalid(format!("the signature font doesn't load: {e}")))?;
    let size = Size::new(48.0);
    let loc = LocationRef::default();
    let metrics = f.metrics(size, loc);
    let (ascent, descent) = (metrics.ascent, -metrics.descent);
    let advances = f.glyph_metrics(size, loc);
    let outlines = f.outline_glyphs();
    let charmap = f.charmap();
    struct Pen {
        segs: Vec<Seg>,
        x: f32,
        top: f32,
        last: [f32; 2],
    }
    impl Pen {
        fn p(&self, x: f32, y: f32) -> [f32; 2] {
            [self.x + x, self.top - y]
        }
    }
    impl OutlinePen for Pen {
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
    // The script's strokes reach past its ascent and descent: half an em of air either side.
    let pad = 12.0;
    let mut pen = Pen { segs: Vec::new(), x: pad, top: ascent + pad, last: [0.0; 2] };
    if text.chars().all(|c| charmap.map(c).is_some()) {
        for ch in text.chars() {
            let Some(gid) = charmap.map(ch) else { continue };
            if let Some(g) = outlines.get(gid) {
                g.draw(DrawSettings::unhinted(size, loc), &mut pen).map_err(|e| invalid(format!("a glyph doesn't draw: {e}")))?;
            }
            pen.x += advances.advance_width(gid).unwrap_or(0.0);
        }
    } else {
        // Letters the font lacks (Japanese in a Latin script's font) in a font of the system's
        // that has them, each run shaped (Arabic joined, right to left).
        use super::scripts::{Face, Faces, Piece, lay};
        let mut faces = Faces::new(text, false);
        faces.list.push(Face::new(std::sync::Arc::new(font.to_vec()), 0, false).ok_or_else(|| invalid("the signature font has no outlines"))?);
        let mut slots = std::collections::HashMap::new();
        for c in text.chars() {
            if let std::collections::hash_map::Entry::Vacant(e) = slots.entry(c) {
                e.insert(if faces.list[0].has(c) { 0 } else { faces.find(c).unwrap_or(0) });
            }
        }
        for piece in lay(text, &faces.list, &|c| slots.get(&c).copied()) {
            let Piece::Set(i, glyphs) = piece else { continue };
            let Some(f) = faces.list[i].font() else { continue };
            let scale = 48.0 / faces.list[i].upem as f32;
            let outlines = f.outline_glyphs();
            for g in glyphs {
                if let Some(o) = outlines.get(skrifa::GlyphId::new(g.gid as u32)) {
                    let (x, top) = (pen.x, pen.top);
                    (pen.x, pen.top) = (x + g.dx as f32 * scale, top - g.dy as f32 * scale);
                    o.draw(DrawSettings::unhinted(size, loc), &mut pen).map_err(|e| invalid(format!("a glyph doesn't draw: {e}")))?;
                    (pen.x, pen.top) = (x, top);
                }
                pen.x += g.adv as f32 * scale;
            }
        }
    }
    Ok(Signature { ink: Ink::Outlines { segs: pen.segs }, size: [pen.x + pad, ascent + descent + 2.0 * pad], color })
}

/// An image (PNG or JPEG) of a signature: decoded by drawing it, at most 1200 x 600 pixels, the
/// paper taken out (pixels as light as the paper around them go transparent, the ink keeps its
/// colour unmixed from the paper at its edges), and cropped to the ink. The paper's shade is
/// found block by block, so a photo's uneven light and tinted paper go too.
pub fn image(name: &str, bytes: &[u8]) -> Result<Signature> {
    let doc = super::images_to_pdf(&[super::ImageInput { name: name.into(), bytes: bytes.to_vec() }], super::PageSize::Fit { dpi: Some(72.0) })?;
    let pdf = reader_core::Document::from_bytes(doc.to_bytes(&Default::default())?, None)?;
    let sz = pdf.page_sizes()[0];
    let scale = (1200.0 / sz.w).min(600.0 / sz.h).min(1.0);
    let b = pdf.render(&reader_core::RenderRequest::page(0, scale), &reader_core::CancelToken::new())?;
    let (w, h) = (b.width as usize, b.height as usize);
    let lum: Vec<f32> = b.data.as_chunks::<4>().0.iter().map(|c| 0.299 * c[0] as f32 + 0.587 * c[1] as f32 + 0.114 * c[2] as f32).collect();
    let paper = paper_shade(&b.data, &lum, w, h);
    // The ink: about as dark as the darkest pixels get.
    let mut sorted = lum.clone();
    sorted.sort_by(f32::total_cmp);
    let ink = sorted[sorted.len() / 100];
    let mut rgba = vec![0u8; w * h * 4];
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let p = paper[i];
            let pl = 0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2];
            // Within the paper's own grain (10 levels) is paper.
            let a = ((pl - 10.0 - lum[i]) / (pl - 10.0 - ink).max(30.0)).clamp(0.0, 1.0);
            if a <= 0.0 {
                continue;
            }
            for c in 0..3 {
                // c = a * ink + (1 - a) * paper, solved for the ink.
                let v = b.data[i * 4 + c] as f32;
                rgba[i * 4 + c] = ((v - (1.0 - a) * p[c]) / a).clamp(0.0, 255.0) as u8;
            }
            rgba[i * 4 + 3] = (a * 255.0) as u8;
            if a > 0.1 {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return Err(invalid("no signature found in the image: it's blank, or too light"));
    }
    let m = 4;
    let (x0, y0, x1, y1) = (x0.saturating_sub(m), y0.saturating_sub(m), (x1 + m).min(w), (y1 + m).min(h));
    let (cw, ch) = (x1 - x0, y1 - y0);
    let mut crop = Vec::with_capacity(cw * ch * 4);
    for y in y0..y1 {
        crop.extend_from_slice(&rgba[(y * w + x0) * 4..(y * w + x1) * 4]);
    }
    let mut png = Vec::new();
    {
        let mut e = png::Encoder::new(&mut png, cw as u32, ch as u32);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        let mut wr = e.write_header().map_err(|e| invalid(e.to_string()))?;
        wr.write_image_data(&crop).map_err(|e| invalid(e.to_string()))?;
    }
    // Drawn at 150 dpi as a starting size.
    let k = 72.0 / 150.0;
    Ok(Signature { ink: Ink::Image { png }, size: [cw as f32 * k, ch as f32 * k], color: [0.0; 3] })
}

/// The paper's colour under each pixel: in 32-pixel blocks, the mean of the lightest fifth (ink
/// rarely covers more of a block), each block the median of it and its neighbours (for the few
/// it does), blended between blocks' centres.
fn paper_shade(rgba: &[u8], lum: &[f32], w: usize, h: usize) -> Vec<[f32; 3]> {
    const B: usize = 32;
    let (gw, gh) = (w.div_ceil(B), h.div_ceil(B));
    let mut grid = vec![[0f32; 4]; gw * gh];
    for gy in 0..gh {
        for gx in 0..gw {
            let mut px: Vec<usize> = (gy * B..((gy + 1) * B).min(h)).flat_map(|y| (gx * B..((gx + 1) * B).min(w)).map(move |x| y * w + x)).collect();
            px.sort_by(|a, b| lum[*b].total_cmp(&lum[*a]));
            let top = &px[..(px.len() / 5).max(1)];
            let mut m = [0f32; 4];
            for &i in top {
                for c in 0..3 {
                    m[c] += rgba[i * 4 + c] as f32;
                }
                m[3] += lum[i];
            }
            grid[gy * gw + gx] = m.map(|v| v / top.len() as f32);
        }
    }
    let smooth: Vec<[f32; 4]> = (0..gw * gh)
        .map(|g| {
            let (gx, gy) = ((g % gw) as i64, (g / gw) as i64);
            let mut n: Vec<[f32; 4]> = (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (gx + dx, gy + dy))).filter(|&(x, y)| x >= 0 && y >= 0 && x < gw as i64 && y < gh as i64).map(|(x, y)| grid[y as usize * gw + x as usize]).collect();
            n.sort_by(|a, b| a[3].total_cmp(&b[3]));
            n[n.len() / 2]
        })
        .collect();
    let at = |gx: usize, gy: usize| smooth[gy.min(gh - 1) * gw + gx.min(gw - 1)];
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let fy = ((y as f32 + 0.5) / B as f32 - 0.5).max(0.0);
        let (gy, ty) = (fy as usize, fy.fract());
        for x in 0..w {
            let fx = ((x as f32 + 0.5) / B as f32 - 0.5).max(0.0);
            let (gx, tx) = (fx as usize, fx.fract());
            let (a, b, c, d) = (at(gx, gy), at(gx + 1, gy), at(gx, gy + 1), at(gx + 1, gy + 1));
            out.push([0, 1, 2].map(|k| (a[k] * (1.0 - tx) + b[k] * tx) * (1.0 - ty) + (c[k] * (1.0 - tx) + d[k] * tx) * ty));
        }
    }
    out
}

pub(crate) fn decode_png(png_bytes: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(png_bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = dec.read_info().map_err(|e| invalid(e.to_string()))?;
    let mut buf = vec![0; r.output_buffer_size().ok_or_else(|| invalid("image too large"))?];
    let info = r.next_frame(&mut buf).map_err(|e| invalid(e.to_string()))?;
    if info.color_type != png::ColorType::Rgba {
        return Err(invalid("a signature image is RGBA"));
    }
    buf.truncate(info.buffer_size());
    Ok((info.width, info.height, buf))
}

// ---- Placing them ----

fn num(v: f32) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The appearance's content, in its box (PDF y up), and the image it draws, if any.
pub(crate) fn content(sig: &Signature) -> Result<(String, Option<Obj>)> {
    let h = sig.size[1];
    let p = |q: [f32; 2]| format!("{} {}", num(q[0]), num(h - q[1]));
    let [r, g, b] = sig.color.map(|c| num(c.clamp(0.0, 1.0)));
    let mut s = String::new();
    match &sig.ink {
        Ink::Strokes { strokes, width } => {
            let _ = writeln!(s, "{r} {g} {b} RG {} w 1 J 1 j", num(*width));
            for st in strokes {
                let _ = write!(s, "{} m ", p(st[0]));
                if st.len() == 1 {
                    let _ = write!(s, "{} l ", p(st[0]));
                }
                // Through every point, smooth (Catmull-Rom as Béziers).
                for i in 0..st.len().saturating_sub(1) {
                    let (a, b0, c, d) = (st[i.saturating_sub(1)], st[i], st[i + 1], st[(i + 2).min(st.len() - 1)]);
                    let c1 = [b0[0] + (c[0] - a[0]) / 6.0, b0[1] + (c[1] - a[1]) / 6.0];
                    let c2 = [c[0] - (d[0] - b0[0]) / 6.0, c[1] - (d[1] - b0[1]) / 6.0];
                    let _ = write!(s, "{} {} {} c ", p(c1), p(c2), p(c));
                }
                s.push_str("S\n");
            }
            Ok((s, None))
        }
        Ink::Outlines { segs } => {
            let _ = writeln!(s, "{r} {g} {b} rg");
            for seg in segs {
                let _ = match seg {
                    Seg::M(q) => write!(s, "{} m ", p(*q)),
                    Seg::L(q) => write!(s, "{} l ", p(*q)),
                    Seg::C(a, b0, c) => write!(s, "{} {} {} c ", p(*a), p(*b0), p(*c)),
                    Seg::Z => write!(s, "h "),
                };
            }
            s.push_str("f\n");
            Ok((s, None))
        }
        Ink::Image { png } => {
            let (w, ih, rgba) = decode_png(png)?;
            let rgb: Vec<u8> = rgba.as_chunks::<4>().0.iter().flat_map(|c| [c[0], c[1], c[2]]).collect();
            let alpha: Vec<u8> = rgba.as_chunks::<4>().0.iter().map(|c| c[3]).collect();
            let image = |cs: &[u8], data: &[u8]| {
                let mut d = Dict::new();
                d.set("Type", Obj::name(b"XObject"));
                d.set("Subtype", Obj::name(b"Image"));
                d.set("Width", Obj::Int(w as i64));
                d.set("Height", Obj::Int(ih as i64));
                d.set("ColorSpace", Obj::name(cs));
                d.set("BitsPerComponent", Obj::Int(8));
                d.set("Filter", Obj::name(b"FlateDecode"));
                StreamObj { dict: d, data: Data::Bytes(crate::pdf::write::deflate(data, 6).into()) }
            };
            let mut im = image(b"DeviceRGB", &rgb);
            im.dict.set("SMask", Obj::Stream(Box::new(image(b"DeviceGray", &alpha))));
            let _ = writeln!(s, "q {} 0 0 {} 0 0 cm /Im0 Do Q", num(sig.size[0]), num(h));
            Ok((s, Some(Obj::Stream(Box::new(im)))))
        }
    }
}

/// The appearance stream: the signature in its box, turned against the page's rotation so it
/// stands upright as the page is shown.
fn appearance(d: &mut EditDoc, sig: &Signature, rotate: i32) -> Result<Obj> {
    let (body, image) = content(sig)?;
    let (w, h) = (sig.size[0] as f64, sig.size[1] as f64);
    let mut f = Dict::new();
    f.set("Type", Obj::name(b"XObject"));
    f.set("Subtype", Obj::name(b"Form"));
    f.set("BBox", rect_obj([0.0, 0.0, w, h]));
    let m = match rotate.rem_euclid(360) {
        90 => Some([0.0, 1.0, -1.0, 0.0, h, 0.0]),
        180 => Some([-1.0, 0.0, 0.0, -1.0, w, h]),
        270 => Some([0.0, -1.0, 1.0, 0.0, 0.0, w]),
        _ => None,
    };
    if let Some(m) = m {
        f.set("Matrix", Obj::Array(m.iter().map(|v| real(*v)).collect()));
    }
    let mut res = Dict::new();
    if let Some(im) = image {
        // The image (and its mask) as objects of their own.
        let Obj::Stream(mut s) = im else { unreachable!() };
        if let Some(Obj::Stream(mask)) = s.dict.remove(b"SMask") {
            let mr = d.add(Obj::Stream(mask));
            s.dict.set("SMask", mr);
        }
        let ir = d.add(Obj::Stream(s));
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
    Ok(Obj::Stream(Box::new(StreamObj { dict: f, data: Data::Bytes(data.into()) })))
}

/// Put `sig` on page `page` (0-based) filling `rect` (page space). Returns the annotation.
pub fn add(d: &mut EditDoc, page: usize, rect: [f64; 4], sig: &Signature, id: &str, date: &str) -> Result<Ref> {
    if !(rect[2] > rect[0] && rect[3] > rect[1]) || sig.size[0] <= 0.0 || sig.size[1] <= 0.0 {
        return Err(invalid("a signature needs some size"));
    }
    let pr = d.page(page)?;
    let g = PageGeom::of(d, pr);
    let ap = appearance(d, sig, g.rotate)?;
    let apr = d.add(ap);
    let mut a = Dict::new();
    a.set("Type", Obj::name(b"Annot"));
    a.set("Subtype", Obj::name(b"Stamp"));
    a.set("Rect", rect_obj(g.user_rect(rect)));
    a.set("F", Obj::Int(4));
    a.set("P", pr);
    a.set("NM", Obj::Str(encode_text(id)));
    a.set("M", Obj::Str(date.as_bytes().to_vec()));
    a.set("CreationDate", Obj::Str(date.as_bytes().to_vec()));
    a.set("Contents", Obj::Str(encode_text("Signature")));
    let mut apd = Dict::new();
    apd.set("N", apr);
    a.set("AP", Obj::Dict(apd));
    let r = d.add(Obj::Dict(a));
    super::annots::append(d, pr, r)?;
    Ok(r)
}

/// Move or resize annotation `annot` on page `page` to `rect` (page space): readers fit its
/// appearance to its rectangle.
pub fn set_rect(d: &mut EditDoc, page: usize, annot: Ref, rect: [f64; 4], date: &str) -> Result<()> {
    if !(rect[2] > rect[0] && rect[3] > rect[1]) {
        return Err(invalid("an annotation needs some size"));
    }
    let pr = d.page(page)?;
    if !super::annots::list(d, page)?.iter().any(|a| a.annot == annot) {
        return Err(invalid(format!("that annotation isn't on page {}", page + 1)));
    }
    let g = PageGeom::of(d, pr);
    let mut a = d.get_dict(annot).ok_or_else(|| invalid("annotation object missing"))?;
    a.set("Rect", rect_obj(g.user_rect(rect)));
    a.set("M", Obj::Str(date.as_bytes().to_vec()));
    d.set(annot, Obj::Dict(a));
    Ok(())
}

/// `sig` drawn on its own, `height` pixels tall (RGBA, on white): what it looks like placed.
pub fn render(sig: &Signature, height: u32) -> Result<(u32, u32, Vec<u8>)> {
    let (w, h) = (sig.size[0] as f64, sig.size[1] as f64);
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
    add(&mut d, 0, [0.0, 0.0, w, h], sig, "preview", "D:20260101000000Z")?;
    let doc = reader_core::Document::from_bytes(d.to_bytes(&Default::default())?, None)?;
    let b = doc.render(&reader_core::RenderRequest::page(0, height as f32 / h as f32), &reader_core::CancelToken::new())?;
    Ok((b.width, b.height, b.data))
}
