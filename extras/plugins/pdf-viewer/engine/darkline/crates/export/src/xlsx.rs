//! Excel (.xlsx): the flow's tables as worksheets, through rust_xlsxwriter. A sheet per table (the
//! default), per page, or one for the document; a table that runs on over the next page joined
//! into one; numbers written as numbers, column by column, and what only looks like one (an ID, a
//! postcode, a date) kept as text.

use crate::model::{Block, CellSpan, plain};
use crate::{Flow, Options, Sheets};
use reader_core::{CancelToken, Error, ErrorKind, Result};
use rust_xlsxwriter::{Format, Note, Workbook, XlsxError};

/// Excel's most characters in a cell.
const MAX_CELL: usize = 32_767;
/// Columns are as wide as their longest cell, between these (in characters).
const MIN_WIDTH: usize = 4;
const MAX_WIDTH: usize = 60;

/// A table of the flow: its first page (0-based), the pages it runs over, header rows and rows.
struct Table {
    page: usize,
    last: usize,
    header_rows: usize,
    rows: Vec<Vec<String>>,
    /// Cells over several rows or columns, and the columns' shares of its width (its first page's).
    spans: Vec<CellSpan>,
    widths: Vec<f32>,
}

/// An .xlsx of the flow's tables (or, with none, its paragraphs, one a row). Returns the file,
/// the tables written (with the pages they span) and the characters of text written.
pub(crate) fn write(flow: &Flow, opts: &Options, cancel: &CancelToken) -> Result<(Vec<u8>, usize, usize)> {
    let tables = tables(flow, opts.sheets != Sheets::Page);
    let mark = document_mark(&tables);
    let mut wb = Workbook::new();
    let bold = Format::new().set_bold();
    let plain_format = Format::new();
    let text_format = Format::new().set_num_format("@");
    let mut chars = 0;
    let x = |e: XlsxError| Error::new(ErrorKind::Io, e.to_string());
    if tables.is_empty() {
        let ws = wb.add_worksheet().set_name("Text").map_err(x)?;
        let mut r = 0;
        for b in &flow.blocks {
            let text = match &b.block {
                Block::Title(t) | Block::Heading { text: t, .. } | Block::Para(t) | Block::Caption(t) | Block::Footnote { text: t, .. } => plain(t),
                Block::List { items, .. } => items.iter().map(|(_, _, t)| plain(t)).collect::<Vec<_>>().join("\n"),
                Block::Code(lines) => lines.join("\n"),
                _ => continue,
            };
            let text = clean(&text);
            if text.trim().is_empty() {
                continue;
            }
            chars += text.chars().count();
            ws.write_string(r, 0, &text).map_err(x)?;
            r += 1;
        }
        ws.set_column_width(0, 100).map_err(x)?;
    }
    let mut k = 0;
    let mut i = 0;
    while i < tables.len() {
        if cancel.is_cancelled() {
            return Err(Error::cancelled());
        }
        // The tables this sheet holds.
        let take = match opts.sheets {
            Sheets::Table => 1,
            Sheets::Page => tables[i..].iter().take_while(|t| t.page == tables[i].page).count(),
            Sheets::Document => tables.len(),
        };
        let group = &tables[i..i + take];
        let name = match opts.sheets {
            Sheets::Table => {
                k = if i > 0 && tables[i - 1].page == group[0].page { k + 1 } else { 1 };
                format!("p{}-t{k}", group[0].page + 1)
            }
            Sheets::Page => format!("p{}", group[0].page + 1),
            Sheets::Document => "Tables".into(),
        };
        let ws = wb.add_worksheet().set_name(&name).map_err(x)?;
        let mut widths: Vec<usize> = Vec::new();
        let mut r = 0u32;
        for t in group {
            if r > 0 {
                r += 1; // A blank row between tables.
            }
            let first = r;
            let n = t.rows.iter().map(|row| row.len()).max().unwrap_or(0);
            let kinds: Vec<Vec<Cell>> = (0..n).map(|c| column(t, c, mark)).collect();
            // Cells over several rows or columns merged (their text written into the first), and
            // columns at least their share of the page's width (a hundred characters' worth).
            for s in t.spans.iter().filter(|s| s.row + s.rows <= t.rows.len() && s.col + s.cols <= n && s.rows * s.cols > 1) {
                let f = if s.row < t.header_rows { &bold } else { &plain_format };
                ws.merge_range(first + s.row as u32, s.col as u16, first + (s.row + s.rows - 1) as u32, (s.col + s.cols - 1) as u16, "", f).map_err(x)?;
            }
            if widths.len() < n {
                widths.resize(n, MIN_WIDTH);
            }
            if t.widths.len() == n {
                for (c, share) in t.widths.iter().enumerate() {
                    widths[c] = widths[c].max(((share * 100.0).round() as usize).clamp(MIN_WIDTH, MAX_WIDTH));
                }
            }
            // Empty and covered cells written too, blank in their column's format (Excel leaves out a
            // cell with neither): a reader going by the cells' order, not their references, keeps
            // each value in its column (attention's Table 3: its "(A)" row's values moved left).
            let blanks: Vec<Format> = kinds
                .iter()
                .map(|k| k.iter().find_map(|c| if let Cell::Number { format, .. } = c { Some(Format::new().set_num_format(format)) } else { None }).unwrap_or_else(|| text_format.clone()))
                .collect();
            for (j, row) in t.rows.iter().enumerate() {
                for c in 0..n {
                    let text = row.get(c).map(|s| clean(s.trim())).unwrap_or_default();
                    if text.is_empty() {
                        ws.write_blank(r, c as u16, if j < t.header_rows { &bold } else { &blanks[c] }).map_err(x)?;
                        continue;
                    }
                    chars += text.chars().count();
                    let (rr, cc) = (r, c as u16);
                    // A cell over several columns widens none of them.
                    if !t.spans.iter().any(|s| s.row == j && s.col == c && s.cols > 1) {
                        widths[c] = widths[c].max(text.chars().count().min(MAX_WIDTH));
                    }
                    if j < t.header_rows {
                        ws.write_string_with_format(rr, cc, &text, &bold).map_err(x)?;
                        continue;
                    }
                    match &kinds[c][j - t.header_rows] {
                        Cell::Number { value, format, marker } => {
                            ws.write_number_with_format(rr, cc, *value, &Format::new().set_num_format(format)).map_err(x)?;
                            if let Some(m) = marker {
                                ws.insert_note(rr, cc, &Note::new(format!("Marked {m} in the document: {text}")).set_author("PDF")).map_err(x)?;
                            }
                        }
                        Cell::Text => {
                            ws.write_string(rr, cc, &text).map_err(x)?;
                        }
                    }
                }
                r += 1;
            }
            // A table on its own sheet: its header rows stay in view, and filter it.
            if opts.sheets == Sheets::Table && n > 0 && t.header_rows > 0 && t.header_rows < t.rows.len() {
                ws.set_freeze_panes(first + t.header_rows as u32, 0).map_err(x)?;
                ws.autofilter(first + t.header_rows as u32 - 1, 0, r - 1, (n - 1) as u16).map_err(x)?;
            }
        }
        for (c, w) in widths.iter().enumerate() {
            ws.set_column_width(c as u16, (*w + 2) as f64).map_err(x)?;
        }
        i += take;
    }
    if cancel.is_cancelled() {
        return Err(Error::cancelled());
    }
    let bytes = wb.save_to_buffer().map_err(x)?;
    Ok((bytes, tables.len(), chars))
}

