//! Find text: case-, diacritic- and whitespace-insensitive by default, across line breaks and
//! hyphenation, with whole-word and regular-expression modes.
//!
//! Every page is searched as one normalised string (its *search text*): whitespace collapsed to
//! single spaces, lines joined by a space (none between CJK characters, none after a hyphen that
//! splits a word), each character expanded to its compatibility decomposition (NFKD: ligatures,
//! full-width forms, precomposed accents become base letter plus mark; Hangul stays composed),
//! curly quotes and dash variants folded to ASCII, then lower-cased. The same steps turn a query
//! into a needle, so a match is a plain substring match. Case-sensitive search compares the
//! characters before lower-casing (kept as a short list of exceptions); diacritic-insensitive
//! search drops combining marks from both sides.
//!
//! `TextPage::find` is the direct, per-page search; `Document::find` searches a whole document
//! through the text index (`text_index.rs`). Both use this module's normalisation and matching,
//! so they find the same hits.

use crate::error::{Error, ErrorKind, Result};
use crate::geom::Rect;
use crate::text::{TextPage, is_cjk};
use memchr::memmem;
use std::sync::Arc;
use unicode_normalization::char::{decompose_compatible, is_combining_mark};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    /// Match letters regardless of accents and other combining marks ("cafe" finds "café").
    pub ignore_diacritics: bool,
    /// The query is a regular expression (`regex` crate syntax) over the page's search text.
    pub regex: bool,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct SearchHit {
    pub page: usize,
    /// Caret range of the match on the page.
    pub start: usize,
    pub end: usize,
    /// Highlight rectangles in page space, one per line.
    pub rects: Vec<Rect>,
}

/// A match as a byte range of the page's search text. Compact (8 bytes) so a search can keep
/// many; `Document::resolve_matches` turns it into caret positions and rectangles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TextMatch {
    pub start: u32,
    pub end: u32,
}

// ---- Normalisation ----

/// Hangul syllables stay composed: decomposing them would triple Korean text for no gain
/// (queries typed with an IME are composed too).
fn is_hangul_syllable(c: char) -> bool {
    matches!(c as u32, 0xAC00..=0xD7A3)
}

/// The search form of one character, before lower-casing: zero or more characters.
#[inline]
pub(crate) fn expand(c: char, mut out: impl FnMut(char)) {
    if c.is_ascii() {
        out(c);
        return;
    }
    match c {
        // Invisible: soft hyphen, zero-width spaces and joiners, word joiner, BOM.
        '\u{00AD}' | '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FEFF}' => {}
        '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' | '\u{2032}' | '\u{02BC}' => out('\''),
        '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' | '\u{2033}' => out('"'),
        '\u{2010}'..='\u{2015}' | '\u{2212}' => out('-'),
        _ if is_hangul_syllable(c) => out(c),
        _ => decompose_compatible(c, out),
    }
}

/// Lower-case one character when it maps to exactly one character (simple case folding);
/// final sigma folds to sigma.
#[inline]
pub(crate) fn fold(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    if c == 'ς' {
        return 'σ';
    }
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(x), None) => x,
        _ => c,
    }
}

