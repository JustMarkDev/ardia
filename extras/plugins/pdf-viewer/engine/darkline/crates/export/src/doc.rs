//! Pass 2, over the whole document in order: body size, vocabulary, running heads and feet,
//! headings (the outline's heuristic, or the tags), then each page's lines classified into
//! headings, paragraphs, lists, code, captions and footnotes, and paragraphs joined across
//! blocks and pages.

use crate::model::{Block, Inline, Link, Source, Span};
use crate::page::{Item, Line, PageDraft, is_cjk};
use crate::Options;
use reader_core::{CancelToken, Error, Rect};
use reader_core::outline::{HeadingLines, furniture_key, text_headings};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// Where the headings came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeadingSource {
    Tagged,
    Text,
    None,
}

/// What pass 2 found, for the report.
#[derive(Default)]
pub(crate) struct Counts {
    pub furniture: usize,
}

pub(crate) struct Built {
    pub blocks: Vec<Block>,
    /// Each block's sources (`blocks`' order).
    pub sources: Vec<Src>,
    pub heading_source: Option<HeadingSource>,
    pub counts: Counts,
    /// Text left out of the blocks: running heads, feet and page numbers, vertical lines.
    pub left_out: Vec<Source>,
    /// Deterministic document-pass heuristic scan-step count (furniture/shapes/heads).
    pub scan_ops: usize,
}

/// Where a block is: its lines, and a figure's or table's region (page, box).
#[derive(Clone, Default)]
pub(crate) struct Src {
    pub lines: Vec<Source>,
    pub region: Option<(usize, Rect)>,
}

impl Src {
    fn of(page: usize, ls: &[Line]) -> Src {
        Src { lines: ls.iter().flat_map(|l| l.chars.iter().map(move |r| Source { page, rect: l.bbox, chars: r.clone() })).collect(), region: None }
    }

    fn region(page: usize, bbox: Rect, lines: Vec<(Range<usize>, Rect)>) -> Src {
        Src { lines: lines.into_iter().map(|(chars, rect)| Source { page, rect, chars }).collect(), region: Some((page, bbox)) }
    }

    fn add(&mut self, o: Src) {
        self.lines.extend(o.lines);
        self.region = self.region.or(o.region);
    }
}

/// A line near a page's edge: its page, size, box, band (`band`), very text (`exact`), whether a
/// title goes on from it (`goes_on`), and its numbers less its page (`page_offsets`).
type EdgeLine = (usize, f32, Rect, u8, u64, bool, Vec<i64>);

/// The document's own measures, from the pages read: body size, vocabulary (for broken words),
/// running heads and feet, and the lines the heading heuristic reads. A sample's stand in for the
/// whole document's when only some of its pages are converted (a reflow window).
#[derive(Default)]
pub(crate) struct Measures {
    pages: HashSet<usize>,
    sizes: HashMap<i32, usize>,
    vocab: HashSet<String>,
    /// Lines in a page's outer fifths or drawn across it, by their text (numbers aside).
    furniture: HashMap<String, Vec<EdgeLine>>,
    /// Figures' pages and places (a logo every slide repeats).
    figures: Vec<(usize, Rect)>,
    heading_lines: Vec<HeadingLines>,
    /// Lines of a word and a number alone ("Article 11", "Art 28", "المادة 2"): the numbers each
    /// word was seen with.
    labels: HashMap<String, HashSet<String>>,
    /// Lines near a page's edge by their shape (`shape`): their pages and boxes.
    shapes: HashMap<String, Vec<(usize, Rect)>>,
}

/// A line's shape: its words in lower case, a word with a number in it any number ("SECTION D.1"
/// over an appendix's pages as "SECTION 3.1" over the others').
fn shape(text: &str) -> String {
    text.split_whitespace().map(|w| if w.chars().any(|c| c.is_ascii_digit()) { "#".to_string() } else { w.to_lowercase() }).collect::<Vec<_>>().join(" ")
}

/// A line that is a word and a number alone, either way round ("Article 11", "Art 28a",
/// "المادة 2", "Article (3).", "Table A-1."): the word in lower case, and the number.
fn label(text: &str) -> Option<(String, String)> {
    let parts: Vec<&str> = text.split_whitespace().collect();
    let [a, b] = parts[..] else { return None };
    let word = |w: &str| w.chars().count() >= 2 && w.chars().all(char::is_alphabetic);
    let number = |n: &str| {
        let n = n.trim_end_matches(['.', ':']).trim_start_matches('(').trim_end_matches(')');
        // An appendix's: "A-1" (not a section's "D.1", a running head's).
        let n = n.strip_prefix(|c: char| c.is_ascii_uppercase()).and_then(|r| r.strip_prefix('-')).unwrap_or(n);
        let digits = n.trim_end_matches(|c: char| c.is_ascii_lowercase());
        !digits.is_empty() && n.len() - digits.len() <= 1 && digits.chars().all(char::is_numeric)
    };
    if word(a) && number(b) {
        Some((a.to_lowercase(), b.to_string()))
    } else if number(a) && word(b) {
        Some((b.to_lowercase(), a.to_string()))
    } else {
        None
    }
}

impl Measures {
    /// The size most of the text is set in (the smaller of two as common), as `build` takes it.
    pub(crate) fn body_size(&self) -> Option<f32> {
        self.sizes.iter().max_by_key(|(s, n)| (**n, -**s)).map(|(s, _)| *s as f32 / 2.0)
    }

    /// Page `d`'s measures added (once a page); `headings`: its heading lines kept too.
    pub(crate) fn measure(&mut self, d: &PageDraft, headings: bool) {
        if !self.pages.insert(d.page) {
            return;
        }
        for it in &d.items {
            if let Item::Figure { bbox, .. } = it {
                self.figures.push((d.page, *bbox));
            }
            let Item::Lines(lines) = it else { continue };
            for (k, l) in lines.iter().enumerate() {
                *self.sizes.entry((l.size * 2.0).round() as i32).or_default() += l.text.chars().count();
                add_words(&mut self.vocab, &l.text);
                if let Some((w, n)) = label(&l.text) {
                    self.labels.entry(w).or_default().insert(n);
                }
                if l.bbox.y0 < 0.2 * d.size.h || l.bbox.y1 > 0.8 * d.size.h || across(l) {
                    let opens = lines.get(k + 1).is_some_and(|n| goes_on(l, n));
                    self.furniture.entry(furniture_key(&l.text)).or_default().push((d.page, l.size, l.bbox, band(&l.bbox, d.size.h), exact(&l.text), opens, page_offsets(&l.text, d.page)));
                    self.shapes.entry(shape(&l.text)).or_default().push((d.page, l.bbox));
                }
            }
        }
        if headings && let Some(h) = &d.heading_lines {
            self.heading_lines.push(h.clone());
        }
    }

    /// Page `tp`'s lines near its top and bottom, for running heads and feet only (a window's
    /// neighbours: a chapter's running head, which a sample of the document rarely meets).
    pub(crate) fn edges(&mut self, tp: &reader_core::TextPage) {
        let h = tp.size.h;
        // And its labels ("Figure 2." on the next page): a window learns them from its neighbours.
        for l in &tp.lines {
            let text: String = tp.chars[l.chars.clone()].iter().filter(|c| !c.synthetic).map(|c| c.c).collect();
            if let Some((w, n)) = label(&text) {
                self.labels.entry(w).or_default().insert(n);
            }
        }
        for l in tp.lines.iter().filter(|l| l.bbox.y0 < 0.2 * h || l.bbox.y1 > 0.8 * h) {
            let chars = &tp.chars[l.chars.clone()];
            let text: String = chars.iter().filter(|c| !c.synthetic).map(|c| c.c).collect();
            let size = chars.iter().find(|c| !c.synthetic).map_or(0.0, |c| c.size);
            self.furniture.entry(furniture_key(&text)).or_default().push((tp.page, size, l.bbox, band(&l.bbox, h), exact(&text), false, page_offsets(&text, tp.page)));
            self.shapes.entry(shape(&text)).or_default().push((tp.page, l.bbox));
        }
    }
}

/// Whether `line` (folded) is a run of whole words of `title` (`folded` its fold): not the
/// letters of a short line inside a word of the title ("Sign" in "Third Party Designee").
fn whole_words(title: &str, folded: &str, line: &str) -> bool {
    let mut bounds = vec![0];
    for w in title.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        bounds.push(bounds.last().unwrap_or(&0) + fold(w).len());
    }
    folded.match_indices(line).any(|(i, _)| bounds.contains(&i) && bounds.contains(&(i + line.len())))
}

/// Lower-case letters and digits only, for comparing titles with lines.
fn fold(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

fn median(mut v: Vec<f32>) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f32::total_cmp);
    v[v.len() / 2]
}

/// A title going on from line `l` to `n`, the line after it: the same size, right under it, lined
/// up at its left or centre.
fn goes_on(l: &Line, n: &Line) -> bool {
    let aligned = (n.bbox.x0 - l.bbox.x0).abs() < 0.5 * l.size || (n.bbox.center().x - l.bbox.center().x).abs() < 0.5 * l.size;
    (n.size - l.size).abs() <= 0.15 * l.size && n.bbox.y0 >= l.bbox.y1 - 0.3 * l.size && n.bbox.y0 - l.bbox.y1 < 0.5 * l.size && aligned
}

/// A box's band on a page `h` tall: 1 in its top tenth, 2 in its bottom tenth, else 0.
fn band(r: &Rect, h: f32) -> u8 {
    if r.y0 < 0.1 * h {
        1
    } else if r.y1 > 0.9 * h {
        2
    } else {
        0
    }
}

/// A line's numbers less its page's index: one the same on every page for a page number in a
/// running head or foot ("Income in the United States: 2023 17", the year aside), not for an
/// article's or a table's number ("Art 28", "Source data: Table 1") or a date.
fn page_offsets(t: &str, page: usize) -> Vec<i64> {
    // A front matter's in roman numerals ("iii", "iv").
    let roman = |w: &str| {
        let v = |c: char| match c {
            'i' => 1,
            'v' => 5,
            'x' => 10,
            'l' => 50,
            'c' => 100,
            _ => 0,
        };
        let w = w.to_lowercase();
        let ds: Vec<i64> = w.chars().map(v).collect();
        (!ds.is_empty() && ds.len() <= 6 && ds.iter().all(|&d| d > 0)).then(|| ds.iter().enumerate().map(|(k, &d)| if ds.get(k + 1).is_some_and(|&n| n > d) { -d } else { d }).sum())
    };
    let arabic = t.split(|c: char| !c.is_ascii_digit()).filter_map(|n| (!n.is_empty() && n.len() <= 6).then(|| n.parse::<i64>().ok()).flatten());
    let romans = t.split_whitespace().filter_map(roman);
    arabic.chain(romans).take(4).map(|n| n - page as i64).collect()
}

/// A line's very text, spaces aside (as a page's lines and its text layer's read it).
fn exact(t: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    t.split_whitespace().for_each(|w| w.hash(&mut h));
    h.finish()
}

/// A line drawn across the page, its box taller than three of its lines: a diagonal watermark.
fn across(l: &Line) -> bool {
    l.bbox.height() > 3.0 * l.size.max(1.0)
}

/// A page number on its own: "12", "- 12 -", "Page 3 of 9", "Seite 1 von 2", "iv".
pub(crate) fn page_number(t: &str) -> bool {
    let t = t.trim().trim_matches(|c: char| c == '-' || c == '–' || c == '—' || c.is_whitespace()).to_lowercase();
    let t = t.strip_prefix("page").map(|s| s.trim()).unwrap_or(&t);
    let num = |s: &str| !s.is_empty() && (s.chars().all(|c| c.is_ascii_digit()) && s.len() <= 4 || s.len() <= 6 && s.chars().all(|c| "ivxlcdm".contains(c)));
    if num(t) {
        return true;
    }
    for sep in [" of ", "/"] {
        if let Some((a, b)) = t.split_once(sep) {
            return num(a.trim()) && num(b.trim());
        }
    }
    // In other languages: "Seite 1 von 2", "Página 1 de 2".
    let word = |s: &str, most: usize| s.chars().count() <= most && s.chars().all(char::is_alphabetic);
    matches!(t.split_whitespace().collect::<Vec<_>>()[..], [w, a, sep, b] if word(w, 10) && word(sep, 4) && num(a) && num(b))
}

