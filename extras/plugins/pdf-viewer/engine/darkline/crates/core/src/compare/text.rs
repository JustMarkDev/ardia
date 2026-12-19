//! Text: every line hashed and aligned across the whole documents, then the words of each changed
//! stretch (hunk), whole pages, and moved blocks.

use super::data::page_side;
use super::{Alignment, Anchor, Change, InOrder, Kind, Options, PagePair, Side, Span, Subject, HUNK_MAX_WORDS, MIN_TEXT_WORDS, MOVE_MIN_WORDS, MOVE_SHARED, REWRITTEN, TEXT_MAX};
use crate::search::pages_outward;
use crate::{CancelToken, Document, ErrorKind, Result, TextPage};
use rustc_hash::{FxHashMap, FxHasher};
use similar::{Algorithm, DiffOp, capture_diff_slices};
use std::hash::Hasher;
use std::ops::Range;
use std::sync::Arc;

/// Where a hashed line is on its page.
#[derive(Clone, Copy)]
pub(super) struct LineAt {
    /// Its index in the page's [`TextPage::lines`].
    pub line: u32,
    /// Its top, page space.
    pub y: f32,
}

/// One document's lines with text, in reading order across its pages: 16 bytes a line.
pub(super) struct Lines {
    pub hash: Vec<u64>,
    /// Per page: where its lines start in `hash`, one more at the end.
    first: Vec<u32>,
    at: Vec<Box<[LineAt]>>,
    words: Vec<u32>,
}

impl Lines {
    pub fn page_count(&self) -> usize {
        self.at.len()
    }
    pub fn len(&self) -> usize {
        self.hash.len()
    }
    /// Compared by pixels rather than words.
    pub fn little_text(&self, page: usize) -> bool {
        self.words[page] < MIN_TEXT_WORDS as u32
    }
    fn of_page(&self, page: usize) -> Range<usize> {
        self.first[page] as usize..self.first[page + 1] as usize
    }
    /// The page line `i` is on.
    pub fn page(&self, i: usize) -> usize {
        self.first.partition_point(|&f| f as usize <= i) - 1
    }
    fn at(&self, i: usize) -> (usize, LineAt) {
        let p = self.page(i);
        (p, self.at[p][i - self.first[p] as usize])
    }
}

/// A line's or a word's identity: whitespace runs as one space, case and punctuation as asked.
/// None when nothing is left.
pub(super) fn key(chars: impl Iterator<Item = char>, o: &Options) -> Option<u64> {
    let mut h = FxHasher::default();
    let (mut any, mut space) = (false, false);
    for c in chars {
        if c.is_whitespace() {
            space = any;
            continue;
        }
        if o.ignore_punctuation && !c.is_alphanumeric() {
            continue;
        }
        if space {
            h.write_u32(' ' as u32);
            space = false;
        }
        if o.ignore_case {
            c.to_lowercase().for_each(|l| h.write_u32(l as u32));
        } else {
            h.write_u32(c as u32);
        }
        any = true;
    }
    any.then(|| h.finish())
}

struct PageLines {
    hash: Vec<u64>,
    at: Box<[LineAt]>,
    words: u32,
}

fn page_lines(d: &Document, page: usize, o: &Options) -> Result<PageLines> {
    let tp = match d.text_page_pdf(page) {
        Ok(tp) => tp,
        Err(e) if e.kind == ErrorKind::Cancelled => return Err(e),
        // A page that can't be read compares as one without text.
        Err(_) => return Ok(PageLines { hash: Vec::new(), at: Box::new([]), words: 0 }),
    };
    let (mut hash, mut at) = (Vec::with_capacity(tp.lines.len()), Vec::with_capacity(tp.lines.len()));
    for (i, l) in tp.lines.iter().enumerate() {
        if let Some(h) = key(tp.chars[l.chars.clone()].iter().map(|c| c.c), o) {
            hash.push(h);
            at.push(LineAt { line: i as u32, y: l.bbox.y0 });
        }
    }
    Ok(PageLines { hash, at: at.into_boxed_slice(), words: tp.words.len() as u32 })
}