/// A short text (an outline title) in search form, for matching it as the document search does:
/// case- and diacritic-insensitive, whitespace runs as one space. Appends to `out`, and for each
/// byte appended the byte offset in `s` of the character it came from to `from` (to highlight a
/// match in `s`). Allocates nothing when the buffers have room.
pub fn fold_text(s: &str, out: &mut String, from: &mut Vec<u32>) {
    let mut space = false;
    for (i, c) in s.char_indices() {
        if c.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        if space {
            out.push(' ');
            from.push(i as u32);
            space = false;
        }
        expand(c, |e| {
            if !is_combining_mark(e) {
                let f = fold(e);
                out.push(f);
                from.extend(std::iter::repeat_n(i as u32, f.len_utf8()));
            }
        });
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || is_combining_mark(c)
}

fn is_hyphen(c: char) -> bool {
    matches!(c, '-' | '\u{00AD}' | '\u{2010}' | '\u{2011}')
}

/// Walk a page's search text: `emit(c, caret)` gets each character (expanded, not yet
/// lower-cased) and the caret index of the page character it came from.
pub(crate) fn walk_page(tp: &TextPage, mut emit: impl FnMut(char, usize)) {
    let chars = &tp.chars;
    let mut any = false;
    // A space waiting to be emitted (collapsed whitespace, a line join) and its caret.
    let mut space: Option<usize> = None;
    let mut last = ' ';
    let mut join = false;
    for (li, line) in tp.lines.iter().enumerate() {
        let r = line.chars.clone();
        if r.is_empty() {
            continue;
        }
        // Where the line's text ends, without trailing whitespace and, when the line splits a
        // word, without its hyphen.
        let mut end = r.end;
        while end > r.start && chars[end - 1].c.is_whitespace() {
            end -= 1;
        }
        let mut hyphenated = line.hyphenated;
        if end > r.start && is_hyphen(chars[end - 1].c) {
            // OCR marks its lines; for the PDF's own text, a hyphen right after a letter with a
            // lower-case letter starting the next line splits a word. A soft hyphen always does.
            let next_first = tp.lines.get(li + 1).and_then(|n| chars[n.chars.clone()].iter().map(|c| c.c).find(|c| !c.is_whitespace()));
            let before = end - 1 > r.start && chars[end - 2].c.is_alphabetic();
            let soft = chars[end - 1].c == '\u{00AD}';
            hyphenated |= soft || (before && next_first.is_some_and(|c| c.is_lowercase()));
            if hyphenated {
                end -= 1;
            }
        } else {
            hyphenated = false;
        }
        if any && !join {
            // Lines join with a space, except between two CJK characters.
            let first = chars[r.clone()].iter().map(|c| c.c).find(|c| !c.is_whitespace());
            if !(is_cjk(last) && first.is_some_and(is_cjk)) {
                space.get_or_insert(r.start);
            }
        }
        join = hyphenated;
        for (i, ch) in chars.iter().enumerate().take(end).skip(r.start) {
            expand(ch.c, |e| {
                if e.is_whitespace() {
                    if any {
                        space.get_or_insert(i);
                    }
                } else {
                    if let Some(s) = space.take() {
                        emit(' ', s);
                    }
                    emit(e, i);
                    last = e;
                    any = true;
                }
            });
        }
    }
}

/// A query's search form: expanded characters, whitespace collapsed and trimmed.
fn query_chars(q: &str) -> Vec<char> {
    let mut v = Vec::with_capacity(q.len());
    let mut space = false;
    for c in q.chars() {
        expand(c, |e| {
            if e.is_whitespace() {
                space = !v.is_empty();
            } else {
                if space {
                    v.push(' ');
                    space = false;
                }
                v.push(e);
            }
        });
    }
    v
}

// ---- A page's search text, compactly ----

/// A page's search text: lower-cased UTF-8, plus the characters whose case differs (for
/// case-sensitive search). About one byte per character for Latin text.
#[derive(Clone, Debug, Default)]
pub(crate) struct PageText {
    pub text: Box<str>,
    /// Varints: `delta << 1 | 1` for an ASCII capital (the original is the folded letter
    /// upper-cased), `delta << 1` followed by the original character otherwise. `delta` is the
    /// byte offset in `text` from the previous exception.
    pub case: Box<[u8]>,
    /// The text has combining marks (diacritic-insensitive search needs a filtered view).
    pub marks: bool,
}

fn put_varint(out: &mut Vec<u8>, mut v: u32) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn get_varint(b: &[u8], i: &mut usize) -> u32 {
    let mut v = 0u32;
    let mut shift = 0;
    while let Some(&x) = b.get(*i) {
        *i += 1;
        v |= ((x & 0x7F) as u32) << shift;
        if x < 0x80 {
            break;
        }
        shift += 7;
    }
    v
}

impl PageText {
    pub fn build(tp: &TextPage) -> PageText {
        let mut text = String::with_capacity(tp.chars.len() + tp.lines.len());
        let mut case = Vec::new();
        let mut prev = 0u32;
        let mut marks = false;
        walk_page(tp, |c, _| {
            let f = fold(c);
            if f != c {
                let at = text.len() as u32;
                let delta = at - prev;
                prev = at;
                if c.is_ascii_uppercase() {
                    put_varint(&mut case, delta << 1 | 1);
                } else {
                    put_varint(&mut case, delta << 1);
                    put_varint(&mut case, c as u32);
                }
            }
            marks |= !f.is_ascii() && is_combining_mark(f);
            text.push(f);
        });
        PageText { text: text.into_boxed_str(), case: case.into_boxed_slice(), marks }
    }

    /// Heap bytes held.
    pub fn bytes(&self) -> usize {
        self.text.len() + self.case.len()
    }

    /// The case exceptions as (byte offset, original character), sorted.
    fn exceptions(&self) -> Vec<(u32, char)> {
        let mut out = Vec::new();
        let (mut i, mut at) = (0, 0u32);
        while i < self.case.len() {
            let v = get_varint(&self.case, &mut i);
            at += v >> 1;
            let c = if v & 1 == 1 {
                self.text[at as usize..].chars().next().map_or(' ', |c| c.to_ascii_uppercase())
            } else {
                char::from_u32(get_varint(&self.case, &mut i)).unwrap_or(' ')
            };
            out.push((at, c));
        }
        out
    }
}

/// The character before lower-casing at byte offset `at` of the search text.
fn original_at(exc: &[(u32, char)], at: u32, folded: char) -> char {
    match exc.binary_search_by_key(&at, |e| e.0) {
        Ok(i) => exc[i].1,
        Err(_) => folded,
    }
}

// ---- Compiled queries ----

#[allow(clippy::large_enum_variant)]
enum Kind {
    Literal {
        finder: memmem::Finder<'static>,
        /// The needle before lower-casing (for case-sensitive checks).
        original: Vec<char>,
        len: usize,
        /// Lower-casing changes the needle.
        cased: bool,
    },
    Regex(regex::Regex),
    /// Candidates, each checked (`patterns.rs`).
    Pattern(crate::patterns::Pattern, regex::Regex),
}

struct QueryInner {
    text: String,
    opts: SearchOptions,
    /// The lower-cased needle (literal queries), for refinement checks.
    needle: String,
    original: String,
    kind: Kind,
}

/// A compiled query. Cheap to clone and share between threads.
#[derive(Clone)]
pub struct Query(Arc<QueryInner>);

impl std::fmt::Debug for Query {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Query({:?}, {:?})", self.0.text, self.0.opts)
    }
}

