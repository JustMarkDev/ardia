//! Planning a document made of picked pages: a save-time overlay with the new catalog, page tree,
//! outline, form fields, layers and attachment list, and the set of objects left out (pages not
//! kept, their annotations, links into them). The writer then copies only what the kept pages
//! reach, as stored.

use super::{EditDoc, OutlineMode, Pick};
use crate::pdf::{Dict, Obj, Ref};
use crate::util::{decode_text, encode_text};
use reader_core::Result;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

pub struct Plan {
    pub objs: HashMap<Ref, Obj>,
    pub drop: HashSet<Ref>,
    /// Every source page: a destination into one left out is clamped to `clamp`, never dropped
    /// from its array (which would shift the entries after it).
    pub pages: HashSet<Ref>,
    /// An output page, for destinations into pages left out.
    pub clamp: Option<Ref>,
    pub root: Ref,
    pub info: Option<Ref>,
    pub warnings: Vec<String>,
}

struct Src<'a> {
    all: HashSet<Ref>,
    /// Source page -> its first copy in the output (the same reference).
    kept: HashSet<Ref>,
    annot_page: Cow<'a, HashMap<Ref, Ref>>,
    names: Option<HashMap<Vec<u8>, Obj>>,
}

pub(super) struct Ctx<'a> {
    pub(super) d: &'a EditDoc,
    srcs: Vec<Src<'a>>,
    objs: HashMap<Ref, Obj>,
    next: u32,
}

impl<'a> Ctx<'a> {
    /// Destinations of `d`'s sources, read outside a plan (`outline::read`).
    pub(super) fn new(d: &'a EditDoc) -> Ctx<'a> {
        let srcs = d.sources.iter().map(|_| Src { all: HashSet::new(), kept: HashSet::new(), annot_page: Cow::Owned(HashMap::new()), names: None }).collect();
        Ctx { d, srcs, objs: HashMap::new(), next: 0 }
    }

    fn add(&mut self, o: Obj) -> Ref {
        let r = Ref::new_obj(self.next);
        self.next += 1;
        self.objs.insert(r, o);
        r
    }

    fn name_tree(&self, node: &Obj, out: &mut Vec<(Vec<u8>, Obj)>) {
        let mut stack = vec![(node.clone(), 0)];
        let mut seen = HashSet::new();
        while let Some((n, depth)) = stack.pop() {
            if depth > 32 {
                continue;
            }
            if let Obj::Ref(r) = n
                && !seen.insert(r)
            {
                continue;
            }
            let Some(d) = self.d.resolve(&n).as_dict().cloned() else { continue };
            if let Some(Obj::Array(a)) = self.d.dget(&d, b"Names") {
                for pair in a.chunks(2) {
                    if let [k, v] = pair
                        && let Obj::Str(k) = self.d.resolve(k)
                    {
                        out.push((k, v.clone()));
                    }
                }
            }
            if let Some(Obj::Array(kids)) = self.d.dget(&d, b"Kids") {
                stack.extend(kids.into_iter().rev().map(|k| (k, depth + 1)));
            }
        }
    }

    fn names(&mut self, s: usize) -> &HashMap<Vec<u8>, Obj> {
        if self.srcs[s].names.is_none() {
            let mut out = HashMap::new();
            let cat = self.d.get_dict(self.d.sources[s].root()).unwrap_or_default();
            if let Some(Obj::Dict(dests)) = self.d.dget(&cat, b"Dests") {
                for (k, v) in dests.iter() {
                    out.insert(k.clone(), v.clone());
                }
            }
            if let Some(Obj::Dict(n)) = self.d.dget(&cat, b"Names")
                && let Some(tree) = n.get(b"Dests")
            {
                let mut v = Vec::new();
                self.name_tree(tree, &mut v);
                out.extend(v);
            }
            self.srcs[s].names = Some(out);
        }
        self.srcs[s].names.as_ref().unwrap()
    }

    /// A destination as an explicit array (names looked up, `/D` dictionaries opened).
    fn explicit(&mut self, s: usize, o: &Obj, depth: usize) -> Option<Vec<Obj>> {
        if depth > 4 {
            return None;
        }
        match self.d.resolve(o) {
            Obj::Array(a) => Some(a),
            Obj::Str(n) | Obj::Name(n) => {
                let v = self.names(s).get(&n).cloned()?;
                self.explicit(s, &v, depth + 1)
            }
            Obj::Dict(d) => d.get(b"D").cloned().and_then(|x| self.explicit(s, &x, depth + 1)),
            _ => None,
        }
    }

    /// Where a link or outline item goes inside its document: `Some(Some(page))`, `Some(None)`
    /// for a destination that resolves to nothing, `None` when it isn't a go-to.
    pub(super) fn target(&mut self, s: usize, d: &Dict) -> Option<Option<(Ref, Vec<Obj>)>> {
        if let Some(dest) = d.get(b"Dest").cloned() {
            return Some(self.explicit(s, &dest, 0).and_then(|e| Some((e.first()?.as_ref()?, e))));
        }
        let a = self.d.dget(d, b"A")?.as_dict()?.clone();
        if a.name(b"S") != Some(b"GoTo") {
            return None;
        }
        Some(a.get(b"D").cloned().and_then(|x| self.explicit(s, &x, 0)).and_then(|e| Some((e.first()?.as_ref()?, e))))
    }
}

/// The annotation a `GoTo3DView` action drives (`/TA`), when it is an indirect reference.
fn goto_3d_target(d: &EditDoc, ad: &Dict) -> Option<Ref> {
    let a = d.dget(ad, b"A")?.as_dict()?.clone();
    if a.name(b"S") != Some(b"GoTo3DView") {
        return None;
    }
    a.get(b"TA")?.as_ref()
}

/// The Screen annotation a `Rendition` action targets (`/AN`), when it is an indirect reference.
fn rendition_target(d: &EditDoc, ad: &Dict) -> Option<Ref> {
    let a = d.dget(ad, b"A")?.as_dict()?.clone();
    if a.name(b"S") != Some(b"Rendition") {
        return None;
    }
    a.get(b"AN")?.as_ref()
}

/// Decode a PDF name's raw bytes (`#XX` hex escapes expanded) for dictionary key lookup.
fn decode_pdf_name(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'#'
            && i + 2 < raw.len()
            && let (Some(hi), Some(lo)) = ((raw[i + 1] as char).to_digit(16), (raw[i + 2] as char).to_digit(16))
        {
            out.push(((hi << 4) | lo) as u8);
            i += 3;
            continue;
        }
        out.push(raw[i]);
        i += 1;
    }
    out
}

