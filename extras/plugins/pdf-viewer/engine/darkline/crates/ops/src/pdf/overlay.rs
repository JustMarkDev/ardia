//! The edits as objects for a reader to show without writing the document
//! (`reader_core::Document::with_overlay`): what an incremental update would append, in memory,
//! plus a page tree when the page list changed.

use super::doc::EditDoc;
use super::obj::{Dict, Obj, Ref, RefMap, write_obj};
use super::write::stream_dict_bytes;
use crate::edit::Pick;
use reader_core::{Error, ErrorKind, Overlay, Result};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::io::Write;

/// Source 0's objects keep their numbers; new objects and other documents' get fresh ones above
/// its own, and are queued to be written. Other documents' pages are cut off (the pages shown
/// are new objects of their own): a link or an annotation's `/P` would otherwise pull in the
/// whole document.
struct Map<'a> {
    map: HashMap<Ref, u32>,
    queue: VecDeque<Ref>,
    next: u32,
    cut: &'a HashSet<Ref>,
    /// Other documents' pages and the new objects shown for them (a destination there lands on
    /// the page shown, its first copy).
    shown: &'a HashMap<Ref, Ref>,
}

impl RefMap for Map<'_> {
    fn map(&mut self, r: Ref) -> Option<(u32, u16)> {
        let r = self.shown.get(&r).copied().unwrap_or(r);
        if r.src == 0 {
            return Some((r.num, r.gn));
        }
        if self.cut.contains(&r) {
            return None;
        }
        let (next, queue) = (&mut self.next, &mut self.queue);
        let n = *self.map.entry(r).or_insert_with(|| {
            queue.push_back(r);
            *next += 1;
            *next - 1
        });
        Some((n, 0))
    }
}

impl EditDoc {
    /// The edits as objects in place of (or beside) source 0's, for `Document::with_overlay`
    /// on source 0's document: changed objects with their numbers, new objects and pages of
    /// other documents with fresh ones. A new page list gets a new page tree and catalog, its
    /// pages carrying what they inherited, as a rewrite gives them. Costs what an incremental
    /// update of the same edits would, plus a small dictionary per page when the list changed.
    pub fn overlay(&self) -> Result<Overlay> {
        let base = self.sources.first().ok_or_else(|| Error::new(ErrorKind::Unsupported, "a new document has no file to show edits over"))?;
        let mut extra: HashMap<Ref, Obj> = HashMap::new();
        let mut cut = HashSet::new();
        let mut shown = HashMap::new();
        if let Some(picks) = &self.st.pages {
            for s in &self.sources[1..] {
                cut.extend(s.page_refs().iter().copied());
            }
            shown = self.page_tree(picks, &mut extra)?;
        }
        // As an incremental update: a stale `/Size` below an object in use would give a new
        // object a number that already exists.
        let next = base.trailer.size.max(base.max_object_number().saturating_add(1)).max(1);
        let mut m = Map { map: HashMap::new(), queue: VecDeque::new(), next, cut: &cut, shown: &shown };
        let mut changed: Vec<Ref> = self.st.objs.keys().chain(extra.keys()).filter(|r| r.src == 0).copied().collect();
        changed.sort();
        changed.dedup();
        let mut out = Overlay::default();
        let fetch = |r: Ref| extra.get(&r).cloned().or_else(|| self.get(r)).unwrap_or(Obj::Null);
        for r in changed {
            self.put(&mut out, &mut m, r.num, r.gn, fetch(r));
        }
        while let Some(r) = m.queue.pop_front() {
            let num = m.map[&r];
            self.put(&mut out, &mut m, num, 0, fetch(r));
        }
        Ok(out)
    }

    fn put(&self, out: &mut Overlay, m: &mut Map, num: u32, gn: u16, o: Obj) {
        let at = out.data.len();
        let _ = writeln!(out.data, "{num} {gn} obj");
        match o {
            Obj::Stream(s) => {
                let s = *s;
                let data = self.stream_raw(&s.data).unwrap_or_default();
                out.data.extend_from_slice(&stream_dict_bytes(&s.dict, m, data.len()));
                out.data.extend_from_slice(b"\nstream\n");
                out.data.extend_from_slice(&data);
                out.data.extend_from_slice(b"\nendstream");
            }
            other => write_obj(&mut out.data, &other, m),
        }
        out.data.extend_from_slice(b"\nendobj\n");
        out.objects.push((num, gn, at));
    }