/// Ends a sentence (so the next block starts a new paragraph).
fn terminated(text: &str) -> bool {
    let t = text.trim_end().trim_end_matches(['"', '”', '’', '\'', ')', ']', '*']);
    t.ends_with(['.', '!', '?', ':', '。', '！', '？', '…', ';'])
}

fn starts_lower(text: &str) -> bool {
    text.trim_start().chars().next().is_some_and(|c| c.is_lowercase())
}

/// A word in capitals broken over the line: the letters before `acc`'s hyphen and the next line's
/// first word all capitals ("CHO-" "RUSES"), as a lower-case word's break starts lower case.
fn caps_break(acc: &str, next: &str) -> bool {
    let before: String = acc.trim_end().trim_end_matches(['-', '\u{2010}', '\u{00AD}']).chars().rev().take_while(|c| c.is_alphabetic()).collect();
    let word: String = next.split_whitespace().next().unwrap_or("").chars().take_while(|c| c.is_alphabetic()).collect();
    !before.is_empty() && before.chars().all(char::is_uppercase) && word.chars().count() >= 2 && word.chars().all(char::is_uppercase)
}

/// Ends in a hyphen after a letter: maybe a word broken over the line.
fn hyphen_end(text: &str) -> bool {
    let mut it = text.trim_end().chars().rev();
    matches!(it.next(), Some('-' | '\u{2010}' | '\u{00AD}')) && it.next().is_some_and(|c| c.is_alphabetic())
}

/// The last `n` characters (about) of inline text, for looking at how it ends.
pub(crate) fn tail(inline: &[Span], n: usize) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let mut have = 0;
    for s in inline.iter().rev() {
        parts.push(&s.text);
        have += s.text.len();
        if have >= n * 4 {
            break;
        }
    }
    let joined: String = parts.into_iter().rev().collect();
    let skip = joined.chars().count().saturating_sub(n);
    joined.chars().skip(skip).collect()
}

/// Merge adjacent spans set alike.
fn tidy(inline: Inline) -> Inline {
    let mut out: Inline = Vec::with_capacity(inline.len());
    for s in inline {
        if s.text.is_empty() {
            continue;
        }
        match out.last_mut() {
            Some(l) if l.same_style(&s) => l.text.push_str(&s.text),
            _ => out.push(s),
        }
    }
    out
}

/// A line's words into `vocab`: lower case, punctuation trimmed, a compound and its parts; not a
/// word broken at the line's end.
pub(crate) fn add_words(vocab: &mut HashSet<String>, line: &str) {
    let words: Vec<&str> = line.split_whitespace().collect();
    for (k, w) in words.iter().enumerate() {
        let t = w.trim_matches(|c: char| !c.is_alphanumeric() && c != '-').to_lowercase();
        if t.is_empty() || (k + 1 == words.len() && t.ends_with('-')) {
            continue;
        }
        if t.contains('-') {
            for p in t.split('-') {
                if !p.is_empty() {
                    vocab.insert(p.to_string());
                }
            }
        }
        vocab.insert(t);
    }
}

/// Append `next` to `acc` as the following line: a space, nothing between CJK characters, or
/// a broken word joined (keeping its hyphen when the document writes the word with one).
/// Whether a hyphen at a line's end, after `left` (the word's letters before it) and before
/// `token` (what follows, to a space, lower-cased), is the word's own ("cross-reference",
/// "sequence-aligned") rather than a break ("parame-ter"): the document spells it so, or the second
/// half makes compounds.
fn compound_hyphen(left: &str, token: &str, vocab: &HashSet<String>) -> bool {
    compound_hyphen_in(left, token, |w| vocab.contains(w))
}

/// [`compound_hyphen`] against words `has` knows (a vocabulary and the page's own).
pub(crate) fn compound_hyphen_in(left: &str, token: &str, has: impl Fn(&str) -> bool) -> bool {
    let right: String = token.chars().take_while(|c| c.is_alphabetic()).collect();
    let l = left.to_lowercase();
    // A second half that makes compounds ("sequence-aligned", "head-wise"), after a word.
    const TAILS: [&str; 24] = ["aligned", "based", "wise", "like", "level", "free", "specific", "dependent", "independent", "oriented", "driven", "aware", "scale", "grained", "sized", "shaped", "related", "defined", "agnostic", "efficient", "intensive", "friendly", "only", "style"];
    let compound = token.contains('-') && right.len() < token.len() || l.chars().count() >= 3 && has(&l) && TAILS.contains(&right.as_str());
    !has(&format!("{l}{right}")) && (has(&format!("{l}-{right}")) || has(&format!("{l}-{token}")) || compound)
}

/// A table cell's words broken at a line's end (`tables::BREAK` after the hyphen) joined as a
/// paragraph's are: the hyphen kept where it's the word's own.
fn unbreak(cell: String, vocab: &HashSet<String>) -> String {
    if !cell.contains(crate::tables::BREAK) {
        return cell;
    }
    let mut out = String::with_capacity(cell.len());
    let mut parts = cell.split(crate::tables::BREAK).peekable();
    while let Some(p) = parts.next() {
        out.push_str(p);
        let Some(next) = parts.peek() else { break };
        let left: String = out.trim_end_matches('-').chars().rev().take_while(|c| c.is_alphabetic()).collect::<Vec<_>>().into_iter().rev().collect();
        let token: String = next.split_whitespace().next().unwrap_or("").trim_end_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
        if !compound_hyphen(&left, &token, vocab) {
            out.pop();
        }
    }
    out
}

pub(crate) fn join(acc: &mut Inline, next: Inline, vocab: &HashSet<String>) {
    let next_text: String = next.iter().map(|s| s.text.as_str()).collect();
    // Only the end of what's there matters (a paragraph can be long: no copy of all of it).
    let acc_text = tail(acc, 80);
    if acc_text.is_empty() {
        acc.extend(next);
        return;
    }
    let caps = caps_break(&acc_text, &next_text);
    if hyphen_end(&acc_text) && (starts_lower(&next_text) || caps) {
        let trimmed = acc_text.trim_end();
        let hy = trimmed.chars().last().unwrap();
        let left: String = trimmed[..trimmed.len() - hy.len_utf8()].chars().rev().take_while(|c| c.is_alphabetic()).collect::<Vec<_>>().into_iter().rev().collect();
        // The rest of the word after the break: up to a space, so "English-" "to-German" reads as
        // the compound it is.
        let token: String = next_text.split_whitespace().next().unwrap_or("").trim_end_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
        // Code isn't hyphenated: its hyphen at a line's end is its own (`--with-` `systemd`).
        let code = acc.last().is_some_and(|s| s.code);
        // In capitals, with no case to tell, a word of the document's before it and none joined is a
        // name's own hyphen ("NULL-MD5", "TIMELINE-LSN", "WET-SETTING"; not "IN-TERNAL", "CHO-RUSES").
        let named = || {
            let (l, r) = (left.to_lowercase(), token.chars().take_while(|c| c.is_alphabetic()).collect::<String>());
            vocab.contains(&l) && !vocab.contains(&format!("{l}{r}"))
        };
        let keep = code || hy != '\u{00AD}' && (compound_hyphen(&left, &token, vocab) || caps && named());
        // Drop trailing whitespace and, unless kept, the hyphen.
        while let Some(last) = acc.last_mut() {
            let t = last.text.trim_end().to_string();
            if t.is_empty() {
                acc.pop();
                continue;
            }
            last.text = t;
            if !keep {
                last.text.pop();
            }
            break;
        }
        let mut next = next;
        if let Some(f) = next.first_mut() {
            f.text = f.text.trim_start().to_string();
        }
        acc.extend(next);
        return;
    }
    let a = acc_text.trim_end().chars().last();
    let b = next_text.trim_start().chars().next();
    if !(a.is_some_and(is_cjk) && b.is_some_and(is_cjk)) {
        let style = acc.last().cloned().unwrap_or_default();
        acc.push(Span { text: " ".into(), note: None, sup: false, ..style });
    }
    acc.extend(next);
}

/// A list marker at the start of `text`: (numbered, its number, characters it takes with the
/// space after it). Letters and roman numerals stay in the text of a bullet item.
fn marker(text: &str) -> Option<(bool, Option<u32>, usize)> {
    let t = text;
    let first = t.chars().next()?;
    const BULLETS: &str = "•◦▪‣●○■□–-*·►▸▪✓\u{F0B7}\u{F0A7}\u{F076}\u{F0D8}\u{F0FC}\u{F0A8}\u{2043}";
    if BULLETS.contains(first) {
        let rest = &t[first.len_utf8()..];
        if rest.starts_with(' ') && rest.trim_start().chars().next().is_some_and(|c| !c.is_ascii_digit() || first != '-') {
            return Some((false, None, 1 + rest.len() - rest.trim_start().len()));
        }
        return None;
    }
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    if (1..=3).contains(&digits.len()) {
        let rest = &t[digits.len()..];
        if (rest.starts_with(". ") || rest.starts_with(") ")) && rest.len() > 2 && !rest[2..].starts_with(|c: char| c.is_ascii_digit()) {
            return Some((true, digits.parse().ok(), digits.len() + 2));
        }
    }
    None
}

/// `n` characters off the front of `inline`, and the spaces after them.
fn strip_front(inline: &mut Inline, n: usize) {
    let mut left = n;
    while left > 0 && !inline.is_empty() {
        let k = inline[0].text.chars().count();
        if k <= left {
            inline.remove(0);
            left -= k;
        } else {
            let cut: usize = inline[0].text.char_indices().nth(left).map(|(i, _)| i).unwrap_or(inline[0].text.len());
            inline[0].text.drain(..cut);
            left = 0;
        }
    }
    if let Some(f) = inline.first_mut() {
        f.text = f.text.trim_start().to_string();
    }
}

/// The characters `from..to` of `inline`, styles kept.
fn cut(inline: &[Span], from: usize, to: usize) -> Inline {
    let mut out = Vec::new();
    let mut at = 0;
    for s in inline {
        let n = s.text.chars().count();
        let (a, b) = (from.max(at), to.min(at + n));
        if a < b {
            out.push(Span { text: s.text.chars().skip(a - at).take(b - a).collect(), ..s.clone() });
        }
        at += n;
    }
    out
}

/// A table cell's text without the dot leader it ends with ("All households . . . . . ." is "All
/// households", the census's Table A-1): four dots or more to the cell's end lead the eye to the
/// next column on the page, and in a reading view or an export they were only dots, wrapped onto
/// lines of their own. A cell of dots alone, or one ending in an ellipsis, keeps them.
pub(crate) fn unleader(text: String) -> String {
    let t = text.trim_end();
    let (mut lead, mut dots) = (t.len(), 0);
    for (i, c) in t.char_indices().rev() {
        match c {
            '.' | '·' => dots += 1,
            '…' => dots += 3,
            ' ' | '\u{a0}' => {}
            _ => break,
        }
        lead = i;
    }
    if dots >= 4 && t[..lead].chars().any(char::is_alphanumeric) { t[..lead].trim_end().to_string() } else { text }
}

/// A contents entry: a title, a leader of four dots or more, and a page number ("Git Basics . . .
/// 26"). Where the leader starts and where the number starts, in characters.
fn contents_entry(text: &str) -> Option<(usize, usize)> {
    let chars: Vec<char> = text.trim_end().chars().collect();
    let mut number = chars.len();
    while number > 0 && chars[number - 1].is_alphanumeric() {
        number -= 1;
    }
    let n = &chars[number..];
    let arabic = n.len() <= 5 && n.iter().all(|c| c.is_ascii_digit());
    let roman = n.len() <= 8 && n.iter().all(|c| "ivxlcdm".contains(*c));
    if n.is_empty() || !(arabic || roman) {
        return None;
    }
    let (mut lead, mut dots) = (number, 0);
    while lead > 0 && matches!(chars[lead - 1], '.' | '·' | '…' | ' ' | '\u{a0}') {
        dots += match chars[lead - 1] {
            '…' => 3,
            ' ' | '\u{a0}' => 0,
            _ => 1,
        };
        lead -= 1;
    }
    (dots >= 4 && chars[..lead].iter().any(|c| c.is_alphabetic())).then_some((lead, number))
}

