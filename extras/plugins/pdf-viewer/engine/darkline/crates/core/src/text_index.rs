//! The text index: every page's search text, compact and bounded, so a document is searched
//! without interpreting its pages again.
//!
//! - **What it holds:** per page, the normalised, lower-cased search text as UTF-8 plus a short
//!   list of case exceptions (`search::PageText`): about 1.05 bytes per character for Latin
//!   text, 3 for CJK, and ~100 bytes of overhead per page. No glyph boxes: a hit's caret range and
//!   rectangles are recomputed from the page's text layer only when the hit is shown
//!   (`Document::resolve_matches`).
//! - **Budget:** a byte cap per document (`DEFAULT_BUDGET`, 128 MiB: ~120 M characters, about
//!   30,000 dense pages). Pages past it are not kept: searches extract them again in parallel and
//!   keep only their hit offsets.
//! - **Built lazily:** pages enter the index when a search extracts them, and a background build
//!   (low-priority threads, outward from a page) fills in the rest.
//! - **Searches** run on all cores in chunks claimed in search order (outward or forward from the
//!   current page) and deliver hits in that order; a query that narrows an earlier one (typing
//!   one more letter) only re-checks the earlier query's hit pages.

use crate::document::Document;
use crate::error::{Error, Result};
use crate::render::CancelToken;
use crate::search::{PageText, Query, Scratch, TextMatch, pages_from, pages_outward};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use crate::par::Instant;
use std::time::Duration;

/// Default byte budget for one document's index.
pub const DEFAULT_BUDGET: usize = 128 << 20;

/// Bytes counted per indexed page beyond its text: the shared pointer, the struct and two heap
/// blocks' allocator headers.
const PAGE_OVERHEAD: usize = 96;

/// Earlier queries remembered for narrowing.
const MEMOS: usize = 8;

static DEFAULT: AtomicUsize = AtomicUsize::new(DEFAULT_BUDGET);

/// Set the index budget for documents opened from now on (bytes).
pub fn set_default_text_index_budget(bytes: usize) {
    DEFAULT.store(bytes, Ordering::Relaxed);
}

/// The order pages are searched and hits delivered in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchOrder {
    /// From the start page to the end, then from the first page back to it ("next match").
    #[default]
    Forward,
    /// The start page, then the pages after and before it alternately.
    Outward,
}

/// What to search. `FindRequest::new(query)` searches the whole document forward from page 0.
#[derive(Clone, Debug)]
pub struct FindRequest {
    pub query: Query,
    /// The page to start at (usually the one on screen).
    pub start: usize,
    pub order: SearchOrder,
    /// Only these pages, in this order (overrides `start` and `order`).
    pub pages: Option<Vec<usize>>,
    /// Matches delivered with their offsets; past this, pages report only their count
    /// (`Document::find_on_page` gets their matches later).
    pub max_matches: usize,
    /// Worker threads (0: one per core, at most 16).
    pub threads: usize,
    /// Start the background index build if it hasn't started (the app wants this; a one-shot
    /// command doesn't).
    pub build_index: bool,
}

impl FindRequest {
    pub fn new(query: Query) -> Self {
        // Past 100,000 offsets pages report only their count: a one-letter query on 17,000 pages
        // (3 M hits) would otherwise hold 24 MB of offsets.
        Self { query, start: 0, order: SearchOrder::Forward, pages: None, max_matches: 100_000, threads: 0, build_index: true }
    }
}

