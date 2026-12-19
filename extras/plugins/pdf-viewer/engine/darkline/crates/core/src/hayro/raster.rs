//! CPU rasterisation: whole pages directly, tiles from per-page display lists.

use super::HayroBackend;
use super::render::canvas::{Canvas, Tracked};
use super::render::record::{DisplayList, Recorder};
use super::render::{Guard, RenderCache, RenderSettings, StopRender, render_into};
use crate::error::{Error, ErrorKind, Result};
use crate::geom::Transform;
use crate::render::{Bitmap, CancelToken, RenderRequest};
use hayro_interpret::hayro_syntax::Pdf;
use hayro_interpret::util::TransformExt;
use kurbo::{Affine, Rect};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use vello_cpu::color::AlphaColor;
use vello_cpu::peniko::ImageAlphaType;
use vello_cpu::{Pixmap, PixmapMut, RasterizerSettings, RenderContext, Resources, TargetInit};

type Cache<'a> = RenderCache<'a>;

self_cell::self_cell!(
    /// A document and the render cache (fonts, glyph outlines) that borrows from it.
    struct Cached {
        owner: Arc<Pdf>,
        #[not_covariant]
        dependent: Cache,
    }
);

struct Slot {
    id: u64,
    /// Dead once the document is closed (`HayroBackend::alive`). Not the `Pdf`'s own count:
    /// every thread's slot holds the `Pdf`, so it never fell to one while others had slots.
    alive: Weak<()>,
    renders: u32,
    cached: Cached,
}

/// Renders before a cache is dropped and rebuilt, bounding its glyph caches.
const RENDERS_PER_CACHE: u32 = 400;
/// Documents a thread keeps caches for.
const SLOTS: usize = 3;
/// Drawing budget per render, in the guard's units (about one per path segment; glyphs and
/// image pixels are weighted). The heaviest real page we have (the USGS map at 2x) uses 660 k
/// units and 41 k calls; a page past twelve times that stops drawing instead of growing
/// without bound (a 400 KB flate bomb otherwise took 3 GB and 10 s).
pub(crate) const DRAW_BUDGET: u64 = 8_000_000;
/// Drawing calls per render (paths, glyph runs, images).
pub(crate) const MAX_CALLS: u64 = 500_000;

/// Run an interpretation that may stop early (see `Guard`). A stop, or a panic going on to
/// `Document::render`, leaves the thread's render cache in an unknown state, so it is dropped.
pub(super) fn guarded(b: &HayroBackend, f: impl FnOnce()) -> bool {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(()) => true,
        Err(payload) => {
            CACHES.with(|c| c.slots().retain(|s| s.id != b.id));
            if !payload.is::<StopRender>() {
                std::panic::resume_unwind(payload);
            }
            false
        }
    }
}

/// Pages a render cache keeps decoded (`page`).
const RECENT_PAGES: usize = 2;

/// Page `i` to interpret: a detached copy, as text extraction uses, since the shared page keeps
/// its decoded content stream for good (a grid flung through 17,000 pages held them all). The
/// cache keeps the last few, so one page's renders on a thread (its preview, its display list,
/// direct tiles) decode it once; the cache itself goes every `RENDERS_PER_CACHE` renders.
fn page<'a>(pdf: &'a Pdf, cache: &RenderCache<'a>, i: usize) -> Option<std::rc::Rc<hayro_interpret::hayro_syntax::page::Page<'a>>> {
    let mut recent = cache.pages.borrow_mut();
    if let Some(k) = recent.iter().position(|(p, _)| *p == i) {
        let hit = recent.remove(k);
        let page = hit.1.clone();
        recent.push(hit);
        return Some(page);
    }
    let page = std::rc::Rc::new(pdf.pages().get(i)?.detached());
    if recent.len() >= RECENT_PAGES {
        recent.remove(0);
    }
    recent.push((i, page.clone()));
    Some(page)
}

/// Largest display list kept for one page at one scale.
const LIST_MAX_BYTES: usize = 192 << 20;

/// A thread's render caches, behind a lock so `trim_caches` can drop an idle thread's from another.
struct ThreadCaches {
    slots: Mutex<Vec<Slot>>,
    /// The `TRIMS` these were last trimmed at: a thread rendering through a trim drops its own as
    /// its next render starts.
    trimmed: AtomicU64,
}

