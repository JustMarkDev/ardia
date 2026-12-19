//! A tagged PDF's structure tree, for its headings (`H1`-`H6`, `H`).

use super::strings::decode_text_string;
use crate::backend::StructHeading;
use hayro_interpret::hayro_syntax::Pdf;
use hayro_interpret::hayro_syntax::object::{Array, Dict, MaybeRef, Name, Object, ObjRef, ObjectIdentifier, String as PdfString};
use hayro_interpret::hayro_syntax::xref::XRef;
use std::collections::HashMap;

/// Elements visited at most (a huge tree is cut short rather than read for seconds).
const MAX_ELEMENTS: usize = 1_000_000;

struct Ctx<'a> {
    pages: HashMap<ObjRef, usize>,
    roles: Option<Dict<'a>>,
    out: Vec<StructHeading>,
    seen: usize,
}

pub(crate) fn headings(pdf: &Pdf) -> Vec<StructHeading> {
    let xref = pdf.xref();
    let Some(root) = xref.get::<Dict<'_>>(xref.root_id()) else { return Vec::new() };
    let Some(tree) = root.get::<Dict<'_>>(b"StructTreeRoot") else { return Vec::new() };
    let pages = pdf.pages().iter().enumerate().filter_map(|(i, p)| p.raw().obj_id().map(|id| (ObjRef::from(id), i))).collect();
    let mut ctx = Ctx { pages, roles: tree.get::<Dict<'_>>(b"RoleMap"), out: Vec::new(), seen: 0 };
    kids(&mut ctx, &tree, None, None, 0);
    ctx.out
}

/// The headings on page `page` (0-based), found from its marked content up: the page's
/// /StructParents in the tree's /ParentTree gives the element behind each marked-content id, and an
/// element's /P chain its heading, if any. A page's headings without walking the whole tree (the
/// PDF Reference's has 367,000 elements: 150 ms).
pub(crate) fn page_headings(pdf: &Pdf, page: usize) -> Vec<StructHeading> {
    let xref = pdf.xref();
    let Some(root) = xref.get::<Dict<'_>>(xref.root_id()) else { return Vec::new() };
    let Some(tree) = root.get::<Dict<'_>>(b"StructTreeRoot") else { return Vec::new() };
    let Some(key) = pdf.pages().get(page).and_then(|p| p.raw().get::<i64>(b"StructParents")) else { return Vec::new() };
    let Some(elems) = tree.get::<Dict<'_>>(b"ParentTree").and_then(|t| number(xref, &t, key, 0)) else { return Vec::new() };
    let roles = tree.get::<Dict<'_>>(b"RoleMap");
    let mut out: Vec<(ObjectIdentifier, StructHeading)> = Vec::new();
    let mut memo = HashMap::new();
    for (mcid, e) in elems.iter::<Object<'_>>().enumerate().take(MAX_ELEMENTS) {
        let Object::Dict(d) = e else { continue };
        let Some(Some((id, l))) = heading_above(xref, &d, root.get_ref(b"StructTreeRoot"), roles.as_ref(), &mut memo, 0) else { continue };
        match out.iter_mut().find(|(i, _)| *i == id) {
            Some((_, s)) => s.mcids.push(mcid as i32),
            None => {
                let text = xref.get::<Dict<'_>>(id).and_then(|h| heading_text(&h));
                out.push((id, StructHeading { level: l, page: Some(page), mcids: vec![mcid as i32], text }));
            }
        }
    }
    out.into_iter().map(|(_, h)| h).collect()
}

/// The outermost heading element `d` is in, itself included (a heading inside a heading is part
/// of it, as the walk reads it): its object and level. None when `d` isn't in the tree (no /P
/// chain up to the root: the 1040 has headings the tree doesn't hold, which the walk never
/// meets). Each element is answered once a call (`memo`): a page's marked content shares its
/// ancestors.
///
/// A parent is read afresh from its reference, `tree` the root's: read through its child, an
/// object in the object stream the child came from is taken for a cycle and not read (NASA's
/// slides: every element's chain broke at the root, so none was a heading).
type Above = Option<Option<(ObjectIdentifier, u8)>>;
fn heading_above(xref: &XRef, d: &Dict<'_>, tree: Option<ObjRef>, roles: Option<&Dict<'_>>, memo: &mut HashMap<ObjectIdentifier, Above>, depth: usize) -> Above {
    let id = d.obj_id();
    if let Some(r) = id.and_then(|id| memo.get(&id)) {
        return *r;
    }
    let p = match d.get_ref(b"P") {
        Some(r) if Some(r) == tree => None,
        Some(r) => xref.get::<Dict<'_>>(r.into()),
        None => d.get::<Dict<'_>>(b"P"),
    };
    let root = d.get_ref(b"P").is_some_and(|r| Some(r) == tree) || p.as_ref().is_some_and(|p| p.get::<Name<'_>>(b"Type").is_some_and(|t| t.as_ref() == b"StructTreeRoot"));
    let above = match p {
        _ if root => Some(None),
        Some(p) if depth < 32 => heading_above(xref, &p, tree, roles, memo, depth + 1),
        _ => None,
    };
    let r = above.map(|a| {
        a.or_else(|| {
            let s = d.get::<Name<'_>>(b"S").map(|n| standard(roles, n.as_ref())).unwrap_or_default();
            level(&s).zip(id).map(|(l, id)| (id, l))
        })
    });
    if let Some(id) = id {
        memo.insert(id, r);
    }
    r
}

/// Key `key`'s value in number tree `node`, an array (a page's elements by marked-content id).
/// Only that value is read: the others stay unread references.
fn number<'a>(xref: &'a XRef, node: &Dict<'a>, key: i64, depth: usize) -> Option<Array<'a>> {
    if depth > 32 {
        return None;
    }
    if let Some(nums) = node.get::<Array<'_>>(b"Nums") {
        let mut it = nums.raw_iter();
        while let Some(k) = it.next() {
            let v = it.next()?;
            if let MaybeRef::NotRef(Object::Number(k)) = k
                && k.as_i64() == key
            {
                return match v {
                    MaybeRef::Ref(r) => xref.get::<Array<'_>>(r.into()),
                    MaybeRef::NotRef(Object::Array(a)) => Some(a),
                    MaybeRef::NotRef(_) => None,
                };
            }
        }
        return None;
    }
    let kids = node.get::<Array<'_>>(b"Kids")?;
    for kid in kids.iter::<Dict<'_>>() {
        let inside = kid.get::<Array<'_>>(b"Limits").is_none_or(|l| {
            let v: Vec<i64> = l.iter::<i64>().collect();
            v.len() == 2 && v[0] <= key && key <= v[1]
        });
        if inside && let Some(a) = number(xref, &kid, key, depth + 1) {
            return Some(a);
        }
    }
    None
}

