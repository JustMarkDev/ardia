//! Tables: ruled (lattice) from the page's ruling lines, horizontal rules only (booktabs:
//! hybrid), and borderless (stream) from text alignment.

use crate::model::{CellSpan, TableMethod};
use crate::Tables;
use reader_core::{CancelToken, Error, Rect, Result, TextPage};
use std::ops::Range;

/// Maximum cells a single lattice table component may allocate (T14-001 regression guard).
/// Matches the scale of `MAX_RULES`: real tables stay orders of magnitude smaller, while a
/// 10k x 10k crossing mesh would otherwise allocate ~4 GB before word checks.
const MAX_LATTICE_CELLS: usize = 100_000;
/// Maximum pair/cell operations per lattice pass before skipping oversized rule meshes (T14-001).
const MAX_LATTICE_OPS: usize = 2_000_000;
/// Maximum coverage-bitmap bins in hybrid `columns()` (T14-002 regression guard): 100k bins at
/// 0.5 pt covers 50,000 pt while keeping `cover` + `mark` under ~900 KiB.
const MAX_COLUMN_BINS: usize = 100_000;
/// Maximum hybrid coverage work units across all rows before aborting that candidate (T14-002).
const MAX_COLUMN_WORK: usize = 2_000_000;
/// Maximum rule-pair checks in `checkboxes()` so a dense mesh of short rules stays bounded.
const MAX_CHECKBOX_OPS: usize = 500_000;

fn finite_rect(r: &Rect) -> bool {
    r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite()
}

fn check_cancel(cancel: &CancelToken, ops: &mut usize) -> Result<()> {
    *ops += 1;
    if (*ops & 1023) == 0 && cancel.is_cancelled() {
        return Err(Error::cancelled());
    }
    Ok(())
}

/// A table found on a page.
pub(crate) struct Found {
    pub bbox: Rect,
    pub rows: Vec<Vec<String>>,
    pub header_rows: usize,
    pub method: TableMethod,
    /// The stream order of its first line, when it was read from lines.
    pub order: Option<usize>,
    /// A ruled table's columns (between its vertical rules), when it may lead a body below.
    cols: Vec<(f32, f32)>,
    /// Its cells over several rows or columns, and its columns' shares of its width.
    pub spans: Vec<CellSpan>,
    pub widths: Vec<f32>,
    /// The characters of the words its cells hold: its sources, and what leaves the flow.
    pub chars: Vec<Range<usize>>,
}

/// A word of the page: its box, text, line, characters and index in `words`.
struct Word {
    idx: usize,
    bbox: Rect,
    text: String,
    line: usize,
    chars: Range<usize>,
}

fn words(tp: &TextPage) -> Vec<Word> {
    let mut out = Vec::with_capacity(tp.words.len());
    for (li, l) in tp.lines.iter().enumerate() {
        // Text set at an angle (a margin stamp, a diagonal watermark) is in no table: its words'
        // boxes, tall across the lines, chained a statement's rows into one.
        if tp.chars.get(l.chars.start).is_some_and(|c| c.quad.direction().y.abs() > 0.2) {
            continue;
        }
        // Raised and smaller than the line: a superscript (an exponent, a footnote mark), as
        // page::read_line tells them; lowered, a subscript.
        let line = &tp.chars[l.chars.clone()];
        let real: Vec<&reader_core::TextChar> = line.iter().filter(|c| !c.synthetic && !c.c.is_whitespace()).collect();
        let size = median(real.iter().map(|c| c.size).collect());
        let base = median(real.iter().filter(|c| c.size >= 0.9 * size).map(|c| c.quad.points[3].y).collect());
        let shift = |c: &reader_core::TextChar| match c.size < 0.8 * size {
            true if c.quad.points[3].y < base - 0.15 * size => 1,
            true if c.quad.points[3].y > base + 0.05 * size => -1,
            _ => 0,
        };
        for w in &tp.words[l.words.clone()] {
            let cs: Vec<&reader_core::TextChar> = tp.chars[w.chars.clone()].iter().filter(|c| !c.synthetic).collect();
            let mut text = String::new();
            let mut k = 0;
            while k < cs.len() {
                let s = shift(cs[k]);
                let n = cs[k..].iter().take_while(|c| shift(c) == s).count();
                let run: String = cs[k..k + n].iter().map(|c| c.c).collect();
                text.push_str(&scripted(&run, s).unwrap_or(run));
                k += n;
            }
            if !text.trim().is_empty() {
                let idx = out.len();
                out.push(Word { idx, bbox: w.bbox, text, line: li, chars: w.chars.clone() });
            }
        }
    }
    out
}

/// `s` raised (`shift` 1) or lowered (-1) in Unicode's superscript or subscript letters, when
/// each of its characters has one: "O(n²·d)" in a cell as on the page, not "O(n2 · d)".
fn scripted(s: &str, shift: i32) -> Option<String> {
    const SUP: [(&str, &str); 2] = [("0123456789+-−=()niabcdefghjklmoprstuvwxyzABDEGHIJKLMNOPRTUVW", "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁻⁼⁽⁾ⁿⁱᵃᵇᶜᵈᵉᶠᵍʰʲᵏˡᵐᵒᵖʳˢᵗᵘᵛʷˣʸᶻᴬᴮᴰᴱᴳᴴᴵᴶᴷᴸᴹᴺᴼᴾᴿᵀᵁⱽᵂ"), ("0123456789+-−=()aeoxhklmnpstijruv", "₀₁₂₃₄₅₆₇₈₉₊₋₋₌₍₎ₐₑₒₓₕₖₗₘₙₚₛₜᵢⱼᵣᵤᵥ")];
    let (from, to) = match shift {
        1 => SUP[0],
        -1 => SUP[1],
        _ => return None,
    };
    s.chars().map(|c| from.chars().position(|f| f == c).and_then(|i| to.chars().nth(i))).collect()
}

fn median(mut v: Vec<f32>) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f32::total_cmp);
    v[v.len() / 2]
}

/// After a hyphen at a line's end inside a cell, before a lower-case word: the document's
/// vocabulary decides whether the hyphen is the word's own (doc.rs, as for paragraphs).
pub(crate) const BREAK: char = '\u{E000}';

/// Words in reading order (rows by baseline, then left to right) as one string; a word broken
/// by a hyphen at a line's end is joined (marked `BREAK` before a lower-case word; the hyphen
/// kept before a capital or a digit: "Lempel-Ziv-Welch"), each row's words in reading order.
fn cell_text(ws: &mut [&Word]) -> String {
    let ws: Vec<&Word> = crate::page::rows(ws.to_vec(), |w| w.bbox).into_iter().flat_map(reading_order).collect();
    let mut s = String::new();
    let mut prev: Option<&Word> = None;
    for w in ws {
        if let Some(p) = prev {
            let new_line = w.line != p.line && w.bbox.y0 > p.bbox.y0 + 0.5 * p.bbox.height();
            let hyphen = s.ends_with('-') && s.chars().rev().nth(1).is_some_and(|c| c.is_alphabetic());
            let first = w.text.chars().next();
            if new_line && hyphen && first.is_some_and(|c| c.is_lowercase()) {
                s.push(BREAK);
            } else if !(new_line && hyphen && first.is_some_and(|c| c.is_uppercase() || c.is_ascii_digit())) {
                s.push(' ');
            }
        }
        s.push_str(&w.text);
        prev = Some(w);
    }
    s
}

/// Whether cells read right to left: their first strong letter is Arabic or Hebrew, as each
/// reading view decides a block's direction from its text.
pub(crate) fn first_strong_rtl<'a>(cells: impl Iterator<Item = &'a String>) -> bool {
    cells.flat_map(|c| c.chars()).find(|&c| crate::page::is_rtl(c) || c.is_alphabetic()).is_some_and(crate::page::is_rtl)
}

/// A right-to-left table's columns in reading order, the page's rightmost first; a merged cell's
/// text moves to its new first column.
pub(crate) fn mirror(rows: &mut [Vec<String>], spans: &mut [crate::model::CellSpan], widths: &mut [f32]) {
    let n = rows.iter().map(Vec::len).chain(spans.iter().map(|s| s.col + s.cols)).max().unwrap_or(0);
    for row in rows.iter_mut() {
        row.resize(n, String::new());
        row.reverse();
    }
    for s in spans.iter_mut() {
        let (from, to) = (n - 1 - s.col, n - s.col - s.cols);
        if let Some(row) = rows.get_mut(s.row).filter(|_| from != to) {
            row[to] = std::mem::take(&mut row[from]);
        }
        s.col = to;
    }
    widths.reverse();
}

/// A row's words (left to right) in reading order: in a row with right-to-left words its lines go
/// right to left, and a right-to-left line's words keep its characters' order (logical, as the line
/// reads): "شارع المعز", not "المعز شارع"; "القاهرة 225 499", "499" a line of its own.
fn reading_order(row: Vec<&Word>) -> Vec<&Word> {
    let rtl = |w: &&Word| w.text.chars().any(crate::page::is_rtl);
    let mut runs: Vec<Vec<&Word>> = Vec::new();
    for w in row {
        match runs.last_mut() {
            Some(run) if run[0].line == w.line => run.push(w),
            _ => runs.push(vec![w]),
        }
    }
    if runs.iter().flatten().any(rtl) {
        runs.reverse();
        for run in runs.iter_mut().filter(|run| run.iter().any(rtl)) {
            run.sort_by_key(|w| w.chars.start);
        }
    }
    runs.into_iter().flatten().collect()
}

/// A horizontal (`y`, `a`..`b` along x) or vertical (`x`, `a`..`b` along y) rule.
#[derive(Clone, Copy, Debug)]
struct Seg {
    at: f32,
    a: f32,
    b: f32,
}