/// One page's matches, in reading order.
#[derive(Clone, Debug, PartialEq)]
pub struct PageMatches {
    pub page: usize,
    /// Matches on the page.
    pub count: usize,
    /// Their offsets; fewer than `count` (maybe none) once the search passed `max_matches`.
    pub matches: Vec<TextMatch>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FindProgress {
    /// Pages searched and delivered so far, and pages to search.
    pub pages_searched: usize,
    pub pages_total: usize,
    pub hits: usize,
    pub pages_with_hits: usize,
}

#[derive(Debug)]
pub enum FindEvent {
    /// A page with matches, in search order.
    Page(PageMatches),
    /// How far the search is (at most every few milliseconds, and once at the end).
    Progress(FindProgress),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FindSummary {
    pub progress: FindProgress,
    /// Pages skipped because an earlier query this one narrows had no match there.
    pub pages_skipped: usize,
    /// Pages that had to be interpreted (not in the index).
    pub pages_extracted: usize,
    pub elapsed: Duration,
}

struct Memo {
    query: Query,
    generation: u64,
    searched: Box<[AtomicU64]>,
    hit: Box<[AtomicU64]>,
}

fn bits(n: usize) -> Box<[AtomicU64]> {
    (0..n.div_ceil(64)).map(|_| AtomicU64::new(0)).collect()
}

fn get(b: &[AtomicU64], i: usize) -> bool {
    b[i / 64].load(Ordering::Acquire) & (1 << (i % 64)) != 0
}

fn set(b: &[AtomicU64], i: usize) {
    b[i / 64].fetch_or(1 << (i % 64), Ordering::Release);
}

pub(crate) struct TextIndex {
    pages: Box<[Mutex<Option<Arc<PageText>>>]>,
    /// Text length + 1 per indexed page (0: not indexed), to plan chunks without locking.
    lens: Box<[AtomicU32]>,
    /// Pages a search or the build is extracting or has extracted, so the build skips them.
    claimed: Box<[AtomicU64]>,
    bytes: AtomicUsize,
    budget: AtomicUsize,
    #[cfg_attr(not(feature = "threads"), allow(dead_code, reason = "the background index build is threads only"))]
    full: AtomicBool,
    /// Bumped whenever a page's text changes (OCR), which makes memos stale.
    generation: AtomicU64,
    memos: Mutex<VecDeque<Arc<Memo>>>,
    #[cfg_attr(not(feature = "threads"), allow(dead_code, reason = "the background index build is threads only"))]
    build_started: AtomicBool,
    #[cfg_attr(not(feature = "threads"), allow(dead_code, reason = "the background index build is threads only"))]
    build_cancel: CancelToken,
    #[cfg_attr(not(feature = "threads"), allow(dead_code, reason = "the background index build is threads only"))]
    building: Arc<AtomicUsize>,
}

impl TextIndex {
    pub fn new(pages: usize) -> Self {
        Self {
            pages: (0..pages).map(|_| Mutex::new(None)).collect(),
            lens: (0..pages).map(|_| AtomicU32::new(0)).collect(),
            claimed: bits(pages),
            bytes: AtomicUsize::new(0),
            budget: AtomicUsize::new(DEFAULT.load(Ordering::Relaxed)),
            full: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            memos: Mutex::new(VecDeque::new()),
            build_started: AtomicBool::new(false),
            build_cancel: CancelToken::new(),
            building: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub fn budget(&self) -> usize {
        self.budget.load(Ordering::Relaxed)
    }

    pub fn set_budget(&self, bytes: usize) {
        self.budget.store(bytes, Ordering::Relaxed);
        if self.bytes.load(Ordering::Relaxed) > bytes {
            // Shrinking: drop pages from the end until it fits.
            for slot in self.pages.iter().rev() {
                if self.bytes.load(Ordering::Relaxed) <= bytes {
                    break;
                }
                if let Some(pt) = slot.lock().unwrap().take() {
                    self.forget(&pt);
                }
            }
            for (i, l) in self.lens.iter().enumerate() {
                if self.pages[i].lock().unwrap().is_none() {
                    l.store(0, Ordering::Relaxed);
                }
            }
            self.full.store(true, Ordering::Relaxed);
        }
    }

    pub fn page(&self, page: usize) -> Option<Arc<PageText>> {
        self.pages.get(page)?.lock().unwrap().clone()
    }

    fn insert(&self, page: usize, pt: Arc<PageText>) {
        let size = pt.bytes() + PAGE_OVERHEAD;
        let budget = self.budget.load(Ordering::Relaxed);
        // Reserve first so concurrent inserts can't overshoot.
        if self.bytes.fetch_add(size, Ordering::Relaxed) + size > budget {
            self.bytes.fetch_sub(size, Ordering::Relaxed);
            self.full.store(true, Ordering::Relaxed);
            return;
        }
        let mut slot = self.pages[page].lock().unwrap();
        self.lens[page].store(pt.text.len() as u32 + 1, Ordering::Relaxed);
        if let Some(old) = slot.replace(pt) {
            self.forget(&old);
        }
    }

    /// Account for a page leaving the index.
    fn forget(&self, pt: &PageText) {
        self.bytes.fetch_sub(pt.bytes() + PAGE_OVERHEAD, Ordering::Relaxed);
    }

    /// The page's text changed (OCR words arrived): forget it and every query memo.
    pub fn invalidate(&self, page: usize) {
        if let Some(slot) = self.pages.get(page)
            && let Some(old) = slot.lock().unwrap().take()
        {
            self.forget(&old);
        }
        if page < self.lens.len() {
            self.lens[page].store(0, Ordering::Relaxed);
            self.claimed[page / 64].fetch_and(!(1 << (page % 64)), Ordering::Relaxed);
        }
        self.generation.fetch_add(1, Ordering::Relaxed);
    }

    /// Every page's text changed at once (the document's layers moved): forget them all and every
    /// query memo, so nothing searches text extracted under the old layer state.
    pub fn invalidate_all(&self) {
        for slot in &self.pages {
            if let Some(old) = slot.lock().unwrap().take() {
                self.forget(&old);
            }
        }
        for lens in &self.lens {
            lens.store(0, Ordering::Relaxed);
        }
        for claimed in &self.claimed {
            claimed.store(0, Ordering::Relaxed);
        }
        self.generation.fetch_add(1, Ordering::Relaxed);
    }

    /// The page's search text, from the index or extracted (and indexed when it fits).
    pub fn page_text(&self, doc: &Document, page: usize) -> Result<(Arc<PageText>, bool)> {
        if let Some(pt) = self.page(page) {
            return Ok((pt, false));
        }
        let epoch = self.generation.load(Ordering::Relaxed);
        set(&self.claimed, page);
        let tp = doc.text_page_transient(page)?;
        let pt = Arc::new(PageText::build(&tp));
        // Skip the insert if the page changed while it was being extracted.
        if self.generation.load(Ordering::Relaxed) == epoch {
            self.insert(page, pt.clone());
        }
        Ok((pt, true))
    }

    /// Search `req`; see `Document::find`.
    pub fn find(&self, doc: &Document, req: &FindRequest, cancel: &CancelToken, on: &mut dyn FnMut(FindEvent) -> bool) -> Result<FindSummary> {
        let t0 = Instant::now();
        let n = self.pages.len();
        let q = &req.query;
        let mut order: Vec<u32> = match &req.pages {
            Some(p) => p.iter().copied().filter(|&p| p < n).map(|p| p as u32).collect(),
            None => match req.order {
                SearchOrder::Forward => pages_from(req.start, n).map(|p| p as u32).collect(),
                SearchOrder::Outward => pages_outward(req.start, n).map(|p| p as u32).collect(),
            },
        };
        if req.build_index {
            self.start_build(doc, req.start);
        }

        // Narrow by the best earlier query this one narrows: pages it searched without a match
        // can't match now.
        let epoch = self.generation.load(Ordering::Relaxed);
        let memo = Arc::new(Memo { query: q.clone(), generation: epoch, searched: bits(n), hit: bits(n) });
        let total = order.len();
        {
            let mut memos = self.memos.lock().unwrap();
            let best = memos
                .iter()
                .filter(|m| m.generation == epoch && q.narrows(&m.query))
                .min_by_key(|m| order.iter().filter(|&&p| !get(&m.searched, p as usize) || get(&m.hit, p as usize)).count())
                .cloned();
            if let Some(m) = best {
                order.retain(|&p| {
                    let p = p as usize;
                    let skip = get(&m.searched, p) && !get(&m.hit, p);
                    if skip {
                        set(&memo.searched, p);
                    }
                    !skip
                });
            }
            memos.retain(|m| m.query.text() != q.text() || m.query.options() != q.options());
            memos.push_front(memo.clone());
            memos.truncate(MEMOS);
        }
        let skipped = total - order.len();

        // Chunks of about a millisecond's work: one page to extract, or ~64 KB of indexed text.
        let mut chunks: Vec<std::ops::Range<usize>> = Vec::new();
        let mut cost = 0;
        let mut begin = 0;
        for (i, &p) in order.iter().enumerate() {
            cost += match self.lens[p as usize].load(Ordering::Relaxed) {
                0 => 64,
                len => 1 + len as usize / 1024,
            };
            if cost >= 64 {
                chunks.push(begin..i + 1);
                begin = i + 1;
                cost = 0;
            }
        }
        if begin < order.len() {
            chunks.push(begin..order.len());
        }

        let threads = if req.threads > 0 { req.threads } else { std::thread::available_parallelism().map_or(4, |n| n.get()).min(16) }
            .min(chunks.len())
            .max(1);
        let next = AtomicUsize::new(0);
        let stop = AtomicBool::new(false);
        let delivered = AtomicUsize::new(0);
        let extracted = AtomicUsize::new(0);
        let failure: Mutex<Option<Error>> = Mutex::new(None);
        let mut progress = FindProgress { pages_total: order.len() + skipped, pages_searched: skipped, ..Default::default() };
        let mut stopped_by_caller = false;
        let mut cancelled = false;

        crate::par::scope(|s| {
            let (tx, rx) = mpsc::channel::<(usize, Vec<(u32, usize, Vec<TextMatch>)>)>();
            for _ in 0..threads {
                let tx = tx.clone();
                let (order, chunks, next, stop, delivered, extracted, failure, memo) =
                    (&order, &chunks, &next, &stop, &delivered, &extracted, &failure, &memo);
                s.spawn(move || {
                    crate::memtag::set(crate::memtag::Tag::Index);
                    let mut scratch = Scratch::default();
                    loop {
                        let k = next.fetch_add(1, Ordering::Relaxed);
                        if k >= chunks.len() || stop.load(Ordering::Relaxed) {
                            break;
                        }
                        let mut out = Vec::new();
                        for &p in &order[chunks[k].clone()] {
                            if stop.load(Ordering::Relaxed) || cancel.is_cancelled() {
                                return;
                            }
                            let (pt, fresh) = match self.page_text(doc, p as usize) {
                                Ok(x) => x,
                                Err(e) if e.kind == crate::error::ErrorKind::Cancelled => return,
                                Err(e) => {
                                    failure.lock().unwrap().get_or_insert(e);
                                    stop.store(true, Ordering::Relaxed);
                                    return;
                                }
                            };
                            if fresh {
                                extracted.fetch_add(1, Ordering::Relaxed);
                            }
                            let limit = if req.max_matches == usize::MAX { usize::MAX } else { req.max_matches.saturating_sub(delivered.load(Ordering::Relaxed)) };
                            let mut m = Vec::new();
                            let count = q.find_in(&pt, &mut scratch, &mut m, limit);
                            if count > 0 {
                                // Publish `hit` before `searched` (Release/Acquire) so a concurrent
                                // narrowing search never observes `searched && !hit` for a matching page.
                                set(&memo.hit, p as usize);
                                out.push((p, count, m));
                            }
                            set(&memo.searched, p as usize);
                        }
                        if tx.send((k, out)).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(tx);

            // Deliver chunks in order.
            let mut pending: BTreeMap<usize, Vec<(u32, usize, Vec<TextMatch>)>> = BTreeMap::new();
            let mut want = 0;
            let mut last_progress = Instant::now();
            'recv: while want < chunks.len() {
                if cancel.is_cancelled() {
                    cancelled = true;
                    break;
                }
                #[cfg(feature = "threads")]
                let got = rx.recv_timeout(Duration::from_millis(2));
                // The workers ran inline (src/par.rs): everything is queued and the senders are gone.
                #[cfg(not(feature = "threads"))]
                let got = rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected);
                match got {
                    Ok((k, out)) => {
                        pending.insert(k, out);
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
                while let Some(out) = pending.remove(&want) {
                    for (p, count, mut m) in out {
                        if req.max_matches != usize::MAX {
                            let room = req.max_matches.saturating_sub(delivered.load(Ordering::Relaxed));
                            m.truncate(room);
                        }
                        delivered.fetch_add(m.len(), Ordering::Relaxed);
                        progress.hits += count;
                        progress.pages_with_hits += 1;
                        if !on(FindEvent::Page(PageMatches { page: p as usize, count, matches: m })) {
                            stopped_by_caller = true;
                            break 'recv;
                        }
                    }
                    progress.pages_searched += chunks[want].len();
                    want += 1;
                    if last_progress.elapsed() >= Duration::from_millis(8) && want < chunks.len() {
                        last_progress = Instant::now();
                        if !on(FindEvent::Progress(progress)) {
                            stopped_by_caller = true;
                            break 'recv;
                        }
                    }
                }
            }
            stop.store(true, Ordering::Relaxed);
        });
        if let Some(e) = failure.into_inner().unwrap() {
            return Err(e);
        }
        if cancelled || cancel.is_cancelled() {
            return Err(Error::cancelled());
        }
        if !stopped_by_caller {
            on(FindEvent::Progress(progress));
        }
        let extracted = extracted.into_inner();
        let elapsed = t0.elapsed();
        if extracted >= 256 {
            release_memory();
        }
        Ok(FindSummary { progress, pages_skipped: skipped, pages_extracted: extracted, elapsed })
    }

    /// Start indexing the rest of the document in the background, outward from `start`, on
    /// low-priority threads (once per document; stops when the document is dropped or the budget
    /// is full).
    pub fn start_build(&self, doc: &Document, start: usize) {
        // Without threads there's no background: `find` indexes the pages it searches.
        #[cfg(not(feature = "threads"))]
        let _ = (doc, start);
        #[cfg(feature = "threads")]
        self.start_build_threads(doc, start);
    }

    #[cfg(feature = "threads")]
    fn start_build_threads(&self, doc: &Document, start: usize) {
        if self.build_started.swap(true, Ordering::AcqRel) {
            return;
        }
        let n = self.pages.len();
        let order: Arc<Vec<u32>> = Arc::new(pages_outward(start, n).map(|p| p as u32).collect());
        let next = Arc::new(AtomicUsize::new(0));
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(1, 8);
        for _ in 0..threads {
            let (order, next, weak, cancel, building) = (order.clone(), next.clone(), doc.downgrade(), self.build_cancel.clone(), self.building.clone());
            building.fetch_add(1, Ordering::Relaxed);
            let spawned = std::thread::Builder::new().name("text-index".into()).spawn(move || {
                crate::memtag::set(crate::memtag::Tag::Index);
                background_priority();
                const CHUNK: usize = 8;
                'work: loop {
                    let k = next.fetch_add(CHUNK, Ordering::Relaxed);
                    if k >= order.len() {
                        break;
                    }
                    // Hold the document only for one chunk, so closing it stops the build.
                    let Some(doc) = weak.upgrade() else { break };
                    let index = doc.text_index();
                    for &p in &order[k..(k + CHUNK).min(order.len())] {
                        if cancel.is_cancelled() || index.full.load(Ordering::Relaxed) {
                            break 'work;
                        }
                        if !get(&index.claimed, p as usize) {
                            let _ = index.page_text(&doc, p as usize);
                        }
                    }
                }
                if building.fetch_sub(1, Ordering::Relaxed) == 1 {
                    release_memory();
                }
            });
            if spawned.is_err() {
                self.building.fetch_sub(1, Ordering::Relaxed);
            }
        }
    }
}

/// Hand memory freed by a pass over many pages back to the system. glibc keeps it in per-thread
/// arenas otherwise: after interpreting the 17,150-page Arm manual on 16 threads the process
/// held ~150 MB more than it used; trimming takes ~5 ms. Android's allocator (Scudo) and Apple's
/// return it on their own in time; a trim for memory pressure (`trim_caches`) asks them now.
pub(crate) fn release_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[allow(unsafe_code)]
    // SAFETY: glibc call without pointers.
    unsafe {
        libc::malloc_trim(0);
    }
    #[cfg(target_os = "android")]
    #[allow(unsafe_code)]
    // SAFETY: bionic's mallopt takes no pointers; M_PURGE (-101, API 28+) returns freed pages.
    unsafe {
        unsafe extern "C" {
            fn mallopt(param: std::ffi::c_int, value: std::ffi::c_int) -> std::ffi::c_int;
        }
        mallopt(-101, 0);
    }
    #[cfg(target_vendor = "apple")]
    #[allow(unsafe_code)]
    // SAFETY: a null zone asks every zone to give back what it can; no other pointers.
    unsafe {
        unsafe extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
        }
        malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
    }
}

/// Lower the calling thread's priority so background indexing never competes with the UI or
/// rendering (background QoS on Apple platforms, nice 10 on Linux and Android).
pub fn background_priority() {
    #[cfg(target_vendor = "apple")]
    #[allow(unsafe_code)]
    // SAFETY: sets the calling thread's own QoS class; no pointers involved.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_BACKGROUND, 0);
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[allow(unsafe_code)]
    // SAFETY: changes the nice value of the calling thread (its tid) only. The tid comes from the
    // syscall: glibc's gettid() is 2.30 and newer, and releases run on 2.28 (scripts/release-linux.sh).
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, libc::syscall(libc::SYS_gettid) as _, 10);
    }
}