/// A heading element's own text, when it gives one.
fn heading_text(d: &Dict<'_>) -> Option<String> {
    [b"ActualText".as_slice(), b"Alt", b"T"].iter().find_map(|k| d.get::<PdfString<'_>>(*k)).map(|t| decode_text_string(t.as_bytes())).filter(|t| !t.trim().is_empty())
}

/// The standard type an element's /S maps to (through the role map, a few steps at most).
fn standard(roles: Option<&Dict<'_>>, s: &[u8]) -> Vec<u8> {
    let mut s = s.to_vec();
    for _ in 0..8 {
        match roles.and_then(|r| r.get::<Name<'_>>(s.as_slice())) {
            Some(n) if n.as_ref() != s.as_slice() => s = n.as_ref().to_vec(),
            _ => break,
        }
    }
    s
}

fn level(s: &[u8]) -> Option<u8> {
    match s {
        b"H" => Some(1),
        [b'H', d @ b'1'..=b'6'] => Some(d - b'0'),
        _ => None,
    }
}


/// Walk an element's /K. `heading` collects marked-content ids for the heading being read.
fn kids(ctx: &mut Ctx<'_>, elem: &Dict<'_>, page: Option<usize>, heading: Option<usize>, depth: usize) {
    if depth > 64 {
        return;
    }
    let page = elem.get_ref(b"Pg").and_then(|r| ctx.pages.get(&r).copied()).or(page);
    if let Some(a) = elem.get::<Array<'_>>(b"K") {
        for k in a.iter::<Object<'_>>() {
            kid(ctx, k, page, heading, depth);
        }
    } else if let Some(k) = elem.get::<Object<'_>>(b"K") {
        kid(ctx, k, page, heading, depth);
    }
}

fn kid(ctx: &mut Ctx<'_>, k: Object<'_>, page: Option<usize>, heading: Option<usize>, depth: usize) {
    ctx.seen += 1;
    if ctx.seen > MAX_ELEMENTS {
        return;
    }
    match k {
        Object::Number(n) => {
            if let Some(h) = heading {
                let h = &mut ctx.out[h];
                h.page = h.page.or(page);
                if h.page == page {
                    h.mcids.push(n.as_i64() as i32);
                }
            }
        }
        Object::Dict(d) => {
            if d.get::<Name<'_>>(b"Type").is_some_and(|t| t.as_ref() == b"MCR") {
                let pg = d.get_ref(b"Pg").and_then(|r| ctx.pages.get(&r).copied()).or(page);
                if let (Some(h), Some(id)) = (heading, d.get::<i32>(b"MCID")) {
                    let h = &mut ctx.out[h];
                    h.page = h.page.or(pg);
                    if h.page == pg {
                        h.mcids.push(id);
                    }
                }
                return;
            }
            if d.get::<Name<'_>>(b"Type").is_some_and(|t| t.as_ref() == b"OBJR") {
                return;
            }
            let s = d.get::<Name<'_>>(b"S").map(|n| standard(ctx.roles.as_ref(), n.as_ref())).unwrap_or_default();
            let mut heading = heading;
            if heading.is_none()
                && let Some(l) = level(&s)
            {
                let text = heading_text(&d);
                let pg = d.get_ref(b"Pg").and_then(|r| ctx.pages.get(&r).copied()).or(page);
                ctx.out.push(StructHeading { level: l, page: pg, mcids: Vec::new(), text });
                heading = Some(ctx.out.len() - 1);
            }
            kids(ctx, &d, page, heading, depth + 1);
        }
        Object::Array(a) => {
            for k in a.iter::<Object<'_>>() {
                kid(ctx, k, page, heading, depth + 1);
            }
        }
        _ => {}
    }
}
