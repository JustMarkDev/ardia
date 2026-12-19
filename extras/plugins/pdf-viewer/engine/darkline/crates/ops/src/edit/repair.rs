//! Damaged files: what reading one needed repairing. The engine repairs as it reads, in memory
//! (`Document::repairs`); `check` reads every object the document reaches, so repairs that
//! only show when an object is read (a stream's wrong length, an unreadable object stream) are
//! found too. Saving a repaired document always rewrites it whole (`EditDoc::save`):
//! `darkline repair` writes that rewrite.

use super::EditDoc;
use crate::pdf::{Obj, Ref};
use reader_core::Repair;
use schemars::JsonSchema;
use serde::Serialize;
use std::collections::HashSet;

/// One thing that was wrong, and what reading the file did about it.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct Fix {
    /// `xref_rebuilt`, `truncated`, `stream_length`, `page_tree` or `object_stream`.
    pub kind: String,
    /// Objects the rebuilt table found, streams with a wrong length, unreadable object streams.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    /// What was wrong and what was done, in words.
    pub description: String,
}

/// What reading a file needed repairing.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct Damage {
    /// Whether anything needed repairing.
    pub damaged: bool,
    pub repairs: Vec<Fix>,
    /// Objects found by scanning the file, when its cross-reference table was rebuilt.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub objects_recovered: Option<usize>,
    /// References to objects that couldn't be read: missing from the file, or stored in an object
    /// stream that couldn't be read. (A sound file can have a few: they read as null.)
    pub objects_lost: usize,
    /// Pages the file's page tree says it has (its `/Count`), when it says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pages_claimed: Option<usize>,
    /// Pages found reading it.
    pub pages_found: usize,
}

/// `repairs` as a report's fixes.
pub fn fixes(repairs: &[Repair]) -> Vec<Fix> {
    repairs
        .iter()
        .map(|r| match *r {
            Repair::XrefRebuilt { objects } => Fix { kind: "xref_rebuilt".into(), count: Some(objects), description: format!("the cross-reference table didn't lead to the objects: rebuilt by scanning the file ({objects} objects found)") },
            Repair::StreamLength { count } => Fix { kind: "stream_length".into(), count: Some(count), description: format!("{count} stream(s) had a wrong /Length: their data was taken up to endstream") },
            Repair::PageTree { searched: false } => Fix { kind: "page_tree".into(), count: None, description: "the page tree's counts were wrong: its pages were found by walking it".into() },
            Repair::PageTree { searched: true } => Fix { kind: "page_tree".into(), count: None, description: "there was no usable page tree: pages were found by searching the file".into() },
            Repair::Truncated => Fix { kind: "truncated".into(), count: None, description: "the file's end is missing (no startxref near it): it was read from an earlier cross-reference section, so later changes may be missing".into() },
            Repair::ObjectStream { count } => Fix { kind: "object_stream".into(), count: Some(count), description: format!("{count} object stream(s) couldn't be read: the objects in them are missing") },
        })
        .collect()
}

/// Read every object `doc`'s file reaches from its trailer (the catalog and the info
/// dictionary), then say what that needed repairing. Reads the whole file: for a report, not for
/// opening.
pub fn check(doc: &EditDoc) -> Damage {
    let s = doc.source(0);
    let mut lost = 0;
    let mut seen = HashSet::new();
    let mut stack: Vec<Ref> = std::iter::once(s.root()).chain(s.trailer.info).collect();
    while let Some(r) = stack.pop() {
        if !seen.insert((r.num, r.gn)) {
            continue;
        }
        let Some(o) = s.get(r.num, r.gn) else {
            lost += 1;
            continue;
        };
        refs(&o, &mut stack);
    }
    let repairs = s.repairs();
    let objects_recovered = repairs.iter().find_map(|r| match r {
        Repair::XrefRebuilt { objects } => Some(*objects),
        _ => None,
    });
    let pages_claimed = s.get_key(s.root().num, s.root().gn, b"Pages").and_then(|p| p.as_ref()).and_then(|p| s.get_key(p.num, p.gn, b"Count")).and_then(|c| c.as_f64()).map(|c| c.max(0.0) as usize);
    Damage { damaged: !repairs.is_empty(), repairs: fixes(&repairs), objects_recovered, objects_lost: lost, pages_claimed, pages_found: s.page_refs().len() }
}

