//! What copying reading mode's text gives, the same on every platform: its texts in reading order,
//! a blank line between paragraphs, a list's items a line each with their markers (put back when
//! an item is copied from its start), a footnote with its mark, a contents entry's title and page
//! number tab-separated, and a table's rows a line each with a tab between cells, as many as the
//! columns between them: an empty cell, or one a merged cell covers, keeps its place, as a
//! spreadsheet pastes it. Figures have no text.
//!
//! Each block shows its text as *pieces* (`pieces`), which a reading view draws as its selectable
//! texts and a selection's ends are placed in: a paragraph, heading, caption, footnote or code block
//! is one; a list one per item (a contents entry two: its title and its page number); a table one
//! per cell that holds something, in reading order (`table_cells`).

use crate::model::{Block, CellSpan, Link, Span, plain};
use crate::{Flow, Pass};
use reader_core::{CancelToken, Document, Result};

/// A table cell as a reading view sets it: over rows `row..row + rows` and kept columns
/// `at..at + cols` (the columns that hold something; one a merged cell covers isn't a cell).
#[derive(Clone, Debug, PartialEq)]
pub struct TableCell {
    pub row: usize,
    pub rows: usize,
    pub at: usize,
    pub cols: usize,
    pub text: String,
}

/// A table's cells: `kept`, its source columns that hold something, in order; `cells`, row by row,
/// each where it starts (its text trimmed; an empty one is a cell too, drawn with its rule).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableCells {
    pub kept: Vec<usize>,
    pub cells: Vec<TableCell>,
}

/// `rows` with `spans` (the flow's `merged`, as Word and Excel export them): each merged cell over
/// its columns and rows (clipped to the table; one overlapping another left out), the cells it
/// covers not cells, and the columns that hold nothing left out.
pub fn table_cells(rows: &[Vec<String>], spans: &[CellSpan]) -> TableCells {
    let n = rows.len();
    let m = rows.iter().map(Vec::len).max().unwrap_or(0).max(spans.iter().filter(|s| s.row < n).map(|s| s.col + 1).max().unwrap_or(0));
    let text = |r: usize, c: usize| rows.get(r).and_then(|x| x.get(c)).map_or("", |t| t.trim());
    let mut top: Vec<Option<(usize, usize)>> = vec![None; n * m];
    let mut under = vec![false; n * m];
    for s in spans.iter().filter(|s| s.row < n && s.col < m) {
        let (h, w) = (s.rows.max(1).min(n - s.row), s.cols.max(1).min(m - s.col));
        let cells = || (s.row..s.row + h).flat_map(move |r| (s.col..s.col + w).map(move |c| r * m + c));
        if (h, w) == (1, 1) || cells().any(|k| top[k].is_some() || under[k]) {
            continue;
        }
        top[s.row * m + s.col] = Some((h, w));
        for k in cells().skip(1) {
            under[k] = true;
        }
    }
    let kept: Vec<usize> = (0..m).filter(|&c| (0..n).any(|r| !under[r * m + c] && !text(r, c).is_empty())).collect();
    let at = |c: usize| kept.iter().position(|&k| k >= c).unwrap_or(kept.len());
    let mut cells = Vec::new();
    for r in 0..n {
        for c in (0..m).filter(|&c| !under[r * m + c]) {
            let (h, w) = top[r * m + c].unwrap_or((1, 1));
            let (a, k) = (at(c), at(c + w) - at(c));
            if k > 0 {
                cells.push(TableCell { row: r, rows: h, at: a, cols: k, text: text(r, c).to_string() });
            }
        }
    }
    TableCells { kept, cells }
}

/// A contents page's entry as the flow gives it (a title, " … ", its page number, both linked):
/// the title, the number, and where it goes.
pub fn contents_entry(spans: &[Span]) -> Option<(String, String, usize, Option<f32>)> {
    let [.., dots, num] = spans else { return None };
    let Some(Link::Page(p, top)) = &num.link else { return None };
    (dots.text.trim() == "…" && num.text.chars().count() <= 6).then(|| (plain(&spans[..spans.len() - 2]), num.text.clone(), *p, *top))
}

