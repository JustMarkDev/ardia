//! Replacing matches' text in place, as the person's own editing would: one definition for the
//! agents' `content` replace` (reader-mcp), the desktop's and the browser's find bar and the phones'
//! find bars (the C interface's `reader_edit_replace`).
//!
//! In a block edited as a paragraph, the paragraph is set anew with its matches replaced
//! (`Op::EditBlock`, reflowed and checked as typing it is); elsewhere a match is replaced in its run
//! (`Op::EditText`: the run's glyphs kept but the changed ones), unless another run continues its
//! words on the line, which a different length would leave a gap before or run into, or the new
//! text would reach a run further along the line. A block's or a run's matches are one edit, made
//! from the page's foot up, so an edit pushing text down never moves a match still to come. A match
//! that can't be replaced cleanly is refused, saying why, with its kind.

use crate::{Pass, text_blocks};
use reader_core::{CancelToken, Document, Result, TextPage};
use reader_ops::edit::text::{self, Grow, Run, Setting};
use reader_ops::edit::{EditDoc, Op, OpResult, PageGeom};
use std::collections::BTreeMap;

/// The most matches one replace takes.
pub const MOST: usize = 2000;

/// A match to replace: its page, its caret range there and its rectangles (page space, a line a
/// rectangle), as search resolves them.
#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    pub page: usize,
    pub start: usize,
    pub end: usize,
    pub rects: Vec<[f64; 4]>,
}

/// Why a match wasn't replaced, in kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Its line would change: a run continues its words, or the new text would reach one.
    Layout,
    /// It runs over more than one line.
    Lines,
    /// It runs over several runs (styles, fonts).
    Styles,
    /// Its text can't be edited yet (turned, right to left, an unusual font).
    Text,
    Other,
}

impl Refused {
    /// Its name in answers: layout, lines, styles, text or other.
    pub fn name(self) -> &'static str {
        match self {
            Refused::Layout => "layout",
            Refused::Lines => "lines",
            Refused::Styles => "styles",
            Refused::Text => "text",
            Refused::Other => "other",
        }
    }
}

/// A match not replaced: its place in the matches given, its kind and why.
#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    pub index: usize,
    pub kind: Refused,
    pub reason: String,
}

/// What a replace did: how many matches it replaced, those it refused (in the order it came to
/// them) and how each edit was set (its page, and the fonts it fell back on).
#[derive(Default)]
pub struct Replaced {
    pub replaced: usize,
    pub refused: Vec<Refusal>,
    pub settings: Vec<(usize, Setting)>,
}

/// A match to replace, with its place in the matches given and its text.
type Named<'a> = (usize, &'a Match, String);

/// Byte ranges of a run's text to replace, each with its match's place.
type Spans = Vec<(usize, usize, usize)>;

/// What an edit replaced: how many matches, those refused, and how it was set.
type Edited = (usize, Vec<Refusal>, Option<Setting>);

/// Each of `hits` (on `view`, the document as `d` reads now) replaced with `with`, applied to `d`
/// an edit at a time. An error reading a page stops it; the edits made before stay applied.
pub fn replace(d: &mut EditDoc, view: &Document, hits: &[Match], with: &str, cancel: &CancelToken) -> Result<Replaced> {
    let pass = Pass::sample(view, cancel)?;
    let mut done = Replaced::default();
    let mut pages: Vec<usize> = hits.iter().map(|h| h.page).collect();
    pages.dedup();
    for page in pages {
        let tp = view.text_page(page)?;
        let found = text_blocks(view, page, &pass, cancel)?;
        let lines: Vec<(Vec<[f64; 4]>, Option<String>)> = found.iter().map(|b| (b.lines.iter().map(|l| rect64(&l.rect)).collect(), b.line_only().map(str::to_string))).collect();
        let blocks = text::page_blocks(d, page, lines, &[])?;
        // Each match's unit: its paragraph (a block's index), or its line (its top), its runs
        // edited together (their matches' places read before any of them changes).
        let mut units: Vec<(f64, Option<usize>, Vec<Named>)> = Vec::new();
        for (i, h) in hits.iter().enumerate().filter(|(_, h)| h.page == page) {
            let t = tp.text_range(h.start..h.end);
            let within = found.iter().position(|b| b.lines.first().zip(b.lines.last()).is_some_and(|(f, l)| f.chars.start <= h.start && h.end <= l.chars.end));
            let block = within.filter(|&k| blocks[k].why.is_none());
            let top = block.map_or(h.rects.first().map_or(0.0, |r| r[1]), |k| blocks[k].rect[1]);
            match units.iter_mut().find(|u| u.1 == block && (block.is_some() || (u.0 - top).abs() < 1.0)) {
                Some(u) => u.2.push((i, h, t)),
                None => units.push((top, block, vec![(i, h, t)])),
            }
        }
        units.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, block, list) in units {
            let r = match block {
                Some(k) => in_block(d, page, &blocks[k].lines, found[k].lines[0].chars.start, &tp, &list, with),
                None => in_runs(d, page, &list, with),
            };
            for (n, refusals, setting) in r {
                done.replaced += n;
                done.refused.extend(refusals);
                done.settings.extend(setting.map(|s| (page, s)));
            }
        }
    }
    Ok(done)
}

