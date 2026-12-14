use crate::{Font, FontId, LineLayout, Pixels, ShapedGlyph, SharedString, TextRun, WrapBoundary};
use smallvec::SmallVec;
use std::cell::UnsafeCell;
use std::sync::Arc;

const CLASS_FALLBACK: u8 = 0;
const CLASS_AL: u8 = 1;
const CLASS_NU: u8 = 2;
const CLASS_HY: u8 = 3;
const CLASS_IS: u8 = 4;
const CLASS_SP: u8 = 5;
const CLASS_EX: u8 = 6;
const CLASS_SY: u8 = 7;

const fn build_ascii_classes() -> [u8; 256] {
    let mut table = [CLASS_FALLBACK; 256];
    let mut b = b'A';
    while b <= b'Z' {
        table[b as usize] = CLASS_AL;
        b += 1;
    }
    let mut b = b'a';
    while b <= b'z' {
        table[b as usize] = CLASS_AL;
        b += 1;
    }
    table[b'_' as usize] = CLASS_AL;
    table[b'#' as usize] = CLASS_AL;
    table[b'&' as usize] = CLASS_AL;
    table[b'*' as usize] = CLASS_AL;
    table[b'<' as usize] = CLASS_AL;
    table[b'=' as usize] = CLASS_AL;
    table[b'>' as usize] = CLASS_AL;
    table[b'@' as usize] = CLASS_AL;
    table[b'^' as usize] = CLASS_AL;
    table[b'`' as usize] = CLASS_AL;
    table[b'~' as usize] = CLASS_AL;

    let mut b = b'0';
    while b <= b'9' {
        table[b as usize] = CLASS_NU;
        b += 1;
    }

    table[b' ' as usize] = CLASS_SP;
    table[b',' as usize] = CLASS_IS;
    table[b'.' as usize] = CLASS_IS;
    table[b':' as usize] = CLASS_IS;
    table[b';' as usize] = CLASS_IS;
    table[b'!' as usize] = CLASS_EX;
    table[b'?' as usize] = CLASS_EX;
    table[b'-' as usize] = CLASS_HY;
    table[b'/' as usize] = CLASS_SY;
    table
}

static ASCII_CLASSES: [u8; 256] = build_ascii_classes();

const fn build_pair_break_mask() -> u64 {
    let mut mask = 0u64;
    mask |= 1u64 << (((CLASS_SP as usize) << 3) | (CLASS_AL as usize));
    mask |= 1u64 << (((CLASS_SP as usize) << 3) | (CLASS_NU as usize));
    mask |= 1u64 << (((CLASS_SP as usize) << 3) | (CLASS_HY as usize));
    mask |= 1u64 << (((CLASS_EX as usize) << 3) | (CLASS_AL as usize));
    mask |= 1u64 << (((CLASS_EX as usize) << 3) | (CLASS_NU as usize));
    mask |= 1u64 << (((CLASS_HY as usize) << 3) | (CLASS_AL as usize));
    mask |= 1u64 << (((CLASS_SY as usize) << 3) | (CLASS_AL as usize));
    mask
}

const PAIR_BREAK_MASK: u64 = build_pair_break_mask();

