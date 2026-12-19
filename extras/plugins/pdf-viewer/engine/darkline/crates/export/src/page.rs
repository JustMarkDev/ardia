//! Pass 1, a page at a time (pages in parallel): the page read with styles, its lines as
//! styled spans, its tables and figures, its lines grouped into blocks, and their reading order.

use crate::model::{Link, Span, TableMethod};
use crate::tables::{self, Found};
use crate::{ImageWriter, Tables};
use reader_core::outline::HeadingLines;
use reader_core::{CancelToken, Document, Error, LinkTarget, PageContent, Point, Quad, Rect, Size, TextPage, TextSource};
use std::ops::Range;

/// Per-page heuristic comparison budget for line-joining / grouping scans (T14-003 regression
/// guard): keeps single-page flow/export conversion linear in practice and falls back to linear
/// extraction rather than running uncapped quadratic scans on synthetic pages with thousands of
/// isolated lines.
const MAX_LINE_SCAN_OPS: usize = 500_000;

fn check_cancel(cancel: &CancelToken, ops: &mut usize) -> reader_core::Result<()> {
    *ops += 1;
    if (*ops & 1023) == 0 && cancel.is_cancelled() {
        return Err(Error::cancelled());
    }
    Ok(())
}

/// A line of text with its styled spans.
pub(crate) struct Line {
    pub spans: Vec<Span>,
    /// The spans' text.
    pub text: String,
    pub bbox: Rect,
    /// The size most of its characters are set in.
    pub size: f32,
    /// All (or nearly all) of it is bold.
    pub bold: bool,
    /// Most of it is in a fixed-pitch font.
    pub mono: bool,
    /// A fixed-pitch character's advance (code indentation), 0 when not monospace.
    pub advance: f32,
    /// Its place in the page's own order (the content stream's).
    pub order: usize,
    /// Its characters in the page's text (two when a footnote mark set apart joined it).
    pub chars: Vec<Range<usize>>,
    /// Joined from pieces drawn apart on one baseline (a label and its value).
    pub pieces: bool,
    /// Drawn in render mode 3 (`3 Tr`, an OCR layer over a scan): never visible in a figure's
    /// image, so never one of the figure's labels.
    pub invisible: bool,
}

/// Something on a page, in reading order.
pub(crate) enum Item {
    Lines(Vec<Line>),
    /// `bbox`: the region it covers (on the page); `lines`: the page's text in it (cells, labels),
    /// each line's characters and box.
    Table { rows: Vec<Vec<String>>, header_rows: usize, method: TableMethod, spans: Vec<crate::model::CellSpan>, widths: Vec<f32>, bbox: Rect, lines: Vec<(Range<usize>, Rect)> },
    Figure { path: Option<String>, bbox: Rect, lines: Vec<(Range<usize>, Rect)> },
}

/// What pass 1 keeps of a page.
pub(crate) struct PageDraft {
    pub page: usize,
    pub size: Size,
    pub items: Vec<Item>,
    pub source: TextSource,
    /// For the heading heuristic (untagged documents).
    pub heading_lines: Option<HeadingLines>,
    /// The tagged headings on this page: level, the box their marked content covers (when
    /// found) and text.
    pub tagged: Vec<(u8, Option<Rect>, String)>,
    /// Characters it has (0: no text).
    pub chars: usize,
    /// Glyphs drawn with no Unicode mapping.
    pub unmapped: usize,
    /// Text left out of the flow: lines set vertically (margin stamps, spine text).
    pub left: Vec<Range<usize>>,
    /// Form fields' boxes on it (widget annotations).
    pub fields: usize,
    /// How it was turned to read upright (its boxes are the turned page's).
    pub turn: Turn,
    /// Deterministic heuristic scan-step count accumulated across table/figure/line/block passes.
    pub scan_ops: usize,
}

/// The structure tree's headings by page: level, marked-content ids, alternate text.
pub(crate) type Tagged = std::collections::HashMap<usize, Vec<(u8, Vec<i32>, Option<String>)>>;

/// How pass 1 reads a page.
pub(crate) struct Read<'a> {
    pub tables: Tables,
    pub headings: bool,
    pub images: Option<&'a dyn ImageWriter>,
    /// The structure tree's headings by page: level, marked-content ids, alternate text.
    pub tagged: Option<&'a Tagged>,
}

/// Scripts written without spaces between words, and their punctuation.
pub(crate) fn is_cjk(c: char) -> bool {
    let u = c as u32;
    matches!(u, 0x2E80..=0x9FFF | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFFEF | 0x20000..=0x3FFFF) && !matches!(u, 0x3130..=0x318F)
}

fn median(mut v: Vec<f32>) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f32::total_cmp);
    v[v.len() / 2]
}

#[derive(Clone, Copy, Default)]
struct Flags {
    bold: bool,
    italic: bool,
    mono: bool,
}

/// Bold, italic and monospace for each of the page's styles (`TextChar::style` - 1); `hidden`:
/// the fonts drawn invisibly (an OCR layer over a scan).
fn style_flags(tp: &TextPage, hidden: &[u32]) -> Vec<Flags> {
    let n = tp.styles.len();
    let mut count = vec![0usize; n];
    let mut cjk = vec![0usize; n];
    let mut widths: Vec<(f32, f32, std::collections::HashSet<char>)> = vec![(f32::MAX, 0.0, Default::default()); n];
    for c in &tp.chars {
        if c.style == 0 || c.synthetic || c.c.is_whitespace() {
            continue;
        }
        let i = c.style as usize - 1;
        count[i] += 1;
        cjk[i] += is_cjk(c.c) as usize;
        let w = c.quad.bbox().width() / c.size.max(0.1);
        // Upright glyphs only (a turned glyph's box isn't its width); Latin letters and digits
        // only: ideographs and Hangul are all an em wide in any font.
        let [p0, p1, ..] = c.quad.points;
        let upright = (p1.y - p0.y).abs() <= 0.05 * (p1.x - p0.x).abs();
        if c.c.is_ascii_alphanumeric() && upright && w > 0.0 {
            let e = &mut widths[i];
            e.0 = e.0.min(w);
            e.1 = e.1.max(w);
            if e.2.len() < 8 && c.c.is_ascii_alphabetic() {
                e.2.insert(c.c);
            }
        }
    }
    // The body's ink: that of the style most characters are set in (bold type covers more).
    let body = (0..n).filter(|&i| tp.styles[i].weight < 600 && !tp.styles[i].bold).max_by_key(|&i| count[i]);
    let body_ink = body.map(|i| tp.styles[i].ink).unwrap_or(0.0);
    // Ink tells bold only within a family (a sans covers more than a serif at the same weight).
    let family = |n: &str| n.split(['-', ',']).next().unwrap_or("").to_ascii_lowercase();
    let body_family = body.map(|i| family(&tp.styles[i].name)).unwrap_or_default();
    tp.styles
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let same_family = s.name.is_empty() || body_family.is_empty() || family(&s.name) == body_family;
            let bold = s.bold || s.weight >= 600 || (s.weight == 0 && same_family && s.ink > 0.0 && body_ink > 0.0 && s.ink > body_ink * 1.18);
            // Every glyph as wide, over enough different letters: fixed pitch, whatever the
            // font says (tabular figures alone don't count).
            let (lo, hi, letters) = &widths[i];
            let spread = if letters.len() >= 2 && *hi > 0.0 { (hi - lo) / hi } else { 0.0 };
            let uniform = count[i] >= 8 && letters.len() >= 6 && *hi > 0.0 && spread < 0.03;
            // The font's own fixed-pitch flag, when two letters or more were measured and don't
            // say otherwise (the Chinese UDHR's ArialUnicodeMS says fixed pitch, its Latin letters
            // 0.28 to 0.67 em; digits are all one width in most fonts) and its text isn't mostly
            // ideographs (every CJK font is an em a character).
            let flagged = s.mono && letters.len() >= 2 && spread < 0.03 && cjk[i] * 2 < count[i];
            // An OCR layer, drawn invisibly over its scan, is the page's words in whatever font
            // was to hand (often Courier): never code.
            let ocr = hidden.contains(&s.font);
            Flags { bold, italic: s.italic, mono: (flagged || uniform) && !ocr }
        })
        .collect()
}