/// Rules along one axis merged: the same line drawn in pieces (or twice) becomes one.
fn merge(mut segs: Vec<Seg>) -> Vec<Seg> {
    segs.sort_by(|p, q| p.at.total_cmp(&q.at).then(p.a.total_cmp(&q.a)));
    let mut out: Vec<Seg> = Vec::new();
    for s in segs {
        if let Some(m) = out.iter_mut().rev().take(8).find(|m| (m.at - s.at).abs() <= 2.0 && s.a <= m.b + 3.0 && s.b >= m.a - 3.0) {
            m.a = m.a.min(s.a);
            m.b = m.b.max(s.b);
            continue;
        }
        out.push(s);
    }
    out
}

/// Values within `tol` of each other as one, sorted.
fn cluster(mut v: Vec<f32>, tol: f32) -> Vec<f32> {
    v.sort_by(f32::total_cmp);
    let mut out: Vec<(f32, usize)> = Vec::new();
    for x in v {
        match out.last_mut() {
            Some((c, n)) if x - *c / *n as f32 <= tol => {
                *c += x;
                *n += 1;
            }
            _ => out.push((x, 1)),
        }
    }
    out.into_iter().map(|(c, n)| c / n as f32).collect()
}

fn find_root(p: &mut [usize], i: usize) -> usize {
    let mut i = i;
    while p[i] != i {
        p[i] = p[p[i]];
        i = p[i];
    }
    i
}

/// Ruled tables: cells are the grid of the rules' positions, merged where an inner rule is
/// missing.
fn lattice(hs: &[Seg], vs: &[Seg], words: &[Word], used: &mut [bool], out: &mut Vec<Found>, cancel: &CancelToken, scan_ops: &mut usize) -> Result<Vec<bool>> {
    let mut h_used = vec![false; hs.len()];
    if hs.is_empty() || vs.is_empty() {
        return Ok(h_used);
    }
    let n = hs.len() + vs.len();
    let mut parent: Vec<usize> = (0..n).collect();
    // Regression guard (T14-001): sort verticals by x (`at`) so each horizontal rule visits only
    // verticals inside `[h.a - 3, h.b + 3]`, and enforce a per-page work/cancel budget so a dense
    // 10k x 10k crossing mesh cannot spend 1e8+ uncancellable iterations in union-find.
    let mut v_by_x: Vec<usize> = (0..vs.len()).collect();
    v_by_x.sort_by(|&a, &b| vs[a].at.total_cmp(&vs[b].at));
    let mut ops = 0usize;
    for (i, h) in hs.iter().enumerate() {
        let lo = v_by_x.partition_point(|&j| vs[j].at < h.a - 3.0);
        for &j in &v_by_x[lo..] {
            let v = &vs[j];
            if v.at > h.b + 3.0 {
                break;
            }
            check_cancel(cancel, &mut ops)?;
            if ops > MAX_LATTICE_OPS {
                *scan_ops = scan_ops.saturating_add(ops);
                return Ok(h_used);
            }
            if h.at >= v.a - 3.0 && h.at <= v.b + 3.0 {
                let (a, b) = (find_root(&mut parent, i), find_root(&mut parent, hs.len() + j));
                parent[a] = b;
            }
        }
    }
    let mut comps: std::collections::HashMap<usize, (Vec<usize>, Vec<usize>)> = Default::default();
    for i in 0..n {
        let r = find_root(&mut parent, i);
        let e = comps.entry(r).or_default();
        if i < hs.len() { e.0.push(i) } else { e.1.push(i - hs.len()) }
    }
    // In a fixed order: which table takes a word must not depend on a hash.
    let mut comps: Vec<(Vec<usize>, Vec<usize>)> = comps.into_values().collect();
    comps.sort_by_key(|(h, v)| (h.first().copied().unwrap_or(usize::MAX), v.first().copied().unwrap_or(usize::MAX)));
    for (hi, vi) in comps {
        if hi.len() < 2 || vi.len() < 2 {
            continue;
        }
        let mut ys = cluster(hi.iter().map(|&i| hs[i].at).collect(), 3.0);
        let mut xs = cluster(vi.iter().map(|&i| vs[i].at).collect(), 3.0);
        if ys.len() < 2 || xs.len() < 3 {
            continue;
        }
        // Regression guard (T14-001): reject oversized crossing-rule grids before scanning bands
        // or allocating `anchor`/`cells`.
        if (ys.len() - 1).checked_mul(xs.len() - 1).is_none_or(|cells| cells > MAX_LATTICE_CELLS) {
            continue;
        }
        // The grid ends where its rules do: a form rules its rows across the page but its columns
        // only inside (the W-4's "Step 1" down the left), and its columns up past the top row. Not
        // where a word beyond them has the grid's edge through its middle: no rule is drawn there
        // (the 1040's "Third Party / Designee" beside its last row).
        let (left, right) = hi.iter().fold((f32::MAX, f32::MIN), |(a, b), &i| (a.min(hs[i].a), b.max(hs[i].b)));
        let (top, bottom) = vi.iter().fold((f32::MAX, f32::MIN), |(a, b), &i| (a.min(vs[i].a), b.max(vs[i].b)));
        let through = |a: f32, b: f32, at: f32| (at - (a + b) / 2.0).abs() < (b - a) / 4.0;
        let open = |strip: (f32, f32), ends: (f32, f32), rows: bool| {
            words.iter().enumerate().any(|(k, w)| {
                let (along, a, b) = if rows { (w.bbox.center().x, w.bbox.y0, w.bbox.y1) } else { (w.bbox.center().y, w.bbox.x0, w.bbox.x1) };
                !used[k] && along > strip.0 && along < strip.1 && (through(a, b, ends.0) || through(a, b, ends.1))
            })
        };
        let (x0, x1, y0, y1) = (xs[0], xs[xs.len() - 1], ys[0], ys[ys.len() - 1]);
        let (top, bottom) = (if top < y0 - 3.0 { top } else { y0 }, if bottom > y1 + 3.0 { bottom } else { y1 });
        let left = if left < x0 - 3.0 && !open((left, x0), (top, bottom), true) { left } else { x0 };
        let right = if right > x1 + 3.0 && !open((x1, right), (top, bottom), true) { right } else { x1 };
        let top = if top < y0 && !open((top, y0), (left, right), false) { top } else { y0 };
        let bottom = if bottom > y1 && !open((y1, bottom), (left, right), false) { bottom } else { y1 };
        for (edges, lo, hi) in [(&mut xs, left, right), (&mut ys, top, bottom)] {
            if lo < edges[0] {
                edges.insert(0, lo);
            }
            if hi > edges[edges.len() - 1] {
                edges.push(hi);
            }
        }
        let bbox = Rect::new(xs[0], ys[0], *xs.last().unwrap(), *ys.last().unwrap());
        // Rows ruled only round the header (census Table A-1: its body one row of every line):
        // where a band's lines line up across most columns, a row a line, between rules not drawn.
        let mut unruled: Vec<f32> = Vec::new();
        let height = median(words.iter().enumerate().filter(|(k, w)| !used[*k] && bbox.contains(w.bbox.center())).map(|(_, w)| w.bbox.height()).collect());
        for band in ys.windows(2) {
            let mut ws: Vec<&Word> = words.iter().enumerate().filter(|(k, w)| !used[*k] && bbox.contains(w.bbox.center()) && w.bbox.center().y >= band[0] && w.bbox.center().y < band[1]).map(|(_, w)| w).collect();
            ws.sort_by(|a, b| a.bbox.center().y.total_cmp(&b.bbox.center().y));
            let mut lines: Vec<Vec<&Word>> = Vec::new();
            for w in ws {
                match lines.last_mut() {
                    Some(l) if (w.bbox.center().y - l[0].bbox.center().y).abs() < 0.5 * height => l.push(w),
                    _ => lines.push(vec![w]),
                }
            }
            // A paragraph across merged cells (its words over the column rules) is one cell; a
            // drawing's letters ("a a a" in the PDF Reference's blend figures) are no rows.
            let straddles = lines.iter().flatten().any(|w| xs[1..xs.len() - 1].iter().any(|&x| w.bbox.x0 < x - 1.0 && w.bbox.x1 > x + 1.0));
            let letters = lines.iter().flatten().filter(|w| w.text.chars().count() == 1 && w.text.chars().all(char::is_alphabetic)).count() * 2 > lines.iter().map(|l| l.len()).sum::<usize>();
            if lines.len() < 3 || straddles || letters {
                continue;
            }
            let full = xs.windows(2).filter(|col| lines.iter().filter(|l| l.iter().any(|w| w.bbox.center().x > col[0] && w.bbox.center().x < col[1])).count() * 5 >= lines.len() * 4).count();
            if full >= 3 && full * 2 >= xs.len() - 1 {
                for pair in lines.windows(2) {
                    let low = pair[0].iter().map(|w| w.bbox.y1).fold(f32::MIN, f32::max);
                    let high = pair[1].iter().map(|w| w.bbox.y0).fold(f32::MAX, f32::min);
                    unruled.push((low + high) / 2.0);
                }
            }
        }
        ys.extend(&unruled);
        ys.sort_by(f32::total_cmp);
        let (nr, nc) = (ys.len() - 1, xs.len() - 1);
        // Regression guard (T14-001): re-check after adding unruled rows and bail before
        // allocating `anchor`/`cells` when the component holds fewer than two unused words.
        if nr.checked_mul(nc).is_none_or(|cells| cells > MAX_LATTICE_CELLS) {
            continue;
        }
        if words.iter().enumerate().filter(|(k, w)| !used[*k] && bbox.contains(w.bbox.center())).take(2).count() < 2 {
            continue;
        }
        // Index component rules by position (`at`) so `ruled`/`h_drawn` check only local rules
        // instead of scanning all component rules per grid cell.
        let mut vi_sorted = vi.clone();
        vi_sorted.sort_by(|&a, &b| vs[a].at.total_cmp(&vs[b].at));
        let mut hi_sorted = hi.clone();
        hi_sorted.sort_by(|&a, &b| hs[a].at.total_cmp(&hs[b].at));
        // Is the boundary at column `c` (rows) / row `r` (columns) drawn for this cell?
        let ruled = |c: usize, r: usize| {
            let (y0, y1) = (ys[r], ys[r + 1]);
            let x = xs[c];
            let lo = vi_sorted.partition_point(|&i| vs[i].at < x - 3.0);
            vi_sorted[lo..].iter().take_while(|&&i| vs[i].at <= x + 3.0).any(|&i| vs[i].b.min(y1) - vs[i].a.max(y0) >= 0.5 * (y1 - y0))
        };
        // A row the drawing left its rules out of (ISO 32000's Table D.2: row 149, its glyph and
        // rules missing) still has its columns where they're drawn above and below it, when it's
        // one line with words in three columns or more and none running across: a row of cells,
        // not a label over the table's width or a form's block of text (the 1040's).
        let mut row_words: Vec<Vec<&Word>> = vec![Vec::new(); nr];
        for (k, w) in words.iter().enumerate() {
            let c = w.bbox.center();
            if used[k] || !bbox.contains(c) {
                continue;
            }
            let r = ys.partition_point(|&y| y <= c.y).saturating_sub(1);
            if r < nr && c.y >= ys[r] && c.y < ys[r + 1] {
                row_words[r].push(w);
            }
        }
        let cells_row = |r: usize| {
            let ws = &row_words[r];
            let line = ws.iter().map(|w| w.bbox.height()).fold(0.0, f32::max);
            let (lo, hi) = ws.iter().fold((f32::MAX, f32::MIN), |(a, b), w| (a.min(w.bbox.center().y), b.max(w.bbox.center().y)));
            hi - lo < 0.6 * line && xs.windows(2).filter(|col| ws.iter().any(|w| w.bbox.center().x > col[0] && w.bbox.center().x < col[1])).count() >= 3
        };
        let v_drawn = |c: usize, r: usize| {
            ruled(c, r) || (r > 0 && r + 1 < nr && ruled(c, r - 1) && ruled(c, r + 1) && cells_row(r) && !row_words[r].iter().any(|w| w.bbox.x0 < xs[c] - 1.0 && w.bbox.x1 > xs[c] + 1.0))
        };
        let h_drawn = |r: usize, c: usize| {
            let (x0, x1) = (xs[c], xs[c + 1]);
            let y = ys[r];
            if unruled.contains(&y) {
                return true;
            }
            let lo = hi_sorted.partition_point(|&i| hs[i].at < y - 3.0);
            hi_sorted[lo..].iter().take_while(|&&i| hs[i].at <= y + 3.0).any(|&i| hs[i].b.min(x1) - hs[i].a.max(x0) >= 0.5 * (x1 - x0))
        };
        // Each grid cell's anchor: itself, or the cell it is merged into (left, then up).
        let mut anchor: Vec<Vec<(usize, usize)>> = vec![vec![(0, 0); nc]; nr];
        let mut aborted = false;
        'anchor: for r in 0..nr {
            for c in 0..nc {
                check_cancel(cancel, &mut ops)?;
                if ops > MAX_LATTICE_OPS {
                    aborted = true;
                    break 'anchor;
                }
                anchor[r][c] = if c > 0 && !v_drawn(c, r) {
                    anchor[r][c - 1]
                } else if r > 0 && !h_drawn(r, c) {
                    anchor[r - 1][c]
                } else {
                    (r, c)
                };
            }
        }
        if aborted {
            *scan_ops = scan_ops.saturating_add(ops);
            return Ok(h_used);
        }
        let mut cells: Vec<Vec<Vec<&Word>>> = vec![vec![Vec::new(); nc]; nr];
        let mut any = 0;
        for (wi, w) in words.iter().enumerate() {
            let c = w.bbox.center();
            if used[wi] || !bbox.contains(c) {
                continue;
            }
            let (Some(r), Some(k)) = (ys.windows(2).position(|p| c.y >= p[0] && c.y < p[1]), xs.windows(2).position(|p| c.x >= p[0] && c.x < p[1])) else { continue };
            let (ar, ac) = anchor[r][k];
            cells[ar][ac].push(w);
            used[wi] = true;
            any += 1;
        }
        if any < 2 {
            continue;
        }
        let grid: Vec<Vec<String>> = cells.into_iter().map(|row| row.into_iter().map(|mut ws| cell_text(&mut ws)).collect()).collect();
        // Rows and columns with nothing in them were drawn for spacing.
        let kept: Vec<usize> = (0..nr).filter(|&r| grid[r].iter().any(|c| !c.is_empty())).collect();
        let keep: Vec<usize> = (0..nc).filter(|&c| kept.iter().any(|&r| !grid[r][c].is_empty())).collect();
        let rows: Vec<Vec<String>> = kept.iter().map(|&r| keep.iter().map(|&c| grid[r][c].clone()).collect()).collect();
        if rows.len() < 2 || keep.len() < 2 {
            continue;
        }
        for &i in &hi {
            h_used[i] = true;
        }
        // A cell merged over others (the rules between them not drawn) spans the rows and columns
        // kept of them: the rectangle from its text rightward along its row, then down as far as
        // whole rows of it are merged into it (the rest of an L-shaped merge holds no text).
        let mut spans = Vec::new();
        for (r, &gr) in kept.iter().enumerate() {
            for (c, &gc) in keep.iter().enumerate() {
                if anchor[gr][gc] != (gr, gc) {
                    continue;
                }
                let c1 = (gc..nc).take_while(|&x| anchor[gr][x] == (gr, gc)).last().unwrap_or(gc);
                let r1 = (gr..nr).take_while(|&y| (gc..=c1).all(|x| anchor[y][x] == (gr, gc))).last().unwrap_or(gr);
                let (rows_over, cols_over) = (kept.iter().filter(|&&y| y >= gr && y <= r1).count(), keep.iter().filter(|&&x| x >= gc && x <= c1).count());
                if rows_over * cols_over > 1 {
                    spans.push(CellSpan { row: r, col: c, rows: rows_over, cols: cols_over });
                }
            }
        }
        // Each column as wide as the grid up to the next kept one (an empty column it absorbed).
        let ends: Vec<f32> = keep.iter().skip(1).map(|&c| xs[c]).chain([xs[nc]]).collect();
        let widths = keep.iter().zip(&ends).map(|(&c, e)| (e - xs[c]) / (xs[nc] - xs[0]).max(1.0)).collect();
        let cols = keep.iter().map(|&c| (xs[c], xs[c + 1])).collect();
        out.push(Found { bbox, rows, header_rows: 1, method: TableMethod::Lattice, order: None, cols, spans, widths, chars: Vec::new() });
    }
    *scan_ops = scan_ops.saturating_add(ops);
    Ok(h_used)
}