/// The flow's tables in order; with `join`, one that runs on over the next page joined to it, its
/// header rows dropped when they repeat the first's. It runs on when it's as wide and starts the
/// next page, with nothing before it there but a caption labelled as the first's ("Table 5 –
/// Entries … (continued)" after "Table 5 – Entries …").
fn tables(flow: &Flow, join: bool) -> Vec<Table> {
    let mut out: Vec<Table> = Vec::new();
    // Since the last table: something other than page starts and its continuation's caption.
    let mut between = true;
    // The caption just before the last table began, and the last caption seen.
    let (mut caption, mut seen): (Option<String>, Option<String>) = (None, None);
    let label = |t: &str| t.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
    for b in &flow.blocks {
        match &b.block {
            Block::Page { .. } => {}
            Block::Caption(t) if !between && caption.as_deref().is_some_and(|c| label(c) == label(&plain(t))) => continue,
            Block::Table { rows, header_rows, spans, widths, .. } if !rows.is_empty() => {
                let page = b.region.map(|r| r.0).or_else(|| b.source.first().map(|s| s.page)).unwrap_or(0);
                let width = rows.iter().map(|r| r.len()).max().unwrap_or(0);
                let runs_on = join && !between && out.last().is_some_and(|t| t.last + 1 == page && t.rows.iter().map(|r| r.len()).max().unwrap_or(0) == width);
                if runs_on && let Some(t) = out.last_mut() {
                    let repeats = *header_rows > 0 && rows.len() > *header_rows && t.rows.len() >= *header_rows && rows[..*header_rows] == t.rows[..*header_rows];
                    let skip = if repeats { *header_rows } else { 0 };
                    let at = t.rows.len();
                    t.spans.extend(spans.iter().filter(|s| s.row >= skip).map(|s| CellSpan { row: s.row - skip + at, ..*s }));
                    t.rows.extend(rows.iter().skip(skip).cloned());
                    t.last = page;
                } else {
                    out.push(Table { page, last: page, header_rows: (*header_rows).min(rows.len()), rows: rows.clone(), spans: spans.clone(), widths: widths.clone() });
                    caption = seen.take();
                }
                between = false;
                continue;
            }
            Block::Caption(t) => seen = Some(plain(t)),
            _ => seen = None,
        }
        if !matches!(b.block, Block::Page { .. }) {
            between = true;
        }
    }
    out
}

