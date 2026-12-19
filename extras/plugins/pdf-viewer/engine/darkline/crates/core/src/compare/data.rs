//! What text can't tell: page pairs with little text by their pixels, page sizes, form values
//! and annotations.

use super::text::{Lines, Whole};
use super::visual::{self, Gray};
use super::{Alignment, Change, Data, InOrder, Kind, Options, Side, Span, Subject};
use crate::{CancelToken, Document, ErrorKind, PixelRect, Rect, RenderRequest, Result};
use rustc_hash::FxHashMap;
use std::collections::BTreeMap;

/// For each page of A, the page of B it pairs with, or the last one before it.
fn b_of_a(al: &Alignment, na: usize) -> Vec<usize> {
    let (mut out, mut last) = (vec![0; na], 0);
    for p in &al.pages {
        if let Some(b) = p.b {
            last = b;
        }
        if let Some(a) = p.a {
            out[a] = last;
        }
    }
    out
}

fn gray(d: &Document, page: usize, cancel: &CancelToken) -> Result<Gray> {
    let mut req = RenderRequest::page(page, 1.0);
    req.annotations = false;
    Ok(Gray::from_bitmap(&d.render(&req, cancel)?))
}

fn one(page: usize, r: Rect, text: String) -> Side {
    Side { spans: vec![Span { page, chars: None, rects: vec![r] }], text }
}

/// One page pair by its pixels, the words already marked masked out.
fn page_pair(a: &Document, b: &Document, x: usize, y: usize, mask: &[Rect], cancel: &CancelToken) -> Result<Vec<Change>> {
    let (ga, gb) = match (gray(a, x, cancel), gray(b, y, cancel)) {
        (Ok(ga), Ok(gb)) => (ga, gb),
        (Err(e), _) | (_, Err(e)) if e.kind == ErrorKind::Cancelled => return Err(e),
        // A page that can't be drawn isn't compared by its pixels.
        _ => return Ok(Vec::new()),
    };
    let px: Vec<PixelRect> = mask
        .iter()
        .map(|r| {
            let r = r.inflate(1.0, 1.0);
            let (x0, y0) = (r.x0.max(0.0).floor() as u32, r.y0.max(0.0).floor() as u32);
            PixelRect::new(x0, y0, (r.x1.max(0.0).ceil() as u32).saturating_sub(x0), (r.y1.max(0.0).ceil() as u32).saturating_sub(y0))
        })
        .collect();
    let (_, regions) = visual::diff(&ga, &gb, visual::THRESHOLD, visual::TOLERANCE, visual::MIN_PIXELS, &px);
    Ok(regions
        .iter()
        .map(|g| {
            let r = Rect::new(g.x0 as f32, g.y0 as f32, g.x1 as f32, g.y1 as f32);
            let kind = match (visual::ink(&ga, g) > 0, visual::ink(&gb, g) > 0) {
                (true, false) => Kind::Delete,
                (false, true) => Kind::Insert,
                _ => Kind::Change,
            };
            let a = (kind != Kind::Insert).then(|| one(x, r, String::new()));
            let b = (kind != Kind::Delete).then(|| one(y, r, String::new()));
            Change { kind, on: Subject::Graphic, page: y, a, b, label: None, region: 0 }
        })
        .collect())
}

/// Page pairs with little text on both sides by their pixels, nearest the view first, each
/// pair's regions handed to `deliver` in that order; then the pages with little text only one
/// side has. Returns how many pairs were compared.
#[allow(clippy::too_many_arguments)]
pub(super) fn graphics(a: &Document, b: &Document, la: &Lines, lb: &Lines, al: &Alignment, whole: &Whole, marked: &[Change], o: &Options, threads: usize, cancel: &CancelToken, deliver: &mut dyn FnMut(Vec<Change>, usize, usize)) -> Result<usize> {
    let mut pairs: Vec<(usize, usize)> = al.pages.iter().filter_map(|p| Some((p.a?, p.b?))).filter(|&(x, y)| la.little_text(x) && lb.little_text(y)).collect();
    pairs.sort_by_key(|&(_, y)| (y.abs_diff(o.view), y));
    let mut mask: FxHashMap<(bool, usize), Vec<Rect>> = FxHashMap::default();
    for c in marked.iter().filter(|c| matches!(c.on, Subject::Text | Subject::Form)) {
        for (in_b, s) in [(false, &c.a), (true, &c.b)] {
            for sp in s.iter().flat_map(|s| &s.spans) {
                mask.entry((in_b, sp.page)).or_default().extend(&sp.rects);
            }
        }
    }
    let (total, mut done, mut seq) = (pairs.len(), 0, InOrder::new());
    super::pool(
        total,
        threads,
        cancel,
        |k| {
            let (x, y) = pairs[k];
            let m: Vec<Rect> = mask.get(&(false, x)).into_iter().chain(mask.get(&(true, y))).flatten().copied().collect();
            page_pair(a, b, x, y, &m, cancel)
        },
        |k, cs| {
            seq.push(k, cs, |cs| {
                done += 1;
                deliver(cs, done, total)
            })
        },
    )?;
    let at = b_of_a(al, la.page_count());
    let mut cs = Vec::new();
    for p in &al.pages {
        match (p.a, p.b) {
            (Some(x), None) if la.little_text(x) && !whole.a[x] => cs.push(Change { kind: Kind::Delete, on: Subject::Page, page: at[x], a: Some(page_side(a, x)), b: None, label: None, region: 0 }),
            (None, Some(y)) if lb.little_text(y) && !whole.b[y] => cs.push(Change { kind: Kind::Insert, on: Subject::Page, page: y, a: None, b: Some(page_side(b, y)), label: None, region: 0 }),
            _ => {}
        }
    }
    deliver(cs, done, total);
    Ok(total)
}

