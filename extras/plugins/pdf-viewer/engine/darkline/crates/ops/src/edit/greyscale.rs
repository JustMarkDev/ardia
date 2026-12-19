//! Object-level greyscale conversion: color operators in content streams and appearance streams
//! are rewritten as grey, and color raster images are converted in place to DeviceGray. Text and
//! vector paths stay vectors; nothing is rasterized.

use super::content::{Operation, parse_spans, splice};
use super::stamp::new_stream;
use super::{EditDoc, real};
use crate::inspect::{ExtractMode, Inspector, PixelData};
use crate::pdf::Data;
use crate::pdf::obj::{Dict, Identity, Obj, Ref, StreamObj};
use crate::pdf::write::{deflate, stream_dict_bytes};
use crate::util::{Bytes, invalid};
use reader_core::Result;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

/// Rec. 709 luminance of an RGB colour, clamped to 0..=1.
pub fn rgb_to_luma(r: f64, g: f64, b: f64) -> f64 {
    (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 1.0)
}

/// Rec. 709 luminance of a CMYK colour, clamped to 0..=1.
pub fn cmyk_to_luma(c: f64, m: f64, y: f64, k: f64) -> f64 {
    let c = c.clamp(0.0, 1.0);
    let m = m.clamp(0.0, 1.0);
    let y = y.clamp(0.0, 1.0);
    let k = k.clamp(0.0, 1.0);
    rgb_to_luma(
        (1.0 - c) * (1.0 - k),
        (1.0 - m) * (1.0 - k),
        (1.0 - y) * (1.0 - k),
    )
}

struct State {
    images: usize,
    events: usize,
    forms: HashSet<Ref>,
    images_seen: HashSet<Ref>,
}

fn num(v: f64) -> Obj {
    Obj::from((v * 1_000_000.0).round() / 1_000_000.0)
}

/// Convert the color operators of a content stream. None when it doesn't parse to its end or has
/// no color operators to change.
fn rewrite_content(d: &EditDoc, s: &StreamObj) -> Option<Vec<u8>> {
    let bytes = d.stream_decoded(s)?;
    let (ops, spans, complete) = parse_spans(&bytes);
    if !complete {
        return None;
    }
    let mut edits = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        let want = match op.operator.as_str() {
            "rg" | "RG" => 3,
            "k" | "K" => 4,
            _ => continue,
        };
        if op.operands.len() != want {
            continue;
        }
        let vals: Vec<f64> = op.operands.iter().filter_map(|o| o.as_f64()).collect();
        if vals.len() != op.operands.len() {
            continue;
        }
        let (new_op, luma) = match op.operator.as_str() {
            "rg" => ("g", rgb_to_luma(vals[0], vals[1], vals[2])),
            "RG" => ("G", rgb_to_luma(vals[0], vals[1], vals[2])),
            "k" => ("g", cmyk_to_luma(vals[0], vals[1], vals[2], vals[3])),
            "K" => ("G", cmyk_to_luma(vals[0], vals[1], vals[2], vals[3])),
            _ => continue,
        };
        edits.push((i..i + 1, vec![Operation::new(new_op, vec![num(luma)])]));
    }
    if edits.is_empty() {
        None
    } else {
        Some(splice(&bytes, &spans, &edits))
    }
}

fn set_stream_content(s: &mut StreamObj, converted: Vec<u8>) {
    s.dict.set("Filter", Obj::name(b"FlateDecode"));
    s.dict.remove(b"DecodeParms");
    s.data = Data::Bytes(deflate(&converted, 6).into());
}

fn convert_page_contents(d: &mut EditDoc, c: &Obj) -> Result<Option<Obj>> {
    match d.resolve(c) {
        Obj::Array(a) => {
            let mut out = Vec::with_capacity(a.len());
            let mut changed = false;
            for el in a {
                if let Obj::Stream(s) = d.resolve(&el) {
                    if let Some(conv) = rewrite_content(d, &s) {
                        let id = new_stream(d, &conv);
                        out.push(Obj::Ref(id));
                        changed = true;
                    } else {
                        out.push(el);
                    }
                } else {
                    out.push(el);
                }
            }
            Ok(changed.then(|| Obj::Array(out)))
        }
        Obj::Stream(s) => {
            if let Some(conv) = rewrite_content(d, &s) {
                let id = new_stream(d, &conv);
                Ok(Some(Obj::Ref(id)))
            } else {
                Ok(None)
            }
        }
        _ => Ok(None),
    }
}