// SAFETY: a render cache holds `Rc`s (fonts, glyph and outline caches, pages), which is why it's
// not `Send`: their counts aren't atomic. Every clone of them is made and dropped inside one
// `with_cache` call (whose callbacks return nothing of the cache: their result can't name its
// lifetime, and they all return `()`), and every use, drop included, is under `slots`'s lock, so
// no two threads ever touch one cache's counts at once, which is all `Rc` needs. Nothing in one
// is tied to the thread that made it.
#[allow(unsafe_code)]
unsafe impl Send for ThreadCaches {}
#[allow(unsafe_code)]
unsafe impl Sync for ThreadCaches {}

impl ThreadCaches {
    fn slots(&self) -> std::sync::MutexGuard<'_, Vec<Slot>> {
        // A render that panicked has had its slot dropped (`guarded`); the rest are sound.
        self.slots.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Trims so far (`trim_caches`).
static TRIMS: AtomicU64 = AtomicU64::new(0);

/// Every thread's render caches, for `trim_caches` (a thread's go when it ends).
fn threads() -> &'static Mutex<Vec<Weak<ThreadCaches>>> {
    static THREADS: Mutex<Vec<Weak<ThreadCaches>>> = Mutex::new(Vec::new());
    &THREADS
}

thread_local! {
    static CACHES: Arc<ThreadCaches> = {
        let c = Arc::new(ThreadCaches { slots: Mutex::new(Vec::new()), trimmed: AtomicU64::new(TRIMS.load(Ordering::Relaxed)) });
        let mut all = threads().lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|t| t.strong_count() > 0);
        all.push(Arc::downgrade(&c));
        c
    };
}

/// Drop this thread's render caches of documents that have been closed: each holds the whole
/// parsed document (page tree, decoded content streams, fonts, glyph bitmaps). And the open
/// ones' pages decoded last (`page`, ~20 MB of content streams on a map, on every thread): tiles
/// replay display lists, so a page is decoded again only for a new one. Threads that render call
/// it when they go idle; a closed document is otherwise kept until the thread renders again.
pub fn trim_thread_caches() {
    super::render::trim_replayed_glyphs();
    let _ = CACHES.try_with(|c| {
        if let Ok(mut slots) = c.slots.try_lock() {
            slots.retain(|s| s.alive.strong_count() > 0);
            for s in slots.iter() {
                s.cached.with_dependent(|_, cache| cache.pages.borrow_mut().clear());
            }
        }
    });
}

/// Let go of what rendering keeps between renders, for memory pressure (the mobile apps' trim),
/// on every thread, not only this one: glyphs drawn for lists replayed at other scales, closed
/// documents' caches, and display lists past the quarter of their budget used last. With `all`,
/// every display list and every thread's render caches too (parsed fonts, glyph and image caches,
/// the pages each drew last): an idle thread's go now, a busy one's as its next render starts.
/// All are made again as pages are drawn. Then the freed memory goes back to the system.
pub fn trim_caches(all: bool) {
    if all {
        TRIMS.fetch_add(1, Ordering::Relaxed);
    }
    let trims = TRIMS.load(Ordering::Relaxed);
    let threads: Vec<Arc<ThreadCaches>> = threads().lock().unwrap_or_else(|e| e.into_inner()).iter().filter_map(Weak::upgrade).collect();
    for t in threads {
        // A thread rendering now holds its lock; it catches up as its next render starts.
        if let Ok(mut slots) = t.slots.try_lock() {
            if all {
                slots.clear();
                t.trimmed.store(trims, Ordering::Relaxed);
            } else {
                slots.retain(|s| s.alive.strong_count() > 0);
            }
        }
    }
    super::render::trim_all_replayed_glyphs();
    if all {
        super::pdf3d::trim_scenes();
        super::pdf3d::trim_posters(true);
    }
    evict(None, if all { 0 } else { LIST_BUDGET.load(Ordering::Relaxed) / 4 });
    crate::text_index::release_memory();
}