pub(super) fn page_side(d: &Document, page: usize) -> Side {
    let r = d.page_size(page).map(|s| Rect::new(0.0, 0.0, s.w, s.h)).unwrap_or(Rect::EMPTY);
    one(page, r, String::new())
}

/// Page sizes of paired pages, form values by name, and (when asked) annotations of paired
/// pages by type and place (within 2 pt).
pub(super) fn compare_data(a: &Document, b: &Document, al: &Alignment, da: &Data, db: &Data, o: &Options) -> Vec<Change> {
    let mut cs = Vec::new();
    let (sa, sb) = (a.page_sizes(), b.page_sizes());
    for p in &al.pages {
        let (Some(x), Some(y)) = (p.a, p.b) else { continue };
        let (Some(s), Some(t)) = (sa.get(x), sb.get(y)) else { continue };
        if (s.w - t.w).abs() > 0.5 || (s.h - t.h).abs() > 0.5 {
            let side = |page, s: &crate::Size| one(page, Rect::new(0.0, 0.0, s.w, s.h), format!("{} × {} pt", s.w.round(), s.h.round()));
            cs.push(Change { kind: Kind::Change, on: Subject::Page, page: y, a: Some(side(x, s)), b: Some(side(y, t)), label: Some("page size".into()), region: 0 });
        }
    }
    let at = b_of_a(al, a.page_count());
    if o.forms {
        let side = |f: &super::FormValue| {
            let mut spans: Vec<Span> = Vec::new();
            for &(page, r) in &f.widgets {
                match spans.iter_mut().find(|s| s.page == page) {
                    Some(s) => s.rects.push(r),
                    None => spans.push(Span { page, chars: None, rects: vec![r] }),
                }
            }
            Side { spans, text: f.value.clone() }
        };
        let ma: BTreeMap<&str, &super::FormValue> = da.forms.iter().map(|f| (f.name.as_str(), f)).collect();
        let mb: BTreeMap<&str, &super::FormValue> = db.forms.iter().map(|f| (f.name.as_str(), f)).collect();
        let names: std::collections::BTreeSet<&str> = ma.keys().chain(mb.keys()).copied().collect();
        for name in names {
            let (x, y) = (ma.get(name), mb.get(name));
            let kind = match (x, y) {
                (Some(x), Some(y)) if x.value != y.value => Kind::Change,
                (Some(_), None) => Kind::Delete,
                (None, Some(_)) => Kind::Insert,
                _ => continue,
            };
            let page = y.and_then(|f| f.widgets.first()).map(|w| w.0).or_else(|| x.and_then(|f| f.widgets.first()).and_then(|w| at.get(w.0).copied())).unwrap_or(0);
            cs.push(Change { kind, on: Subject::Form, page, a: x.map(|f| side(f)), b: y.map(|f| side(f)), label: Some(name.to_string()), region: 0 });
        }
    }
    if o.annotations {
        fn by_page(d: &Data) -> BTreeMap<usize, Vec<&super::Annotation>> {
            let mut m: BTreeMap<usize, Vec<&super::Annotation>> = BTreeMap::new();
            for n in &d.annotations {
                m.entry(n.page).or_default().push(n);
            }
            m
        }
        let (ma, mb) = (by_page(da), by_page(db));
        let near = |r: &Rect, s: &Rect| (r.x0 - s.x0).abs() <= 2.0 && (r.y0 - s.y0).abs() <= 2.0 && (r.x1 - s.x1).abs() <= 2.0 && (r.y1 - s.y1).abs() <= 2.0;
        for p in &al.pages {
            let (Some(x), Some(y)) = (p.a, p.b) else { continue };
            let (xs, ys) = (ma.get(&x).map_or(&[][..], |v| v), mb.get(&y).map_or(&[][..], |v| v));
            let mut used = vec![false; ys.len()];
            for n in xs {
                let found = ys.iter().enumerate().position(|(i, m)| !used[i] && m.subtype == n.subtype && near(&n.rect, &m.rect));
                match found {
                    Some(i) => {
                        used[i] = true;
                        if ys[i].contents != n.contents {
                            cs.push(Change { kind: Kind::Change, on: Subject::Annotation, page: y, a: Some(one(x, n.rect, n.contents.clone())), b: Some(one(y, ys[i].rect, ys[i].contents.clone())), label: Some(n.subtype.clone()), region: 0 });
                        }
                    }
                    None => cs.push(Change { kind: Kind::Delete, on: Subject::Annotation, page: y, a: Some(one(x, n.rect, n.contents.clone())), b: None, label: Some(n.subtype.clone()), region: 0 }),
                }
            }
            for (_, m) in ys.iter().enumerate().filter(|(i, _)| !used[*i]) {
                cs.push(Change { kind: Kind::Insert, on: Subject::Annotation, page: y, a: None, b: Some(one(y, m.rect, m.contents.clone())), label: Some(m.subtype.clone()), region: 0 });
            }
        }
    }
    cs
}