/// A superscript's text in pieces: each mark, and the spaces or commas between them, in order.
fn split_marks(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut sep = None;
    for c in text.chars() {
        let s = c.is_whitespace() || c == ',';
        match out.last_mut() {
            Some(last) if sep == Some(s) => last.push(c),
            _ => out.push(c.to_string()),
        }
        sep = Some(s);
    }
    out
}

/// GitHub's heading anchors: lower case, punctuation dropped, spaces as `-`, `-1`... for
/// repeats.
fn slugs(titles: &[String]) -> Vec<String> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    titles
        .iter()
        .map(|t| {
            let base: String = t.trim().to_lowercase().chars().filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '-' || *c == '_').map(|c| if c == ' ' { '-' } else { c }).collect();
            let n = seen.entry(base.clone()).or_insert(0);
            let s = if *n == 0 { base.clone() } else { format!("{base}-{n}") };
            *n += 1;
            s
        })
        .collect()
}

/// A heading as matched to lines: level 0 is the title.
struct H {
    level: u8,
    page: usize,
    top: Option<f32>,
    bottom: Option<f32>,
    title: String,
    folded: String,
}

/// Internal before `Block`: list items keep their position for nesting.
enum Pre {
    Block(Block, Src),
    List(Vec<ListItem>),
}

/// A list item before nesting: its marker's x, its size, numbered, its number, its text, where.
type ListItem = (f32, f32, bool, Option<u32>, Inline, Src);

/// Each caption's figure region on its page: from the running text above the caption (a paragraph
/// of more than eight words, or another caption, across it) or the page's top down to the caption,
/// as wide as the caption and the figures between. None for a caption with no figure there.
fn figure_regions(out: &[Pre]) -> Vec<(usize, Rect)> {
    let mut regions = Vec::new();
    for p in out {
        let Pre::Block(Block::Caption(_), src) = p else { continue };
        let Some(page) = src.lines.first().map(|l| l.page) else { continue };
        let cap = src.lines.iter().filter(|l| l.page == page).fold(Rect::EMPTY, |r, l| r.union(&l.rect));
        let across = |r: &Rect, x0: f32, x1: f32| r.x1.min(x1) > r.x0.max(x0);
        let top = out
            .iter()
            .filter_map(|q| match q {
                Pre::Block(Block::Para(t), s) if crate::model::plain(t).split_whitespace().count() > 8 => Some(s),
                Pre::Block(Block::Caption(_), s) if !std::ptr::eq(s, src) => Some(s),
                _ => None,
            })
            .flat_map(|s| s.lines.iter())
            .filter(|l| l.page == page && l.rect.y1 <= cap.y0 + 0.5 && across(&l.rect, cap.x0, cap.x1))
            .map(|l| l.rect.y1)
            .fold(0.0, f32::max);
        let figs = out
            .iter()
            .filter_map(|q| match q {
                Pre::Block(Block::Figure { .. }, s) => s.region,
                _ => None,
            })
            .filter(|(pg, f)| *pg == page && f.y0 >= top - 0.5 && f.y1 <= cap.y0 + 1.0 && across(f, cap.x0, cap.x1))
            .fold(Rect::EMPTY, |r, (_, f)| r.union(&f));
        if figs.width() > 0.0 {
            regions.push((page, Rect::new(figs.x0.min(cap.x0), top, figs.x1.max(cap.x1), cap.y0)));
        }
    }
    regions
}

/// The footnote mark a line starts with, and how many characters it takes.
fn note_mark(line: &Line) -> Option<(String, usize)> {
    let first = line.spans.first()?;
    if first.sup && !first.text.trim().is_empty() && first.text.trim().chars().count() <= 3 {
        return Some((first.text.trim().to_string(), first.text.chars().count()));
    }
    let t = &line.text;
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    if (1..=3).contains(&digits.len()) && t[digits.len()..].starts_with(' ') {
        return Some((digits.clone(), digits.len()));
    }
    let syms: String = t.chars().take_while(|c| "*∗†‡§¶".contains(*c)).collect();
    if !syms.is_empty() && syms.chars().count() <= 3 {
        return Some((syms.clone(), syms.chars().count()));
    }
    None
}

/// A caption's start: "Figure 2: …", "Table 1 – …", "Figure 1. Local …", "TABLE 3.1 White-space …" (a
/// capitalised word after the number), or the label alone; not a sentence ("Figure 3 shows …").
pub(crate) fn caption(text: &str) -> bool {
    let t = text.trim_start();
    let lead = ["Figure", "Fig.", "Table", "Listing", "Algorithm", "Chart", "Exhibit", "FIGURE", "TABLE"];
    lead.iter().any(|w| {
        t.strip_prefix(w).is_some_and(|rest| {
            let rest = rest.trim_start();
            let num: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-').collect();
            let after = &rest[num.len()..];
            let spaced = after.starts_with(char::is_whitespace) && (num.ends_with('.') || after.trim_start().starts_with(char::is_uppercase));
            num.chars().any(|c| c.is_ascii_digit()) && (after.trim_start().starts_with([':', '.', '–', '-', '—']) || spaced) || after.is_empty() && !num.is_empty()
        })
    })
}

/// 3 pt spatial cell coordinate for exact `|a - b| <= 3.0` neighbourhood queries.
fn cell_coord(v: f32) -> Option<i64> {
    (v.is_finite() && v.abs() <= 1e15).then(|| (v as f64 / 3.0).floor() as i64)
}

/// Whether sorted finite slice `sorted` contains any value within `tol` of `target` (IEEE-754 exact).
fn has_near(sorted: &[f32], target: f32, tol: f32, ops: &Cell<usize>) -> bool {
    if sorted.is_empty() || !target.is_finite() || !tol.is_finite() || tol < 0.0 {
        return false;
    }
    ops.set(ops.get().saturating_add(1));
    let idx = sorted.partition_point(|&v| v < target);
    (idx < sorted.len() && (sorted[idx] - target).abs() <= tol) || (idx > 0 && (sorted[idx - 1] - target).abs() <= tol)
}

/// Top two distinct-page extremes `(page, value)` tracked for O(1) "other page" queries.
type Top2 = (Option<(usize, f32)>, Option<(usize, f32)>);

fn update_top2_max(top: &mut Top2, page: usize, val: f32) {
    if let Some((p0, v0)) = top.0
        && p0 == page
    {
        if val > v0 {
            top.0 = Some((page, val));
        }
        return;
    }
    if let Some((p1, v1)) = top.1
        && p1 == page
    {
        if val > v1 {
            top.1 = Some((page, val));
            if top.0.is_none_or(|(_, v0)| val > v0) {
                std::mem::swap(&mut top.0, &mut top.1);
            }
        }
        return;
    }
    if top.0.is_none_or(|(_, v0)| val > v0) {
        top.1 = top.0;
        top.0 = Some((page, val));
    } else if top.1.is_none_or(|(_, v1)| val > v1) {
        top.1 = Some((page, val));
    }
}

fn update_top2_min(top: &mut Top2, page: usize, val: f32) {
    if let Some((p0, v0)) = top.0
        && p0 == page
    {
        if val < v0 {
            top.0 = Some((page, val));
        }
        return;
    }
    if let Some((p1, v1)) = top.1
        && p1 == page
    {
        if val < v1 {
            top.1 = Some((page, val));
            if top.0.is_none_or(|(_, v0)| val < v0) {
                std::mem::swap(&mut top.0, &mut top.1);
            }
        }
        return;
    }
    if top.0.is_none_or(|(_, v0)| val < v0) {
        top.1 = top.0;
        top.0 = Some((page, val));
    } else if top.1.is_none_or(|(_, v1)| val < v1) {
        top.1 = Some((page, val));
    }
}

fn other_extreme(top: Top2, page: usize) -> Option<f32> {
    match top {
        (Some((p0, v0)), _) if p0 != page => Some(v0),
        (Some(_), Some((_, v1))) => Some(v1),
        _ => None,
    }
}

/// One 3 pt vertical band `[3*g, 3*(g+1))` tracking enough per-page extremes to answer
/// `exists entry on another page with |y0 - y| <= 3.0` in O(1) time.
#[derive(Default)]
struct YBand {
    pages: (Option<usize>, Option<usize>),
    max: Top2,
    min: Top2,
}

impl YBand {
    fn insert(&mut self, page: usize, y: f32) {
        if self.pages.0.is_none() {
            self.pages.0 = Some(page);
        } else if self.pages.0 != Some(page) && self.pages.1.is_none() {
            self.pages.1 = Some(page);
        }
        update_top2_max(&mut self.max, page, y);
        update_top2_min(&mut self.min, page, y);
    }

    fn has_other_page(&self, page: usize) -> bool {
        self.pages.0.is_some_and(|p| p != page) || self.pages.1.is_some_and(|p| p != page)
    }
}

fn has_other_y_near(bands: &HashMap<i64, YBand>, page: usize, y: f32, ops: &Cell<usize>) -> bool {
    let Some(g) = cell_coord(y) else { return false };
    ops.set(ops.get().saturating_add(1));
    if bands.get(&g).is_some_and(|b| b.has_other_page(page)) {
        return true;
    }
    if bands.get(&(g - 1)).and_then(|b| other_extreme(b.max, page)).is_some_and(|y0| (y0 - y).abs() <= 3.0) {
        return true;
    }
    bands.get(&(g + 1)).and_then(|b| other_extreme(b.min, page)).is_some_and(|y0| (y0 - y).abs() <= 3.0)
}

/// Per-page summary of outer-tenth (`band > 0`) edge lines for a single `furniture_key`.
struct EdgePageSummary {
    sizes: Vec<f32>,
    band_x0: [Vec<f32>; 2],
}

/// Deduplicated spatial entry for 3 pt `(x0, y0)` place queries: `(page, size, x0, y0, band, exact)`.
type PlaceEntry = (usize, f32, f32, f32, u8, u64);

/// Indexed view of all `EdgeLine`s sharing one `furniture_key`, avoiding O(N^2) linear scans when
/// a page holds thousands of lines with the same key (e.g. isolated digit lines, T14-003).
struct FurnitureBucket {
    total_pages: usize,
    edge_pages: Vec<EdgePageSummary>,
    /// Sorted by finite `size`, holding `(size, cumulative_total, cumulative_opens)`.
    size_prefix: Vec<(f32, usize, usize)>,
    /// Top-2 distinct pages by max `size` (NaN mapped to +inf so `l.size >= 1.5 * other` is false).
    masthead_max: Top2,
    /// Spatial/y-band indices populated only when `total_pages >= 2`.
    spatial: HashMap<(i64, i64), Vec<PlaceEntry>>,
    exact_pages: HashMap<u64, HashSet<usize>>,
    exact_y: HashMap<u64, HashMap<i64, YBand>>,
    offset_y: HashMap<i64, HashMap<i64, YBand>>,
}