/// A line's characters (within `range`, the page's caret positions) as spans.
fn read_line(tp: &TextPage, li: usize, flags: &[Flags], links: &[(Rect, Link)], range: Option<&Range<usize>>) -> Option<Line> {
    let l = &tp.lines[li];
    let mut idx: Vec<usize> = l.chars.clone().collect();
    if let Some(r) = range {
        idx.retain(|i| r.contains(i));
    }
    let real: Vec<usize> = idx.iter().copied().filter(|&i| !tp.chars[i].synthetic && !tp.chars[i].c.is_whitespace()).collect();
    if real.is_empty() {
        return None;
    }
    let size = median(real.iter().map(|&i| tp.chars[i].size).collect());
    let base = median(real.iter().filter(|&&i| tp.chars[i].size >= 0.9 * size).map(|&i| tp.chars[i].quad.points[3].y).collect());
    let flag = |i: usize| {
        let s = tp.chars[i].style;
        if s == 0 { Flags::default() } else { flags.get(s as usize - 1).copied().unwrap_or_default() }
    };
    let n = real.len();
    let mono_n = real.iter().filter(|&&i| flag(i).mono).count();
    // Bold over the line's own text: footnote marks after a bold name are set plain.
    let raised = |i: usize| tp.chars[i].size < 0.8 * size && tp.chars[i].quad.points[3].y < base - 0.15 * size;
    let own: Vec<usize> = real.iter().copied().filter(|&i| !raised(i)).collect();
    let own = if own.is_empty() { &real } else { &own };
    let bold_n = own.iter().filter(|&&i| flag(i).bold).count();
    let mono = mono_n * 5 >= n * 4;
    let advance = if mono { median(real.iter().map(|&i| tp.chars[i].quad.bbox().width()).collect()) } else { 0.0 };
    let mut spans: Vec<Span> = Vec::new();
    let mut prev = Flags::default();
    let mut prev_sup = false;
    let mut prev_link: Option<usize> = None;
    // The last span's style, to add to it without making a span (or a string) per character.
    let mut last: Option<(bool, bool, bool, bool, Option<usize>)> = None;
    let mut push = |spans: &mut Vec<Span>, key: (bool, bool, bool, bool, Option<usize>), text: &str| {
        if last == Some(key)
            && let Some(s) = spans.last_mut()
        {
            s.text.push_str(text);
            return;
        }
        last = Some(key);
        let (bold, italic, code, sup, link) = key;
        spans.push(Span { text: text.to_string(), bold, italic, code, sup, link: link.map(|j| links[j].1.clone()), note: None });
    };
    for (k, &i) in idx.iter().enumerate() {
        let ch = &tp.chars[i];
        if ch.synthetic || ch.c.is_whitespace() {
            // A gap: one space, several in code (the gap's width in characters), none between
            // two CJK characters a justified line spread apart.
            let before = idx[..k].iter().rev().map(|&j| &tp.chars[j]).find(|c| !c.synthetic && !c.c.is_whitespace());
            let after = idx[k + 1..].iter().map(|&j| &tp.chars[j]).find(|c| !c.synthetic && !c.c.is_whitespace());
            let (Some(b), Some(a)) = (before, after) else { continue };
            if spans.last().is_some_and(|s| s.text.ends_with(' ')) && !mono {
                continue;
            }
            let gap = a.quad.bbox().x0 - b.quad.bbox().x1;
            if is_cjk(b.c) && is_cjk(a.c) && gap.abs() < 0.6 * size {
                continue;
            }
            let count = if mono && advance > 0.0 { ((gap / advance).round() as usize).clamp(1, 80) } else { 1 };
            const SPACES: &str = "                                                                                ";
            push(&mut spans, (prev.bold, prev.italic, prev.mono && !mono, prev_sup, prev_link), &SPACES[..count]);
            continue;
        }
        // A soft hyphen inside a line: drawn (it has width), it's a hyphen the reader sees (TeX's
        // fonts map theirs to U+00AD: the CV's "high-impact"); undrawn, nothing.
        if ch.c == '\u{00AD}' && k + 1 < idx.len() {
            if ch.quad.bbox().width() > 0.15 * ch.size {
                push(&mut spans, (prev.bold, prev.italic, prev.mono && !mono, prev_sup, prev_link), "-");
            }
            continue;
        }
        let f = flag(i);
        let b = ch.quad.bbox();
        let sup = raised(i);
        let centre = b.center();
        let link = links.iter().position(|(r, _)| r.contains(centre));
        let mut buf = [0u8; 4];
        push(&mut spans, (f.bold, f.italic, f.mono && !mono, sup, link), ch.c.encode_utf8(&mut buf));
        prev = f;
        prev_sup = sup;
        prev_link = link;
    }
    // Spaces at a span's edges belong outside its emphasis.
    let text: String = spans.iter().map(|s| s.text.as_str()).collect();
    let bbox = real.iter().fold(Rect::EMPTY, |r, &i| r.union(&tp.chars[i].quad.bbox()));
    let chars = std::iter::once(idx[0]..idx[idx.len() - 1] + 1).collect();
    Some(Line { spans, text, bbox, size, bold: bold_n * 10 >= own.len() * 9, mono, advance, order: li, chars, pieces: false, invisible: false })
}

/// A right-to-left letter (Hebrew, Arabic and their kin).
pub(crate) fn is_rtl(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF)
}

/// Things top to bottom, those on one row (their tops within half a height) left to right.
pub(crate) fn in_rows<T>(v: Vec<T>, bbox: impl Fn(&T) -> Rect) -> Vec<T> {
    rows(v, bbox).into_iter().flatten().collect()
}

/// Things in rows top to bottom (their tops within half a height), each row left to right.
pub(crate) fn rows<T>(mut v: Vec<T>, bbox: impl Fn(&T) -> Rect) -> Vec<Vec<T>> {
    v.sort_by(|a, b| bbox(a).y0.total_cmp(&bbox(b).y0));
    let mut rows: Vec<Vec<T>> = Vec::new();
    for t in v {
        let b = bbox(&t);
        match rows.last_mut() {
            Some(row) if (b.y0 - bbox(&row[0]).y0).abs() < 0.5 * b.height().min(bbox(&row[0]).height()) => row.push(t),
            _ => rows.push(vec![t]),
        }
    }
    for row in &mut rows {
        row.sort_by(|a, b| bbox(a).x0.total_cmp(&bbox(b).x0));
    }
    rows
}

/// Lines set vertically (margin stamps, spine text).
fn vertical(tp: &TextPage, li: usize) -> bool {
    let l = &tp.lines[li];
    let dir = tp.chars.get(l.chars.start).map(|c| c.quad.direction()).unwrap_or(reader_core::Point::new(1.0, 0.0));
    dir.y.abs() > 0.7
}

