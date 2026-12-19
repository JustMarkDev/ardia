//! Structured watermark discovery and surgical removal.
//!
//! Watermarks are found in the five places PDF writers put them: watermark and stamp
//! annotations, marked-content artifacts, optional content groups, stamp annotations and
//! repeated faint or rotated form XObjects. Removal changes only the matched structures and
//! rewrites the page's content stream as a clean Flate stream.

use super::content::{Operation, encode, parse_complete};
use super::EditDoc;
use crate::pdf::{Data, Dict, Obj, Ref, StreamObj};
use crate::util::{decode_text, decode_text_raw, invalid};
use kurbo::Affine;
use reader_core::{Error, Result};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, schemars::JsonSchema)]
pub enum WatermarkKind {
    Annotation,
    MarkedContent,
    Layer,
    StampAnnotation,
    RepeatedArtwork,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, schemars::JsonSchema)]
pub struct WatermarkItem {
    pub id: String,
    pub kind: WatermarkKind,
    pub label: String,
    pub pages: Vec<usize>,
    pub occurrences: usize,
    pub default_checked: bool,
}

struct Acc {
    kind: WatermarkKind,
    label: String,
    pages: BTreeSet<usize>,
    occurrences: usize,
    default_checked: bool,
}

struct MarkedSpan {
    start: usize,
    end: usize,
    artifact: Option<String>,
    ocg: Option<Ref>,
}

enum MarkKind {
    Artifact,
    Layer(Ref),
}

struct OpenMark {
    start: usize,
    kind: Option<MarkKind>,
}

#[derive(Clone)]
struct FormInfo {
    faint: bool,
    rotated: bool,
    label: String,
}

fn kind_rank(kind: WatermarkKind) -> u8 {
    match kind {
        WatermarkKind::Annotation => 0,
        WatermarkKind::MarkedContent => 1,
        WatermarkKind::Layer => 2,
        WatermarkKind::StampAnnotation => 3,
        WatermarkKind::RepeatedArtwork => 4,
    }
}

fn ensure_item(items: &mut BTreeMap<(u8, String), Acc>, kind: WatermarkKind, id: String, label: String, default_checked: bool) -> &mut Acc {
    let key = (kind_rank(kind), id);
    items.entry(key).or_insert_with(|| Acc { kind, label, pages: BTreeSet::new(), occurrences: 0, default_checked })
}

fn record(items: &mut BTreeMap<(u8, String), Acc>, kind: WatermarkKind, id: String, label: String, page: usize, count: usize, default_checked: bool) {
    let acc = ensure_item(items, kind, id, label, default_checked);
    acc.pages.insert(page);
    acc.occurrences += count;
}

fn record_id(items: &mut BTreeMap<(u8, String), Acc>, kind: WatermarkKind, id: &str, page: usize, count: usize) {
    if let Some(acc) = items.get_mut(&(kind_rank(kind), id.to_string())) {
        acc.pages.insert(page);
        acc.occurrences += count;
    }
}

fn xobj_id(r: Ref) -> String {
    format!("xobj:{}_{}_{}", r.src, r.num, r.gn)
}

fn clean_text(s: &str) -> String {
    let mut out = String::new();
    for part in s.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(part);
    }
    out
}

fn block_text(ops: &[Operation]) -> String {
    let mut pieces: Vec<String> = Vec::new();
    for op in ops {
        match op.operator.as_str() {
            "Tj" | "'" | "\"" => {
                if let Some(Obj::Str(s)) = op.operands.last() {
                    pieces.push(decode_text_raw(s));
                }
            }
            "TJ" => {
                if let Some(Obj::Array(a)) = op.operands.first() {
                    let mut t = String::new();
                    for x in a {
                        if let Obj::Str(s) = x {
                            t.push_str(&decode_text_raw(s));
                        }
                    }
                    pieces.push(t);
                }
            }
            _ => {}
        }
    }
    clean_text(&pieces.join(" "))
}

fn text_value(d: &EditDoc, dict: &Dict, key: &[u8]) -> Option<String> {
    match d.dget(dict, key) {
        Some(Obj::Str(s)) => {
            let t = decode_text(&s);
            (!t.is_empty()).then_some(t)
        }
        Some(Obj::Name(n)) => {
            let t = String::from_utf8_lossy(&n).trim().to_string();
            (!t.is_empty()).then_some(t)
        }
        _ => None,
    }
}