pub(super) fn with_cache<R>(b: &HayroBackend, f: impl for<'q> FnOnce(&'q Pdf, &RenderCache<'q>) -> R) -> R {
    CACHES.with(|c| {
        let mut slots = c.slots();
        // Trimmed while this thread was busy: start afresh.
        let trims = TRIMS.load(Ordering::Relaxed);
        if c.trimmed.swap(trims, Ordering::Relaxed) != trims {
            slots.clear();
        }
        // Forget closed documents and stale caches.
        slots.retain(|s| s.alive.strong_count() > 0 && s.renders < RENDERS_PER_CACHE);
        let i = match slots.iter().position(|s| s.id == b.id) {
            Some(i) => i,
            None => {
                if slots.len() >= SLOTS {
                    slots.remove(0);
                }
                slots.push(Slot { id: b.id, alive: Arc::downgrade(&b.alive), renders: 0, cached: Cached::new(b.pdf.clone(), |_| RenderCache::new()) });
                slots.len() - 1
            }
        };
        let slot = &mut slots[i];
        slot.renders += 1;
        slot.cached.with_dependent(|pdf, cache| f(pdf, cache))
    })
}

// ---- Display list cache: shared by all documents, bounded in bytes. ----

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ListKey {
    doc: u64,
    page: usize,
    scale: u32,
    annotations: bool,
    no_zoom: bool,
    /// Glyphs as outlines (lists for other rasterisers, `crate::display`).
    vector: bool,
    /// The layer state's fingerprint: a list recorded with one set of layers on is never drawn
    /// with another (`0` for a document without any).
    layers: u64,
}

type ListCell = Arc<OnceLock<Option<Arc<DisplayList>>>>;

struct ListEntry {
    cell: ListCell,
    tick: u64,
    bytes: usize,
    /// Given up for its size or drawing budget (not for a feature lists don't have): its tiles
    /// interpret the whole page, each as costly as a recording, so few run at once.
    heavy: bool,
}

#[derive(Default)]
struct Lists {
    map: HashMap<ListKey, ListEntry>,
    bytes: usize,
    tick: u64,
}

/// What a tile draws from.
enum Source {
    /// The page's list at the tile's scale.
    Exact(Arc<DisplayList>),
    /// A list at another scale (`f32`), while the exact one records.
    Nearest(Arc<DisplayList>, f32),
    /// A list recorded at a smaller scale (`f32`) that draws this one exactly (`DisplayList::serves`).
    Scaled(Arc<DisplayList>, f32),
    /// No list (the page can't be recorded): draw directly. `heavy`: it was too big to record.
    None { heavy: bool },
}

static LIST_BUDGET: AtomicUsize = AtomicUsize::new(320 << 20);

fn lists() -> &'static Mutex<Lists> {
    static LISTS: OnceLock<Mutex<Lists>> = OnceLock::new();
    LISTS.get_or_init(Default::default)
}

/// Bytes of display lists kept across all documents (default 320 MB).
pub fn set_display_list_budget(bytes: usize) {
    LIST_BUDGET.store(bytes, Ordering::Relaxed);
    evict(None, bytes);
}

/// Bytes of display lists held now, and how many.
pub fn display_list_usage() -> (usize, usize) {
    let l = lists().lock().unwrap();
    (l.bytes, l.map.len())
}

/// Drop the least recently used lists (not `keep`) until they hold `budget` bytes or fewer.
fn evict(keep: Option<ListKey>, budget: usize) {
    let mut l = lists().lock().unwrap();
    while l.bytes > budget {
        let Some(k) = l.map.iter().filter(|(k, _)| Some(**k) != keep).min_by_key(|(_, e)| e.tick).map(|(k, _)| *k) else { break };
        if let Some(e) = l.map.remove(&k) {
            l.bytes -= e.bytes;
        }
    }
}

/// Forget a document's lists (it was closed).
pub(crate) fn forget_lists(doc: u64) {
    let mut l = lists().lock().unwrap();
    let keys: Vec<ListKey> = l.map.keys().filter(|k| k.doc == doc).copied().collect();
    for k in keys {
        if let Some(e) = l.map.remove(&k) {
            l.bytes -= e.bytes;
        }
    }
}

/// Forget the lists of `pages` of `doc` with glyphs as outlines (`vector`, a GPU scene's) or
/// as bitmaps (CPU tiles').
pub(crate) fn forget_page_lists(doc: u64, pages: std::ops::Range<usize>, vector: bool) {
    let mut l = lists().lock().unwrap();
    let keys: Vec<ListKey> = l.map.keys().filter(|k| k.doc == doc && k.vector == vector && pages.contains(&k.page)).copied().collect();
    for k in keys {
        if let Some(e) = l.map.remove(&k) {
            l.bytes -= e.bytes;
        }
    }
}