/// A page's drawn figures: rows of vertical labels (not in a table, nor on an image figure),
/// each line within two line widths of the next, six or more, most a word or two and starting
/// or ending on one line; rows one above another joined when the
/// drawing between them is at most 2.5 times as tall as they are (a diagram's rows of labels);
/// six lines or more, an inch or more each way.
/// Each figure's box (its labels' and the drawing between them) and its lines.
fn drawn_figures(tp: &TextPage, in_table: &dyn Fn(&Rect) -> Option<usize>, images: &[Rect]) -> Vec<(Rect, Vec<usize>)> {
    let mut groups: Vec<(Rect, Vec<usize>)> = Vec::new();
    for li in (0..tp.lines.len()).filter(|&li| vertical(tp, li) && in_table(&tp.lines[li].bbox).is_none()) {
        let b = tp.lines[li].bbox;
        let d = 2.0 * b.width().max(4.0);
        let near = Rect::new(b.x0 - d, b.y0 - d, b.x1 + d, b.y1 + d);
        let mut g = (b, vec![li]);
        groups.retain(|(r, ls)| {
            if r.intersect(&near).area() > 0.0 {
                g.0 = g.0.union(r);
                g.1.extend(ls);
                false
            } else {
                true
            }
        });
        groups.push(g);
    }
    // Rows of labels only: most words of a row start or end on one line, and are a word or two
    // each (not a map's names, nor a drawing's title block).
    groups.retain(|(_, ls)| {
        let n = ls.len();
        let aligned = |edge: fn(&Rect) -> f32| {
            let mut v: Vec<f32> = ls.iter().map(|&li| edge(&tp.lines[li].bbox)).collect();
            v.sort_by(f32::total_cmp);
            let m = v[n / 2];
            v.iter().filter(|&&y| (y - m).abs() <= 2.0).count() * 5 >= n * 4
        };
        let short = ls.iter().filter(|&&li| tp.chars[tp.lines[li].chars.clone()].iter().filter(|c| c.c == ' ').count() <= 1).count();
        n >= 6 && short * 5 >= n * 4 && (aligned(|r| r.y0) || aligned(|r| r.y1))
    });
    // Rows of labels above and below a drawing: one figure.
    let mut i = 0;
    while i < groups.len() {
        let j = (0..groups.len()).find(|&j| {
            let (a, b) = (&groups[i].0, &groups[j].0);
            let overlap = a.x1.min(b.x1) - a.x0.max(b.x0);
            j != i && overlap > 0.5 * a.width().min(b.width()) && (b.y0 - a.y1).max(a.y0 - b.y1) <= 2.5 * a.height().max(b.height())
        });
        match j {
            Some(j) => {
                let (r, ls) = groups.remove(j);
                let i = if j < i { i - 1 } else { i };
                groups[i].0 = groups[i].0.union(&r);
                groups[i].1.extend(ls);
                // Look again from the start: the joined box may reach another.
            }
            None => i += 1,
        }
        if j.is_some() {
            i = 0;
        }
    }
    groups.retain(|(r, ls)| ls.len() >= 6 && r.width() >= 54.0 && r.height() >= 54.0 && !images.iter().any(|f| f.intersect(r).area() > 0.5 * f.area().min(r.area())));
    // The drawing reaches past its labels (an attention map's cells under its words): up to a
    // row's height more above and below, short of the text there (the caption, a heading).
    for (r, ls) in &mut groups {
        ls.sort_unstable();
        let row = ls.iter().map(|&li| tp.lines[li].bbox.height()).fold(0.0, f32::max);
        let text: Vec<Rect> = (0..tp.lines.len()).filter(|&li| !vertical(tp, li)).map(|li| tp.lines[li].bbox).filter(|b| b.x1.min(r.x1) > b.x0.max(r.x0)).collect();
        let below = text.iter().filter(|b| b.y0 >= r.y1).map(|b| b.y0 - 2.0).fold(r.y1 + row, f32::min);
        let above = text.iter().filter(|b| b.y1 <= r.y0).map(|b| b.y1 + 2.0).fold(r.y0 - row, f32::max);
        *r = Rect::new(r.x0, above.min(r.y0), r.x1, below.max(r.y1));
    }
    groups.sort_by(|a, b| a.0.y0.total_cmp(&b.0.y0));
    groups
}

/// A page's charts drawn with upright labels (census's "Real Median Household Income" chart: its
/// axes' numbers and legend came out one paragraph each): a column of five or more numbers, right
/// aligned and evenly spaced (the y axis), meeting at its foot a row of five or more numbers on
/// one baseline running right of it (the x axis). Not in a table, nor on an image figure, nor
/// a line `taken` already. Each chart's box (up to a line above its y axis, the x axis's spacing
/// right of its last number) and the short lines in it, its labels.
fn axis_figures(tp: &TextPage, in_table: &dyn Fn(&Rect) -> Option<usize>, images: &[Rect], taken: &[usize], scan_ops: &mut usize) -> Vec<(Rect, Vec<usize>)> {
    let mut is_taken = vec![false; tp.lines.len()];
    for &li in taken {
        if let Some(slot) = is_taken.get_mut(li) {
            *slot = true;
        }
    }
    let text = |li: usize| tp.chars[tp.lines[li].chars.clone()].iter().map(|c| c.c).collect::<String>();
    let free = |li: usize| !vertical(tp, li) && !is_taken[li] && in_table(&tp.lines[li].bbox).is_none() && !images.iter().any(|f| f.contains(tp.lines[li].bbox.center()));
    let number = |li: usize| {
        let t = text(li);
        t.chars().any(|c| c.is_ascii_digit()) && t.split_whitespace().count() <= 3 && t.chars().all(|c| c.is_ascii_digit() || " ,.$%-–—".contains(c))
    };
    let free_lines: Vec<usize> = (0..tp.lines.len()).filter(|&li| free(li)).collect();
    let nums: Vec<usize> = free_lines.iter().copied().filter(|&li| number(li)).collect();
    let b = |li: usize| tp.lines[li].bbox;
    // Evenly spaced: every gap within half to two and a half times the middle one (two labels set
    // as one line, census's "1995 2 000", leave a double gap).
    let even = |at: &[f32]| {
        let mut gaps: Vec<f32> = at.windows(2).map(|w| w[1] - w[0]).collect();
        gaps.sort_by(f32::total_cmp);
        let m = gaps[gaps.len() / 2];
        m > 0.0 && gaps.iter().all(|&g| g >= 0.5 * m && g <= 2.5 * m)
    };
    // Sort by `key` so grouping within `tol` is O(N log N) rather than an O(N^2) group scan
    // when a page has thousands of isolated numeric lines at distinct baselines (T14-003).
    let mut runs = |key: &dyn Fn(usize) -> f32, along: &dyn Fn(usize) -> f32, tol: f32| -> Vec<Vec<usize>> {
        let mut sorted: Vec<(f32, usize)> = nums.iter().map(|&li| (key(li), li)).collect();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut out: Vec<Vec<usize>> = Vec::new();
        let mut anchor = 0.0f32;
        for (k, li) in sorted {
            *scan_ops = scan_ops.saturating_add(1);
            if let Some(g) = out.last_mut()
                && (k - anchor).abs() <= tol
            {
                g.push(li);
            } else {
                anchor = k;
                out.push(vec![li]);
            }
        }
        out.retain_mut(|g| {
            g.sort_by(|&a, &c| along(a).total_cmp(&along(c)));
            g.len() >= 5 && even(&g.iter().map(|&li| along(li)).collect::<Vec<_>>())
        });
        out
    };
    let columns = runs(&|li| b(li).x1, &|li| b(li).y0, 3.0);
    let rows = runs(&|li| b(li).y0, &|li| b(li).x0, 2.0);
    if columns.is_empty() || rows.is_empty() {
        return Vec::new();
    }
    let mut free_by_cy: Vec<(f32, usize)> = free_lines.iter().map(|&li| (b(li).center().y, li)).collect();
    free_by_cy.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut out = Vec::new();
    for col in &columns {
        let (top, foot, left, right) = (b(col[0]).y0, b(*col.last().unwrap()).y1, col.iter().map(|&li| b(li).x0).fold(f32::MAX, f32::min), b(col[0]).x1);
        let h = b(col[0]).height().max(1.0);
        let Some(row) = rows.iter().find(|r| {
            let (y, x0, x1) = (b(r[0]).y0, b(r[0]).x0, b(*r.last().unwrap()).x1);
            y >= foot - h && y - foot <= 3.0 * h && x0 >= left && x1 - right >= 54.0
        }) else {
            continue;
        };
        let step = (b(*row.last().unwrap()).x0 - b(row[0]).x0) / (row.len() - 1) as f32;
        let bottom = row.iter().map(|&li| b(li).y1).fold(0.0, f32::max);
        let area = Rect::new(left, top - 1.5 * h, b(*row.last().unwrap()).x1 + 1.5 * step, bottom);
        if area.width() < 54.0 || area.height() < 54.0 {
            continue;
        }
        // Running text in it: not a chart (a magazine's columns beside a run of dates).
        let lo = free_by_cy.partition_point(|&(cy, _)| cy < area.y0);
        let on: Vec<usize> = free_by_cy[lo..]
            .iter()
            .take_while(|&&(cy, _)| cy <= area.y1)
            .map(|&(_, li)| li)
            .filter(|&li| area.contains(b(li).center()))
            .collect();
        if on.iter().any(|&li| text(li).split_whitespace().count() > 6) {
            continue;
        }
        let labels: Vec<usize> = on.into_iter().filter(|&li| text(li).split_whitespace().count() <= 4).collect();
        let bbox = labels.iter().fold(area, |r, &li| r.union(&b(li)));
        out.push((bbox, labels));
    }
    out
}

