//! Size breakdown by category, with shared objects counted once.

use super::{Inspector, name};
use hayro_interpret::hayro_syntax::object::{Array, Dict, MaybeRef, Object, ObjectIdentifier, Stream};
use hayro_interpret::hayro_syntax::page::{Page, Resources};
use serde::Serialize;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, schemars::JsonSchema)]
pub enum SizeCategory {
    Images = 0,
    Fonts = 1,
    ContentStreams = 2,
    Metadata = 3,
    Attachments = 4,
    AnnotationsForms = 5,
    Structure = 6,
}

impl SizeCategory {
    pub const ALL: [SizeCategory; 7] = [
        Self::Images,
        Self::Fonts,
        Self::ContentStreams,
        Self::Metadata,
        Self::Attachments,
        Self::AnnotationsForms,
        Self::Structure,
    ];
}

#[derive(Clone, Debug, Default, Serialize, schemars::JsonSchema)]
pub struct SizeBreakdown {
    pub total_bytes: u64,
    pub by_category: [u64; 7],
    pub superseded_bytes: u64,
    pub incremental_updates: usize,
}

impl SizeBreakdown {
    /// Percentage share per category, rounded with largest remainders so they sum to 100.
    pub fn shares_percent(&self) -> [u8; 7] {
        let total: u128 = self.by_category.iter().map(|&v| v as u128).sum();
        if self.total_bytes == 0 || total == 0 {
            return [0; 7];
        }
        let mut shares = [0u8; 7];
        let mut remainders = [0u128; 7];
        let mut used = 0u16;
        for (i, &value) in self.by_category.iter().enumerate() {
            let scaled = value as u128 * 100;
            shares[i] = (scaled / total) as u8;
            remainders[i] = scaled % total;
            used += u16::from(shares[i]);
        }
        let mut order = [0usize; 7];
        for (i, slot) in order.iter_mut().enumerate() {
            *slot = i;
        }
        order.sort_by(|&a, &b| remainders[b].cmp(&remainders[a]).then_with(|| a.cmp(&b)));
        let mut left = 100u16.saturating_sub(used) as usize;
        for &i in &order {
            if left == 0 {
                break;
            }
            shares[i] = shares[i].saturating_add(1);
            left -= 1;
        }
        shares
    }
}

impl Inspector {
    pub fn size_breakdown(&self, cancel: &reader_core::CancelToken) -> reader_core::Result<Option<SizeBreakdown>> {
        let total_bytes = self.bytes.as_ref().as_ref().len() as u64;
        let incremental_updates = self.summary().incremental_updates;
        let mut walker = SizeWalker::new(self);
        walker.walk_catalog();
        for i in 0..self.page_count() {
            if cancel.is_cancelled() {
                return Ok(None);
            }
            self.relax(i);
            walker.walk_page(i);
        }
        let mut by_category = [0u64; 7];
        let mut remaining = total_bytes;
        for (src, dst) in walker
            .bytes
            .iter()
            .zip(by_category.iter_mut())
            .take(SizeCategory::Structure as usize)
        {
            let take = (*src).min(remaining);
            *dst = take;
            remaining -= take;
        }
        by_category[SizeCategory::Structure as usize] = remaining;
        let superseded_bytes = if incremental_updates > 0 {
            let data = self.bytes.as_ref().as_ref();
            let decode = |n: u32, g: u16| {
                self.pdf
                    .xref()
                    .get::<Stream<'_>>(ObjectIdentifier::new(n, g as i32))
                    .and_then(|s| s.decoded().ok().map(|d| d.into_owned()))
            };
            let sections = crate::pdf::parse::chain(data, &decode);
            crate::pdf::parse::dead_bytes(data, &sections).0.min(total_bytes)
        } else {
            0
        };
        Ok(Some(SizeBreakdown { total_bytes, by_category, superseded_bytes, incremental_updates }))
    }
}