impl FurnitureBucket {
    fn from_entries(entries: Vec<EdgeLine>, ops: &Cell<usize>) -> Self {
        ops.set(ops.get().saturating_add(entries.len()));
        let mut all_pages: HashSet<usize> = HashSet::new();
        let mut by_edge_page: HashMap<usize, (Vec<f32>, [Vec<f32>; 2])> = HashMap::new();
        let mut size_counts: HashMap<u32, (f32, usize, usize)> = HashMap::new();
        let mut masthead_max = (None, None);
        for &(page, s, r, b, _, opens, _) in &entries {
            all_pages.insert(page);
            let ms = if s.is_nan() { f32::INFINITY } else { s };
            update_top2_max(&mut masthead_max, page, ms);
            if s.is_finite() {
                let e = size_counts.entry(s.to_bits()).or_insert((s, 0, 0));
                e.1 += 1;
                e.2 += usize::from(opens);
            }
            if b > 0 {
                let pe = by_edge_page.entry(page).or_default();
                if s.is_finite() {
                    pe.0.push(s);
                }
                if (b == 1 || b == 2) && r.x0.is_finite() {
                    pe.1[(b - 1) as usize].push(r.x0);
                }
            }
        }
        let total_pages = all_pages.len();
        let mut edge_pages: Vec<EdgePageSummary> = by_edge_page
            .into_values()
            .map(|(mut sizes, mut band_x0)| {
                sizes.sort_by(f32::total_cmp);
                sizes.dedup_by(|a, b| a.to_bits() == b.to_bits());
                for xs in &mut band_x0 {
                    xs.sort_by(f32::total_cmp);
                    xs.dedup_by(|a, b| a.to_bits() == b.to_bits());
                }
                EdgePageSummary { sizes, band_x0 }
            })
            .collect();
        // Deterministic iteration order.
        edge_pages.sort_by_key(|p| (p.sizes.first().map_or(0, |s| s.to_bits()), p.sizes.len()));

        let mut size_prefix: Vec<(f32, usize, usize)> = size_counts.into_values().collect();
        size_prefix.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut cum_tot, mut cum_open) = (0usize, 0usize);
        for item in &mut size_prefix {
            cum_tot += item.1;
            cum_open += item.2;
            item.1 = cum_tot;
            item.2 = cum_open;
        }

