use std::{
    alloc::{self, handle_alloc_error},
    cell::Cell,
    num::NonZeroUsize,
    ops::{Deref, DerefMut},
    ptr::{self, NonNull},
    rc::Rc,
};

struct ArenaElement {
    value: *mut u8,
    drop: unsafe fn(*mut u8),
}

impl Drop for ArenaElement {
    #[inline(always)]
    fn drop(&mut self) {
        unsafe { (self.drop)(self.value) };
    }
}

struct Chunk {
    start: *mut u8,
    end: *mut u8,
    offset: *mut u8,
}

impl Drop for Chunk {
    fn drop(&mut self) {
        unsafe {
            let chunk_size = self.end.offset_from_unsigned(self.start);
            // SAFETY: This succeeded during allocation.
            let layout = alloc::Layout::from_size_align_unchecked(chunk_size, 1);
            alloc::dealloc(self.start, layout);
        }
    }
}

impl Chunk {
    fn new(chunk_size: NonZeroUsize) -> Self {
        // this only fails if chunk_size is unreasonably huge
        let layout = alloc::Layout::from_size_align(chunk_size.get(), 1).unwrap();
        let start = unsafe { alloc::alloc(layout) };
        if start.is_null() {
            handle_alloc_error(layout);
        }
        let end = unsafe { start.add(chunk_size.get()) };
        Self {
            start,
            end,
            offset: start,
        }
    }

    #[inline(always)]
    fn allocate(&mut self, layout: alloc::Layout) -> Option<NonNull<u8>> {
        let base = self.offset.addr();
        let mask = layout.align() - 1;
        let aligned_addr = base.checked_add(mask)? & !mask;
        let next_addr = aligned_addr.checked_add(layout.size())?;

        if next_addr <= self.end.addr() {
            let aligned = self.offset.with_addr(aligned_addr);
            self.offset = self.offset.with_addr(next_addr);
            Some(unsafe { NonNull::new_unchecked(aligned) })
        } else {
            None
        }
    }

    fn capacity(&self) -> usize {
        unsafe { self.end.offset_from_unsigned(self.start) }
    }

    fn reset(&mut self) {
        self.offset = self.start;
    }
}

const INITIAL_CHUNK_SIZE: usize = 16 * 1024;
const REGULAR_CHUNK_CAP: usize = 256 * 1024;
const TRIM_WINDOW: u8 = 8;
const LOW_WATER_STREAK: u8 = 2;
const MIN_ELEMENTS_TRIM_CAP: usize = 256;

pub struct Arena {
    chunks: Vec<Chunk>,
    elements: Vec<ArenaElement>,
    generation: Rc<Cell<u64>>,
    current_generation: u64,
    current_chunk_index: usize,
    chunk_size: NonZeroUsize,
    scope_depth: usize,
    used_chunks: usize,
    peak_used_chunks: usize,
    peak_elements: usize,
    clears_since_trim: u8,
    low_water_streak: u8,
    low_water_peak_chunks: usize,
    low_water_peak_elements: usize,
}

impl Drop for Arena {
    fn drop(&mut self) {
        self.force_clear();
    }
}

impl Arena {
    pub fn new(chunk_size: usize) -> Self {
        let chunk_size = NonZeroUsize::try_from(chunk_size).unwrap();
        Self {
            chunks: Vec::new(),
            elements: Vec::new(),
            generation: Rc::new(Cell::new(0)),
            current_generation: 0,
            current_chunk_index: 0,
            chunk_size,
            scope_depth: 0,
            used_chunks: 0,
            peak_used_chunks: 0,
            peak_elements: 0,
            clears_since_trim: 0,
            low_water_streak: 0,
            low_water_peak_chunks: 0,
            low_water_peak_elements: 0,
        }
    }

    pub fn capacity(&self) -> usize {
        self.chunks.iter().map(Chunk::capacity).sum()
    }

    pub(crate) fn generation(&self) -> u64 {
        self.current_generation
    }

    /// Marks the start of a scope (e.g. a window draw) whose allocations must stay
    /// live until the scope ends, even if `clear` is called by a nested scope in
    /// the meantime.
    pub fn begin_scope(&mut self) {
        self.scope_depth += 1;
    }