fn display_list(b: &HayroBackend, req: &RenderRequest, settings: &hayro_interpret::InterpreterSettings) -> Source {
    list_source(b, req, settings, false)
}

/// A page's list for another rasteriser (`crate::display`), from the same cache. Exact
/// scale only: the caller decides what to draw meanwhile.
pub(crate) fn page_list(b: &HayroBackend, page: usize, scale: f32, opts: crate::display::ListOptions, layers: Arc<hayro_interpret::OcgVisibility>) -> Option<Arc<DisplayList>> {
    let mut settings = b.settings.clone();
    settings.ocg_visibility = Some(layers);
    if !opts.annotations {
        settings.render_content.remove(hayro_interpret::RenderContent::ANNOTATIONS);
    }
    if !opts.no_zoom {
        settings.render_content.remove(hayro_interpret::RenderContent::NO_ZOOM);
    }
    let mut req = RenderRequest::page(page, scale);
    req.annotations = opts.annotations;
    req.no_zoom = opts.no_zoom;
    req.provisional_ok = false;
    match list_source(b, &req, &settings, opts.vector_glyphs) {
        Source::Exact(l) => Some(l),
        _ => None,
    }
}

/// The list recorded at the largest scale below `scale` that draws the page at `scale` exactly
/// (`DisplayList::serves`), marked used.
fn serving(l: &mut Lists, key: ListKey, scale: f32) -> Option<(f32, Arc<DisplayList>)> {
    let (k, from, list) = l
        .map
        .iter()
        .filter(|(k, _)| k.doc == key.doc && k.page == key.page && k.annotations == key.annotations && k.no_zoom == key.no_zoom && k.layers == key.layers && !k.vector)
        .filter_map(|(k, e)| Some((*k, f32::from_bits(k.scale), e.cell.get()?.clone()?)))
        .filter(|(_, from, list)| list.serves(*from, scale))
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    l.tick += 1;
    let tick = l.tick;
    if let Some(e) = l.map.get_mut(&k) {
        e.tick = tick;
    }
    Some((from, list))
}

fn list_source(b: &HayroBackend, req: &RenderRequest, settings: &hayro_interpret::InterpreterSettings, vector: bool) -> Source {
    let _tag = crate::memtag::scope(crate::memtag::Tag::Record);
    let layers = settings.ocg_visibility.as_ref().map_or(0, |v| v.fingerprint());
    let key = ListKey { doc: b.id, page: req.page, scale: req.scale.to_bits(), annotations: req.annotations, no_zoom: req.no_zoom, vector, layers };
    let cell = {
        let mut l = lists().lock().unwrap();
        // Zoomed in on a page whose list doesn't depend on its scale: that list, no new one.
        if !vector
            && !l.map.get(&key).is_some_and(|e| e.cell.get().is_some())
            && let Some((from, list)) = serving(&mut l, key, req.scale)
        {
            if l.map.get(&key).is_some_and(|e| Arc::strong_count(&e.cell) == 1) {
                l.map.remove(&key);
            }
            return Source::Scaled(list, from);
        }
        l.tick += 1;
        let tick = l.tick;
        let e = l.map.entry(key).or_insert_with(|| ListEntry { cell: Arc::new(OnceLock::new()), tick, bytes: 0, heavy: false });
        e.tick = tick;
        let cell = e.cell.clone();
        if cell.get().is_none() && req.provisional_ok {
            // Not recorded at this scale yet: draw from the nearest recorded scale meanwhile
            // (the caller asks again for the exact tile, which records).
            let nearest = l
                .map
                .iter()
                .filter(|(k, _)| k.doc == key.doc && k.page == key.page && k.annotations == key.annotations && k.no_zoom == key.no_zoom && k.layers == key.layers && k.vector == key.vector && **k != key)
                .filter_map(|(k, e)| e.cell.get().and_then(|v| v.clone()).map(|list| (f32::from_bits(k.scale), list)))
                .min_by(|a, b| (a.0 / req.scale).ln().abs().total_cmp(&(b.0 / req.scale).ln().abs()));
            if let Some((scale, list)) = nearest {
                return Source::Nearest(list, scale);
            }
        }
        cell
    };
    let (mut built, mut heavy) = (false, false);
    // One worker records; others asking for the same page and scale wait for it.
    let list = cell
        .get_or_init(|| {
            built = true;
            crate::memtag::watch();
            let (l, too_big) = record(b, req, settings, vector);
            heavy = too_big;
            // Before the cell is set: the workers waiting on it read this as soon as they wake.
            if too_big && let Some(e) = lists().lock().unwrap().map.get_mut(&key) {
                e.heavy = true;
            }
            heavy_note("record", b, req);
            l.map(Arc::new)
        })
        .clone();
    if built {
        let bytes = list.as_ref().map_or(0, |l| l.bytes);
        {
            let mut l = lists().lock().unwrap();
            if let Some(e) = l.map.get_mut(&key) {
                e.bytes = bytes;
                l.bytes += bytes;
            }
        }
        evict(Some(key), LIST_BUDGET.load(Ordering::Relaxed));
    } else if list.is_none() {
        heavy = lists().lock().unwrap().map.get(&key).is_some_and(|e| e.heavy);
    }
    match list {
        Some(l) => Source::Exact(l),
        None => Source::None { heavy },
    }
}