impl Query {
    /// Compile `text`. Fails with `invalid_argument` for an empty query or a bad regular
    /// expression.
    pub fn new(text: &str, opts: SearchOptions) -> Result<Query> {
        let keep = |c: &char| !(opts.ignore_diacritics && is_combining_mark(*c));
        let (needle, original, kind) = if opts.regex {
            // Decompose the pattern's own characters the way the text is.
            let mut pat = String::with_capacity(text.len());
            for c in text.chars() {
                expand(c, |e| {
                    if keep(&e) {
                        pat.push(e)
                    }
                });
            }
            let re = regex::RegexBuilder::new(&pat)
                .case_insensitive(!opts.case_sensitive)
                .size_limit(32 << 20)
                .build()
                .map_err(|e| Error::new(ErrorKind::InvalidArgument, format!("invalid regular expression: {e}")))?;
            (String::new(), pat, Kind::Regex(re))
        } else {
            let original: Vec<char> = query_chars(text).into_iter().filter(keep).collect();
            let needle: String = original.iter().map(|c| fold(*c)).collect();
            let finder = memmem::Finder::new(needle.as_bytes()).into_owned();
            let len = needle.len();
            let cased = original.iter().copied().ne(needle.chars());
            (needle, original.iter().collect::<String>(), Kind::Literal { finder, original, len, cased })
        };
        if (opts.regex && text.is_empty()) || (!opts.regex && needle.is_empty()) {
            return Err(Error::new(ErrorKind::InvalidArgument, "the query is empty"));
        }
        Ok(Query(Arc::new(QueryInner { text: text.to_string(), opts, needle, original, kind })))
    }

