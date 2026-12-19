//! Splitting and merging: planning page parts, writing one part, merging sources, and finding
//! crop boxes for pages. Portable and headless: no filesystem access, so it runs on desktop and
//! wasm.

use crate::edit::crop;
use crate::edit::{AssembleOptions, EditDoc, EncryptOptions, Op, Pick, SaveMode, SaveOptions};
use crate::util::{Bytes, invalid};
use reader_core::Result;
use std::sync::Arc;

/// How a document is split into parts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SplitMode {
    /// A new part every n pages.
    Every(usize),
    /// A new part starts at each 1-based page (sorted and deduplicated).
    At(Vec<usize>),
    /// A new part starts at each top-level outline entry.
    ByOutline,
}

/// One part of a split: its 0-based index, its 0-based pages in order, and its outline title when
/// it starts at one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SplitPart {
    pub index: usize,
    pub pages: Vec<usize>,
    pub label: Option<String>,
}

/// Plan the parts of a split of `page_count` pages.
pub fn plan_split(page_count: usize, mode: &SplitMode, outline_starts: &[(usize, String)]) -> Result<Vec<SplitPart>> {
    if page_count == 0 {
        return Err(invalid("cannot split a document with no pages"));
    }
    let pages: Vec<Vec<usize>> = match mode {
        SplitMode::Every(n) => {
            if *n == 0 || *n > page_count {
                return Err(invalid(format!("split every {n} pages needs between 1 and {page_count} pages per part")));
            }
            (0..page_count).collect::<Vec<_>>().chunks(*n).map(|c| c.to_vec()).collect()
        }
        SplitMode::At(starts) => {
            let mut cuts = Vec::with_capacity(starts.len());
            for &start in starts {
                if !(2..=page_count).contains(&start) {
                    return Err(invalid(format!("split start page {start} must be between 2 and {page_count}")));
                }
                cuts.push(start - 1);
            }
            cuts.sort_unstable();
            cuts.dedup();
            let mut bounds = vec![0];
            bounds.extend(cuts);
            bounds.push(page_count);
            bounds.windows(2).map(|w| (w[0]..w[1]).collect()).collect()
        }
        SplitMode::ByOutline => {
            let mut entries: Vec<&(usize, String)> = outline_starts.iter().filter(|(page, _)| *page < page_count).collect();
            entries.sort_by_key(|(page, _)| *page);
            entries.dedup_by(|a, b| a.0 == b.0);
            if entries.is_empty() {
                return Err(invalid("the document has no outline entries to split at"));
            }
            let mut out = Vec::with_capacity(entries.len() + 1);
            if entries[0].0 > 0 {
                out.push(SplitPart { index: 0, pages: (0..entries[0].0).collect(), label: None });
            }
            for (i, (start, title)) in entries.iter().enumerate() {
                let end = entries.get(i + 1).map_or(page_count, |(p, _)| *p);
                out.push(SplitPart { index: out.len(), pages: (*start..end).collect(), label: Some(title.clone()) });
            }
            return Ok(out);
        }
    };
    Ok(pages
        .into_iter()
        .enumerate()
        .map(|(index, pages)| SplitPart { index, pages, label: None })
        .collect())
}

/// The encryption a single-source document keeps, as `crypt::kept` does.
fn keep_encryption(doc: &EditDoc) -> Result<Option<EncryptOptions>> {
    if doc.source_count() == 0 {
        return Ok(None);
    }
    crate::pdf::crypt::kept(doc.source(0))
}

/// Build the PDF bytes for a split part made of `pages` (0-based, in order) of `doc`.
pub fn build_split_part_bytes(doc: &EditDoc, pages: &[usize]) -> Result<Vec<u8>> {
    if pages.is_empty() {
        return Err(invalid("a split part must have at least one page"));
    }
    let n = doc.page_count();
    for &page in pages {
        if page >= n {
            return Err(invalid(format!("page {} is out of range for a document of {n} pages", page + 1)));
        }
    }
    let mut out = doc.clone();
    let all = out.picks();
    let picks: Vec<Pick> = pages.iter().filter_map(|&i| all.get(i).copied()).collect();
    out.apply(Op::SetPages { picks, options: AssembleOptions::default() })?;
    let encrypt = keep_encryption(&out)?;
    out.to_bytes(&SaveOptions { mode: SaveMode::Rewrite, encrypt, ..Default::default() })
}