    /// A flat page tree for `picks` under source 0's catalog. A page's first use of source 0
    /// keeps its object; repeats and other documents' pages are new objects (repeats without
    /// form widgets, which stay on the first copy, as a rewrite does).
    /// Returns other documents' pages and the objects shown for them.
    fn page_tree(&self, picks: &[Pick], extra: &mut HashMap<Ref, Obj>) -> Result<HashMap<Ref, Ref>> {
        let root = self.root().ok_or_else(|| Error::new(ErrorKind::InvalidPdf, "no catalog"))?;
        let mut next = self.st.next;
        let mut fresh = || {
            next += 1;
            Ref::new_obj(next - 1)
        };
        let tree = fresh();
        let mut seen = HashSet::new();
        let mut shown = HashMap::new();
        let mut kids = Vec::with_capacity(picks.len());
        for (i, p) in picks.iter().enumerate() {
            self.relax(i);
            let src_page = self.source_pages(p.source)[p.page];
            let first = seen.insert(src_page);
            let mut pd = self.page_dict(src_page, p.rotate);
            pd.set("Parent", tree);
            if !first && let Some(Obj::Array(a)) = self.dget(&pd, b"Annots") {
                let kept: Vec<Obj> = a.into_iter().filter(|x| self.resolve(x).as_dict().is_none_or(|d| d.name(b"Subtype") != Some(b"Widget"))).collect();
                pd.set("Annots", Obj::Array(kept));
            }
            let me = if first && p.source == 0 { src_page } else { fresh() };
            if first && p.source != 0 {
                shown.insert(src_page, me);
            }
            extra.insert(me, Obj::Dict(pd));
            kids.push(Obj::Ref(me));
        }
        let mut pages = Dict::new();
        pages.set("Type", Obj::name(b"Pages"));
        pages.set("Count", Obj::Int(kids.len() as i64));
        pages.set("Kids", Obj::Array(kids));
        extra.insert(tree, Obj::Dict(pages));
        let mut cat = self.get_dict(root).unwrap_or_default();
        cat.set("Pages", tree);
        extra.insert(root, Obj::Dict(cat));
        Ok(shown)
    }

    /// A page's dictionary with what it inherits set on it, turned `rotate` degrees more.
    fn page_dict(&self, page: Ref, rotate: i32) -> Dict {
        let mut pd = self.get_dict(page).unwrap_or_default();
        for key in [b"Resources".as_slice(), b"MediaBox", b"CropBox"] {
            if !pd.has(key)
                && let Some(v) = self.inherited(page, key)
            {
                pd.set(key, v);
            }
        }
        let rot = self.inherited(page, b"Rotate").and_then(|r| self.resolve(&r).as_f64()).unwrap_or(0.0) as i32 + rotate;
        pd.remove(b"Rotate");
        if rot.rem_euclid(360) != 0 {
            pd.set("Rotate", Obj::Int(rot.rem_euclid(360) as i64));
        }
        pd
    }

    /// The page list: picks of the sources' pages (source 0's own pages when it hasn't changed).
    pub fn picks(&self) -> Vec<Pick> {
        match &self.st.pages {
            Some(p) => p.clone(),
            None => (0..if self.sources.is_empty() { 0 } else { self.source_pages(0).len() }).map(|page| Pick { source: 0, page, rotate: 0 }).collect(),
        }
    }

    /// A key per page that changes when an edit changes how the page looks: its pick, and the
    /// edited objects among its dictionary, contents and annotations. A viewer keeps what it
    /// rendered for pages whose key an edit left alone.
    pub fn page_keys(&self) -> Vec<u64> {
        self.keys(true)
    }

    /// Like `page_keys`, leaving annotations out: what the page's own content looks like (text
    /// recognised on a page stays good while this key does).
    pub fn content_keys(&self) -> Vec<u64> {
        self.keys(false)
    }

    fn keys(&self, with_annots: bool) -> Vec<u64> {
        let picks = self.picks();
        let mut out = Vec::with_capacity(picks.len());
        for (i, p) in picks.iter().enumerate() {
            self.relax(i);
            let page = self.source_pages(p.source)[p.page];
            let mut h = rustc_hash::FxHasher::default();
            // The page object, not its index: pages inserted before it leave its key alone.
            (p.source, page, p.rotate).hash(&mut h);
            let edited_dict = |d: &Dict, h: &mut rustc_hash::FxHasher| {
                let mut b = Vec::new();
                super::obj::write_dict(&mut b, d, &mut super::obj::Identity, &[]);
                b.hash(h);
            };
            let edited = |r: Ref, h: &mut rustc_hash::FxHasher| {
                if let Some(o) = self.st.objs.get(&r) {
                    let mut b = Vec::new();
                    write_obj(&mut b, o, &mut super::obj::Identity);
                    if let Obj::Stream(s) = o
                        && let super::obj::Data::Bytes(d) = &s.data
                    {
                        b.extend_from_slice(d);
                    }
                    r.hash(h);
                    b.hash(h);
                }
            };
            if with_annots {
                edited(page, &mut h);
            } else if let Some(mut pd) = self.st.objs.get(&page).and_then(|o| o.as_dict().cloned()) {
                // Only an edit to the page past its annotation list counts.
                let mut was = if page.is_new() { Dict::new() } else { self.sources[p.source].get(page.num, page.gn).and_then(|o| o.as_dict().cloned()).unwrap_or_default() };
                pd.remove(b"Annots");
                was.remove(b"Annots");
                if pd != was {
                    edited_dict(&pd, &mut h);
                }
            }
            if self.st.objs.is_empty() {
                out.push(h.finish());
                continue;
            }
            if let Some(pd) = self.get_dict(page) {
                for key in [b"Contents".as_slice(), b"Annots"].into_iter().filter(|k| with_annots || *k != b"Annots") {
                    let mut refs = Vec::new();
                    if let Some(v) = pd.get(key) {
                        v.refs(&mut refs);
                        if let Obj::Ref(r) = v
                            && let Some(Obj::Array(a)) = self.get(*r)
                        {
                            for x in a {
                                x.refs(&mut refs);
                            }
                        }
                    }
                    for r in refs {
                        edited(r, &mut h);
                    }
                }
            }
            out.push(h.finish());
        }
        out
    }
}