//! Comparing two documents: what changed from an old one (A, the left pane) to a new one (B).
//! UI-free; the desktop app and `darkline diff` read the same [`Diff`].
//!
//! - **Text first.** Every line of both documents, hashed, goes through one patience diff, so an
//!   inserted page or a reflowed paragraph shifts nothing after it. Inside each changed stretch
//!   (a hunk) the words are diffed again, so only the words that changed are marked; a hunk that
//!   is mostly new is one rewritten block ([`REWRITTEN`]). A page none of whose words match is
//!   inserted or deleted whole, and deleted and inserted runs sharing most of their word 4-grams
//!   are one moved block ([`MOVE_SHARED`]).
//! - **Pixels where text can't tell:** page pairs with little text on both sides (scans,
//!   drawings) are rendered at 72 dpi in grey and compared with a one-pixel tolerance, the words
//!   already marked masked out ([`visual`]).
//! - **Form values** (on by default) and **annotations** (off) are compared as data the caller
//!   reads ([`Data`]; `reader_ops` reads them from the file).
//!
//! It runs on worker threads, nearest the page in view first, and delivers each aligned region's
//! changes once, final, through [`Event`]s. No deadlines: the result and the order of events
//! depend only on the documents and the options. Memory: 24 bytes a line for the alignment;
//! words are read again only for the pages a hunk touches.

mod data;
mod text;
pub mod visual;

use crate::{CancelToken, Document, Error, Rect, Result};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use crate::par::Instant;

/// Pages with fewer words than this on both sides are compared by their pixels.
pub const MIN_TEXT_WORDS: usize = 20;

/// A hunk in which more than this share of the words changed is marked as one rewritten block,
/// not word by word (the confetti guard). Measured on five corpus books (1,977 paragraph
/// pairs): two unrelated paragraphs leave
/// at least 0.68 of their words changed (1st percentile 0.82, median 0.92); a paragraph with
/// 40% of its words edited at most 0.34, with half of them 0.39. So past 0.4 is a rewrite.
pub const REWRITTEN: f32 = 0.4;

/// Moved blocks: a deleted and an inserted run, each at least this many words, ...
pub const MOVE_MIN_WORDS: usize = 8;
/// ... that share at least this share of their word 4-grams (of the larger run's).
pub const MOVE_SHARED: f32 = 0.8;

/// A hunk with more words than this on a side is split at page boundaries and its pages paired
/// in order, so one huge rewrite can't make the word diff quadratic.
pub const HUNK_MAX_WORDS: usize = 50_000;

/// A change's text is cut at this many characters (its character ranges stay exact).
pub const TEXT_MAX: usize = 2_000;

#[derive(Clone, Debug)]
pub struct Options {
    pub ignore_case: bool,
    /// Compare letters, digits and spaces only.
    pub ignore_punctuation: bool,
    /// Compare pages with little text by their pixels.
    pub graphics: bool,
    pub forms: bool,
    pub annotations: bool,
    /// Worker threads (0: one per core, at most 16).
    pub threads: usize,
    /// The page of B in view: work starts there and goes outward.
    pub view: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self { ignore_case: false, ignore_punctuation: false, graphics: true, forms: true, annotations: false, threads: 0, view: 0 }
    }
}

/// What a side brings beyond its pages' content, read by the caller.
#[derive(Clone, Debug, Default)]
pub struct Data {
    pub forms: Vec<FormValue>,
    /// Markup and other annotations (not widgets or popups).
    pub annotations: Vec<Annotation>,
}

/// A form field's value, by full name.
#[derive(Clone, Debug, PartialEq)]
pub struct FormValue {
    pub name: String,
    pub value: String,
    /// Where it shows: page (from 0) and rectangle in page space.
    pub widgets: Vec<(usize, Rect)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Annotation {
    /// From 0.
    pub page: usize,
    pub subtype: String,
    pub rect: Rect,
    pub contents: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// Only in B.
    Insert,
    /// Only in A.
    Delete,
    /// In both, different.
    Change,
    /// In both, somewhere else.
    Move,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Insert => "insert",
            Kind::Delete => "delete",
            Kind::Change => "change",
            Kind::Move => "move",
        }
    }
}

/// What changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Subject {
    Text,
    /// A whole page (inserted, deleted, moved, or its size changed).
    Page,
    Graphic,
    Form,
    Annotation,
}