#[inline]
pub(crate) fn compute_wrap_boundaries_ascii(
    glyphs: &[ShapedGlyph],
    total_width: Pixels,
    bytes: &[u8],
    wrap_width: Pixels,
    max_lines: Option<usize>,
) -> Option<SmallVec<[WrapBoundary; 1]>> {
    let len = bytes.len();
    if glyphs.len() != len || len == 0 {
        return None;
    }

    let max_boundaries = max_lines.map(|count| count.saturating_sub(1));
    let mut boundaries = if total_width.0 > wrap_width.0 * 2.0 && wrap_width.0 > 0.0 {
        let est = ((total_width.0 / wrap_width.0) as usize + 2).min(256);
        let cap = max_boundaries.map_or(est, |limit| est.min(limit));
        SmallVec::with_capacity(cap)
    } else {
        SmallVec::new()
    };

    let g_ptr = glyphs.as_ptr();
    let b_ptr = bytes.as_ptr();
    let wrap_w = wrap_width.0;
    let total_w = total_width.0;

    let mut prev_class = 0usize;
    let mut last_candidate_ix = usize::MAX;
    let mut last_candidate_x = 0.0f32;
    let mut last_boundary = 0usize;
    let mut last_boundary_x = 0.0f32;

    let last_ix = len - 1;
    let mut curr_x = unsafe { (*g_ptr).position.x.0 };
    let mut hit_limit = false;
    let mut start_ix = 0usize;

    while start_ix < last_ix && unsafe { *b_ptr.add(start_ix) } == b' ' {
        let glyph = unsafe { &*g_ptr.add(start_ix) };
        if glyph.index != start_ix {
            return None;
        }
        let next_x = unsafe { (*g_ptr.add(start_ix + 1)).position.x.0 };
        if next_x - last_boundary_x > wrap_w && start_ix > last_boundary {
            if let Some(limit) = max_boundaries
                && boundaries.len() >= limit
            {
                hit_limit = true;
                break;
            }
            last_boundary = start_ix;
            last_boundary_x = curr_x;
            boundaries.push(WrapBoundary {
                run_ix: 0,
                glyph_ix: last_boundary,
            });
        }
        curr_x = next_x;
        start_ix += 1;
    }

    if !hit_limit {
        for i in start_ix..last_ix {
            let glyph = unsafe { &*g_ptr.add(i) };
            if glyph.index != i {
                return None;
            }
            let byte = unsafe { *b_ptr.add(i) };
            let class = unsafe { *ASCII_CLASSES.get_unchecked(byte as usize) } as usize;
            if class == 0 {
                return None;
            }
            if ((PAIR_BREAK_MASK >> ((prev_class << 3) | class)) & 1) != 0 {
                last_candidate_ix = i;
                last_candidate_x = curr_x;
            }
            prev_class = class;

            let next_x = unsafe { (*g_ptr.add(i + 1)).position.x.0 };

            if next_x - last_boundary_x > wrap_w && i > last_boundary {
                if let Some(limit) = max_boundaries
                    && boundaries.len() >= limit
                {
                    hit_limit = true;
                    break;
                }
                if last_candidate_ix != usize::MAX {
                    last_boundary = last_candidate_ix;
                    last_boundary_x = last_candidate_x;
                    last_candidate_ix = usize::MAX;
                } else {
                    last_boundary = i;
                    last_boundary_x = curr_x;
                }
                boundaries.push(WrapBoundary {
                    run_ix: 0,
                    glyph_ix: last_boundary,
                });
            }
            curr_x = next_x;
        }
    }

    if !hit_limit {
        let glyph = unsafe { &*g_ptr.add(last_ix) };
        if glyph.index != last_ix {
            return None;
        }
        let byte = unsafe { *b_ptr.add(last_ix) };
        let class = unsafe { *ASCII_CLASSES.get_unchecked(byte as usize) } as usize;
        if class == 0 {
            return None;
        }
        if ((PAIR_BREAK_MASK >> ((prev_class << 3) | class)) & 1) != 0 {
            last_candidate_ix = last_ix;
        }
        if total_w - last_boundary_x > wrap_w && last_ix > last_boundary {
            if max_boundaries.is_none_or(|limit| boundaries.len() < limit) {
                if last_candidate_ix != usize::MAX {
                    last_boundary = last_candidate_ix;
                } else {
                    last_boundary = last_ix;
                }
                boundaries.push(WrapBoundary {
                    run_ix: 0,
                    glyph_ix: last_boundary,
                });
            }
        }
    }

    Some(boundaries)
}

#[inline(always)]
fn fast_short_bytes_eq(a: &[u8], b: &[u8]) -> bool {
    let len = a.len();
    if len != b.len() {
        return false;
    }
    if len == 0 {
        return true;
    }
    let ap = a.as_ptr();
    let bp = b.as_ptr();
    if ap == bp {
        return true;
    }
    unsafe {
        if len >= 8 {
            let a0 = (ap as *const u64).read_unaligned();
            let b0 = (bp as *const u64).read_unaligned();
            let a1 = (ap.add(len - 8) as *const u64).read_unaligned();
            let b1 = (bp.add(len - 8) as *const u64).read_unaligned();
            if len <= 16 {
                return ((a0 ^ b0) | (a1 ^ b1)) == 0;
            }
            if ((a0 ^ b0) | (a1 ^ b1)) != 0 {
                return false;
            }
            if len <= 24 {
                let a2 = (ap.add(8) as *const u64).read_unaligned();
                let b2 = (bp.add(8) as *const u64).read_unaligned();
                return a2 == b2;
            }
        } else if len >= 4 {
            let a0 = (ap as *const u32).read_unaligned();
            let b0 = (bp as *const u32).read_unaligned();
            let a1 = (ap.add(len - 4) as *const u32).read_unaligned();
            let b1 = (bp.add(len - 4) as *const u32).read_unaligned();
            return ((a0 ^ b0) | (a1 ^ b1)) == 0;
        } else {
            let a0 = *ap;
            let b0 = *bp;
            let a1 = *ap.add(len >> 1);
            let b1 = *bp.add(len >> 1);
            let a2 = *ap.add(len - 1);
            let b2 = *bp.add(len - 1);
            return ((a0 ^ b0) | (a1 ^ b1) | (a2 ^ b2)) == 0;
        }
    }
    a == b
}

