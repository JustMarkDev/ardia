//! Imposing pages: N-up and booklet layouts on new sheets, each source page drawn as a
//! Form XObject so vectors and text stay crisp.

use super::artwork;
use super::blank::blank_page;
use super::images::fmt;
use super::picture::PlaceOpts;
use super::{EditDoc, PageGeom, Pick};
use crate::pdf::{Obj, Ref};
use crate::util::invalid;
use kurbo::Affine;
use reader_core::Result;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum NUpOrder {
    RowLtr,
    ColLtr,
    RowRtl,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ImposeLayout {
    NUp { per_sheet: u8, order: NUpOrder, auto_rotate: bool },
    Booklet { rtl_binding: bool },
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ImposeSpec {
    #[serde(default)]
    pub pages: Option<Vec<usize>>,
    pub layout: ImposeLayout,
    pub sheet: [f64; 2],
    #[serde(default)]
    pub gutter: f64,
    #[serde(default)]
    pub margin: f64,
}

/// Columns and rows of a grid of `per_sheet` pages on a sheet, landscape or portrait.
pub fn grid_dims(per_sheet: u8, landscape: bool) -> (usize, usize) {
    match per_sheet {
        2 => if landscape { (2, 1) } else { (1, 2) },
        4 => (2, 2),
        6 => if landscape { (3, 2) } else { (2, 3) },
        9 => (3, 3),
        16 => (4, 4),
        n => (usize::from(n.max(1)), 1),
    }
}

/// Page order for booklet imposition: per physical sheet, the front side (left, right) then the
/// back side (left, right), with `None` for blank pages added to pad to a multiple of four.
pub fn booklet_order(n: usize, rtl_binding: bool) -> Vec<Option<usize>> {
    let padded = n.div_ceil(4) * 4;
    let mut out = Vec::with_capacity(padded * 2);
    let at = |i: usize| (i < n).then_some(i);
    for s in 0..(padded / 4) {
        let (fl, fr, bl, br) = if rtl_binding {
            (2 * s, padded - 1 - 2 * s, padded - 2 - 2 * s, 2 * s + 1)
        } else {
            (padded - 1 - 2 * s, 2 * s, 2 * s + 1, padded - 2 - 2 * s)
        };
        out.push(at(fl));
        out.push(at(fr));
        out.push(at(bl));
        out.push(at(br));
    }
    out
}

/// A Form XObject built directly from an existing live page `spid` in `d`: its displayed
/// content in a y-up box `[0 0 w h]`, with the page's decoded content streams and inherited
/// resources, without opening or duplicating a source.
pub fn form_of_page(d: &mut EditDoc, spid: Ref) -> Result<(Ref, [f64; 4])> {
    let g = PageGeom::of(d, spid);
    let (w, h) = g.size();
    let to_form = Affine::translate((0.0, h)) * Affine::scale_non_uniform(1.0, -1.0) * g.to_page();
    let c = to_form.as_coeffs();
    let mut content = format!("q\n{} {} {} {} {} {} cm\n", fmt(c[0]), fmt(c[1]), fmt(c[2]), fmt(c[3]), fmt(c[4]), fmt(c[5])).into_bytes();
    let pd = d.get_dict(spid).ok_or_else(|| invalid("page object missing"))?;
    let parts: Vec<Obj> = match pd.get(b"Contents").map(|c| d.resolve(c)) {
        Some(Obj::Array(a)) => a,
        Some(s @ Obj::Stream(_)) => vec![s],
        _ => vec![],
    };
    for part in parts {
        if let Obj::Stream(s) = d.resolve(&part) {
            content.extend(d.stream_decoded(&s).ok_or_else(|| invalid("a page's content can't be read: its content doesn't decode"))?);
            content.push(b'\n');
        }
    }
    content.extend_from_slice(b"\nQ\n");
    let resources = d.inherited(spid, b"Resources").and_then(|o| d.resolve(&o).as_dict().cloned()).unwrap_or_default();
    let f = artwork::form(d, [0.0, 0.0, w, h], &content, resources);
    Ok((f, [0.0, 0.0, w, h]))
}

struct Item {
    rect: [f64; 4],
    src: usize,
    auto_rotate: bool,
}

/// Impose pages onto new sheet pages in `d`. Returns the number of sheet pages made.
pub fn impose(d: &mut EditDoc, spec: &ImposeSpec) -> Result<usize> {
    let [sw, sh] = spec.sheet;
    if !(sw.is_finite() && sh.is_finite() && (18.0..=14_400.0).contains(&sw) && (18.0..=14_400.0).contains(&sh)) {
        return Err(invalid("a sheet must be 18 to 14,400 points a side"));
    }
    if !(spec.margin.is_finite() && spec.margin >= 0.0) {
        return Err(invalid("the margin must be 0 or more"));
    }
    if !(spec.gutter.is_finite() && spec.gutter >= 0.0) {
        return Err(invalid("the gutter must be 0 or more"));
    }
    let src: Vec<Ref> = match &spec.pages {
        Some(list) => list.iter().map(|&p| d.page(p)).collect::<Result<_>>()?,
        None => (0..d.page_count()).map(|p| d.page(p)).collect::<Result<_>>()?,
    };
    if src.is_empty() {
        return Err(invalid("no pages to impose"));
    }
    let n = src.len();
    let (sheet_size, sides) = match spec.layout {
        ImposeLayout::NUp { per_sheet, order, auto_rotate } => {
            if !matches!(per_sheet, 2 | 4 | 6 | 9 | 16) {
                return Err(invalid("pages per sheet must be 2, 4, 6, 9 or 16"));
            }
            let (cols, rows) = grid_dims(per_sheet, sw > sh);
            let cell_w = (sw - 2.0 * spec.margin - (cols - 1) as f64 * spec.gutter) / cols as f64;
            let cell_h = (sh - 2.0 * spec.margin - (rows - 1) as f64 * spec.gutter) / rows as f64;
            if !(cell_w >= 18.0 && cell_h >= 18.0) {
                return Err(invalid("a page cell must be at least 18 points a side"));
            }
            let per = usize::from(per_sheet);
            let sheet_count = n.div_ceil(per);
            let mut sides: Vec<Vec<Item>> = Vec::with_capacity(sheet_count);
            for s in 0..sheet_count {
                let mut items = Vec::with_capacity(per);
                for pos in 0..per {
                    let idx = s * per + pos;
                    if idx >= n {
                        continue;
                    }
                    let (row, col) = match order {
                        NUpOrder::RowLtr => (pos / cols, pos % cols),
                        NUpOrder::RowRtl => (pos / cols, cols - 1 - pos % cols),
                        NUpOrder::ColLtr => (pos % rows, pos / rows),
                    };
                    let x0 = spec.margin + col as f64 * (cell_w + spec.gutter);
                    let y0 = spec.margin + row as f64 * (cell_h + spec.gutter);
                    items.push(Item { rect: [x0, y0, x0 + cell_w, y0 + cell_h], src: idx, auto_rotate });
                }
                sides.push(items);
            }
            ([sw, sh], sides)
        }
        ImposeLayout::Booklet { rtl_binding } => {
            let order = booklet_order(n, rtl_binding);
            let sheet_count = order.len() / 2;
            let sheet = if sw >= sh { [sw, sh] } else { [sh, sw] };
            let (cols, rows) = grid_dims(2, true);
            let cell_w = (sheet[0] - 2.0 * spec.margin - (cols - 1) as f64 * spec.gutter) / cols as f64;
            let cell_h = (sheet[1] - 2.0 * spec.margin - (rows - 1) as f64 * spec.gutter) / rows as f64;
            if !(cell_w >= 18.0 && cell_h >= 18.0) {
                return Err(invalid("a page cell must be at least 18 points a side"));
            }
            let mut sides: Vec<Vec<Item>> = Vec::with_capacity(sheet_count);
            for s in 0..sheet_count {
                let mut items = Vec::new();
                for col in 0..cols {
                    let Some(Some(idx)) = order.get(2 * s + col).copied() else { continue };
                    let x0 = spec.margin + col as f64 * (cell_w + spec.gutter);
                    items.push(Item { rect: [x0, spec.margin, x0 + cell_w, spec.margin + cell_h], src: idx, auto_rotate: false });
                }
                sides.push(items);
            }
            (sheet, sides)
        }
    };

    // Each unique source page ref becomes a Form XObject once.
    let mut forms: HashMap<Ref, (Ref, [f64; 4])> = HashMap::new();
    for (i, &spid) in src.iter().enumerate() {
        d.relax(i);
        if let std::collections::hash_map::Entry::Vacant(e) = forms.entry(spid) {
            let made = form_of_page(d, spid)?;
            e.insert(made);
        }
    }

    let sheet_count = sides.len();
    let mut sheet_refs: Vec<Ref> = Vec::with_capacity(sheet_count);
    if d.sources.is_empty() {
        let existing_pages = d.catalog().and_then(|c| c.get(b"Pages").and_then(|p| p.as_ref()));
        let pages_id = match existing_pages {
            Some(id) => id,
            None => {
                let id = d.add(Obj::Null);
                let mut cat = d.catalog().unwrap_or_default();
                cat.set("Type", Obj::name(b"Catalog"));
                cat.set("Pages", id);
                match d.root() {
                    Some(root) => d.set(root, Obj::Dict(cat)),
                    None => {
                        let root = d.add(Obj::Dict(cat));
                        d.st.root = Some(root);
                    }
                }
                id
            }
        };
        for _ in 0..sheet_count {
            sheet_refs.push(blank_page(d, sheet_size, Some(pages_id)));
        }
        let mut nd = d.get_dict(pages_id).unwrap_or_default();
        nd.set("Type", Obj::name(b"Pages"));
        nd.set("Kids", Obj::Array(sheet_refs.iter().map(|r| Obj::Ref(*r)).collect()));
        nd.set("Count", Obj::Int(sheet_refs.len() as i64));
        d.set(pages_id, Obj::Dict(nd));
        d.st.copied.insert(0, sheet_refs.clone());
        d.st.pages = Some((0..sheet_count).map(|page| Pick { source: 0, page, rotate: 0 }).collect());
    } else {
        for _ in 0..sheet_count {
            sheet_refs.push(blank_page(d, sheet_size, None));
        }
        if !d.st.copied.contains_key(&0) {
            let base = d.source_pages(0).to_vec();
            d.st.copied.insert(0, base);
        }
        let start = {
            let list = d.st.copied.get_mut(&0).expect("inserted above");
            let start = list.len();
            list.extend(sheet_refs.iter().copied());
            start
        };
        d.st.pages = Some((0..sheet_count).map(|page| Pick { source: 0, page: start + page, rotate: 0 }).collect());
    }

    for (out_idx, items) in sides.iter().enumerate() {
        for item in items {
            let spid = src[item.src];
            let (form, bbox) = *forms.get(&spid).ok_or_else(|| invalid("a source page has no form"))?;
            let (bw, bh) = (bbox[2] - bbox[0], bbox[3] - bbox[1]);
            let cell = item.rect;
            let (cw, ch) = (cell[2] - cell[0], cell[3] - cell[1]);
            let mut scale = (cw / bw).min(ch / bh);
            let mut rotate = 0.0;
            if item.auto_rotate {
                let turned = (cw / bh).min(ch / bw);
                if turned > scale + 1e-9 {
                    scale = turned;
                    rotate = 90.0;
                }
            }
            let (dw, dh) = (bw * scale, bh * scale);
            let (cx, cy) = ((cell[0] + cell[2]) / 2.0, (cell[1] + cell[3]) / 2.0);
            let rect = [cx - dw / 2.0, cy - dh / 2.0, cx + dw / 2.0, cy + dh / 2.0];
            let opts = PlaceOpts { rotate_deg: rotate, ..PlaceOpts::default() };
            artwork::draw_form(d, out_idx, form, bbox, rect, &opts)?;
        }
    }
    Ok(sheet_count)
}