fn annot_dict(d: &EditDoc, entry: &Obj) -> Option<Dict> {
    match entry {
        Obj::Ref(r) => d.get_dict(*r),
        Obj::Dict(x) => Some(x.clone()),
        _ => None,
    }
}

fn annot_label(d: &EditDoc, a: &Dict, kind: WatermarkKind) -> String {
    if let Some(t) = text_value(d, a, b"Contents") {
        return t;
    }
    match kind {
        WatermarkKind::Annotation => text_value(d, a, b"Name")
            .or_else(|| text_value(d, a, b"NM"))
            .or_else(|| text_value(d, a, b"T"))
            .unwrap_or_else(|| "Watermark".to_string()),
        WatermarkKind::StampAnnotation => text_value(d, a, b"Name")
            .or_else(|| text_value(d, a, b"Subj"))
            .or_else(|| text_value(d, a, b"NM"))
            .or_else(|| text_value(d, a, b"T"))
            .unwrap_or_else(|| "Stamp".to_string()),
        _ => String::new(),
    }
}

fn page_resources(d: &EditDoc, pid: Ref) -> Dict {
    d.inherited(pid, b"Resources").map(|o| d.resolve(&o)).and_then(|o| o.as_dict().cloned()).unwrap_or_default()
}

fn resource_dict(d: &EditDoc, res: &Dict, key: &[u8]) -> Dict {
    d.dget(res, key).and_then(|o| o.as_dict().cloned()).unwrap_or_default()
}

fn page_ops(d: &EditDoc, pid: Ref) -> Option<(Vec<Operation>, bool)> {
    let pd = d.get_dict(pid)?;
    let parts: Vec<Obj> = match pd.get(b"Contents").map(|c| d.resolve(c)) {
        Some(Obj::Array(a)) => a,
        Some(s @ Obj::Stream(_)) => vec![s],
        _ => vec![],
    };
    let mut content = Vec::new();
    for part in parts {
        if let Obj::Stream(s) = d.resolve(&part) {
            content.extend(d.stream_decoded(&s)?);
            content.push(b'\n');
        }
    }
    let (ops, complete) = parse_complete(&content);
    Some((ops, complete))
}

fn ocg_name(d: &EditDoc, g: &Dict) -> String {
    text_value(d, g, b"Name").unwrap_or_default()
}

fn ocg_usage_watermark(d: &EditDoc, g: &Dict) -> bool {
    d.dget(g, b"Usage")
        .and_then(|o| o.as_dict().cloned())
        .and_then(|u| d.dget(&u, b"Print"))
        .and_then(|o| o.as_dict().cloned())
        .and_then(|p| d.dget(&p, b"Subtype"))
        .and_then(|o| match o {
            Obj::Name(n) => Some(n.as_slice().eq_ignore_ascii_case(b"Watermark")),
            _ => None,
        })
        .unwrap_or(false)
}

fn is_watermark_ocg(d: &EditDoc, g: &Dict, name: &str) -> bool {
    name.to_lowercase().contains("watermark") || ocg_usage_watermark(d, g)
}

fn catalog_ocgs(d: &EditDoc) -> Vec<(Ref, Dict)> {
    let Some(cat) = d.catalog() else { return Vec::new() };
    let Some(ocp) = d.dget(&cat, b"OCProperties").and_then(|o| o.as_dict().cloned()) else { return Vec::new() };
    let Some(arr) = d.dget(&ocp, b"OCGs").and_then(|o| o.as_array().cloned()) else { return Vec::new() };
    arr.iter()
        .filter_map(|o| {
            let r = o.as_ref()?;
            let g = d.get_dict(r)?;
            Some((r, g))
        })
        .collect()
}

fn ocg_ref_matches_names(d: &EditDoc, r: Ref, names: &HashSet<String>) -> bool {
    if names.is_empty() {
        return false;
    }
    let Some(g) = d.get_dict(r) else { return false };
    names.contains(&ocg_name(d, &g))
}

fn oc_block_ref(props: &Dict, operand: Option<&Obj>) -> Option<Ref> {
    let op = operand?;
    match op {
        Obj::Name(n) => props.get(n).and_then(Obj::as_ref),
        Obj::Ref(_) => op.as_ref(),
        _ => None,
    }
}

