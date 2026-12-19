//! PDF name trees (`/Names`, ISO 32000-1 7.9.6): the ordered keys and values under one node,
//! read with the same bounds wherever the tree lives (a file's source, an edit's overlay, or
//! hayro's lazy parser for the inspector).
//!
//! A malicious tree is a loop, a chain of references, or a hundred thousand entries: the walk
//! keeps each indirect node once, resolves at most 32 references deep, descends at most 32
//! levels and stops at 10,000 entries. Keys are kept in tree order and as bytes (they are PDF
//! strings, decoded by the caller; `/Names /JavaScript` runs in this order).

use crate::pdf::doc::EditDoc;
use crate::pdf::obj::{Obj, Ref};
use crate::pdf::source::Source;
use hayro_interpret::hayro_syntax::object::{MaybeRef, Object, ObjectIdentifier};
use hayro_interpret::hayro_syntax::Pdf;
use std::collections::HashSet;

/// How deep a tree may nest; a node with a kid is one level.
pub const MAX_DEPTH: usize = 32;
/// The most entries one walk returns.
pub const MAX_ENTRIES: usize = 10_000;
/// The most indirect objects one value or node may run through.
pub const MAX_HOPS: usize = 32;

/// Every `(key, value)` of a name tree, in tree order. `read` resolves one indirect reference to
/// its object (the walker follows chains up to [`MAX_HOPS`]); values are returned as stored, so
/// a caller that wants the target resolves it with its own reader.
pub fn walk_name_tree(root: &Obj, read: &mut dyn FnMut(&Obj) -> Option<Obj>) -> Vec<(Vec<u8>, Obj)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    walk_node(root, read, 0, &mut seen, &mut out);
    out
}

fn resolve(read: &mut dyn FnMut(&Obj) -> Option<Obj>, o: &Obj) -> Option<Obj> {
    let mut cur = o.clone();
    for _ in 0..MAX_HOPS {
        match cur {
            Obj::Ref(_) => cur = read(&cur)?,
            other => return Some(other),
        }
    }
    None
}

fn walk_node(node: &Obj, read: &mut dyn FnMut(&Obj) -> Option<Obj>, depth: usize, seen: &mut HashSet<Ref>, out: &mut Vec<(Vec<u8>, Obj)>) {
    if depth > MAX_DEPTH || out.len() >= MAX_ENTRIES {
        return;
    }
    // An indirect node read twice is a loop (a kid that leads back); an inline one has no
    // identity, so only the depth cap bounds it.
    if let Obj::Ref(r) = node
        && !seen.insert(*r)
    {
        return;
    }
    let Some(d) = resolve(read, node).and_then(|o| o.as_dict().cloned()) else { return };
    if let Some(names) = d.get(b"Names").and_then(|n| resolve(read, n)).and_then(|n| match n { Obj::Array(a) => Some(a), _ => None }) {
        for pair in names.chunks(2) {
            if out.len() >= MAX_ENTRIES {
                return;
            }
            let [key, value] = pair else { break };
            let Some(key) = resolve(read, key) else { continue };
            let key = match key {
                Obj::Str(k) | Obj::Name(k) => k,
                _ => continue,
            };
            out.push((key, value.clone()));
        }
    }
    if let Some(kids) = d.get(b"Kids").and_then(|k| resolve(read, k)).and_then(|k| match k { Obj::Array(a) => Some(a), _ => None }) {
        for kid in kids {
            walk_node(&kid, read, depth + 1, seen, out);
            if out.len() >= MAX_ENTRIES {
                return;
            }
        }
    }
}

/// A name tree of an edit's source, through the overlay (an edit may have replaced a node).
pub fn walk_edit(doc: &EditDoc, tree: &Obj) -> Vec<(Vec<u8>, Obj)> {
    walk_name_tree(tree, &mut |o| match o {
        Obj::Ref(r) => doc.get(*r),
        _ => None,
    })
}

/// A name tree of a file read lazily (`Source`), without an edit's overlay.
pub fn walk_source(source: &Source, tree: &Obj) -> Vec<(Vec<u8>, Obj)> {
    walk_name_tree(tree, &mut |o| match o {
        Obj::Ref(r) if r.src == source.index => source.get(r.num, r.gn),
        _ => None,
    })
}

/// A name tree read by hayro's parser (the inspector): its nodes are converted one at a time to
/// the editor's owned objects, so the same walk, limits and order apply.
pub fn walk_hayro(pdf: &Pdf, tree: MaybeRef<Object<'_>>) -> Vec<(Vec<u8>, Obj)> {
    let root = match tree {
        MaybeRef::Ref(r) => Obj::Ref(Ref { src: 0, num: r.obj_number, gn: r.gen_number.clamp(0, u16::MAX as i32) as u16 }),
        MaybeRef::NotRef(o) => crate::pdf::obj::from_hayro(&o, 0),
    };
    walk_name_tree(&root, &mut |o| match o {
        Obj::Ref(r) => pdf.xref().get::<Object<'_>>(ObjectIdentifier::new(r.num, r.gn as i32)).map(|v| crate::pdf::obj::from_hayro(&v, 0)),
        _ => None,
    })
}