/// A list item's marker as copied: "1. ", else "- ".
pub fn item_marker(ordered: bool, number: Option<u32>) -> String {
    match (ordered, number) {
        (true, Some(m)) => format!("{m}. "),
        _ => "- ".to_string(),
    }
}

/// One of a block's texts, as a reading view draws it, and how copying joins it.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub text: String,
    pub kind: PieceKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PieceKind {
    /// Text, and what goes before it when it's copied from its start (a list item's marker, a
    /// footnote's mark). A blank line between blocks; a block's own pieces (its items) a line each.
    Text { prefix: String },
    /// A contents entry's page number, a tab after its title.
    EntryPage,
    /// A table cell, at `row` and kept column `at`.
    Cell { row: usize, at: usize },
}

fn text(text: String, prefix: String) -> Piece {
    Piece { text, kind: PieceKind::Text { prefix } }
}

/// `block`'s pieces in reading order (none for a figure or a page's start).
pub fn pieces(block: &Block) -> Vec<Piece> {
    match block {
        Block::Title(t) | Block::Para(t) | Block::Caption(t) | Block::Heading { text: t, .. } => vec![text(plain(t), String::new())],
        Block::Footnote { mark, text: t, .. } => vec![text(plain(t), format!("{mark} "))],
        Block::Code(lines) => vec![text(lines.join("\n"), String::new())],
        Block::List { ordered, items } => items
            .iter()
            .flat_map(|(_, number, t)| match contents_entry(t) {
                Some((title, num, ..)) => vec![text(title, String::new()), Piece { text: num, kind: PieceKind::EntryPage }],
                None => vec![text(plain(t), item_marker(*ordered, *number))],
            })
            .collect(),
        Block::Table { rows, spans, .. } => table_cells(rows, spans).cells.into_iter().filter(|c| !c.text.is_empty()).map(|c| Piece { kind: PieceKind::Cell { row: c.row, at: c.at }, text: c.text }).collect(),
        _ => Vec::new(),
    }
}

/// Copied text, a block at a time, in reading order, and the same as HTML (`finish_with_html`):
/// headings as `<h1>` to `<h6>`, paragraphs and captions `<p>`, code `<pre>`, lists `<ul>` or
/// `<ol>`, tables `<table>` with their header rows' cells `<th>` and merged cells' `colspan` and
/// `rowspan` (part of a table keeps its grid: the cells not taken are empty), so a word processor
/// or a spreadsheet pastes the structure. `Copy::markdown` gives it as Markdown instead
/// (`finish_markdown`), as the document's export writes it: the blocks taken, cut where the copy
/// starts and ends (a paragraph's emphasis and links kept; part of one list item alone a paragraph).
#[derive(Default)]
pub struct Copy {
    out: String,
    html: String,
    /// `Copy::markdown`: the blocks taken, cut to what's taken, for `finish_markdown`.
    md: Option<Vec<Block>>,
    /// The last piece's kind and its block (`block`'s call).
    prev: Option<(PieceKind, usize)>,
    blocks: usize,
    pieces: usize,
    first_prefix: usize,
    first_whole: bool,
}

impl Copy {
    /// A copy that keeps its blocks for `finish_markdown`.
    pub fn markdown() -> Self {
        Self { md: Some(Vec::new()), ..Self::default() }
    }