fn convert_resources(
    d: &mut EditDoc,
    res: &mut Dict,
    state: &mut State,
    convert_images: bool,
    depth: usize,
) -> Result<bool> {
    if depth > 16 {
        return Ok(false);
    }
    let Some(mut xo) = d.dget(res, b"XObject").and_then(|o| o.as_dict().cloned()) else {
        return Ok(false);
    };
    let keys: Vec<Vec<u8>> = xo.0.iter().map(|(k, _)| k.clone()).collect();
    let mut direct = false;
    for k in keys {
        let Some(val) = xo.get(&k).cloned() else {
            continue;
        };
        let resolved = d.resolve(&val);
        let Obj::Stream(st) = resolved else { continue };
        match st.dict.name(b"Subtype") {
            Some(b"Form") => {
                if let Some(r) = val.as_ref() {
                    if state.forms.insert(r) {
                        let mut s = (*st).clone();
                        let mut changed = false;
                        if let Some(conv) = rewrite_content(d, &s) {
                            set_stream_content(&mut s, conv);
                            changed = true;
                        }
                        if let Some(child_val) = s.dict.get(b"Resources").cloned()
                            && let Some(mut child) = d.resolve(&child_val).as_dict().cloned()
                            && convert_resources(d, &mut child, state, convert_images, depth + 1)?
                        {
                            s.dict.set("Resources", Obj::Dict(child));
                            changed = true;
                        }
                        if changed {
                            d.set(r, Obj::Stream(Box::new(s)));
                            state.events += 1;
                        }
                    }
                } else {
                    let mut s = (*st).clone();
                    let mut changed = false;
                    if let Some(conv) = rewrite_content(d, &s) {
                        set_stream_content(&mut s, conv);
                        changed = true;
                    }
                    if let Some(child_val) = s.dict.get(b"Resources").cloned()
                        && let Some(mut child) = d.resolve(&child_val).as_dict().cloned()
                        && convert_resources(d, &mut child, state, convert_images, depth + 1)?
                    {
                        s.dict.set("Resources", Obj::Dict(child));
                        changed = true;
                    }
                    if changed {
                        xo.set(k, Obj::Stream(Box::new(s)));
                        direct = true;
                        state.events += 1;
                    }
                }
            }
            Some(b"Image") if convert_images => {
                if let Some(r) = val.as_ref() {
                    if state.images_seen.insert(r)
                        && let Some(new) = convert_image_stream(d, &st)
                    {
                        d.set(r, Obj::Stream(Box::new(new)));
                        state.images += 1;
                        state.events += 1;
                    }
                } else if let Some(new) = convert_image_stream(d, &st) {
                    xo.set(k, Obj::Stream(Box::new(new)));
                    direct = true;
                    state.images += 1;
                    state.events += 1;
                }
            }
            _ => {}
        }
    }
    if direct {
        res.set("XObject", Obj::Dict(xo));
        Ok(true)
    } else {
        Ok(false)
    }
}

fn convert_color_array(d: &EditDoc, o: &Obj) -> Option<Obj> {
    let arr = d.resolve(o).as_array()?.clone();
    let vals: Vec<f64> = arr.iter().filter_map(|x| d.resolve(x).as_f64()).collect();
    if vals.len() != arr.len() {
        return None;
    }
    let luma = match vals.len() {
        3 => rgb_to_luma(vals[0], vals[1], vals[2]),
        4 => cmyk_to_luma(vals[0], vals[1], vals[2], vals[3]),
        _ => return None,
    };
    Some(Obj::Array(vec![real(luma)]))
}