fn artifact_watermark(d: &EditDoc, props: &Dict, operand: Option<&Obj>) -> bool {
    let Some(op) = operand else { return false };
    let target = match op {
        Obj::Name(n) => match props.get(n) {
            Some(v) => v.clone(),
            None => return false,
        },
        Obj::Ref(_) | Obj::Dict(_) => op.clone(),
        _ => return false,
    };
    let resolved = d.resolve(&target);
    resolved.as_dict().and_then(|x| x.name(b"Subtype")).is_some_and(|n| n.eq_ignore_ascii_case(b"Watermark"))
}

fn collect_marked_spans(ops: &[Operation], d: &EditDoc, props: &Dict) -> Vec<MarkedSpan> {
    let mut stack: Vec<OpenMark> = Vec::new();
    let mut spans = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        match op.operator.as_str() {
            "BMC" => stack.push(OpenMark { start: i, kind: None }),
            "BDC" => {
                let tag = op.operands.first().and_then(|o| o.as_name());
                let prop = op.operands.get(1);
                let kind = if tag == Some(b"Artifact".as_slice()) && artifact_watermark(d, props, prop) {
                    Some(MarkKind::Artifact)
                } else if tag == Some(b"OC".as_slice()) {
                    oc_block_ref(props, prop).map(MarkKind::Layer)
                } else {
                    None
                };
                stack.push(OpenMark { start: i, kind });
            }
            "EMC" => {
                if let Some(open) = stack.pop() {
                    match open.kind {
                        Some(MarkKind::Artifact) => {
                            let label = block_text(&ops[open.start + 1..i]);
                            let label = if label.is_empty() { "Watermark".to_string() } else { label };
                            spans.push(MarkedSpan { start: open.start, end: i, artifact: Some(label), ocg: None });
                        }
                        Some(MarkKind::Layer(r)) => spans.push(MarkedSpan { start: open.start, end: i, artifact: None, ocg: Some(r) }),
                        None => {}
                    }
                }
            }
            _ => {}
        }
    }
    spans
}

fn ocg_id_for_ref(d: &EditDoc, r: Ref, ocg_qual: &mut HashMap<Ref, String>, items: &mut BTreeMap<(u8, String), Acc>) -> Option<String> {
    if let Some(id) = ocg_qual.get(&r) {
        return Some(id.clone());
    }
    let g = d.get_dict(r)?;
    let name = ocg_name(d, &g);
    if !is_watermark_ocg(d, &g, &name) {
        return None;
    }
    let id = format!("ocg:{name}");
    let label = if name.is_empty() { "Layer".to_string() } else { name };
    ensure_item(items, WatermarkKind::Layer, id.clone(), label, true);
    ocg_qual.insert(r, id.clone());
    Some(id)
}

fn annot_oc_id(d: &EditDoc, a: &Dict, ocg_qual: &mut HashMap<Ref, String>, items: &mut BTreeMap<(u8, String), Acc>) -> Option<String> {
    match a.get(b"OC") {
        Some(Obj::Ref(r)) => ocg_id_for_ref(d, *r, ocg_qual, items),
        Some(Obj::Dict(g)) => {
            let name = ocg_name(d, g);
            if !is_watermark_ocg(d, g, &name) {
                return None;
            }
            let id = format!("ocg:{name}");
            let label = if name.is_empty() { "Layer".to_string() } else { name };
            ensure_item(items, WatermarkKind::Layer, id.clone(), label, true);
            Some(id)
        }
        _ => None,
    }
}

fn affine(o: &[Obj]) -> Option<Affine> {
    let v: Vec<f64> = o.iter().filter_map(|x| x.as_f64()).collect();
    (v.len() == 6).then(|| Affine::new([v[0], v[1], v[2], v[3], v[4], v[5]]))
}

fn non_axis(m: &Affine) -> bool {
    let c = m.as_coeffs();
    c[1].abs() > 0.05 || c[2].abs() > 0.05
}

fn alpha_of(d: &EditDoc, g: &Dict, key: &[u8]) -> Option<f64> {
    d.dget(g, key).and_then(|o| o.as_f64())
}

fn form_label(d: &EditDoc, form: &StreamObj, r: Ref) -> String {
    text_value(d, &form.dict, b"Name")
        .or_else(|| text_value(d, &form.dict, b"T"))
        .unwrap_or_else(|| format!("Form XObject {} {} {}", r.src, r.num, r.gn))
}

