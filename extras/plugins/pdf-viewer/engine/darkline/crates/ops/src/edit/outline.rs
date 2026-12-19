//! The outline (bookmarks) as a tree of entries: read from the edited document, and replaced
//! whole by [`Op::SetOutline`](super::Op::SetOutline), so every change (add, rename, move,
//! nest, retarget, generate) is one undoable value.
//!
//! The new tree is new objects (an incremental save appends them) linked as the spec says:
//! `/Parent`, `/Prev`, `/Next`, `/First`, `/Last`, and `/Count` (visible descendants,
//! negative for a closed entry). Destinations point at the source's page objects, so a later page
//! edit ([`super::assemble`]) carries them like any other outline.

use super::assemble::Ctx;
use super::{EditDoc, PageGeom};
use crate::pdf::{Dict, Obj, Ref};
use crate::util::{decode_text, encode_text};
use reader_core::Result;
use std::collections::{HashMap, HashSet};

/// Entries read at most (as the reader's outline).
const MAX_ENTRIES: usize = 20_000;

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Entry {
    pub title: String,
    pub target: Target,
    /// Shown with its children open (`/Count` positive).
    pub open: bool,
    pub children: Vec<Entry>,
    /// Colour and style (`/C`, `/F`), carried as the file had them.
    pub style: Vec<(Vec<u8>, Obj)>,
    /// The object it was read from (reports name entries by it); ignored when writing.
    pub id: Option<Ref>,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Target {
    #[default]
    None,
    /// A view of a page of the edited document (0-based): `left` and `top` in page space, `zoom`
    /// a factor; `None` leaves the viewer's.
    Page(View),
    Uri(String),
    /// A named destination (`/Dest (name)`).
    Named(String),
    /// The destination or action the file had (`/Dest` or `/A`, as stored: a named
    /// destination, another file, a named action), and the page it goes to, when one.
    Kept { key: Vec<u8>, value: Obj, page: Option<usize>, top: Option<f64> },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct View {
    pub page: usize,
    pub left: Option<f64>,
    pub top: Option<f64>,
    pub zoom: Option<f64>,
}

impl Entry {
    /// `/F` bit 2 (bold).
    pub fn bold(&self) -> bool {
        self.flag(2)
    }

    /// `/F` bit 1 (italic).
    pub fn italic(&self) -> bool {
        self.flag(1)
    }

    fn flag(&self, bit: i64) -> bool {
        self.style.iter().find(|(k, _)| k == b"F").and_then(|(_, v)| v.as_f64()).is_some_and(|f| (f as i64) & bit != 0)
    }

    /// `/C [r g b]`, 0..1.
    pub fn color(&self) -> Option<[f64; 3]> {
        let (_, v) = self.style.iter().find(|(k, _)| k == b"C")?;
        let a: Vec<f64> = v.as_array()?.iter().filter_map(|x| x.as_f64()).collect();
        match a.as_slice() {
            [r, g, b] => Some([*r, *g, *b]),
            _ => None,
        }
    }

    /// Write `/F` (`italic | bold << 1`) and `/C`, leaving the parts not named as they are.
    pub fn set_style(&mut self, bold: Option<bool>, italic: Option<bool>, color: Option<[f64; 3]>) {
        if bold.is_some() || italic.is_some() {
            let mut f = self.style.iter().find(|(k, _)| k == b"F").and_then(|(_, v)| v.as_f64()).unwrap_or(0.0) as i64;
            if let Some(b) = bold {
                f = (f & !2) | ((b as i64) << 1);
            }
            if let Some(i) = italic {
                f = (f & !1) | (i as i64);
            }
            self.style.retain(|(k, _)| k != b"F");
            if f != 0 {
                self.style.push((b"F".to_vec(), Obj::Int(f)));
            }
        }
        if let Some([r, g, b]) = color {
            self.style.retain(|(k, _)| k != b"C");
            self.style.push((b"C".to_vec(), Obj::Array(vec![Obj::Real(round(r.clamp(0.0, 1.0))), Obj::Real(round(g.clamp(0.0, 1.0))), Obj::Real(round(b.clamp(0.0, 1.0)))])));
        }
    }
}

impl Target {
    /// The page it goes to, when one (0-based).
    pub fn page(&self) -> Option<usize> {
        match self {
            Target::Page(v) => Some(v.page),
            Target::Kept { page, .. } => *page,
            _ => None,
        }
    }

    pub fn top(&self) -> Option<f64> {
        match self {
            Target::Page(v) => v.top,
            Target::Kept { top, .. } => *top,
            _ => None,
        }
    }
}

/// Every entry depth-first, with its depth (the order the reader's sidebar lists them in).
pub fn flatten(items: &[Entry]) -> Vec<(usize, &Entry)> {
    fn walk<'a>(items: &'a [Entry], depth: usize, out: &mut Vec<(usize, &'a Entry)>) {
        for e in items {
            out.push((depth, e));
            walk(&e.children, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(items, 0, &mut out);
    out
}

/// Entries for an outline the reader made (`reader_core::outline::generate`): each goes to its
/// heading's top, closed.
pub fn from_items(items: &[reader_core::OutlineItem]) -> Vec<Entry> {
    items
        .iter()
        .map(|i| Entry {
            title: i.title.clone(),
            target: i.page.map_or(Target::None, |page| Target::Page(View { page, left: None, top: i.top.map(|t| round(t as f64)), zoom: None })),
            children: from_items(&i.children),
            ..Default::default()
        })
        .collect()
}

/// The document's outline as it is shown: the first source's, every entry (also those whose
/// page an edit left out, as the reader lists them).
pub fn read(d: &EditDoc) -> Vec<Entry> {
    let Some(cat) = d.catalog() else { return Vec::new() };
    let Some(first) = d.dget(&cat, b"Outlines").and_then(|o| o.as_dict().and_then(|o| o.get(b"First")).and_then(|f| f.as_ref())) else { return Vec::new() };
    let mut pages: HashMap<Ref, usize> = HashMap::new();
    for (i, p) in d.pages().into_iter().enumerate() {
        pages.entry(p).or_insert(i);
    }
    let mut r = Reader { c: Ctx::new(d), pages, seen: HashSet::new(), left: MAX_ENTRIES };
    r.list(Some(first), 0)
}

struct Reader<'a> {
    c: Ctx<'a>,
    pages: HashMap<Ref, usize>,
    seen: HashSet<Ref>,
    left: usize,
}

impl Reader<'_> {
    fn list(&mut self, first: Option<Ref>, depth: usize) -> Vec<Entry> {
        let mut out = Vec::new();
        let mut cur = first;
        while let Some(r) = cur {
            if depth > 64 || self.left == 0 || !self.seen.insert(r) {
                break;
            }
            self.left -= 1;
            let Some(item) = self.c.d.get_dict(r) else { break };
            let d = self.c.d;
            let title = match d.dget(&item, b"Title") {
                Some(Obj::Str(s)) => decode_text(&s),
                _ => String::new(),
            };
            let target = self.target(&item);
            let open = item.get(b"Count").and_then(|n| d.resolve(n).as_f64()).is_some_and(|n| n > 0.0);
            let style = [b"C".as_slice(), b"F"].iter().filter_map(|k| item.get(k).map(|v| (k.to_vec(), d.resolve(v)))).collect();
            let children = self.list(item.get(b"First").and_then(|f| f.as_ref()), depth + 1);
            out.push(Entry { title, target, open, children, style, id: Some(r) });
            cur = item.get(b"Next").and_then(|n| n.as_ref());
        }
        out
    }

    fn target(&mut self, item: &Dict) -> Target {
        let d = self.c.d;
        if let Some(Obj::Dict(a)) = d.dget(item, b"A")
            && a.name(b"S") == Some(b"URI")
            && let Some(Obj::Str(u)) = d.dget(&a, b"URI")
        {
            return Target::Uri(String::from_utf8_lossy(&u).into_owned());
        }
        // A name or string is a named destination, written back as it was (an explicit array is
        // read below, and an action kept whole).
        if let Some(v) = item.get(b"Dest") {
            match d.resolve(v) {
                Obj::Str(s) => return Target::Named(decode_text(&s)),
                Obj::Name(n) => return Target::Named(String::from_utf8_lossy(&n).into_owned()),
                _ => {}
            }
        }
        let Some((key, value)) = [b"Dest".as_slice(), b"A"].iter().find_map(|k| item.get(k).map(|v| (k.to_vec(), v.clone()))) else { return Target::None };
        let (page, top) = match self.c.target(0, item) {
            Some(Some((p, e))) => match self.pages.get(&p) {
                Some(&i) => (Some(i), dest_top(d, p, &e)),
                None => (None, None),
            },
            _ => (None, None),
        };
        Target::Kept { key, value, page, top }
    }
}

/// The top an explicit destination names, in page space.
fn dest_top(d: &EditDoc, page: Ref, e: &[Obj]) -> Option<f64> {
    let num = |i: usize| e.get(i).map(|o| d.resolve(o)).and_then(|o| o.as_f64());
    let (left, top) = match e.get(1).and_then(|k| k.as_name()) {
        Some(b"XYZ") => (num(2), num(3)?),
        Some(b"FitH" | b"FitBH") => (None, num(2)?),
        Some(b"FitR") => (num(2), num(5)?),
        _ => return None,
    };
    let p = PageGeom::of(d, page).to_page() * kurbo::Point::new(left.unwrap_or(0.0), top);
    Some(round(p.y.max(0.0)))
}

fn round(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

// ---- Changing a tree by its rows (the sidebar's flat list, depth-first) ----

/// Where row `flat` is: child indices from the top.
pub fn path(items: &[Entry], flat: usize) -> Option<Vec<usize>> {
    fn walk(items: &[Entry], left: &mut usize, at: &mut Vec<usize>) -> bool {
        for (i, e) in items.iter().enumerate() {
            at.push(i);
            if *left == 0 {
                return true;
            }
            *left -= 1;
            if walk(&e.children, left, at) {
                return true;
            }
            at.pop();
        }
        false
    }
    let (mut left, mut at) = (flat, Vec::new());
    walk(items, &mut left, &mut at).then_some(at)
}

/// The entry at a path.
pub fn at_mut<'a>(items: &'a mut [Entry], path: &[usize]) -> Option<&'a mut Entry> {
    let (first, rest) = path.split_first()?;
    let e = items.get_mut(*first)?;
    if rest.is_empty() { Some(e) } else { at_mut(&mut e.children, rest) }
}

/// The list a path's entry is in.
fn siblings_mut<'a>(items: &'a mut Vec<Entry>, path: &[usize]) -> Option<&'a mut Vec<Entry>> {
    match path.split_last()?.1 {
        [] => Some(items),
        parent => at_mut(items, parent).map(|p| &mut p.children),
    }
}