fn page_transform(page: &hayro_interpret::hayro_syntax::page::Page<'_>, scale: f64) -> Affine {
    Affine::scale(scale) * page.initial_transform(true).to_kurbo()
}

/// The page's list at `req.scale`, or none; and whether it was given up for being too big (its
/// size or drawing budget) rather than for a feature lists don't have.
fn record(b: &HayroBackend, req: &RenderRequest, settings: &hayro_interpret::InterpreterSettings, vector: bool) -> (Option<DisplayList>, bool) {
    let Ok(size) = crate::backend::Backend::page_size(b, req.page) else { return (None, false) };
    let (w, h) = RenderRequest::full_pixels(size, req.scale);
    if w > u16::MAX as u32 || h > u16::MAX as u32 {
        return (None, false);
    }
    if b.pdf.pages().get(req.page).is_none() {
        return (None, false);
    }
    let mut rec = Recorder::new(w as u16, h as u16, LIST_MAX_BYTES);
    let guard = Guard::new(None, DRAW_BUDGET, MAX_CALLS);
    let done = guarded(b, || {
        with_cache(b, |pdf, cache| {
            let Some(page) = page(pdf, cache, req.page) else { return };
            let render_settings = RenderSettings { glyph_caching: !vector, ..RenderSettings::default() };
            render_into(&page, cache, settings, &render_settings, &mut rec, page_transform(&page, req.scale as f64), guard.clone());
        })
    });
    let too_big = !done || rec.truncated;
    if !done {
        return (None, too_big);
    }
    (rec.finish(), too_big)
}

/// Tiles of heavy pages (`ListEntry::heavy`) drawing at once. Each interprets the whole page, as
/// costly as the recording that was given up (the USGS map at 9x: over 1 GB each); eight workers
/// at once took the zoomed map to 10-14 GB.
const HEAVY_AT_ONCE: usize = 2;
static HEAVY: (Mutex<usize>, std::sync::Condvar) = (Mutex::new(0), std::sync::Condvar::new());

struct HeavySlot;

impl Drop for HeavySlot {
    fn drop(&mut self) {
        *HEAVY.0.lock().unwrap() -= 1;
        HEAVY.1.notify_one();
    }
}

/// A slot for a heavy tile, or `None` once `cancel` fires while it waits.
fn heavy_slot(cancel: &CancelToken) -> Option<HeavySlot> {
    let mut n = HEAVY.0.lock().unwrap();
    while *n >= HEAVY_AT_ONCE {
        if cancel.is_cancelled() {
            return None;
        }
        n = HEAVY.1.wait_timeout(n, std::time::Duration::from_millis(20)).unwrap().0;
    }
    *n += 1;
    Some(HeavySlot)
}

/// With the counting allocator: a record or render that took over 50 MB, and where.
fn heavy_note(what: &str, b: &HayroBackend, req: &RenderRequest) {
    let high = crate::memtag::watched_high();
    if crate::memtag::installed() && high > 50 << 20 {
        eprintln!("heavy: {what} doc {} page {} at {:.2}: {:.0} MB net", b.id, req.page + 1, req.scale, high as f64 / 1048576.0);
    }
}

// ---- Rendering ----

fn raster_settings(threads: u16) -> vello_cpu::RenderSettings {
    vello_cpu::RenderSettings { num_threads: threads, ..vello_cpu::RenderSettings::default() }
}