/// Both documents' lines: their pages in one queue, interleaved, nearest the view first.
pub(super) fn extract(a: &Document, b: &Document, o: &Options, threads: usize, cancel: &CancelToken, progress: &mut dyn FnMut(usize, usize)) -> Result<(Lines, Lines)> {
    let (na, nb) = (a.page_count(), b.page_count());
    let vb = o.view.min(nb.saturating_sub(1));
    let va = (vb * na).checked_div(nb).unwrap_or(0);
    let mut order = Vec::with_capacity(na + nb);
    let (mut ia, mut ib) = (pages_outward(va, na), pages_outward(vb, nb));
    loop {
        let (x, y) = (ib.next(), ia.next());
        if x.is_none() && y.is_none() {
            break;
        }
        order.extend(x.map(|p| (true, p)));
        order.extend(y.map(|p| (false, p)));
    }
    let mut pa: Vec<Option<PageLines>> = (0..na).map(|_| None).collect();
    let mut pb: Vec<Option<PageLines>> = (0..nb).map(|_| None).collect();
    let (total, mut done) = (order.len(), 0);
    super::pool(
        total,
        threads,
        cancel,
        |i| {
            let (in_b, p) = order[i];
            page_lines(if in_b { b } else { a }, p, o)
        },
        |i, r| {
            let (in_b, p) = order[i];
            if in_b { pb[p] = Some(r) } else { pa[p] = Some(r) }
            done += 1;
            if done % 512 == 0 || done == total {
                progress(done, total);
            }
        },
    )?;
    Ok((flatten(pa), flatten(pb)))
}

/// The hashes in one run for the diff; each page keeps its own places.
fn flatten(pages: Vec<Option<PageLines>>) -> Lines {
    let n = pages.iter().flatten().map(|p| p.hash.len()).sum();
    let mut l = Lines { hash: Vec::with_capacity(n), first: Vec::with_capacity(pages.len() + 1), at: Vec::with_capacity(pages.len()), words: Vec::with_capacity(pages.len()) };
    for p in pages {
        let p = p.unwrap_or(PageLines { hash: Vec::new(), at: Box::new([]), words: 0 });
        l.first.push(l.hash.len() as u32);
        l.hash.extend_from_slice(&p.hash);
        l.at.push(p.at);
        l.words.push(p.words);
    }
    l.first.push(l.hash.len() as u32);
    l
}

/// A changed stretch: lines of A replaced by lines of B (either may be empty).
#[derive(Clone, Debug)]
pub(super) struct Hunk {
    pub a: Range<usize>,
    pub b: Range<usize>,
}

pub(super) struct Aligned {
    pub alignment: Alignment,
    pub hunks: Vec<Hunk>,
}

/// The patience diff of every line, the page pairs it implies and the anchors.
pub(super) fn align(la: &Lines, lb: &Lines) -> Aligned {
    let ops = capture_diff_slices(Algorithm::Patience, &la.hash, &lb.hash);
    let (mut hunks, mut cur) = (Vec::new(), None::<Hunk>);
    let mut votes: FxHashMap<(u32, u32), u32> = FxHashMap::default();
    let (mut anchors, mut matched) = (Vec::new(), 0);
    for op in &ops {
        match *op {
            DiffOp::Equal { old_index, new_index, len } => {
                hunks.extend(cur.take());
                matched += len;
                // Runs of lines on one page on both sides: a vote for that page pair, and an
                // anchor at the run's first and last line.
                let mut k = 0;
                while k < len {
                    let (i, j) = (old_index + k, new_index + k);
                    let ((pa, x), (pb, y)) = (la.at(i), lb.at(j));
                    let e = len.min(k + la.of_page(pa).end - i).min(k + lb.of_page(pb).end - j);
                    *votes.entry((pa as u32, pb as u32)).or_default() += (e - k) as u32;
                    anchors.push(Anchor { a: (pa, x.y), b: (pb, y.y) });
                    if e - k > 1 {
                        let ((_, x), (_, y)) = (la.at(old_index + e - 1), lb.at(new_index + e - 1));
                        anchors.push(Anchor { a: (pa, x.y), b: (pb, y.y) });
                    }
                    k = e;
                }
            }
            _ => {
                let (ra, rb) = (op.old_range(), op.new_range());
                match &mut cur {
                    Some(h) => {
                        h.a.end = ra.end;
                        h.b.end = rb.end;
                    }
                    None => cur = Some(Hunk { a: ra, b: rb }),
                }
            }
        }
    }
    hunks.extend(cur);
    let pages = pair_pages(la, lb, &votes);
    Aligned { alignment: Alignment { pages, anchors, lines_a: la.len(), lines_b: lb.len(), lines_matched: matched }, hunks }
}

