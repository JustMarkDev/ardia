//! PDF/A-2b preflight and preparation: report what a document lacks, and make a copy fit for
//! archival saving (scripts stripped, non-PDF/A attachments removed, an sRGB output intent added
//! when absent, and an uncompressed PDF/A-2b XMP identification packet written).

use super::{EditDoc, catalog_of, names_child, put_names_child};
use crate::inspect::Inspector;
use crate::pdf::{Data, Dict, Obj, Ref, SaveMode, SaveOptions, StreamObj};
use crate::util::Bytes;
use reader_core::Result;
use serde::Serialize;
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, schemars::JsonSchema)]
pub enum PdfALevel {
    A2b,
}

#[derive(Clone, Debug, Default, Serialize, schemars::JsonSchema)]
pub struct PdfAPreflight {
    pub total_fonts: usize,
    pub unembedded_fonts: Vec<String>,
    pub scripts_count: usize,
    pub attachments_count: usize,
    pub encrypted: bool,
    pub signed: bool,
    pub has_output_intent: bool,
}

fn inspector_of(d: &EditDoc) -> Option<Inspector> {
    if d.source_count() > 0 {
        if d.has_overlay() {
            let base = d.engine_document(0).ok()?;
            let overlay = d.overlay().ok()?;
            let view = base.with_overlay(overlay).ok()?;
            let pdf = view.engine_pdf()?;
            return Some(Inspector::from_engine(pdf));
        }
        if let Ok(base) = d.engine_document(0)
            && let Some(pdf) = base.engine_pdf()
        {
            return Some(Inspector::from_engine(pdf));
        }
    }
    let bytes = d
        .to_bytes(&SaveOptions {
            mode: SaveMode::Rewrite,
            ..Default::default()
        })
        .ok()?;
    let password = if d.source_count() > 0 {
        d.source(0).password()
    } else {
        None
    };
    Inspector::open(Arc::new(Bytes::Owned(bytes)), password).ok()
}

fn count_action(d: &EditDoc, o: &Obj, seen: &mut HashSet<Ref>, n: &mut usize, depth: usize) {
    if depth > 16 {
        return;
    }
    if let Some(r) = o.as_ref()
        && !seen.insert(r)
    {
        return;
    }
    match d.resolve(o) {
        Obj::Array(a) => {
            for x in &a {
                count_action(d, x, seen, n, depth + 1);
            }
        }
        Obj::Dict(dd) => {
            if dd.name(b"S") == Some(b"JavaScript") || dd.has(b"JS") {
                *n += 1;
            }
            if let Some(next) = dd.get(b"Next") {
                count_action(d, next, seen, n, depth + 1);
            }
        }
        _ => {}
    }
}

fn count_aa(d: &EditDoc, owner: &Dict, seen: &mut HashSet<Ref>, n: &mut usize) {
    if let Some(o) = owner.get(b"AA")
        && let Some(aa) = d.resolve(o).as_dict().cloned()
    {
        for (_, v) in aa.0 {
            count_action(d, &v, seen, n, 0);
        }
    }
}