/// Convert an annotation appearance stream (AP N, as a stream or a state dictionary of streams)
/// and the form XObjects its resources draw. Returns whether anything changed and, for a direct
/// stream or dictionary, the replacement to put back in its slot.
fn convert_ap(
    d: &mut EditDoc,
    val: &Obj,
    state: &mut State,
    depth: usize,
) -> Result<(bool, Option<Obj>)> {
    if depth > 8 {
        return Ok((false, None));
    }
    let before = state.events;
    let slot_ref = val.as_ref();
    match d.resolve(val) {
        Obj::Stream(st) => {
            let mut s = *st;
            if let Some(conv) = rewrite_content(d, &s) {
                set_stream_content(&mut s, conv);
                state.events += 1;
            }
            if let Some(rv) = s.dict.get(b"Resources").cloned()
                && let Some(mut res) = d.resolve(&rv).as_dict().cloned()
                && convert_resources(d, &mut res, state, false, 1)?
            {
                s.dict.set("Resources", Obj::Dict(res));
            }
            if state.events == before {
                Ok((false, None))
            } else if let Some(r) = slot_ref {
                d.set(r, Obj::Stream(Box::new(s)));
                Ok((true, None))
            } else {
                Ok((true, Some(Obj::Stream(Box::new(s)))))
            }
        }
        Obj::Dict(mut states) => {
            let keys: Vec<Vec<u8>> = states.0.iter().map(|(k, _)| k.clone()).collect();
            let mut changed = false;
            for k in keys {
                let Some(v) = states.get(&k).cloned() else {
                    continue;
                };
                let (c, rep) = convert_ap(d, &v, state, depth + 1)?;
                if c {
                    changed = true;
                    if let Some(nv) = rep {
                        states.set(k, nv);
                    }
                }
            }
            if !changed {
                Ok((false, None))
            } else if let Some(r) = slot_ref {
                d.set(r, Obj::Dict(states));
                Ok((true, None))
            } else {
                Ok((true, Some(Obj::Dict(states))))
            }
        }
        _ => Ok((false, None)),
    }
}

fn convert_annots(d: &mut EditDoc, pd: &mut Dict, state: &mut State) -> Result<bool> {
    let Some(a_val) = pd.get(b"Annots").cloned() else {
        return Ok(false);
    };
    let Some(mut arr) = d.resolve(&a_val).as_array().cloned() else {
        return Ok(false);
    };
    let mut changed = false;
    for slot in &mut arr {
        let val = slot.clone();
        let (is_ref, mut ad) = match val.as_ref() {
            Some(r) => match d.get_dict(r) {
                Some(x) => (Some(r), x),
                None => continue,
            },
            None => match d.resolve(&val).as_dict().cloned() {
                Some(x) => (None, x),
                None => continue,
            },
        };
        let mut ad_changed = false;
        for key in [b"C".as_slice(), b"IC"] {
            if let Some(o) = ad.get(key).cloned()
                && let Some(new) = convert_color_array(d, &o)
            {
                ad.set(key, new);
                ad_changed = true;
            }
        }
        if let Some(ap_val) = ad.get(b"AP").cloned() {
            let (ap_ref, mut apd) = match ap_val.as_ref() {
                Some(r) => (Some(r), d.get_dict(r).unwrap_or_default()),
                None => (
                    None,
                    d.resolve(&ap_val).as_dict().cloned().unwrap_or_default(),
                ),
            };
            if let Some(n_val) = apd.get(b"N").cloned() {
                let (n_changed, rep) = convert_ap(d, &n_val, state, 0)?;
                if n_changed {
                    if let Some(new_n) = rep {
                        apd.set("N", new_n);
                    }
                    match ap_ref {
                        Some(r) => d.set(r, Obj::Dict(apd.clone())),
                        None => ad.set("AP", Obj::Dict(apd)),
                    }
                    ad_changed = true;
                }
            }
        }
        if ad_changed {
            changed = true;
            state.events += 1;
            match is_ref {
                Some(r) => d.set(r, Obj::Dict(ad)),
                None => *slot = Obj::Dict(ad),
            }
        }
    }
    if changed {
        pd.set("Annots", Obj::Array(arr));
        Ok(true)
    } else {
        Ok(false)
    }
}

