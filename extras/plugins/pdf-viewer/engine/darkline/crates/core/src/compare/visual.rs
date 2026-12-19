//! Pixel differences between two renders: changed pixels counted on an 8-pixel grid, touching
//! cells joined into regions. The CLI's `diff --schema 1` uses [`regions`] with its own pixel
//! test; comparing documents uses [`diff`]: grey, a one-pixel tolerance, words masked out.

use crate::{Bitmap, PixelRect};

/// How different a pixel must be to count (0-255).
pub const THRESHOLD: u8 = 16;
/// A pixel counts only when its value is outside the range (widened by [`THRESHOLD`]) of the
/// other render's pixels this close: anti-aliased edges and sub-point shifts lie between their
/// neighbours, so they don't count (72 dpi, so a point).
pub const TOLERANCE: u32 = 1;
/// Regions with fewer changed pixels are dropped (specks).
pub const MIN_PIXELS: u32 = 4;
/// The grid changed pixels are gathered on.
pub const CELL: u32 = 8;

/// A grey render, white past its edges.
pub struct Gray {
    pub width: u32,
    pub height: u32,
    pub px: Vec<u8>,
}

impl Gray {
    pub fn from_bitmap(b: &Bitmap) -> Self {
        let px = b.data.as_chunks::<4>().0.iter().map(|p| ((p[0] as u32 * 3 + p[1] as u32 * 6 + p[2] as u32) / 10) as u8).collect();
        Self { width: b.width, height: b.height, px }
    }
    #[inline]
    fn at(&self, x: i64, y: i64) -> u8 {
        if x < 0 || y < 0 || x >= self.width as i64 || y >= self.height as i64 { 255 } else { self.px[(y * self.width as i64 + x) as usize] }
    }
}

/// Pixels `[x0, y0, x1, y1)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
    /// Changed pixels in it.
    pub pixels: u32,
}

/// The regions of a `w` × `h` grid's pixels `changed` says changed (8-connected cells), top to
/// bottom then left to right, those under `min_pixels` dropped; and how many pixels changed.
pub fn regions(w: u32, h: u32, min_pixels: u32, mut changed: impl FnMut(u32, u32) -> bool) -> (u64, Vec<Region>) {
    let (cw, ch) = (w.div_ceil(CELL), h.div_ceil(CELL));
    let mut cells = vec![0u32; (cw * ch) as usize];
    let mut total = 0u64;
    for y in 0..h {
        for x in 0..w {
            if changed(x, y) {
                total += 1;
                cells[((y / CELL) * cw + x / CELL) as usize] += 1;
            }
        }
    }
    let mut seen = vec![false; cells.len()];
    let mut out = Vec::new();
    for start in 0..cells.len() {
        if cells[start] == 0 || seen[start] {
            continue;
        }
        let (mut x0, mut y0, mut x1, mut y1, mut n) = (u32::MAX, u32::MAX, 0, 0, 0u32);
        let mut stack = vec![start];
        seen[start] = true;
        while let Some(i) = stack.pop() {
            let (cx, cy) = (i as u32 % cw, i as u32 / cw);
            (x0, y0, x1, y1) = (x0.min(cx), y0.min(cy), x1.max(cx + 1), y1.max(cy + 1));
            n += cells[i];
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    let (nx, ny) = (cx as i32 + dx, cy as i32 + dy);
                    if nx < 0 || ny < 0 || nx >= cw as i32 || ny >= ch as i32 {
                        continue;
                    }
                    let j = (ny as u32 * cw + nx as u32) as usize;
                    if cells[j] > 0 && !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        if n >= min_pixels {
            out.push(Region { x0: x0 * CELL, y0: y0 * CELL, x1: (x1 * CELL).min(w), y1: (y1 * CELL).min(h), pixels: n });
        }
    }
    out.sort_by_key(|r| (r.y0, r.x0));
    (total, out)
}

/// Changed regions between `a` and `b`, aligned top-left: a pixel counts when it differs by more
/// than `threshold` and its value is outside the range of the other render's pixels within
/// `tolerance` of it (widened by `threshold`), either way round; pixels under `mask` don't count.
pub fn diff(a: &Gray, b: &Gray, threshold: u8, tolerance: u32, min_pixels: u32, mask: &[PixelRect]) -> (u64, Vec<Region>) {
    let (w, h) = (a.width.max(b.width), a.height.max(b.height));
    let masked = (!mask.is_empty()).then(|| {
        let mut m = vec![false; (w * h) as usize];
        for r in mask {
            for y in r.y.min(h)..(r.y + r.h).min(h) {
                let row = (y * w) as usize;
                m[row + r.x.min(w) as usize..row + (r.x + r.w).min(w) as usize].fill(true);
            }
        }
        m
    });
    let t = tolerance as i64;
    let near = |g: &Gray, x: i64, y: i64, v: u8| {
        let (mut lo, mut hi) = (255u8, 0u8);
        for dy in -t..=t {
            for dx in -t..=t {
                let p = g.at(x + dx, y + dy);
                (lo, hi) = (lo.min(p), hi.max(p));
            }
        }
        lo.saturating_sub(threshold) <= v && v <= hi.saturating_add(threshold)
    };
    regions(w, h, min_pixels, |x, y| {
        if masked.as_ref().is_some_and(|m| m[(y * w + x) as usize]) {
            return false;
        }
        let (x, y) = (x as i64, y as i64);
        let (va, vb) = (a.at(x, y), b.at(x, y));
        va.abs_diff(vb) > threshold && (!near(b, x, y, va) || !near(a, x, y, vb))
    })
}

/// Pixels in `r` darker than the paper by more than [`THRESHOLD`].
pub fn ink(g: &Gray, r: &Region) -> u32 {
    let mut n = 0;
    for y in r.y0..r.y1 {
        for x in r.x0..r.x1 {
            n += (g.at(x as i64, y as i64) < 255 - THRESHOLD) as u32;
        }
    }
    n
}