fn count_scripts(d: &EditDoc) -> usize {
    let Some(cat) = d.catalog() else { return 0 };
    let mut seen = HashSet::new();
    let mut n = 0usize;
    for (_, v) in names_child(d, &cat, b"JavaScript") {
        n += 1;
        if let Some(r) = v.as_ref() {
            seen.insert(r);
        }
    }
    if let Some(oa) = cat.get(b"OpenAction") {
        count_action(d, oa, &mut seen, &mut n, 0);
    }
    count_aa(d, &cat, &mut seen, &mut n);
    if let Some(af) = d.dget(&cat, b"AcroForm").and_then(|o| o.as_dict().cloned()) {
        count_aa(d, &af, &mut seen, &mut n);
        if let Some(fields) = d.dget(&af, b"Fields").and_then(|o| o.as_array().cloned()) {
            let mut stack: Vec<(Obj, usize)> = fields.into_iter().map(|f| (f, 0)).collect();
            let mut visited = HashSet::new();
            let mut steps = 0usize;
            while let Some((f, depth)) = stack.pop() {
                steps += 1;
                if depth > 32 || steps > 100_000 {
                    continue;
                }
                if let Some(r) = f.as_ref()
                    && !visited.insert(r)
                {
                    continue;
                }
                let Some(fd) = d.resolve(&f).as_dict().cloned() else {
                    continue;
                };
                if let Some(a) = fd.get(b"A") {
                    count_action(d, a, &mut seen, &mut n, 0);
                }
                count_aa(d, &fd, &mut seen, &mut n);
                if let Some(kids) = d.dget(&fd, b"Kids").and_then(|o| o.as_array().cloned()) {
                    for k in kids {
                        stack.push((k, depth + 1));
                    }
                }
            }
        }
    }
    if let Some(out) = cat
        .get(b"Outlines")
        .cloned()
        .and_then(|o| d.resolve(&o).as_dict().cloned())
    {
        count_aa(d, &out, &mut seen, &mut n);
        if let Some(first) = out.get(b"First").cloned() {
            let mut stack = vec![(first, 0usize)];
            let mut visited = HashSet::new();
            let mut steps = 0usize;
            while let Some((item, depth)) = stack.pop() {
                steps += 1;
                if depth > 64 || steps > 100_000 {
                    continue;
                }
                if let Some(r) = item.as_ref()
                    && !visited.insert(r)
                {
                    continue;
                }
                let Some(it) = d.resolve(&item).as_dict().cloned() else {
                    continue;
                };
                if let Some(a) = it.get(b"A") {
                    count_action(d, a, &mut seen, &mut n, 0);
                }
                count_aa(d, &it, &mut seen, &mut n);
                if let Some(next) = it.get(b"Next") {
                    stack.push((next.clone(), depth + 1));
                }
                if let Some(kid) = it.get(b"First") {
                    stack.push((kid.clone(), depth + 1));
                }
            }
        }
    }
    for p in 0..d.page_count() {
        d.relax(p);
        let Ok(pr) = d.page(p) else { continue };
        let Some(pd) = d.get_dict(pr) else { continue };
        count_aa(d, &pd, &mut seen, &mut n);
        if let Some(annots) = d.dget(&pd, b"Annots").and_then(|o| o.as_array().cloned()) {
            let mut visited = HashSet::new();
            for a in annots {
                if let Some(r) = a.as_ref()
                    && !visited.insert(r)
                {
                    continue;
                }
                let Some(ad) = d.resolve(&a).as_dict().cloned() else {
                    continue;
                };
                if let Some(act) = ad.get(b"A") {
                    count_action(d, act, &mut seen, &mut n, 0);
                }
                count_aa(d, &ad, &mut seen, &mut n);
            }
        }
    }
    n
}

pub fn preflight(d: &EditDoc) -> PdfAPreflight {
    let mut out = PdfAPreflight::default();
    if let Some(insp) = inspector_of(d) {
        let pages: Vec<usize> = (0..insp.page_count()).collect();
        let fonts = insp.fonts(&pages);
        out.total_fonts = fonts.len();
        let mut names = HashSet::new();
        for f in fonts {
            if !f.embedded && names.insert(f.name.clone()) {
                out.unembedded_fonts.push(f.name);
            }
        }
        out.attachments_count = insp.attachments().len();
        if insp.security().is_some() {
            out.encrypted = true;
        }
    } else if let Some(cat) = d.catalog() {
        out.attachments_count = names_child(d, &cat, b"EmbeddedFiles").len();
    }
    if d.source_count() > 0 && d.source(0).trailer.encrypted {
        out.encrypted = true;
    }
    out.signed = d.signatures() > 0;
    if let Some(cat) = d.catalog() {
        out.has_output_intent = d
            .dget(&cat, b"OutputIntents")
            .and_then(|o| o.as_array().map(|a| !a.is_empty()))
            .unwrap_or(false);
    }
    out.scripts_count = count_scripts(d);
    out
}