#[inline(always)]
pub(crate) fn fast_font_eq(a: &Font, b: &Font) -> bool {
    if a.weight.0.to_bits() != b.weight.0.to_bits() || a.style != b.style {
        return false;
    }
    if !fast_short_bytes_eq(a.family.as_bytes(), b.family.as_bytes()) {
        return false;
    }
    if Arc::ptr_eq(&a.features.0, &b.features.0) && a.fallbacks.is_none() && b.fallbacks.is_none() {
        return true;
    }
    a.features == b.features && a.fallbacks == b.fallbacks
}

#[inline(always)]
fn pinned_shared_str_ptr(text: &SharedString) -> usize {
    let ptr = text.as_ptr() as usize;
    let base = text as *const SharedString as usize;
    let end = base + std::mem::size_of::<SharedString>();
    if ptr >= base && ptr < end { 0 } else { ptr }
}

const WARM_SLOTS: usize = 256;
const WARM_MASK: usize = WARM_SLOTS - 1;
const FAMILY_INLINE_MAX: usize = 16;

#[repr(C)]
struct WarmSlot {
    generation: usize,
    text_ptr: usize,
    text_len: usize,
    run_len: usize,
    font_size_bits: u32,
    weight_bits: u32,
    style_and_flen: u64,
    family_w0: u64,
    family_w1: u64,
    features_ptr: usize,
    layout: Option<Arc<LineLayout>>,
    text: SharedString,
    font: Font,
}

impl WarmSlot {
    fn empty() -> Self {
        Self {
            generation: 0,
            text_ptr: 0,
            text_len: 0,
            run_len: 0,
            font_size_bits: 0,
            weight_bits: 0,
            style_and_flen: u64::MAX,
            family_w0: 0,
            family_w1: 0,
            features_ptr: 0,
            layout: None,
            text: SharedString::default(),
            font: Font::default(),
        }
    }

    fn from_entry(
        text: &SharedString,
        font_size: Pixels,
        run: &TextRun,
        generation: usize,
        layout: &Arc<LineLayout>,
    ) -> Self {
        let fam_bytes = run.font.family.as_bytes();
        let flen = fam_bytes.len();
        let (family_w0, family_w1, style_and_flen) =
            if run.font.fallbacks.is_none() && (8..=FAMILY_INLINE_MAX).contains(&flen) {
                let bp = fam_bytes.as_ptr();
                let w0 = unsafe { (bp as *const u64).read_unaligned() };
                let w1 = unsafe { (bp.add(flen - 8) as *const u64).read_unaligned() };
                (w0, w1, ((run.font.style as u64) << 32) | (flen as u64))
            } else {
                (0, 0, u64::MAX)
            };
        Self {
            generation,
            text_ptr: pinned_shared_str_ptr(text),
            text_len: text.len(),
            run_len: run.len,
            font_size_bits: font_size.0.to_bits(),
            weight_bits: run.font.weight.0.to_bits(),
            style_and_flen,
            family_w0,
            family_w1,
            features_ptr: Arc::as_ptr(&run.font.features.0) as usize,
            layout: Some(Arc::clone(layout)),
            text: text.clone(),
            font: run.font.clone(),
        }
    }

    #[inline(always)]
    fn matches_hot(
        &self,
        text_ptr: usize,
        text_len: usize,
        font_size_bits: u32,
        run: &TextRun,
        generation: usize,
    ) -> bool {
        let fam = run.font.family.as_bytes();
        let flen = fam.len();
        let style_and_flen = ((run.font.style as u64) << 32) | (flen as u64);
        if self.generation != generation
            || self.text_ptr != text_ptr
            || self.text_len != text_len
            || self.run_len != run.len
            || self.font_size_bits != font_size_bits
            || self.weight_bits != run.font.weight.0.to_bits()
            || self.style_and_flen != style_and_flen
            || self.features_ptr != Arc::as_ptr(&run.font.features.0) as usize
            || run.font.fallbacks.is_some()
            || !(8..=FAMILY_INLINE_MAX).contains(&flen)
        {
            return false;
        }
        let bp = fam.as_ptr();
        unsafe {
            let b0 = (bp as *const u64).read_unaligned();
            let b1 = (bp.add(flen - 8) as *const u64).read_unaligned();
            self.family_w0 == b0 && self.family_w1 == b1
        }
    }