/// Take row `flat` out, with its children.
pub fn remove(items: &mut Vec<Entry>, flat: usize) -> Option<Entry> {
    let p = path(items, flat)?;
    let list = siblings_mut(items, &p)?;
    Some(list.remove(*p.last()?))
}

/// Put `e` where row `flat` is now (at the end for `flat` past the last), nested by its
/// neighbours: the first child of the row above when the row below is that row's child, else
/// that row's next sibling.
pub fn insert(items: &mut Vec<Entry>, flat: usize, e: Entry) {
    let flat = flat.min(flatten(items).len());
    let above = flat.checked_sub(1).and_then(|f| path(items, f));
    let below = path(items, flat);
    match (above, below) {
        (Some(a), Some(b)) if b.len() > a.len() => {
            if let Some(parent) = at_mut(items, &a) {
                parent.children.insert(0, e);
            }
        }
        (Some(a), _) => {
            let i = *a.last().unwrap();
            if let Some(list) = siblings_mut(items, &a) {
                list.insert(i + 1, e);
            }
        }
        (None, _) => items.insert(0, e),
    }
}

/// Rows under row `flat` (its children's rows, all the way down).
fn rows_under(e: &Entry) -> usize {
    e.children.iter().map(|c| 1 + rows_under(c)).sum()
}