fn form_qualities(d: &EditDoc, form: &StreamObj, parent_res: &Dict) -> (bool, bool) {
    let mut faint = false;
    let mut rotated = false;
    if let Some(m) = form.dict.get(b"Matrix").and_then(|o| o.as_array()).and_then(|a| affine(a))
        && non_axis(&m)
    {
        rotated = true;
    }
    let Some(content) = d.stream_decoded(form) else { return (faint, rotated) };
    let (ops, _) = parse_complete(&content);
    let res = d.dget(&form.dict, b"Resources").and_then(|o| o.as_dict().cloned()).unwrap_or_else(|| parent_res.clone());
    let states = resource_dict(d, &res, b"ExtGState");
    let mut ctm = Affine::IDENTITY;
    let mut stack: Vec<Affine> = Vec::new();
    for op in &ops {
        match op.operator.as_str() {
            "q" => stack.push(ctm),
            "Q" => {
                if let Some(m) = stack.pop() {
                    ctm = m;
                }
            }
            "cm" => {
                if let Some(c) = affine(&op.operands) {
                    ctm *= c;
                    if non_axis(&c) || non_axis(&ctm) {
                        rotated = true;
                    }
                }
            }
            "gs" => {
                if let Some(name) = op.operands.first().and_then(|o| o.as_name())
                    && let Some(g) = d.dget(&states, name).and_then(|o| o.as_dict().cloned())
                    && (alpha_of(d, &g, b"ca").is_some_and(|v| v <= 0.5)
                        || alpha_of(d, &g, b"CA").is_some_and(|v| v <= 0.5))
                {
                    faint = true;
                }
            }
            _ => {}
        }
    }
    (faint, rotated)
}

fn repeated_invocations(d: &EditDoc, ops: &[Operation], res: &Dict, cache: &mut HashMap<Ref, FormInfo>) -> Vec<(Ref, String)> {
    let xobjects = resource_dict(d, res, b"XObject");
    if xobjects.0.is_empty() {
        return Vec::new();
    }
    let states = resource_dict(d, res, b"ExtGState");
    let mut ctm = Affine::IDENTITY;
    let mut fill_alpha = 1.0;
    let mut stroke_alpha = 1.0;
    let mut stack: Vec<(Affine, f64, f64)> = Vec::new();
    let mut out = Vec::new();
    for op in ops {
        match op.operator.as_str() {
            "q" => stack.push((ctm, fill_alpha, stroke_alpha)),
            "Q" => {
                if let Some((m, f, s)) = stack.pop() {
                    ctm = m;
                    fill_alpha = f;
                    stroke_alpha = s;
                }
            }
            "cm" => {
                if let Some(c) = affine(&op.operands) {
                    ctm *= c;
                }
            }
            "gs" => {
                if let Some(name) = op.operands.first().and_then(|o| o.as_name())
                    && let Some(g) = d.dget(&states, name).and_then(|o| o.as_dict().cloned())
                {
                    if let Some(v) = alpha_of(d, &g, b"ca") {
                        fill_alpha = v;
                    }
                    if let Some(v) = alpha_of(d, &g, b"CA") {
                        stroke_alpha = v;
                    }
                }
            }
            "Do" => {
                let Some(name) = op.operands.first().and_then(|o| o.as_name()) else { continue };
                let Some(raw) = xobjects.get(name) else { continue };
                let Some(r) = raw.as_ref() else { continue };
                let Obj::Stream(st) = d.resolve(raw) else { continue };
                if st.dict.name(b"Subtype") != Some(b"Form") {
                    continue;
                }
                let info = if let Some(info) = cache.get(&r) {
                    info.clone()
                } else {
                    let (faint, rotated) = form_qualities(d, &st, res);
                    let info = FormInfo { faint, rotated, label: form_label(d, &st, r) };
                    cache.insert(r, info.clone());
                    info
                };
                let faint = info.faint || fill_alpha <= 0.5 || stroke_alpha <= 0.5;
                let rotated = info.rotated || non_axis(&ctm);
                if faint || rotated {
                    out.push((r, info.label));
                }
            }
            _ => {}
        }
    }
    out
}