    /// Adds `block`'s text from `from` (a piece and a byte offset in its text; the block's start
    /// when None) to `to` (its end when None), each clamped to the block. Blocks come in reading
    /// order, each once.
    pub fn block(&mut self, block: &Block, from: Option<(usize, usize)>, to: Option<(usize, usize)>) {
        let id = self.blocks;
        self.blocks += 1;
        let ps = pieces(block);
        let (p0, o0) = from.unwrap_or((0, 0));
        let (p1, o1) = to.unwrap_or((usize::MAX, usize::MAX));
        let mut taken: Vec<(PieceKind, String, bool)> = Vec::new();
        let mut cuts: Vec<(usize, usize, usize)> = Vec::new();
        for (k, p) in ps.iter().enumerate().filter(|(k, _)| *k >= p0 && *k <= p1) {
            let a = if k == p0 { floor(&p.text, o0) } else { 0 };
            let b = if k == p1 { floor(&p.text, o1) } else { p.text.len() };
            if a >= b {
                continue;
            }
            self.piece(p.kind.clone(), &p.text[a..b], a == 0, a == 0 && b == p.text.len(), id);
            taken.push((p.kind.clone(), p.text[a..b].to_string(), a == 0));
            cuts.push((k, a, b));
        }
        self.block_html(block, &taken);
        if let Some(md) = &mut self.md
            && let Some(b) = cut_block(block, &ps, &cuts)
        {
            md.push(b);
        }
    }

    /// `block`'s pieces `taken` (kind, text, from its start) as HTML.
    fn block_html(&mut self, block: &Block, taken: &[(PieceKind, String, bool)]) {
        if taken.is_empty() {
            return;
        }
        let h = &mut self.html;
        let text = |taken: &[(PieceKind, String, bool)]| {
            taken.iter().map(|(k, t, start)| match k {
                PieceKind::Text { prefix } if *start => format!("{}{}", escape(prefix), escape(t)),
                _ => escape(t),
            }).collect::<String>()
        };
        match block {
            Block::Title(_) => h.push_str(&format!("<h1>{}</h1>", text(taken))),
            Block::Heading { level, .. } => {
                let l = (*level).clamp(1, 6);
                h.push_str(&format!("<h{l}>{}</h{l}>", text(taken)));
            }
            Block::Code(_) => h.push_str(&format!("<pre>{}</pre>", text(taken))),
            Block::List { ordered, .. } => {
                let tag = if *ordered { "ol" } else { "ul" };
                h.push_str(&format!("<{tag}>"));
                let mut open = false;
                for (k, t, _) in taken {
                    match k {
                        // A contents entry's number in its title's item.
                        PieceKind::EntryPage if open => h.push_str(&format!(" {}", escape(t))),
                        _ => {
                            if open {
                                h.push_str("</li>");
                            }
                            h.push_str(&format!("<li>{}", escape(t)));
                            open = true;
                        }
                    }
                }
                if open {
                    h.push_str("</li>");
                }
                h.push_str(&format!("</{tag}>"));
            }
            Block::Table { rows, spans, header_rows, .. } => {
                let cells = table_cells(rows, spans).cells;
                let at = |r: usize, c: usize| taken.iter().find(|(k, ..)| matches!(k, PieceKind::Cell { row, at } if *row == r && *at == c)).map(|(_, t, _)| t.as_str());
                let picked: Vec<usize> = taken.iter().filter_map(|(k, ..)| match k {
                    PieceKind::Cell { row, .. } => Some(*row),
                    _ => None,
                }).collect();
                let (r0, r1) = (picked.iter().copied().min().unwrap_or(0), picked.iter().copied().max().unwrap_or(0));
                h.push_str("<table>");
                for r in r0..=r1 {
                    h.push_str("<tr>");
                    // Each cell over this row where it starts here (or at the first row taken).
                    for c in cells.iter().filter(|c| c.row.max(r0) == r && c.row + c.rows > r0) {
                        let tag = if c.row < *header_rows { "th" } else { "td" };
                        let rows = (c.row + c.rows).min(r1 + 1) - r;
                        let mut attrs = String::new();
                        if c.cols > 1 {
                            attrs.push_str(&format!(" colspan=\"{}\"", c.cols));
                        }
                        if rows > 1 {
                            attrs.push_str(&format!(" rowspan=\"{rows}\""));
                        }
                        let t = if c.row == r { at(c.row, c.at).map(escape).unwrap_or_default() } else { String::new() };
                        h.push_str(&format!("<{tag}{attrs}>{t}</{tag}>"));
                    }
                    h.push_str("</tr>");
                }
                h.push_str("</table>");
            }
            _ => h.push_str(&format!("<p>{}</p>", text(taken))),
        }
    }