/// A drop between two rows as listed (folded entries hide their children): row `from` and its
/// children land after `above`, or become its first child when `below` is listed as one;
/// first of all with no `above`. Returns its row then; none when it would land inside itself.
pub fn move_between(items: &mut Vec<Entry>, from: usize, above: Option<usize>, below: Option<usize>) -> Option<usize> {
    let fp = path(items, from)?;
    let k = 1 + rows_under(at_mut(items, &fp)?);
    let inside = |r: usize| r >= from && r < from + k;
    if above.is_some_and(inside) || below.is_some_and(|b| inside(b) && b != from) {
        return None;
    }
    let first_child = match (above, below) {
        (Some(a), Some(b)) => path(items, b)?.len() > path(items, a)?.len(),
        _ => false,
    };
    let above = match above {
        Some(a) => Some(path(items, a)?),
        None => None,
    };
    // Paths after `from` in its own list shift up by one when it's taken out.
    let above = above.map(|mut ap| {
        let n = fp.len();
        if ap.len() >= n && ap[..n - 1] == fp[..n - 1] && ap[n - 1] > fp[n - 1] {
            ap[n - 1] -= 1;
        }
        ap
    });
    let e = remove(items, from)?;
    let to = match above {
        None => {
            items.insert(0, e);
            vec![0]
        }
        Some(ap) if first_child => {
            at_mut(items, &ap)?.children.insert(0, e);
            let mut ap = ap;
            ap.push(0);
            ap
        }
        Some(mut ap) => {
            let i = *ap.last()?;
            siblings_mut(items, &ap)?.insert(i + 1, e);
            *ap.last_mut()? = i + 1;
            ap
        }
    };
    Some(flat_of(items, &to))
}