/// Lines into blocks: a line joins the block whose last line is just above it, overlapping it
/// or aligned with it, in the same size and kind (code, bold); of two as near, the one it starts
/// under (a CV's bullets under the job title, not the dates at the right on its line).
fn blocks(lines: Vec<Line>, cancel: &CancelToken, scan_ops: &mut usize) -> reader_core::Result<Vec<Vec<Line>>> {
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by(|&a, &b| lines[a].bbox.y0.total_cmp(&lines[b].bbox.y0).then(lines[a].bbox.x0.total_cmp(&lines[b].bbox.x0)));
    let mut groups: Vec<Vec<usize>> = Vec::new();
    // Regression guard (T14-003): maintain active groups whose last line is still within reach of
    // the top-to-bottom sweep, and poll cancellation + a work budget so thousands of isolated
    // single-line blocks never trigger an uncancellable O(N^2) group scan.
    let mut active: Vec<usize> = Vec::new();
    let mut ops = 0usize;
    let mut budget_hit = false;
    for &i in &order {
        check_cancel(cancel, &mut ops)?;
        if budget_hit {
            groups.push(vec![i]);
            continue;
        }
        let li = &lines[i];
        let mut best: Option<(usize, f32)> = None;
        let mut under: Option<(usize, f32)> = None;
        // Prune groups whose last line sits far above `li`: since `order` is sorted by `y0`, no
        // later line can join them.
        active.retain(|&g| {
            let lj = &lines[*groups[g].last().unwrap()];
            let max_h = lj.bbox.height().max(li.bbox.height()).max(1.0);
            li.bbox.y0 - lj.bbox.y1 <= 3.0 * max_h
        });
        for &g in &active {
            check_cancel(cancel, &mut ops)?;
            if ops > MAX_LINE_SCAN_OPS {
                budget_hit = true;
                break;
            }
            let lj = &lines[*groups[g].last().unwrap()];
            if li.mono != lj.mono || li.size.max(lj.size) / li.size.min(lj.size).max(0.1) > 1.2 {
                continue;
            }
            if li.bold != lj.bold && (li.bold && li.text.len() < 100 || lj.bold && lj.text.len() < 100) {
                continue;
            }
            let h = li.bbox.height().min(lj.bbox.height()).max(1.0);
            let gap = li.bbox.y0 - lj.bbox.y1;
            // Code keeps its blank lines: a listing stays one block.
            let most = if li.mono && lj.mono { 2.6 } else { 0.9 };
            if gap < -0.4 * h || gap > most * h {
                continue;
            }
            // Over blank lines, or code's own and its callouts: not over words between them (two authors'
            // addresses in a grid, a name between them).
            if gap > 0.9 * h {
                let lo = order.partition_point(|&idx| lines[idx].bbox.y0 < lj.bbox.y1 - 0.2 * h);
                let blocked = order[lo..].iter().take_while(|&&idx| lines[idx].bbox.y0 <= li.bbox.y0 + 0.2 * h).any(|&idx| {
                    let lk = &lines[idx];
                    !lk.mono && lk.text.chars().filter(|c| c.is_alphabetic()).count() >= 3 && lk.bbox.y1 <= li.bbox.y0 + 0.2 * h && lk.bbox.x1.min(li.bbox.x1.max(lj.bbox.x1)) > lk.bbox.x0.max(li.bbox.x0.min(lj.bbox.x0))
                });
                if blocked {
                    continue;
                }
            }
            let overlap = li.bbox.x1.min(lj.bbox.x1) - li.bbox.x0.max(lj.bbox.x0);
            let aligned = (li.bbox.x0 - lj.bbox.x0).abs() < 1.5 * h;
            if overlap <= 0.0 || (overlap < 0.3 * li.bbox.width().min(lj.bbox.width()) && !aligned) {
                continue;
            }
            if best.is_none_or(|(_, g0)| gap < g0) {
                best = Some((g, gap));
            }
            if aligned && !li.mono && under.is_none_or(|(_, g0)| gap < g0) {
                under = Some((g, gap));
            }
        }
        if let (Some((_, g0)), Some((u, gu))) = (best, under)
            && gu - g0 < 0.25 * li.bbox.height().max(1.0)
        {
            best = Some((u, gu));
        }
        match best {
            Some((g, _)) => groups[g].push(i),
            None => {
                let g = groups.len();
                groups.push(vec![i]);
                active.push(g);
            }
        }
    }
    *scan_ops = scan_ops.saturating_add(ops);
    let mut slots: Vec<Option<Line>> = lines.into_iter().map(Some).collect();
    Ok(groups.into_iter().map(|g| g.into_iter().map(|i| slots[i].take().unwrap()).collect()).collect())
}

/// A recursive XY-cut over boxes: columns first when both sides hold running text, else rows.
fn xy_cut(rects: &[(Rect, usize)], idx: &mut [usize], line_h: f32, out: &mut Vec<usize>) {
    if idx.len() <= 1 {
        out.extend_from_slice(idx);
        return;
    }
    let split = |x_axis: bool, min_gap: f32| -> Vec<Vec<usize>> {
        let span = |i: usize| {
            let r = rects[i].0;
            if x_axis { (r.x0, r.x1) } else { (r.y0, r.y1) }
        };
        let mut sorted = idx.to_vec();
        sorted.sort_by(|&a, &b| span(a).0.total_cmp(&span(b).0));
        let mut groups: Vec<Vec<usize>> = Vec::new();
        let mut end = f32::MIN;
        for i in sorted {
            let (a, b) = span(i);
            if groups.is_empty() || a - end > min_gap {
                groups.push(vec![i]);
                end = b;
            } else {
                groups.last_mut().unwrap().push(i);
                end = end.max(b);
            }
        }
        groups
    };
    let cols = split(true, 0.5 * line_h);
    let rows = split(false, 0.0);
    let running = |g: &Vec<usize>| g.iter().map(|&i| rects[i].1).sum::<usize>() >= 3;
    let groups = if cols.len() > 1 && cols.iter().filter(|g| running(g)).count() >= 2 {
        cols
    } else if rows.len() > 1 {
        rows
    } else if cols.len() > 1 {
        cols
    } else {
        let mut v = idx.to_vec();
        v.sort_by(|&a, &b| ((rects[a].0.y0 / line_h).round()).total_cmp(&(rects[b].0.y0 / line_h).round()).then(rects[a].0.x0.total_cmp(&rects[b].0.x0)));
        out.extend(v);
        return;
    };
    for mut g in groups {
        xy_cut(rects, &mut g, line_h, out);
    }
}

/// A page whose text mostly runs down, up or right to left (`/Rotate 90`, 270 or 180, or upright
/// text turned by its matrix: a table set sideways) is read turned upright, as an upright page is:
/// its lines ran vertically and were all left out as margin text, or upside down in reverse order.
/// [`Turn::back`] puts the flow's boxes on the page as it's shown again.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Turn {
    /// Quarter turns the text is from upright: 1 runs down, 2 right to left, 3 up; 0 upright.
    quarters: u8,
    /// The page as shown.
    w: f32,
    h: f32,
}

impl Turn {
    /// The turn of `tp`'s text, when four fifths of it runs one way other than upright (a page set
    /// sideways is all of it; a figure drawn sideways beside upright text, the PDF Reference's G.7,
    /// half). Only lines of three words or more count: a chart's or an attention map's labels, a
    /// word to a line set vertically (attention.pdf's Figures 3-5), turn no page. A page with no
    /// such line counts all of its lines, so a turned page of short lines isn't left out whole.
    fn of(tp: &TextPage) -> Turn {
        let long = tp.lines.iter().any(|l| l.words.len() >= 3);
        let mut by = [0usize; 4];
        for l in tp.lines.iter().filter(|l| !long || l.words.len() >= 3) {
            let cs = &tp.chars[l.chars.clone()];
            let Some(d) = cs.iter().find(|c| !c.synthetic).map(|c| c.quad.direction()) else { continue };
            let k = if d.x > 0.7 { 0 } else if d.y > 0.7 { 1 } else if d.x < -0.7 { 2 } else if d.y < -0.7 { 3 } else { continue };
            by[k] += cs.iter().filter(|c| !c.synthetic && !c.c.is_whitespace()).count();
        }
        let total: usize = by.iter().sum();
        let (k, n) = by.iter().enumerate().max_by_key(|(k, n)| (**n, std::cmp::Reverse(*k))).map(|(k, n)| (k, *n)).unwrap_or((0, 0));
        let quarters = if k > 0 && n * 5 >= total * 4 { k as u8 } else { 0 };
        Turn { quarters, w: tp.size.w, h: tp.size.h }
    }

    pub(crate) fn on(&self) -> bool {
        self.quarters != 0
    }

    fn point(&self, p: Point) -> Point {
        let (w, h) = (self.w, self.h);
        match self.quarters {
            1 => Point::new(p.y, w - p.x),
            2 => Point::new(w - p.x, h - p.y),
            3 => Point::new(h - p.y, p.x),
            _ => p,
        }
    }

    fn point_back(&self, p: Point) -> Point {
        let (w, h) = (self.w, self.h);
        match self.quarters {
            1 => Point::new(w - p.y, p.x),
            2 => Point::new(w - p.x, h - p.y),
            3 => Point::new(p.y, h - p.x),
            _ => p,
        }
    }