    fn piece(&mut self, kind: PieceKind, text: &str, from_start: bool, whole: bool, block: usize) {
        let tabs = |out: &mut String, n: usize| out.extend(std::iter::repeat_n('\t', n));
        if let Some((p, pb)) = &self.prev {
            match (p, &kind) {
                (PieceKind::Cell { row: pr, at: pa }, PieceKind::Cell { row, at }) if *pb == block => {
                    if pr == row {
                        tabs(&mut self.out, at.saturating_sub(*pa).max(1));
                    } else {
                        self.out.push('\n');
                        tabs(&mut self.out, *at);
                    }
                }
                (_, PieceKind::EntryPage) => self.out.push('\t'),
                _ => {
                    let want = if *pb == block { 1 } else { 2 };
                    let have = self.out.bytes().rev().take_while(|&b| b == b'\n').count();
                    self.out.extend(std::iter::repeat_n('\n', want - have.min(want)));
                    if let PieceKind::Cell { at, .. } = kind {
                        tabs(&mut self.out, at);
                    }
                }
            }
        }
        let prefix = match &kind {
            PieceKind::Text { prefix, .. } if from_start => prefix.as_str(),
            _ => "",
        };
        if self.pieces == 0 {
            (self.first_prefix, self.first_whole) = (prefix.len(), whole);
        }
        self.out.push_str(prefix);
        self.out.push_str(text);
        self.pieces += 1;
        self.prev = Some((kind, block));
    }

    pub fn finish(self) -> String {
        self.finish_with_html().0
    }

    /// The blocks taken as Markdown (a `Copy::markdown`; empty for any other).
    pub fn finish_markdown(self) -> String {
        let blocks = self.md.unwrap_or_default();
        crate::markdown::write(&blocks, &crate::Options::default(), &reader_core::DocInfo::default()).trim_end().to_string()
    }

    /// The text and the same as HTML (a fragment, its blocks one after another).
    pub fn finish_with_html(mut self) -> (String, String) {
        // Part of one item alone: without its marker.
        if self.pieces == 1 && !self.first_whole {
            self.out.drain(..self.first_prefix);
        }
        (self.out, self.html)
    }
}

/// Bytes `a..b` of inline text's plain text, its spans' styles and links kept.
fn cut(t: &[Span], a: usize, b: usize) -> Vec<Span> {
    let mut at = 0;
    let mut out = Vec::new();
    for s in t {
        let (s0, s1) = (at, at + s.text.len());
        at = s1;
        let (x, y) = (a.max(s0), b.min(s1));
        if x < y {
            out.push(Span { text: s.text[x - s0..y - s0].to_string(), ..s.clone() });
        }
    }
    out
}

