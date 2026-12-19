//! Background page rendering: a pool of worker threads, a priority queue the caller replaces
//! as the view moves (so stale work is dropped), and an LRU tile cache with a hard byte budget.
//!
//! A page is drawn as a low-resolution **preview** (the whole page, cheap, cached for many
//! pages) under sharp **tiles** (`TILE`-pixel squares at the display's exact scale). A UI
//! shows previews while moving and asks for tiles once the zoom settles.

use crate::document::Document;
use crate::geom::PixelRect;
use crate::render::{Bitmap, CancelToken, RenderRequest};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex};

/// Tile side in device pixels.
pub const TILE: u32 = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TileKind {
    Preview,
    Tile { col: u16, row: u16 },
}

/// Identifies one rendered bitmap. `scale_q` is the scale in 1/256ths, so nearby zooms share
/// nothing and exact zooms are reproducible.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TileKey {
    pub doc: u64,
    pub page: u32,
    pub scale_q: u32,
    pub kind: TileKind,
    /// The document's layer generation the tile was drawn for (`0`: unversioned, or no layers).
    pub layers: u64,
}

impl TileKey {
    /// Render scales in 1/256 steps, the layout's zoom snapped to the same grid, so a tile is drawn
    /// one device pixel per pixel (tiles drawn 0.01% too large had every one resampled).
    pub fn quantize(scale: f32) -> u32 {
        (scale * 256.0).round().max(1.0) as u32
    }
    pub fn scale(&self) -> f32 {
        self.scale_q as f32 / 256.0
    }
    pub fn tile(doc: u64, page: usize, scale: f32, col: u32, row: u32) -> Self {
        Self { doc, page: page as u32, scale_q: Self::quantize(scale), kind: TileKind::Tile { col: col as u16, row: row as u16 }, layers: 0 }
    }
    pub fn preview(doc: u64, page: usize, scale: f32) -> Self {
        Self { doc, page: page as u32, scale_q: Self::quantize(scale), kind: TileKind::Preview, layers: 0 }
    }
    /// The key of a tile drawn for layer generation `generation` ([`Document::layer_generation`]).
    pub fn with_layers(mut self, generation: u64) -> Self {
        self.layers = generation;
        self
    }
    fn request(&self) -> RenderRequest {
        let mut req = RenderRequest::page(self.page as usize, self.scale());
        req.provisional_ok = true;
        match self.kind {
            TileKind::Preview => req,
            TileKind::Tile { col, row } => req.region(PixelRect::new(col as u32 * TILE, row as u32 * TILE, TILE, TILE)),
        }
    }
}

/// A rendered bitmap and where it sits on its page, in pixels at its scale.
#[derive(Debug)]
pub struct Tile {
    pub key: TileKey,
    pub bitmap: Bitmap,
    pub x: u32,
    pub y: u32,
    /// Milliseconds the render took.
    pub ms: f32,
    /// Every pixel is this colour (RGBA): `bitmap.data` is then empty, and the tile can be shown
    /// as a filled rectangle (half the tiles of a text page are blank paper).
    pub solid: Option<[u8; 4]>,
}

/// The one colour of a bitmap whose pixels are all the same.
fn solid_colour(data: &[u8]) -> Option<[u8; 4]> {
    let first: [u8; 4] = data.get(..4)?.try_into().ok()?;
    data.as_chunks::<4>().0.iter().all(|p| *p == first).then_some(first)
}

impl Tile {
    /// A placeholder from another scale's display list; the exact tile follows.
    pub fn provisional(&self) -> bool {
        self.bitmap.provisional
    }
}