/// What a body cell holds.
#[derive(Clone, Debug, PartialEq)]
enum Cell {
    Text,
    /// A number, its Excel format, and the footnote mark it carried.
    Number { value: f64, format: String, marker: Option<String> },
}

/// The decimal mark most of the document's numbers use, when they say ('.' or ',').
fn document_mark(tables: &[Table]) -> Option<char> {
    let (mut dot, mut comma) = (0, 0);
    for t in tables {
        for r in t.rows.iter().skip(t.header_rows) {
            for c in r {
                match vote(c) {
                    Some('.') => dot += 1,
                    Some(',') => comma += 1,
                    _ => {}
                }
            }
        }
    }
    (dot != comma).then_some(if dot > comma { '.' } else { ',' })
}

/// The decimal mark a number says it uses: "1,234.5" and "12.5" say '.', "1.234,5" and "12,5"
/// say ','; "1,234" could be either, and says nothing.
fn vote(s: &str) -> Option<char> {
    // Only what's shaped like a number votes: digits and separators, a sign, parentheses, a
    // currency or percent sign around them (not "......" placeholders or "U.S.").
    let s = s.trim().trim_matches(|c: char| "()-\u{2212}$€£¥% ".contains(c));
    if !s.chars().any(|c| c.is_ascii_digit()) || !s.chars().all(|c| c.is_ascii_digit() || ",. '\u{a0}\u{202f}".contains(c)) {
        return None;
    }
    let (d, c) = (s.rfind('.'), s.rfind(','));
    match (d, c) {
        (Some(d), Some(c)) => Some(if d > c { '.' } else { ',' }),
        (Some(p), None) | (None, Some(p)) => {
            let mark = s.as_bytes()[p] as char;
            let tail = s[p + 1..].chars().take_while(char::is_ascii_digit).count();
            let several = s.matches(mark).count() > 1;
            if several { Some(if mark == '.' { ',' } else { '.' }) } else if tail != 3 && tail > 0 { Some(mark) } else { None }
        }
        (None, None) => None,
    }
}

/// A column's body cells: numbers where the column reads as numbers in its decimal mark (its
/// own, else the document's, else '.').
fn column(t: &Table, c: usize, doc: Option<char>) -> Vec<Cell> {
    let body: Vec<&str> = t.rows.iter().skip(t.header_rows).map(|r| r.get(c).map(String::as_str).unwrap_or("")).collect();
    let (mut dot, mut comma) = (0, 0);
    for s in &body {
        match vote(s) {
            Some('.') => dot += 1,
            Some(',') => comma += 1,
            _ => {}
        }
    }
    let mark = if dot != comma { if dot > comma { '.' } else { ',' } } else { doc.unwrap_or('.') };
    body.iter().map(|s| number(s, mark).unwrap_or(Cell::Text)).collect()
}