    /// Ends the innermost scope started with `begin_scope`.
    ///
    /// Panics if no scope is active: an unbalanced `end_scope` would let `clear`
    /// run while an enclosing scope still references arena memory, which is
    /// exactly the use-after-free this bookkeeping exists to prevent, so failing
    /// loudly here is preferable.
    pub fn end_scope(&mut self) {
        self.scope_depth = self
            .scope_depth
            .checked_sub(1)
            .expect("Arena::end_scope called without a matching begin_scope");
    }

    /// Drops all allocations and resets the arena, unless a scope is still active.
    ///
    /// When a draw triggers a nested draw (e.g. re-entrant window procedure
    /// invocations on Windows, or opening a window from within a draw), the nested
    /// draw's clear must not free memory the outer draw still references, so it is
    /// deferred: the outer draw's own clear will drop both draws' allocations.
    pub fn clear(&mut self) {
        if self.scope_depth == 0 {
            self.force_clear();
        } else {
            log::debug!(
                "deferring arena clear; {} enclosing scope(s) still active",
                self.scope_depth
            );
        }
    }

    fn force_clear(&mut self) {
        self.current_generation = self
            .current_generation
            .checked_add(1)
            .expect("arena generation exhausted");
        self.generation.set(self.current_generation);
        crate::element::advance_global_id_epoch();
        let elements_used = self.elements.len();
        self.elements.clear();
        for chunk in self.chunks.iter_mut().take(self.used_chunks) {
            chunk.reset();
        }
        let used = self.used_chunks;
        self.current_chunk_index = 0;
        self.used_chunks = 0;

        self.peak_used_chunks = self.peak_used_chunks.max(used);
        self.peak_elements = self.peak_elements.max(elements_used);
        self.clears_since_trim = self.clears_since_trim.saturating_add(1);

        if used * 2 < self.chunks.len() {
            self.low_water_streak = self.low_water_streak.saturating_add(1);
            self.low_water_peak_chunks = self.low_water_peak_chunks.max(used);
            self.low_water_peak_elements = self.low_water_peak_elements.max(elements_used);
        } else {
            self.low_water_streak = 0;
            self.low_water_peak_chunks = 0;
            self.low_water_peak_elements = 0;
        }

        let trim_target = if self.low_water_streak >= LOW_WATER_STREAK {
            Some((self.low_water_peak_chunks, self.low_water_peak_elements))
        } else if self.clears_since_trim >= TRIM_WINDOW {
            Some((self.peak_used_chunks, self.peak_elements))
        } else {
            None
        };

        if let Some((keep_chunks, keep_elements)) = trim_target {
            let keep = keep_chunks.min(self.chunks.len());
            if keep < self.chunks.len() {
                self.chunks.truncate(keep);
            }
            if keep == 0 && self.elements.capacity() > 0 {
                self.elements.shrink_to(0);
            } else if self.elements.capacity()
                > keep_elements.saturating_mul(2).max(MIN_ELEMENTS_TRIM_CAP)
            {
                self.elements
                    .shrink_to(keep_elements.max(MIN_ELEMENTS_TRIM_CAP / 2));
            }
            self.peak_used_chunks = 0;
            self.peak_elements = 0;
            self.clears_since_trim = 0;
            self.low_water_streak = 0;
            self.low_water_peak_chunks = 0;
            self.low_water_peak_elements = 0;
        }
    }

    #[inline(always)]
    pub fn alloc<T>(&mut self, f: impl FnOnce() -> T) -> ArenaBox<T> {
        #[inline(always)]
        unsafe fn inner_writer<T, F>(ptr: *mut T, f: F)
        where
            F: FnOnce() -> T,
        {
            unsafe { ptr::write(ptr, f()) };
        }

        unsafe fn drop<T>(ptr: *mut u8) {
            unsafe { std::ptr::drop_in_place(ptr.cast::<T>()) };
        }

        let layout = alloc::Layout::new::<T>();
        let ptr = if let Some(current_chunk) = self.chunks.get_mut(self.current_chunk_index)
            && let Some(ptr) = current_chunk.allocate(layout)
        {
            if self.used_chunks == 0 {
                self.used_chunks = 1;
            }
            ptr.as_ptr()
        } else {
            self.allocate_next_chunk(layout)
        };

        unsafe { inner_writer(ptr.cast(), f) };
        if std::mem::needs_drop::<T>() {
            self.elements.push(ArenaElement {
                value: ptr,
                drop: drop::<T>,
            });
        }

        ArenaBox {
            ptr: ptr.cast(),
            generation: self.generation.clone(),
            allocated_at: self.current_generation,
        }
    }