pub fn scan_watermarks(d: &EditDoc, cancel: &reader_core::CancelToken) -> Result<Vec<WatermarkItem>> {
    if cancel.is_cancelled() {
        return Err(Error::cancelled());
    }
    let page_count = d.page_count();
    let mut items: BTreeMap<(u8, String), Acc> = BTreeMap::new();
    let mut ocg_qual: HashMap<Ref, String> = HashMap::new();
    for (r, g) in catalog_ocgs(d) {
        let name = ocg_name(d, &g);
        if is_watermark_ocg(d, &g, &name) {
            let id = format!("ocg:{name}");
            let label = if name.is_empty() { "Layer".to_string() } else { name };
            ensure_item(&mut items, WatermarkKind::Layer, id.clone(), label, true);
            ocg_qual.insert(r, id);
        }
    }
    let mut xacc: BTreeMap<String, (BTreeSet<usize>, usize, String)> = BTreeMap::new();
    let mut form_cache: HashMap<Ref, FormInfo> = HashMap::new();
    for page in 0..page_count {
        if cancel.is_cancelled() {
            return Err(Error::cancelled());
        }
        let pid = d.page(page)?;
        let pnum = page + 1;
        let (_, alist) = super::annots::annots_on(d, pid);
        for entry in &alist {
            let Some(a) = annot_dict(d, entry) else { continue };
            let Some(sub) = a.name(b"Subtype") else { continue };
            if sub == b"Watermark".as_slice() {
                let label = annot_label(d, &a, WatermarkKind::Annotation);
                let id = format!("annot-wm:{label}");
                record(&mut items, WatermarkKind::Annotation, id, label, pnum, 1, true);
            } else if sub == b"Stamp".as_slice() {
                let label = annot_label(d, &a, WatermarkKind::StampAnnotation);
                let id = format!("annot-stamp:{label}");
                record(&mut items, WatermarkKind::StampAnnotation, id, label, pnum, 1, false);
            }
            if let Some(id) = annot_oc_id(d, &a, &mut ocg_qual, &mut items) {
                record_id(&mut items, WatermarkKind::Layer, &id, pnum, 1);
            }
        }
        let res = page_resources(d, pid);
        let props = resource_dict(d, &res, b"Properties");
        let Some((ops, _)) = page_ops(d, pid) else { continue };
        let spans = collect_marked_spans(&ops, d, &props);
        for span in spans {
            if let Some(label) = span.artifact {
                let id = format!("marked:{label}");
                record(&mut items, WatermarkKind::MarkedContent, id, label, pnum, 1, true);
            }
            if let Some(r) = span.ocg
                && let Some(id) = ocg_id_for_ref(d, r, &mut ocg_qual, &mut items)
            {
                record_id(&mut items, WatermarkKind::Layer, &id, pnum, 1);
            }
        }
        if page_count >= 2 {
            for (r, label) in repeated_invocations(d, &ops, &res, &mut form_cache) {
                let id = xobj_id(r);
                let e = xacc.entry(id).or_insert_with(|| (BTreeSet::new(), 0, label));
                e.0.insert(pnum);
                e.1 += 1;
            }
        }
    }
    if page_count >= 2 {
        for (id, (pages, occurrences, label)) in xacc {
            if !pages.is_empty() && pages.len() * 2 >= page_count {
                let acc = ensure_item(&mut items, WatermarkKind::RepeatedArtwork, id, label, false);
                acc.pages = pages;
                acc.occurrences = occurrences;
            }
        }
    }
    Ok(items
        .into_iter()
        .map(|((_, id), a)| WatermarkItem {
            id,
            kind: a.kind,
            label: a.label,
            pages: a.pages.into_iter().collect(),
            occurrences: a.occurrences,
            default_checked: a.default_checked,
        })
        .collect())
}

fn rewrite_page_content(d: &mut EditDoc, pid: Ref, ops: &[Operation]) -> Result<()> {
    let data = encode(ops);
    let mut dict = Dict::new();
    dict.set("Filter", Obj::name(b"FlateDecode"));
    let stream = d.add(Obj::Stream(Box::new(StreamObj { dict, data: Data::Bytes(crate::pdf::write::deflate(&data, 6).into()) })));
    let mut pd = d.get_dict(pid).ok_or_else(|| invalid("page object missing"))?;
    pd.set("Contents", Obj::Ref(stream));
    d.set(pid, Obj::Dict(pd));
    Ok(())
}