    fn map(r: Rect, f: impl Fn(Point) -> Point) -> Rect {
        if !(r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite()) {
            return r;
        }
        let (a, b) = (f(Point::new(r.x0, r.y0)), f(Point::new(r.x1, r.y1)));
        Rect::new(a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y))
    }

    fn rect(&self, r: Rect) -> Rect {
        if self.on() { Self::map(r, |p| self.point(p)) } else { r }
    }

    /// A box of the page read upright, on the page as it's shown.
    pub(crate) fn back(&self, r: Rect) -> Rect {
        if self.on() { Self::map(r, |p| self.point_back(p)) } else { r }
    }

    fn quad(&self, q: &Quad) -> Quad {
        Quad { points: q.points.map(|p| self.point(p)) }
    }

    /// `tp` and `content` turned upright.
    fn apply(&self, tp: &mut TextPage, content: &mut PageContent) {
        if !self.on() {
            return;
        }
        if self.quarters != 2 {
            tp.size = Size { w: self.h, h: self.w };
        }
        for c in &mut tp.chars {
            c.quad = self.quad(&c.quad);
        }
        for w in &mut tp.words {
            w.bbox = self.rect(w.bbox);
        }
        for l in &mut tp.lines {
            l.bbox = self.rect(l.bbox);
        }
        for g in &mut content.glyphs {
            g.quad = self.quad(&g.quad);
        }
        for q in &mut content.images {
            *q = self.quad(q);
        }
        for r in &mut content.rules {
            *r = self.rect(*r);
        }
    }
}

