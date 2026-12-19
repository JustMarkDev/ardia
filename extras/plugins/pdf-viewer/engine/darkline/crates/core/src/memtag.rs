//! What memory is for: a thread-local category (`Tag`) each worker sets for itself, and
//! `Counting`, a global allocator over the system's that charges every allocation to the category
//! current when it was made (kept in a header, so a free on another thread is charged right). The
//! desktop app installs `Counting` only with its `alloc-stats` feature; otherwise setting a tag is
//! a thread-local write and nothing is counted. `report` gives live bytes per category and the
//! categories at the highest total so far.
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

/// A category of allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Tag {
    Other = 0,
    /// The UI thread: layout, text, the app's state.
    Ui,
    /// Opening documents: parsing, the page tree, outlines.
    Open,
    /// Rendering tiles and previews (CPU).
    Render,
    /// Recording display lists.
    Record,
    /// Building and drawing GPU scenes.
    Scene,
    /// Text pages (selection, prefetch).
    Text,
    /// Searching and building the text index.
    Index,
    /// Recognising text.
    Ocr,
    /// Edits, saves and print jobs.
    Edit,
    /// Finished bitmaps (tiles, previews), kept in caches.
    Pixels,
}

pub const TAGS: usize = 11;
const NAMES: [&str; TAGS] = ["other", "ui", "open", "render", "record", "scene", "text", "index", "ocr", "edit", "pixels"];

thread_local! {
    static TAG: Cell<u8> = const { Cell::new(0) };
    /// Net bytes this thread allocated since `watch`, and the most it reached.
    static NET: Cell<(isize, isize)> = const { Cell::new((0, 0)) };
}

/// Start watching this thread's net allocations (counting allocator only).
pub fn watch() {
    let _ = NET.try_with(|n| n.set((0, 0)));
}

/// The most this thread had allocated net since `watch`, in bytes.
pub fn watched_high() -> isize {
    NET.try_with(|n| n.get().1).unwrap_or(0)
}

/// This thread's allocations from now on are `tag`'s.
pub fn set(tag: Tag) {
    let _ = TAG.try_with(|t| t.set(tag as u8));
}

/// `tag` until the guard is dropped, then the thread's tag again.
#[must_use]
pub fn scope(tag: Tag) -> Scope {
    Scope(TAG.try_with(|t| t.replace(tag as u8)).unwrap_or(0))
}

pub struct Scope(u8);

impl Drop for Scope {
    fn drop(&mut self) {
        let _ = TAG.try_with(|t| t.set(self.0));
    }
}

#[allow(clippy::declare_interior_mutable_const)]
const ZERO: AtomicIsize = AtomicIsize::new(0);
static LIVE: [AtomicIsize; TAGS] = [ZERO; TAGS];
static AT_PEAK: [AtomicIsize; TAGS] = [ZERO; TAGS];
static TOTAL: AtomicIsize = AtomicIsize::new(0);
static PEAK: AtomicIsize = AtomicIsize::new(0);
static INSTALLED: AtomicBool = AtomicBool::new(false);

/// The system allocator, counting by `Tag`.
pub struct Counting;

/// Room before the block for its tag, keeping the caller's alignment.
fn header(l: Layout) -> Option<(Layout, usize)> {
    let off = l.align().max(8);
    Layout::from_size_align(l.size().checked_add(off)?, off).ok().map(|w| (w, off))
}

fn account(tag: u8, bytes: isize) {
    let _ = NET.try_with(|n| {
        let (net, high) = n.get();
        n.set((net + bytes, high.max(net + bytes)));
    });
    LIVE[tag as usize % TAGS].fetch_add(bytes, Ordering::Relaxed);
    let total = TOTAL.fetch_add(bytes, Ordering::Relaxed) + bytes;
    // A new high a megabyte past the last: note what each category held (racy, close enough).
    if bytes > 0 && total > PEAK.load(Ordering::Relaxed) + (1 << 20) {
        PEAK.store(total, Ordering::Relaxed);
        for (p, l) in AT_PEAK.iter().zip(LIVE.iter()) {
            p.store(l.load(Ordering::Relaxed), Ordering::Relaxed);
        }
    }
}

// SAFETY: every block is the system allocator's, offset by a header that holds its tag; the
// caller's layout is honoured (size and alignment) and given back unchanged on free.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let Some((w, off)) = header(l) else { return std::ptr::null_mut() };
        // SAFETY: `w` has a non-zero size (the header).
        let p = unsafe { System.alloc(w) };
        if p.is_null() {
            return p;
        }
        INSTALLED.store(true, Ordering::Relaxed);
        let tag = TAG.try_with(|t| t.get()).unwrap_or(0);
        // SAFETY: `off` >= 8 bytes of the block lie before the caller's pointer.
        unsafe {
            let user = p.add(off);
            *user.sub(1) = tag;
            account(tag, l.size() as isize);
            user
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, l: Layout) {
        let Some((w, off)) = header(l) else { return };
        // SAFETY: `ptr` came from `alloc` with this layout: its tag is the byte before it and the
        // block starts `off` bytes earlier.
        unsafe {
            account(*ptr.sub(1), -(l.size() as isize));
            System.dealloc(ptr.sub(off), w);
        }
    }
}

/// Whether `Counting` is the allocator (it has counted something).
pub fn installed() -> bool {
    INSTALLED.load(Ordering::Relaxed)
}

/// Live MB per category (largest first), the total, and each category at the highest total.
pub fn report() -> String {
    let mb = |b: isize| b as f64 / 1048576.0;
    let mut live: Vec<(usize, isize)> = LIVE.iter().map(|a| a.load(Ordering::Relaxed)).enumerate().collect();
    live.sort_by_key(|(_, b)| std::cmp::Reverse(*b));
    let mut peak: Vec<(usize, isize)> = AT_PEAK.iter().map(|a| a.load(Ordering::Relaxed)).enumerate().collect();
    peak.sort_by_key(|(_, b)| std::cmp::Reverse(*b));
    let fmt = |v: &[(usize, isize)]| v.iter().filter(|(_, b)| b.abs() >= 1 << 19).map(|(i, b)| format!("{} {:.0}", NAMES[*i], mb(*b))).collect::<Vec<_>>().join(", ");
    format!(
        "allocated now {:.0} MB ({}); highest {:.0} MB ({})",
        mb(TOTAL.load(Ordering::Relaxed)),
        fmt(&live),
        mb(PEAK.load(Ordering::Relaxed)),
        fmt(&peak)
    )
}
