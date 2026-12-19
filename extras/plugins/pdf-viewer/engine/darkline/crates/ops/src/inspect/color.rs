//! Colour spaces, images' colour and annotation types in a document.

use super::{Inspector, name, text};
use crate::util::decode_text;
use hayro_interpret::hayro_syntax::content::ops::TypedInstruction;
use hayro_interpret::hayro_syntax::object::{Array, Dict, MaybeRef, Name, Object, ObjectIdentifier, Stream};
use hayro_interpret::hayro_syntax::page::{Page, Resources};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashSet};

#[derive(Clone, Debug, Default, Serialize, schemars::JsonSchema)]
pub struct ColorSpaceEntry {
    pub family: String,
    pub detail: Option<String>,
    pub pages: Vec<usize>,
    pub image_count: usize,
    pub used_for_text_or_vector: bool,
}

#[derive(Clone, Debug, Default, Serialize, schemars::JsonSchema)]
pub struct ColorInventory {
    pub entries: Vec<ColorSpaceEntry>,
    pub output_intent: Option<String>,
    pub has_non_gray: bool,
    pub per_page_summary: Vec<Vec<String>>,
    pub total_images: usize,
    pub non_gray_images: usize,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct AnnotTypeCount {
    pub subtype: String,
    pub count: usize,
    pub pages: Vec<usize>,
}

#[derive(Clone, Debug)]
struct ParsedCs {
    family: String,
    detail: Option<String>,
    gray: bool,
}

#[derive(Default)]
struct Leaf {
    pages: BTreeSet<usize>,
    image_count: usize,
    used_for_text_or_vector: bool,
}

impl Inspector {
    pub fn color_inventory(&self, cancel: &reader_core::CancelToken) -> reader_core::Result<Option<ColorInventory>> {
        if cancel.is_cancelled() {
            return Ok(None);
        }
        let mut walker = ColorWalker::new(self);
        for i in 0..self.page_count() {
            if cancel.is_cancelled() {
                return Ok(None);
            }
            self.relax(i);
            if !walker.walk_page(i, cancel) {
                return Ok(None);
            }
        }
        let output_intent = walker.output_intent();
        Ok(Some(walker.finish(output_intent)))
    }

    pub fn annotation_counts(&self) -> Vec<AnnotTypeCount> {
        let mut counts: BTreeMap<String, (usize, BTreeSet<usize>)> = BTreeMap::new();
        for i in 0..self.page_count() {
            self.relax(i);
            let Some(p) = self.pdf.pages().get(i) else { continue };
            let Some(annots) = p.raw().get::<Array<'_>>(b"Annots") else { continue };
            for d in annots.iter::<Dict<'_>>() {
                let subtype = name(&d, b"Subtype").unwrap_or_else(|| "Unknown".into());
                if subtype == "Popup" {
                    continue;
                }
                let entry = counts.entry(subtype).or_insert_with(|| (0, BTreeSet::new()));
                entry.0 += 1;
                entry.1.insert(i + 1);
            }
        }
        let mut out: Vec<AnnotTypeCount> = counts
            .into_iter()
            .map(|(subtype, (count, pages))| AnnotTypeCount { subtype, count, pages: pages.into_iter().collect() })
            .collect();
        out.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.subtype.cmp(&b.subtype)));
        out
    }
}

struct ColorWalker<'a> {
    insp: &'a Inspector,
    entries: BTreeMap<(String, Option<String>), Leaf>,
    page_families: Vec<BTreeSet<String>>,
    image_objs: HashSet<ObjectIdentifier>,
    total_images: usize,
    non_gray_images: usize,
}

impl<'a> ColorWalker<'a> {
    fn new(insp: &'a Inspector) -> Self {
        Self {
            insp,
            entries: BTreeMap::new(),
            page_families: vec![BTreeSet::new(); insp.page_count()],
            image_objs: HashSet::new(),
            total_images: 0,
            non_gray_images: 0,
        }
    }