#[derive(Clone)]
pub struct TileJob {
    pub doc: Document,
    pub key: TileKey,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct CacheStats {
    pub bytes: usize,
    pub budget: usize,
    pub entries: usize,
    pub rendered: u64,
    pub evicted: u64,
    pub queued: usize,
    pub in_flight: usize,
}

struct Entry {
    tile: Arc<Tile>,
    tick: u64,
}

struct State {
    queue: VecDeque<TileJob>,
    in_flight: HashMap<TileKey, CancelToken>,
    cache: HashMap<TileKey, Entry>,
    failed: HashSet<TileKey>,
    bytes: usize,
    budget: usize,
    tick: u64,
    rendered: u64,
    evicted: u64,
    shutdown: bool,
}

impl State {
    fn evict(&mut self, keep: &HashSet<TileKey>) {
        while self.bytes > self.budget {
            // Tiles go before previews: a preview is the fallback everything else draws on.
            let victim = self
                .cache
                .iter()
                .filter(|(k, _)| !keep.contains(k))
                .min_by_key(|(k, e)| (matches!(k.kind, TileKind::Preview), e.tick))
                .map(|(k, _)| *k);
            let Some(k) = victim else { break };
            if let Some(e) = self.cache.remove(&k) {
                self.bytes -= e.tile.bitmap.byte_len();
                self.evicted += 1;
            }
        }
    }
}

type Notify = Arc<dyn Fn() + Send + Sync>;

/// Runs a piece of work soon, after the current call returns: how tiles get drawn without the
/// `threads` feature. The app passes its UI framework's task queue, so a tile at a time is drawn
/// between frames.
#[cfg(not(feature = "threads"))]
pub type Spawn = Arc<dyn Fn(Box<dyn FnOnce() + Send>) + Send + Sync>;

struct Shared {
    state: Mutex<State>,
    work: Condvar,
    notify: Mutex<Option<Notify>>,
    #[cfg(not(feature = "threads"))]
    spawn: Mutex<Option<Spawn>>,
    /// A step is queued with the spawner (one at a time).
    #[cfg(not(feature = "threads"))]
    stepping: std::sync::atomic::AtomicBool,
}

/// Renders tiles on background threads into a bounded cache.
pub struct PageRenderer {
    shared: Arc<Shared>,
    #[cfg(feature = "threads")]
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl PageRenderer {
    /// `threads` workers (0 picks from the core count), `budget` bytes of cached pixels.
    pub fn new(threads: usize, budget: usize) -> Self {
        #[cfg(feature = "threads")]
        let threads = if threads == 0 {
            std::thread::available_parallelism().map(|n| n.get().saturating_sub(2)).unwrap_or(4).clamp(2, 8)
        } else {
            threads
        };
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                queue: VecDeque::new(),
                in_flight: HashMap::new(),
                cache: HashMap::new(),
                failed: HashSet::new(),
                bytes: 0,
                budget,
                tick: 0,
                rendered: 0,
                evicted: 0,
                shutdown: false,
            }),
            work: Condvar::new(),
            notify: Mutex::new(None),
            #[cfg(not(feature = "threads"))]
            spawn: Mutex::new(None),
            #[cfg(not(feature = "threads"))]
            stepping: std::sync::atomic::AtomicBool::new(false),
        });
        #[cfg(not(feature = "threads"))]
        {
            let _ = threads;
            Self { shared }
        }
        #[cfg(feature = "threads")]
        let threads = (0..threads)
            .map(|i| {
                let shared = shared.clone();
                std::thread::Builder::new().name(format!("page-render-{i}")).spawn(move || worker(shared)).expect("spawn render worker")
            })
            .collect();
        #[cfg(feature = "threads")]
        Self { shared, threads }
    }

    /// Without the `threads` feature: where tiles get drawn, a tile per piece of work (see
    /// [`Spawn`]). Until it's set, tiles are drawn when they're wanted, on the calling thread.
    #[cfg(not(feature = "threads"))]
    pub fn set_spawner(&self, f: impl Fn(Box<dyn FnOnce() + Send>) + Send + Sync + 'static) {
        *self.shared.spawn.lock().unwrap() = Some(Arc::new(f));
    }

    /// With the `threads` feature (turned on by another crate that wants it) tiles are drawn on
    /// the renderer's own threads: nothing to set.
    #[cfg(feature = "threads")]
    pub fn set_spawner(&self, _f: impl Fn(Box<dyn FnOnce() + Send>) + Send + Sync + 'static) {}

    /// Called from a worker thread whenever a tile lands (wake the UI here).
    pub fn set_notify(&self, f: impl Fn() + Send + Sync + 'static) {
        *self.shared.notify.lock().unwrap() = Some(Arc::new(f));
    }

    /// The tile couldn't be drawn (an error, or a panic in the engine): it isn't asked for again.
    pub fn failed(&self, key: &TileKey) -> bool {
        self.shared.state.lock().unwrap().failed.contains(key)
    }

    /// A cached tile, marked as recently used.
    pub fn get(&self, key: &TileKey) -> Option<Arc<Tile>> {
        let mut s = self.shared.state.lock().unwrap();
        s.tick += 1;
        let tick = s.tick;
        s.cache.get_mut(key).map(|e| {
            e.tick = tick;
            e.tile.clone()
        })
    }

    pub fn has(&self, key: &TileKey) -> bool {
        self.shared.state.lock().unwrap().cache.contains_key(key)
    }

    /// Takes a cached tile out of the cache for a view that shows it: its pixels move to the
    /// view instead of being copied, and `put` gives them back when the view lets go. (Copied
    /// only when someone holds the tile from `get` right now.)
    pub fn take(&self, key: &TileKey) -> Option<Tile> {
        let tile = {
            let mut s = self.shared.state.lock().unwrap();
            let e = s.cache.remove(key)?;
            s.bytes -= e.tile.bitmap.byte_len();
            e.tile
        };
        Some(Arc::try_unwrap(tile).unwrap_or_else(|t| Tile { key: t.key, bitmap: t.bitmap.clone(), x: t.x, y: t.y, ms: t.ms, solid: t.solid }))
    }

    /// Gives back a tile `take` lent a view: `lent` with its pixels `data`, under `key` (the
    /// view's: an edit may have renumbered its document since). Dropped when the cache has the
    /// tile again (rendered meanwhile), or its pixels didn't come back whole.
    pub fn put(&self, key: TileKey, lent: &Tile, data: Vec<u8>) {
        if lent.solid.is_none() && data.len() != lent.bitmap.width as usize * lent.bitmap.height as usize * 4 {
            return;
        }
        let mut s = self.shared.state.lock().unwrap();
        if s.cache.contains_key(&key) {
            return;
        }
        s.tick += 1;
        s.bytes += data.len();
        let tick = s.tick;
        let tile = Tile { key, bitmap: Bitmap { data, ..lent.bitmap.clone() }, x: lent.x, y: lent.y, ms: lent.ms, solid: lent.solid };
        s.cache.insert(key, Entry { tile: Arc::new(tile), tick });
        s.evict(&[key].into_iter().collect());
    }

    /// Replace the queue with `jobs` (highest priority first). Jobs already cached or in
    /// flight are skipped; in-flight jobs no longer wanted are told to cancel. Cached entries
    /// for these jobs are kept out of eviction.
    pub fn want(&self, jobs: Vec<TileJob>) {
        let mut s = self.shared.state.lock().unwrap();
        let wanted: HashSet<TileKey> = jobs.iter().map(|j| j.key).collect();
        for (k, c) in &s.in_flight {
            if !wanted.contains(k) {
                c.cancel();
            }
        }
        s.tick += 1;
        let tick = s.tick;
        let mut queue = VecDeque::with_capacity(jobs.len());
        let mut redo = Vec::new();
        for j in jobs {
            let exact = s.cache.get_mut(&j.key).map(|e| {
                e.tick = tick;
                !e.tile.provisional()
            });
            if exact == Some(true) || s.in_flight.contains_key(&j.key) || s.failed.contains(&j.key) {
                continue;
            }
            // Provisional tiles are asked for again, after every tile without pixels: the exact
            // one records the page, and the workers asking for it wait on that.
            if exact.is_some() {
                redo.push(j);
            } else {
                queue.push_back(j);
            }
        }
        queue.extend(redo);
        s.queue = queue;
        drop(s);
        self.shared.work.notify_all();
        #[cfg(not(feature = "threads"))]
        kick(&self.shared);
    }

    /// Drop everything cached or queued for a document (its tab closed).
    pub fn forget(&self, doc: u64) {
        let mut s = self.shared.state.lock().unwrap();
        s.queue.retain(|j| j.key.doc != doc);
        let keys: Vec<TileKey> = s.cache.keys().filter(|k| k.doc == doc).copied().collect();
        for k in keys {
            if let Some(e) = s.cache.remove(&k) {
                s.bytes -= e.tile.bitmap.byte_len();
            }
        }
        drop(s);
        // Idle workers wake to drop their render caches of the closed document.
        self.shared.work.notify_all();
    }

    /// Drop the sharp tiles cached for `pages` of `doc` (another renderer draws them now);
    /// previews stay.
    pub fn forget_tiles(&self, doc: u64, pages: std::ops::Range<usize>) {
        let mut s = self.shared.state.lock().unwrap();
        let keys: Vec<TileKey> = s.cache.keys().filter(|k| k.doc == doc && pages.contains(&(k.page as usize)) && matches!(k.kind, TileKind::Tile { .. })).copied().collect();
        for k in keys {
            if let Some(e) = s.cache.remove(&k) {
                s.bytes -= e.tile.bitmap.byte_len();
            }
        }
    }

    /// Drop the sharp tiles cached for `doc` at scales other than `keep` (quantized): the view
    /// is sharp at a new zoom, and the old zoom's tiles would only hold memory until the budget
    /// pushed them out. Previews stay.
    pub fn forget_other_scales(&self, doc: u64, keep: &[u32]) {
        let mut s = self.shared.state.lock().unwrap();
        let keys: Vec<TileKey> = s.cache.keys().filter(|k| k.doc == doc && matches!(k.kind, TileKind::Tile { .. }) && !keep.contains(&k.scale_q)).copied().collect();
        for k in keys {
            if let Some(e) = s.cache.remove(&k) {
                s.bytes -= e.tile.bitmap.byte_len();
            }
        }
    }

    /// Document `old` gives way to `new` (an edit's preview): what was rendered for its pages
    /// `(old_page, new_page)` is kept under the new document, the rest is dropped. Work queued
    /// for `old` is dropped (the view asks again). A tile's `key` stays the one it was
    /// rendered for.
    pub fn replace_doc(&self, old: u64, new: u64, pages: &[(usize, usize)]) {
        let to: HashMap<u32, Vec<u32>> = pages.iter().fold(HashMap::new(), |mut m, &(a, b)| {
            m.entry(a as u32).or_default().push(b as u32);
            m
        });
        let mut s = self.shared.state.lock().unwrap();
        s.queue.retain(|j| j.key.doc != old);
        let keys: Vec<TileKey> = s.cache.keys().filter(|k| k.doc == old).copied().collect();
        for k in keys {
            let Some(e) = s.cache.remove(&k) else { continue };
            s.bytes -= e.tile.bitmap.byte_len();
            for &p in to.get(&k.page).into_iter().flatten() {
                s.bytes += e.tile.bitmap.byte_len();
                s.cache.insert(TileKey { doc: new, page: p, ..k }, Entry { tile: e.tile.clone(), tick: e.tick });
            }
        }
        s.failed.retain(|k| k.doc != old);
    }

    pub fn set_budget(&self, bytes: usize) {
        let mut s = self.shared.state.lock().unwrap();
        s.budget = bytes;
        s.evict(&HashSet::new());
    }

    pub fn stats(&self) -> CacheStats {
        let s = self.shared.state.lock().unwrap();
        CacheStats {
            bytes: s.bytes,
            budget: s.budget,
            entries: s.cache.len(),
            rendered: s.rendered,
            evicted: s.evicted,
            queued: s.queue.len(),
            in_flight: s.in_flight.len(),
        }
    }

    /// Block until the queue drains or `timeout` passes (headless snapshots, tests, CLI).
    pub fn wait_idle(&self, timeout: std::time::Duration) -> bool {
        let t0 = crate::par::Instant::now();
        // No workers: the queue is drawn here.
        #[cfg(not(feature = "threads"))]
        while let Some((job, cancel)) = next_job(&self.shared) {
            draw(&self.shared, job, cancel);
        }
        while self.busy() {
            if t0.elapsed() > timeout {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        true
    }

    /// True while there is queued or running work.
    pub fn busy(&self) -> bool {
        let s = self.shared.state.lock().unwrap();
        !s.queue.is_empty() || !s.in_flight.is_empty()
    }
}

impl Drop for PageRenderer {
    fn drop(&mut self) {
        self.shared.state.lock().unwrap().shutdown = true;
        self.shared.work.notify_all();
        #[cfg(feature = "threads")]
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

#[cfg(feature = "threads")]
fn worker(shared: Arc<Shared>) {
    crate::memtag::set(crate::memtag::Tag::Render);
    loop {
        let (job, cancel) = {
            let mut s = shared.state.lock().unwrap();
            loop {
                if s.shutdown {
                    return;
                }
                if let Some(job) = s.queue.pop_front() {
                    let cancel = CancelToken::new();
                    s.in_flight.insert(job.key, cancel.clone());
                    break (job, cancel);
                }
                // Idle: let go of closed documents' render caches (`forget` wakes us for it).
                drop(s);
                crate::hayro::raster::trim_thread_caches();
                s = shared.state.lock().unwrap();
                if s.shutdown || !s.queue.is_empty() {
                    continue;
                }
                s = shared.work.wait(s).unwrap();
            }
        };
        draw(&shared, job, cancel);
    }
}

/// Whether a job's layers moved since it was asked for: a toggle makes its pixels wrong.
fn stale(job: &TileJob) -> bool {
    job.doc.has_ocgs() && job.key.layers != job.doc.layer_generation()
}

/// Draws one job into the cache and tells the UI when it lands.
fn draw(shared: &Shared, job: TileJob, cancel: CancelToken) {
    if stale(&job) {
        shared.state.lock().unwrap().in_flight.remove(&job.key);
        return;
    }
    let t0 = crate::par::Instant::now();
    let mut req = job.key.request();
    // A tile that already has a placeholder waits for the exact one.
    req.provisional_ok = !shared.state.lock().unwrap().cache.contains_key(&job.key);
    let result = job.doc.render(&req, &cancel).map(|mut bitmap| {
        let solid = solid_colour(&bitmap.data);
        if solid.is_some() {
            bitmap.data = Vec::new();
        }
        (bitmap, solid)
    });
    let ms = t0.elapsed().as_secs_f32() * 1000.0;
    let landed = {
        let mut s = shared.state.lock().unwrap();
        s.in_flight.remove(&job.key);
        // A toggle while the page was drawn: its pixels are the old state's, so drop them (the
        // view asks again with the new generation).
        if stale(&job) {
            return;
        }
        match result {
            Ok((bitmap, solid)) => {
                // A placeholder: the exact tile goes to the back of the queue, after the
                // other placeholders.
                if bitmap.provisional && !s.queue.iter().any(|j| j.key == job.key) {
                    s.queue.push_back(job.clone());
                    shared.work.notify_one();
                }
                let (x, y) = match job.key.kind {
                    TileKind::Preview => (0, 0),
                    TileKind::Tile { col, row } => (col as u32 * TILE, row as u32 * TILE),
                };
                s.tick += 1;
                s.rendered += 1;
                s.bytes += bitmap.byte_len();
                let tick = s.tick;
                if let Some(old) = s.cache.insert(job.key, Entry { tile: Arc::new(Tile { key: job.key, bitmap, x, y, ms, solid }), tick }) {
                    s.bytes -= old.tile.bitmap.byte_len();
                }
                let keep: HashSet<TileKey> = [job.key].into_iter().collect();
                s.evict(&keep);
                true
            }
            Err(e) if e.kind == crate::error::ErrorKind::Cancelled => false,
            Err(_) => {
                s.failed.insert(job.key);
                false
            }
        }
    };
    if landed && let Some(n) = shared.notify.lock().unwrap().clone() {
        n();
    }
}

/// The next job, marked in flight.
#[cfg(not(feature = "threads"))]
fn next_job(shared: &Shared) -> Option<(TileJob, CancelToken)> {
    let mut s = shared.state.lock().unwrap();
    let job = s.queue.pop_front()?;
    let cancel = CancelToken::new();
    s.in_flight.insert(job.key, cancel.clone());
    Some((job, cancel))
}

/// Queues a step with the spawner unless one is queued; with no spawner, draws the queue now.
#[cfg(not(feature = "threads"))]
fn kick(shared: &Arc<Shared>) {
    use std::sync::atomic::Ordering;
    let spawn = shared.spawn.lock().unwrap().clone();
    let Some(spawn) = spawn else {
        while let Some((job, cancel)) = next_job(shared) {
            draw(shared, job, cancel);
        }
        return;
    };
    if !shared.stepping.swap(true, Ordering::AcqRel) {
        let shared = shared.clone();
        spawn(Box::new(move || step(shared)));
    }
}

/// One tile, then the next step queued while there's more: frames and input get their turn
/// between tiles.
#[cfg(not(feature = "threads"))]
fn step(shared: Arc<Shared>) {
    use std::sync::atomic::Ordering;
    shared.stepping.store(false, Ordering::Release);
    if shared.state.lock().unwrap().shutdown {
        return;
    }
    match next_job(&shared) {
        Some((job, cancel)) => {
            draw(&shared, job, cancel);
            kick(&shared);
        }
        // Idle: let go of closed documents' render caches.
        None => crate::hayro::raster::trim_thread_caches(),
    }
}