fn remove_content_spans<F>(d: &mut EditDoc, mut pick: F) -> Result<usize>
where
    F: FnMut(&EditDoc, &Dict, &[MarkedSpan]) -> Vec<(usize, usize)>,
{
    let page_count = d.page_count();
    let mut total = 0usize;
    for page in 0..page_count {
        let pid = d.page(page)?;
        let Some((ops, complete)) = page_ops(d, pid) else { continue };
        if !complete {
            continue;
        }
        let res = page_resources(d, pid);
        let props = resource_dict(d, &res, b"Properties");
        let spans = collect_marked_spans(&ops, d, &props);
        let ranges = pick(&*d, &props, &spans);
        if ranges.is_empty() {
            continue;
        }
        let matched = ranges.len();
        let mut mask = vec![false; ops.len()];
        let mut any = false;
        for (s, e) in ranges {
            if s <= e && e < ops.len() {
                for slot in mask.iter_mut().take(e + 1).skip(s) {
                    if !*slot {
                        *slot = true;
                        any = true;
                    }
                }
            }
        }
        if !any {
            continue;
        }
        total += matched;
        let new_ops: Vec<Operation> = ops.iter().enumerate().filter(|(i, _)| !mask[*i]).map(|(_, o)| o.clone()).collect();
        rewrite_page_content(d, pid, &new_ops)?;
    }
    Ok(total)
}

fn remove_annotations_matching<F>(d: &mut EditDoc, mut matches: F) -> Result<usize>
where
    F: FnMut(&EditDoc, &Dict) -> bool,
{
    let page_count = d.page_count();
    let mut total = 0usize;
    for page in 0..page_count {
        let pid = d.page(page)?;
        let (holder, list) = super::annots::annots_on(d, pid);
        if list.is_empty() {
            continue;
        }
        let mut matched = vec![false; list.len()];
        let mut gone_refs: HashSet<Ref> = HashSet::new();
        let mut popup_refs: HashSet<Ref> = HashSet::new();
        let mut any = false;
        for (i, entry) in list.iter().enumerate() {
            let Some(ad) = annot_dict(d, entry) else { continue };
            if matches(&*d, &ad) {
                matched[i] = true;
                any = true;
                total += 1;
                if let Some(r) = entry.as_ref() {
                    gone_refs.insert(r);
                }
                if let Some(r) = ad.get(b"Popup").and_then(Obj::as_ref) {
                    popup_refs.insert(r);
                }
            }
        }
        if !any {
            continue;
        }
        let mut remove_flags = matched;
        for (i, entry) in list.iter().enumerate() {
            if remove_flags[i] {
                continue;
            }
            if entry.as_ref().is_some_and(|r| popup_refs.contains(&r)) {
                remove_flags[i] = true;
                continue;
            }
            if let Some(ad) = annot_dict(d, entry)
                && ad.name(b"Subtype") == Some(b"Popup")
                && ad.get(b"Parent").and_then(Obj::as_ref).is_some_and(|p| gone_refs.contains(&p))
            {
                remove_flags[i] = true;
            }
        }
        let new_list: Vec<Obj> = list.into_iter().enumerate().filter(|(i, _)| !remove_flags[*i]).map(|(_, o)| o).collect();
        super::annots::set_annots_on(d, pid, holder, new_list)?;
    }
    Ok(total)
}

fn is_paint(op: &Operation) -> bool {
    matches!(
        op.operator.as_str(),
        "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "sh" | "BI" | "Do" | "Tj" | "TJ" | "'" | "\""
    )
}

fn block_has_only_do(ops: &[Operation], qs: usize, qe: usize, do_idx: usize) -> bool {
    for (i, op) in ops.iter().enumerate().take(qe + 1).skip(qs) {
        if i != do_idx && is_paint(op) {
            return false;
        }
    }
    true
}