pub fn srgb_icc_profile() -> Vec<u8> {
    let mut tags: Vec<(&'static [u8; 4], Vec<u8>)> = Vec::new();
    let mut desc = Vec::new();
    desc.extend_from_slice(b"desc");
    desc.extend_from_slice(&0u32.to_be_bytes());
    let name = b"sRGB IEC61966-2.1";
    desc.extend_from_slice(&((name.len() + 1) as u32).to_be_bytes());
    desc.extend_from_slice(name);
    desc.push(0);
    desc.extend_from_slice(&0u32.to_be_bytes());
    desc.extend_from_slice(&0u32.to_be_bytes());
    desc.extend_from_slice(&[0u8, 0]);
    desc.push(0);
    desc.extend_from_slice(&[0u8; 67]);
    tags.push((b"desc", desc));
    let mut cprt = Vec::new();
    cprt.extend_from_slice(b"text");
    cprt.extend_from_slice(&0u32.to_be_bytes());
    cprt.extend_from_slice(b"Public Domain");
    cprt.push(0);
    tags.push((b"cprt", cprt));
    let xyz = |x: f64, y: f64, z: f64| -> Vec<u8> {
        let s15 = |v: f64| ((v * 65536.0).round() as i32) as u32;
        let mut v = Vec::new();
        v.extend_from_slice(b"XYZ ");
        v.extend_from_slice(&0u32.to_be_bytes());
        v.extend_from_slice(&s15(x).to_be_bytes());
        v.extend_from_slice(&s15(y).to_be_bytes());
        v.extend_from_slice(&s15(z).to_be_bytes());
        v
    };
    tags.push((b"wtpt", xyz(0.9642, 1.0, 0.8249)));
    tags.push((b"rXYZ", xyz(0.4360747, 0.2225045, 0.0139322)));
    tags.push((b"gXYZ", xyz(0.3850649, 0.7168786, 0.0971045)));
    tags.push((b"bXYZ", xyz(0.1430804, 0.0606169, 0.7141733)));
    let curv = || -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(b"curv");
        v.extend_from_slice(&0u32.to_be_bytes());
        v.extend_from_slice(&1u32.to_be_bytes());
        v.extend_from_slice(&((2.2f64 * 256.0).round() as u16).to_be_bytes());
        v
    };
    tags.push((b"rTRC", curv()));
    tags.push((b"gTRC", curv()));
    tags.push((b"bTRC", curv()));
    let table_len = 4 + tags.len() * 12;
    let cursor = 128 + table_len;
    let mut data = Vec::new();
    let mut layout = Vec::with_capacity(tags.len());
    for (_, t) in &tags {
        while !(cursor + data.len()).is_multiple_of(4) {
            data.push(0);
        }
        layout.push((cursor + data.len(), t.len()));
        data.extend_from_slice(t);
    }
    while !(cursor + data.len()).is_multiple_of(4) {
        data.push(0);
    }
    let total = cursor + data.len();
    let mut h = [0u8; 128];
    h[0..4].copy_from_slice(&(total as u32).to_be_bytes());
    h[8..12].copy_from_slice(&0x02100000u32.to_be_bytes());
    h[12..16].copy_from_slice(b"mntr");
    h[16..20].copy_from_slice(b"RGB ");
    h[20..24].copy_from_slice(b"XYZ ");
    for (i, v) in [2024u16, 1, 1, 0, 0, 0].iter().enumerate() {
        h[24 + i * 2..26 + i * 2].copy_from_slice(&v.to_be_bytes());
    }
    h[36..40].copy_from_slice(b"acsp");
    let s15 = |v: f64| ((v * 65536.0).round() as i32) as u32;
    h[68..72].copy_from_slice(&s15(0.9642).to_be_bytes());
    h[72..76].copy_from_slice(&s15(1.0).to_be_bytes());
    h[76..80].copy_from_slice(&s15(0.8249).to_be_bytes());
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&h);
    out.extend_from_slice(&(tags.len() as u32).to_be_bytes());
    for ((sig, _), (off, size)) in tags.iter().zip(layout.iter()) {
        out.extend_from_slice(*sig);
        out.extend_from_slice(&(*off as u32).to_be_bytes());
        out.extend_from_slice(&(*size as u32).to_be_bytes());
    }
    out.extend_from_slice(&data);
    out
}