    #[inline(never)]
    fn matches_full(
        &self,
        text: &str,
        text_ptr: usize,
        text_len: usize,
        font_size_bits: u32,
        run: &TextRun,
        generation: usize,
    ) -> bool {
        self.generation == generation
            && self.font_size_bits == font_size_bits
            && self.weight_bits == run.font.weight.0.to_bits()
            && self.text_len == text_len
            && self.run_len == run.len
            && (self.text_ptr == text_ptr || (self.text_ptr == 0 && self.text.as_str() == text))
            && fast_font_eq(&self.font, &run.font)
    }

    fn clear(&mut self) {
        self.generation = 0;
        self.text_ptr = 0;
        self.layout = None;
        self.text = SharedString::default();
    }
}

#[inline(always)]
fn warm_slot_index(text: &str, text_ptr: usize, text_len: usize, font_size_bits: u32) -> usize {
    let key = if text_len > 23 {
        (text_ptr >> 4) as u64
    } else {
        let bytes = text.as_bytes();
        let mut h = text_len as u64;
        if !bytes.is_empty() {
            h = (h << 8) | bytes[0] as u64;
            h = (h << 8) | bytes[text_len >> 1] as u64;
            h = (h << 8) | bytes[text_len - 1] as u64;
        }
        h
    };
    let hash = (key ^ (font_size_bits as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15))
        .wrapping_mul(0x517c_c1b7_2722_0a95);
    ((hash >> 32) as usize) & WARM_MASK
}

struct WarmShapeCacheInner {
    mru: WarmSlot,
    table: Option<Box<[WarmSlot; WARM_SLOTS]>>,
    occupied: [u64; WARM_SLOTS / 64],
}

pub(crate) struct WarmShapeCache {
    inner: UnsafeCell<WarmShapeCacheInner>,
}

impl Default for WarmShapeCache {
    fn default() -> Self {
        Self {
            inner: UnsafeCell::new(WarmShapeCacheInner {
                mru: WarmSlot::empty(),
                table: None,
                occupied: [0; WARM_SLOTS / 64],
            }),
        }
    }
}

impl WarmShapeCache {
    #[inline(always)]
    pub(crate) fn lookup(
        &self,
        text: &str,
        font_size: Pixels,
        run: &TextRun,
        generation: usize,
    ) -> Option<Arc<LineLayout>> {
        let font_size_bits = font_size.0.to_bits();
        let text_len = text.len();
        let text_ptr = text.as_ptr() as usize;
        let inner = unsafe { &*self.inner.get() };
        if inner
            .mru
            .matches_hot(text_ptr, text_len, font_size_bits, run, generation)
        {
            return inner.mru.layout.clone();
        }
        self.lookup_cold(text, text_ptr, text_len, font_size_bits, run, generation)
    }

    #[cold]
    #[inline(never)]
    fn lookup_cold(
        &self,
        text: &str,
        text_ptr: usize,
        text_len: usize,
        font_size_bits: u32,
        run: &TextRun,
        generation: usize,
    ) -> Option<Arc<LineLayout>> {
        let inner = unsafe { &*self.inner.get() };
        if inner
            .mru
            .matches_full(text, text_ptr, text_len, font_size_bits, run, generation)
        {
            return inner.mru.layout.clone();
        }
        let table = inner.table.as_ref()?;
        let idx = warm_slot_index(text, text_ptr, text_len, font_size_bits);
        let slot = &table[idx];
        if slot.matches_hot(text_ptr, text_len, font_size_bits, run, generation)
            || slot.matches_full(text, text_ptr, text_len, font_size_bits, run, generation)
        {
            return slot.layout.clone();
        }
        None
    }

    pub(crate) fn insert(
        &self,
        text: &SharedString,
        font_size: Pixels,
        run: &TextRun,
        generation: usize,
        layout: &Arc<LineLayout>,
    ) {
        let new_slot = WarmSlot::from_entry(text, font_size, run, generation, layout);
        let inner = unsafe { &mut *self.inner.get() };
        if inner.mru.layout.is_some() {
            let prev = std::mem::replace(&mut inner.mru, new_slot);
            let idx = warm_slot_index(
                prev.text.as_str(),
                prev.text_ptr,
                prev.text_len,
                prev.font_size_bits,
            );
            let table = inner
                .table
                .get_or_insert_with(|| Box::new(std::array::from_fn(|_| WarmSlot::empty())));
            table[idx] = prev;
            inner.occupied[idx >> 6] |= 1u64 << (idx & 63);
        } else {
            inner.mru = new_slot;
        }
    }