/// Columns of the words in `rows` (each a row's words): the gutters no row's words cover
/// (but for a few spanning cells, as in a header).
fn columns(rows: &[Vec<&Word>], size: f32, page_w: f32, cancel: &CancelToken, scan_ops: &mut usize) -> Result<Vec<(f32, f32)>> {
    let mut x0 = f32::INFINITY;
    let mut x1 = f32::NEG_INFINITY;
    for w in rows.iter().flatten() {
        // Regression guard (T14-002): reject non-finite word coordinates before sizing bitmaps.
        if !finite_rect(&w.bbox) {
            return Ok(Vec::new());
        }
        x0 = x0.min(w.bbox.x0);
        x1 = x1.max(w.bbox.x1);
    }
    let span = x1 - x0;
    if !x0.is_finite() || !x1.is_finite() || !span.is_finite() || span <= 0.0 || !size.is_finite() {
        return Ok(Vec::new());
    }
    // Regression guard (T14-002): bound accepted horizontal span relative to page width and enforce
    // a hard cap on bin count `n` before allocating `cover`/`mark` so hostile 1e9 coordinates
    // cannot trigger multi-gigabyte allocations.
    let step = 0.5f32;
    let base_w = if page_w.is_finite() { page_w } else { 0.0 };
    let max_span = (base_w.max(1000.0) * 4.0).min((MAX_COLUMN_BINS - 1) as f32 * step);
    if span > max_span {
        return Ok(Vec::new());
    }
    let bins = (span / step).ceil();
    if !bins.is_finite() || bins < 0.0 || bins as usize >= MAX_COLUMN_BINS {
        return Ok(Vec::new());
    }
    let n = bins as usize + 1;
    if rows.len().checked_mul(n).is_none_or(|work| work > MAX_COLUMN_WORK) {
        return Ok(Vec::new());
    }
    let mut cover = vec![0usize; n];
    let mut mark = vec![false; n];
    let mut ops = 0usize;
    for row in rows {
        check_cancel(cancel, &mut ops)?;
        mark.fill(false);
        for w in row {
            let a = (((w.bbox.x0 - x0) / step).max(0.0) as usize).min(n - 1);
            let b = (((w.bbox.x1 - x0) / step).max(0.0) as usize).min(n - 1);
            if a <= b {
                mark[a..=b].fill(true);
            }
        }
        for (c, &m) in cover.iter_mut().zip(&mark) {
            *c += m as usize;
        }
        ops = ops.saturating_add(n);
        if cancel.is_cancelled() {
            return Err(Error::cancelled());
        }
    }
    let allowed = rows.len() / 5;
    let min_gap = (0.6 * size / step) as usize;
    let mut cols = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < n {
        if cover[i] <= allowed {
            let s = i;
            while i < n && cover[i] <= allowed {
                i += 1;
            }
            if i - s >= min_gap.max(2) && s > 0 && i < n {
                cols.push((x0 + start as f32 * step, x0 + s as f32 * step));
                start = i;
            }
        } else {
            i += 1;
        }
    }
    *scan_ops = scan_ops.saturating_add(ops);
    cols.push((x0 + start as f32 * step, x1));
    Ok(cols)
}

/// Words into rows by their lines' vertical overlap, top to bottom.
fn rows_of(ws: Vec<&Word>) -> Vec<Vec<&Word>> {
    rows_by(ws, true)
}