/// Each page of A with the page of B most of its matched lines are on, kept while that goes
/// forward on both sides. Between those, the pages left on both sides pair in order when there
/// are as many on each, else just their pages with little text do (scans, drawings).
fn pair_pages(la: &Lines, lb: &Lines, votes: &FxHashMap<(u32, u32), u32>) -> Vec<PagePair> {
    let (na, nb) = (la.page_count(), lb.page_count());
    let mut best: Vec<Option<(u32, u32)>> = vec![None; na];
    for (&(pa, pb), &n) in votes {
        let e = &mut best[pa as usize];
        if e.is_none_or(|(c, q)| n > c || (n == c && pb < q)) {
            *e = Some((n, pb));
        }
    }
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for (pa, e) in best.iter().enumerate() {
        if let Some((_, pb)) = *e
            && pairs.last().is_none_or(|&(_, q)| pb as usize > q)
        {
            pairs.push((pa, pb as usize));
        }
    }
    let mut all = Vec::with_capacity(na.max(nb));
    let (mut x, mut y) = (0, 0);
    for &(pa, pb) in pairs.iter().chain(std::iter::once(&(na, nb))) {
        if pa - x == pb - y {
            all.extend((0..pa - x).map(|k| (x + k, y + k)));
        } else {
            let ga = (x..pa).filter(|&p| la.little_text(p));
            let gb = (y..pb).filter(|&p| lb.little_text(p));
            all.extend(ga.zip(gb));
        }
        if pa < na {
            all.push((pa, pb));
        }
        (x, y) = (pa + 1, pb + 1);
    }
    let mut out = Vec::with_capacity(na.max(nb));
    let (mut x, mut y) = (0, 0);
    for (pa, pb) in all.into_iter().chain(std::iter::once((na, nb))) {
        out.extend((x..pa).map(|p| PagePair { a: Some(p), b: None }));
        out.extend((y..pb).map(|p| PagePair { a: None, b: Some(p) }));
        if pa < na {
            out.push(PagePair { a: Some(pa), b: Some(pb) });
        }
        (x, y) = (pa + 1, pb + 1);
    }
    out
}

/// Pages a hunk found inserted or deleted whole.
pub(super) struct Whole {
    pub a: Vec<bool>,
    pub b: Vec<bool>,
}

/// A word, or a word hyphenated across a line end.
#[derive(Clone)]
struct Tok {
    hash: u64,
    page: u32,
    chars: Range<u32>,
}

/// A change that could be half of a move: its word 4-grams (a page's: its lines).
struct Cand {
    change: usize,
    del: bool,
    page: bool,
    grams: Vec<u64>,
}

#[derive(Default)]
struct HunkOut {
    changes: Vec<Option<Change>>,
    cands: Vec<Cand>,
    whole_a: Vec<usize>,
    whole_b: Vec<usize>,
}

struct Pages<'a> {
    doc: &'a Document,
    pages: FxHashMap<u32, Arc<TextPage>>,
}

impl<'a> Pages<'a> {
    fn new(doc: &'a Document) -> Self {
        Self { doc, pages: FxHashMap::default() }
    }
    fn get(&mut self, page: u32) -> Result<Arc<TextPage>> {
        if let Some(tp) = self.pages.get(&page) {
            return Ok(tp.clone());
        }
        let tp = self.doc.text_page_pdf(page as usize)?;
        self.pages.insert(page, tp.clone());
        Ok(tp)
    }
}