/// A paragraph's matches replaced in one edit of block `lines`, whose text starts at caret
/// `start` of `tp`.
fn in_block(d: &mut EditDoc, page: usize, lines: &[[f64; 4]], start: usize, tp: &TextPage, list: &[Named], with: &str) -> Vec<Edited> {
    let refuse = |why: String| vec![(0, list.iter().map(|(i, _, _)| Refusal { index: *i, kind: Refused::Other, reason: why.clone() }).collect(), None)];
    let old = match text::block_text(d, page, lines) {
        Ok(t) => t,
        Err(e) => return refuse(e.to_string()),
    };
    // The paragraph's text without the soft hyphens its line breaks split words with (the
    // page's text joins those words), and each byte's place in it.
    let mut plain = String::new();
    let mut at = Vec::new();
    for (i, c) in old.char_indices().filter(|(_, c)| *c != '\u{AD}') {
        plain.push(c);
        at.extend(i..i + c.len_utf8());
    }
    let mut ranges = Vec::new();
    for (i, h, t) in list {
        // The match is its text's nth time in the paragraph, as many times as before it.
        let t = t.replace('\n', " ");
        let nth = tp.text_range(start..h.start).replace('\n', " ").matches(t.as_str()).count();
        match plain.match_indices(t.as_str()).nth(nth) {
            Some((k, _)) => ranges.push((at[k], at[k + t.len() - 1] + 1, *i)),
            None => return refuse("its paragraph's text reads differently from the page's text there".into()),
        }
    }
    ranges.sort_by_key(|r| std::cmp::Reverse(r.0));
    ranges.dedup_by_key(|r| r.0);
    let mut new = old;
    for (a, b, _) in &ranges {
        new.replace_range(*a..*b, with);
    }
    match d.apply(Op::EditBlock { page, lines: lines.to_vec(), text: new, grow: Grow::Push }) {
        Ok(OpResult::Text(s)) => vec![(ranges.len(), Vec::new(), Some(s))],
        Ok(_) => vec![(ranges.len(), Vec::new(), None)],
        Err(e) => refuse(e.to_string()),
    }
}

/// Matches outside a paragraph replaced in their runs, a run's in one edit, from the page's last
/// run (an edit may add runs after its own).
fn in_runs(d: &mut EditDoc, page: usize, list: &[Named], with: &str) -> Vec<Edited> {
    let runs = match text::runs(d, page) {
        Ok(r) => r,
        Err(e) => return vec![(0, list.iter().map(|(i, _, _)| Refusal { index: *i, kind: Refused::Other, reason: e.to_string() }).collect(), None)],
    };
    // The way the page's text runs: rightwards, or on a page turned a quarter or half turn, down,
    // left or up it.
    let dir = match d.page(page) {
        Ok(r) => direction(PageGeom::of(d, r).rotate),
        Err(_) => (1.0, 0.0),
    };
    let mut edits: BTreeMap<usize, (String, Spans)> = Default::default();
    let mut refused = Vec::new();
    for (i, h, t) in list {
        match run_of(&runs, &h.rects, t, dir) {
            Ok((run, at)) => {
                let e = edits.entry(run.index).or_insert_with(|| (run.text.clone(), Vec::new()));
                if !e.1.iter().any(|(a, b, _)| at < *b && at + t.len() > *a) {
                    e.1.push((at, at + t.len(), *i));
                }
            }
            Err((kind, reason)) => refused.push(Refusal { index: *i, kind, reason }),
        }
    }
    let mut out = vec![(0, refused, None)];
    for (index, (old, mut ranges)) in edits.into_iter().rev() {
        ranges.sort_by_key(|r| std::cmp::Reverse(r.0));
        let old_len = old.chars().count();
        let mut new = old;
        for (a, b, _) in &ranges {
            new.replace_range(*a..*b, with);
        }
        // A run's matches are one edit: where what it would say can't keep the line as it is,
        // none of them is replaced.
        if let Some(run) = runs.iter().find(|r| r.index == index)
            && let Some(why) = breaks(&runs, run, old_len, new.chars().count(), dir)
        {
            out.push((0, ranges.into_iter().map(|(_, _, i)| Refusal { index: i, kind: Refused::Layout, reason: why.to_string() }).collect(), None));
            continue;
        }
        match d.apply(Op::EditText { page, index, text: new, font: None }) {
            Ok(OpResult::Text(s)) => out.push((ranges.len(), Vec::new(), Some(s))),
            Ok(_) => out.push((ranges.len(), Vec::new(), None)),
            Err(e) => out.push((0, ranges.into_iter().map(|(_, _, i)| Refusal { index: i, kind: Refused::Other, reason: e.to_string() }).collect(), None)),
        }
    }
    out
}