fn remove_repeated_artwork(d: &mut EditDoc, targets: &HashSet<String>) -> Result<usize> {
    let page_count = d.page_count();
    let mut total = 0usize;
    for page in 0..page_count {
        let pid = d.page(page)?;
        let Some((ops, complete)) = page_ops(d, pid) else { continue };
        if !complete {
            continue;
        }
        let res = page_resources(d, pid);
        let xobjects = resource_dict(d, &res, b"XObject");
        if xobjects.0.is_empty() {
            continue;
        }
        let mut do_matches = Vec::new();
        for (i, op) in ops.iter().enumerate() {
            if op.operator != "Do" {
                continue;
            }
            let Some(name) = op.operands.first().and_then(|o| o.as_name()) else { continue };
            let Some(raw) = xobjects.get(name) else { continue };
            let Some(r) = raw.as_ref() else { continue };
            if !targets.contains(&xobj_id(r)) {
                continue;
            }
            if let Obj::Stream(st) = d.resolve(raw)
                && st.dict.name(b"Subtype") == Some(b"Form")
            {
                do_matches.push(i);
            }
        }
        if do_matches.is_empty() {
            continue;
        }
        let len = ops.len();
        let mut enclosing: Vec<Option<usize>> = vec![None; len];
        let mut q_end: HashMap<usize, usize> = HashMap::new();
        let mut stack: Vec<usize> = Vec::new();
        for (i, op) in ops.iter().enumerate() {
            enclosing[i] = stack.last().copied();
            match op.operator.as_str() {
                "q" => stack.push(i),
                "Q" => {
                    if let Some(s) = stack.pop() {
                        q_end.insert(s, i);
                    }
                }
                _ => {}
            }
        }
        let mut mask = vec![false; len];
        let mut any = false;
        for idx in do_matches {
            let mut range = (idx, idx);
            if let Some(qs) = enclosing[idx]
                && let Some(&qe) = q_end.get(&qs)
                && qs < idx
                && idx < qe
                && block_has_only_do(&ops, qs, qe, idx)
            {
                range = (qs, qe);
            }
            for slot in mask.iter_mut().take(range.1 + 1).skip(range.0) {
                if !*slot {
                    *slot = true;
                    any = true;
                }
            }
            total += 1;
        }
        if !any {
            continue;
        }
        let new_ops: Vec<Operation> = ops.iter().enumerate().filter(|(i, _)| !mask[*i]).map(|(_, o)| o.clone()).collect();
        rewrite_page_content(d, pid, &new_ops)?;
    }
    Ok(total)
}

pub fn remove_watermarks(d: &mut EditDoc, ids: &[String]) -> Result<usize> {
    let mut annot_wm: HashSet<String> = HashSet::new();
    let mut annot_stamp: HashSet<String> = HashSet::new();
    let mut marked: HashSet<String> = HashSet::new();
    let mut layers: HashSet<String> = HashSet::new();
    let mut xobjs: HashSet<String> = HashSet::new();
    for id in ids {
        if let Some(x) = id.strip_prefix("annot-wm:") {
            annot_wm.insert(x.to_string());
        } else if let Some(x) = id.strip_prefix("annot-stamp:") {
            annot_stamp.insert(x.to_string());
        } else if let Some(x) = id.strip_prefix("marked:") {
            marked.insert(x.to_string());
        } else if let Some(x) = id.strip_prefix("ocg:") {
            layers.insert(x.to_string());
        } else if let Some(x) = id.strip_prefix("xobj:") {
            xobjs.insert(format!("xobj:{x}"));
        }
    }
    let mut removed = 0usize;
    if !annot_wm.is_empty() || !annot_stamp.is_empty() {
        let n = remove_annotations_matching(d, |d, a| match a.name(b"Subtype") {
            Some(s) if s == b"Watermark".as_slice() => annot_wm.contains(&annot_label(d, a, WatermarkKind::Annotation)),
            Some(s) if s == b"Stamp".as_slice() => annot_stamp.contains(&annot_label(d, a, WatermarkKind::StampAnnotation)),
            _ => false,
        })?;
        removed += n;
    }
    if !layers.is_empty() {
        let n = remove_content_spans(d, |d, _props, spans| {
            spans
                .iter()
                .filter(|s| s.ocg.is_some_and(|r| ocg_ref_matches_names(d, r, &layers)))
                .map(|s| (s.start, s.end))
                .collect()
        })?;
        removed += n;
        let n = remove_annotations_matching(d, |d, a| match a.get(b"OC") {
            Some(Obj::Ref(r)) => ocg_ref_matches_names(d, *r, &layers),
            Some(Obj::Dict(g)) => layers.contains(&ocg_name(d, g)),
            _ => false,
        })?;
        removed += n;
    }
    if !marked.is_empty() {
        let n = remove_content_spans(d, |_d, _props, spans| {
            spans
                .iter()
                .filter(|s| s.artifact.as_ref().is_some_and(|l| marked.contains(l)))
                .map(|s| (s.start, s.end))
                .collect()
        })?;
        removed += n;
    }
    if !xobjs.is_empty() {
        removed += remove_repeated_artwork(d, &xobjs)?;
    }
    Ok(removed)
}