/// The words of every hunk, nearest the view first; each hunk's changes are handed to
/// `deliver` in that order, except those that could be half of a move, which come once moves
/// are known.
#[allow(clippy::too_many_arguments)]
pub(super) fn changes(a: &Document, b: &Document, la: &Lines, lb: &Lines, al: &Aligned, o: &Options, threads: usize, cancel: &CancelToken, deliver: &mut dyn FnMut(Vec<Change>)) -> Result<Whole> {
    let nb = lb.page_count();
    let mut order: Vec<usize> = (0..al.hunks.len()).collect();
    order.sort_by_key(|&i| (b_page_before(lb, al.hunks[i].b.start, nb).abs_diff(o.view), i));
    let mut whole = Whole { a: vec![false; la.page_count()], b: vec![false; nb] };
    let (mut held, mut seq) = (Vec::new(), InOrder::new());
    super::pool(order.len(), threads, cancel, |k| hunk(a, b, la, lb, &al.hunks[order[k]], o), |k, out| {
        seq.push(k, out, |out: HunkOut| {
            out.whole_a.iter().for_each(|&p| whole.a[p] = true);
            out.whole_b.iter().for_each(|&p| whole.b[p] = true);
            if out.cands.is_empty() {
                deliver(out.changes.into_iter().flatten().collect());
            } else {
                held.push(out);
            }
        })
    })?;
    moves(&mut held);
    for out in held {
        deliver(out.changes.into_iter().flatten().collect());
    }
    Ok(whole)
}

/// The page of B a change at line `i` of B shows on: the line before's (what was deleted came
/// after it), else the line's own.
fn b_page_before(lb: &Lines, i: usize, nb: usize) -> usize {
    match i.checked_sub(1).or((i < lb.len()).then_some(i)) {
        Some(j) if j < lb.len() => lb.page(j),
        _ => nb.saturating_sub(1).min(i),
    }
}

/// Pages the hunk `r` holds all of, but for a couple of lines matched elsewhere (running heads
/// and feet repeat on every page, so they match a neighbour's), none of whose words match: they
/// are inserted or deleted whole.
fn whole_pages(l: &Lines, r: &Range<usize>, t: &[Tok], e: &[bool]) -> Vec<usize> {
    if r.is_empty() {
        return Vec::new();
    }
    (l.page(r.start)..=l.page(r.end - 1))
        .filter(|&p| {
            let all = l.of_page(p);
            let inside = all.end.min(r.end).saturating_sub(all.start.max(r.start));
            let outside = all.len() - inside;
            inside > outside && outside <= 2.max(all.len() / 5) && !t.iter().zip(e).any(|(t, &e)| e && t.page as usize == p)
        })
        .collect()
}

/// The hunk's lines left once `whole` pages are out: also those repeating a whole page's lines
/// that matched elsewhere (the next page's running head where the deleted page's matched).
fn rest(l: &Lines, r: &Range<usize>, whole: &[usize]) -> Vec<usize> {
    let mut echo: FxHashMap<u64, u32> = FxHashMap::default();
    for &p in whole {
        for i in l.of_page(p).filter(|i| !r.contains(i)) {
            *echo.entry(l.hash[i]).or_default() += 1;
        }
    }
    r.clone()
        .filter(|&i| {
            if whole.contains(&l.page(i)) {
                return false;
            }
            match echo.get_mut(&l.hash[i]) {
                Some(n) if *n > 0 => {
                    *n -= 1;
                    false
                }
                _ => true,
            }
        })
        .collect()
}