/// Paths (in pixels) filled in one colour over a background by the rasteriser the CPU tiles use,
/// so shapes drawn beside a page (a line being edited) look as the page's own would: `w` x `h`
/// RGBA8 pixels.
pub fn fill_paths(paths: &[kurbo::BezPath], color: [u8; 4], background: [u8; 4], w: u16, h: u16) -> Vec<u8> {
    let mut ctx = RenderContext::new_with(w, h, raster_settings(1));
    let [r, g, b, a] = color;
    ctx.set_paint(AlphaColor::from_rgba8(r, g, b, a));
    for p in paths {
        ctx.fill_path(p);
    }
    finish(ctx, w, h, background, None)
}

/// [`fill_paths`] with each path in its own colour (a paragraph's words in theirs), in order.
pub fn fill_paths_each(paths: &[(kurbo::BezPath, [u8; 4])], background: [u8; 4], w: u16, h: u16) -> Vec<u8> {
    let mut ctx = RenderContext::new_with(w, h, raster_settings(1));
    for (p, [r, g, b, a]) in paths {
        ctx.set_paint(AlphaColor::from_rgba8(*r, *g, *b, *a));
        ctx.fill_path(p);
    }
    finish(ctx, w, h, background, None)
}

/// The caller's pixels a render draws straight into (`Document::render_into`): premultiplied
/// RGBA8, rows `.1` pixels apart, holding at least the region's rows.
pub(crate) type Dest<'a> = Option<(&'a mut [u8], u32)>;