    /// A query for a kind of text (email addresses, card numbers...), each match checked.
    pub fn pattern(p: crate::patterns::Pattern) -> Query {
        // The patterns are constants, and compile.
        let re = regex::RegexBuilder::new(&p.regex()).case_insensitive(true).build().expect("a pattern's regular expression");
        let opts = SearchOptions::default();
        Query(Arc::new(QueryInner { text: format!("pattern:{}", p.name()), opts, needle: String::new(), original: String::new(), kind: Kind::Pattern(p, re) }))
    }

    pub fn text(&self) -> &str {
        &self.0.text
    }
    pub fn options(&self) -> SearchOptions {
        self.0.opts
    }

    /// Whether every page with a match of `self` also has a match of `prev`, so a search for
    /// `self` only needs the pages where `prev` matched: the same options, both literal, and the
    /// needle contains the previous one (as a prefix ending at a word boundary for whole-word
    /// search).
    pub fn narrows(&self, prev: &Query) -> bool {
        let (a, b) = (&self.0, &prev.0);
        if a.opts != b.opts || a.opts.regex || !matches!((&a.kind, &b.kind), (Kind::Literal { .. }, Kind::Literal { .. })) {
            return false;
        }
        let (new, old) = if a.opts.case_sensitive { (&a.original, &b.original) } else { (&a.needle, &b.needle) };
        if a.opts.whole_word {
            new.starts_with(old.as_str()) && new[old.len()..].chars().next().is_none_or(|c| !is_word(c))
        } else {
            new.contains(old.as_str())
        }
    }

    /// Find matches in a page's search text: pushes up to `limit` of them to `out` and returns
    /// how many there are in all.
    pub(crate) fn find_in(&self, page: &PageText, scratch: &mut Scratch, out: &mut Vec<TextMatch>, limit: usize) -> usize {
        let q = &*self.0;
        let opts = q.opts;
        let full: &str = &page.text;
        // The text searched: the page's, a view without marks, or for case-sensitive regular
        // expressions the original case; `map` takes a view byte offset back to the page text.
        let filter = opts.ignore_diacritics && page.marks;
        let need_exc = opts.case_sensitive && !page.case.is_empty();
        // A page with no case exceptions has no capitals: a needle with one can't match it.
        if opts.case_sensitive && !need_exc && matches!(q.kind, Kind::Literal { cased: true, .. }) {
            return 0;
        }
        let regex_view = matches!(q.kind, Kind::Regex(_)) && need_exc;
        let exc = if need_exc { page.exceptions() } else { Vec::new() };
        let mapped = filter || regex_view;
        if mapped {
            scratch.view.clear();
            scratch.map.clear();
            for (b, c) in full.char_indices() {
                if filter && is_combining_mark(c) {
                    continue;
                }
                let c = if regex_view { original_at(&exc, b as u32, c) } else { c };
                for _ in 0..c.len_utf8() {
                    scratch.map.push(b as u32);
                }
                scratch.view.push(c);
            }
            scratch.map.push(full.len() as u32);
        }
        let hay: &str = if mapped { &scratch.view } else { full };
        let map = &scratch.map;
        let back = |i: usize| -> u32 { if mapped { map[i] } else { i as u32 } };
        let hb = hay.as_bytes();
        // Boundary rules: whole words, and no match ending inside a letter's marks.
        let ok_bounds = |s: usize, e: usize| -> bool {
            let after = hay[e..].chars().next();
            if !opts.ignore_diacritics && after.is_some_and(is_combining_mark) {
                return false;
            }
            if opts.whole_word {
                let before = hay[..s].chars().next_back();
                if before.is_some_and(is_word) || after.is_some_and(is_word) {
                    return false;
                }
            }
            true
        };
        let mut count = 0;
        let mut push = |s: usize, e: usize| {
            if count < limit {
                out.push(TextMatch { start: back(s), end: back(e) });
            }
            count += 1;
        };
        match &q.kind {
            Kind::Literal { finder, original, len, .. } => {
                let mut pos = 0;
                while pos + len <= hb.len() {
                    let Some(i) = finder.find(&hb[pos..]) else { break };
                    let s = pos + i;
                    let e = s + len;
                    let case_ok = !need_exc
                        || hay[s..e].char_indices().zip(original).all(|((b, c), o)| original_at(&exc, back(s + b), c) == *o);
                    if case_ok && ok_bounds(s, e) {
                        push(s, e);
                        pos = e;
                    } else {
                        pos = s + hay[s..].chars().next().map_or(1, |c| c.len_utf8());
                    }
                }
            }
            Kind::Regex(re) => {
                for m in re.find_iter(hay) {
                    if m.start() < m.end() && ok_bounds(m.start(), m.end()) {
                        push(m.start(), m.end());
                    }
                }
            }
            Kind::Pattern(p, re) => {
                // A candidate that isn't one may hide one starting later in it: looked for again
                // from its next character.
                let mut at = 0;
                while let Some(m) = re.find_at(hay, at) {
                    let s = m.start();
                    let around = |e: usize| {
                        let (mut b, mut a) = (hay[..s].chars().rev(), hay[e..].chars());
                        let (b1, b0) = (b.next(), b.next());
                        ([b0, b1], [a.next(), a.next()])
                    };
                    match p.check(m.as_str()) {
                        Some(n) if n > 0 && { let (b, a) = around(s + n); p.bounded(b, a) } => {
                            push(s, s + n);
                            at = s + n;
                        }
                        _ => at = s + hay[s..].chars().next().map_or(1, char::len_utf8),
                    }
                }
            }
        }
        count
    }
}