/// The words of lines `lines` (in order).
fn tokens(pc: &mut Pages, l: &Lines, lines: &[usize], o: &Options) -> Result<Vec<Tok>> {
    let mut out = Vec::new();
    let mut skip_first = false;
    for (k, &i) in lines.iter().enumerate() {
        let (page, at) = l.at(i);
        let tp = pc.get(page as u32)?;
        let line = &tp.lines[at.line as usize];
        let next = lines.get(k + 1).map(|&j| l.at(j)).filter(|&(p, n)| p == page && n.line == at.line + 1).map(|_| &tp.lines[at.line as usize + 1]);
        let skip = std::mem::take(&mut skip_first);
        for w in line.words.clone() {
            if skip && w == line.words.start {
                continue;
            }
            let word = &tp.words[w];
            let chars = || tp.chars[word.chars.clone()].iter().map(|c| c.c);
            // A word hyphenated at the line's end goes on with the next line's first word.
            if w + 1 == line.words.end
                && line.hyphenated
                && let Some(nl) = next
                && let Some(nw) = nl.words.clone().next()
            {
                let stem: Vec<char> = chars().collect();
                let stem = stem.strip_suffix(&['-']).or(stem.strip_suffix(&['\u{2010}'])).or(stem.strip_suffix(&['\u{00AD}'])).unwrap_or(&stem);
                let rest = tp.chars[tp.words[nw].chars.clone()].iter().map(|c| c.c);
                if let Some(hash) = key(stem.iter().copied().chain(rest), o) {
                    out.push(Tok { hash, page: page as u32, chars: word.chars.start as u32..tp.words[nw].chars.end as u32 });
                    skip_first = true;
                    continue;
                }
            }
            if let Some(hash) = key(chars(), o) {
                out.push(Tok { hash, page: page as u32, chars: word.chars.start as u32..word.chars.end as u32 });
            }
        }
    }
    Ok(out)
}

fn hashes(t: &[Tok]) -> Vec<u64> {
    t.iter().map(|t| t.hash).collect()
}

/// The word diff; a side over [`HUNK_MAX_WORDS`] goes page by page, pages paired in order.
fn word_ops(ta: &[Tok], tb: &[Tok]) -> Vec<DiffOp> {
    if ta.len() <= HUNK_MAX_WORDS && tb.len() <= HUNK_MAX_WORDS {
        return capture_diff_slices(Algorithm::Patience, &hashes(ta), &hashes(tb));
    }
    let groups = |t: &[Tok]| -> Vec<Range<usize>> {
        let mut g: Vec<Range<usize>> = Vec::new();
        for (i, x) in t.iter().enumerate() {
            match g.last_mut() {
                Some(r) if t[r.start].page == x.page => r.end = i + 1,
                _ => g.push(i..i + 1),
            }
        }
        g
    };
    let (ga, gb) = (groups(ta), groups(tb));
    let mut ops = Vec::new();
    for k in 0..ga.len().max(gb.len()) {
        let ra = ga.get(k).cloned().unwrap_or(ta.len()..ta.len());
        let rb = gb.get(k).cloned().unwrap_or(tb.len()..tb.len());
        for op in capture_diff_slices(Algorithm::Patience, &hashes(&ta[ra.clone()]), &hashes(&tb[rb.clone()])) {
            let (x, y) = (ra.start, rb.start);
            ops.push(match op {
                DiffOp::Equal { old_index, new_index, len } => DiffOp::Equal { old_index: old_index + x, new_index: new_index + y, len },
                DiffOp::Delete { old_index, old_len, new_index } => DiffOp::Delete { old_index: old_index + x, old_len, new_index: new_index + y },
                DiffOp::Insert { old_index, new_index, new_len } => DiffOp::Insert { old_index: old_index + x, new_index: new_index + y, new_len },
                DiffOp::Replace { old_index, old_len, new_index, new_len } => DiffOp::Replace { old_index: old_index + x, old_len, new_index: new_index + y, new_len },
            });
        }
    }
    ops
}

/// Tokens on each side that the word diff matched.
fn equal(ops: &[DiffOp], na: usize, nb: usize) -> (Vec<bool>, Vec<bool>, usize) {
    let (mut ea, mut eb, mut n) = (vec![false; na], vec![false; nb], 0);
    for op in ops {
        if let DiffOp::Equal { old_index, new_index, len } = *op {
            ea[old_index..old_index + len].fill(true);
            eb[new_index..new_index + len].fill(true);
            n += len;
        }
    }
    (ea, eb, n)
}