fn is_color_space(d: &EditDoc, o: &Obj, depth: usize) -> bool {
    if depth > 8 {
        return false;
    }
    match d.resolve(o) {
        Obj::Name(n) => match n.as_slice() {
            b"DeviceGray" | b"CalGray" | b"G" | b"Pattern" => false,
            b"DeviceRGB" | b"DeviceCMYK" | b"CalRGB" | b"Lab" | b"RGB" | b"CMYK" => true,
            _ => true,
        },
        Obj::Array(a) => {
            let Some(head) = a
                .first()
                .map(|x| d.resolve(x))
                .and_then(|x| x.as_name().map(|n| n.to_vec()))
            else {
                return false;
            };
            match head.as_slice() {
                b"ICCBased" => {
                    a.get(1)
                        .map(|x| d.resolve(x))
                        .and_then(|s| {
                            s.as_dict()
                                .and_then(|dd| dd.get(b"N"))
                                .and_then(|v| d.resolve(v).as_f64())
                        })
                        .unwrap_or(3.0)
                        > 1.0
                }
                b"Indexed" | b"I" => a
                    .get(1)
                    .is_some_and(|base| is_color_space(d, base, depth + 1)),
                b"CalGray" => false,
                b"CalRGB" | b"Lab" | b"DeviceRGB" | b"DeviceCMYK" | b"DeviceN" | b"Separation" => {
                    true
                }
                _ => true,
            }
        }
        _ => false,
    }
}

fn strip_refs(d: &EditDoc, o: &Obj, depth: usize) -> Option<Obj> {
    if depth > 16 {
        return None;
    }
    match d.resolve(o) {
        Obj::Array(a) => {
            let mut out = Vec::with_capacity(a.len());
            for x in &a {
                out.push(strip_refs(d, x, depth + 1)?);
            }
            Some(Obj::Array(out))
        }
        Obj::Dict(dd) => {
            let mut out = Dict::new();
            for (k, v) in dd.0 {
                if let Some(sv) = strip_refs(d, &v, depth + 1) {
                    out.0.push((k, sv));
                }
            }
            Some(Obj::Dict(out))
        }
        Obj::Stream(_) | Obj::Ref(_) => None,
        other => Some(other),
    }
}