/// Words into rows by their vertical overlap with each row's box, grown by each word (`grow`),
/// or its first word's alone (a label centred on several rows, "(A)" beside four, would chain a
/// growing box's rows into one).
fn rows_by(ws: Vec<&Word>, grow: bool) -> Vec<Vec<&Word>> {
    let mut ws = ws;
    ws.sort_by(|a, b| a.bbox.y0.total_cmp(&b.bbox.y0));
    let mut rows: Vec<(Rect, Vec<&Word>)> = Vec::new();
    for w in ws {
        if let Some((r, m)) = rows.last_mut()
            && w.bbox.y1.min(r.y1) - w.bbox.y0.max(r.y0) > 0.4 * w.bbox.height().min(r.height())
        {
            if grow {
                *r = r.union(&w.bbox);
            }
            m.push(w);
            continue;
        }
        rows.push((w.bbox, vec![w]));
    }
    rows.into_iter().map(|(_, m)| m).collect()
}

/// A grid from rows of words and columns; a header row's phrase spanning several columns goes
/// in each (so "BLEU" heads both of its columns).
fn grid(rows: &[Vec<&Word>], cols: &[(f32, f32)], header_rows: usize) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    for (ri, row) in rows.iter().enumerate() {
        let mut cells: Vec<Vec<&Word>> = vec![Vec::new(); cols.len()];
        if ri < header_rows {
            // Phrases: words closer than a space and a half.
            let mut sorted = row.clone();
            sorted.sort_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));
            let mut phrases: Vec<Vec<&Word>> = Vec::new();
            for w in sorted {
                match phrases.last_mut() {
                    Some(p) if w.bbox.x0 - p.last().unwrap().bbox.x1 < 0.5 * w.bbox.height() => p.push(w),
                    _ => phrases.push(vec![w]),
                }
            }
            for p in phrases {
                let (a, b) = (p[0].bbox.x0, p.last().unwrap().bbox.x1);
                let hit: Vec<usize> = (0..cols.len()).filter(|&c| b.min(cols[c].1) - a.max(cols[c].0) > 0.0).collect();
                let hit = if hit.is_empty() { vec![col_of(cols, (a + b) / 2.0)] } else { hit };
                for c in hit {
                    cells[c].extend(p.iter().copied());
                }
            }
        } else {
            for w in row {
                cells[col_of(cols, w.bbox.center().x)].push(w);
            }
        }
        out.push(cells.into_iter().map(|mut ws| cell_text(&mut ws)).collect());
    }
    out
}

/// A row's phrases (words closer than half their height), as x ranges.
fn phrases(row: &[&Word]) -> Vec<(f32, f32)> {
    let mut ws = row.to_vec();
    ws.sort_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));
    let mut out: Vec<(f32, f32)> = Vec::new();
    for w in ws {
        match out.last_mut() {
            Some(p) if w.bbox.x0 - p.1 < 0.5 * w.bbox.height() => p.1 = p.1.max(w.bbox.x1),
            _ => out.push((w.bbox.x0, w.bbox.x1)),
        }
    }
    out
}

/// The column holding `x`, else the nearest.
fn col_of(cols: &[(f32, f32)], x: f32) -> usize {
    let dist = |c: &(f32, f32)| if x < c.0 { c.0 - x } else if x > c.1 { x - c.1 } else { 0.0 };
    (0..cols.len()).min_by(|&a, &b| dist(&cols[a]).total_cmp(&dist(&cols[b]))).unwrap_or(0)
}

/// Two columns and one cell the same lone word in nearly every row: a list of phrases set justified
/// in a narrow column, its words pushed apart and its long names wrapped (Arabic Wikipedia's Cairo:
/// "مسجد قايتباي،", "مسجد قلاوون،", ... read as "Mosque" beside each name), not a table. A word
/// the rows share within longer cells ("Arithmetic Operators", "55 vom Hundert") is a table's.
fn justified_list(rows: &[Vec<String>]) -> bool {
    let cols = rows.iter().map(|r| r.iter().filter(|c| !c.trim().is_empty()).count()).max().unwrap_or(0);
    if cols != 2 || rows.len() < 3 {
        return false;
    }
    let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for r in rows {
        let words: std::collections::HashSet<&str> = r.iter().map(|c| c.trim()).filter(|w| w.chars().count() >= 2 && w.chars().all(char::is_alphabetic)).collect();
        for w in words {
            *counts.entry(w).or_default() += 1;
        }
    }
    counts.values().any(|&n| n * 10 >= rows.len() * 8)
}

/// Three columns or more, most of each one's cells a line of running text (five words or more):
/// columns of prose between rules (census page 9's three under its chart, a line a cell, its words
/// cut at line ends), not a table. A table's long descriptions fill a column or two (W-9's
/// accounts and whose name to give), not three.
fn running_text(rows: &[Vec<String>]) -> bool {
    let n = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    let prose = (0..n)
        .filter(|&c| {
            let cells: Vec<&str> = rows.iter().filter_map(|r| r.get(c)).map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
            cells.len() >= 3 && cells.iter().filter(|s| s.split_whitespace().count() >= 5).count() * 10 >= cells.len() * 6
        })
        .count();
    prose >= 3
}

/// Header rows written as one (GFM has one): each column's texts joined.
fn one_header(mut rows: Vec<Vec<String>>, header_rows: usize) -> Vec<Vec<String>> {
    if header_rows <= 1 || rows.len() <= header_rows {
        return rows;
    }
    let head: Vec<Vec<String>> = rows.drain(..header_rows).collect();
    let n = head[0].len();
    let joined: Vec<String> = (0..n)
        .map(|c| {
            let mut parts: Vec<&str> = Vec::new();
            for r in &head {
                let t = r[c].as_str();
                if !t.is_empty() && parts.last() != Some(&t) {
                    parts.push(t);
                }
            }
            parts.join(" ")
        })
        .collect();
    rows.insert(0, joined);
    rows
}

/// Page-level bounds passed into table scans.
struct Scan<'a> {
    page_w: f32,
    cancel: &'a CancelToken,
    scan_ops: &'a mut usize,
}