    fn next_chunk_size(&self, layout: alloc::Layout) -> NonZeroUsize {
        let max_chunk = self.chunk_size.get();
        let needed = layout
            .size()
            .saturating_add(layout.align().saturating_sub(1));
        let size = if layout.size() > max_chunk {
            needed
        } else if max_chunk <= INITIAL_CHUNK_SIZE {
            max_chunk
        } else {
            let cap = max_chunk.min(REGULAR_CHUNK_CAP);
            let prev = self.chunks.last().map_or(0, Chunk::capacity);
            let progressive = if prev == 0 {
                INITIAL_CHUNK_SIZE
            } else {
                prev.saturating_mul(2).min(cap)
            };
            progressive.max(needed).min(max_chunk)
        };
        NonZeroUsize::new(size).unwrap_or(self.chunk_size)
    }

    #[inline(never)]
    fn allocate_next_chunk(&mut self, layout: alloc::Layout) -> *mut u8 {
        if !self.chunks.is_empty() {
            self.current_chunk_index += 1;
            while self.current_chunk_index < self.chunks.len() {
                if let Some(pointer) = self.chunks[self.current_chunk_index].allocate(layout) {
                    self.used_chunks = self.used_chunks.max(self.current_chunk_index + 1);
                    return pointer.as_ptr();
                }
                self.current_chunk_index += 1;
            }
        }
        let next_size = self.next_chunk_size(layout);
        self.chunks.push(Chunk::new(next_size));
        self.current_chunk_index = self.chunks.len() - 1;
        self.used_chunks = self.chunks.len();
        log::trace!(
            "increased element arena capacity to {}kb",
            self.capacity() / 1024,
        );
        let current_chunk = &mut self.chunks[self.current_chunk_index];
        if let Some(pointer) = current_chunk.allocate(layout) {
            pointer.as_ptr()
        } else {
            panic!(
                "Arena chunk_size of {} is too small to allocate {} bytes",
                self.chunk_size,
                layout.size()
            );
        }
    }
}

pub struct ArenaBox<T: ?Sized> {
    ptr: *mut T,
    allocated_at: u64,
    generation: Rc<Cell<u64>>,
}

impl<T: ?Sized> ArenaBox<T> {
    #[inline(always)]
    pub fn map<U: ?Sized>(mut self, f: impl FnOnce(&mut T) -> &mut U) -> ArenaBox<U> {
        ArenaBox {
            ptr: f(&mut self),
            generation: self.generation,
            allocated_at: self.allocated_at,
        }
    }

    #[inline(always)]
    fn validate(&self) {
        if self.generation.get() != self.allocated_at {
            arena_cleared_panic();
        }
    }
}

#[cold]
#[inline(never)]
fn arena_cleared_panic() -> ! {
    panic!("attempted to dereference an ArenaRef after its Arena was cleared");
}

impl<T: ?Sized> Deref for ArenaBox<T> {
    type Target = T;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        self.validate();
        unsafe { &*self.ptr }
    }
}