/// Rasterise `ctx` over `background`: into the caller's pixels (`dest`; nothing is returned), or
/// a new bitmap's, straight alpha.
fn finish(mut ctx: RenderContext, w: u16, h: u16, background: [u8; 4], dest: Dest<'_>) -> Vec<u8> {
    ctx.flush();
    let [r, g, b, a] = background;
    let settings = RasterizerSettings { target_init: TargetInit::Clear(AlphaColor::from_rgba8(r, g, b, a)), ..Default::default() };
    if let Some((px, stride)) = dest {
        // Checked by `render`: a stride of at least `w` and room for `h` such rows. The columns
        // past `w` are padding vello clears with the background.
        let n = stride as usize * h as usize * 4;
        if let Some(target) = PixmapMut::new(stride as u16, h, &mut px[..n]) {
            ctx.render_with(target, &mut Resources::default(), settings);
        }
        return Vec::new();
    }
    let mut pixmap = {
        let _tag = crate::memtag::scope(crate::memtag::Tag::Pixels);
        Pixmap::new(w, h)
    };
    ctx.render_with(&mut pixmap, &mut Resources::default(), settings);
    // The pixmap's own buffer, not a copy of it.
    let mut data = pixmap.take_rgba8(ImageAlphaType::AlphaPremultiplied);
    // Over an opaque background premultiplied equals straight alpha; otherwise unpremultiply.
    if a < 255 {
        for px in data.as_chunks_mut::<4>().0 {
            let a = px[3] as u32;
            if a > 0 && a < 255 {
                for c in &mut px[..3] {
                    *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
    }
    data
}

pub(crate) fn render(b: &HayroBackend, req: &RenderRequest, cancel: &CancelToken, mut dest: Dest<'_>, layer_override: Option<Arc<hayro_interpret::OcgVisibility>>) -> Result<Bitmap> {
    if cancel.is_cancelled() {
        return Err(Error::cancelled());
    }
    let size = crate::backend::Backend::page_size(b, req.page)?;
    let region = req.resolved_region(size);
    if region.w == 0 || region.h == 0 || !RenderRequest::fits(region.w, region.h) {
        return Err(Error::new(ErrorKind::InvalidArgument, format!("region {}x{} is empty or too large; lower the scale", region.w, region.h)));
    }
    if let Some((px, stride)) = &dest
        && (*stride < region.w || *stride > u16::MAX as u32 || px.len() < *stride as usize * region.h as usize * 4)
    {
        return Err(Error::new(ErrorKind::InvalidArgument, format!("{} bytes at a stride of {stride} pixels can't hold {}x{}", px.len(), region.w, region.h)));
    }
    let visibility = layer_override.unwrap_or_else(|| b.current_visibility());
    let layer_key = visibility.fingerprint();
    let mut settings = b.settings.clone();
    settings.ocg_visibility = Some(visibility);
    if !req.annotations {
        settings.render_content.remove(hayro_interpret::RenderContent::ANNOTATIONS);
    }
    if !req.no_zoom {
        settings.render_content.remove(hayro_interpret::RenderContent::NO_ZOOM);
    }
    settings.hidden_annotations.extend(req.hidden_annot);
    let (w, h) = (region.w as u16, region.h as u16);
    let (fw, fh) = RenderRequest::full_pixels(size, req.scale);
    let whole = region.x == 0 && region.y == 0 && region.w == fw && region.h == fh;
    let page_to_pixel = Transform::scale(req.scale).then(&Transform::translate(-(region.x as f32), -(region.y as f32)));
    let mut heavy_tile = false;

    // A tile: replay the page's display list, built once per page and scale (or from a smaller
    // scale's that draws this one exactly; or, while one records, the nearest scale's as a sharp
    // placeholder). A whole page uses a list only if one is there already.
    let reuse = whole && req.display_list && {
        let mut l = lists().lock().unwrap();
        let key = ListKey { doc: b.id, page: req.page, scale: req.scale.to_bits(), annotations: req.annotations, no_zoom: req.no_zoom, vector: false, layers: layer_key };
        l.map.get(&key).is_some_and(|e| e.cell.get().is_some_and(Option::is_some)) || serving(&mut l, key, req.scale).is_some()
    };
    if (!whole || reuse) && req.display_list && req.hidden_annot.is_none() {
        let (list, ratio, provisional) = match display_list(b, req, &settings) {
            Source::Exact(l) => (Some(l), None, false),
            Source::Scaled(l, s) => (Some(l), Some(req.scale as f64 / s as f64), false),
            Source::Nearest(l, s) => (Some(l), Some(req.scale as f64 / s as f64), true),
            Source::None { heavy } => {
                heavy_tile = heavy;
                (None, None, false)
            }
        };
        if let Some(list) = list {
            if cancel.is_cancelled() {
                return Err(Error::cancelled());
            }
            let mut ctx = RenderContext::new_with(w, h, raster_settings(req.threads));
            let tile = Rect::new(region.x as f64, region.y as f64, (region.x + region.w) as f64, (region.y + region.h) as f64);
            list.replay_scaled(&mut ctx as &mut dyn Canvas, tile, ratio.unwrap_or(1.0));
            // Rasterising is the rest of the work: not for a tile no longer wanted.
            if cancel.is_cancelled() {
                return Err(Error::cancelled());
            }
            let mut data = finish(ctx, w, h, req.background, dest.take());
            super::pdf3d::composite_posters(b, req, region, &mut data, page_to_pixel, cancel)?;
            return Ok(Bitmap { width: region.w, height: region.h, data, page_to_pixel, truncated: false, provisional });
        }
    }

    // A whole page (or a page that can't be recorded): interpret and draw directly.
    if b.pdf.pages().get(req.page).is_none() {
        return Err(Error::page(req.page, b.pdf.pages().len()));
    }
    crate::memtag::watch();
    // A tile of a page too big to record costs as much as recording it: a few at once.
    let _slot = if heavy_tile {
        match heavy_slot(cancel) {
            Some(s) => Some(s),
            None => return Err(Error::cancelled()),
        }
    } else {
        None
    };
    let mut ctx = RenderContext::new_with(w, h, raster_settings(req.threads));
    let guard = Guard::new(Some(cancel.clone()), DRAW_BUDGET, MAX_CALLS);
    {
        let mut tracked = Tracked::new(&mut ctx);
        let finished = guarded(b, || {
            with_cache(b, |pdf, cache| {
                let Some(page) = page(pdf, cache, req.page) else { return };
                let transform = Affine::translate((-(region.x as f64), -(region.y as f64))) * page_transform(&page, req.scale as f64);
                render_into(&page, cache, &settings, &RenderSettings::default(), &mut tracked, transform, guard.clone());
            })
        });
        if !finished {
            tracked.close_all();
        }
    }
    heavy_note("render", b, req);
    // Also a cancel that came after the last drawing call: rasterising can take longer than
    // interpreting did.
    if guard.cancelled.get() || cancel.is_cancelled() {
        return Err(Error::cancelled());
    }
    let mut data = finish(ctx, w, h, req.background, dest.take());
    super::pdf3d::composite_posters(b, req, region, &mut data, page_to_pixel, cancel)?;
    Ok(Bitmap { width: region.w, height: region.h, data, page_to_pixel, truncated: guard.exceeded.get(), provisional: false })
}