        let mut spatial: HashMap<(i64, i64), Vec<PlaceEntry>> = HashMap::new();
        let mut exact_pages: HashMap<u64, HashSet<usize>> = HashMap::new();
        let mut exact_y: HashMap<u64, HashMap<i64, YBand>> = HashMap::new();
        let mut offset_y: HashMap<i64, HashMap<i64, YBand>> = HashMap::new();
        if total_pages >= 2 {
            let mut seen_place: HashSet<(usize, u32, u32, u32, u8, u64)> = HashSet::new();
            for (page, s, r, b, ex, _, offsets) in entries {
                exact_pages.entry(ex).or_default().insert(page);
                if let Some(gy) = cell_coord(r.y0) {
                    exact_y.entry(ex).or_default().entry(gy).or_default().insert(page, r.y0);
                    for o in offsets {
                        offset_y.entry(o).or_default().entry(gy).or_default().insert(page, r.y0);
                    }
                    if let Some(gx) = cell_coord(r.x0)
                        && seen_place.insert((page, s.to_bits(), r.x0.to_bits(), r.y0.to_bits(), b, ex))
                    {
                        spatial.entry((gx, gy)).or_default().push((page, s, r.x0, r.y0, b, ex));
                    }
                }
            }
        }
        Self { total_pages, edge_pages, size_prefix, masthead_max, spatial, exact_pages, exact_y, offset_y }
    }

    /// Equivalent to `copies(l, h, false) >= need`.
    fn copies_edge_at_least(&self, l: &Line, h: f32, need: usize, ops: &Cell<usize>) -> bool {
        ops.set(ops.get().saturating_add(1));
        if self.edge_pages.len() < need {
            return false;
        }
        let lb = band(&l.bbox, h);
        let mut hits = 0usize;
        for p in &self.edge_pages {
            if has_near(&p.sizes, l.size, 0.15 * l.size, ops)
                || ((lb == 1 || lb == 2) && has_near(&p.band_x0[(lb - 1) as usize], l.bbox.x0, 0.5 * l.size, ops))
            {
                hits += 1;
                if hits >= need {
                    return true;
                }
            }
        }
        false
    }

    /// Equivalent to `copies(l, h, true) >= most`.
    fn copies_place_at_least(&self, l: &Line, h: f32, most: usize, ops: &Cell<usize>) -> bool {
        ops.set(ops.get().saturating_add(1));
        if self.total_pages < most {
            return false;
        }
        let (Some(gx), Some(gy)) = (cell_coord(l.bbox.x0), cell_coord(l.bbox.y0)) else { return false };
        let lb = band(&l.bbox, h);
        let ex = exact(&l.text);
        let is_pn = page_number(&l.text);
        let mut matched: HashSet<usize> = HashSet::new();
        for dx in -1..=1 {
            for dy in -1..=1 {
                let Some(cell) = self.spatial.get(&(gx + dx, gy + dy)) else { continue };
                for &(page, s, x0, y0, b, t) in cell {
                    ops.set(ops.get().saturating_add(1));
                    if matched.contains(&page) {
                        continue;
                    }
                    let sized = (s - l.size).abs() <= 0.15 * l.size || (b == lb && (x0 - l.bbox.x0).abs() <= 0.5 * l.size);
                    if sized && (t == ex || is_pn) && (x0 - l.bbox.x0).abs() <= 3.0 && (y0 - l.bbox.y0).abs() <= 3.0 {
                        matched.insert(page);
                        if matched.len() >= most {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    /// Equivalent to distinct pages within 3 pt of `l.bbox` being `< most_pages`.
    fn article_places_under(&self, l: &Line, most_pages: usize, ops: &Cell<usize>) -> bool {
        ops.set(ops.get().saturating_add(1));
        if self.total_pages < most_pages {
            return true;
        }
        let (Some(gx), Some(gy)) = (cell_coord(l.bbox.x0), cell_coord(l.bbox.y0)) else { return 0 < most_pages };
        let mut matched: HashSet<usize> = HashSet::new();
        for dx in -1..=1 {
            for dy in -1..=1 {
                let Some(cell) = self.spatial.get(&(gx + dx, gy + dy)) else { continue };
                for &(page, _, x0, y0, _, _) in cell {
                    ops.set(ops.get().saturating_add(1));
                    if matched.contains(&page) {
                        continue;
                    }
                    if (x0 - l.bbox.x0).abs() <= 3.0 && (y0 - l.bbox.y0).abs() <= 3.0 {
                        matched.insert(page);
                        if matched.len() >= most_pages {
                            return false;
                        }
                    }
                }
            }
        }
        true
    }

    /// Equivalent to `masthead(l, page)`.
    fn masthead(&self, l: &Line, page: usize, ops: &Cell<usize>) -> bool {
        ops.set(ops.get().saturating_add(1));
        other_extreme(self.masthead_max, page).is_some_and(|s| l.size >= 1.5 * s)
    }

    /// Equivalent to `title_line(l)`.
    fn title_line(&self, l: &Line, ops: &Cell<usize>) -> bool {
        ops.set(ops.get().saturating_add(1));
        if !l.size.is_finite() || l.size < 0.0 || self.size_prefix.is_empty() {
            return true;
        }
        let tol = 0.15 * l.size;
        let lo = self.size_prefix.partition_point(|&(s, _, _)| s < l.size && (s - l.size).abs() > tol);
        let hi = self.size_prefix.partition_point(|&(s, _, _)| s <= l.size || (s - l.size).abs() <= tol);
        let (tot_hi, open_hi) = if hi == 0 { (0, 0) } else { (self.size_prefix[hi - 1].1, self.size_prefix[hi - 1].2) };
        let (tot_lo, open_lo) = if lo == 0 { (0, 0) } else { (self.size_prefix[lo - 1].1, self.size_prefix[lo - 1].2) };
        (open_hi - open_lo) * 2 >= (tot_hi - tot_lo)
    }

    /// Equivalent to `everywhere || exact_y_match || offset_y_match` in `copied(l, page)`.
    fn copied_match(&self, l: &Line, page: usize, most_pages: usize, offsets: &[i64], ops: &Cell<usize>) -> bool {
        ops.set(ops.get().saturating_add(1));
        if self.total_pages < 2 {
            return false;
        }
        let ex = exact(&l.text);
        let other_exact = self.exact_pages.get(&ex).map_or(0, |ps| ps.len() - usize::from(ps.contains(&page)));
        if other_exact + 1 >= most_pages.max(3) {
            return true;
        }
        if self.exact_y.get(&ex).is_some_and(|bands| has_other_y_near(bands, page, l.bbox.y0, ops)) {
            return true;
        }
        offsets.iter().any(|o| self.offset_y.get(o).is_some_and(|bands| has_other_y_near(bands, page, l.bbox.y0, ops)))
    }
}

/// Deduplicated spatial point for shape queries: `(page, x0, y0)`.
type ShapePoint = (usize, f32, f32);

/// Indexed view of `shapes[shape]` for `here * 4 >= seen.len()` in `copied(l, page)`.
struct ShapesBucket {
    total_pages: usize,
    spatial: HashMap<(i64, i64), Vec<ShapePoint>>,
}

impl ShapesBucket {
    fn from_entries(entries: Vec<(usize, Rect)>, seen_len: usize, ops: &Cell<usize>) -> Self {
        ops.set(ops.get().saturating_add(entries.len()));
        let total_pages = entries.iter().map(|&(p, _)| p).collect::<HashSet<usize>>().len();
        let mut spatial: HashMap<(i64, i64), Vec<ShapePoint>> = HashMap::new();
        if total_pages * 4 >= seen_len {
            let mut seen_pts: HashSet<(usize, u32, u32)> = HashSet::new();
            for (page, r) in entries {
                if let (Some(gx), Some(gy)) = (cell_coord(r.x0), cell_coord(r.y0))
                    && seen_pts.insert((page, r.x0.to_bits(), r.y0.to_bits()))
                {
                    spatial.entry((gx, gy)).or_default().push((page, r.x0, r.y0));
                }
            }
        }
        Self { total_pages, spatial }
    }

    fn here_at_least_quarter(&self, l: &Line, seen_len: usize, ops: &Cell<usize>) -> bool {
        ops.set(ops.get().saturating_add(1));
        if self.total_pages * 4 < seen_len {
            return false;
        }
        let (Some(gx), Some(gy)) = (cell_coord(l.bbox.x0), cell_coord(l.bbox.y0)) else { return seen_len == 0 };
        let mut matched: HashSet<usize> = HashSet::new();
        for dx in -1..=1 {
            for dy in -1..=1 {
                let Some(cell) = self.spatial.get(&(gx + dx, gy + dy)) else { continue };
                for &(page, x0, y0) in cell {
                    ops.set(ops.get().saturating_add(1));
                    if matched.contains(&page) {
                        continue;
                    }
                    if (x0 - l.bbox.x0).abs() <= 3.0 && (y0 - l.bbox.y0).abs() <= 3.0 {
                        matched.insert(page);
                        if matched.len() * 4 >= seen_len {
                            return true;
                        }
                    }
                }
            }
        }
        matched.len() * 4 >= seen_len
    }
}

/// The blocks of `drafts` (pages in order). The document's measures are the drafts' own, with
/// those of `context` (a sample of the document, the window's neighbours) for the rest; `anchors`:
/// links to pages become links to the headings there (Markdown's), else they stay links to pages.
pub(crate) fn build(mut drafts: Vec<PageDraft>, tagged: bool, opts: &Options, context: &[&Measures], anchors: bool, cancel: &CancelToken) -> reader_core::Result<Built> {
    if cancel.is_cancelled() {
        return Err(Error::cancelled());
    }
    let scan_ops = Cell::new(0usize);
    let mut counts = Counts::default();
    let sample = context.first().copied();
    // Pages read turned upright: their sources go back on the page as it's shown, at the end.
    let turns: HashMap<usize, crate::page::Turn> = drafts.iter().filter(|d| d.turn.on()).map(|d| (d.page, d.turn)).collect();
    // Body size, vocabulary, running heads and feet: the pages' own, and the context's.
    let mut own = Measures::default();
    for d in &drafts {
        if sample.is_none_or(|s| !s.pages.contains(&d.page)) {
            own.measure(d, false);
        }
    }
    let Measures { pages: mut seen, sizes: mut by_size, mut vocab, mut furniture, mut figures, labels: mut label_numbers, mut shapes, .. } = own;
    for s in context {
        for (k, n) in &s.sizes {
            *by_size.entry(*k).or_default() += n;
        }
        vocab.extend(s.vocab.iter().cloned());
        for (k, ps) in &s.furniture {
            furniture.entry(k.clone()).or_default().extend(ps.iter().cloned());
        }
        seen.extend(&s.pages);
        figures.extend(&s.figures);
        for (w, ns) in &s.labels {
            label_numbers.entry(w.clone()).or_default().extend(ns.iter().cloned());
        }
        for (k, v) in &s.shapes {
            shapes.entry(k.clone()).or_default().extend(v);
        }
    }
    // The document's labels: a word on lines of its own with two numbers or more ("Article",
    // "Art", "المادة", "Figure"), its articles' headings and its figures'. Two: a reading window
    // sees the sample's pages and its neighbours (the census's "Figure 1." and "Figure 2.").
    let labels: HashSet<String> = label_numbers.into_iter().filter(|(_, ns)| ns.len() >= 2).map(|(w, _)| w).collect();
    let body = by_size.iter().max_by_key(|(s, n)| (**n, -**s)).map(|(s, _)| *s as f32 / 2.0).unwrap_or(10.0);
    // Running heads and feet: a line in a page's outer tenths on three pages (both of two) at its
    // size, or further in (a fifth) word for word (a page number its digits aside) at its place on
    // most pages (a statement's account block, "1 of 5"), or a watermark across the page there. Copies are set alike, or another size at its
    // place (PLOS ONE's name larger over the paper): a title set larger elsewhere is kept (a
    // section's label on its first page, Full Circle's "NEWS"; the census's cover title, its feet
    // below). A small or thin figure at its place on most pages (a logo, a band every slide repeats)
    // is furniture too; a chart the size of a paragraph isn't.
    let seen_len = seen.len();
    let furniture: HashMap<String, FurnitureBucket> = furniture.into_iter().map(|(k, v)| (k, FurnitureBucket::from_entries(v, &scan_ops))).collect();
    let shapes: HashMap<String, ShapesBucket> = shapes.into_iter().map(|(k, v)| (k, ShapesBucket::from_entries(v, seen_len, &scan_ops))).collect();
    let edge = |l: &Line, h: f32| l.bbox.y0 < 0.1 * h || l.bbox.y1 > 0.9 * h;
    let need = if seen_len == 2 { 2 } else { 3 };
    let most_pages = seen_len.div_ceil(2).max(need);
    // An article's label at a page's top or foot ("Art 28" over the Grundgesetz's footer), its word
    // one of the document's labels and its number its own, is the article's heading: unless it
    // stands at one place on most pages, as a running head naming the article would. Several
    // articles that happen to end a full page share its last line's place (Art 123, 131, 139, 144).
    let article = |l: &Line, bucket: Option<&FurnitureBucket>| {
        label(&l.text).is_some_and(|(w, _)| labels.contains(&w)) && bucket.is_none_or(|b| b.article_places_under(l, most_pages, &scan_ops))
    };
    // And copied, not only alike with its numbers folded away: the same text at its height on
    // another page (not an article's date under its title, another article's on a later page), or
    // its number moving with the pages at its height (a page number; not dates a day a page apart
    // under articles' titles), or at its place on a quarter of the pages
    // (a section's number over each: "SECTION 3.1"). Not a figure's source note on a few ("Source
    // data: Table 1"), a calendar's dates (Full Circle's "05/07/2026").
    let copied = |l: &Line, page: usize, bucket: Option<&FurnitureBucket>| {
        // A front matter's page number at its start or end ("iii", "iv"): the body's are arabic.
        let words: Vec<&str> = l.text.split_whitespace().collect();
        let front = words.len() > 1 && [words[0], words[words.len() - 1]].iter().any(|w| w.len() <= 5 && w.chars().all(|c| "ivxlc".contains(c)));
        if front {
            return true;
        }
        let offsets = page_offsets(&l.text, page);
        if bucket.is_some_and(|b| b.copied_match(l, page, most_pages, &offsets, &scan_ops)) {
            return true;
        }
        shapes.get(&shape(&l.text)).is_some_and(|s| s.here_at_least_quarter(l, seen_len, &scan_ops))
    };
    // A line half again larger than every copy of it is a masthead over the first page (PLOS ONE's
    // name over the paper, its running heads small over the rest): the document's.
    let masthead = |l: &Line, page: usize, bucket: Option<&FurnitureBucket>| bucket.is_some_and(|b| b.masthead(l, page, &scan_ops));
    let repeated = |l: &Line, h: f32, page: usize| {
        let key = furniture_key(&l.text);
        let bucket = furniture.get(&key);
        bucket.is_some_and(|b| b.copies_edge_at_least(l, h, need, &scan_ops)) && !article(l, bucket) && !masthead(l, page, bucket) && copied(l, page, bucket)
    };
    let title_line = |l: &Line| furniture.get(&furniture_key(&l.text)).is_none_or(|b| b.title_line(l, &scan_ops));
    // Further in, on most pages: a heading or a code line at one place on many pages of a manual
    // (PostgreSQL's "Synopsis") is the text, a statement's account block on all of them isn't.
    let most = most_pages;
    let repeated_figure = |r: &Rect| {
        let here = |o: &Rect| (o.x0 - r.x0).abs() <= 2.0 && (o.y0 - r.y0).abs() <= 2.0 && (o.x1 - r.x1).abs() <= 2.0 && (o.y1 - r.y1).abs() <= 2.0;
        figures.iter().filter(|(_, o)| here(o)).map(|e| e.0).collect::<HashSet<usize>>().len() >= most
    };
    let is_furniture = |l: &Line, h: f32, page: usize| {
        (edge(l, h) && (page_number(&l.text) || repeated(l, h, page)))
            || ((l.bbox.y0 < 0.2 * h || l.bbox.y1 > 0.8 * h || across(l))
                && furniture.get(&furniture_key(&l.text)).is_some_and(|b| b.copies_place_at_least(l, h, most, &scan_ops)))
    };

    // Headings.
    let mut hs: Vec<H> = Vec::new();
    let mut source = None;
    if tagged {
        source = Some(HeadingSource::Tagged);
        for d in &drafts {
            for (level, bbox, title) in &d.tagged {
                hs.push(H { level: (*level).clamp(1, 6), page: d.page, top: bbox.map(|b| b.y0), bottom: bbox.map(|b| b.y1), folded: fold(title), title: title.clone() });
            }
        }
    } else {
        let mut lines: Vec<HeadingLines> = drafts.iter_mut().filter_map(|d| d.heading_lines.take()).collect();
        // A window of pages: the sample's pages around it decide sizes and levels as the whole
        // document's would.
        if let Some(s) = sample
            && !lines.is_empty()
        {
            let window: HashSet<usize> = lines.iter().map(|h| h.page()).collect();
            lines.extend(s.heading_lines.iter().filter(|h| !window.contains(&h.page())).cloned());
            lines.sort_by_key(|h| h.page());
        }
        if !lines.is_empty() {
            let (flat, title) = text_headings(&lines);
            source = Some(if flat.is_empty() { HeadingSource::None } else { HeadingSource::Text });
            let shift = title.is_some() as u8;
            if let Some(t) = title {
                hs.push(H { level: 0, page: t.page, top: Some(t.top), bottom: Some(t.bottom), folded: fold(&t.title), title: t.title });
            }
            for h in flat {
                hs.push(H { level: (h.level + shift).min(6), page: h.page, top: Some(h.top), bottom: Some(h.bottom), folded: fold(&h.title), title: h.title });
            }
        }
    }
    // No title from the headings (numbered headings start after a title page): the first
    // page's largest line, set well above the body in its top half.
    if source == Some(HeadingSource::Text) && !hs.iter().any(|h| h.level == 0)
        && let Some(d) = drafts.first().filter(|d| d.page == 0)
    {
        let lines: Vec<&Line> = d.items.iter().filter_map(|it| if let Item::Lines(l) = it { Some(l) } else { None }).flatten().collect();
        if let Some(top) = lines.iter().filter(|l| l.bbox.y1 < 0.5 * d.size.h && l.text.split_whitespace().count() <= 20 && l.text.chars().any(char::is_alphabetic)).min_by(|a, b| b.size.total_cmp(&a.size).then(a.bbox.y0.total_cmp(&b.bbox.y0)))
            && top.size >= 1.3 * body
            && !hs.iter().any(|h| h.page == 0 && h.folded.contains(&fold(&top.text)))
        {
            // With the lines of the same size just under it.
            let mut bottom = top.bbox.y1;
            let mut title = top.text.clone();
            for l in lines.iter().filter(|l| l.bbox.y0 > top.bbox.y0 && (l.size - top.size).abs() < 0.5) {
                if l.bbox.y0 - bottom < 0.8 * top.size {
                    bottom = l.bbox.y1;
                    title = format!("{title} {}", l.text);
                }
            }
            for h in &mut hs {
                h.level = (h.level + 1).min(6);
            }
            hs.insert(0, H { level: 0, page: 0, top: Some(top.bbox.y0), bottom: Some(bottom), folded: fold(&title), title });
        }
    }
    let slugs = slugs(&hs.iter().map(|h| h.title.clone()).collect::<Vec<_>>());
    let mut by_page: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, h) in hs.iter().enumerate() {
        by_page.entry(h.page).or_default().push(i);
    }
    let heading_of = |page: usize, l: &Line| -> Option<usize> {
        let f = fold(&l.text);
        if f.chars().count() < 2 {
            return None;
        }
        // A drop cap read into the line's first word (the PDF Reference's appendices: "BOperators
        // in Type 4", "EPDF Name Registry"): the line without it.
        let mut cs = l.text.trim_start().chars();
        let capped = match (cs.next(), cs.clone().next()) {
            (Some(a), Some(b)) if a.is_uppercase() && b.is_uppercase() => Some(fold(cs.as_str())),
            _ => None,
        };
        by_page.get(&page)?.iter().copied().find(|&i| {
            let h = &hs[i];
            let near = match (h.top, h.bottom) {
                (Some(t), Some(b)) => l.bbox.y1.min(b + 2.0) - l.bbox.y0.max(t - 2.0) > 0.0,
                (Some(t), None) => l.bbox.y1 >= t - 2.0 && l.bbox.y0 <= t + 3.0 * l.size,
                _ => l.size >= body * 0.95,
            };
            near && (whole_words(&h.title, &h.folded, &f) || capped.as_ref().is_some_and(|c| c.chars().count() >= 2 && whole_words(&h.title, &h.folded, c)))
        })
    };
    // Where an internal link goes: a heading at (or just below) its destination.
    let resolve = |link: &Option<Link>| -> Option<Link> {
        match link {
            Some(Link::Page(p, top)) if anchors => {
                let on = by_page.get(p)?;
                let i = match top {
                    Some(t) => on.iter().copied().filter(|&i| hs[i].top.is_none_or(|ht| ht >= t - 40.0 && ht <= t + 80.0)).min_by(|&a, &b| hs[a].top.unwrap_or(0.0).total_cmp(&hs[b].top.unwrap_or(0.0)))?,
                    None => on[0],
                };
                Some(Link::Uri(format!("#{}", slugs[i])))
            }
            other => other.clone(),
        }
    };

    let mut out: Vec<Pre> = Vec::new();
    let mut left_out: Vec<Source> = Vec::new();
    let mut notes = 0u32;
    // Lines of a page's foot row printed once, set after its body (`foot_row`): where they are.
    let mut feet: Vec<(usize, Rect)> = Vec::new();
    for mut d in drafts {
        let (h, page) = (d.size.h, d.page);
        left_out.extend(d.left.iter().map(|r| Source { page, rect: Rect::EMPTY, chars: r.clone() }));
        // Each page's start (the writers mark it, or break the page, as asked).
        // A page with a form to fill in (five fields or more): read it as the page.
        out.push(Pre::Block(Block::Page { page, empty: d.chars == 0, reflows: d.fields < 5 }, Src::default()));
        // Runs of lines between headings, each item's lines in order.
        enum Run {
            Lines(Vec<Line>),
            Heading(usize, Src),
            Float(Block, Src),
        }
        let mut runs: Vec<Run> = Vec::new();
        let mut foot_row: Vec<Line> = Vec::new();
        // A running head's other parts, on its row and set alike: a section's name beside the
        // "SECTION 3.1" every page repeats, when the section is too short to repeat it.
        // Only on the page's outermost row, top or bottom (page numbers aside), where a running
        // head is: not beside a line of code that happens to repeat near an edge.
        let all: Vec<&Line> = d.items.iter().filter_map(|it| if let Item::Lines(ls) = it { Some(ls) } else { None }).flatten().collect();
        let top = all.iter().filter(|l| !page_number(&l.text)).map(|l| l.bbox.y0).fold(f32::MAX, f32::min);
        let bottom = all.iter().filter(|l| !page_number(&l.text)).map(|l| l.bbox.y1).fold(f32::MIN, f32::max);
        let outermost = |r: &Rect| r.y0 <= top + 0.5 * r.height() || r.y1 >= bottom - 0.5 * r.height();
        // Keep at most two distinct rects per `(y0, y1, size, is_page_number)`: `beside_head`
        // uses only `*r != l.bbox` plus vertical overlap and size, so two distinct rects suffice
        // even on a synthetic page with thousands of lines on its outermost row.
        let mut head_seen: HashMap<(u32, u32, u32, bool), (usize, Rect)> = HashMap::new();
        let mut heads: Vec<(Rect, f32, bool)> = Vec::new();
        for l in &all {
            if edge(l, h) && outermost(&l.bbox) {
                let pn = page_number(&l.text);
                if pn || repeated(l, h, d.page) {
                    let key = (l.bbox.y0.to_bits(), l.bbox.y1.to_bits(), l.size.to_bits(), pn);
                    match head_seen.get_mut(&key) {
                        None => {
                            head_seen.insert(key, (1, l.bbox));
                            heads.push((l.bbox, l.size, pn));
                        }
                        Some((n, first)) if *n < 2 && *first != l.bbox => {
                            *n += 1;
                            heads.push((l.bbox, l.size, pn));
                        }
                        _ => {}
                    }
                }
            }
        }
        // At the foot, beside a foot of words (the W-9's name and revision: its "Cat. No."), not a
        // sentence (Full Circle's disclaimer) or a line beside a page number alone (a chart's
        // source note on its row: the Treasury statement's "Source data: Table 1").
        // Beside a head of words, set near the body's size, as a running head is: not a banner's
        // title beside its category (Full Circle's "Build Your Own Wiki - Part 2" beside the
        // "HOW-TO" every how-to repeats). Beside a page number, a running head (a scan's, larger).
        let beside_head = |l: &Line| {
            let foot = l.bbox.y1 > 0.9 * h;
            edge(l, h)
                && (!foot || !terminated(&l.text))
                && heads.iter().any(|(r, s, number)| {
                    scan_ops.set(scan_ops.get().saturating_add(1));
                    *r != l.bbox && !(foot && *number) && (*number || l.size <= 1.25 * body) && l.bbox.y1.min(r.y1) - l.bbox.y0.max(r.y0) > 0.6 * l.bbox.height().min(r.height()) && (l.size - s).abs() <= 0.2 * s
                })
        };
        // A one-page document's foot, which no other page repeats: its last lines, in the page's
        // bottom 6% and far below the rest of the text (a letter's date and name).
        let text_end = all.iter().filter(|l| l.bbox.y0 <= 0.94 * h).map(|l| l.bbox.y1).fold(f32::MIN, f32::max);
        let lone_foot = |l: &Line| seen.len() == 1 && l.bbox.y0 > 0.94 * h && l.bbox.y0 - text_end > 0.08 * h;
        // A diagram drawn in boxes and lines read as a table: its cells mostly empty (labels in a
        // few, "• • •" in some), a figure's caption beside it. The PDF Reference's Figure 3.5.
        // Or of marks only, any size: a halftone grid's asterisks, an axis's X (Figures 6.2-6.4).
        let drawn = |rows: &[Vec<String>], bbox: &Rect| {
            let cells: Vec<&String> = rows.iter().flatten().collect();
            let empty = cells.iter().filter(|c| c.chars().all(|ch| ch.is_whitespace() || matches!(ch, '.' | '·' | '•' | '…'))).count();
            let marks = |c: &str| c.chars().filter(|ch| !ch.is_whitespace() && !matches!(ch, '.' | '·' | '•' | '…' | '*' | '∗')).count() <= 1;
            let marked = cells.iter().all(|c| marks(c)) && cells.iter().any(|c| c.contains(['*', '∗']));
            let fig = |l: &Line| l.text.trim_start().get(..3).unwrap_or("").eq_ignore_ascii_case("fig") && caption(&l.text);
            let across = |l: &Line| l.bbox.x1.min(bbox.x1) > l.bbox.x0.max(bbox.x0);
            // Or a few ruled cells of short labels, half or more of them empty, over a figure's
            // caption an inch below at most, only short labels between (the diagram's own, set
            // loose): ISO 32000's Figure 86, a page's boxes and its crop marks.
            let labels = cells.len() <= 8 && empty * 2 >= cells.len() && cells.iter().all(|c| c.split_whitespace().count() <= 6 && !c.trim_end().ends_with('.'));
            let over_caption = || {
                all.iter().any(|cap| {
                    fig(cap) && across(cap) && cap.bbox.y0 >= bbox.y1 - 2.0 && cap.bbox.y0 - bbox.y1 <= 72.0
                        && all.iter().filter(|l| across(l) && l.bbox.y0 >= bbox.y1 - 1.0 && l.bbox.y1 <= cap.bbox.y0 + 1.0).all(|l| l.text.split_whitespace().count() <= 4)
                })
            };
            (((cells.len() >= 12 && empty * 4 >= cells.len() * 3) || marked)
                && all.iter().any(|l| {
                    let gap = (l.bbox.y0 - bbox.y1).max(bbox.y0 - l.bbox.y1);
                    fig(l) && gap > -2.0 && gap < 4.0 * l.size && across(l)
                }))
                || (labels && over_caption())
        };
        let drawings: Vec<bool> = d.items.iter().map(|it| matches!(it, Item::Table { rows, bbox, .. } if drawn(rows, bbox))).collect();
        // A drawing read as tables, one inside another (FIGURE 6.3's frame and the squares in it):
        // one figure, the inner one's labels the outer one's.
        let boxes: Vec<Option<Rect>> = d.items.iter().zip(&drawings).map(|(it, &dr)| match it {
            Item::Table { bbox, .. } if dr => Some(*bbox),
            _ => None,
        }).collect();
        let into: Vec<Option<usize>> = boxes
            .iter()
            .enumerate()
            .map(|(k, b)| {
                let b = (*b)?;
                (0..boxes.len()).find(|&j| j != k && boxes[j].is_some_and(|o| o.area() > b.area() && o.intersect(&b).area() >= 0.8 * b.area()))
            })
            .collect();
        for (k, j) in into.iter().enumerate() {
            if let Some(j) = *j {
                let moved = match &mut d.items[k] {
                    Item::Table { lines, .. } => std::mem::take(lines),
                    _ => Vec::new(),
                };
                if let Item::Table { lines, .. } = &mut d.items[j] {
                    lines.extend(moved);
                }
            }
        }
        for (k, it) in d.items.into_iter().enumerate() {
            if (k & 1023) == 0 && cancel.is_cancelled() {
                return Err(Error::cancelled());
            }
            if into[k].is_some() {
                continue;
            }
            match it {
                Item::Table { bbox, lines, .. } if drawings[k] => runs.push(Run::Float(Block::Figure { path: None, alt: String::new() }, Src::region(page, bbox, lines))),
                Item::Table { rows, header_rows, method, mut spans, mut widths, bbox, lines } => {
                    let mut rows: Vec<Vec<String>> = rows.into_iter().map(|r| r.into_iter().map(|c| unleader(unbreak(c, &vocab))).collect()).collect();
                    // Columns in reading order: a right-to-left table's first is the page's rightmost
                    // (each reading view sets it right to left, as Word does).
                    if crate::tables::first_strong_rtl(rows.iter().flat_map(|r| r.iter().rev())) {
                        crate::tables::mirror(&mut rows, &mut spans, &mut widths);
                    }
                    runs.push(Run::Float(Block::Table { rows, header_rows, method, spans, widths }, Src::region(page, bbox, lines)))
                }
                Item::Figure { bbox, lines, .. } if !opts.keep_furniture && (bbox.width() < 0.15 * d.size.w || bbox.height() < 0.15 * h) && repeated_figure(&bbox) => {
                    counts.furniture += 1;
                    left_out.extend(Src::region(page, bbox, lines).lines);
                }
                Item::Figure { path, bbox, lines } => runs.push(Run::Float(Block::Figure { path, alt: String::new() }, Src::region(page, bbox, lines))),
                Item::Lines(lines) => {
                    // A repeated line a title goes on from (`goes_on`, the next line not repeated), as
                    // on most of its pages, is the title's, not a running head: a deck's slides under
                    // one two-line title ("“Designing the NASA Lunar Rescue / System” - The
                    // Challenge"), not a magazine's "NEWS" over the odd article's title.
                    let opens: Vec<bool> = (0..lines.len())
                        .map(|k| {
                            let (l, next) = (&lines[k], lines.get(k + 1));
                            next.is_some_and(|n| goes_on(l, n) && !is_furniture(n, h, page)) && title_line(l)
                        })
                        .collect();
                    let mut cur: Vec<Line> = Vec::new();
                    for (k, mut l) in lines.into_iter().enumerate() {
                        if (k & 1023) == 0 && cancel.is_cancelled() {
                            return Err(Error::cancelled());
                        }
                        // A line beside a foot of words, printed once (the W-9's "Cat. No. 10231X" beside
                        // its name): the page's, its own line after its body, not in the paragraph
                        // the reading order would have it in.
                        if !opts.keep_furniture {
                            let furn = !opens[k] && is_furniture(&l, h, page);
                            if !opens[k] && !furn && l.bbox.y1 > 0.9 * h && beside_head(&l) {
                                foot_row.push(l);
                                continue;
                            }
                            if furn || (!opens[k] && beside_head(&l)) || lone_foot(&l) {
                                counts.furniture += 1;
                                left_out.extend(Src::of(page, std::slice::from_ref(&l)).lines);
                                continue;
                            }
                        }
                        for s in &mut l.spans {
                            if s.link.is_some() {
                                s.link = resolve(&s.link);
                            }
                        }
                        match heading_of(page, &l) {
                            Some(i) => {
                                if !cur.is_empty() {
                                    runs.push(Run::Lines(std::mem::take(&mut cur)));
                                }
                                let src = Src::of(page, std::slice::from_ref(&l));
                                match runs.last_mut() {
                                    Some(Run::Heading(j, s)) if *j == i => s.add(src),
                                    _ => runs.push(Run::Heading(i, src)),
                                }
                            }
                            None => cur.push(l),
                        }
                    }
                    if !cur.is_empty() {
                        runs.push(Run::Lines(cur));
                    }
                }
            }
        }
        // Footnotes first: the marks the page's text refers to. Small lines low on the page that
        // start with a mark are notes when the text above refers to one of those marks with a
        // superscript, or when they read as notes: words or a link after each mark, none set in a
        // fixed-pitch font. Not a listing's or a hex dump's lines that start with a number
        // ("12 0 obj <<", "00 00 01 30"), nor a figure's labels ("1 DeviceGray").
        let foot_lines = |ls: &[Line]| ls[0].bbox.y0 > 0.6 * h && ls.iter().all(|l| l.size <= body * 0.92) && note_mark(&ls[0]).is_some();
        let foot = |r: &Run| matches!(r, Run::Lines(ls) if foot_lines(ls));
        let reads = |ls: &[Line]| {
            !ls.iter().any(|l| l.mono)
                && ls.iter().filter(|l| (l.bbox.x0 - ls[0].bbox.x0).abs() < 2.0 * l.size && note_mark(l).is_some()).all(|l| {
                    let k = note_mark(l).map_or(0, |(_, k)| k);
                    let rest: String = l.text.chars().skip(k).collect();
                    let rest = rest.trim();
                    let words = rest.split_whitespace().filter(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 2).count();
                    !rest.starts_with(|c: char| c.is_ascii_digit()) && (words >= 2 || rest.contains("://") || rest.starts_with("www."))
                })
        };
        // Notes set just under the page's text read as one block with it (attention.pdf's footnote
        // 4, 7.6 pt under the text in 0.9 of its size): split off from the line that starts them,
        // after one in the text's size, when from there on they'd be notes on their own that the
        // page's text refers to with a superscript (a line of code starting "*index" isn't one).
        let marked: HashSet<String> = runs
            .iter()
            .filter_map(|r| if let Run::Lines(ls) = r { Some(ls) } else { None })
            .flatten()
            .flat_map(|l| l.spans.iter().skip(note_mark(l).is_some() as usize).filter(|s| s.sup))
            .flat_map(|s| split_marks(&s.text))
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty())
            .collect();
        let referred = |ls: &[Line]| note_mark(&ls[0]).is_some_and(|(m, _)| marked.contains(&m));
        let runs: Vec<Run> = runs
            .into_iter()
            .flat_map(|r| match r {
                Run::Lines(mut ls) if !foot_lines(&ls) => match (1..ls.len()).find(|&k| ls[k - 1].size > body * 0.92 && foot_lines(&ls[k..]) && referred(&ls[k..]) && reads(&ls[k..])) {
                    Some(k) => {
                        let notes = ls.split_off(k);
                        vec![Run::Lines(ls), Run::Lines(notes)]
                    }
                    None => vec![Run::Lines(ls)],
                },
                r => vec![r],
            })
            .collect();
        let raised: HashSet<String> = runs
            .iter()
            .filter(|r| !foot(r))
            .filter_map(|r| if let Run::Lines(ls) = r { Some(ls) } else { None })
            .flatten()
            .flat_map(|l| l.spans.iter().filter(|s| s.sup))
            .flat_map(|s| split_marks(&s.text))
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty())
            .collect();
        let mut marks: HashMap<String, u32> = HashMap::new();
        let mut is_note = vec![false; runs.len()];
        for (ri, r) in runs.iter().enumerate() {
            let Run::Lines(ls) = r else { continue };
            let starts: Vec<&Line> = ls.iter().filter(|l| (l.bbox.x0 - ls[0].bbox.x0).abs() < 2.0 * l.size && note_mark(l).is_some()).collect();
            let referred = starts.iter().any(|l| note_mark(l).is_some_and(|(m, _)| raised.contains(&m)));
            if foot(r) && (referred || reads(ls)) {
                is_note[ri] = true;
                let x0 = ls[0].bbox.x0;
                for l in ls {
                    if (l.bbox.x0 - x0).abs() < 2.0 * l.size
                        && let Some((m, _)) = note_mark(l)
                    {
                        notes += 1;
                        marks.entry(m).or_insert(notes);
                    }
                }
            }
        }
        let mut referenced: HashSet<u32> = HashSet::new();
        // The page's footnotes after its text: in two columns the first column's sit between them,
        // and the marks referring to them come after.
        let order: Vec<usize> = (0..runs.len()).filter(|&i| !is_note[i]).chain((0..runs.len()).filter(|&i| is_note[i])).collect();
        let mut runs: Vec<Option<Run>> = runs.into_iter().map(Some).collect();
        for ri in order {
            let Some(r) = runs[ri].take() else { continue };
            match r {
                Run::Float(b, src) => out.push(Pre::Block(b, src)),
                Run::Heading(i, src) => {
                    let hd = &hs[i];
                    let text = vec![Span::plain(hd.title.clone())];
                    out.push(Pre::Block(if hd.level == 0 { Block::Title(text) } else { Block::Heading { level: hd.level, text } }, src));
                }
                Run::Lines(mut ls) if is_note[ri] => {
                    let x0 = ls[0].bbox.x0;
                    let mut cur: Option<(String, Inline, Src)> = None;
                    let flush = |cur: &mut Option<(String, Inline, Src)>, out: &mut Vec<Pre>, referenced: &HashSet<u32>| {
                        if let Some((m, t, src)) = cur.take() {
                            let n = marks.get(&m).copied().unwrap_or(0);
                            out.push(Pre::Block(Block::Footnote { n, mark: m, text: tidy(t), referenced: referenced.contains(&n) }, src));
                        }
                    };
                    for l in ls.iter_mut() {
                        let start = if (l.bbox.x0 - x0).abs() < 2.0 * l.size { note_mark(l) } else { None };
                        let src = Src::of(page, std::slice::from_ref(l));
                        let mut spans = std::mem::take(&mut l.spans);
                        match start {
                            Some((m, k)) => {
                                flush(&mut cur, &mut out, &referenced);
                                strip_front(&mut spans, k);
                                for s in &mut spans {
                                    s.sup = false;
                                }
                                cur = Some((m, spans, src));
                            }
                            None => match &mut cur {
                                Some((_, t, s)) => {
                                    join(t, spans, &vocab);
                                    s.add(src);
                                }
                                None => cur = Some((String::new(), spans, src)),
                            },
                        }
                    }
                    flush(&mut cur, &mut out, &referenced);
                }
                Run::Lines(mut ls) => {
                    // References to the page's footnotes.
                    for l in &mut ls {
                        let mut spans = Vec::with_capacity(l.spans.len());
                        for mut s in std::mem::take(&mut l.spans) {
                            if !s.sup {
                                spans.push(s);
                            } else if let Some(&n) = marks.get(s.text.trim()) {
                                s.note = Some(n);
                                referenced.insert(n);
                                spans.push(s);
                            } else {
                                // Several marks in one ("∗ †"): each its own, referring to its note.
                                for part in split_marks(&s.text) {
                                    let n = marks.get(part.trim()).copied();
                                    referenced.extend(n);
                                    spans.push(Span { text: part, note: n, ..s.clone() });
                                }
                            }
                        }
                        l.spans = spans;
                    }
                    classify(ls, page, body, &vocab, &labels, &mut out);
                }
            }
        }
        for l in foot_row {
            let src = Src::of(page, std::slice::from_ref(&l));
            feet.extend(src.lines.first().map(|s| (page, s.rect)));
            out.push(Pre::Block(Block::Para(l.spans), src));
        }
    }

    // A figure's words that it didn't take in as labels (a legend, a panel's labels beside its
    // pictures: in its region, set smaller than the body) stay paragraphs of their own: they neither
    // go on from a paragraph outside the figure nor take one in, and one left open around them stays
    // open, as around the figure. issue13915's Figure 8 has a "“1”" beside a panel: it took in the
    // paragraph after the caption (page 22's last, carried over), which then read ahead of the
    // caption, and page 22's paragraph ran on into the panels' legend instead. A paragraph's last
    // line over a figure (progit's), an equation the figure's box overlaps, are body size.
    // A short line just under a picture, set no larger than the text, centred on it or flush with
    // the edge its words start from (closer under it then), is its caption though it doesn't say
    // "Figure 2" (Wikipedia's: Cairo's "الجامع الأزهر" flush right under its mosque, which a
    // reading view set apart from the picture as a paragraph). One under a picture of a row of
    // them is left as it is: it's set beside the others' names.
    for k in 1..out.len() {
        let (Pre::Block(Block::Figure { .. }, f), Pre::Block(Block::Para(t), s)) = (&out[k - 1], &out[k]) else { continue };
        if k >= 2 && matches!(out[k - 2], Pre::Block(Block::Figure { .. }, _)) {
            continue;
        }
        let Some((page, fig)) = f.region else { continue };
        let cap = s.lines.iter().fold(Rect::EMPTY, |r, l| r.union(&l.rect));
        let mut rows: Vec<f32> = s.lines.iter().map(|l| l.rect.y0).collect();
        rows.dedup_by(|a, b| (*a - *b).abs() < 1.0);
        let height = s.lines.iter().map(|l| l.rect.height()).fold(0.0, f32::max);
        let short = rows.len() <= 2 && crate::model::plain(t).split_whitespace().count() <= 12;
        let gap = cap.y0 - fig.y1;
        let under = s.lines.iter().all(|l| l.page == page) && gap >= -1.0;
        let centred = ((cap.x0 + cap.x1) / 2.0 - (fig.x0 + fig.x1) / 2.0).abs() <= 0.1 * fig.width() + 2.0 && cap.width() <= 1.1 * fig.width();
        let inside = cap.x0 >= fig.x0 - 2.0 && cap.x1 <= fig.x1 + 2.0;
        let flush = if crate::tables::first_strong_rtl(std::iter::once(&crate::model::plain(t))) { (cap.x1 - fig.x1).abs() <= 3.0 } else { (cap.x0 - fig.x0).abs() <= 3.0 };
        let placed = (centred && gap <= 1.5 * height.max(body)) || (inside && flush && gap <= 0.8 * height.max(body));
        if short && under && placed && height <= 1.1 * body
            && let Pre::Block(b, _) = &mut out[k]
            && let Block::Para(t) = b
        {
            *b = Block::Caption(std::mem::take(t));
        }
    }

    // A caption's label on a line of its own over its title set bold ("Figure 1." over "Median
    // Household Income and Percent Change…", the census's figures and tables): one caption.
    let touching = |a: &Src, b: &Src| {
        let (Some(x), Some(y)) = (a.lines.last(), b.lines.first()) else { return false };
        let (r, s) = (x.rect, y.rect);
        let near = r.width().min(r.height());
        let (dx, dy) = ((s.x0 - r.x1).max(r.x0 - s.x1).max(0.0), (s.y0 - r.y1).max(r.y0 - s.y1).max(0.0));
        x.page == y.page && dx + dy <= near && (r.x1.min(s.x1) > r.x0.max(s.x0) || r.y1.min(s.y1) > r.y0.max(s.y0))
    };
    let mut k = 0;
    while k + 1 < out.len() {
        let joins = match (&out[k], &out[k + 1]) {
            (Pre::Block(Block::Caption(c), a), Pre::Block(Block::Para(t), b)) => {
                label(crate::model::plain(c).trim()).is_some() && t.iter().any(|s| !s.text.trim().is_empty()) && t.iter().all(|s| s.bold || s.text.trim().is_empty()) && touching(a, b)
            }
            _ => false,
        };
        if joins
            && let Pre::Block(Block::Para(t), b) = out.remove(k + 1)
            && let Pre::Block(Block::Caption(c), a) = &mut out[k]
        {
            join(c, t, &vocab);
            a.add(b);
        }
        k += 1;
    }
    let regions = figure_regions(&out);
    // And a page's foot row's lines set after it: a paragraph open around them stays open.
    let in_region = |s: &Src| {
        s.lines.first().is_some_and(|l| (l.rect.height() < 0.9 * body && regions.iter().any(|(p, r)| *p == l.page && r.contains(l.rect.center()))) || feet.iter().any(|(p, r)| *p == l.page && *r == l.rect))
    };
    // Paragraphs continued across blocks and pages; lists continued; figures' alt text.
    let mut blocks: Vec<Block> = Vec::new();
    let mut sources: Vec<Src> = Vec::new();
    let mut open: Option<usize> = None;
    let mut list: Option<Vec<ListItem>> = None;
    let finish_list = |list: &mut Option<Vec<ListItem>>, blocks: &mut Vec<Block>, sources: &mut Vec<Src>| {
        if let Some(items) = list.take() {
            let size = median(items.iter().map(|i| i.1).collect()).max(1.0);
            let xs: Vec<f32> = {
                let mut v: Vec<f32> = items.iter().map(|i| i.0).collect();
                v.sort_by(f32::total_cmp);
                let mut c: Vec<f32> = Vec::new();
                for x in v {
                    if c.last().is_none_or(|l| x - l > 0.8 * size) {
                        c.push(x);
                    }
                }
                c
            };
            let ordered = items.first().is_some_and(|i| i.2);
            let mut src = Src::default();
            let items = items
                .into_iter()
                .map(|(x, _, _, n, t, s)| {
                    src.add(s);
                    ((xs.iter().rposition(|c| x >= c - 0.8 * size).unwrap_or(0)).min(3) as u8, n, tidy(t))
                })
                .collect();
            blocks.push(Block::List { ordered, items });
            sources.push(src);
        }
    };
    for p in out {
        match p {
            Pre::List(items) => {
                open = None;
                match &mut list {
                    Some(l) => l.extend(items),
                    None => list = Some(items),
                }
            }
            Pre::Block(Block::Para(text), src) => {
                finish_list(&mut list, &mut blocks, &mut sources);
                if in_region(&src) {
                    blocks.push(Block::Para(tidy(text)));
                    sources.push(src);
                    continue;
                }
                let t = crate::model::plain(&text);
                if let Some(i) = open
                    && let Block::Para(prev) = &mut blocks[i]
                {
                    let pt = tail(prev, 80);
                    // A drop cap: one capital set well over the lines beside it, the rest of its word
                    // there ("O" "nce again"), joined without a space.
                    let tall = |s: &Src| s.lines.first().map_or(0.0, |l| l.rect.height());
                    if pt.chars().count() == 1 && pt.chars().all(char::is_uppercase) && starts_lower(&t) && tall(&sources[i]) > 1.8 * tall(&src) {
                        prev.extend(text);
                        sources[i].add(src);
                        open = (!terminated(&tail(prev, 80))).then_some(i);
                        continue;
                    }
                    if !terminated(&pt) && (starts_lower(&t) || hyphen_end(&pt)) {
                        join(prev, text, &vocab);
                        sources[i].add(src);
                        if terminated(&tail(prev, 80)) {
                            open = None;
                        }
                        continue;
                    }
                }
                let done = terminated(&t);
                blocks.push(Block::Para(tidy(text)));
                sources.push(src);
                open = (!done).then_some(blocks.len() - 1);
            }
            // Floats and page marks between the halves of a paragraph keep it open.
            Pre::Block(b @ (Block::Page { .. } | Block::Footnote { .. } | Block::Figure { .. } | Block::Caption(_) | Block::Table { .. }), src) => {
                if !matches!(b, Block::Page { .. }) {
                    finish_list(&mut list, &mut blocks, &mut sources);
                }
                blocks.push(b);
                sources.push(src);
            }
            Pre::Block(b, src) => {
                finish_list(&mut list, &mut blocks, &mut sources);
                open = None;
                blocks.push(b);
                sources.push(src);
            }
        }
    }
    finish_list(&mut list, &mut blocks, &mut sources);
    for b in &mut blocks {
        if let Block::Para(t) = b {
            *t = tidy(std::mem::take(t));
        }
    }
    for i in 0..blocks.len() {
        if let Block::Figure { alt, .. } = &blocks[i] {
            if !alt.is_empty() {
                continue;
            }
            // The caption after it, past the drawing's loose labels and the figures beside it
            // (ISO 32000's Figure 86 and 85), else the one before.
            let past = blocks[i + 1..].iter().take_while(|b| matches!(b, Block::Figure { .. }) || matches!(b, Block::Para(t) if crate::model::plain(t).split_whitespace().count() <= 4)).count();
            let cap = [i + 1 + past, i.wrapping_sub(1)].into_iter().filter_map(|j| blocks.get(j)).find_map(|b| match b {
                Block::Caption(t) => Some(crate::model::plain(t)),
                _ => None,
            });
            let text = cap.map(|c| {
                let c = c.trim().to_string();
                if c.chars().count() > 80 { format!("{}…", c.chars().take(79).collect::<String>().trim_end()) } else { c }
            });
            if let Block::Figure { alt, .. } = &mut blocks[i] {
                *alt = text.unwrap_or_else(|| "Figure".into());
            }
        }
    }
    if !turns.is_empty() {
        let back = |s: &mut Source| {
            if let Some(t) = turns.get(&s.page) {
                s.rect = t.back(s.rect);
            }
        };
        for src in &mut sources {
            src.lines.iter_mut().for_each(back);
            if let Some((p, r)) = &mut src.region
                && let Some(t) = turns.get(p)
            {
                *r = t.back(*r);
            }
        }
        left_out.iter_mut().for_each(back);
    }
    Ok(Built { blocks, sources, heading_source: source, counts, left_out, scan_ops: scan_ops.get() })
}

/// A run of lines (no headings in it) on page `page` as code, a caption, lists and paragraphs.
fn classify(ls: Vec<Line>, page: usize, body: f32, vocab: &HashSet<String>, labels: &HashSet<String>, out: &mut Vec<Pre>) {
    let chars: usize = ls.iter().map(|l| l.text.chars().count()).sum();
    let mono: usize = ls.iter().filter(|l| l.mono).map(|l| l.text.chars().count()).sum();
    if chars > 0 && mono * 5 >= chars * 4 && ls.len() == 1 && !ls[0].text.trim().contains(' ') && chars <= 80 {
        // One word set in a fixed-pitch font (an address, a name): inline code, not a block.
        let spans = ls[0].spans.iter().map(|s| Span { code: true, ..s.clone() }).collect();
        out.push(Pre::Block(Block::Para(spans), Src::of(page, &ls)));
        return;
    }
    if chars > 0 && mono * 5 >= chars * 4 {
        let x0 = ls.iter().map(|l| l.bbox.x0).fold(f32::MAX, f32::min);
        let adv = median(ls.iter().filter(|l| l.advance > 0.0).map(|l| l.advance).collect());
        let adv = if adv > 0.0 { adv } else { 0.6 * body };
        let lines = ls.iter().map(|l| format!("{}{}", " ".repeat(((l.bbox.x0 - x0) / adv).round().max(0.0) as usize), l.text)).collect();
        out.push(Pre::Block(Block::Code(lines), Src::of(page, &ls)));
        return;
    }
    // A contents page: its entries a list, each title and page number without the leader between
    // them (indented entries a level down). A title wrapped over lines ends on its entry's line.
    let entries = ls.iter().filter(|l| contents_entry(&l.text).is_some()).count();
    if entries > 0 && (entries == ls.len() || ls.len() >= 3 && entries * 10 >= ls.len() * 7) {
        let mut items: Vec<ListItem> = Vec::new();
        let mut title: Option<(f32, f32, Inline, Src)> = None;
        for l in &ls {
            let src = Src::of(page, std::slice::from_ref(l));
            let (x0, size, mut text, mut s) = title.take().unwrap_or((l.bbox.x0, l.size, Vec::new(), Src::default()));
            s.add(src);
            match contents_entry(&l.text) {
                Some((lead, number)) => {
                    join(&mut text, cut(&l.spans, 0, lead), vocab);
                    if let Some(last) = text.last_mut() {
                        last.text = last.text.trim_end().to_string();
                    }
                    text.push(Span::plain(" … "));
                    text.extend(cut(&l.spans, number, l.text.chars().count()));
                    items.push((x0, size, false, None, tidy(text), s));
                }
                None => {
                    join(&mut text, l.spans.clone(), vocab);
                    title = Some((x0, size, text, s));
                }
            }
        }
        if let Some((x0, size, text, s)) = title {
            items.push((x0, size, false, None, tidy(text), s));
        }
        out.push(Pre::List(items));
        return;
    }
    if caption(&ls[0].text) {
        let src = Src::of(page, &ls);
        let mut t: Inline = Vec::new();
        for l in ls {
            join(&mut t, l.spans, vocab);
        }
        out.push(Pre::Block(Block::Caption(tidy(t)), src));
        return;
    }
    // Each line's start and end along it: right to left (mirrored) where most lines read so, a
    // line's start its right edge, a short last line ending at the left.
    let rtl = ls.iter().filter(|l| crate::tables::first_strong_rtl(std::iter::once(&l.text))).count() * 2 > ls.len();
    let ends: Vec<(f32, f32)> = ls.iter().map(|l| if rtl { (-l.bbox.x1, -l.bbox.x0) } else { (l.bbox.x0, l.bbox.x1) }).collect();
    let x0 = ends.iter().map(|e| e.0).fold(f32::MAX, f32::min);
    let x1 = ends.iter().map(|e| e.1).fold(f32::MIN, f32::max);
    let width = (x1 - x0).max(1.0);
    // Half its lines or more each a label and its value drawn apart (an invoice's numbers and
    // dates, a bank's details): a list of pairs, a line each, not one paragraph.
    let pairs = ls.len() >= 2 && ls.iter().filter(|l| l.pieces).count() * 2 >= ls.len();
    let mut para: Option<(Inline, Src)> = None;
    let mut items: Vec<ListItem> = Vec::new();
    let flush_para = |para: &mut Option<(Inline, Src)>, out: &mut Vec<Pre>| {
        if let Some((p, src)) = para.take()
            && !p.is_empty()
        {
            out.push(Pre::Block(Block::Para(p), src));
        }
    };
    let flush_list = |items: &mut Vec<ListItem>, out: &mut Vec<Pre>| {
        if !items.is_empty() {
            out.push(Pre::List(std::mem::take(items)));
        }
    };
    for i in 0..ls.len() {
        let l = &ls[i];
        let src = Src::of(page, std::slice::from_ref(l));
        let prev = i.checked_sub(1).map(|j| &ls[j]);
        let size = l.size.max(1.0);
        let m = marker(&l.text).filter(|(numbered, n, _)| {
            // A number starting a line inside a paragraph is wrapped text, unless it follows
            // the item before it or the line before ended a sentence.
            !*numbered || items.last().is_some_and(|it| it.3.is_some_and(|k| Some(k + 1) == *n)) || prev.is_none_or(|p| terminated(&p.text)) && *n == Some(1) || prev.is_none()
        });
        if let Some((numbered, n, k)) = m
            && (ends[i].0 <= x0 + 3.0 * size || !items.is_empty())
        {
            flush_para(&mut para, out);
            let mut spans = l.spans.clone();
            strip_front(&mut spans, k);
            items.push((ends[i].0, size, numbered, n, spans, src));
            continue;
        }
        if let Some(last) = items.last_mut() {
            // A wrapped item: indented past its marker, or under it in lower case (after a bracket or
            // quote too) after a line that didn't end (the W-9's "• Form 1099-DIV (dividends, … or
            // mutual" over "funds).").
            if ends[i].0 > last.0 + 0.3 * size || starts_lower(l.text.trim_start().trim_start_matches(['(', '[', '“', '"', '‘'])) && prev.is_some_and(|p| !terminated(&p.text)) {
                join(&mut last.4, l.spans.clone(), vocab);
                last.5.add(src);
                continue;
            }
            flush_list(&mut items, out);
        }
        let new_para = match prev {
            None => true,
            Some(p) => {
                // A line ending short of the block's edge ends a paragraph: after a sentence, a
                // CJK line (they run to the margin otherwise), or one shorter than most.
                let last = p.text.trim_end().chars().last().unwrap_or(' ');
                // Right to left, not ending where the line before or after it does: lines beside a figure
                // at the block's left end, all short of the lines under it, are lines of a paragraph still.
                let margin = (1.5 * size).max(0.1 * width);
                let aligned = |a: usize, b: usize| ends[a].1 < x1 - margin && ends[b].1 < x1 - margin && (ends[a].1 - ends[b].1).abs() < 0.5 * size;
                let beside = rtl && (i >= 2 && aligned(i - 2, i - 1) || aligned(i - 1, i));
                let short = ends[i - 1].1 < x1 - margin && !beside && (terminated(&p.text) || is_cjk(last) || p.bbox.width() < 0.6 * width) && !hyphen_end(&p.text) && !p.text.trim_end().ends_with(',');
                let next_flush = ends.get(i + 1).is_none_or(|n| n.0 < x0 + 0.4 * size);
                let indent = ends[i].0 > x0 + 0.8 * size && ends[i - 1].0 < x0 + 0.4 * size && next_flush && terminated(&p.text);
                let restyle = (l.size - p.size).abs() > 0.15 * p.size.max(l.size) || l.bold != p.bold && (l.bold || p.bold) && terminated(&p.text);
                // A short line that is a label of the document's ("Article 11", "المادة 2") after a
                // sentence starts a paragraph after a full line too: UDHR's articles ran on from the
                // paragraph before when its last line filled the column. Not a sentence's end
                // wrapped onto a line ("… shown in / Figure 36.", "… ID; / Chapter 66").
                let label_line = l.bbox.width() < 0.6 * width && terminated(&p.text) && !p.text.trim_end().ends_with(';') && label(&l.text).is_some_and(|(w, _)| labels.contains(&w));
                short || indent || restyle || label_line || pairs || para.is_none()
            }
        };
        if new_para {
            flush_para(&mut para, out);
            para = Some((l.spans.clone(), src));
        } else if let Some((p, s)) = &mut para {
            join(p, l.spans.clone(), vocab);
            s.add(src);
        }
    }
    flush_para(&mut para, out);
    flush_list(&mut items, out);
}