/// Write the repaired copy of `doc` to `path` (`in_place`: `path` is its own file): a full
/// rewrite to a file beside `path`, checked to hold what the repaired reading shows (`verify`)
/// before it replaces anything, so a copy short of a page is refused, never handed back. An
/// encrypted document's copy stays encrypted, with its password and permissions (`crypt::kept`).
pub fn write(doc: &EditDoc, path: &std::path::Path, in_place: bool) -> reader_core::Result<crate::pdf::SaveReport> {
    use reader_core::{Error, ErrorKind};
    let tmp = crate::pdf::durable::temp_beside(path, "repair");
    let res = (|| {
        let encrypt = crate::pdf::crypt::kept(doc.source(0))?;
        let o = crate::pdf::SaveOptions { mode: crate::pdf::SaveMode::Rewrite, new_file: !in_place, encrypt, ..Default::default() };
        // The save's own read-back refusing the copy (a page dropped) is said as a repair's limit.
        let report = doc.save(&tmp, false, &o).map_err(|e| {
            let lead = format!("{}: not saved: the written file ", tmp.display());
            match e.message.strip_prefix(&lead) {
                Some(why) => Error::new(ErrorKind::Unsupported, format!("not repaired: the copy {why} (a page that isn't an object of its own, or one listed twice, can't be carried yet)")),
                None => e,
            }
        })?;
        let password = o.encrypt.as_ref().map(|e| e.user_password.as_str());
        let copy = super::open(std::sync::Arc::new(crate::util::Bytes::open(&tmp)?), password, Some(&tmp))?;
        verify(doc, &copy).map_err(|why| Error::new(ErrorKind::Unsupported, format!("not repaired: the copy {why}")))?;
        drop(copy);
        crate::pdf::durable::replace(&tmp, path).map_err(|e| Error::new(ErrorKind::Io, format!("{}: {e}", path.display())))?;
        Ok(crate::pdf::SaveReport { bytes: std::fs::metadata(path).map(|m| m.len()).unwrap_or(report.bytes), ..report })
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// Whether `copy` (a repaired file written from `doc`) holds what the repaired reading of `doc`
/// shows: every page, each with the same content, and every form field. The writer can't yet
/// carry a page that isn't an object of its own (written inside its parent, or listed twice) or
/// a stream written inside another object.
pub fn verify(doc: &EditDoc, copy: &EditDoc) -> Result<(), String> {
    // Edited, the copy isn't the file as read: the save's own read-back checked its pages.
    if !doc.history().is_empty() {
        return Ok(());
    }
    let (pa, pb) = (doc.source(0).engine_pages(), copy.source(0).engine_pages());
    if pa != pb {
        return Err(format!("would have {pb} of the {pa} pages (a page that isn't an object of its own, or one listed twice, can't be carried yet)"));
    }
    let (a, b) = (doc.source(0).content_sizes(), copy.source(0).content_sizes());
    if a.len() != b.len() {
        return Err(format!("would have {} of the {} pages", b.len(), a.len()));
    }
    if let Some(p) = a.iter().zip(&b).position(|(x, y)| x != y) {
        return Err(format!("would lose content on page {} (content written inside another object can't be carried yet)", p + 1));
    }
    let (fa, fb) = (super::forms::fields(doc).len(), super::forms::fields(copy).len());
    if fb < fa {
        return Err(format!("would keep {fb} of the {fa} form fields"));
    }
    Ok(())
}

fn refs(o: &Obj, out: &mut Vec<Ref>) {
    match o {
        Obj::Ref(r) => out.push(*r),
        Obj::Array(a) => a.iter().for_each(|o| refs(o, out)),
        Obj::Dict(d) => d.iter().for_each(|(_, o)| refs(o, out)),
        Obj::Stream(st) => st.dict.iter().for_each(|(_, o)| refs(o, out)),
        _ => {}
    }
}