/// Per-thread buffers for `Query::find_in`.
#[derive(Default)]
pub(crate) struct Scratch {
    view: String,
    map: Vec<u32>,
}

/// Caret ranges for matches in `tp`'s search text.
pub(crate) fn caret_ranges(tp: &TextPage, matches: &[TextMatch]) -> Vec<(usize, usize)> {
    if matches.is_empty() {
        return Vec::new();
    }
    // (byte offset in the search text, caret) per character.
    let mut at: Vec<(u32, u32)> = Vec::with_capacity(tp.chars.len() + 8);
    let mut len = 0u32;
    walk_page(tp, |c, caret| {
        at.push((len, caret as u32));
        len += fold(c).len_utf8() as u32;
    });
    let index_of = |b: u32| match at.binary_search_by_key(&b, |x| x.0) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    };
    matches
        .iter()
        .filter(|m| !at.is_empty() && m.start < len && m.start < m.end)
        .map(|m| {
            let a = at[index_of(m.start)].1 as usize;
            let b = at[index_of(m.end.min(len) - 1)].1 as usize + 1;
            (a, b.max(a + 1))
        })
        .collect()
}

impl TextPage {
    /// All matches of `query` on this page, in reading order (nothing for an empty query or a
    /// bad regular expression). To search a whole document use `Document::find`.
    pub fn find(&self, query: &str, opts: SearchOptions) -> Vec<SearchHit> {
        let Ok(q) = Query::new(query, opts) else { return Vec::new() };
        self.find_query(&q)
    }

    /// `TextPage::find` with a compiled query.
    pub fn find_query(&self, q: &Query) -> Vec<SearchHit> {
        let pt = PageText::build(self);
        let mut m = Vec::new();
        q.find_in(&pt, &mut Scratch::default(), &mut m, usize::MAX);
        self.hits_for(&m)
    }

    /// Hits with caret ranges and rectangles for matches in this page's search text.
    pub fn hits_for(&self, matches: &[TextMatch]) -> Vec<SearchHit> {
        caret_ranges(self, matches)
            .into_iter()
            .map(|(start, end)| SearchHit { page: self.page, start, end, rects: self.range_rects(start..end) })
            .collect()
    }

}

/// Pages in search order from `start`: forward to the end, then from the first page back to
/// `start` (the order "next match" walks).
pub fn pages_from(start: usize, n: usize) -> impl Iterator<Item = usize> {
    let s = if n == 0 { 0 } else { start.min(n - 1) };
    (s..n).chain(0..s)
}

/// Pages outward from `start`: start, start+1, start-1, start+2, ...
pub fn pages_outward(start: usize, n: usize) -> impl Iterator<Item = usize> {
    let s = if n == 0 { 0 } else { start.min(n - 1) } as isize;
    (0..2 * n as isize).filter_map(move |k| {
        let d = (k + 1) / 2;
        let p = if k % 2 == 1 { s + d } else { s - d };
        (0..n as isize).contains(&p).then_some(p as usize)
    })
}