fn side(pc: &mut Pages, toks: &[Tok]) -> Result<Side> {
    let (mut spans, mut text) = (Vec::new(), String::new());
    for g in toks.chunk_by(|x, y| x.page == y.page) {
        let tp = pc.get(g[0].page)?;
        let (s, e) = (g[0].chars.start as usize, g[g.len() - 1].chars.end as usize);
        spans.push(Span { page: g[0].page as usize, chars: Some([s, e]), rects: tp.range_rects(s..e) });
        for w in tp.text_range(s..e).split_whitespace() {
            if text.len() >= TEXT_MAX {
                text.push('…');
                return Ok(Side { spans: rest_spans(pc, toks, spans)?, text });
            }
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(w);
        }
    }
    Ok(Side { spans, text })
}

/// The spans of the pages after the ones [`side`] stopped writing text in.
fn rest_spans(pc: &mut Pages, toks: &[Tok], mut spans: Vec<Span>) -> Result<Vec<Span>> {
    let done = spans.len();
    for g in toks.chunk_by(|x, y| x.page == y.page).skip(done) {
        let tp = pc.get(g[0].page)?;
        let (s, e) = (g[0].chars.start as usize, g[g.len() - 1].chars.end as usize);
        spans.push(Span { page: g[0].page as usize, chars: Some([s, e]), rects: tp.range_rects(s..e) });
    }
    Ok(spans)
}

fn grams(toks: &[Tok]) -> Vec<u64> {
    let mut g: Vec<u64> = toks
        .windows(4)
        .map(|w| {
            let mut h = FxHasher::default();
            w.iter().for_each(|t| h.write_u64(t.hash));
            h.finish()
        })
        .collect();
    g.sort_unstable();
    g.dedup();
    g
}

fn hunk(a: &Document, b: &Document, la: &Lines, lb: &Lines, h: &Hunk, o: &Options) -> Result<HunkOut> {
    let nb = lb.page_count();
    let at = b_page_before(lb, h.b.start, nb);
    let (mut pa, mut pb) = (Pages::new(a), Pages::new(b));
    let (xa, xb): (Vec<usize>, Vec<usize>) = (h.a.clone().collect(), h.b.clone().collect());
    let mut ta = tokens(&mut pa, la, &xa, o)?;
    let mut tb = tokens(&mut pb, lb, &xb, o)?;
    let mut ops = word_ops(&ta, &tb);
    let mut out = HunkOut::default();

    let (ea, eb, _) = equal(&ops, ta.len(), tb.len());
    out.whole_a = whole_pages(la, &h.a, &ta, &ea);
    out.whole_b = whole_pages(lb, &h.b, &tb, &eb);
    if !out.whole_a.is_empty() || !out.whole_b.is_empty() {
        ta = tokens(&mut pa, la, &rest(la, &h.a, &out.whole_a), o)?;
        tb = tokens(&mut pb, lb, &rest(lb, &h.b, &out.whole_b), o)?;
        ops = word_ops(&ta, &tb);
    }
    let page_grams = |l: &Lines, p: usize| {
        let mut g = l.hash[l.of_page(p)].to_vec();
        g.sort_unstable();
        g.dedup();
        g
    };
    for &p in &out.whole_a {
        out.cands.push(Cand { change: out.changes.len(), del: true, page: true, grams: page_grams(la, p) });
        out.changes.push(Some(Change { kind: Kind::Delete, on: Subject::Page, page: at, a: Some(page_side(a, p)), b: None, label: None, region: 0 }));
    }
    for &p in &out.whole_b {
        out.cands.push(Cand { change: out.changes.len(), del: false, page: true, grams: page_grams(lb, p) });
        out.changes.push(Some(Change { kind: Kind::Insert, on: Subject::Page, page: p, a: None, b: Some(page_side(b, p)), label: None, region: 0 }));
    }

    let text = |out: &mut HunkOut, kind: Kind, page: usize, x: &[Tok], y: &[Tok], pa: &mut Pages, pb: &mut Pages| -> Result<()> {
        let a = (!x.is_empty()).then(|| side(pa, x)).transpose()?;
        let b = (!y.is_empty()).then(|| side(pb, y)).transpose()?;
        let cand = match kind {
            Kind::Delete if x.len() >= MOVE_MIN_WORDS => Some((true, grams(x))),
            Kind::Insert if y.len() >= MOVE_MIN_WORDS => Some((false, grams(y))),
            _ => None,
        };
        if let Some((del, grams)) = cand {
            out.cands.push(Cand { change: out.changes.len(), del, page: false, grams });
        }
        out.changes.push(Some(Change { kind, on: Subject::Text, page, a, b, label: None, region: 0 }));
        Ok(())
    };
    let page_of = |t: &[Tok], i: usize| t.get(i.wrapping_sub(1)).or(t.get(i)).map_or(at, |t| t.page as usize);
    if ta.is_empty() && tb.is_empty() {
        return Ok(out);
    }
    if tb.is_empty() {
        text(&mut out, Kind::Delete, at, &ta, &[], &mut pa, &mut pb)?;
        return Ok(out);
    }
    if ta.is_empty() {
        text(&mut out, Kind::Insert, tb[0].page as usize, &[], &tb, &mut pa, &mut pb)?;
        return Ok(out);
    }
    let (_, _, eq) = equal(&ops, ta.len(), tb.len());
    let changed = 1.0 - (2 * eq) as f32 / (ta.len() + tb.len()) as f32;
    if changed > REWRITTEN {
        text(&mut out, Kind::Change, tb[0].page as usize, &ta, &tb, &mut pa, &mut pb)?;
        return Ok(out);
    }
    for op in &ops {
        match *op {
            DiffOp::Equal { .. } => {}
            DiffOp::Delete { old_index, old_len, new_index } => text(&mut out, Kind::Delete, page_of(&tb, new_index), &ta[old_index..old_index + old_len], &[], &mut pa, &mut pb)?,
            DiffOp::Insert { new_index, new_len, .. } => text(&mut out, Kind::Insert, tb[new_index].page as usize, &[], &tb[new_index..new_index + new_len], &mut pa, &mut pb)?,
            DiffOp::Replace { old_index, old_len, new_index, new_len } => {
                text(&mut out, Kind::Change, tb[new_index].page as usize, &ta[old_index..old_index + old_len], &tb[new_index..new_index + new_len], &mut pa, &mut pb)?
            }
        }
    }
    Ok(out)
}

