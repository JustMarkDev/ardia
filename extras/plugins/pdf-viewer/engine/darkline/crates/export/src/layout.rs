//! Plain text keeping the page's layout: words at columns from their position, blank lines for
//! gaps (`pdftotext -layout`).

use reader_core::{Rect, TextPage};

fn median(mut v: Vec<f32>) -> Option<f32> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f32::total_cmp);
    Some(v[v.len() / 2])
}

/// Lines grouped into visual rows (lines whose vertical extents overlap), top to bottom; each
/// row's lines sorted left to right.
fn rows(tp: &TextPage) -> Vec<Vec<usize>> {
    let vertical = vertical_lines(tp);
    let mut order: Vec<usize> = (0..tp.lines.len()).filter(|&i| !tp.lines[i].chars.is_empty() && !vertical.contains(&i)).collect();
    order.sort_by(|&a, &b| {
        let (ra, rb) = (&tp.lines[a].bbox, &tp.lines[b].bbox);
        ((ra.y0 + ra.y1) * 0.5).total_cmp(&((rb.y0 + rb.y1) * 0.5))
    });
    let mut out: Vec<(Rect, Vec<usize>)> = Vec::new();
    for i in order {
        let b = tp.lines[i].bbox;
        if let Some((rb, members)) = out.last_mut() {
            let overlap = b.y1.min(rb.y1) - b.y0.max(rb.y0);
            if overlap > 0.5 * b.height().min(rb.height()) {
                *rb = rb.union(&b);
                members.push(i);
                continue;
            }
        }
        out.push((b, vec![i]));
    }
    for (_, m) in &mut out {
        m.sort_by(|&a, &b| tp.lines[a].bbox.x0.total_cmp(&tp.lines[b].bbox.x0));
    }
    out.into_iter().map(|(_, m)| m).collect()
}

/// Lines set vertically (rotated margin notes, spine text): their boxes span many rows, so
/// layout leaves them out of the grid and prints them after it.
fn vertical_lines(tp: &TextPage) -> Vec<usize> {
    let lh = median(tp.lines.iter().map(|l| l.bbox.height()).collect()).unwrap_or(12.0);
    (0..tp.lines.len())
        .filter(|&i| {
            let l = &tp.lines[i];
            let b = l.bbox;
            let dir = tp.chars.get(l.chars.start).map(|c| c.quad.direction()).unwrap_or(reader_core::Point::new(1.0, 0.0));
            dir.y.abs() > 0.7 || (b.height() > 3.0 * lh && b.height() > 2.0 * b.width())
        })
        .collect()
}

fn char_width(tp: &TextPage) -> f32 {
    median(tp.chars.iter().filter(|c| !c.synthetic && !c.c.is_whitespace()).map(|c| c.quad.bbox().width()).filter(|w| *w > 0.1).collect()).unwrap_or(5.0).max(1.0)
}

/// Maximum column padding added in one gap so an extreme glyph coordinate cannot inflate layout
/// text into a gigabyte of spaces (T14-004 regression guard).
const MAX_COLUMN_PAD: usize = 4096;

/// The page as a character grid: words at columns from their x position, blank lines for gaps.
pub fn layout(tp: &TextPage) -> String {
    let cw = char_width(tp);
    let lh = median(tp.lines.iter().map(|l| l.bbox.height()).collect()).unwrap_or(12.0).max(1.0);
    let left = tp.lines.iter().map(|l| l.bbox.x0).filter(|x| x.is_finite()).fold(f32::INFINITY, f32::min);
    if !left.is_finite() {
        return String::new();
    }
    let mut out = String::new();
    let mut prev_bottom: Option<f32> = None;
    for row in rows(tp) {
        let top = row.iter().map(|&i| tp.lines[i].bbox.y0).fold(f32::INFINITY, f32::min);
        let bottom = row.iter().map(|&i| tp.lines[i].bbox.y1).fold(f32::NEG_INFINITY, f32::max);
        if let Some(pb) = prev_bottom {
            let blank = ((top - pb) / lh).floor().clamp(0.0, 2.0) as usize;
            for _ in 0..blank {
                out.push('\n');
            }
        }
        prev_bottom = Some(bottom);
        // Each line at the column of its left edge; within a line its own spacing stays.
        let mut words: Vec<(f32, String)> = row.iter().map(|&i| (tp.lines[i].bbox.x0, tp.text_range(tp.lines[i].chars.clone()))).collect();
        words.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut cur = 0usize;
        let mut s = String::new();
        for (x, w) in words {
            // Regression guard (T14-004): clamp column index per glyph so an out-of-range or
            // non-finite x coordinate cannot pad a row with unbounded spaces.
            let raw = if x.is_finite() { ((x - left) / cw).round().max(0.0) } else { 0.0 };
            let mut col = (raw.min((cur.saturating_add(MAX_COLUMN_PAD)) as f32)) as usize;
            if cur > 0 && col <= cur {
                col = cur + 1;
            }
            col = col.min(cur.saturating_add(MAX_COLUMN_PAD));
            while cur < col {
                s.push(' ');
                cur += 1;
            }
            s.push_str(&w);
            cur += w.chars().count();
        }
        out.push_str(s.trim_end());
        out.push('\n');
    }
    for i in vertical_lines(tp) {
        out.push('\n');
        out.push_str(&tp.text_range(tp.lines[i].chars.clone()));
    }
    while out.ends_with('\n') {
        out.pop();
    }
    out
}