/// The row of the entry at `path`.
fn flat_of(items: &[Entry], path: &[usize]) -> usize {
    let mut row = 0;
    let mut list = items;
    for (lvl, &i) in path.iter().enumerate() {
        row += list[..i].iter().map(|e| 1 + rows_under(e)).sum::<usize>();
        if lvl + 1 < path.len() {
            row += 1;
            list = &list[i].children;
        }
    }
    row
}

/// Row `flat` becomes the last child of the entry above it at its level. False at the top of
/// its list.
pub fn indent(items: &mut Vec<Entry>, flat: usize) -> bool {
    let Some(p) = path(items, flat) else { return false };
    let i = *p.last().unwrap();
    if i == 0 {
        return false;
    }
    let Some(list) = siblings_mut(items, &p) else { return false };
    let e = list.remove(i);
    let prev = &mut list[i - 1];
    // Its new parent shows it.
    prev.open = prev.open || prev.children.is_empty();
    prev.children.push(e);
    true
}

/// Row `flat` moves out a level, after its parent; the entries after it at its level become its
/// children, so the rows keep their order. False at the top level.
pub fn outdent(items: &mut Vec<Entry>, flat: usize) -> bool {
    let Some(p) = path(items, flat) else { return false };
    if p.len() < 2 {
        return false;
    }
    let (i, parent) = (p[p.len() - 1], &p[..p.len() - 1]);
    let Some(par) = at_mut(items, parent) else { return false };
    let after = par.children.split_off(i + 1);
    let mut e = par.children.remove(i);
    e.open = e.open || (e.children.is_empty() && !after.is_empty());
    e.children.extend(after);
    let pi = parent[parent.len() - 1];
    let Some(list) = siblings_mut(items, parent) else { return false };
    list.insert(pi + 1, e);
    true
}

/// The visible entries under these (open ones show their children).
fn visible(items: &[Entry]) -> i64 {
    items.iter().map(|e| 1 + if e.open { visible(&e.children) } else { 0 }).sum()
}