impl Subject {
    pub fn name(self) -> &'static str {
        match self {
            Subject::Text => "text",
            Subject::Page => "page",
            Subject::Graphic => "graphic",
            Subject::Form => "form",
            Subject::Annotation => "annotation",
        }
    }
}

/// A change's place on one page.
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    /// From 0.
    pub page: usize,
    /// Characters of the page's [`crate::TextPage`], for text.
    pub chars: Option<[usize; 2]>,
    /// Page space.
    pub rects: Vec<Rect>,
}

/// A change on one side: where, and the words (or the field's value, the annotation's contents).
#[derive(Clone, Debug, PartialEq)]
pub struct Side {
    pub spans: Vec<Span>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub kind: Kind,
    pub on: Subject,
    /// The page of B where it shows (for a deletion, where the deleted content was), from 0.
    pub page: usize,
    pub a: Option<Side>,
    pub b: Option<Side>,
    /// The form field's full name, the annotation's type, or what of a page changed.
    pub label: Option<String>,
    /// The region it was delivered with ([`Event::Region`]).
    pub region: usize,
}

/// Pages side by side: both, or a page only one side has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PagePair {
    pub a: Option<usize>,
    pub b: Option<usize>,
}

/// The top of a matched line on each side, as (page, y in points): scrolling keeps these level,
/// in between linearly. Each run of matched lines gives its first and last line per page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub a: (usize, f32),
    pub b: (usize, f32),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Alignment {
    /// Every page of both documents once, in order on both sides.
    pub pages: Vec<PagePair>,
    pub anchors: Vec<Anchor>,
    pub lines_a: usize,
    pub lines_b: usize,
    pub lines_matched: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub identical: bool,
    pub inserts: usize,
    pub deletes: usize,
    pub changes: usize,
    pub moves: usize,
    pub text: usize,
    pub pages: usize,
    pub graphics: usize,
    pub forms: usize,
    pub annotations: usize,
}

/// Milliseconds from the start of [`compare`] to each stage's end.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timings {
    pub extracted: f64,
    pub aligned: f64,
    /// The first region delivered (none: no changes).
    pub first_region: Option<f64>,
    pub text: f64,
    pub graphics: f64,
    pub done: f64,
    /// Page pairs compared by pixels.
    pub graphic_pages: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Diff {
    pub alignment: Alignment,
    /// In order of B's pages.
    pub changes: Vec<Change>,
    pub summary: Summary,
    pub timings: Timings,
}