/// Tables between horizontal rules of one width (booktabs' top, middle and bottom rules).
fn hybrid(hs: &[Seg], h_used: &[bool], words: &[Word], code: &[bool], used: &mut [bool], out: &mut Vec<Found>, scan: &mut Scan<'_>) -> Result<()> {
    let mut free: Vec<Seg> = hs.iter().zip(h_used).filter(|(s, u)| !**u && s.b - s.a >= 60.0).map(|(s, _)| *s).collect();
    free.sort_by(|a, b| a.at.total_cmp(&b.at));
    let mut taken = vec![false; free.len()];
    for i in 0..free.len() {
        if taken[i] {
            continue;
        }
        let s = free[i];
        let set: Vec<usize> = (i..free.len()).filter(|&j| !taken[j] && (free[j].a - s.a).abs() <= 6.0 && (free[j].b - s.b).abs() <= 6.0).collect();
        // Consecutive rules with words between them, not too far apart.
        let mut run = vec![set[0]];
        for &j in &set[1..] {
            let (top, bottom) = (free[*run.last().unwrap()].at, free[j].at);
            let between = words.iter().enumerate().filter(|(k, w)| !used[*k] && w.bbox.center().y > top && w.bbox.center().y < bottom && w.bbox.center().x > s.a - 2.0 && w.bbox.center().x < s.b + 2.0).count();
            // A gap four times the rows' so far (three known) with running text in it (a line of
            // eight words or more) set larger than the rows is past the table: the page's text down
            // to a rule under it (PLOS's Table 6, continued above the paper's text).
            let gaps: Vec<f32> = run.windows(2).map(|w| free[w[1]].at - free[w[0]].at).collect();
            let inside = |y0: f32, y1: f32| words.iter().filter(move |w| w.bbox.center().y > y0 && w.bbox.center().y < y1 && w.bbox.center().x > s.a - 2.0 && w.bbox.center().x < s.b + 2.0);
            let past = gaps.len() >= 3 && bottom - top > 4.0 * median(gaps) && {
                let rows = median(inside(free[run[0]].at, top).map(|w| w.bbox.height()).collect());
                let larger: Vec<&Word> = inside(top, bottom).filter(|w| w.bbox.height() > 1.15 * rows).collect();
                larger.iter().any(|w| larger.iter().filter(|o| o.line == w.line).count() >= 8)
            };
            if between == 0 || bottom - top > 500.0 || past {
                break;
            }
            run.push(j);
        }
        if run.len() < 2 {
            continue;
        }
        let (top, bottom) = (free[run[0]].at, free[*run.last().unwrap()].at);
        let region = Rect::new(s.a - 2.0, top, s.b + 2.0, bottom);
        let mut mine: Vec<usize> = (0..words.len()).filter(|&k| !used[k] && region.contains(words[k].bbox.center())).collect();
        // A code panel's borders: what's between them is code.
        if mine.iter().filter(|&&k| code.get(words[k].line).copied().unwrap_or(false)).count() * 2 >= mine.len() {
            continue;
        }
        let ws: Vec<&Word> = mine.iter().map(|&k| &words[k]).collect();
        let size = median(ws.iter().map(|w| w.bbox.height()).collect());
        // Rows by overlap; where that chains rows into one taller than a line and a bit (a label
        // centred on several), by each row's first word.
        let mut rows = rows_by(ws.clone(), true);
        let tall = |r: &Vec<&Word>| r.iter().map(|w| w.bbox.y1).fold(f32::MIN, f32::max) - r.iter().map(|w| w.bbox.y0).fold(f32::MAX, f32::min) > 1.8 * size;
        if rows.iter().any(tall) {
            rows = rows_by(ws, false);
        }
        // A caption under the top rule ("TABLE 3.1 White-space characters"): not a row, but the
        // table's caption, left to the page's lines. Also over a header alone, the rows on the
        // next page (the PDF Reference's TABLE 3.4): the header stays a table of its own.
        let mut region = region;
        let mut captioned = false;
        if rows.len() >= 2 && crate::doc::caption(&cell_text(&mut rows[0].clone())) {
            let cap = rows.remove(0);
            mine.retain(|&k| !cap.iter().any(|w| std::ptr::eq(*w, &words[k])));
            region.y0 = rows[0].iter().map(|w| w.bbox.y0).fold(f32::MAX, f32::min) - 2.0;
            captioned = true;
        }
        // Rules round a header alone (the PDF Reference's tables: their bodies are unruled): the
        // table runs on below, in the header's columns.
        if rows.len() == 1
            && let Some((body, bottom)) = run_on(&header_columns(&rows[0], region.x1), &region, None, hs, words, used, size)
            && let Some(f) = led_by_header(&rows[0], body, Rect { y1: bottom, ..region }, mine.clone(), words, used)
        {
            for &j in &run {
                taken[j] = true;
            }
            out.push(f);
            continue;
        }
        // A figure's caption under a drawing between two rules (the PDF Reference's FIGURE 6.3):
        // as with a caption under the top rule, the region ends above it.
        if rows.len() >= 2 && crate::doc::caption(&cell_text(&mut rows[rows.len() - 1].clone())) {
            let cap = rows.pop().unwrap();
            mine.retain(|&k| !cap.iter().any(|w| std::ptr::eq(*w, &words[k])));
            region.y1 = cap.iter().map(|w| w.bbox.y0).fold(f32::MAX, f32::min) - 2.0;
            captioned = true;
        }
        if rows.len() < 2 && !captioned {
            continue;
        }
        // The header: the rows above the second rule, when there are three or more.
        let header_rows = if run.len() >= 3 { rows.iter().filter(|r| r[0].bbox.center().y < free[run[1]].at).count().max(1) } else { 1 };
        let body: Vec<Vec<&Word>> = rows[header_rows.min(rows.len())..].to_vec();
        let mut cols = columns(if body.len() >= 2 { &body } else { &rows }, size, scan.page_w, scan.cancel, scan.scan_ops)?;
        // A column with few values reads as a gutter (a few rows may cross one): a header phrase
        // wholly in a gutter heads a column of its own (attention's ϵls and train steps).
        if body.len() >= 2 && cols.len() >= 2 {
            for row in &rows[..header_rows.min(rows.len())] {
                for (a, b) in phrases(row) {
                    // Its column has values, in two rows or more (not a diagram's label), within it
                    // (not a long note's words passing under it).
                    let values = body.iter().filter(|r| r.iter().any(|w| w.bbox.x0 > a - 0.5 * size && w.bbox.x1 < b + 0.5 * size)).count();
                    if !cols.iter().any(|c| b > c.0 && a < c.1) && values >= 2 {
                        cols.push((a, b));
                    }
                }
            }
            cols.sort_by(|p, q| p.0.total_cmp(&q.0));
        }
        // Mostly filled rows of short cells: a table, not prose or code between two rules (the
        // borders of panels).
        let grid_rows = grid(&rows, &cols, header_rows);
        let filled = grid_rows.iter().filter(|r| r.iter().filter(|c| !c.is_empty()).count() >= 2).count();
        let short = grid_rows.iter().filter(|r| r.iter().all(|c| c.chars().count() <= 50)).count();
        // Prose cut into columns: its cells meet at word spaces, a table's at gutters.
        let (mut crossings, mut spaces) = (0, 0);
        for r in &rows {
            let mut ws = r.clone();
            ws.sort_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));
            for p in ws.windows(2) {
                if col_of(&cols, p[0].bbox.center().x) != col_of(&cols, p[1].bbox.center().x) {
                    crossings += 1;
                    spaces += (p[1].bbox.x0 - p[0].bbox.x1 < 0.4 * size) as usize;
                }
            }
        }
        let prose = spaces >= 3 && spaces * 4 > crossings;
        // Its rules spent and its words kept from the borderless pass: they stay in the text.
        if justified_list(&grid_rows) {
            for &j in &run {
                taken[j] = true;
            }
            for k in mine {
                used[k] = true;
            }
            continue;
        }
        if cols.len() < 2 || prose || running_text(&grid_rows) || filled * 10 < grid_rows.len() * 6 || short * 10 < grid_rows.len() * 7 {
            // A header ruled off over long cells (a key, its type and a paragraph on it): rows led
            // by their first column, every line under the header in its columns.
            let under = Rect { y1: free[run[1]].at, ..region };
            if run.len() >= 3
                && header_rows == 1
                && let Some((body, _)) = run_on(&header_columns(&rows[0], region.x1), &under, Some(region.y1), hs, words, used, size)
                && let Some(f) = led_by_header(&rows[0], body, region, mine, words, used)
            {
                for &j in &run {
                    taken[j] = true;
                }
                out.push(f);
            }
            continue;
        }
        // A label centred down a band of rows between two rules (attention's "(A)" beside its four)
        // is the band's: its first row's, where its group starts.
        let mut grid_rows = grid_rows;
        let band = |r: &Vec<&Word>| run.iter().filter(|&&j| free[j].at < r[0].bbox.center().y).count();
        let mut bands: Vec<(usize, usize)> = Vec::new();
        let mut i = header_rows;
        while i < rows.len() {
            let mut j = i;
            while j < rows.len() && band(&rows[j]) == band(&rows[i]) {
                j += 1;
            }
            let labelled: Vec<usize> = (i..j).filter(|&k| !grid_rows[k][0].is_empty()).collect();
            if j - i >= 2 && labelled.len() == 1 {
                let k = labelled[0];
                let (top, bottom) = (rows[i].iter().map(|w| w.bbox.y0).fold(f32::MAX, f32::min), rows[j - 1].iter().map(|w| w.bbox.y1).fold(f32::MIN, f32::max));
                let label = rows[k].iter().filter(|w| col_of(&cols, w.bbox.center().x) == 0).map(|w| w.bbox.center().y).fold(0.0, |a, y| if a == 0.0 { y } else { a });
                // In the band's first row only when centred between its rows (attention's "(B)"
                // over two), not beside the first of them.
                let slack = if k > i { 0.25 } else { 0.1 };
                if (label - (top + bottom) / 2.0).abs() < slack * (bottom - top) {
                    grid_rows[i][0] = std::mem::take(&mut grid_rows[k][0]);
                    bands.push((i, j - i));
                }
            }
            i = j;
        }
        // A phrase across columns in a row of the body, its words a word space apart (attention's
        // "(E) positional embedding instead of sinusoids"): one cell over the columns it reaches and
        // the empty ones round it, when it's centred among them.
        let mut across: Vec<(usize, usize, usize)> = Vec::new();
        for r in header_rows..rows.len() {
            let mut ws = rows[r].clone();
            ws.sort_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));
            let mut k = 0;
            while k < ws.len() {
                let mut e = k;
                while e + 1 < ws.len() && ws[e + 1].bbox.x0 - ws[e].bbox.x1 < 0.4 * size {
                    e += 1;
                }
                let (c0, c1) = (col_of(&cols, ws[k].bbox.center().x), col_of(&cols, ws[e].bbox.center().x));
                let text = cell_text(&mut ws[k..=e].to_vec());
                let cells: Vec<&str> = grid_rows[r][c0..=c1].iter().map(|c| c.as_str()).filter(|c| !c.is_empty()).collect();
                if c1 > c0 && cells.join(" ") == text {
                    let (mut a, mut b) = (c0, c1);
                    while a > 1 && grid_rows[r][a - 1].is_empty() {
                        a -= 1;
                    }
                    while b + 1 < cols.len() && grid_rows[r][b + 1].is_empty() {
                        b += 1;
                    }
                    let centre = |a: usize, b: usize| (cols[a].0 + cols[b].1) / 2.0;
                    let mid = (ws[k].bbox.x0 + ws[e].bbox.x1) / 2.0;
                    if (centre(a, b) - mid).abs() > 0.15 * (cols[b].1 - cols[a].0) {
                        (a, b) = (c0, c1);
                    }
                    for c in &mut grid_rows[r][a..=b] {
                        c.clear();
                    }
                    grid_rows[r][a] = text;
                    across.push((r, a, b - a + 1));
                }
                k = e + 1;
            }
        }
        for &j in &run {
            taken[j] = true;
        }
        for k in mine {
            used[k] = true;
        }
        // Its header rows read as one; a header cell over the columns its text reaches, a band's
        // label down the band's rows.
        let flat = if header_rows > 1 && grid_rows.len() > header_rows { header_rows - 1 } else { 0 };
        let mut extent: Vec<Option<(f32, f32)>> = vec![None; cols.len()];
        for w in rows[..header_rows.min(rows.len())].iter().flatten() {
            let k = col_of(&cols, w.bbox.center().x);
            extent[k] = Some(extent[k].map_or((w.bbox.x0, w.bbox.x1), |(a, b)| (a.min(w.bbox.x0), b.max(w.bbox.x1))));
        }
        let starts: Vec<f32> = cols.iter().map(|c| c.0).collect();
        let grid_rows = one_header(grid_rows, header_rows);
        let mut spans = header_spans(&grid_rows[0], &extent, &starts, 0.5 * size);
        spans.extend(bands.iter().map(|&(i, n)| CellSpan { row: i - flat, col: 0, rows: n, cols: 1 }));
        spans.extend(across.iter().map(|&(r, c, n)| CellSpan { row: r - flat, col: c, rows: 1, cols: n }));
        out.push(Found { bbox: region, rows: grid_rows, header_rows: 1, method: TableMethod::Hybrid, order: None, cols: Vec::new(), spans, widths: Vec::new(), chars: Vec::new() });
    }
    Ok(())
}

/// A header row's columns: one from each phrase's start (words closer than half their height
/// are a phrase) to the next's, the last to `right`.
fn header_columns(header: &[&Word], right: f32) -> Vec<(f32, f32)> {
    let mut ws = header.to_vec();
    ws.sort_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));
    let mut starts: Vec<f32> = Vec::new();
    let mut end = f32::MIN;
    for w in ws {
        if starts.is_empty() || w.bbox.x0 - end >= 0.5 * w.bbox.height() {
            starts.push(w.bbox.x0);
        }
        end = w.bbox.x1;
    }
    starts.iter().enumerate().map(|(i, &s)| (s, starts.get(i + 1).map_or(right, |&n| n - 1.0))).collect()
}