/// Read page `page`: `range` limits it to those caret positions (a selection).
pub(crate) fn read(doc: &Document, page: usize, range: Option<Range<usize>>, how: &Read<'_>, cancel: &CancelToken) -> reader_core::Result<PageDraft> {
    if cancel.is_cancelled() {
        return Err(Error::cancelled());
    }
    let (mut tp, mut content) = doc.styled_page(page)?;
    let turn = Turn::of(&tp);
    turn.apply(&mut tp, &mut content);
    let size = tp.size;
    let unmapped = content.glyphs.iter().filter(|g| g.text.is_empty() && !g.invisible).count();
    let chars = tp.chars.iter().filter(|c| !c.synthetic).count();
    let page_area = size.w * size.h;
    let heading_lines = how.headings.then(|| HeadingLines::new(page, size.h, &content.glyphs));
    let tagged: Vec<(u8, Option<Rect>, String)> = how
        .tagged
        .and_then(|t| t.get(&page))
        .map(|hs| {
            hs.iter()
                .filter_map(|(level, mcids, alt)| {
                    let found = reader_core::outline::heading_text(&content.glyphs, mcids);
                    match found {
                        Some((t, bbox)) => Some((*level, Some(bbox), t)),
                        None => alt.clone().map(|t| (*level, None, t)),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    // Fonts four fifths or more of whose glyphs are drawn invisibly over an image: an OCR layer
    // over its scan.
    let pictures: Vec<Rect> = content.images.iter().map(|q| q.bbox()).collect();
    let mut drawn: std::collections::HashMap<u32, (usize, usize)> = std::collections::HashMap::new();
    for g in &content.glyphs {
        let e = drawn.entry(g.font).or_default();
        let c = g.quad.bbox().center();
        e.0 += (g.invisible && pictures.iter().any(|r| r.contains(c))) as usize;
        e.1 += 1;
    }
    let hidden: Vec<u32> = drawn.into_iter().filter(|(_, (i, n))| i * 5 >= n * 4).map(|(f, _)| f).collect();
    let flags = style_flags(&tp, &hidden);
    let links: Vec<(Rect, Link)> = doc
        .links(page)
        .into_iter()
        .filter_map(|l| {
            let [x0, y0, x1, y1] = l.rect;
            let r = turn.rect(Rect::new(x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)));
            // A media link has no export destination: there is nothing to link to.
            let link = match l.target {
                LinkTarget::Uri(u) => Link::Uri(u),
                LinkTarget::Page { page, top } => Link::Page(page, top),
                // Another file, a viewer command, a media target, a 3D view, a submit or a launch:
                // nothing to link to in an export.
                LinkTarget::Media(_) | LinkTarget::View3D { .. } | LinkTarget::GoToR { .. } | LinkTarget::Named(_) | LinkTarget::SetOcgState(_) | LinkTarget::JavaScript(_) | LinkTarget::SubmitForm { .. } | LinkTarget::Launch { .. } => return None,
            };
            Some((r, link))
        })
        .collect();

    // Tables first: their lines leave the flow.
    // Lines in a fixed-pitch font are code, never a borderless table (aligned options).
    let mono_lines: Vec<bool> = tp
        .lines
        .iter()
        .map(|l| {
            let cs = &tp.chars[l.chars.clone()];
            let n = cs.iter().filter(|c| !c.synthetic).count();
            let m = cs.iter().filter(|c| !c.synthetic && c.style > 0 && flags.get(c.style as usize - 1).is_some_and(|f| f.mono)).count();
            n > 0 && m * 5 >= n * 4
        })
        .collect();
    let mut scan_ops = 0usize;
    let found: Vec<Found> = if how.tables == Tables::None || range.is_some() { Vec::new() } else { tables::find(&tp, &content.rules, how.tables, &mono_lines, cancel, &mut scan_ops)? };
    let in_table = |r: &Rect| found.iter().position(|t| t.bbox.contains(r.center()));

    // Figures: images an inch or more each way, not the whole page; short lines on them are
    // their labels.
    let mut figures: Vec<Rect> = if tp.source == TextSource::Pdf && range.is_none() {
        content.images.iter().map(|q| q.bbox().intersect(&Rect::new(0.0, 0.0, size.w, size.h))).filter(|b| b.width() >= 54.0 && b.height() >= 54.0 && b.area() < 0.9 * page_area).collect()
    } else {
        Vec::new()
    };
    figures.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    figures.dedup_by(|b, a| a.intersect(b).area() > 0.8 * b.area().min(a.area()));
    // Figures drawn, not placed as images: many words set vertically among the page's paths, a
    // chart's or an attention map's labels (attention.pdf's Figures 3-5 draw no image). Their box
    // is the figure and the words its labels, where they were text left out. A lone vertical
    // line (an arXiv stamp, spine text) is still left out.
    let images = figures.len();
    let mut drawn = if tp.source == TextSource::Pdf && range.is_none() && content.paths > 0 { drawn_figures(&tp, &in_table, &figures) } else { Vec::new() };
    if tp.source == TextSource::Pdf && range.is_none() && content.paths > 0 {
        let taken: Vec<usize> = drawn.iter().flat_map(|(_, ls)| ls.iter().copied()).collect();
        drawn.extend(axis_figures(&tp, &in_table, &figures, &taken, &mut scan_ops));
    }
    let mut owner: Vec<Option<usize>> = vec![None; tp.lines.len()];
    for (k, (f, ls)) in drawn.iter().enumerate() {
        figures.push(*f);
        for &li in ls {
            owner[li] = Some(k);
        }
    }

    // Each table's characters (its cells' words), and its pieces of lines: (characters, box).
    let mut of_table: Vec<Option<usize>> = vec![None; tp.chars.len()];
    for (t, f) in found.iter().enumerate() {
        for r in &f.chars {
            let n = tp.chars.len();
            of_table[r.start.min(n)..r.end.min(n)].fill(Some(t));
        }
    }
    let mut table_lines: Vec<Vec<(Range<usize>, Rect)>> = vec![Vec::new(); found.len()];
    let mut table_first: Vec<Option<usize>> = vec![None; found.len()];
    let mut lines: Vec<Line> = Vec::new();
    let mut left = Vec::new();
    // Lines painted over by a fill drawn after them, all their letters but two at most (a badge over
    // its placeholder text, its rounded corner short of the first): left out. Not one a word drawn
    // on top shares (ISO 32000's "Comment" over the article its pop-up hides).
    // A character is its glyph's (the same box), not whatever's under it: text drawn on a pop-up
    // sits on the words the pop-up hides.
    let key = |r: Rect| ((r.x0 * 10.0).round() as i64, (r.y0 * 10.0).round() as i64, (r.x1 * 10.0).round() as i64);
    let covered: std::collections::HashSet<(i64, i64, i64)> = content.glyphs.iter().filter(|g| g.covered).map(|g| key(g.quad.bbox())).collect();
    // Lines drawn in render mode 3 (`3 Tr`): they paint nothing, so an opaque fill over them
    // doesn't hide them from a reader, and a figure's image can't show them either.
    let invisible_glyphs: std::collections::HashSet<(i64, i64, i64)> = content.glyphs.iter().filter(|g| g.invisible).map(|g| key(g.quad.bbox())).collect();
    let invisible: Vec<bool> = if invisible_glyphs.is_empty() {
        vec![false; tp.lines.len()]
    } else {
        tp.lines
            .iter()
            .map(|l| {
                let cs = tp.chars[l.chars.clone()].iter().filter(|c| !c.synthetic && !c.c.is_whitespace());
                let (mut n, mut h) = (0, 0);
                for c in cs {
                    n += 1;
                    h += invisible_glyphs.contains(&key(c.quad.bbox())) as usize;
                }
                n > 0 && h * 5 >= n * 4
            })
            .collect()
    };
    let painted_over = |li: usize, hidden: bool| {
        let cs: Vec<&reader_core::TextChar> = tp.chars[tp.lines[li].chars.clone()].iter().filter(|c| !c.synthetic && !c.c.is_whitespace()).collect();
        let shown = cs.iter().filter(|c| !covered.contains(&key(c.quad.bbox()))).count();
        !hidden && !covered.is_empty() && cs.len() > shown && shown <= 2 && shown * 5 <= cs.len()
    };
    for (li, &is_hidden) in invisible.iter().enumerate() {
        if painted_over(li, is_hidden) {
            left.push(tp.lines[li].chars.clone());
            continue;
        }
        if vertical(&tp, li) {
            if owner.get(li).copied().flatten().is_none() {
                left.push(tp.lines[li].chars.clone());
            }
            continue;
        }
        // A line's runs by the table its characters are in (a space goes with what's before it):
        // a table's part leaves the flow, the rest of the line stays in it.
        let l = &tp.lines[li];
        let mut runs: Vec<(Option<usize>, Range<usize>)> = Vec::new();
        for i in l.chars.clone() {
            let blank = tp.chars[i].synthetic || tp.chars[i].c.is_whitespace();
            match runs.last_mut() {
                Some((t, r)) if blank || *t == of_table[i] => r.end = i + 1,
                _ => runs.push((of_table[i], i..i + 1)),
            }
        }
        for (t, r) in runs {
            match t {
                Some(t) => {
                    let bbox = tp.chars[r.clone()].iter().filter(|c| !c.synthetic && !c.c.is_whitespace()).fold(Rect::EMPTY, |b, c| b.union(&c.quad.bbox()));
                    table_lines[t].push((r, bbox));
                    table_first[t] = table_first[t].or(Some(li));
                }
                None => {
                    let whole = r == l.chars;
                    if let Some(mut line) = read_line(&tp, li, &flags, &links, if whole { range.as_ref() } else { Some(&r) }) {
                        line.invisible = is_hidden;
                        lines.push(line);
                    }
                }
            }
        }
    }
    // A footnote's mark set as a line of its own (raised, so the line breaks there) goes at
    // the start of the line it marks.
    // Regression guard (T14-003): index lines by vertical coordinate (y0) and enforce a per-page
    // scan budget + cancellation checks so thousands of isolated digit-only lines cannot degrade
    // into an uncancellable O(N^2) full-vector scan.
    {
        let mut slots: Vec<Option<Line>> = lines.into_iter().map(Some).collect();
        let max_size = slots.iter().flatten().map(|l| l.size).filter(|s| s.is_finite()).fold(0.0f32, f32::max);
        let mut by_y0: Vec<(f32, usize)> = slots.iter().enumerate().filter_map(|(i, l)| l.as_ref().map(|l| (l.bbox.y0, i))).collect();
        by_y0.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut ops = 0usize;
        'marks: for k in 0..slots.len() {
            check_cancel(cancel, &mut ops)?;
            let Some(l) = slots[k].as_ref() else { continue };
            let is_mark = l.text.chars().count() <= 3 && l.text.chars().all(|c| c.is_ascii_digit() || "*∗†‡§¶".contains(c));
            if !is_mark {
                continue;
            }
            // A target line `m` satisfies `l.bbox.y0 >= m.bbox.y0 - 0.6 * m.size` (so
            // `m.bbox.y0 <= l.bbox.y0 + 0.6 * max_size`) and `l.bbox.y1 <= m.bbox.y1 + 0.2 * m.size`.
            // Restrict candidates to `m.bbox.y0 <= l.bbox.y0 + 0.6 * max_size` and scan nearby
            // baselines using a tight vertical window (normal lines are <= 4 * max_size tall).
            let y_hi = l.bbox.y0 + 0.6 * max_size + 1.0;
            let y_lo = l.bbox.y1 - 4.0 * max_size.max(12.0) - 1.0;
            let start = by_y0.partition_point(|&(y, _)| y < y_lo);
            let mut target: Option<usize> = None;
            for &(y, j) in &by_y0[start..] {
                if y > y_hi {
                    break;
                }
                check_cancel(cancel, &mut ops)?;
                if ops > MAX_LINE_SCAN_OPS {
                    break 'marks;
                }
                if j == k {
                    continue;
                }
                let Some(m) = slots[j].as_ref() else { continue };
                if m.bbox.x0 >= l.bbox.x1 - 1.0
                    && m.bbox.x0 - l.bbox.x1 < 2.0 * m.size
                    && l.bbox.y0 >= m.bbox.y0 - 0.6 * m.size
                    && l.bbox.y1 <= m.bbox.y1 + 0.2 * m.size
                    && target.is_none_or(|prev| j < prev)
                {
                    target = Some(j);
                }
            }
            if let Some(j) = target {
                let mut mark = slots[k].take().unwrap();
                for s in &mut mark.spans {
                    s.sup = true;
                }
                let m = slots[j].as_mut().unwrap();
                let mut spans = std::mem::take(&mut mark.spans);
                spans.append(&mut m.spans);
                m.spans = spans;
                m.text = format!("{}{}", mark.text, m.text);
                m.bbox = m.bbox.union(&mark.bbox);
                m.order = m.order.min(mark.order);
                m.invisible &= mark.invisible;
                m.chars.append(&mut mark.chars);
            }
        }
        scan_ops = scan_ops.saturating_add(ops);
        lines = slots.into_iter().flatten().collect();
    }
    // A line drawn in pieces: a label and its value set as runs of their own, the value first (an
    // invoice's "Factuurnummer: 993548900", "BTW NL810433941B01"), are two lines on one baseline
    // a space apart, else read as a column of labels and then one of values. Pieces in one size
    // on one baseline, less than 0.6 em apart (a space; a gutter between columns is an em and
    // more), the right one drawn first (a map's labels, drawn as they come, aren't joined), are
    // one line. Not right-to-left text, nor on a page of it (a reference's number beside its URL):
    // its pieces read the other way.
    let rtl = |l: &Line| l.text.chars().any(|c| matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF));
    let rtl_page = lines.iter().filter(|l| rtl(l)).count() * 2 > lines.len();
    if !rtl_page && lines.len() > 1 {
        // Regression guard (T14-003): index lines by baseline (`bbox.y1`) so piece joining visits
        // only lines within `0.2 * size` vertically, with a per-page scan budget and cancellation.
        let mut slots: Vec<Option<Line>> = lines.into_iter().map(Some).collect();
        let mut by_y1: Vec<(f32, usize)> = slots.iter().enumerate().filter_map(|(i, l)| l.as_ref().map(|l| (l.bbox.y1, i))).collect();
        by_y1.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut ops = 0usize;
        'pieces: for k in 0..slots.len() {
            loop {
                check_cancel(cancel, &mut ops)?;
                let Some(a) = slots[k].as_ref() else { break };
                if rtl(a) {
                    break;
                }
                let tol = 0.2 * a.size;
                let y_lo = a.bbox.y1 - tol;
                let y_hi = a.bbox.y1 + tol;
                let start = by_y1.partition_point(|&(y, _)| y < y_lo);
                let mut next: Option<usize> = None;
                for &(y, j) in &by_y1[start..] {
                    if y > y_hi {
                        break;
                    }
                    check_cancel(cancel, &mut ops)?;
                    if ops > MAX_LINE_SCAN_OPS {
                        break 'pieces;
                    }
                    if j == k {
                        continue;
                    }
                    let Some(b) = slots[j].as_ref() else { continue };
                    let gap = b.bbox.x0 - a.bbox.x1;
                    if b.order < a.order
                        && (a.size - b.size).abs() < 0.03 * a.size
                        && (a.bbox.y1 - b.bbox.y1).abs() < tol
                        && gap > -0.1 * a.size
                        && gap < 0.6 * a.size
                        && !rtl(b)
                        && next.is_none_or(|prev| j < prev)
                    {
                        next = Some(j);
                    }
                }
                let Some(j) = next else { break };
                let mut b = slots[j].take().unwrap();
                let a = slots[k].as_mut().unwrap();
                if !a.text.ends_with(' ') && !b.text.starts_with(' ') {
                    let space = Span { text: " ".into(), ..a.spans.last().cloned().unwrap_or_default() };
                    a.spans.push(Span { link: None, note: None, ..space });
                    a.text.push(' ');
                }
                a.spans.append(&mut b.spans);
                a.text.push_str(&b.text);
                a.bbox = a.bbox.union(&b.bbox);
                a.bold &= b.bold;
                a.mono &= b.mono;
                a.order = a.order.min(b.order);
                a.invisible &= b.invisible;
                a.chars.append(&mut b.chars);
                a.pieces = true;
            }
        }
        scan_ops = scan_ops.saturating_add(ops);
        lines = slots.into_iter().flatten().collect();
    }
    // Lines on a figure: its labels, unless it holds running text (a background). The region
    // keeps their characters, and takes them in whole: a cover's title set large over its picture
    // (the Arabic UDHR's) was cropped to the picture's box.
    let mut drop = vec![false; lines.len()];
    let mut labels: Vec<Vec<(Range<usize>, Rect)>> = Vec::new();
    let mut at = 0usize;
    let page_box = Rect::new(0.0, 0.0, size.w, size.h);
    let middle = {
        let mut v: Vec<f32> = lines.iter().map(|l| l.size).collect();
        v.sort_by(f32::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(0.0)
    };
    let boxes = figures.clone();
    figures.retain_mut(|f| {
        let ours = at.checked_sub(images).map(|k| &drawn[k].1);
        at += 1;
        let mut on: Vec<usize> = (0..lines.len()).filter(|&i| !drop[i] && !lines[i].invisible && f.contains(lines[i].bbox.center())).collect();
        // A title over it: a short line just above (a line and a half at most, nothing between),
        // centred on it, not a numbered heading nor a caption. attention.pdf's Figure 2 titles its
        // two pictures, and the titles came out as body text, one splitting a paragraph.
        let above = |i: usize| {
            let (t, b) = (&lines[i].text, lines[i].bbox);
            // Set like a label, not a heading: no larger than the page's middle line, not bold
            // (a cover's title, a floor plan's, a section's over its picture).
            if lines[i].bold || lines[i].size > middle * 1.05 {
                return false;
            }
            let first = t.split_whitespace().next().unwrap_or("");
            b.y1 <= f.y0 + 0.5
                && f.y0 - b.y1 <= 1.5 * b.height()
                && ((b.x0 + b.x1) - (f.x0 + f.x1)).abs() / 2.0 <= 0.15 * f.width().max(b.width())
                && t.split_whitespace().count() <= 5
                && !first.starts_with(|c: char| c.is_ascii_digit())
                && !["Figure", "Fig.", "Table", "Chart"].iter().any(|w| first.starts_with(w))
                && !(0..lines.len()).any(|j| j != i && lines[j].bbox.y0 >= b.y1 && lines[j].bbox.y1 <= f.y0 && lines[j].bbox.x1.min(b.x1) > lines[j].bbox.x0.max(b.x0))
                // Standing alone, not a paragraph's last line (a magazine's column over a banner picture).
                && !(0..lines.len()).any(|j| j != i && lines[j].bbox.y1 <= b.y0 + 0.5 && b.y0 - lines[j].bbox.y1 <= 1.5 * b.height() && lines[j].bbox.x1.min(b.x1) > lines[j].bbox.x0.max(b.x0))
                // Not just under another picture: its caption (Cairo's photos stacked, each named under it).
                && !boxes.iter().any(|g| g != &*f && b.y0 >= g.y1 - 0.5 && b.y0 - g.y1 <= 1.5 * b.height() && g.x1.min(b.x1) > g.x0.max(b.x0))
        };
        let titles: Vec<usize> = (0..lines.len()).filter(|&i| !drop[i] && !lines[i].invisible && !on.contains(&i) && above(i)).collect();
        let prose = on.iter().filter(|&&i| lines[i].text.split_whitespace().count() > 8).count();
        if prose >= 3 {
            // Not a figure after all: a drawn one's words are left out, as before.
            left.extend(ours.into_iter().flatten().map(|&li| tp.lines[li].chars.clone()));
            return false;
        }
        // Short, isolated labels on a placed picture are its labels; longer or set-off text drawn
        // over it (a sentence, a heading, a card of aligned lines) is the page's text, kept beside
        // the picture. A drawn figure's words are all its labels.
        let mut kept: Vec<usize> = Vec::new();
        if ours.is_none() && !on.is_empty() {
            let max_size = on.iter().map(|&i| lines[i].size).fold(0.0f32, f32::max).max(1.0);
            let edge = 0.5 * max_size.max(8.0);
            let lead = 3.0 * max_size;
            let aligned = |i: usize| {
                let a = lines[i].bbox;
                on.iter().any(|&j| {
                    if j == i {
                        return false;
                    }
                    let b = lines[j].bbox;
                    let gap = (b.y0 - a.y1).max(a.y0 - b.y1);
                    let stacked = gap >= -0.5 * max_size && gap <= lead;
                    let left = (a.x0 - b.x0).abs() <= edge;
                    let centred = ((a.x0 + a.x1) - (b.x0 + b.x1)).abs() <= edge;
                    stacked && (left || centred)
                })
            };
            kept = on
                .iter()
                .copied()
                .filter(|&i| {
                    let l = &lines[i];
                    let words = l.text.split_whitespace().count();
                    let sentence = words >= 2 && l.text.trim_end().ends_with(['.', '!', '?']);
                    let display = middle > 0.0 && l.size > middle * 1.1;
                    words >= 3 || sentence || display || aligned(i)
                })
                .collect();
            on.retain(|i| !kept.contains(i));
        }
        // Its labels whole, and the short lines that box then covers as labels too; not over running
        // text (then the figure's own box).
        let grown = on.iter().fold(*f, |r, &i| r.union(&lines[i].bbox)).intersect(&page_box);
        let more: Vec<usize> = (0..lines.len()).filter(|&i| !drop[i] && !lines[i].invisible && !on.contains(&i) && !kept.contains(&i) && grown.contains(lines[i].bbox.center())).collect();
        if !more.iter().any(|&i| lines[i].text.split_whitespace().count() > 8) {
            *f = more.iter().fold(grown, |r, &i| r.union(&lines[i].bbox)).intersect(&page_box);
            on.extend(more);
        }
        // Its titles after: wider than the picture, they'd have widened the box that takes short lines in.
        *f = titles.iter().fold(*f, |r, &i| r.union(&lines[i].bbox)).intersect(&page_box);
        on.extend(titles);
        let mut l: Vec<(Range<usize>, Rect)> = on.iter().flat_map(|&i| lines[i].chars.iter().map(|r| (r.clone(), lines[i].bbox)).collect::<Vec<_>>()).collect();
        l.extend(ours.into_iter().flatten().map(|&li| (tp.lines[li].chars.clone(), tp.lines[li].bbox)));
        labels.push(l);
        for i in on {
            drop[i] = true;
        }
        true
    });
    let mut k = 0;
    lines.retain(|_| {
        k += 1;
        !drop[k - 1]
    });

    // Blocks, then everything in reading order.
    let groups = blocks(lines, cancel, &mut scan_ops)?;
    enum Raw {
        Block(Vec<Line>),
        Table(usize),
        Figure(Rect, Vec<(Range<usize>, Rect)>),
    }
    let mut raws: Vec<(Raw, Rect, Option<usize>, usize)> = Vec::new(); // item, box, stream order, lines
    for g in groups {
        let bbox = g.iter().fold(Rect::EMPTY, |r, l| r.union(&l.bbox));
        let order = g.iter().map(|l| l.order).min();
        let n = g.len();
        raws.push((Raw::Block(g), bbox, order, n));
    }
    for (t, f) in found.iter().enumerate() {
        let order = table_first[t].or(f.order);
        raws.push((Raw::Table(t), f.bbox, order, f.rows.len()));
    }
    for (f, l) in figures.iter().zip(labels) {
        raws.push((Raw::Figure(*f, l), *f, None, 0));
    }
    // The page's own order, when it reads top to bottom within each column: no paragraph
    // comes after one that it sits above.
    let paras: Vec<usize> = (0..raws.len()).filter(|&i| raws[i].3 >= 2 && raws[i].2.is_some()).collect();
    let mut by_stream = paras.clone();
    by_stream.sort_by_key(|&i| raws[i].2);
    // Regression guard (T14-003): bound consistency check and poll cancellation so thousands of
    // multi-line blocks cannot cause an uncancellable O(N^2) pair loop; on budget exhaustion fall
    // back to stream order (`consistent = true`).
    let mut consistent = true;
    {
        let mut ops = 0usize;
        'cons: for (k, &a) in by_stream.iter().enumerate() {
            let ra = raws[a].1;
            for &b in &by_stream[k + 1..] {
                check_cancel(cancel, &mut ops)?;
                if ops > MAX_LINE_SCAN_OPS {
                    break 'cons;
                }
                let rb = raws[b].1;
                let overlap = ra.x1.min(rb.x1) - ra.x0.max(rb.x0);
                if rb.y1 <= ra.y0 + 1.0 && overlap > 0.5 * ra.width().min(rb.width()) {
                    consistent = false;
                    break 'cons;
                }
            }
        }
        scan_ops = scan_ops.saturating_add(ops);
    }
    let line_h = median(raws.iter().filter(|r| r.3 > 0).map(|r| r.1.height() / r.3 as f32).collect()).max(4.0);
    let mut order: Vec<usize> = Vec::new();
    if consistent {
        let mut keyed: Vec<usize> = (0..raws.len()).filter(|&i| raws[i].2.is_some()).collect();
        keyed.sort_by_key(|&i| raws[i].2);
        order = keyed;
        // On a right-to-left page, a line drawn after the text under it, three lines or more in its
        // column (the Arabic Wikipedia page's section titles, drawn last): before the nearest of them. (Left to right too it would move a diagram's labels into the text.) Not a
        // picture's caption, just over or under it: that stays with the picture.
        let caption = |r: Rect| {
            raws.iter().any(|f| matches!(f.0, Raw::Figure(..)) && f.1.x1.min(r.x1) - f.1.x0.max(r.x0) > 0.0 && (r.y0 - f.1.y1).abs().min((f.1.y0 - r.y1).abs()) < 1.5 * line_h)
        };
        let singles: Vec<usize> = if rtl_page { order.iter().copied().filter(|&i| raws[i].3 == 1 && matches!(raws[i].0, Raw::Block(_)) && !caption(raws[i].1)).collect() } else { Vec::new() };
        for i in singles {
            let r = raws[i].1;
            let below = |j: usize| {
                let o = raws[j].1;
                o.y0 >= r.y1 - 1.0 && o.x1.min(r.x1) - o.x0.max(r.x0) > 0.0
            };
            let pos = order.iter().position(|&j| j == i).unwrap_or(0);
            if order[..pos].iter().filter(|&&j| below(j)).map(|&j| raws[j].3).sum::<usize>() >= 3
                && let Some(at) = (0..pos).filter(|&k| below(order[k])).min_by(|&a, &b| raws[order[a]].1.y0.total_cmp(&raws[order[b]].1.y0))
            {
                order.remove(pos);
                order.insert(at, i);
            }
        }
        // Figures go before the first item below their top that they overlap, else last. Figures
        // side by side (a row: their heights overlap by half the shorter's) go in the page's
        // direction, left to right (right to left on a page of right-to-left text). When a picture's
        // place comes before its left neighbour's, the items between say which place is wrong: below
        // the row (captions, the column under it), the neighbour moves up to it; above (the page's
        // text before the row), the picture goes down after the neighbour. attention.pdf's Figure 2,
        // its right half's top a little higher, came first, and the viewer numbered the pair the
        // other way round from the caption.
        let row = |a: Rect, b: Rect| a.y1.min(b.y1) - a.y0.max(b.y0) > 0.5 * a.height().min(b.height());
        let mut rows: Vec<Vec<usize>> = Vec::new();
        for i in (0..raws.len()).filter(|&i| raws[i].2.is_none()) {
            match rows.iter_mut().find(|g| g.iter().any(|&j| row(raws[j].1, raws[i].1))) {
                Some(g) => g.push(i),
                None => rows.push(vec![i]),
            }
        }
        for mut g in rows {
            g.sort_by(|&a, &b| {
                let (x, y) = (raws[a].1.x0, raws[b].1.x0);
                if rtl_page { y.total_cmp(&x) } else { x.total_cmp(&y) }
            });
            let mut placed: Vec<usize> = Vec::new();
            for i in g {
                let r = raws[i].1;
                let at = order
                    .iter()
                    .position(|&j| {
                        let o = raws[j].1;
                        o.y0 >= r.y0 - 1.0 && o.x1.min(r.x1) - o.x0.max(r.x0) > 0.0
                    })
                    .unwrap_or(order.len());
                match placed.last().and_then(|&k| order.iter().position(|&j| j == k)) {
                    Some(q) if at <= q => {
                        let top = placed.iter().map(|&k| raws[k].1.y0).fold(r.y0, f32::min);
                        let (below, above) = order[at..q].iter().filter(|j| !placed.contains(j)).fold((0, 0), |(b, a), &j| if raws[j].1.y0 >= top { (b + 1, a) } else { (b, a + 1) });
                        if below > above {
                            let moved: Vec<usize> = order[at..].iter().copied().filter(|j| placed.contains(j)).collect();
                            order.retain(|j| !moved.contains(j));
                            for (n, &k) in moved.iter().enumerate() {
                                order.insert(at + n, k);
                            }
                            order.insert(at + moved.len(), i);
                        } else {
                            order.insert(q + 1, i);
                        }
                    }
                    _ => order.insert(at, i),
                }
                placed.push(i);
            }
        }
    } else {
        let rects: Vec<(Rect, usize)> = raws.iter().map(|r| (r.1, r.3)).collect();
        let mut idx: Vec<usize> = (0..raws.len()).collect();
        xy_cut(&rects, &mut idx, line_h, &mut order);
    }
    // What sits above all the page's other content is read first, wherever the stream draws it: a
    // masthead over the columns (PLOS ONE's name, drawn after the paper's column and before its
    // sidebar).
    // Regression guard (T14-003): find the highest-bottom item in O(N) instead of O(N^2).
    if order.len() > 1 {
        let mut best_y0 = (f32::INFINITY, usize::MAX);
        let mut second_y0 = f32::INFINITY;
        for &i in &order {
            let y0 = raws[i].1.y0;
            if y0 < best_y0.0 {
                second_y0 = best_y0.0;
                best_y0 = (y0, i);
            } else if y0 < second_y0 {
                second_y0 = y0;
            }
        }
        if let Some(&top) = order.iter().find(|&&i| {
            let min_other_y0 = if i == best_y0.1 { second_y0 } else { best_y0.0 };
            min_other_y0 >= raws[i].1.y1 - 1.0
        }) && order.first() != Some(&top)
        {
            order.retain(|&j| j != top);
            order.insert(0, top);
        }
    }
    let saved = match how.images {
        Some(w) if !figures.is_empty() => w.page_images(page).into_iter().map(|(r, p)| (turn.rect(r), p)).collect(),
        _ => Vec::new(),
    };
    let mut slots: Vec<Option<Raw>> = raws.into_iter().map(|r| Some(r.0)).collect();
    let mut found: Vec<Option<Found>> = found.into_iter().map(Some).collect();
    let mut items = Vec::new();
    for i in order {
        match slots[i].take() {
            Some(Raw::Block(g)) => items.push(Item::Lines(in_rows(g, |l| l.bbox))),
            Some(Raw::Table(t)) => {
                let f = found[t].take().unwrap();
                let lines = std::mem::take(&mut table_lines[t]);
                let bbox = f.bbox.intersect(&Rect::new(0.0, 0.0, size.w, size.h));
                items.push(Item::Table { rows: f.rows, header_rows: f.header_rows, method: f.method, spans: f.spans, widths: f.widths, bbox, lines });
            }
            Some(Raw::Figure(bbox, lines)) => {
                let path = saved.iter().filter(|(r, _)| r.intersect(&bbox).area() > 0.5 * bbox.area().min(r.area())).max_by(|a, b| a.0.intersect(&bbox).area().total_cmp(&b.0.intersect(&bbox).area())).map(|(_, p)| p.clone());
                items.push(Item::Figure { path, bbox, lines });
            }
            None => {}
        }
    }
    let fields = doc.form_fields(page);
    Ok(PageDraft { page, size, items, source: tp.source, heading_lines, tagged, chars, unmapped, left, fields, turn, scan_ops })
}