    fn catalog(&self) -> Option<Dict<'a>> {
        self.insp.catalog()
    }

    fn get(&self, raw: MaybeRef<Object<'a>>) -> Option<Object<'a>> {
        let insp = self.insp;
        insp.get(raw)
    }

    fn page(&self, i: usize) -> Option<&'a Page<'a>> {
        let insp = self.insp;
        insp.pdf.pages().get(i)
    }

    fn record(&mut self, page_idx: usize, cs: &ParsedCs, used_for_text_or_vector: bool) {
        if let Some(families) = self.page_families.get_mut(page_idx) {
            families.insert(cs.family.clone());
        }
        let leaf = self.entries.entry((cs.family.clone(), cs.detail.clone())).or_default();
        leaf.pages.insert(page_idx + 1);
        leaf.used_for_text_or_vector |= used_for_text_or_vector;
    }

    fn record_device(&mut self, page_idx: usize, family: &str, gray: bool) {
        let cs = ParsedCs { family: family.to_string(), detail: None, gray };
        self.record(page_idx, &cs, true);
    }

    fn record_resource_cs(&mut self, res: &Resources<'a>, page_idx: usize, cs_name: &Name<'_>) {
        if let Some(obj) = res.get_color_space(cs_name) {
            if let Some(cs) = self.parse_cs(obj, 0) {
                self.record(page_idx, &cs, true);
            }
        } else if let Some(cs) = parse_cs_name(cs_name.as_str()) {
            self.record(page_idx, &cs, true);
        }
    }

    fn walk_page(&mut self, i: usize, cancel: &reader_core::CancelToken) -> bool {
        let Some(page) = self.page(i) else { return true };
        let insp = self.insp;
        let mut seen_forms = HashSet::new();
        self.walk_resources(page.resources(), i, 0, &mut seen_forms);

        let mut images = Vec::new();
        insp.walk_page(i, &mut |r| {
            if let super::resources::Res::Image(id) = r {
                images.push(id);
            }
        });
        for id in images {
            let Some(stream) = insp.pdf.xref().get::<Stream<'a>>(id) else { continue };
            let first = self.image_objs.insert(id);
            if first {
                self.total_images += 1;
            }
            let cs = stream
                .dict()
                .get_raw::<Object<'a>>(b"ColorSpace")
                .and_then(|raw| self.get(raw))
                .and_then(|obj| self.parse_cs(obj, 0));
            if let Some(cs) = cs {
                self.record(i, &cs, false);
                if first {
                    let leaf = self.entries.entry((cs.family.clone(), cs.detail.clone())).or_default();
                    leaf.image_count += 1;
                    if !cs.gray {
                        self.non_gray_images += 1;
                    }
                }
            }
        }
        self.walk_ops(page, i, cancel)
    }

    fn walk_resources(&mut self, res: &Resources<'a>, page_idx: usize, depth: usize, seen_forms: &mut HashSet<ObjectIdentifier>) {
        if depth > 16 {
            return;
        }
        let spaces: Vec<MaybeRef<Object<'a>>> = res.color_spaces.entries().map(|(_, v)| v).collect();
        for raw in spaces {
            if let Some(obj) = self.get(raw)
                && let Some(cs) = self.parse_cs(obj, 0)
            {
                self.record(page_idx, &cs, true);
            }
        }
        let xobjects: Vec<MaybeRef<Object<'a>>> = res.x_objects.entries().map(|(_, v)| v).collect();
        for raw in xobjects {
            let Some(Object::Stream(stream)) = self.get(raw) else { continue };
            if name(stream.dict(), b"Subtype").as_deref() != Some("Form") {
                continue;
            }
            let id = stream.obj_id();
            if id.obj_number != 0 && !seen_forms.insert(id) {
                continue;
            }
            if let Some(r) = stream.dict().get::<Dict<'a>>(b"Resources") {
                let inner = Resources::new(r);
                self.walk_resources(&inner, page_idx, depth + 1, seen_forms);
            }
        }
    }

    fn walk_ops(&mut self, page: &'a Page<'a>, page_idx: usize, cancel: &reader_core::CancelToken) -> bool {
        let mut ops = page.typed_operations();
        let mut n = 0usize;
        while let Some(op) = ops.next() {
            if n & 0x3ff == 0 && cancel.is_cancelled() {
                return false;
            }
            n += 1;
            match op {
                TypedInstruction::StrokeColorDeviceRgb(_) | TypedInstruction::NonStrokeColorDeviceRgb(_) => {
                    self.record_device(page_idx, "RGB", false);
                }
                TypedInstruction::StrokeColorCmyk(_) | TypedInstruction::NonStrokeColorCmyk(_) => {
                    self.record_device(page_idx, "CMYK", false);
                }
                TypedInstruction::StrokeColorDeviceGray(_) | TypedInstruction::NonStrokeColorDeviceGray(_) => {
                    self.record_device(page_idx, "Greyscale", true);
                }
                TypedInstruction::ColorSpaceNonStroke(cs) => {
                    self.record_resource_cs(page.resources(), page_idx, cs.0);
                }
                TypedInstruction::ColorSpaceStroke(cs) => {
                    self.record_resource_cs(page.resources(), page_idx, cs.0);
                }
                _ => {}
            }
        }
        true
    }

    fn parse_cs(&self, obj: Object<'a>, depth: usize) -> Option<ParsedCs> {
        if depth > 8 {
            return None;
        }
        match obj {
            Object::Name(n) => parse_cs_name(n.as_str()),
            Object::Stream(s) => self.parse_icc_stream(&s, depth),
            Object::Array(a) => {
                let mut it = a.raw_iter();
                let head = match it.next().and_then(|m| self.get(m)) {
                    Some(Object::Name(n)) => n.as_str().to_string(),
                    _ => return None,
                };
                match head.as_str() {
                    "ICCBased" => match it.next().and_then(|m| self.get(m)) {
                        Some(Object::Stream(s)) => self.parse_icc_stream(&s, depth),
                        _ => None,
                    },
                    "Separation" => {
                        let ink = match it.next().and_then(|m| self.get(m)) {
                            Some(Object::Name(n)) => Some(String::from_utf8_lossy(&n).into_owned()),
                            Some(Object::String(s)) => Some(decode_text(&s)),
                            _ => None,
                        }
                        .filter(|s| !s.is_empty());
                        Some(ParsedCs { family: "Spot".into(), detail: ink, gray: false })
                    }
                    "DeviceN" => Some(ParsedCs { family: "DeviceN".into(), detail: None, gray: false }),
                    "Indexed" | "I" => {
                        let gray = it
                            .next()
                            .and_then(|m| self.get(m))
                            .and_then(|o| self.parse_cs(o, depth + 1))
                            .is_some_and(|base| base.gray);
                        Some(ParsedCs { family: "Indexed".into(), detail: None, gray })
                    }
                    other => parse_cs_name(other),
                }
            }
            _ => None,
        }
    }

    fn parse_icc_stream(&self, s: &Stream<'a>, depth: usize) -> Option<ParsedCs> {
        let data = s.decoded().ok();
        let bytes = data.as_deref();
        let detail = bytes.and_then(icc_profile_name).filter(|s| !s.is_empty());
        let n = s.dict().get::<i32>(b"N");
        let from_n = match n {
            Some(1) => Some(("Greyscale", true)),
            Some(3) => Some(("RGB", false)),
            Some(4) => Some(("CMYK", false)),
            _ => None,
        };
        let space = from_n
            .or_else(|| bytes.and_then(icc_header_space))
            .map(|(f, g)| (f.to_string(), g));
        let (family, gray) = match space {
            Some(space) => space,
            None => {
                let alt = s
                    .dict()
                    .get_raw::<Object<'a>>(b"Alternate")
                    .and_then(|raw| self.get(raw))
                    .and_then(|o| self.parse_cs(o, depth + 1))?;
                (alt.family, alt.gray)
            }
        };
        Some(ParsedCs { family, detail, gray })
    }

    fn output_intent(&self) -> Option<String> {
        let cat = self.catalog()?;
        let intents = cat.get::<Array<'a>>(b"OutputIntents")?;
        for raw in intents.raw_iter() {
            let Some(Object::Dict(d)) = self.get(raw) else { continue };
            if let Some(s) = text(&d, b"OutputConditionIdentifier").filter(|s| !s.trim().is_empty()) {
                return Some(s);
            }
            if let Some(s) = text(&d, b"Info").filter(|s| !s.trim().is_empty()) {
                return Some(s);
            }
            if let Some(raw_profile) = d.get_raw::<Object<'a>>(b"DestOutputProfile")
                && let Some(Object::Stream(profile)) = self.get(raw_profile)
                && let Some(s) = profile.decoded().ok().and_then(|data| icc_profile_name(data.as_ref())).filter(|s| !s.is_empty())
            {
                return Some(s);
            }
            if let Some(s) = text(&d, b"OutputCondition").filter(|s| !s.trim().is_empty()) {
                return Some(s);
            }
            if let Some(s) = text(&d, b"RegistryName").filter(|s| !s.trim().is_empty()) {
                return Some(s);
            }
            if let Some(s) = name(&d, b"S").filter(|s| !s.trim().is_empty()) {
                return Some(s);
            }
        }
        None
    }

    fn finish(self, output_intent: Option<String>) -> ColorInventory {
        let entries: Vec<ColorSpaceEntry> = self
            .entries
            .into_iter()
            .map(|((family, detail), leaf)| ColorSpaceEntry {
                family,
                detail,
                pages: leaf.pages.into_iter().collect(),
                image_count: leaf.image_count,
                used_for_text_or_vector: leaf.used_for_text_or_vector,
            })
            .collect();
        let has_non_gray = entries.iter().any(|e| e.family != "Greyscale");
        let per_page_summary = self.page_families.into_iter().map(|set| set.into_iter().collect()).collect();
        ColorInventory {
            entries,
            output_intent,
            has_non_gray,
            per_page_summary,
            total_images: self.total_images,
            non_gray_images: self.non_gray_images,
        }
    }
}