/// `s` as a number in decimal mark `mark`, with its format: thousands separators, a minus sign
/// or parentheses, a percent sign, a currency sign before or after, and a footnote mark after
/// (stripped). None for anything else: words, dates, codes with leading zeros, more digits than a
/// number keeps (16 or more).
fn number(s: &str, mark: char) -> Option<Cell> {
    let mut t = s.trim().to_string();
    if t.is_empty() {
        return None;
    }
    // A footnote mark after it: "12.5*", "12.5†", "12.5ᵃ".
    let mut marker = None;
    let ends = |t: &str| t.chars().last().is_some_and(|c| "*†‡§¶ᵃᵇᶜᵈᵉ¹²³⁴⁵⁶⁷⁸⁹⁰".contains(c));
    if ends(&t) && t.chars().count() > 1 {
        let cut = t.char_indices().rev().take_while(|(_, c)| "*†‡§¶ᵃᵇᶜᵈᵉ¹²³⁴⁵⁶⁷⁸⁹⁰".contains(*c)).last().map(|(i, _)| i)?;
        marker = Some(t[cut..].to_string());
        t.truncate(cut);
        t = t.trim_end().to_string();
    }
    let mut negative = false;
    if t.starts_with('(') && t.ends_with(')') && t.len() > 2 {
        negative = true;
        t = t[1..t.len() - 1].trim().to_string();
    }
    if let Some(rest) = t.strip_prefix(['-', '\u{2212}', '\u{2013}']) {
        negative = !negative;
        t = rest.trim_start().to_string();
    }
    let mut currency = None;
    for sym in ['$', '€', '£', '¥'] {
        if let Some(rest) = t.strip_prefix(sym) {
            currency = Some((sym, true));
            t = rest.trim_start().to_string();
        } else if let Some(rest) = t.strip_suffix(sym) {
            currency = Some((sym, false));
            t = rest.trim_end().to_string();
        }
    }
    // A minus after the currency sign: "$-12".
    if let Some(rest) = t.strip_prefix(['-', '\u{2212}']) {
        negative = !negative;
        t = rest.to_string();
    }
    let percent = t.ends_with('%');
    if percent {
        t = t[..t.len() - 1].trim_end().to_string();
    }
    let (int, frac) = match t.rfind(mark) {
        Some(p) => (&t[..p], Some(&t[p + mark.len_utf8()..])),
        None => (t.as_str(), None),
    };
    if frac.is_some_and(|f| f.is_empty() || !f.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    // The integer part: digits, grouped in threes by one separator (not the decimal mark).
    let groups: Vec<&str> = int.split(|c: char| !c.is_ascii_digit()).collect();
    let seps: Vec<char> = int.chars().filter(|c| !c.is_ascii_digit()).collect();
    if int.is_empty() || groups.iter().any(|g| g.is_empty()) {
        return None;
    }
    let grouped = !seps.is_empty();
    if grouped {
        let sep = seps[0];
        if sep == mark || !seps.iter().all(|&c| c == sep) || ![',', '.', ' ', '\u{a0}', '\u{202f}', '\''].contains(&sep) || groups[0].len() > 3 || groups[1..].iter().any(|g| g.len() != 3) {
            return None;
        }
    }
    let digits: String = groups.concat();
    // Leading zeros are a code's (an ID, a postcode), not a number's.
    if digits.len() > 1 && digits.starts_with('0') {
        return None;
    }
    let frac = frac.unwrap_or("");
    if (digits.trim_start_matches('0').len() + frac.len()) > 15 {
        return None;
    }
    let mut value: f64 = format!("{digits}.{}", if frac.is_empty() { "0" } else { frac }).parse().ok()?;
    if negative {
        value = -value;
    }
    let places = if frac.is_empty() { String::new() } else { format!(".{}", "0".repeat(frac.len())) };
    let base = format!("{}0{places}", if grouped { "#,##" } else { "" });
    let mut format = if percent {
        value /= 100.0;
        format!("0{places}%")
    } else {
        base
    };
    if let Some((sym, before)) = currency {
        format = if before { format!("\"{sym}\"{format}") } else { format!("{format}\" {sym}\"") };
    }
    if negative && s.trim().starts_with('(') {
        format = format!("{format};({format})");
    }
    Some(Cell::Number { value, format, marker })
}

/// Text for a cell: no control characters (Excel won't open a file with them), at most Excel's
/// length.
fn clean(s: &str) -> String {
    let t: String = s.chars().filter(|c| !c.is_control() || *c == '\n' || *c == '\t').collect();
    if t.chars().count() > MAX_CELL { t.chars().take(MAX_CELL).collect() } else { t }
}