struct SizeWalker<'a> {
    insp: &'a Inspector,
    seen: HashSet<ObjectIdentifier>,
    walked_forms: HashSet<ObjectIdentifier>,
    walked_patterns: HashSet<ObjectIdentifier>,
    bytes: [u64; 7],
}

impl<'a> SizeWalker<'a> {
    fn new(insp: &'a Inspector) -> Self {
        Self {
            insp,
            seen: HashSet::new(),
            walked_forms: HashSet::new(),
            walked_patterns: HashSet::new(),
            bytes: [0; 7],
        }
    }

    fn catalog(&self) -> Option<Dict<'a>> {
        let insp = self.insp;
        insp.catalog()
    }

    fn get(&self, raw: MaybeRef<Object<'a>>) -> Option<Object<'a>> {
        let insp = self.insp;
        insp.get(raw)
    }

    fn page(&self, i: usize) -> Option<&'a Page<'a>> {
        let insp = self.insp;
        insp.pdf.pages().get(i)
    }

    fn claim(&mut self, id: ObjectIdentifier) -> bool {
        id.obj_number == 0 || self.seen.insert(id)
    }

    fn bump(&mut self, cat: SizeCategory, n: u64) {
        let slot = &mut self.bytes[cat as usize];
        *slot = slot.saturating_add(n);
    }

    fn add_stream(&mut self, stream: &Stream<'a>, cat: SizeCategory) {
        let id = stream.obj_id();
        if !self.claim(id) {
            return;
        }
        self.bump(cat, stream.raw_data().len() as u64);
    }

    fn add_dict(&mut self, dict: &Dict<'a>, cat: SizeCategory) {
        let Some(id) = dict.obj_id() else { return };
        if !self.claim(id) {
            return;
        }
        self.bump(cat, dict.data().len() as u64);
    }

    fn add_stream_key(&mut self, dict: &Dict<'a>, key: &[u8], cat: SizeCategory) {
        if let Some(raw) = dict.get_raw::<Object<'a>>(key)
            && let Some(Object::Stream(stream)) = self.get(raw)
        {
            self.add_stream(&stream, cat);
        }
    }

    fn walk_catalog(&mut self) {
        let Some(cat) = self.catalog() else { return };
        if let Some(raw) = cat.get_raw::<Object<'a>>(b"Metadata")
            && let Some(obj) = self.get(raw)
        {
            match obj {
                Object::Stream(stream) => self.add_stream(&stream, SizeCategory::Metadata),
                Object::Dict(dict) => self.add_dict(&dict, SizeCategory::Metadata),
                _ => {}
            }
        }
        if let Some(names) = cat.get::<Dict<'a>>(b"Names")
            && let Some(tree) = names.get::<Dict<'a>>(b"EmbeddedFiles")
        {
            let insp = self.insp;
            let mut seen_tree = HashSet::new();
            let mut specs: Vec<Dict<'a>> = Vec::new();
            insp.name_tree(&tree, 0, &mut seen_tree, &mut |_key, value| {
                if let Object::Dict(dict) = value {
                    specs.push(dict);
                }
            });
            for spec in specs {
                self.walk_file_spec(&spec);
            }
        }
        if let Some(raw) = cat.get_raw::<Object<'a>>(b"AcroForm")
            && let Some(Object::Dict(form)) = self.get(raw)
        {
            self.walk_acroform(&form, 0);
        }
    }

    fn walk_page(&mut self, i: usize) {
        let Some(page) = self.page(i) else { return };
        if let Some(raw) = page.raw().get_raw::<Object<'a>>(b"Contents")
            && let Some(obj) = self.get(raw)
        {
            self.walk_contents(obj, 0);
        }
        if let Some(annots) = page.raw().get::<Array<'a>>(b"Annots") {
            let raws: Vec<_> = annots.raw_iter().collect();
            for raw in raws {
                self.walk_annotation(raw);
            }
        }
        self.visit_resources(page.resources(), 0);
    }

    fn walk_contents(&mut self, obj: Object<'a>, depth: usize) {
        if depth > 8 {
            return;
        }
        match obj {
            Object::Stream(stream) => self.add_stream(&stream, SizeCategory::ContentStreams),
            Object::Array(array) => {
                let raws: Vec<_> = array.raw_iter().collect();
                for raw in raws {
                    if let Some(obj) = self.get(raw) {
                        self.walk_contents(obj, depth + 1);
                    }
                }
            }
            _ => {}
        }
    }

    fn visit_resources(&mut self, res: &Resources<'a>, depth: usize) {
        if depth > 16 {
            return;
        }
        let fonts: Vec<_> = res.fonts.entries().map(|(_, v)| v).collect();
        for raw in fonts {
            if let Some(Object::Dict(dict)) = self.get(raw) {
                self.walk_font(&dict, 0);
            }
        }
        let xobjects: Vec<_> = res.x_objects.entries().map(|(_, v)| v).collect();
        for raw in xobjects {
            if let Some(obj) = self.get(raw) {
                self.walk_xobject(obj, depth);
            }
        }
        let patterns: Vec<_> = res.patterns.entries().map(|(_, v)| v).collect();
        for raw in patterns {
            if let Some(obj) = self.get(raw) {
                self.walk_pattern(obj, depth);
            }
        }
        let shadings: Vec<_> = res.shadings.entries().map(|(_, v)| v).collect();
        for raw in shadings {
            if let Some(obj) = self.get(raw) {
                self.walk_shading(obj, depth);
            }
        }
        let spaces: Vec<_> = res.color_spaces.entries().map(|(_, v)| v).collect();
        for raw in spaces {
            if let Some(obj) = self.get(raw) {
                self.walk_color_space(&obj, 0);
            }
        }
    }

    fn walk_xobject(&mut self, obj: Object<'a>, depth: usize) {
        if depth > 16 {
            return;
        }
        match obj {
            Object::Stream(stream) => {
                let subtype = name(stream.dict(), b"Subtype");
                match subtype.as_deref() {
                    Some("Image") => {
                        self.add_stream(&stream, SizeCategory::Images);
                        self.walk_image(&stream);
                    }
                    Some("Form") => {
                        let id = stream.obj_id();
                        self.add_stream(&stream, SizeCategory::ContentStreams);
                        if (id.obj_number == 0 || self.walked_forms.insert(id))
                            && let Some(res) = stream.dict().get::<Dict<'a>>(b"Resources")
                        {
                            self.visit_resources(&Resources::new(res), depth + 1);
                        }
                    }
                    _ => self.add_stream(&stream, SizeCategory::ContentStreams),
                }
            }
            Object::Dict(dict) => self.add_dict(&dict, SizeCategory::ContentStreams),
            _ => {}
        }
    }

    fn walk_image(&mut self, stream: &Stream<'a>) {
        let dict = stream.dict();
        if let Some(Object::Stream(mask)) = dict.get_raw::<Object<'a>>(b"SMask").and_then(|raw| self.get(raw)) {
            self.add_stream(&mask, SizeCategory::Images);
        }
        if let Some(Object::Stream(mask)) = dict.get_raw::<Object<'a>>(b"Mask").and_then(|raw| self.get(raw)) {
            self.add_stream(&mask, SizeCategory::Images);
        }
        if let Some(obj) = dict.get_raw::<Object<'a>>(b"ColorSpace").and_then(|raw| self.get(raw)) {
            self.walk_color_space(&obj, 0);
        }
    }

    fn walk_color_space(&mut self, obj: &Object<'a>, depth: usize) {
        if depth > 8 {
            return;
        }
        match obj {
            Object::Stream(stream) => self.add_stream(stream, SizeCategory::Images),
            Object::Array(array) => {
                let raws: Vec<_> = array.raw_iter().collect();
                for raw in raws {
                    if let Some(obj) = self.get(raw) {
                        self.walk_color_space(&obj, depth + 1);
                    }
                }
            }
            _ => {}
        }
    }

    fn walk_pattern(&mut self, obj: Object<'a>, depth: usize) {
        if depth > 16 {
            return;
        }
        match obj {
            Object::Stream(stream) => {
                let id = stream.obj_id();
                self.add_stream(&stream, SizeCategory::ContentStreams);
                let dict = stream.dict();
                if (id.obj_number == 0 || self.walked_patterns.insert(id))
                    && let Some(res) = dict.get::<Dict<'a>>(b"Resources")
                {
                    self.visit_resources(&Resources::new(res), depth + 1);
                }
                if let Some(shading) = dict.get_raw::<Object<'a>>(b"Shading").and_then(|raw| self.get(raw)) {
                    self.walk_shading(shading, depth + 1);
                }
            }
            Object::Dict(dict) => {
                let id = dict.obj_id();
                self.add_dict(&dict, SizeCategory::ContentStreams);
                if let Some(id) = id
                    && id.obj_number != 0
                    && !self.walked_patterns.insert(id)
                {
                    return;
                }
                if let Some(res) = dict.get::<Dict<'a>>(b"Resources") {
                    self.visit_resources(&Resources::new(res), depth + 1);
                }
                if let Some(shading) = dict.get_raw::<Object<'a>>(b"Shading").and_then(|raw| self.get(raw)) {
                    self.walk_shading(shading, depth + 1);
                }
            }
            _ => {}
        }
    }

    fn walk_shading(&mut self, obj: Object<'a>, depth: usize) {
        if depth > 16 {
            return;
        }
        match obj {
            Object::Stream(stream) => {
                self.add_stream(&stream, SizeCategory::ContentStreams);
                if let Some(obj) = stream.dict().get_raw::<Object<'a>>(b"ColorSpace").and_then(|raw| self.get(raw)) {
                    self.walk_color_space(&obj, 0);
                }
            }
            Object::Dict(dict) => {
                self.add_dict(&dict, SizeCategory::ContentStreams);
                if let Some(obj) = dict.get_raw::<Object<'a>>(b"ColorSpace").and_then(|raw| self.get(raw)) {
                    self.walk_color_space(&obj, 0);
                }
            }
            _ => {}
        }
    }

    fn walk_font(&mut self, dict: &Dict<'a>, depth: usize) {
        if depth > 8 {
            return;
        }
        self.add_dict(dict, SizeCategory::Fonts);
        self.add_stream_key(dict, b"ToUnicode", SizeCategory::Fonts);
        self.add_stream_key(dict, b"CIDToGIDMap", SizeCategory::Fonts);
        self.add_stream_key(dict, b"Encoding", SizeCategory::Fonts);
        if let Some(char_procs) = dict.get::<Dict<'a>>(b"CharProcs") {
            self.add_dict(&char_procs, SizeCategory::Fonts);
            let raws: Vec<_> = char_procs.entries().map(|(_, v)| v).collect();
            for raw in raws {
                if let Some(Object::Stream(stream)) = self.get(raw) {
                    self.add_stream(&stream, SizeCategory::Fonts);
                }
            }
        }
        if let Some(descendants) = dict.get::<Array<'a>>(b"DescendantFonts") {
            let raws: Vec<_> = descendants.raw_iter().collect();
            for raw in raws {
                if let Some(Object::Dict(descendant)) = self.get(raw) {
                    self.walk_font(&descendant, depth + 1);
                }
            }
        }
        if let Some(Object::Dict(descriptor)) = dict.get_raw::<Object<'a>>(b"FontDescriptor").and_then(|raw| self.get(raw)) {
            self.add_dict(&descriptor, SizeCategory::Fonts);
            self.add_stream_key(&descriptor, b"FontFile", SizeCategory::Fonts);
            self.add_stream_key(&descriptor, b"FontFile2", SizeCategory::Fonts);
            self.add_stream_key(&descriptor, b"FontFile3", SizeCategory::Fonts);
        }
    }

    fn walk_acroform(&mut self, form: &Dict<'a>, depth: usize) {
        if depth > 8 {
            return;
        }
        self.add_dict(form, SizeCategory::AnnotationsForms);
        if let Some(res) = form.get::<Dict<'a>>(b"DR") {
            self.visit_resources(&Resources::new(res), depth);
        }
        if let Some(fields) = form.get::<Array<'a>>(b"Fields") {
            let raws: Vec<_> = fields.raw_iter().collect();
            for raw in raws {
                if let Some(Object::Dict(field)) = self.get(raw) {
                    self.walk_field(&field, depth + 1);
                }
            }
        }
    }

    fn walk_field(&mut self, dict: &Dict<'a>, depth: usize) {
        if depth > 32 {
            return;
        }
        self.add_dict(dict, SizeCategory::AnnotationsForms);
        self.walk_ap(dict, 1);
        if let Some(kids) = dict.get::<Array<'a>>(b"Kids") {
            let raws: Vec<_> = kids.raw_iter().collect();
            for raw in raws {
                if let Some(Object::Dict(kid)) = self.get(raw) {
                    self.walk_field(&kid, depth + 1);
                }
            }
        }
    }

    fn walk_annotation(&mut self, raw: MaybeRef<Object<'a>>) {
        let Some(Object::Dict(annot)) = self.get(raw) else { return };
        self.add_dict(&annot, SizeCategory::AnnotationsForms);
        if name(&annot, b"Subtype").as_deref() == Some("FileAttachment")
            && let Some(Object::Dict(spec)) = annot.get_raw::<Object<'a>>(b"FS").and_then(|raw| self.get(raw))
        {
            self.walk_file_spec(&spec);
        }
        self.walk_ap(&annot, 1);
    }

    fn walk_ap(&mut self, owner: &Dict<'a>, depth: usize) {
        let Some(Object::Dict(ap)) = owner.get_raw::<Object<'a>>(b"AP").and_then(|raw| self.get(raw)) else { return };
        self.add_dict(&ap, SizeCategory::AnnotationsForms);
        self.walk_ap_entry(&ap, b"N", depth);
        self.walk_ap_entry(&ap, b"R", depth);
        self.walk_ap_entry(&ap, b"D", depth);
    }

    fn walk_ap_entry(&mut self, ap: &Dict<'a>, key: &[u8], depth: usize) {
        if let Some(obj) = ap.get_raw::<Object<'a>>(key).and_then(|raw| self.get(raw)) {
            self.walk_appearance_obj(obj, depth);
        }
    }

    fn walk_appearance_obj(&mut self, obj: Object<'a>, depth: usize) {
        if depth > 4 {
            return;
        }
        match obj {
            Object::Stream(stream) => {
                let id = stream.obj_id();
                self.add_stream(&stream, SizeCategory::AnnotationsForms);
                let dict = stream.dict();
                if (id.obj_number == 0 || self.walked_forms.insert(id))
                    && let Some(res) = dict.get::<Dict<'a>>(b"Resources")
                {
                    self.visit_resources(&Resources::new(res), 1);
                }
            }
            Object::Dict(dict) => {
                self.add_dict(&dict, SizeCategory::AnnotationsForms);
                let raws: Vec<_> = dict.entries().map(|(_, v)| v).collect();
                for raw in raws {
                    if let Some(obj) = self.get(raw) {
                        self.walk_appearance_obj(obj, depth + 1);
                    }
                }
            }
            _ => {}
        }
    }

    fn walk_file_spec(&mut self, spec: &Dict<'a>) {
        self.add_dict(spec, SizeCategory::Attachments);
        if let Some(Object::Dict(ef)) = spec.get_raw::<Object<'a>>(b"EF").and_then(|raw| self.get(raw)) {
            self.add_dict(&ef, SizeCategory::Attachments);
            let raws: Vec<_> = ef.entries().map(|(_, v)| v).collect();
            for raw in raws {
                if let Some(Object::Stream(stream)) = self.get(raw) {
                    self.add_stream(&stream, SizeCategory::Attachments);
                }
            }
        }
    }
}