/// `block` cut to pieces `cuts` (a piece of `ps` and its bytes taken), for Markdown: none for a
/// figure, a page's start, or a block nothing was taken from.
fn cut_block(block: &Block, ps: &[Piece], cuts: &[(usize, usize, usize)]) -> Option<Block> {
    let &(_, a, b) = cuts.first()?;
    if cuts.len() == ps.len() && cuts.iter().all(|&(k, a, b)| a == 0 && b == ps[k].text.len()) && !matches!(block, Block::Figure { .. } | Block::Page { .. }) {
        return Some(block.clone());
    }
    Some(match block {
        Block::Title(t) => Block::Title(cut(t, a, b)),
        Block::Para(t) => Block::Para(cut(t, a, b)),
        Block::Caption(t) => Block::Caption(cut(t, a, b)),
        Block::Heading { level, text } => Block::Heading { level: *level, text: cut(text, a, b) },
        Block::Footnote { n, mark, text, referenced } => Block::Footnote { n: *n, mark: mark.clone(), text: cut(text, a, b), referenced: *referenced },
        Block::Code(lines) => Block::Code(lines.join("\n")[a..b].split('\n').map(str::to_string).collect()),
        Block::List { ordered, items } => {
            // Each item's pieces: a contents entry's two (its title and number, kept whole), else one.
            let mut k = 0;
            let mut kept = Vec::new();
            for (depth, number, t) in items {
                let n = if contents_entry(t).is_some() { 2 } else { 1 };
                let mine: Vec<_> = cuts.iter().filter(|c| c.0 >= k && c.0 < k + n).collect();
                if let Some(&&(_, a, b)) = mine.first() {
                    kept.push((*depth, *number, if n == 1 { cut(t, a, b) } else { t.clone() }));
                }
                k += n;
            }
            match kept.as_slice() {
                // Part of one item alone: its text, without the list.
                [(_, _, t)] if cuts.len() == 1 && (a > 0 || b < ps[cuts[0].0].text.len()) => Block::Para(t.clone()),
                _ => Block::List { ordered: *ordered, items: kept },
            }
        }
        Block::Table { rows, header_rows, method, spans, widths } => {
            // The rows taken, each cell taken as it was, the others empty (the grid kept).
            let kept = table_cells(rows, spans).kept;
            let text = |r: usize, c: usize| {
                let at = kept.iter().position(|&k| k == c)?;
                cuts.iter().find(|&&(k, ..)| ps[k].kind == PieceKind::Cell { row: r, at }).map(|&(k, a, b)| ps[k].text[a..b].to_string())
            };
            let picked: Vec<usize> = cuts.iter().filter_map(|&(k, ..)| match ps[k].kind {
                PieceKind::Cell { row, .. } => Some(row),
                _ => None,
            }).collect();
            let (r0, r1) = (picked.iter().copied().min()?, picked.iter().copied().max()?);
            let m = rows.iter().map(Vec::len).max().unwrap_or(0);
            Block::Table {
                rows: (r0..=r1).map(|r| (0..m).map(|c| text(r, c).unwrap_or_default()).collect()).collect(),
                header_rows: header_rows.saturating_sub(r0),
                method: *method,
                spans: spans.iter().filter(|s| s.row >= r0 && s.row <= r1).map(|s| CellSpan { row: s.row - r0, rows: s.rows.min(r1 + 1 - s.row), ..*s }).collect(),
                widths: widths.clone(),
            }
        }
        _ => return None,
    })
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("<br>"),
            c => out.push(c),
        }
    }
    out
}

fn floor(s: &str, at: usize) -> usize {
    s.floor_char_boundary(at.min(s.len()))
}

/// Every block of `pages` into `c`, flowed six at a time: as many windows at once as there are
/// cores, joined in order. The same windows, so the same text; a window alone keeps only six pages'
/// workers busy (the Arm manual's 17,150 pages took 22 s one window at a time).
pub fn copy_pages(doc: &Document, pages: std::ops::Range<usize>, pass: &Pass, cancel: &CancelToken, c: &mut Copy) -> Result<()> {
    let windows: Vec<Vec<usize>> = pages.clone().step_by(6).map(|a| (a..(a + 6).min(pages.end)).collect()).collect();
    let at_once = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16);
    for batch in windows.chunks(at_once) {
        let flows: Vec<Result<Flow>> = std::thread::scope(|s| {
            let workers: Vec<_> = batch.iter().map(|w| s.spawn(move || crate::flow(doc, w, pass, cancel))).collect();
            workers.into_iter().map(|h| h.join().unwrap_or_else(|_| Err(reader_core::Error::new(reader_core::ErrorKind::Render, "a window's flow panicked")))).collect()
        });
        for flow in flows {
            for fb in &flow?.blocks {
                c.block(&fb.block, None, None);
            }
        }
    }
    Ok(())
}