pub enum Event<'a> {
    /// The documents are aligned: content sync can start.
    Aligned(&'a Alignment),
    /// One region's changes, final: a hunk of text, a page pair's pixels, or the data.
    Region { region: usize, changes: &'a [Change] },
    /// Work done of `total`: pages extracted, then page pairs compared by pixels.
    Progress { done: usize, total: usize },
}

/// Compares `a` (old) with `b` (new). Returns [`crate::ErrorKind::Cancelled`] once `cancel` is set.
pub fn compare(a: &Document, b: &Document, data_a: &Data, data_b: &Data, o: &Options, cancel: &CancelToken, mut on: impl FnMut(Event<'_>)) -> Result<Diff> {
    let t0 = Instant::now();
    let ms = || t0.elapsed().as_secs_f64() * 1000.0;
    let threads = if o.threads > 0 { o.threads } else { std::thread::available_parallelism().map_or(4, |n| n.get()).min(16) };
    let mut timings = Timings::default();
    let (la, lb) = text::extract(a, b, o, threads, cancel, &mut |done, total| on(Event::Progress { done, total }))?;
    timings.extracted = ms();
    let aligned = text::align(&la, &lb);
    timings.aligned = ms();
    on(Event::Aligned(&aligned.alignment));

    let mut out = Out { changes: Vec::new(), regions: 0, first: None, t0 };
    // A changed field's value shows in its widgets as page text and pixels too: the field's change
    // stands for them.
    let data = data::compare_data(a, b, &aligned.alignment, data_a, data_b, o);
    let fields: Vec<&Change> = data.iter().filter(|c| c.on == Subject::Form).collect();
    let whole = text::changes(a, b, &la, &lb, &aligned, o, threads, cancel, &mut |mut cs| {
        cs.retain(|c| !in_fields(c, &fields));
        out.deliver(cs, &mut on)
    })?;
    timings.text = ms();
    if o.graphics {
        let mut marked = out.changes.clone();
        marked.extend(fields.iter().map(|&c| c.clone()));
        timings.graphic_pages = data::graphics(a, b, &la, &lb, &aligned.alignment, &whole, &marked, o, threads, cancel, &mut |cs, done, total| {
            out.deliver(cs, &mut on);
            on(Event::Progress { done, total });
        })?;
    }
    timings.graphics = ms();
    out.deliver(data, &mut on);
    if cancel.is_cancelled() {
        return Err(Error::cancelled());
    }
    let mut changes = out.changes;
    changes.sort_by_key(|c| (c.page, c.on, c.region));
    let summary = summarize(&changes);
    timings.first_region = out.first;
    timings.done = ms();
    Ok(Diff { alignment: aligned.alignment, changes, summary, timings })
}

/// Whether a text change lies within the widgets of changed form fields, on each of its sides.
fn in_fields(c: &Change, fields: &[&Change]) -> bool {
    let side = |s: &Option<Side>, of: fn(&Change) -> &Option<Side>| {
        s.iter().flat_map(|s| &s.spans).all(|sp| {
            sp.rects.iter().all(|r| {
                let centre = r.center();
                fields.iter().flat_map(|f| of(f).iter().flat_map(|s| &s.spans)).any(|w| w.page == sp.page && w.rects.iter().any(|w| w.inflate(1.0, 1.0).contains(centre)))
            })
        })
    };
    c.on == Subject::Text && !fields.is_empty() && side(&c.a, |f| &f.a) && side(&c.b, |f| &f.b)
}

struct Out {
    changes: Vec<Change>,
    regions: usize,
    first: Option<f64>,
    t0: Instant,
}

impl Out {
    fn deliver(&mut self, mut cs: Vec<Change>, on: &mut impl FnMut(Event<'_>)) {
        if cs.is_empty() {
            return;
        }
        let region = self.regions;
        self.regions += 1;
        for c in &mut cs {
            c.region = region;
        }
        let t0 = self.t0;
        self.first.get_or_insert_with(|| t0.elapsed().as_secs_f64() * 1000.0);
        let start = self.changes.len();
        self.changes.extend(cs);
        on(Event::Region { region, changes: &self.changes[start..] });
    }
}

fn summarize(cs: &[Change]) -> Summary {
    let mut s = Summary { identical: cs.is_empty(), ..Default::default() };
    for c in cs {
        *match c.kind {
            Kind::Insert => &mut s.inserts,
            Kind::Delete => &mut s.deletes,
            Kind::Change => &mut s.changes,
            Kind::Move => &mut s.moves,
        } += 1;
        *match c.on {
            Subject::Text => &mut s.text,
            Subject::Page => &mut s.pages,
            Subject::Graphic => &mut s.graphics,
            Subject::Form => &mut s.forms,
            Subject::Annotation => &mut s.annotations,
        } += 1;
    }
    s
}

/// Runs `work` for items `0..n` on `threads` workers, taken in index order, handing each result
/// to `got` on the calling thread as it arrives. Stops at the first error or at `cancel`.
fn pool<T: Send>(n: usize, threads: usize, cancel: &CancelToken, work: impl Fn(usize) -> Result<T> + Sync, mut got: impl FnMut(usize, T)) -> Result<()> {
    if n == 0 {
        return Ok(());
    }
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let r = crate::par::scope(|s| {
        let (tx, rx) = mpsc::channel::<(usize, Result<T>)>();
        for _ in 0..threads.clamp(1, n) {
            let (tx, next, stop, work) = (tx.clone(), &next, &stop, &work);
            s.spawn(move || {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= n || stop.load(Ordering::Relaxed) || cancel.is_cancelled() {
                        break;
                    }
                    if tx.send((i, work(i))).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        for (i, r) in rx {
            match r {
                Ok(v) => got(i, v),
                Err(e) => {
                    stop.store(true, Ordering::Relaxed);
                    return Err(e);
                }
            }
        }
        Ok(())
    });
    if r.is_ok() && cancel.is_cancelled() {
        return Err(Error::cancelled());
    }
    r
}

/// Hands on results that arrive in any order in index order.
struct InOrder<T> {
    next: usize,
    pending: std::collections::BTreeMap<usize, T>,
}

impl<T> InOrder<T> {
    fn new() -> Self {
        Self { next: 0, pending: Default::default() }
    }
    fn push(&mut self, i: usize, v: T, mut ready: impl FnMut(T)) {
        self.pending.insert(i, v);
        while let Some(v) = self.pending.remove(&self.next) {
            self.next += 1;
            ready(v);
        }
    }
}