/// The way text runs on page `rotate`d this much: a unit vector in page space (rightwards, or
/// down, leftwards or up the page a quarter or half turn puts it).
fn direction(rotate: i32) -> (f64, f64) {
    match rotate {
        90 => (0.0, 1.0),
        180 => (-1.0, 0.0),
        270 => (0.0, -1.0),
        _ => (1.0, 0.0),
    }
}

/// How far along `dir` a page-space box reaches: its lowest and highest.
fn span(r: &[f64; 4], dir: (f64, f64)) -> (f64, f64) {
    let a = r[0] * dir.0 + r[1] * dir.1;
    let b = r[2] * dir.0 + r[3] * dir.1;
    (a.min(b), a.max(b))
}

/// The gap, in ems of a run's size, within which the run after it continues its words: a word
/// space is about a third of an em, and a borderless table's cells split where their words are
/// wider apart than this (`tables::stream`). Further off, another run on the line is another thing
/// (a column, a table's cell, a signature), which a change of length doesn't pull apart or run
/// into unless the text actually reaches it.
const WORDS: f64 = 1.2;

/// Why run `run` of `runs`, set from `old` characters to `new` along `dir`, can't keep its line
/// as it is: the run after it continues its words, which a different length would leave a gap
/// before or run into; or, further along the line, the new text would reach that run. Its glyphs
/// are taken evenly spaced (as [`run_of`] places them), so an em is kept clear: a proportional
/// face's characters can be wider than the run's average.
fn breaks(runs: &[Run], run: &Run, old: usize, new: usize, dir: (f64, f64)) -> Option<&'static str> {
    if old == new {
        return None;
    }
    let perp = (-dir.1, dir.0);
    let (lo, hi) = span(&run.rect, dir);
    let (rlo, rhi) = span(&run.rect, perp);
    let em = run.size.max(1.0);
    let next = runs
        .iter()
        .filter(|x| x.index != run.index && !x.text.trim().is_empty())
        .filter(|x| {
            let (xlo, _) = span(&x.rect, dir);
            let (xclo, xchi) = span(&x.rect, perp);
            let v = xchi.min(rhi) - xclo.max(rlo);
            v > 0.5 * (xchi - xclo).min(rhi - rlo) && xlo >= hi - 1.0
        })
        .min_by(|a, b| span(&a.rect, dir).0.total_cmp(&span(&b.rect, dir).0))?;
    let (next_lo, _) = span(&next.rect, dir);
    if next_lo - hi < WORDS * em {
        return Some("the text after it on its line is another run of its words, which a different length would leave a gap before or run into; this line is edited a run at a time (content edit_text)");
    }
    let grown = (hi - lo) * new as f64 / old.max(1) as f64;
    (lo + grown > next_lo - em).then_some("a longer text would reach the run after it on its line; this line is edited a run at a time (content edit_text)")
}

/// The run holding all of a match (its `rects`, its text `t`), and where `t` starts in its text;
/// else why it can't be replaced there, with its kind.
fn run_of<'a>(runs: &'a [Run], rects: &[[f64; 4]], t: &str, dir: (f64, f64)) -> std::result::Result<(&'a Run, usize), (Refused, String)> {
    let [r] = rects else { return Err((Refused::Lines, "it runs over more than one line".into())) };
    let on = |a: &[f64; 4]| {
        let v = a[3].min(r[3]) - a[1].max(r[1]);
        let h = a[2].min(r[2]) - a[0].max(r[0]);
        v > 0.5 * (a[3] - a[1]).min(r[3] - r[1]) && h > 0.0
    };
    let under: Vec<&Run> = runs.iter().filter(|x| !x.text.trim().is_empty() && on(&x.rect)).collect();
    let Some(run) = under.iter().copied().find(|x| x.text.contains(t)) else {
        return Err(match under.len() {
            0 => (Refused::Other, "no text run of the page's content holds it (it may be an OCR layer's or a form's)".into()),
            1 => (Refused::Other, "its run's text reads differently from the page's text there".into()),
            n => (Refused::Styles, format!("it runs over {n} text runs; content edit_text changes them one at a time")),
        });
    };
    if let Some(why) = &run.blocked {
        return Err((Refused::Text, why.clone()));
    }
    // Where in the run: the occurrence nearest the match's start, the run's glyphs taken as
    // evenly spaced along its line (which runs down, left or up the page when it's turned).
    let chars = run.text.chars().count().max(1) as f64;
    let (lo, hi) = span(&run.rect, dir);
    let (start, _) = span(r, dir);
    let x = |at: usize| lo + (hi - lo) * run.text[..at].chars().count() as f64 / chars;
    let at = run.text.match_indices(t).map(|(i, _)| i).min_by(|a, b| (x(*a) - start).abs().total_cmp(&(x(*b) - start).abs())).unwrap_or(0);
    Ok((run, at))
}

fn rect64(r: &reader_core::Rect) -> [f64; 4] {
    [r.x0 as f64, r.y0 as f64, r.x1 as f64, r.y1 as f64]
}