/// The table a header leads: its row in the header's columns, then the body's rows; its words
/// used.
fn led_by_header(header: &[&Word], body: Vec<Vec<Vec<&Word>>>, bbox: Rect, mine: Vec<usize>, words: &[Word], used: &mut [bool]) -> Option<Found> {
    let mut rows = grid(&[header.to_vec()], &header_columns(header, bbox.x1), 1);
    rows.extend(body.iter().map(|r| r.iter().map(|c| cell_text(&mut c.clone())).collect::<Vec<String>>()));
    // A justified list's first line under a link's rule is no header.
    if justified_list(&rows) {
        return None;
    }
    let _ = words;
    body_rows(&body, used);
    for k in mine {
        used[k] = true;
    }
    Some(Found { bbox, rows, header_rows: 1, method: TableMethod::Hybrid, order: None, cols: Vec::new(), spans: Vec::new(), widths: Vec::new(), chars: Vec::new() })
}

/// A body's rows as text, its words used.
fn body_rows(body: &[Vec<Vec<&Word>>], used: &mut [bool]) -> Vec<Vec<String>> {
    for w in body.iter().flatten().flatten() {
        used[w.idx] = true;
    }
    body.iter().map(|r| r.iter().map(|c| cell_text(&mut c.clone())).collect()).collect()
}

/// The body under a header: the lines below `region` in the header's columns, a row from each
/// line with text in the first column (the others continue its cells: a wrapped value). Open
/// (`end` None), it runs to the next rule as wide, a gap of more than two lines, a line set in
/// another size (a heading), or a line that isn't in the columns (a paragraph); closed by a rule
/// at `end`, every line above it must fit. Each row's cells' words, and where the body ends; None
/// when no row follows (or a closed body doesn't fit).
fn run_on<'a>(cols: &[(f32, f32)], region: &Rect, end: Option<f32>, hs: &[Seg], words: &'a [Word], used: &[bool], size: f32) -> Option<(Vec<Vec<Vec<&'a Word>>>, f32)> {
    if cols.len() < 2 {
        return None;
    }
    let below: Vec<&Word> = words
        .iter()
        .enumerate()
        .filter(|(k, w)| !used[*k] && w.bbox.y0 >= region.y1 - 1.0 && end.is_none_or(|e| w.bbox.center().y < e) && w.bbox.x0 >= region.x0 - size && w.bbox.x1 <= region.x1 + size)
        .map(|(_, w)| w)
        .collect();
    let width = region.width();
    let mut rows: Vec<Vec<Vec<&Word>>> = Vec::new();
    let (mut last, mut bottom) = (region.y1, region.y1);
    for line in rows_of(below) {
        let top = line.iter().map(|w| w.bbox.y0).fold(f32::MAX, f32::min);
        let height = median(line.iter().map(|w| w.bbox.height()).collect());
        let ruled = hs.iter().any(|h| h.at > last && h.at < top && h.b - h.a >= 0.8 * width && h.a < region.x1 && h.b > region.x0);
        let off = line.iter().any(|w| w.bbox.x0 < cols[0].0 - 0.5 * size || cols.iter().skip(1).any(|c| w.bbox.x0 < c.0 - 1.0 && w.bbox.x1 > c.0 + 1.0));
        if ruled || top - last > 2.2 * size || (height - size).abs() > 0.25 * size || off {
            if end.is_some() {
                return None;
            }
            break;
        }
        let mut cells: Vec<Vec<&Word>> = vec![Vec::new(); cols.len()];
        for w in line.iter().copied() {
            cells[cols.iter().rposition(|c| w.bbox.x0 >= c.0 - 1.0).unwrap_or(0)].push(w);
        }
        match rows.last_mut() {
            Some(r) if cells[0].is_empty() => {
                for (c, ws) in r.iter_mut().zip(cells) {
                    c.extend(ws);
                }
            }
            None if cells[0].is_empty() => return None,
            _ => rows.push(cells),
        }
        last = line.iter().map(|w| w.bbox.y1).fold(f32::MIN, f32::max);
        bottom = last + 2.0;
    }
    (!rows.is_empty()).then_some((rows, bottom))
}