impl<T: ?Sized> DerefMut for ArenaBox<T> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.validate();
        unsafe { &mut *self.ptr }
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use super::*;

    #[test]
    fn test_arena() {
        let mut arena = Arena::new(1024);
        let a = arena.alloc(|| 1u64);
        let b = arena.alloc(|| 2u32);
        let c = arena.alloc(|| 3u16);
        let d = arena.alloc(|| 4u8);
        assert_eq!(*a, 1);
        assert_eq!(*b, 2);
        assert_eq!(*c, 3);
        assert_eq!(*d, 4);

        arena.clear();
        let a = arena.alloc(|| 5u64);
        let b = arena.alloc(|| 6u32);
        let c = arena.alloc(|| 7u16);
        let d = arena.alloc(|| 8u8);
        assert_eq!(*a, 5);
        assert_eq!(*b, 6);
        assert_eq!(*c, 7);
        assert_eq!(*d, 8);

        // Ensure drop gets called.
        let dropped = Rc::new(Cell::new(false));
        struct DropGuard(Rc<Cell<bool>>);
        impl Drop for DropGuard {
            fn drop(&mut self) {
                self.0.set(true);
            }
        }
        arena.alloc(|| DropGuard(dropped.clone()));
        arena.clear();
        assert!(dropped.get());
    }

    #[test]
    fn test_arena_grow() {
        let mut arena = Arena::new(8);
        arena.alloc(|| 1u64);
        arena.alloc(|| 2u64);

        assert_eq!(arena.capacity(), 16);

        arena.alloc(|| 3u32);
        arena.alloc(|| 4u32);

        assert_eq!(arena.capacity(), 24);
    }

    #[test]
    fn test_arena_alignment() {
        let mut arena = Arena::new(256);
        let x1 = arena.alloc(|| 1u8);
        let x2 = arena.alloc(|| 2u16);
        let x3 = arena.alloc(|| 3u32);
        let x4 = arena.alloc(|| 4u64);
        let x5 = arena.alloc(|| 5u64);

        assert_eq!(*x1, 1);
        assert_eq!(*x2, 2);
        assert_eq!(*x3, 3);
        assert_eq!(*x4, 4);
        assert_eq!(*x5, 5);

        assert_eq!(x1.ptr.align_offset(std::mem::align_of_val(&*x1)), 0);
        assert_eq!(x2.ptr.align_offset(std::mem::align_of_val(&*x2)), 0);
    }

    #[test]
    #[should_panic(expected = "attempted to dereference an ArenaRef after its Arena was cleared")]
    fn test_arena_use_after_clear() {
        let mut arena = Arena::new(16);
        let value = arena.alloc(|| 1u64);

        arena.clear();
        let _read_value = *value;
    }

    #[test]
    #[should_panic(expected = "after its Arena was cleared")]
    fn stale_after_arena_drop() {
        let mut arena = Arena::new(64);
        let value = arena.alloc(|| 42);
        drop(arena);
        let _ = *value;
    }

    #[test]
    fn test_clear_deferred_while_scope_active() {
        struct DropCounter(Rc<Cell<usize>>);
        impl Drop for DropCounter {
            fn drop(&mut self) {
                self.0.set(self.0.get() + 1);
            }
        }

        let drops = Rc::new(Cell::new(0));
        let mut arena = Arena::new(1024);

        // Outer draw starts and allocates.
        arena.begin_scope();
        let outer = arena.alloc(|| 42u64);
        arena.alloc({
            let drops = drops.clone();
            || DropCounter(drops)
        });

        // Nested draw runs to completion and requests a clear.
        arena.begin_scope();
        let inner = arena.alloc(|| 7u64);
        arena.alloc({
            let drops = drops.clone();
            || DropCounter(drops)
        });
        arena.end_scope();
        arena.clear();

        // The clear must be deferred: the outer draw's allocations are still live.
        assert_eq!(*outer, 42);
        assert_eq!(*inner, 7);
        assert_eq!(drops.get(), 0);

        // Once the outer draw finishes, its clear drops both draws' allocations.
        arena.end_scope();
        arena.clear();
        assert_eq!(drops.get(), 2);
    }

    #[test]
    fn test_clear_without_scope_is_immediate() {
        let mut arena = Arena::new(1024);
        let value = arena.alloc(|| 1u64);
        assert_eq!(*value, 1);
        arena.clear();
        assert_ne!(value.generation.get(), value.allocated_at);
    }

    #[test]
    #[should_panic(expected = "Arena::end_scope called without a matching begin_scope")]
    fn test_unbalanced_end_scope_panics() {
        let mut arena = Arena::new(1024);
        arena.begin_scope();
        arena.end_scope();
        arena.end_scope();
    }

    #[test]
    fn oversized_allocations_get_a_chunk_of_their_own() {
        let mut arena = Arena::new(64);
        let big = arena.alloc(|| [7u8; 1000]);
        assert_eq!(big[999], 7);
        let small = arena.alloc(|| 3u64);
        assert_eq!(*small, 3);
        assert!(arena.capacity() >= 1000 + 64);
    }

    #[test]
    fn test_arena_lazy_progressive_and_trim() {
        let mut arena = Arena::new(1024 * 1024);
        assert_eq!(arena.capacity(), 0);
        arena.alloc(|| 1u64);
        assert_eq!(arena.capacity(), INITIAL_CHUNK_SIZE);

        for _ in 0..800 {
            arena.alloc(|| [0u8; 1024]);
        }
        let peak_cap = arena.capacity();
        assert!(peak_cap >= 800 * 1024);

        arena.clear();
        assert_eq!(arena.capacity(), peak_cap);

        arena.alloc(|| 2u64);
        arena.clear();
        arena.alloc(|| 3u64);
        arena.clear();
        assert_eq!(arena.capacity(), INITIAL_CHUNK_SIZE);

        for _ in 0..TRIM_WINDOW {
            arena.clear();
        }
        assert_eq!(arena.capacity(), 0);
    }
}
