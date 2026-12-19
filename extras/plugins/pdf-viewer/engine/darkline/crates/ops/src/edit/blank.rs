//! Blank pages: a document made from nothing (its catalog, page tree and pages as new objects), and
//! blank pages put into a document that's open.
//!
//! A page made here is what a new PDF's page is: /MediaBox and /CropBox the size asked for (points),
//! /Rotate 0, and an empty /Resources dictionary, so anything added later puts its own fonts and
//! images there. Pages go into a sound page tree in place (an incremental save appends just them),
//! into a document made from nothing, or as a source of their own where the page list was already
//! reassembled.

use super::{EditDoc, Pick};
use crate::pdf::{Dict, Obj, Ref, SaveOptions, Source};
use crate::util::{invalid, Bytes};
use reader_core::Result;
use std::sync::Arc;

/// A blank page's size, checked: PDF's 3 to 14,400 points a side.
fn checked(size: [f64; 2]) -> Result<[f64; 2]> {
    let [w, h] = size;
    if !(w.is_finite() && h.is_finite() && (3.0..=14_400.0).contains(&w) && (3.0..=14_400.0).contains(&h)) {
        return Err(invalid("a page is 3 to 14,400 points a side"));
    }
    Ok([w, h])
}

/// A new page object (under `parent` when given), `size` points, with nothing on it.
pub(crate) fn blank_page(d: &mut EditDoc, size: [f64; 2], parent: Option<Ref>) -> Ref {
    let mut page = Dict::new();
    page.set("Type", Obj::name(b"Page"));
    if let Some(parent) = parent {
        page.set("Parent", parent);
    }
    let media = super::rect_obj([0.0, 0.0, size[0], size[1]]);
    page.set("MediaBox", media.clone());
    page.set("CropBox", media);
    page.set("Rotate", Obj::Int(0));
    page.set("Resources", Obj::Dict(Dict::new()));
    d.add(Obj::Dict(page))
}

/// Insert blank pages into a document made from nothing (its page tree is flat, so its /Count is
/// its kids' number).
fn add_to_own_tree(d: &mut EditDoc, at: usize, count: usize, size: [f64; 2]) -> Result<()> {
    let pages_id = d.catalog().and_then(|c| c.get(b"Pages").and_then(|p| p.as_ref())).ok_or_else(|| invalid("no page tree"))?;
    let mut nd = d.get_dict(pages_id).ok_or_else(|| invalid("page tree node missing"))?;
    let mut kids = d.dget(&nd, b"Kids").and_then(|k| k.as_array().cloned()).unwrap_or_default();
    let old: Vec<Ref> = kids.iter().filter_map(|o| o.as_ref()).collect();
    let at = at.min(old.len());
    let mut new = Vec::with_capacity(count);
    for _ in 0..count {
        new.push(blank_page(d, size, Some(pages_id)));
    }
    kids.splice(at..at, new.iter().map(|r| Obj::Ref(*r)));
    nd.set("Kids", Obj::Array(kids.clone()));
    // The tree is flat: every kid is a page.
    nd.set("Count", Obj::Int(kids.len() as i64));
    d.set(pages_id, Obj::Dict(nd));
    let mut list = d.st.base_pages.take().unwrap_or(old);
    let at = at.min(list.len());
    list.splice(at..at, new);
    d.st.base_pages = Some(list);
    Ok(())
}

/// A brand-new valid document of `pages` blank pages, each `size` points: its /Catalog, /Pages,
/// /Kids, /Count, each page's /MediaBox and empty /Resources are all new objects, so it saves
/// without a source file.
pub fn new_blank(pages: usize, size: [f64; 2]) -> Result<EditDoc> {
    if pages == 0 {
        return Err(invalid("a document needs at least one page"));
    }
    let size = checked(size)?;
    super::images::new_document(pages, |d, _i, parent| Ok(blank_page(d, size, Some(parent))))
}

/// Insert `count` blank pages at 0-based index `at` (0..=page count; past the end appends), each
/// `size` points.
pub fn insert_blank(d: &mut EditDoc, at: usize, count: usize, size: [f64; 2]) -> Result<()> {
    if count == 0 {
        return Ok(());
    }
    let size = checked(size)?;
    let at = at.min(d.page_count());
    if d.can_insert_pages_in_place() {
        return super::images::insert_pages(d, at, count, |doc, _i, parent| Ok(blank_page(doc, size, Some(parent))));
    }
    if d.source_count() == 0 && d.st.root.is_some() {
        return add_to_own_tree(d, at, count, size);
    }
    if d.source_count() > 0 {
        // The page list was reassembled (or the tree is damaged): store the new blank pages as
        // new objects on source 0's page list, so undo/redo replay produces the exact same page
        // references and indices without spawning throwaway sources.
        let mut new = Vec::with_capacity(count);
        for _ in 0..count {
            new.push(blank_page(d, size, None));
        }
        if !d.st.copied.contains_key(&0) {
            let base = d.source_pages(0).to_vec();
            d.st.copied.insert(0, base);
        }
        let list = d.st.copied.get_mut(&0).expect("inserted above");
        let start = list.len();
        list.extend(new);
        let mut all = d.picks();
        all.splice(at..at, (start..start + count).map(|page| Pick { source: 0, page, rotate: 0 }));
        d.st.pages = Some(all);
        return Ok(());
    }
    // Raw blank document with no catalog and no source yet: build a minimal source for it.
    let bytes = new_blank(count, size)?.to_bytes(&SaveOptions::default())?;
    let index = d.source_count() as u16;
    let src = Arc::new(Source::open(Arc::new(Bytes::Owned(bytes)), None, index)?);
    let source = d.add_source(src);
    let mut all = d.picks();
    all.splice(at..at, (0..count).map(|page| Pick { source, page, rotate: 0 }));
    d.st.pages = Some(all);
    Ok(())
}