/// Borderless tables: three rows or more that split into short cells at the same places.
fn stream(tp: &TextPage, words: &[Word], used: &mut [bool], out: &mut Vec<Found>) {
    let free: Vec<&Word> = words.iter().enumerate().filter(|(k, _)| !used[*k]).map(|(_, w)| w).collect();
    if free.is_empty() {
        return;
    }
    let size = median(free.iter().map(|w| w.bbox.height()).collect()).max(4.0);
    let gap = size * 1.2;
    let rows = rows_of(free);
    // Cells of a row: words closer than `gap` together, each cell's in reading order.
    let cells_of = |row: &Vec<&Word>| -> Vec<(f32, f32, String)> {
        let mut ws = row.clone();
        ws.sort_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));
        let mut groups: Vec<(f32, f32, Vec<&Word>)> = Vec::new();
        for w in ws {
            match groups.last_mut() {
                Some(g) if w.bbox.x0 - g.1 < gap => {
                    g.1 = w.bbox.x1;
                    g.2.push(w);
                }
                _ => groups.push((w.bbox.x0, w.bbox.x1, vec![w])),
            }
        }
        groups.into_iter().map(|(x0, x1, g)| (x0, x1, reading_order(g).iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "))).collect()
    };
    let cells: Vec<Vec<(f32, f32, String)>> = rows.iter().map(cells_of).collect();
    let row_y: Vec<(f32, f32)> = rows
        .iter()
        .map(|r| (r.iter().map(|w| w.bbox.y0).fold(f32::MAX, f32::min), r.iter().map(|w| w.bbox.y1).fold(f32::MIN, f32::max)))
        .collect();
    let tabular = |c: &Vec<(f32, f32, String)>| c.len() >= 2 && c.iter().map(|x| x.2.chars().count()).sum::<usize>() / c.len() <= 28 && !c.iter().any(|x| x.2.contains("..") || x.2.contains(". ."));
    let mut i = 0;
    while i < rows.len() {
        if !tabular(&cells[i]) {
            i += 1;
            continue;
        }
        // A row's wrapped cell goes on below it, its key column (the first) empty: a statement's
        // transaction details over four lines under its date. Such a line is one cell, starting
        // where a later column of the rows above does (not an indented line of code, nor columns
        // of text running on side by side), close under the line before; the rows run on past it
        // when more follow, or it ends the last row.
        //
        // A single-cell group subheader (a category label between sections of a borderless table)
        // stays inside the leading column's horizontal slot with consistent row spacing and is
        // followed by a tabular row aligned with the established columns. Wide prose lines spanning
        // into later columns, sentences, captions, oversized headings, or multi-line paragraphs
        // break the run instead.
        let left = |r: usize| cells[r].first().map_or(f32::MAX, |c| c.0);
        let close = |r: usize| row_y[r].0 - row_y[r - 1].1 < 0.8 * size;
        let mut starts: Vec<f32> = cells[i][1..].iter().take(32).map(|c| c.0).collect();
        let mut col_spans: Vec<(f32, f32)> = cells[i].iter().take(32).map(|c| (c.0, c.1)).collect();
        let col_matches = |s: &(f32, f32), x0: f32, x1: f32| (x0 <= s.1 + 0.5 * gap && x1 >= s.0 - 0.5 * gap) || (x0 - s.0).abs() < gap * 1.5;
        let mut pitches: Vec<f32> = Vec::new();
        let mut groups: Vec<usize> = Vec::new();
        let mut wrapped: Vec<usize> = Vec::new();
        let (mut j, mut end) = (i + 1, i + 1);
        while j < rows.len() {
            if tabular(&cells[j]) {
                for c in &cells[j][1..] {
                    if starts.len() < 32 && !starts.iter().any(|&s| (s - c.0).abs() < 0.25 * gap) {
                        starts.push(c.0);
                    }
                }
                for &(x0, x1, _) in &cells[j] {
                    if let Some(s) = col_spans.iter_mut().find(|s| col_matches(s, x0, x1)) {
                        s.0 = s.0.min(x0);
                        s.1 = s.1.max(x1);
                    } else if col_spans.len() < 32 {
                        col_spans.push((x0, x1));
                        col_spans.sort_by(|a, b| a.0.total_cmp(&b.0));
                    }
                }
                if pitches.len() < 64 && !wrapped.last().is_some_and(|&w| w == j - 1) {
                    let p = row_y[j].0 - row_y[j - 1].0;
                    if p > 0.0 {
                        pitches.push(p);
                    }
                }
                end = j + 1;
            } else if cells[j].len() == 1 && starts.iter().any(|s| (left(j) - s).abs() < 0.5 * gap) && close(j) {
                wrapped.push(j);
            } else if cells[j].len() == 1
                && col_spans.len() >= 2
                && j + 1 < rows.len()
                && tabular(&cells[j + 1])
                && {
                    let (gx0, gx1, ref gtext) = cells[j][0];
                    let t = gtext.trim();
                    let label = !t.is_empty()
                        && t.chars().count() <= 40
                        && t.split_whitespace().count() <= 5
                        && !t.ends_with(['.', '?', '!'])
                        && !t.contains("..")
                        && !t.contains(". .")
                        && !crate::doc::caption(t);
                    let rtl = t.chars().any(crate::page::is_rtl);
                    let in_lead_col = if rtl {
                        let last = col_spans[col_spans.len() - 1];
                        let prev = col_spans[col_spans.len() - 2];
                        gx1 <= last.1 + 0.5 * gap && gx1 >= last.1 - 1.5 * gap && gx0 > prev.1 + 0.25 * size
                    } else {
                        gx0 >= col_spans[0].0 - 0.5 * gap && gx0 <= col_spans[0].0 + 1.5 * gap && gx1 < col_spans[1].0 - 0.25 * size
                    };
                    let gh = median(rows[j].iter().map(|w| w.bbox.height()).collect());
                    let same_scale = gh <= 1.4 * size && gh >= 0.7 * size;
                    let gap_above = row_y[j].0 - row_y[j - 1].0;
                    let gap_below = row_y[j + 1].0 - row_y[j].0;
                    let ref_pitch = if !pitches.is_empty() {
                        median(pitches.clone())
                    } else if j + 2 < rows.len() && tabular(&cells[j + 2]) {
                        row_y[j + 2].0 - row_y[j + 1].0
                    } else {
                        gap_below
                    }
                    .max(size);
                    let spaced = gap_above > 0.0
                        && gap_below > 0.0
                        && gap_above <= 4.0 * size
                        && gap_below <= 4.0 * size
                        && gap_above <= ref_pitch * 2.0
                        && gap_below <= ref_pitch * 2.0;
                    let mut hit = 0u32;
                    let mut all_aligned = true;
                    for &(cx0, cx1, _) in &cells[j + 1] {
                        if let Some(ci) = col_spans.iter().position(|s| col_matches(s, cx0, cx1)) {
                            hit |= 1u32 << ci;
                        } else {
                            all_aligned = false;
                            break;
                        }
                    }
                    label && in_lead_col && same_scale && spaced && all_aligned && hit.count_ones() >= 2
                }
            {
                groups.push(j);
            } else {
                break;
            }
            j += 1;
        }
        // The last row's wrapped lines.
        if j > end && (end..j).all(|r| wrapped.binary_search(&r).is_ok()) {
            end = j;
        }
        let mut j = end;
        let mut keyed: Vec<usize> = (i..j).filter(|&r| tabular(&cells[r])).collect();
        groups.retain(|&k| k < j);
        wrapped.retain(|&k| k < j);
        // A long first cell after a row's wrapped lines ends the rows: a statement's totals under
        // its transactions.
        if !wrapped.is_empty()
            && let Some(&r) = keyed.iter().find(|&&r| r > i && wrapped.binary_search(&(r - 1)).is_ok() && cells[r][0].2.split_whitespace().count() > 3)
        {
            j = r;
            keyed.retain(|&k| k < r);
            groups.retain(|&k| k < r);
            wrapped.retain(|&k| k < r);
        }
        // Rows keyed by a short first cell (a date, a number, a name) that have three cells or
        // more, or a label and its value ("Anschrift:"), wrap: not a chart's axis figures beside
        // the lines of the next column, nor columns of running text.
        let wide = median(keyed.iter().map(|&r| cells[r].len() as f32).collect()) >= 3.0;
        let labels = keyed.iter().filter(|&&r| cells[r][0].2.trim_end().ends_with(':')).count() * 2 >= keyed.len();
        let keys = keyed.iter().all(|&r| cells[r][0].2.split_whitespace().count() <= 3);
        if !wrapped.is_empty() && !(keys && (wide || labels)) {
            j = wrapped[0];
            keyed.retain(|&k| k < j);
            groups.retain(|&k| k < j);
        }
        // Or a header over one row (a VAT breakdown with one rate): three headings or more (a few
        // words each, no sentence: not a diagram's labels), no figures, over a row with figures in
        // two cells.
        let figure = |s: &str| s.chars().filter(|c| c.is_ascii_digit()).count() * 2 > s.chars().filter(|c| !c.is_whitespace()).count().max(1);
        let heading = |s: &str| !figure(s) && s.split_whitespace().count() <= 4 && !s.trim_end().ends_with('.');
        let head_and_row = keyed.len() == 2 && cells[keyed[0]].len() >= 3 && cells[keyed[0]].iter().all(|c| heading(&c.2)) && cells[keyed[1]].iter().filter(|c| figure(&c.2)).count() >= 2;
        if keyed.len() >= 3 || head_and_row {
            let mut xs: Vec<f32> = keyed.iter().flat_map(|&r| cells[r].iter().map(|c| c.0)).collect();
            xs.sort_by(f32::total_cmp);
            let mut anchors: Vec<(f32, usize)> = Vec::new();
            for x in xs {
                match anchors.last_mut() {
                    Some((a, n)) if x - *a < gap * 1.5 => {
                        *a = (*a * *n as f32 + x) / (*n + 1) as f32;
                        *n += 1;
                    }
                    _ => anchors.push((x, 1)),
                }
            }
            let min_use = ((keyed.len() as f32 * 0.3).ceil() as usize).max(2);
            let mut anchors: Vec<f32> = anchors.into_iter().filter(|(_, n)| *n >= min_use).map(|(a, _)| a).collect();
            // Columns of names and addresses (an author block) align too: a table has a column
            // of figures, or every row filled alike.
            let numeric = |s: &str| {
                let t = s.trim();
                !t.is_empty() && t.chars().filter(|c| c.is_ascii_digit()).count() * 2 >= t.chars().filter(|c| !c.is_whitespace()).count()
            };
            let regular = keyed.iter().all(|&r| cells[r].len() == anchors.len());
            // Each row's cells by the column nearest them, a row's wrapped lines into its own, and
            // each group subheader as its own row; and where each column's cells end, under the
            // first row (a header's needn't line up).
            let place = |anchors: &[f32]| {
                let mut table: Vec<Vec<String>> = Vec::new();
                let mut ends: Vec<Vec<f32>> = vec![Vec::new(); anchors.len()];
                for (ri, r) in cells[i..j].iter().enumerate() {
                    let row_idx = i + ri;
                    let is_group = groups.binary_search(&row_idx).is_ok();
                    if keyed.binary_search(&row_idx).is_ok() || is_group || table.is_empty() {
                        table.push(vec![String::new(); anchors.len()]);
                    }
                    let row = table.last_mut().unwrap();
                    for (x, x1, t) in r {
                        let k = anchors.iter().enumerate().min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs())).map(|(k, _)| k).unwrap_or(0);
                        if !row[k].is_empty() {
                            row[k].push(' ');
                        }
                        row[k].push_str(t);
                        if ri > 0 && !is_group {
                            ends[k].push(*x1);
                        }
                    }
                }
                (table, ends)
            };
            // A header (a first row without figures) makes each of its cells a column, also one
            // whose figures are few (a statement's deposits beside its withdrawals), if anything
            // below is in it.
            if anchors.len() >= 2 && cells[keyed[0]].iter().all(|c| !figure(&c.2)) {
                let mut with = anchors.clone();
                for c in &cells[keyed[0]] {
                    if with.iter().all(|&a| a < c.0 - gap * 1.5 || a > c.1 + gap) {
                        with.push(c.0);
                    }
                }
                with.sort_by(f32::total_cmp);
                let (t, _) = place(&with);
                anchors = with.iter().enumerate().filter(|&(k, a)| anchors.contains(a) || t[1..].iter().any(|r| !r[k].is_empty())).map(|(_, &a)| a).collect();
            }
            if anchors.len() >= 2 {
                let (mut table, mut ends) = place(&anchors);
                // Right-aligned figures of different widths start in two columns that no row fills
                // both of, their cells ending at one edge: one column (a statement's amounts).
                let mut k = 0;
                while k + 1 < ends.len() {
                    let both = table.iter().any(|r| !r[k].is_empty() && !r[k + 1].is_empty());
                    let edge = median(ends[k].iter().chain(&ends[k + 1]).copied().collect());
                    let aligned = !ends[k].is_empty() && !ends[k + 1].is_empty() && ends[k].iter().chain(&ends[k + 1]).all(|x| (x - edge).abs() < 0.5 * gap);
                    if both || !aligned {
                        k += 1;
                        continue;
                    }
                    for r in &mut table {
                        let t = r.remove(k + 1);
                        if !t.is_empty() {
                            r[k] = t;
                        }
                    }
                    let e = ends.remove(k + 1);
                    ends[k].extend(e);
                    anchors.remove(k + 1);
                }
                let figures = (0..anchors.len()).any(|c| {
                    let filled: Vec<&String> = table.iter().map(|r: &Vec<String>| &r[c]).filter(|s| !s.is_empty()).collect();
                    filled.len() >= 2 && filled.iter().filter(|s| numeric(s)).count() * 2 >= filled.len()
                });
                // A header over a single row (an account with one transaction this month): figures in
                // two of its columns.
                let headed = anchors.len() >= 3 && table.len() >= 2 && table[0].iter().filter(|c| !c.is_empty()).count() >= 3 && table[0].iter().all(|c| !figure(c)) && table[table.len() - 1].iter().filter(|c| numeric(c)).count() >= 2;
                // Blocks side by side in different sizes, not a table's rows (a statement's calendar in
                // 6 points beside its amount due in 11 and its points in 7): in half its rows a word
                // larger than the row's own type by 40%.
                let larger = |r: usize| {
                    let m = median(rows[r].iter().map(|w| w.bbox.height()).collect());
                    rows[r].iter().any(|w| w.bbox.height() > 1.4 * m)
                };
                let mixed = keyed.iter().filter(|&&r| larger(r)).count() * 2 >= keyed.len();
                // The page's own columns, not a table's: the same columns go on, line after line
                // at the same left edges, as far past the rows as they are tall. A report set in
                // three columns reads as rows wherever a few of its lines happen to be short
                // enough (census P60-282 page 10, where four rows of body text came out a table
                // and left the columns around them spliced into one paragraph); a table's columns
                // start where the rest of the page's lines don't.
                let at_anchors = |r: usize| anchors.iter().all(|&a| cells[r].iter().any(|c| (c.0 - a).abs() < 0.5 * gap));
                let top = |r: usize| rows[r].iter().map(|w| w.bbox.y0).fold(f32::MAX, f32::min);
                // The rows' own spacing, so that a run goes on line by line and doesn't jump a
                // gap to the next block of the page.
                let pitch = median((i..j - 1).map(|r| top(r + 1) - top(r)).collect()).max(size);
                let run_on = |mut r: usize, step: isize| {
                    let mut n = 0;
                    while let Some(next) = r.checked_add_signed(step).filter(|&q| q < rows.len()) {
                        if !at_anchors(next) || (top(next) - top(r)).abs() > 1.5 * pitch {
                            break;
                        }
                        (r, n) = (next, n + 1);
                    }
                    n
                };
                let page_columns = anchors.len() >= 3 && run_on(i, -1) + run_on(j - 1, 1) >= j - i;
                if mixed || page_columns || (!figures && !regular && !headed) || justified_list(&table) {
                    i = j;
                    continue;
                }
                let mine: Vec<&Word> = rows[i..j].iter().flatten().copied().collect();
                let bbox = mine.iter().fold(Rect::EMPTY, |r, w| r.union(&w.bbox));
                let order = mine.iter().map(|w| w.line).min();
                for w in &mine {
                    used[w.idx] = true;
                }
                let _ = tp;
                // The header's cells' extents, each by the column nearest it.
                let mut extent: Vec<Option<(f32, f32)>> = vec![None; anchors.len()];
                for (x, x1, _) in &cells[keyed[0]] {
                    let k = anchors.iter().enumerate().min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs())).map_or(0, |(k, _)| k);
                    extent[k] = Some(extent[k].map_or((*x, *x1), |(a, b)| (a.min(*x), b.max(*x1))));
                }
                let spans = header_spans(&table[0], &extent, &anchors, 0.5 * gap);
                out.push(Found { bbox, rows: table, header_rows: 1, method: TableMethod::Stream, order, cols: Vec::new(), spans, widths: Vec::new(), chars: Vec::new() });
            }
        }
        i = j;
    }
}