    pub(crate) fn clear(&self) {
        let inner = unsafe { &mut *self.inner.get() };
        if inner.mru.layout.is_some() {
            inner.mru.clear();
        }
        if let Some(table) = inner.table.as_mut() {
            for (word_ix, word) in inner.occupied.iter_mut().enumerate() {
                let mut bits = *word;
                if bits == 0 {
                    continue;
                }
                *word = 0;
                let base = word_ix * 64;
                while bits != 0 {
                    let tz = bits.trailing_zeros() as usize;
                    table[base + tz].clear();
                    bits &= bits - 1;
                }
            }
        }
    }
}

const INLINE_FONTS: usize = 8;

struct InlineFontEntry {
    generation: usize,
    font: Font,
    font_id: FontId,
}

struct InlineFontCacheInner {
    entries: SmallVec<[InlineFontEntry; INLINE_FONTS]>,
    next: usize,
}

pub(crate) struct InlineFontCache {
    inner: UnsafeCell<InlineFontCacheInner>,
}

impl Default for InlineFontCache {
    fn default() -> Self {
        Self {
            inner: UnsafeCell::new(InlineFontCacheInner {
                entries: SmallVec::new(),
                next: 0,
            }),
        }
    }
}

impl InlineFontCache {
    #[inline(always)]
    pub(crate) fn get(&self, font: &Font, generation: usize) -> Option<FontId> {
        let inner = unsafe { &*self.inner.get() };
        for entry in inner.entries.iter().rev() {
            if entry.generation == generation && fast_font_eq(&entry.font, font) {
                return Some(entry.font_id);
            }
        }
        None
    }

    pub(crate) fn insert(&self, font: &Font, font_id: FontId, generation: usize) {
        let inner = unsafe { &mut *self.inner.get() };
        let entry = InlineFontEntry {
            generation,
            font: font.clone(),
            font_id,
        };
        if inner.entries.len() < INLINE_FONTS {
            inner.entries.push(entry);
        } else {
            let idx = inner.next;
            inner.entries[idx] = entry;
            inner.next = (idx + 1) % INLINE_FONTS;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LineWrapper;

    fn dfa_breaks(text: &str) -> Option<Vec<usize>> {
        let bytes = text.as_bytes();
        let mut breaks = vec![0];
        let mut prev_class = 0usize;
        for (i, &byte) in bytes.iter().enumerate() {
            let class = ASCII_CLASSES[byte as usize] as usize;
            if class == 0 {
                return None;
            }
            if ((PAIR_BREAK_MASK >> ((prev_class << 3) | class)) & 1) != 0 {
                breaks.push(i);
            }
            prev_class = class;
        }
        if !bytes.is_empty() {
            breaks.push(bytes.len());
        }
        Some(breaks)
    }

    #[test]
    fn ascii_dfa_matches_icu_segmenter_exhaustively() {
        let reps = [b'a', b'0', b' ', b'.', b'!', b'-', b'/'];
        let mut buf = [0u8; 4];
        let mut mismatches = Vec::new();

        for len in 1..=4 {
            let total = reps.len().pow(len as u32);
            for mut code in 0..total {
                for j in 0..len {
                    buf[j] = reps[code % reps.len()];
                    code /= reps.len();
                }
                let s = std::str::from_utf8(&buf[..len]).unwrap();
                let expected: Vec<usize> = LineWrapper::break_indices(s).collect();
                let actual = dfa_breaks(s).unwrap();
                if actual != expected {
                    mismatches.push(format!("{s:?}: actual={actual:?} expected={expected:?}"));
                    if mismatches.len() >= 25 {
                        break;
                    }
                }
            }
            if mismatches.len() >= 25 {
                break;
            }
        }
        assert!(
            mismatches.is_empty(),
            "DFA mismatches:\n{}",
            mismatches.join("\n")
        );

        let all_supported: Vec<u8> = (0u8..128)
            .filter(|&b| ASCII_CLASSES[b as usize] != CLASS_FALLBACK)
            .collect();
        for &a in &all_supported {
            for &b in &all_supported {
                let bytes = [a, b];
                let s = std::str::from_utf8(&bytes).unwrap();
                let expected: Vec<usize> = LineWrapper::break_indices(s).collect();
                let actual = dfa_breaks(s).unwrap();
                if actual != expected {
                    mismatches.push(format!("{s:?}: actual={actual:?} expected={expected:?}"));
                    if mismatches.len() >= 25 {
                        break;
                    }
                }
            }
            if mismatches.len() >= 25 {
                break;
            }
        }
        assert!(
            mismatches.is_empty(),
            "Pair mismatches:\n{}",
            mismatches.join("\n")
        );
    }
}