/// Pairs deleted and inserted runs (and whole pages) sharing at least [`MOVE_SHARED`] of their
/// 4-grams (lines) as moves: the insertion becomes the move, the deletion goes. Deletions in
/// delivery order, each with its best insertion; ties go to the earlier.
fn moves(held: &mut [HunkOut]) {
    let mut ins: Vec<(usize, usize)> = Vec::new();
    let mut index: FxHashMap<(bool, u64), Vec<usize>> = FxHashMap::default();
    let mut dels = Vec::new();
    for (h, out) in held.iter().enumerate() {
        for (c, cand) in out.cands.iter().enumerate() {
            if cand.del {
                dels.push((h, c));
            } else {
                for &g in &cand.grams {
                    index.entry((cand.page, g)).or_default().push(ins.len());
                }
                ins.push((h, c));
            }
        }
    }
    let mut used = vec![false; ins.len()];
    for (h, c) in dels {
        let best = {
            let cand = &held[h].cands[c];
            let mut shared: FxHashMap<usize, u32> = FxHashMap::default();
            for &g in &cand.grams {
                for &id in index.get(&(cand.page, g)).into_iter().flatten() {
                    if !used[id] {
                        *shared.entry(id).or_default() += 1;
                    }
                }
            }
            shared
                .into_iter()
                .map(|(id, n)| (n as f32 / cand.grams.len().max(held[ins[id].0].cands[ins[id].1].grams.len()) as f32, id))
                .filter(|&(s, _)| s >= MOVE_SHARED)
                .max_by(|x, y| x.0.total_cmp(&y.0).then(y.1.cmp(&x.1)))
        };
        let Some((_, id)) = best else { continue };
        used[id] = true;
        let gone = held[h].changes[held[h].cands[c].change].take();
        let (ih, ic) = ins[id];
        let i = held[ih].cands[ic].change;
        if let (Some(gone), Some(m)) = (gone, held[ih].changes[i].as_mut()) {
            m.kind = Kind::Move;
            m.a = gone.a;
        }
    }
}
