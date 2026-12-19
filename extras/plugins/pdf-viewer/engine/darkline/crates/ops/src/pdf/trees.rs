//! Name and number trees (ISO 32000-1 7.9.6 and 7.9.7): the sorted trees destinations, page
//! labels and embedded files are kept in, so a viewer finds one entry without reading the
//! others. Entries are sorted by key and deduplicated (the last one given wins); a tree of up to
//! 64 entries is one leaf, a larger one is split into leaves under parents with /Limits.

use super::{Dict, EditDoc, Obj, Ref};
use std::collections::{BTreeMap, HashSet};

/// The most entries a leaf holds.
const LEAF: usize = 64;

fn sorted_name(entries: Vec<(Vec<u8>, Obj)>) -> Vec<(Vec<u8>, Obj)> {
    let mut map = BTreeMap::new();
    for (k, v) in entries {
        map.insert(k, v);
    }
    map.into_iter().collect()
}

fn sorted_number(entries: Vec<(i64, Obj)>) -> Vec<(i64, Obj)> {
    let mut map = BTreeMap::new();
    for (k, v) in entries {
        map.insert(k, v);
    }
    map.into_iter().collect()
}

fn limits(first: Obj, last: Obj) -> Obj {
    Obj::Array(vec![first, last])
}

fn leaf_names(entries: &[(Vec<u8>, Obj)]) -> Dict {
    let mut d = Dict::new();
    let names: Vec<Obj> = entries.iter().flat_map(|(k, v)| [Obj::Str(k.clone()), v.clone()]).collect();
    d.set("Names", Obj::Array(names));
    if let (Some((first, _)), Some((last, _))) = (entries.first(), entries.last()) {
        d.set("Limits", limits(Obj::Str(first.clone()), Obj::Str(last.clone())));
    }
    d
}

fn leaf_numbers(entries: &[(i64, Obj)]) -> Dict {
    let mut d = Dict::new();
    let nums: Vec<Obj> = entries.iter().flat_map(|(k, v)| [Obj::Int(*k), v.clone()]).collect();
    d.set("Nums", Obj::Array(nums));
    if let (Some((first, _)), Some((last, _))) = (entries.first(), entries.last()) {
        d.set("Limits", limits(Obj::Int(*first), Obj::Int(*last)));
    }
    d
}

/// A sorted name tree of `entries` (the last of the same key wins): one leaf when there are up to
/// 64, else leaves under parents, each with /Limits over the keys it holds.
pub fn write_name_tree(d: &mut EditDoc, entries: Vec<(Vec<u8>, Obj)>) -> Ref {
    build_name_tree(entries, &mut |o| d.add(o))
}

/// [`write_name_tree`] into objects another owner numbers (a page list saved whole).
pub fn build_name_tree(entries: Vec<(Vec<u8>, Obj)>, add: &mut dyn FnMut(Obj) -> Ref) -> Ref {
    let entries = sorted_name(entries);
    if entries.len() <= LEAF {
        return add(Obj::Dict(leaf_names(&entries)));
    }
    let mut refs: Vec<Ref> = entries.chunks(LEAF).map(|c| add(Obj::Dict(leaf_names(c)))).collect();
    let mut bounds: Vec<(Vec<u8>, Vec<u8>)> = entries.chunks(LEAF).map(|c| (c[0].0.clone(), c[c.len() - 1].0.clone())).collect();
    while refs.len() > LEAF {
        let mut next_refs = Vec::new();
        let mut next_bounds = Vec::new();
        for (group, bound) in refs.chunks(LEAF).zip(bounds.chunks(LEAF)) {
            let mut node = Dict::new();
            node.set("Kids", Obj::Array(group.iter().map(|r| Obj::Ref(*r)).collect()));
            node.set("Limits", limits(Obj::Str(bound[0].0.clone()), Obj::Str(bound[bound.len() - 1].1.clone())));
            next_refs.push(add(Obj::Dict(node)));
            next_bounds.push((bound[0].0.clone(), bound[bound.len() - 1].1.clone()));
        }
        refs = next_refs;
        bounds = next_bounds;
    }
    let mut root = Dict::new();
    root.set("Kids", Obj::Array(refs.iter().map(|r| Obj::Ref(*r)).collect()));
    root.set("Limits", limits(Obj::Str(bounds[0].0.clone()), Obj::Str(bounds[bounds.len() - 1].1.clone())));
    add(Obj::Dict(root))
}

/// A sorted number tree of `entries` (the last of the same key wins), shaped as [`write_name_tree`].
pub fn write_number_tree(d: &mut EditDoc, entries: Vec<(i64, Obj)>) -> Ref {
    build_number_tree(entries, &mut |o| d.add(o))
}