fn pdfa_xmp_packet() -> String {
    format!(
        "<?xpacket begin=\"{}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\">\n <rdf:Description rdf:about=\"\">\n  <pdfaid:part>2</pdfaid:part>\n  <pdfaid:conformance>B</pdfaid:conformance>\n </rdf:Description>\n</rdf:RDF>\n<?xpacket end=\"w\"?>",
        '\u{feff}'
    )
}

pub fn prepare_pdfa_2b(d: &EditDoc) -> Result<(EditDoc, Vec<String>)> {
    let pre = preflight(d);
    let mut out = d.clone();
    super::forms::strip_scripts(&mut out)?;
    let mut warnings = Vec::new();
    if pre.scripts_count > 0 {
        warnings.push(format!("removed {} script(s)", pre.scripts_count));
    }
    let (root, mut cat) = catalog_of(&out)?;
    let entries = names_child(&out, &cat, b"EmbeddedFiles");
    if !entries.is_empty() {
        put_names_child(&mut out, &mut cat, b"EmbeddedFiles", Vec::new());
        warnings.push(format!("removed {} attachment(s)", entries.len()));
    }
    let has_oi = out
        .dget(&cat, b"OutputIntents")
        .and_then(|o| o.as_array().map(|a| !a.is_empty()))
        .unwrap_or(false);
    if !has_oi {
        let mut sd = Dict::new();
        sd.set("N", Obj::Int(3));
        let icc = out.add(Obj::Stream(Box::new(StreamObj {
            dict: sd,
            data: Data::Bytes(srgb_icc_profile().into()),
        })));
        let mut oi = Dict::new();
        oi.set("Type", Obj::name(b"OutputIntent"));
        oi.set("S", Obj::name(b"GTS_PDFA1"));
        oi.set(
            "OutputConditionIdentifier",
            Obj::Str(b"sRGB IEC61966-2.1".to_vec()),
        );
        oi.set("Info", Obj::Str(b"sRGB IEC61966-2.1".to_vec()));
        oi.set("RegistryName", Obj::Str(b"http://www.color.org".to_vec()));
        oi.set("DestOutputProfile", Obj::Ref(icc));
        let oi_ref = out.add(Obj::Dict(oi));
        cat.set("OutputIntents", Obj::Array(vec![Obj::Ref(oi_ref)]));
    }
    let mut md = Dict::new();
    md.set("Type", Obj::name(b"Metadata"));
    md.set("Subtype", Obj::name(b"XML"));
    let xmp = pdfa_xmp_packet();
    let xref = out.add(Obj::Stream(Box::new(StreamObj {
        dict: md,
        data: Data::Bytes(xmp.into_bytes().into()),
    })));
    cat.set("Metadata", Obj::Ref(xref));
    out.set(root, Obj::Dict(cat));
    let after = preflight(&out);
    if after.encrypted {
        warnings.push("the document is encrypted; the saved copy is not encrypted".into());
    }
    if after.signed {
        warnings
            .push("the document is signed; rewriting the file invalidates its signatures".into());
    }
    for name in &after.unembedded_fonts {
        warnings.push(format!("font {name} is not embedded"));
    }
    Ok((out, warnings))
}

pub fn save_pdfa_2b_bytes(d: &EditDoc) -> Result<(Vec<u8>, Vec<String>)> {
    let (doc, warnings) = prepare_pdfa_2b(d)?;
    let bytes = doc.to_bytes(&SaveOptions {
        mode: SaveMode::Rewrite,
        encrypt: None,
        pdfa: true,
        ..Default::default()
    })?;
    Ok((bytes, warnings))
}