fn parse_cs_name(s: &str) -> Option<ParsedCs> {
    match s {
        "DeviceRGB" | "RGB" | "CalRGB" => Some(ParsedCs { family: "RGB".into(), detail: None, gray: false }),
        "DeviceCMYK" | "CMYK" | "CalCMYK" => Some(ParsedCs { family: "CMYK".into(), detail: None, gray: false }),
        "DeviceGray" | "G" | "CalGray" => Some(ParsedCs { family: "Greyscale".into(), detail: None, gray: true }),
        "Lab" => Some(ParsedCs { family: "Lab".into(), detail: None, gray: false }),
        _ => None,
    }
}

fn be_u32(data: &[u8], off: usize) -> Option<u32> {
    let end = off.checked_add(4)?;
    let b = data.get(off..end)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn icc_header_space(data: &[u8]) -> Option<(&'static str, bool)> {
    if data.len() < 128 {
        return None;
    }
    match &data[16..20] {
        b"RGB " => Some(("RGB", false)),
        b"CMYK" => Some(("CMYK", false)),
        b"GRAY" => Some(("Greyscale", true)),
        _ => None,
    }
}

fn icc_profile_name(data: &[u8]) -> Option<String> {
    if data.len() < 132 {
        return None;
    }
    let count = be_u32(data, 128)? as usize;
    if count == 0 || count > 4096 {
        return None;
    }
    for i in 0..count {
        let base = 132usize.checked_add(i.checked_mul(12)?)?;
        let Some(end) = base.checked_add(12) else { break };
        if end > data.len() {
            break;
        }
        if &data[base..base + 4] != b"desc" {
            continue;
        }
        let Some(off) = be_u32(data, base + 4).map(|v| v as usize) else { continue };
        let Some(size) = be_u32(data, base + 8).map(|v| v as usize) else { continue };
        if size < 12 || off >= data.len() {
            continue;
        }
        let Some(tag_end) = off.checked_add(size) else { continue };
        let tag = &data[off..tag_end.min(data.len())];
        if let Some(s) = parse_desc_tag(tag)
            && !s.is_empty()
        {
            return Some(s);
        }
    }
    None
}

fn parse_desc_tag(tag: &[u8]) -> Option<String> {
    if tag.len() < 12 {
        return None;
    }
    match &tag[0..4] {
        b"desc" => {
            let count = be_u32(tag, 8)? as usize;
            let start = 12usize;
            let end = start.checked_add(count)?.min(tag.len());
            if start >= end {
                return None;
            }
            let bytes = &tag[start..end];
            let nul = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
            let s = String::from_utf8_lossy(&bytes[..nul]).trim().to_string();
            (!s.is_empty()).then_some(s)
        }
        b"mluc" => {
            let records = be_u32(tag, 8)? as usize;
            let record_size = be_u32(tag, 12)? as usize;
            if record_size < 12 {
                return None;
            }
            let mut fallback = None;
            for i in 0..records.min(64) {
                let Some(rb) = 16usize.checked_add(i.checked_mul(record_size)?) else { break };
                let Some(rb_end) = rb.checked_add(12) else { break };
                if rb_end > tag.len() {
                    break;
                }
                let Some(len) = be_u32(tag, rb + 4).map(|v| v as usize) else { continue };
                let Some(off) = be_u32(tag, rb + 8).map(|v| v as usize) else { continue };
                let Some(end) = off.checked_add(len) else { continue };
                if end > tag.len() {
                    continue;
                }
                let s = decode_utf16be(&tag[off..end]);
                if s.is_empty() {
                    continue;
                }
                if &tag[rb..rb + 2] == b"en" {
                    return Some(s);
                }
                if fallback.is_none() {
                    fallback = Some(s);
                }
            }
            fallback
        }
        _ => None,
    }
}

fn decode_utf16be(raw: &[u8]) -> String {
    let units: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).filter(|&u| u != 0).collect();
    let s: String = char::decode_utf16(units).map(|r| r.unwrap_or('\u{FFFD}')).collect();
    s.trim().to_string()
}