/// Ruled tables that are only a header (a statement's: its body unruled, under it): each runs on
/// below in its columns (the header's vertical rules), before the rules under the body's totals
/// take its figures without their labels.
fn ruled_heads(hs: &[Seg], words: &[Word], used: &mut [bool], out: &mut [Found]) {
    let size = median(words.iter().map(|w| w.bbox.height()).collect()).max(4.0);
    let figure = |s: &str| s.chars().filter(|c| c.is_ascii_digit()).count() * 2 > s.chars().filter(|c| !c.is_whitespace()).count().max(1);
    for t in out.iter_mut() {
        // A header: a few rows of short headings, no figures.
        if t.method != TableMethod::Lattice || t.rows.len() > 3 || t.rows.iter().flatten().any(|c| figure(c) || c.chars().count() > 40) {
            continue;
        }
        let Some((body, bottom)) = run_on(&t.cols, &t.bbox, None, hs, words, used, size) else { continue };
        // A statement's body: rows of short figures beside their labels (most rows have one), not
        // a paragraph or a note below a small ruled table.
        let value = |c: &Vec<&Word>| c.iter().map(|w| w.text.chars().count() + 1).sum::<usize>();
        let figures = body.iter().filter(|r| r[1..].iter().any(|c| c.iter().any(|w| figure(&w.text)))).count();
        if body.len() < 3 || figures * 10 < body.len() * 6 || body.iter().any(|r| r[1..].iter().any(|c| value(c) > 26)) {
            continue;
        }
        // A group's heading over several columns ("This Month" over three) heads each of them.
        let mut head = std::mem::take(&mut t.rows);
        for r in 0..head.len().saturating_sub(1) {
            for c in 1..head[r].len() {
                if head[r][c].is_empty() && !head[r][c - 1].is_empty() && !head[r + 1][c].is_empty() {
                    head[r][c] = head[r][c - 1].clone();
                }
            }
        }
        let n = head.len();
        // A label wrapped over two lines is one row's: the first line alone (not a section's
        // heading, which ends in ':') before the line with the figures.
        let mut rows: Vec<Vec<String>> = Vec::new();
        for row in body_rows(&body, used) {
            match rows.last_mut() {
                Some(prev) if prev[1..].iter().all(String::is_empty) && !prev[0].ends_with(':') && row[1..].iter().any(|c| !c.is_empty()) => {
                    prev[0] = format!("{} {}", prev[0], row[0]);
                    prev[1..].clone_from_slice(&row[1..]);
                }
                _ => rows.push(row),
            }
        }
        head.extend(rows);
        t.rows = one_header(head, n);
        // Its header rows are one now, each column headed: no cell spans them.
        t.spans.clear();
        t.bbox.y1 = bottom;
    }
}

/// The page's tables; `code[line]` marks lines set in a fixed-pitch font (no stream tables).
/// A header cell whose text reaches over the empty header cells right of it heads them too ("Percent
/// change (2023 less 2022)" over its estimate and margin): one cell over them. `extent`: each
/// header cell's words' extent; `starts`: where each column starts.
fn header_spans(header: &[String], extent: &[Option<(f32, f32)>], starts: &[f32], slack: f32) -> Vec<CellSpan> {
    let mut out = Vec::new();
    let n = header.len().min(extent.len()).min(starts.len());
    let mut c = 0;
    while c < n {
        let mut k = c + 1;
        if let (false, Some((_, x1))) = (header[c].is_empty(), extent[c]) {
            while k < n && header[k].is_empty() && x1 > starts[k] + slack {
                k += 1;
            }
        }
        if k > c + 1 {
            out.push(CellSpan { row: 0, col: c, rows: 1, cols: k - c });
        }
        c = k;
    }
    out
}

/// A form's checkboxes, squares of four short rules (3 to 12 points a side): no table's grid (their
/// sides made a W-4's 8-point columns and rows, its labels squeezed into one beside them). The
/// rules' indices.
fn checkboxes(rules: &[Rect], cancel: &CancelToken, scan_ops: &mut usize) -> Result<std::collections::HashSet<usize>> {
    let short = |len: f32| (3.0..=12.0).contains(&len);
    let mut hs: Vec<usize> = (0..rules.len()).filter(|&k| finite_rect(&rules[k]) && rules[k].width() >= rules[k].height() && short(rules[k].width())).collect();
    let mut vs: Vec<usize> = (0..rules.len()).filter(|&k| finite_rect(&rules[k]) && rules[k].width() < rules[k].height() && short(rules[k].height())).collect();
    hs.sort_by(|&a, &b| rules[a].x0.total_cmp(&rules[b].x0));
    vs.sort_by(|&a, &b| rules[a].center().x.total_cmp(&rules[b].center().x));
    let near = |a: f32, b: f32| (a - b).abs() <= 1.5;
    let mut out = std::collections::HashSet::new();
    let mut ops = 0usize;
    for (n, &i) in hs.iter().enumerate() {
        let a = rules[i];
        for &j in &hs[n + 1..] {
            let b = rules[j];
            if b.x0 - a.x0 > 1.5 {
                break;
            }
            check_cancel(cancel, &mut ops)?;
            if ops > MAX_CHECKBOX_OPS {
                *scan_ops = scan_ops.saturating_add(ops);
                return Ok(out);
            }
            let (top, bottom) = (a.center().y.min(b.center().y), a.center().y.max(b.center().y));
            if !near(a.x1, b.x1) || !short(bottom - top) {
                continue;
            }
            let side = |x: f32| {
                let lo = vs.partition_point(|&v| rules[v].center().x < x - 1.5);
                vs[lo..].iter().copied().take_while(|&v| rules[v].center().x <= x + 1.5).find(|&v| rules[v].y0 <= top + 1.5 && rules[v].y1 >= bottom - 1.5)
            };
            if let (Some(l), Some(r)) = (side(a.x0), side(a.x1)) {
                out.extend([i, j, l, r]);
            }
        }
    }
    *scan_ops = scan_ops.saturating_add(ops);
    Ok(out)
}

pub(crate) fn find(tp: &TextPage, rules: &[Rect], mode: Tables, code: &[bool], cancel: &CancelToken, scan_ops: &mut usize) -> Result<Vec<Found>> {
    let words = words(tp);
    let mut used = vec![false; words.len()];
    let mut out = Vec::new();
    if matches!(mode, Tables::Auto | Tables::Lattice) && !rules.is_empty() {
        let boxes = checkboxes(rules, cancel, scan_ops)?;
        // Drop non-finite rule rectangles before clustering/merging (T14-001/T14-002 guard).
        let rules: Vec<Rect> = rules.iter().enumerate().filter(|(k, r)| !boxes.contains(k) && finite_rect(r)).map(|(_, r)| *r).collect();
        let hs = merge(rules.iter().filter(|r| r.width() >= r.height()).map(|r| Seg { at: (r.y0 + r.y1) / 2.0, a: r.x0, b: r.x1 }).collect());
        let vs = merge(rules.iter().filter(|r| r.width() < r.height()).map(|r| Seg { at: (r.x0 + r.x1) / 2.0, a: r.y0, b: r.y1 }).collect());
        let h_used = lattice(&hs, &vs, &words, &mut used, &mut out, cancel, scan_ops)?;
        ruled_heads(&hs, &words, &mut used, &mut out);
        hybrid(&hs, &h_used, &words, code, &mut used, &mut out, &mut Scan { page_w: tp.size.w, cancel, scan_ops })?;
    }
    let mut code_words = vec![false; words.len()];
    if matches!(mode, Tables::Auto | Tables::Stream) {
        for (k, w) in words.iter().enumerate() {
            if code.get(w.line).copied().unwrap_or(false) && !used[k] {
                used[k] = true;
                code_words[k] = true;
            }
        }
        stream(tp, &words, &mut used, &mut out);
        *scan_ops = scan_ops.saturating_add(words.len());
    }
    // Each word a cell holds, by the table whose box holds it: every character in one cell or in
    // the flow, never both (a line across a table's edge gave its words to the cells and stayed a
    // paragraph: the 1040's "must sign ... Date").
    for (k, w) in words.iter().enumerate() {
        if used[k] && !code_words[k]
            && let Some(t) = out.iter().position(|t| t.bbox.contains(w.bbox.center()))
        {
            out[t].chars.push(w.chars.clone());
        }
    }
    Ok(out)
}