/// The encryption a document of several files keeps, and whether they weren't all encrypted alike.
/// None when no source is encrypted; else AES-256 at least as strict as each encrypted source:
/// the password if any source needs one, only what every encrypted source allows, and the owner
/// password only when every encrypted source was opened with it.
pub fn merge_encryption(doc: &EditDoc) -> Result<(Option<EncryptOptions>, bool)> {
    let mut keep: Option<EncryptOptions> = None;
    let mut first = None;
    let mut unlike = false;
    for i in 0..doc.source_count() {
        let src = doc.source(i);
        let k = crate::pdf::crypt::kept(src)?;
        // How it's protected, to compare: whether it needs a password, and what it allows.
        let how = k
            .as_ref()
            .map(|k| (k.user_password.is_empty(), [k.print, k.print_high_quality, k.modify, k.copy, k.annotate, k.fill_forms, k.accessibility, k.assemble]));
        unlike |= *first.get_or_insert(how) != how;
        let Some(mut k) = k else { continue };
        let Some(m) = keep.as_mut() else {
            keep = Some(k);
            continue;
        };
        if m.user_password.is_empty() {
            m.user_password = std::mem::take(&mut k.user_password);
        } else if !k.user_password.is_empty() && k.user_password != m.user_password {
            // Files opened with passwords of their own: the first one's opens the others' pages too.
            unlike = true;
        }
        // `kept`'s own rule: the given password is the owner's only when it opened the file as that.
        if !(src.password().is_some_and(|p| !p.is_empty()) && src.opened_with_owner_password()) {
            m.owner_password = std::mem::take(&mut k.owner_password);
        }
        m.print &= k.print;
        m.print_high_quality &= k.print_high_quality;
        m.modify &= k.modify;
        m.copy &= k.copy;
        m.annotate &= k.annotate;
        m.fill_forms &= k.fill_forms;
        m.accessibility &= k.accessibility;
        m.assemble &= k.assemble;
    }
    Ok((keep, unlike))
}

/// One input to a merge: its bytes, its password, and the 0-based pages to take (all when None).
pub struct MergeSource {
    pub bytes: Arc<Bytes>,
    pub password: Option<String>,
    pub pages: Option<Vec<usize>>,
}

/// Merge two or more sources into one PDF's bytes, returning the bytes and total page count.
pub fn merge_sources_to_bytes(sources: &[MergeSource]) -> Result<(Vec<u8>, usize)> {
    if sources.len() < 2 {
        return Err(invalid("a merge needs at least two sources"));
    }
    let first = &sources[0];
    let mut doc = crate::edit::open(first.bytes.clone(), first.password.as_deref(), None)?;
    let mut picks = Vec::new();
    let first_pages = doc.source(0).page_refs().len();
    if let Some(pages) = &first.pages {
        if pages.is_empty() {
            return Err(invalid("a merge source must contribute at least one page"));
        }
        for &page in pages {
            if page >= first_pages {
                return Err(invalid(format!("page {} is out of range for a source of {first_pages} pages", page + 1)));
            }
            picks.push(Pick { source: 0, page, rotate: 0 });
        }
    } else {
        picks.extend((0..first_pages).map(|page| Pick { source: 0, page, rotate: 0 }));
    }
    for s in &sources[1..] {
        let index = doc.source_count() as u16;
        let src = crate::edit::source(s.bytes.clone(), s.password.as_deref(), None, index)?;
        let n = src.page_refs().len();
        let si = doc.add_source(Arc::new(src));
        match &s.pages {
            Some(pages) => {
                if pages.is_empty() {
                    return Err(invalid("a merge source must contribute at least one page"));
                }
                for &page in pages {
                    if page >= n {
                        return Err(invalid(format!("page {} is out of range for a source of {n} pages", page + 1)));
                    }
                    picks.push(Pick { source: si, page, rotate: 0 });
                }
            }
            None => picks.extend((0..n).map(|page| Pick { source: si, page, rotate: 0 })),
        }
    }
    if picks.is_empty() {
        return Err(invalid("a merged document must have at least one page"));
    }
    let total_pages = picks.len();
    doc.apply(Op::SetPages { picks, options: AssembleOptions::default() })?;
    let (encrypt, _) = merge_encryption(&doc)?;
    let bytes = doc.to_bytes(&SaveOptions { mode: SaveMode::Rewrite, encrypt, ..Default::default() })?;
    Ok((bytes, total_pages))
}

/// Crop boxes that trim each page of `pages` (0-based) to its content plus `padding_pt` points,
/// clamped to the page. Pages with no content, a box smaller than 1 point, or an edge within 1
/// point of the full page are skipped.
pub fn auto_crop_boxes(doc: &reader_core::Document, pages: &[usize], padding_pt: f64) -> Result<Vec<(usize, [f64; 4])>> {
    let mut boxes = Vec::new();
    for &p in pages {
        let sz = doc.page_size(p)?;
        let (w, h) = (sz.w as f64, sz.h as f64);
        let Some(b) = crop::content_bounds(doc, p)? else { continue };
        let x0 = (b[0] - padding_pt).clamp(0.0, w);
        let y0 = (b[1] - padding_pt).clamp(0.0, h);
        let x1 = (b[2] + padding_pt).clamp(0.0, w);
        let y1 = (b[3] + padding_pt).clamp(0.0, h);
        if x1 - x0 < 1.0 || y1 - y0 < 1.0 {
            continue;
        }
        // Nothing to trim when all four edges are within a point of the full page.
        if (x0 - 0.0).abs() <= 1.0 && (y0 - 0.0).abs() <= 1.0 && (x1 - w).abs() <= 1.0 && (y1 - h).abs() <= 1.0 {
            continue;
        }
        boxes.push((p, [x0, y0, x1, y1]));
    }
    Ok(boxes)
}