/// [`write_number_tree`] into objects another owner numbers.
pub fn build_number_tree(entries: Vec<(i64, Obj)>, add: &mut dyn FnMut(Obj) -> Ref) -> Ref {
    let entries = sorted_number(entries);
    if entries.len() <= LEAF {
        return add(Obj::Dict(leaf_numbers(&entries)));
    }
    let mut refs: Vec<Ref> = entries.chunks(LEAF).map(|c| add(Obj::Dict(leaf_numbers(c)))).collect();
    let mut bounds: Vec<(i64, i64)> = entries.chunks(LEAF).map(|c| (c[0].0, c[c.len() - 1].0)).collect();
    while refs.len() > LEAF {
        let mut next_refs = Vec::new();
        let mut next_bounds = Vec::new();
        for (group, bound) in refs.chunks(LEAF).zip(bounds.chunks(LEAF)) {
            let mut node = Dict::new();
            node.set("Kids", Obj::Array(group.iter().map(|r| Obj::Ref(*r)).collect()));
            node.set("Limits", limits(Obj::Int(bound[0].0), Obj::Int(bound[bound.len() - 1].1)));
            next_refs.push(add(Obj::Dict(node)));
            next_bounds.push((bound[0].0, bound[bound.len() - 1].1));
        }
        refs = next_refs;
        bounds = next_bounds;
    }
    let mut root = Dict::new();
    root.set("Kids", Obj::Array(refs.iter().map(|r| Obj::Ref(*r)).collect()));
    root.set("Limits", limits(Obj::Int(bounds[0].0), Obj::Int(bounds[bounds.len() - 1].1)));
    add(Obj::Dict(root))
}

fn read_names(d: &EditDoc, node: &Obj, depth: usize, seen: &mut HashSet<Ref>, out: &mut Vec<(Vec<u8>, Obj)>) {
    if depth > 64 {
        return;
    }
    if let Obj::Ref(r) = node
        && !seen.insert(*r)
    {
        return;
    }
    let Some(dict) = d.resolve(node).as_dict().cloned() else { return };
    if let Some(Obj::Array(a)) = dict.get(b"Names").map(|o| d.resolve(o)) {
        for pair in a.chunks(2) {
            if let [k, v] = pair
                && let Obj::Str(s) | Obj::Name(s) = d.resolve(k)
            {
                out.push((s, v.clone()));
            }
        }
    }
    if let Some(Obj::Array(kids)) = dict.get(b"Kids").map(|o| d.resolve(o)) {
        for k in kids {
            read_names(d, &k, depth + 1, seen, out);
        }
    }
}

fn read_numbers(d: &EditDoc, node: &Obj, depth: usize, seen: &mut HashSet<Ref>, out: &mut Vec<(i64, Obj)>) {
    if depth > 64 {
        return;
    }
    if let Obj::Ref(r) = node
        && !seen.insert(*r)
    {
        return;
    }
    let Some(dict) = d.resolve(node).as_dict().cloned() else { return };
    if let Some(Obj::Array(a)) = dict.get(b"Nums").map(|o| d.resolve(o)) {
        for pair in a.chunks(2) {
            if let [k, v] = pair
                && let Some(n) = d.resolve(k).as_f64()
            {
                out.push((n as i64, v.clone()));
            }
        }
    }
    if let Some(Obj::Array(kids)) = dict.get(b"Kids").map(|o| d.resolve(o)) {
        for k in kids {
            read_numbers(d, &k, depth + 1, seen, out);
        }
    }
}

/// A name tree as its entries, in tree order; untouched entries stay as they are stored.
pub fn read_name_tree(d: &EditDoc, root: Ref) -> Vec<(Vec<u8>, Obj)> {
    read_name_tree_obj(d, &Obj::Ref(root))
}

/// [`read_name_tree`] of an entry that may be written inline (a leaf dictionary).
pub fn read_name_tree_obj(d: &EditDoc, node: &Obj) -> Vec<(Vec<u8>, Obj)> {
    let mut out = Vec::new();
    read_names(d, node, 0, &mut HashSet::new(), &mut out);
    out
}

/// A number tree as its entries, in tree order.
pub fn read_number_tree(d: &EditDoc, root: Ref) -> Vec<(i64, Obj)> {
    read_number_tree_obj(d, &Obj::Ref(root))
}

/// [`read_number_tree`] of an entry that may be written inline.
pub fn read_number_tree_obj(d: &EditDoc, node: &Obj) -> Vec<(i64, Obj)> {
    let mut out = Vec::new();
    read_numbers(d, node, 0, &mut HashSet::new(), &mut out);
    out
}