fn prepare_color_space(d: &EditDoc, o: &Obj, depth: usize) -> Option<Obj> {
    if depth > 8 {
        return None;
    }
    match d.resolve(o) {
        Obj::Name(n) => match n.as_slice() {
            b"DeviceRGB" | b"DeviceCMYK" | b"DeviceGray" | b"CalRGB" | b"CalGray" | b"Lab" => {
                Some(Obj::Name(n))
            }
            _ => None,
        },
        Obj::Array(a) => {
            let head = d.resolve(a.first()?).as_name().map(|n| n.to_vec())?;
            match head.as_slice() {
                b"ICCBased" => {
                    let s = d.resolve(a.get(1)?);
                    let n = s
                        .as_dict()
                        .and_then(|dd| dd.get(b"N"))
                        .and_then(|v| d.resolve(v).as_f64())
                        .unwrap_or(3.0) as i64;
                    Some(Obj::name(match n {
                        1 => b"DeviceGray",
                        4 => b"DeviceCMYK",
                        _ => b"DeviceRGB",
                    }))
                }
                b"Indexed" | b"I" => {
                    let base = prepare_color_space(d, a.get(1)?, depth + 1)?;
                    let hival = strip_refs(d, a.get(2)?, depth + 1)?;
                    let lookup = match d.resolve(a.get(3)?) {
                        Obj::Str(s) => Obj::Str(s),
                        Obj::Stream(st) => Obj::Str(d.stream_decoded(&st)?),
                        _ => return None,
                    };
                    Some(Obj::Array(vec![Obj::name(b"Indexed"), base, hival, lookup]))
                }
                b"CalRGB" | b"CalGray" | b"Lab" => {
                    let dict = d.resolve(a.get(1)?).as_dict().cloned()?;
                    let mut out = Dict::new();
                    for (k, v) in dict.0 {
                        if let Some(sv) = strip_refs(d, &v, depth + 1) {
                            out.0.push((k, sv));
                        }
                    }
                    Some(Obj::Array(vec![Obj::name(&head), Obj::Dict(out)]))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

fn build_mini_pdf(objs: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offs = Vec::with_capacity(objs.len());
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(o);
        out.extend_from_slice(b"\nendobj\n");
    }
    let x = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f\r\n", objs.len() + 1).as_bytes());
    for o in offs {
        out.extend_from_slice(format!("{o:010} 00000 n\r\n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    out
}

fn content_stream_obj(data: &[u8]) -> Vec<u8> {
    let mut out = stream_dict_bytes(&Dict::new(), &mut Identity, data.len());
    out.extend_from_slice(b"\nstream\n");
    out.extend_from_slice(data);
    out.extend_from_slice(b"\nendstream");
    out
}

/// Decode an image stream through a one-page temporary document, giving 8-bit grey samples.
fn decode_image_luma(d: &EditDoc, s: &StreamObj) -> Option<(u32, u32, Vec<u8>)> {
    let dict = &s.dict;
    let width = dict.get(b"Width").and_then(|o| d.resolve(o).as_f64())?;
    let height = dict.get(b"Height").and_then(|o| d.resolve(o).as_f64())?;
    if !(width >= 1.0 && height >= 1.0 && width <= 65535.0 && height <= 65535.0) {
        return None;
    }
    let raw = d.stream_raw(&s.data)?;
    let mut md = Dict::new();
    md.set("Type", Obj::name(b"XObject"));
    md.set("Subtype", Obj::name(b"Image"));
    md.set("Width", Obj::Int(width as i64));
    md.set("Height", Obj::Int(height as i64));
    let bpc = dict
        .get(b"BitsPerComponent")
        .and_then(|o| d.resolve(o).as_f64())
        .unwrap_or(8.0)
        .max(1.0) as i64;
    md.set("BitsPerComponent", Obj::Int(bpc));
    md.set(
        "ColorSpace",
        prepare_color_space(d, dict.get(b"ColorSpace")?, 0)?,
    );
    for k in [b"Filter".as_slice(), b"DecodeParms", b"Decode"] {
        if let Some(v) = dict.get(k).and_then(|o| strip_refs(d, o, 0)) {
            md.set(k, v);
        }
    }
    let mut img_obj = stream_dict_bytes(&md, &mut Identity, raw.len());
    img_obj.extend_from_slice(b"\nstream\n");
    img_obj.extend_from_slice(&raw);
    img_obj.extend_from_slice(b"\nendstream");
    let objs = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 1 1] /Resources << /XObject << /Im0 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
        content_stream_obj(b"q 1 0 0 1 0 0 cm /Im0 Do Q"),
        img_obj,
    ];
    let pdf = build_mini_pdf(&objs);
    let insp = Inspector::open(Arc::new(Bytes::Owned(pdf)), None).ok()?;
    let none = Mutex::new(HashSet::new());
    let got = insp
        .page_images(0, Some(ExtractMode::Decoded), &none)
        .ok()?;
    let (_, px) = got.pixels.into_iter().next()?;
    let PixelData::Raw {
        width,
        height,
        channels,
        data,
    } = px
    else {
        return None;
    };
    let luma = match channels {
        1 => data,
        2 => data.as_chunks::<2>().0.iter().map(|c| c[0]).collect(),
        3 => data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|c| {
                (0.2126 * c[0] as f64 + 0.7152 * c[1] as f64 + 0.0722 * c[2] as f64)
                    .round()
                    .clamp(0.0, 255.0) as u8
            })
            .collect(),
        4 => data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| {
                (0.2126 * c[0] as f64 + 0.7152 * c[1] as f64 + 0.0722 * c[2] as f64)
                    .round()
                    .clamp(0.0, 255.0) as u8
            })
            .collect(),
        _ => return None,
    };
    (luma.len() == (width as usize) * (height as usize)).then_some((width, height, luma))
}

fn convert_image_stream(d: &EditDoc, s: &StreamObj) -> Option<StreamObj> {
    let dict = &s.dict;
    if matches!(
        dict.get(b"ImageMask").map(|o| d.resolve(o)),
        Some(Obj::Bool(true))
    ) {
        return None;
    }
    let cs = dict.get(b"ColorSpace")?;
    if !is_color_space(d, cs, 0) {
        return None;
    }
    let (dw, dh, luma) = decode_image_luma(d, s)?;
    let orig_w = dict
        .get(b"Width")
        .filter(|o| o.as_f64().is_some())
        .cloned()
        .unwrap_or(Obj::Int(dw as i64));
    let orig_h = dict
        .get(b"Height")
        .filter(|o| o.as_f64().is_some())
        .cloned()
        .unwrap_or(Obj::Int(dh as i64));
    let filters: Vec<Vec<u8>> = match dict.get(b"Filter").map(|o| d.resolve(o)) {
        Some(Obj::Name(n)) => vec![n],
        Some(Obj::Array(a)) => a
            .iter()
            .filter_map(|x| d.resolve(x).as_name().map(|n| n.to_vec()))
            .collect(),
        _ => Vec::new(),
    };
    let jpeg = filters.len() == 1 && matches!(filters[0].as_slice(), b"DCTDecode" | b"DCT");
    let mut nd = Dict::new();
    nd.set("Type", Obj::name(b"XObject"));
    nd.set("Subtype", Obj::name(b"Image"));
    nd.set("Width", orig_w);
    nd.set("Height", orig_h);
    nd.set("ColorSpace", Obj::name(b"DeviceGray"));
    nd.set("BitsPerComponent", Obj::Int(8));
    for k in [
        b"SMask".as_slice(),
        b"Interpolate",
        b"OC",
        b"Name",
        b"Intent",
        b"Metadata",
        b"StructParent",
    ] {
        if let Some(v) = dict.get(k) {
            nd.set(k, v.clone());
        }
    }
    let bytes = if jpeg && dw <= 65535 && dh <= 65535 {
        let mut out = Vec::new();
        let enc = jpeg_encoder::Encoder::new(&mut out, 85);
        let ok = enc
            .encode(&luma, dw as u16, dh as u16, jpeg_encoder::ColorType::Luma)
            .is_ok()
            && !out.is_empty();
        if ok {
            nd.set("Filter", Obj::name(b"DCTDecode"));
            out
        } else {
            nd.set("Filter", Obj::name(b"FlateDecode"));
            deflate(&luma, 6)
        }
    } else {
        nd.set("Filter", Obj::name(b"FlateDecode"));
        deflate(&luma, 6)
    };
    Some(StreamObj {
        dict: nd,
        data: Data::Bytes(bytes.into()),
    })
}

/// Convert color operators and color raster images of the document (or of the selected pages) to
/// greyscale in place. Returns how many images were converted and how many pages changed.
pub fn convert_to_greyscale(
    d: &mut EditDoc,
    pages: Option<&[usize]>,
    include_markup: bool,
) -> Result<(usize, usize)> {
    let list: Vec<usize> = match pages {
        Some(p) => p.to_vec(),
        None => (0..d.page_count()).collect(),
    };
    for &p in &list {
        if p >= d.page_count() {
            return Err(invalid(format!(
                "page {} isn't in the document ({} pages)",
                p + 1,
                d.page_count()
            )));
        }
    }
    let mut state = State {
        images: 0,
        events: 0,
        forms: HashSet::new(),
        images_seen: HashSet::new(),
    };
    let mut pages_converted = 0usize;
    for (i, &page) in list.iter().enumerate() {
        d.relax(i);
        let pr = d.page(page)?;
        let mut pd = d
            .get_dict(pr)
            .ok_or_else(|| invalid("page object missing"))?;
        let before = state.events;
        let mut pd_changed = false;
        if let Some(c) = pd.get(b"Contents").cloned()
            && let Some(new_contents) = convert_page_contents(d, &c)?
        {
            pd.set("Contents", new_contents);
            pd_changed = true;
            state.events += 1;
        }
        if let Some(rv) = pd
            .get(b"Resources")
            .cloned()
            .or_else(|| d.inherited(pr, b"Resources"))
            && let Some(mut res) = d.resolve(&rv).as_dict().cloned()
            && convert_resources(d, &mut res, &mut state, true, 0)?
        {
            pd.set("Resources", Obj::Dict(res));
            pd_changed = true;
        }
        if include_markup && convert_annots(d, &mut pd, &mut state)? {
            pd_changed = true;
        }
        if pd_changed {
            d.set(pr, Obj::Dict(pd));
        }
        if state.events > before {
            pages_converted += 1;
        }
    }
    Ok((state.images, pages_converted))
}