/// Replace the outline with `items` (none removes it).
pub(crate) fn set(d: &mut EditDoc, items: &[Entry]) -> Result<()> {
    let root = d.root().ok_or_else(|| reader_core::Error::new(reader_core::ErrorKind::Unsupported, "the document has no catalog"))?;
    let mut cat = d.get_dict(root).unwrap_or_default();
    // The tree an earlier edit made goes (it isn't written); the file's own stays, unreachable.
    let mut old = Vec::new();
    if let Some(Obj::Ref(r)) = cat.get(b"Outlines") {
        collect_new(d, *r, &mut old, 0);
    }
    let n = d.page_count();
    for (_, e) in flatten(items) {
        if let Target::Page(v) = &e.target
            && v.page >= n
        {
            return Err(reader_core::Error::page(v.page, n));
        }
    }
    let mut w = Writer { d };
    if items.is_empty() {
        cat.remove(b"Outlines");
    } else {
        let top = w.d.add(Obj::Null);
        let mut od = Dict::new();
        od.set("Type", Obj::name(b"Outlines"));
        let (f, l) = w.list(items, top)?;
        od.set("First", f);
        od.set("Last", l);
        od.set("Count", Obj::Int(visible(items)));
        w.d.set(top, Obj::Dict(od));
        cat.set("Outlines", top);
    }
    for r in old {
        d.st.objs.remove(&r);
    }
    d.set(root, Obj::Dict(cat));
    d.st.outline_set = true;
    Ok(())
}

fn collect_new(d: &EditDoc, r: Ref, out: &mut Vec<Ref>, depth: usize) {
    if !r.is_new() || depth > 64 || out.contains(&r) {
        return;
    }
    out.push(r);
    let Some(item) = d.get_dict(r) else { return };
    let mut next = item.get(b"First").and_then(|f| f.as_ref());
    while let Some(k) = next {
        if out.contains(&k) {
            break;
        }
        collect_new(d, k, out, depth + 1);
        next = d.get_dict(k).and_then(|x| x.get(b"Next").and_then(|n| n.as_ref()));
    }
}

struct Writer<'a> {
    d: &'a mut EditDoc,
}

impl Writer<'_> {
    fn list(&mut self, items: &[Entry], parent: Ref) -> Result<(Ref, Ref)> {
        let ids: Vec<Ref> = items.iter().map(|_| self.d.add(Obj::Null)).collect();
        for (i, e) in items.iter().enumerate() {
            let mut o = Dict::new();
            o.set("Title", Obj::Str(encode_text(&e.title)));
            o.set("Parent", parent);
            if i > 0 {
                o.set("Prev", ids[i - 1]);
            }
            if i + 1 < ids.len() {
                o.set("Next", ids[i + 1]);
            }
            match &e.target {
                Target::None => {}
                Target::Page(v) => {
                    let dest = self.dest(v)?;
                    o.set("Dest", dest);
                }
                Target::Uri(u) => {
                    let mut a = Dict::new();
                    a.set("S", Obj::name(b"URI"));
                    a.set("URI", Obj::Str(u.as_bytes().to_vec()));
                    o.set("A", Obj::Dict(a));
                }
                Target::Named(name) => o.set("Dest", Obj::Str(encode_text(name))),
                Target::Kept { key, value, .. } => o.set(key, value.clone()),
            }
            if !e.children.is_empty() {
                let (f, l) = self.list(&e.children, ids[i])?;
                o.set("First", f);
                o.set("Last", l);
                let n = visible(&e.children);
                o.set("Count", Obj::Int(if e.open { n } else { -n }));
            }
            for (k, v) in &e.style {
                o.set(k, v.clone());
            }
            self.d.set(ids[i], Obj::Dict(o));
        }
        Ok((ids[0], *ids.last().unwrap()))
    }

    /// `[page /XYZ left top zoom]` in the page's user space.
    fn dest(&self, v: &View) -> Result<Obj> {
        let page = self.d.page(v.page)?;
        let inv = PageGeom::of(self.d, page).to_page().inverse();
        let p = inv * kurbo::Point::new(v.left.unwrap_or(0.0), v.top.unwrap_or(0.0));
        let num = |x: Option<f64>, u: f64| x.map_or(Obj::Null, |_| Obj::Real(round(u)));
        let zoom = v.zoom.filter(|z| *z > 0.0).map_or(Obj::Null, Obj::Real);
        Ok(Obj::Array(vec![Obj::Ref(page), Obj::name(b"XYZ"), num(v.left, p.x), num(v.top, p.y), zoom]))
    }
}