/// Rewrite font names in a `/DA` default-appearance string according to `remap`.
fn rewrite_da_fonts(da: &[u8], remap: &HashMap<Vec<u8>, Vec<u8>>) -> Option<Vec<u8>> {
    if remap.is_empty() {
        return None;
    }
    let is_sep = |c: u8| matches!(c, 0x00 | b'\t' | b'\n' | 0x0C | b'\r' | b' ' | b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%');
    let mut out = Vec::with_capacity(da.len());
    let mut changed = false;
    let mut i = 0;
    let mut paren = 0usize;
    while i < da.len() {
        let c = da[i];
        if paren > 0 {
            out.push(c);
            if c == b'\\' && i + 1 < da.len() {
                i += 1;
                out.push(da[i]);
            } else if c == b'(' {
                paren += 1;
            } else if c == b')' {
                paren -= 1;
            }
            i += 1;
            continue;
        }
        if c == b'(' {
            paren = 1;
            out.push(c);
            i += 1;
            continue;
        }
        if c == b'%' {
            while i < da.len() && da[i] != b'\n' && da[i] != b'\r' {
                out.push(da[i]);
                i += 1;
            }
            continue;
        }
        if c == b'/' {
            let start = i + 1;
            let mut end = start;
            while end < da.len() && !is_sep(da[end]) {
                end += 1;
            }
            let key = decode_pdf_name(&da[start..end]);
            if let Some(new_name) = remap.get(&key) {
                crate::pdf::obj::write_name(&mut out, new_name);
                changed = true;
            } else {
                out.extend_from_slice(&da[i..end]);
            }
            i = end;
            continue;
        }
        out.push(c);
        i += 1;
    }
    changed.then_some(out)
}

/// Rewrite `/DA` font names on field `r` and its descendant `/Kids`, plus optionally attach a
/// source-level fallback `/DA` onto the top-level field if it inherited one that differs from the
/// merged AcroForm's `/DA`.
fn rewrite_field_da(c: &mut Ctx<'_>, r: Ref, remap: &HashMap<Vec<u8>, Vec<u8>>, inherited_da: Option<&[u8]>, depth: usize, seen: &mut HashSet<Ref>) {
    if depth > 32 || !seen.insert(r) {
        return;
    }
    let Some(mut fd) = c.objs.get(&r).and_then(|o| o.as_dict().cloned()).or_else(|| c.d.get_dict(r)) else {
        return;
    };
    let mut changed = false;
    match fd.get(b"DA").cloned().map(|v| c.d.resolve(&v)) {
        Some(Obj::Str(da)) => {
            if let Some(rewritten) = rewrite_da_fonts(&da, remap) {
                fd.set("DA", Obj::Str(rewritten));
                changed = true;
            }
        }
        None => {
            if let Some(fallback) = inherited_da {
                fd.set("DA", Obj::Str(fallback.to_vec()));
                changed = true;
            }
        }
        _ => {}
    }
    let kids: Vec<Ref> = c.d.dget(&fd, b"Kids").and_then(|k| k.as_array().cloned()).unwrap_or_default().iter().filter_map(|x| x.as_ref()).collect();
    if changed {
        c.objs.insert(r, Obj::Dict(fd));
    }
    if !remap.is_empty() {
        for k in kids {
            rewrite_field_da(c, k, remap, None, depth + 1, seen);
        }
    }
}

struct OItem {
    title: Obj,
    target: Option<(Vec<u8>, Obj)>,
    open: bool,
    extra: Vec<(Vec<u8>, Obj)>,
    children: Vec<OItem>,
}

fn read_outline(c: &mut Ctx, s: usize, first: Option<Ref>, depth: usize, seen: &mut HashSet<Ref>, budget: &mut usize) -> Vec<OItem> {
    let mut out = Vec::new();
    let mut cur = first;
    while let Some(r) = cur {
        if depth > 64 || *budget == 0 || !seen.insert(r) {
            break;
        }
        *budget -= 1;
        let Some(d) = c.d.get_dict(r) else { break };
        let children = read_outline(c, s, d.get(b"First").and_then(|f| f.as_ref()), depth + 1, seen, budget);
        let mut elsewhere = false;
        let target = match c.target(s, &d) {
            Some(Some((p, e))) if c.srcs.get(p.src as usize).is_some_and(|x| x.kept.contains(&p)) => Some((b"Dest".to_vec(), Obj::Array(e))),
            Some(_) => {
                elsewhere = true;
                None
            }
            None => d.get(b"A").map(|a| (b"A".to_vec(), a.clone())),
        };
        let open = d.get(b"Count").and_then(|n| n.as_f64()).is_some_and(|n| n > 0.0);
        let extra = [b"C".as_slice(), b"F"].iter().filter_map(|k| d.get(k).map(|v| (k.to_vec(), v.clone()))).collect();
        if target.is_none() && elsewhere {
            // An entry for a page left out: its kept children take its place.
            out.extend(children);
        } else if target.is_some() || !children.is_empty() {
            out.push(OItem { title: d.get(b"Title").cloned().unwrap_or(Obj::Str(vec![])), target, open, extra, children });
        }
        cur = d.get(b"Next").and_then(|n| n.as_ref());
    }
    out
}

fn visible(items: &[OItem]) -> i64 {
    items.iter().map(|i| 1 + if i.open { visible(&i.children) } else { 0 }).sum()
}

fn write_outline(c: &mut Ctx, items: Vec<OItem>, parent: Ref) -> Option<(Ref, Ref)> {
    let ids: Vec<Ref> = items.iter().map(|_| c.add(Obj::Null)).collect();
    for (i, item) in items.into_iter().enumerate() {
        let mut d = Dict::new();
        d.set("Title", item.title);
        d.set("Parent", parent);
        if i > 0 {
            d.set("Prev", ids[i - 1]);
        }
        if i + 1 < ids.len() {
            d.set("Next", ids[i + 1]);
        }
        if let Some((k, v)) = item.target {
            d.set(k, v);
        }
        for (k, v) in item.extra {
            d.set(k, v);
        }
        let n = visible(&item.children);
        let open = item.open;
        if let Some((f, l)) = write_outline(c, item.children, ids[i]) {
            d.set("First", f);
            d.set("Last", l);
            d.set("Count", Obj::Int(if open { n } else { -n }));
        }
        c.objs.insert(ids[i], Obj::Dict(d));
    }
    Some((*ids.first()?, *ids.last()?))
}

fn field_has(d: &EditDoc, r: Ref, kept: &HashSet<Ref>, depth: usize) -> bool {
    if depth > 32 {
        return false;
    }
    if kept.contains(&r) {
        return true;
    }
    let Some(f) = d.get_dict(r) else { return false };
    match d.dget(&f, b"Kids") {
        Some(Obj::Array(k)) => k.iter().filter_map(|x| x.as_ref()).any(|x| field_has(d, x, kept, depth + 1)),
        _ => false,
    }
}

/// The field `o` names and the fields under it, for keeping a calculation-order entry only
/// while its field is still in the rewritten document.
fn field_refs(d: &EditDoc, o: &Obj, out: &mut HashSet<Ref>, depth: usize) {
    if depth > 32 {
        return;
    }
    let Some(r) = o.as_ref() else { return };
    if !out.insert(r) {
        return;
    }
    let Some(f) = d.get_dict(r) else { return };
    if let Some(Obj::Array(k)) = d.dget(&f, b"Kids") {
        for x in k {
            field_refs(d, &x, out, depth + 1);
        }
    }
}

#[allow(clippy::needless_range_loop)]
pub fn plan(d: &EditDoc) -> Result<Plan> {
    let picks: Vec<Pick> = d.picks();
    let o = d.st.assemble.clone();
    let mut c = Ctx { d, srcs: Vec::new(), objs: HashMap::new(), next: d.st.next };
    let mut warnings = Vec::new();
    for si in 0..d.sources.len() {
        let all: HashSet<Ref> = d.source_pages(si).iter().copied().collect();
        c.srcs.push(Src { all, kept: HashSet::new(), annot_page: Cow::Owned(HashMap::new()), names: None });
    }
    for p in &picks {
        let r = d.source_pages(p.source)[p.page];
        c.srcs[p.source].kept.insert(r);
    }
    // Annotations by page (to leave out those of pages not kept). An unmodified source reuses
    // its cached annotation index across every part of a `split` instead of walking every page
    // per part.
    for si in 0..d.sources.len() {
        let unmodified = !d.st.copied.contains_key(&si)
            && (si != 0 || d.st.base_pages.is_none())
            && !d.st.objs.keys().any(|r| r.src == si as u16);
        if unmodified {
            c.srcs[si].annot_page = Cow::Borrowed(d.sources[si].annot_pages());
            continue;
        }
        let mut map = HashMap::new();
        for (i, &p) in d.source_pages(si).iter().enumerate() {
            d.relax(i);
            if let Some(pd) = d.get_dict(p)
                && let Some(Obj::Array(a)) = d.dget(&pd, b"Annots")
            {
                for r in a.iter().filter_map(|x| x.as_ref()) {
                    map.insert(r, p);
                }
            }
        }
        c.srcs[si].annot_page = Cow::Owned(map);
    }
    let mut drop: HashSet<Ref> = HashSet::new();
    for s in &c.srcs {
        drop.extend(s.all.iter().filter(|p| !s.kept.contains(p)));
        drop.extend(s.annot_page.iter().filter(|(_, p)| !s.kept.contains(p)).map(|(a, _)| *a));
    }
    let pages_root = c.add(Obj::Null);
    let mut kids = Vec::new();
    let mut first_page_of: HashMap<usize, Ref> = HashMap::new();
    // Source page -> the output page showing it first (destinations and the open action).
    let mut out_of: HashMap<Ref, Ref> = HashMap::new();
    let mut emitted: HashSet<Ref> = HashSet::new();
    let mut dup_widgets = false;
    let mut heads: HashMap<Ref, Ref> = HashMap::new();
    for (i, p) in picks.iter().enumerate() {
        d.relax(i);
        let src_page = d.source_pages(p.source)[p.page];
        let first = emitted.insert(src_page);
        // A page picked again keeps its widgets on the copy first in the list (`pages::widgets_to_first`).
        let orig = d.st.copy_of.get(&src_page).copied().unwrap_or(src_page);
        match heads.get(&orig) {
            Some(&head) => dup_widgets |= d.get_dict(head).and_then(|hd| d.dget(&hd, b"Annots")).and_then(|a| a.as_array().cloned()).is_some_and(|a| a.iter().any(|x| super::pages::is_widget(d, x))),
            None => {
                heads.insert(orig, src_page);
            }
        }
        let mut pd = d.get_dict(src_page).unwrap_or_default();
        for k in [b"Parent".as_slice(), b"B", b"StructParents"] {
            pd.remove(k);
        }
        for key in [b"Resources".as_slice(), b"MediaBox", b"CropBox"] {
            if !pd.has(key)
                && let Some(v) = d.inherited(src_page, key)
            {
                pd.set(key, v);
            }
        }
        if !pd.has(b"Resources") {
            pd.set("Resources", Obj::Dict(Dict::new()));
        }
        let rot = d.inherited(src_page, b"Rotate").and_then(|r| d.resolve(&r).as_f64()).unwrap_or(0.0) as i32 + p.rotate;
        pd.remove(b"Rotate");
        if rot.rem_euclid(360) != 0 {
            pd.set("Rotate", Obj::Int(rot.rem_euclid(360) as i64));
        }
        let me = if first { src_page } else { c.add(Obj::Null) };
        out_of.entry(orig).or_insert(me);
        if first {
            out_of.insert(src_page, me);
        }
        let annots = d.dget(&pd, b"Annots").and_then(|a| a.as_array().cloned()).unwrap_or_default();
        // A duplicate page copies its annotations to new objects; replies' /IRT and GoTo3DView /TA
        // references on those copies follow them. Widgets stay with the first copy.
        let mut dup_copies: HashMap<Ref, Ref> = HashMap::new();
        let mut copies: HashMap<Ref, Ref> = HashMap::new();
        if !first {
            for a in &annots {
                let Some(r) = a.as_ref() else { continue };
                let skip = d.resolve(a).as_dict().is_some_and(|x| matches!(x.name(b"Subtype"), Some(b"Widget" | b"Popup")));
                if !skip {
                    copies.insert(r, c.add(Obj::Null));
                }
            }
        }
        let mut list = Vec::new();
        for a in annots {
            let Some(ad) = d.resolve(&a).as_dict().cloned() else { continue };
            let is_link = ad.name(b"Subtype") == Some(b"Link");
            let target = c.target(p.source, &ad);
            if is_link && let Some(t) = &target {
                // A link into a page that isn't kept goes nowhere: leave it out.
                if t.as_ref().is_none_or(|(tp, _)| !c.srcs[p.source].kept.contains(tp)) {
                    if let Some(r) = a.as_ref() {
                        drop.insert(r);
                        // Its copy on a duplicated page is never referenced either.
                        if let Some(new) = copies.remove(&r) {
                            c.objs.remove(&new);
                        }
                    }
                    continue;
                }
            }
            let mut nd = ad.clone();
            let mut changed = false;
            // A GoTo3DView whose /TA annotation is gone would dangle: leave its annotation out,
            // as a link into a removed page is left out. On a duplicated page, the copy's /TA
            // follows the copy of the annotation it drives.
            if let Some(ta) = goto_3d_target(d, &ad) {
                if drop.contains(&ta) {
                    if let Some(r) = a.as_ref() {
                        drop.insert(r);
                        if let Some(new) = copies.remove(&r) {
                            c.objs.remove(&new);
                        }
                    }
                    continue;
                }
                if let Some(&new) = copies.get(&ta)
                    && let Some(mut act) = d.dget(&ad, b"A").and_then(|x| x.as_dict().cloned())
                {
                    act.set("TA", Obj::Ref(new));
                    nd.set("A", Obj::Dict(act));
                    changed = true;
                }
            }
            // A Rendition action's /AN targets a Screen annotation: drop it if that Screen left
            // the document, and remap it to the duplicated Screen on a duplicated page.
            if let Some(an) = rendition_target(d, &ad) {
                if drop.contains(&an) {
                    if let Some(r) = a.as_ref() {
                        drop.insert(r);
                        if let Some(new) = copies.remove(&r) {
                            c.objs.remove(&new);
                        }
                    }
                    continue;
                }
                if let Some(&new) = copies.get(&an)
                    && let Some(mut act) = d.dget(&ad, b"A").and_then(|x| x.as_dict().cloned())
                {
                    act.set("AN", Obj::Ref(new));
                    nd.set("A", Obj::Dict(act));
                    changed = true;
                }
            }
            // Named destinations become explicit, so they survive without the names tree.
            if let Some(Some((_, e))) = target {
                if nd.has(b"Dest") {
                    nd.set("Dest", Obj::Array(e));
                    changed = true;
                } else if let Some(mut act) = d.dget(&nd, b"A").and_then(|x| x.as_dict().cloned())
                    && matches!(act.get(b"D"), Some(Obj::Str(_) | Obj::Name(_)))
                {
                    act.set("D", Obj::Array(e));
                    nd.set("A", Obj::Dict(act));
                    changed = true;
                }
            }
            if first {
                match a.as_ref() {
                    Some(r) if changed => {
                        c.objs.insert(r, Obj::Dict(nd));
                        list.push(a);
                    }
                    Some(_) => list.push(a),
                    None => list.push(Obj::Dict(nd)),
                }
            } else {
                // A duplicate page gets its own copies (an annotation belongs to one page);
                // widgets stay with the first copy, and so do popups (they exist for their
                // parent's thread) and replies to an annotation the page doesn't carry.
                if nd.name(b"Subtype") == Some(b"Widget") {
                    dup_widgets = true;
                    continue;
                }
                if nd.name(b"Subtype") == Some(b"Popup") {
                    continue;
                }
                nd.remove(b"Popup");
                nd.remove(b"Parent");
                nd.set("P", me);
                // Two pages claiming one annotation name would confuse readers and links alike.
                let (nm, _) = super::annots::stamp();
                nd.set("NM", Obj::Str(nm.into_bytes()));
                let new = match a.as_ref().and_then(|r| copies.get(&r)).copied() {
                    Some(r) => {
                        c.objs.insert(r, Obj::Dict(nd));
                        r
                    }
                    None => c.add(Obj::Dict(nd)),
                };
                if let Some(old) = a.as_ref() {
                    dup_copies.insert(old, new);
                }
                list.push(Obj::Ref(new));
            }
        }
        // A reply's /IRT follows its annotation's copy; one that names an annotation not copied
        // here would point into the page it came from, so it goes.
        for (_, new) in dup_copies.clone() {
            let Some(Obj::Dict(mut nd)) = c.objs.get(&new).cloned() else { continue };
            if let Some(Obj::Ref(t)) = nd.get(b"IRT") {
                match dup_copies.get(t) {
                    Some(r) => nd.set("IRT", Obj::Ref(*r)),
                    None => {
                        nd.remove(b"IRT");
                    }
                }
                c.objs.insert(new, Obj::Dict(nd));
            }
        }
        if list.is_empty() {
            pd.remove(b"Annots");
        } else {
            pd.set("Annots", Obj::Array(list));
        }
        pd.set("Type", Obj::name(b"Page"));
        pd.set("Parent", pages_root);
        c.objs.insert(me, Obj::Dict(pd));
        first_page_of.entry(p.source).or_insert(me);
        kids.push(Obj::Ref(me));
    }
    if dup_widgets {
        warnings.push("form fields on duplicated pages appear on the first copy only".into());
    }
    // A destination into a page left out points here, its array otherwise intact.
    let clamp = kids.first().and_then(|o| o.as_ref());
    let mut pages = Dict::new();
    pages.set("Type", Obj::name(b"Pages"));
    pages.set("Count", Obj::Int(kids.len() as i64));
    pages.set("Kids", Obj::Array(kids));
    c.objs.insert(pages_root, Obj::Dict(pages));

    let mut catalog = Dict::new();
    catalog.set("Type", Obj::name(b"Catalog"));
    catalog.set("Pages", pages_root);
    let cats: Vec<Dict> = d.sources.iter().map(|s| d.get_dict(s.root()).unwrap_or_default()).collect();

    // Outline.
    let mut top = Vec::new();
    if !matches!(o.outline, OutlineMode::None) {
        // An edited outline is the whole outline: it already holds what it kept of the others.
        let n = if d.st.outline_set { 1 } else { d.sources.len() };
        for s in 0..n {
            let first = d.dget(&cats[s], b"Outlines").and_then(|ol| ol.as_dict().and_then(|x| x.get(b"First")).and_then(|f| f.as_ref()));
            let mut budget = 200_000;
            let items = read_outline(&mut c, s, first, 0, &mut HashSet::new(), &mut budget);
            match &o.outline {
                OutlineMode::Files(names) if !d.st.outline_set => {
                    let Some(&fp) = first_page_of.get(&s) else { continue };
                    let title = names.get(s).cloned().unwrap_or_else(|| format!("Document {}", s + 1));
                    top.push(OItem { title: Obj::Str(encode_text(&title)), target: Some((b"Dest".to_vec(), Obj::Array(vec![Obj::Ref(fp), Obj::name(b"Fit")]))), open: false, extra: vec![], children: items });
                }
                _ => top.extend(items),
            }
        }
    }
    if !top.is_empty() {
        let root = c.add(Obj::Null);
        let n = visible(&top);
        let mut od = Dict::new();
        od.set("Type", Obj::name(b"Outlines"));
        if let Some((f, l)) = write_outline(&mut c, top, root) {
            od.set("First", f);
            od.set("Last", l);
            od.set("Count", Obj::Int(n));
        }
        c.objs.insert(root, Obj::Dict(od));
        catalog.set("Outlines", root);
    }

    // Form fields with widgets on kept pages.
    if o.forms {
        let mut fields = Vec::new();
        let mut form = Dict::new();
        let mut names = HashSet::new();
        let mut xfa = false;
        let mut calc: Vec<Obj> = Vec::new();
        let mut dr_sources = 0usize;
        let mut first_dr: Option<Obj> = None;
        let mut merged_dr = Dict::new();
        let mut merged_fonts = Dict::new();
        for s in 0..d.sources.len() {
            let Some(Obj::Dict(af)) = d.dget(&cats[s], b"AcroForm") else { continue };
            xfa |= af.has(b"XFA");
            let kept: HashSet<Ref> = c.srcs[s].annot_page.iter().filter(|(_, p)| c.srcs[s].kept.contains(p)).map(|(a, _)| *a).collect();
            let top_fields: Vec<Ref> = d.dget(&af, b"Fields").and_then(|f| f.as_array().cloned()).unwrap_or_default().iter().filter_map(|x| x.as_ref()).collect();
            let whole = d.st.pages.is_none() && d.sources.len() == 1;
            let kept_fields: Vec<Ref> = top_fields.into_iter().filter(|&f| whole || field_has(d, f, &kept, 0)).collect();
            // Merge /DR resources across every form source (not just the first) and remap
            // conflicting /Font resource names so later sources' fields keep their fonts.
            let mut font_remap: HashMap<Vec<u8>, Vec<u8>> = HashMap::new();
            if let Some(raw_dr) = af.get(b"DR") {
                if first_dr.is_none() {
                    first_dr = Some(raw_dr.clone());
                }
                dr_sources += 1;
                if let Some(Obj::Dict(dr)) = d.dget(&af, b"DR") {
                    if let Some(Obj::Dict(fonts)) = d.dget(&dr, b"Font") {
                        let own_names: HashSet<&[u8]> = fonts.0.iter().map(|(k, _)| k.as_slice()).collect();
                        for (k, v) in &fonts.0 {
                            match merged_fonts.get(k) {
                                None => {
                                    merged_fonts.set(k.clone(), v.clone());
                                }
                                Some(existing) if existing == v => {}
                                Some(_) => {
                                    let base = String::from_utf8_lossy(k);
                                    let mut n = 2usize;
                                    let new_k = loop {
                                        let cand = format!("{base}_{n}").into_bytes();
                                        if !merged_fonts.has(&cand) && !own_names.contains(cand.as_slice()) {
                                            break cand;
                                        }
                                        n += 1;
                                    };
                                    merged_fonts.set(new_k.clone(), v.clone());
                                    font_remap.insert(k.clone(), new_k);
                                }
                            }
                        }
                    }
                    for (k, v) in &dr.0 {
                        if k == b"Font" {
                            continue;
                        }
                        if let Obj::Dict(sub) = d.resolve(v) {
                            let mut dst = merged_dr.get(k).and_then(|o| o.as_dict().cloned()).unwrap_or_default();
                            for (sk, sv) in sub.0 {
                                if !dst.has(&sk) {
                                    dst.set(sk, sv);
                                }
                            }
                            merged_dr.set(k.clone(), Obj::Dict(dst));
                        } else if !merged_dr.has(k) {
                            merged_dr.set(k.clone(), v.clone());
                        }
                    }
                }
            }
            let src_da: Option<Vec<u8>> = d.dget(&af, b"DA").and_then(|v| match v {
                Obj::Str(s) => Some(rewrite_da_fonts(&s, &font_remap).unwrap_or(s)),
                _ => None,
            });
            if !form.has(b"DA")
                && let Some(da) = &src_da
            {
                form.set("DA", Obj::Str(da.clone()));
            }
            for k in [b"Q".as_slice(), b"NeedAppearances", b"AA", b"SigFlags"] {
                if !form.has(k)
                    && let Some(v) = af.get(k)
                {
                    form.set(k, v.clone());
                }
            }
            if let Some(Obj::Array(order)) = d.dget(&af, b"CO") {
                calc.extend(order);
            }
            let form_da = form.get(b"DA").and_then(|v| match v {
                Obj::Str(s) => Some(s.as_slice()),
                _ => None,
            });
            let inherited_da = src_da.as_deref().filter(|&sda| form_da != Some(sda));
            let mut da_seen = HashSet::new();
            for f in kept_fields {
                // The same name in two merged files would make them one field: rename.
                if let Some(mut fd) = d.get_dict(f)
                    && let Some(Obj::Str(t)) = fd.get(b"T").cloned()
                {
                    let base = decode_text(&t);
                    let mut name = base.clone();
                    let mut n = 2;
                    while !names.insert(name.clone()) {
                        name = format!("{base}_{n}");
                        n += 1;
                    }
                    if name != base {
                        fd.set("T", Obj::Str(encode_text(&name)));
                        c.objs.insert(f, Obj::Dict(fd));
                    }
                }
                if !font_remap.is_empty() || inherited_da.is_some() {
                    rewrite_field_da(&mut c, f, &font_remap, inherited_da, 0, &mut da_seen);
                }
                fields.push(Obj::Ref(f));
            }
        }
        if xfa {
            warnings.push("XFA form data is not carried over; the AcroForm fields are".into());
        }
        if !fields.is_empty() {
            if dr_sources <= 1 {
                if let Some(dr) = first_dr {
                    form.set("DR", dr);
                }
            } else {
                if !merged_fonts.0.is_empty() {
                    merged_dr.set("Font", Obj::Dict(merged_fonts));
                }
                if !merged_dr.0.is_empty() {
                    form.set("DR", Obj::Dict(merged_dr));
                }
            }
            // The calculation order keeps only fields still in the output (a field whose pages
            // went is gone; pointing at it would leave a dangling reference).
            let mut included = HashSet::new();
            for f in &fields {
                field_refs(d, f, &mut included, 0);
            }
            let mut seen = HashSet::new();
            calc.retain(|f| f.as_ref().is_some_and(|r| included.contains(&r) && seen.insert(r)));
            if !calc.is_empty() {
                form.set("CO", Obj::Array(calc));
            }
            form.set("Fields", Obj::Array(fields));
            catalog.set("AcroForm", Obj::Dict(form));
        }
    }

    // Layers, with the default configuration that hides what /OFF names (a renderer reads no
    // visibility without it). Each group keeps its own /Usage, and mutually-exclusive /RBGroups
    // are preserved across reassembly.
    let (mut ocgs, mut on, mut off, mut locked, mut order, mut rbgroups) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut base_state: Option<Vec<u8>> = None;
    for cat in &cats {
        let Some(Obj::Dict(ocp)) = d.dget(cat, b"OCProperties") else { continue };
        if let Some(Obj::Array(g)) = d.dget(&ocp, b"OCGs") {
            for x in g {
                if !ocgs.contains(&x) {
                    ocgs.push(x);
                }
            }
        }
        if let Some(Obj::Dict(dd)) = d.dget(&ocp, b"D") {
            if let Some(n) = dd.name(b"BaseState") {
                base_state.get_or_insert_with(|| n.to_vec());
            }
            for (key, to) in [(b"ON".as_slice(), &mut on), (b"OFF", &mut off), (b"Locked", &mut locked), (b"Order", &mut order)] {
                if let Some(Obj::Array(a)) = d.dget(&dd, key) {
                    to.extend(a);
                }
            }
            if let Some(Obj::Array(groups)) = d.dget(&dd, b"RBGroups") {
                for g in groups {
                    if let Obj::Array(members) = d.resolve(&g)
                        && !members.is_empty()
                    {
                        rbgroups.push(Obj::Array(members));
                    }
                }
            }
        }
    }
    if !ocgs.is_empty() {
        let unique = |v: &mut Vec<Obj>| {
            let mut seen = Vec::new();
            v.retain(|o| {
                if seen.contains(o) {
                    false
                } else {
                    seen.push(o.clone());
                    true
                }
            });
        };
        for v in [&mut on, &mut off, &mut locked, &mut order, &mut rbgroups] {
            unique(v);
        }
        let mut dd = Dict::new();
        dd.set("BaseState", Obj::Name(base_state.unwrap_or_else(|| b"ON".to_vec())));
        dd.set("ON", Obj::Array(on));
        dd.set("OFF", Obj::Array(off));
        if !locked.is_empty() {
            dd.set("Locked", Obj::Array(locked));
        }
        if !order.is_empty() {
            dd.set("Order", Obj::Array(order));
        }
        if !rbgroups.is_empty() {
            dd.set("RBGroups", Obj::Array(rbgroups));
        }
        let mut ocp = Dict::new();
        ocp.set("OCGs", Obj::Array(ocgs));
        ocp.set("D", Obj::Dict(dd));
        catalog.set("OCProperties", Obj::Dict(ocp));
    }

    // Attachments.
    let mut embedded: Vec<(Vec<u8>, Obj)> = Vec::new();
    if o.attachments {
        for cat in &cats {
            let Some(Obj::Dict(n)) = d.dget(cat, b"Names") else { continue };
            let Some(tree) = n.get(b"EmbeddedFiles") else { continue };
            let mut v = Vec::new();
            c.name_tree(tree, &mut v);
            for (k, val) in v {
                let mut key = k.clone();
                let mut i = 2;
                while embedded.iter().any(|(e, _)| *e == key) {
                    key = [k.as_slice(), format!(" ({i})").as_bytes()].concat();
                    i += 1;
                }
                embedded.push((key, val));
            }
        }
    }

    let m = o.metadata_from.min(d.sources.len() - 1);

    // Page labels: each kept page's own label, the runs of pages kept together kept so.
    let per_source: Vec<Vec<LabelRange>> = cats.iter().map(|cat| label_ranges(d, cat)).collect();
    let mut label_entries: Vec<(i64, Obj)> = Vec::new();
    let mut current: Option<LabelGroup> = None;
    for (i, p) in picks.iter().enumerate() {
        let label = per_source.get(p.source).and_then(|r| label_at(r, p.page));
        match (label, &mut current) {
            (Some((style, prefix, num)), Some(cur)) if cur.1 == style && cur.2 == prefix && cur.4 == num => cur.4 += 1,
            (Some((style, prefix, num)), _) => {
                flush_label(&mut label_entries, &mut current);
                current = Some((i, style, prefix, num, num + 1));
            }
            (None, _) => flush_label(&mut label_entries, &mut current),
        }
    }
    flush_label(&mut label_entries, &mut current);
    if let Some((first, _)) = label_entries.first()
        && *first > 0
    {
        // ISO 32000-1 12.4.2: the tree must start at page 0.
        let mut sd = Dict::new();
        sd.set("S", Obj::name(b"D"));
        label_entries.insert(0, (0, Obj::Dict(sd)));
    }
    if !label_entries.is_empty() {
        let root = crate::pdf::trees::build_number_tree(label_entries, &mut |o| c.add(o));
        catalog.set("PageLabels", root);
    }

    // The open action, its page remapped (or dropped when that page isn't kept).
    if let Some(action) = cats[m].get(b"OpenAction").and_then(|o| remap_open_action(&mut c, m, o, &out_of)) {
        catalog.set("OpenAction", action);
    }
    // The catalog's document-level scripts (will close, save, print...): carried as stored, so
    // every action and stream they name is reachable from the new catalog and renumbered by the
    // writer (`FullMap`), as a destination's page is clamped when that page went.
    if let Some(Obj::Dict(aa)) = d.dget(&cats[m], b"AA") {
        catalog.set("AA", Obj::Dict(aa));
    }
    // A certification is part of the document's identity; a rewrite keeps it as stored (whether
    // an edit leaves it valid is the signer's call, as with form filling).
    if let Some(perms) = cats[m].get(b"Perms") {
        catalog.set("Perms", perms.clone());
    }

    // Named destinations, their pages remapped, kept beside the embedded files.
    let mut dest_entries: Vec<(Vec<u8>, Obj)> = Vec::new();
    for s in 0..d.sources.len() {
        let mut raw: Vec<(Vec<u8>, Obj)> = Vec::new();
        if let Some(names) = d.dget(&cats[s], b"Names").and_then(|o| o.as_dict().cloned())
            && let Some(tree) = names.get(b"Dests")
        {
            raw.extend(crate::pdf::trees::read_name_tree_obj(d, tree));
        }
        if let Some(legacy) = d.dget(&cats[s], b"Dests").and_then(|o| o.as_dict().cloned()) {
            raw.extend(legacy.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        for (key, value) in raw {
            if dest_entries.iter().any(|(k, _)| *k == key) {
                continue;
            }
            let Some(mapped) = remap_dest(&mut c, s, &value, &out_of) else { continue };
            dest_entries.push((key, Obj::Array(mapped)));
        }
    }

    // The scripts a document registers by name: the same entries, in the same order, from every
    // source (a name two sources use is kept with a suffix so neither script is lost). Their
    // actions stay as stored; the writer renumbers every action and stream they name.
    let mut scripts: Vec<(Vec<u8>, Obj)> = Vec::new();
    for cat in &cats {
        let Some(Obj::Dict(n)) = d.dget(cat, b"Names") else { continue };
        let Some(tree) = n.get(b"JavaScript") else { continue };
        let mut v = Vec::new();
        c.name_tree(tree, &mut v);
        for (k, val) in v {
            let mut key = k.clone();
            let mut i = 2;
            while scripts.iter().any(|(e, _)| *e == key) {
                key = [k.as_slice(), format!(" ({i})").as_bytes()].concat();
                i += 1;
            }
            scripts.push((key, val));
        }
    }

    if !embedded.is_empty() || !dest_entries.is_empty() || !scripts.is_empty() {
        let mut names = Dict::new();
        if !embedded.is_empty() {
            let root = crate::pdf::trees::build_name_tree(embedded, &mut |o| c.add(o));
            names.set("EmbeddedFiles", root);
        }
        if !dest_entries.is_empty() {
            let root = crate::pdf::trees::build_name_tree(dest_entries, &mut |o| c.add(o));
            names.set("Dests", root);
        }
        if !scripts.is_empty() {
            let root = crate::pdf::trees::build_name_tree(scripts, &mut |o| c.add(o));
            names.set("JavaScript", root);
        }
        catalog.set("Names", Obj::Dict(names));
    }
    // Metadata and viewer settings from one source.
    if cats.iter().any(|c| c.has(b"StructTreeRoot")) {
        warnings.push("the structure tree (tags for accessibility) is not carried over".into());
    }
    for k in [b"ViewerPreferences".as_slice(), b"PageLayout", b"Lang", b"Metadata"] {
        if let Some(v) = cats[m].get(k) {
            catalog.set(k, v.clone());
        }
    }
    // A merged presentation must keep the mode that plays it, even when it comes from a source
    // other than the metadata source: take `m`'s, else the first source that has one. `/Trans` and
    // `/Dur` are already carried on every kept page, so without this the timing would survive but
    // nothing would play it.
    let modes: Vec<(usize, Vec<u8>)> = (0..cats.len()).filter_map(|s| cats[s].name(b"PageMode").map(|n| (s, n.to_vec()))).collect();
    if let Some((from, mode)) = modes.iter().find(|(s, _)| *s == m).or_else(|| modes.first()).cloned()
        && (mode.as_slice() != b"UseOutlines" || catalog.has(b"Outlines"))
    {
        let distinct: std::collections::BTreeSet<&[u8]> = modes.iter().map(|(_, mode)| mode.as_slice()).collect();
        if distinct.len() > 1 {
            let all: Vec<String> = distinct.iter().map(|mode| String::from_utf8_lossy(mode).into_owned()).collect();
            warnings.push(format!("the sources ask for different page modes ({}); the result keeps {}", all.join(", "), String::from_utf8_lossy(&mode)));
        }
        if from != m
            && let Some(exit) = d.dget(&cats[from], b"ViewerPreferences").and_then(|o| o.as_dict().cloned()).and_then(|p| p.get(b"NonFullScreenPageMode").cloned())
        {
            // Full screen exits into the mode's own preference: carry it with the mode.
            let mut prefs = d.dget(&catalog, b"ViewerPreferences").and_then(|o| o.as_dict().cloned()).unwrap_or_default();
            prefs.set("NonFullScreenPageMode", exit);
            catalog.set("ViewerPreferences", Obj::Dict(prefs));
        }
        catalog.set("PageMode", Obj::name(&mode));
    }
    let info = if m == 0 { d.info_ref() } else { d.sources[m].trailer.info };
    let all_pages = c.srcs.iter().flat_map(|s| s.all.iter().copied()).collect();
    let root = c.add(Obj::Dict(catalog));
    Ok(Plan { objs: c.objs, drop, pages: all_pages, clamp, root, info, warnings })
}

/// A run of output pages with one label: where it starts, its style and prefix, its first
/// number, and the number the next page of the run takes.
type LabelGroup = (usize, Option<Vec<u8>>, Vec<u8>, i64, i64);

/// A page label range as read from a source's number tree.
struct LabelRange {
    start: i64,
    style: Option<Vec<u8>>,
    prefix: Vec<u8>,
    start_num: i64,
}

fn label_ranges(d: &EditDoc, cat: &Dict) -> Vec<LabelRange> {
    let Some(tree) = cat.get(b"PageLabels") else { return Vec::new() };
    let entries = crate::pdf::trees::read_number_tree_obj(d, tree);
    let mut map = std::collections::BTreeMap::new();
    for (start, value) in entries {
        let Some(v) = d.resolve(&value).as_dict().cloned() else { continue };
        let style = v.name(b"S").map(|n| n.to_vec());
        let prefix = match v.get(b"P") {
            Some(Obj::Str(p)) => p.clone(),
            _ => Vec::new(),
        };
        let start_num = v.get(b"St").and_then(|o| d.resolve(o).as_f64()).map(|n| n.max(1.0) as i64).unwrap_or(1);
        map.insert(start, LabelRange { start, style, prefix, start_num });
    }
    map.into_values().collect()
}

/// The label of a source page: its style, prefix and number, or `None` before the first range.
fn label_at(ranges: &[LabelRange], page: usize) -> Option<(Option<Vec<u8>>, Vec<u8>, i64)> {
    let r = ranges.iter().rev().find(|r| r.start <= page as i64)?;
    Some((r.style.clone(), r.prefix.clone(), r.start_num + (page as i64 - r.start)))
}

fn flush_label(entries: &mut Vec<(i64, Obj)>, cur: &mut Option<LabelGroup>) {
    let Some((start, style, prefix, num, _)) = cur.take() else { return };
    let mut sd = Dict::new();
    if let Some(s) = style {
        sd.set("S", Obj::name(&s));
    }
    if !prefix.is_empty() {
        sd.set("P", Obj::Str(prefix));
    }
    if num != 1 {
        sd.set("St", Obj::Int(num));
    }
    entries.push((start as i64, Obj::Dict(sd)));
}

/// A destination array with its page replaced by the output page showing that source page.
fn remap_dest(c: &mut Ctx, s: usize, dest: &Obj, out_of: &HashMap<Ref, Ref>) -> Option<Vec<Obj>> {
    let mut e = c.explicit(s, dest, 0)?;
    let page = match e.first()? {
        Obj::Ref(r) => *r,
        Obj::Int(i) if *i >= 0 => *c.d.source_pages(s).get(*i as usize)?,
        _ => return None,
    };
    let to = *out_of.get(&page)?;
    e[0] = Obj::Ref(to);
    Some(e)
}

/// The open action with its page remapped; `None` drops it (its page isn't kept).
fn remap_open_action(c: &mut Ctx, s: usize, o: &Obj, out_of: &HashMap<Ref, Ref>) -> Option<Obj> {
    match c.d.resolve(o) {
        Obj::Dict(a) => {
            if a.name(b"S") == Some(b"GoTo") {
                let target = a.get(b"D")?;
                let e = remap_dest(c, s, target, out_of)?;
                let mut na = a.clone();
                na.set("D", Obj::Array(e));
                Some(Obj::Dict(na))
            } else {
                Some(Obj::Dict(a))
            }
        }
        Obj::Array(a) => remap_dest(c, s, &Obj::Array(a), out_of).map(Obj::Array),
        Obj::Str(_) | Obj::Name(_) => remap_dest(c, s, o, out_of).map(Obj::Array),
        other => Some(other),
    }
}