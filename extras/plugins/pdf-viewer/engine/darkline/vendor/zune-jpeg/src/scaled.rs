/*
 * Patched: decoding at 1/2, 1/4 or 1/8 of the image's size, as libjpeg's `scale_denom` does, for
 * an image too large to decode whole.
 */

//! Scaled decoding ([`JpegDecoder::set_scale_denom`]).
//!
//! A block's inverse DCT is taken from its lowest coefficients, giving fewer pixels: k of them a
//! side from k x k coefficients is the full inverse DCT sampled at the centre of each 8/k x 8/k
//! group (cos((2x + 1)u pi / 16) there is cos((2x' + 1)u pi / 2k)). As in libjpeg (its
//! `DCT_h_scaled_size` and `DCT_v_scaled_size`), a subsampled component's blocks, which cover
//! more of the image, decode larger, each way (4:2:0's chroma at 1/2 whole, 4:2:2's at 1/2 8 x 4),
//! so every component comes out as dense as the output. Baseline images decode a block row at a
//! time as at full size, so only the output is smaller. A progressive image keeps every block
//! until its last scan; scaled, a block keeps only the coefficients it's drawn from and a mask of
//! which others are nonzero: what refinement scans need of them (a correction bit is read for
//! each nonzero coefficient), so the kept ones decode exactly. A 1/8 block is then 5 `i16`s
//! rather than 64.

use alloc::vec;
use alloc::vec::Vec;
use core::cmp::min;

use zune_core::bytestream::ZByteReaderTrait;
use zune_core::colorspace::ColorSpace;

use crate::decoder::{JpegDecoder, MAX_COMPONENTS};
use crate::errors::DecodeErrors;
use crate::worker::color_convert;

const INVALID: DecodeErrors =
    DecodeErrors::FormatStatic("Invalid slice , would panic, invalid image");

/// A component's scale: its blocks decode to `8 >> h` x `8 >> v` pixels.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Shift {
    pub h: usize,
    pub v: usize
}

impl Shift {
    /// The scale's shift less the most of a power of two the component's subsampling divides
    /// that way.
    fn of(shift: usize, max: (usize, usize), samples: (usize, usize)) -> Shift {
        let reduce = |max: usize, samples: usize| {
            let mut s = shift;
            while s > 0 && max % (samples << (shift - s + 1)) == 0 {
                s -= 1;
            }
            s
        };
        Shift { h: reduce(max.0, samples.0), v: reduce(max.1, samples.1) }
    }

    pub(crate) const fn is_full(self) -> bool {
        self.h == 0 && self.v == 0
    }

    /// The pixels a block decodes to, across and down.
    pub(crate) const fn size(self) -> (usize, usize) {
        (8 >> self.h, 8 >> self.v)
    }

    /// The `i16`s a progressive image keeps a block: all 64, or the coefficients it's drawn
    /// from and the 64-bit mask.
    pub(crate) const fn block_len(self) -> usize {
        if self.is_full() {
            64
        } else {
            (8 >> self.h) * (8 >> self.v) + 4
        }
    }
}

/// A stored block as the decoder reads it: its kept coefficients in place, each other one the
/// mask says is nonzero 1 (only its being nonzero matters to the bitstream).
#[allow(clippy::cast_sign_loss)]
pub(crate) fn expand(stored: &[i16], shift: Shift, block: &mut [i16; 64]) {
    let (w, h) = shift.size();
    block.fill(0);
    let mut mask = stored[w * h..w * h + 4]
        .iter()
        .enumerate()
        .fold(0_u64, |m, (i, &word)| m | (u64::from(word as u16) << (16 * i)));
    while mask != 0 {
        block[mask.trailing_zeros() as usize] = 1;
        mask &= mask - 1;
    }
    for v in 0..h {
        block[v * 8..v * 8 + w].copy_from_slice(&stored[v * w..v * w + w]);
    }
}

/// The reverse of [`expand`].
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
pub(crate) fn compact(block: &[i16; 64], shift: Shift, stored: &mut [i16]) {
    let (w, h) = shift.size();
    let mut mask = 0_u64;
    for (p, &c) in block.iter().enumerate() {
        if c != 0 && (p % 8 >= w || p / 8 >= h) {
            mask |= 1 << p;
        }
    }
    for v in 0..h {
        stored[v * w..v * w + w].copy_from_slice(&block[v * 8..v * 8 + w]);
    }
    for (i, s) in stored[w * h..w * h + 4].iter_mut().enumerate() {
        *s = (mask >> (16 * i)) as u16 as i16;
    }
}

/// 2^14 C(u)/2 cos((2x + 1)u pi / 2k), C(0) = 1/sqrt(2), for k = 2, 4 and 8: the k-point inverse
/// DCT at the 8-point one's scale, so a block's DC alone gives its mean, as at full size.
const IDCT_2: [[i64; 2]; 2] = [[5793, 5793], [5793, -5793]];
const IDCT_4: [[i64; 4]; 4] = [
    [5793, 7568, 5793, 3135],
    [5793, 3135, -5793, -7568],
    [5793, -3135, -5793, 7568],
    [5793, -7568, 5793, -3135]
];
const IDCT_8: [[i64; 8]; 8] = [
    [5793, 8035, 7568, 6811, 5793, 4551, 3135, 1598],
    [5793, 6811, 3135, -1598, -5793, -8035, -7568, -4551],
    [5793, 4551, -3135, -8035, -5793, 1598, 7568, 6811],
    [5793, 1598, -7568, -4551, 5793, 6811, -3135, -8035],
    [5793, -1598, -7568, 4551, 5793, -6811, -3135, 8035],
    [5793, -4551, -3135, 8035, -5793, -1598, 7568, -6811],
    [5793, -6811, 3135, 1598, -5793, 8035, -7568, 4551],
    [5793, -8035, 7568, -6811, 5793, -4551, 3135, -1598]
];

fn basis(k: usize, x: usize, u: usize) -> i64 {
    match k {
        1 => 5793,
        2 => IDCT_2[x][u],
        4 => IDCT_4[x][u],
        _ => IDCT_8[x][u]
    }
}

/// The `w` x `h` pixels of a block of dequantized coefficients (natural order), written at
/// `out` with `stride`; `coeffs` isn't changed.
pub(crate) fn idct_scaled(
    coeffs: &[i32; 64], (w, h): (usize, usize), out: &mut [i16], stride: usize
) {
    if (w, h) == (1, 1) {
        // As idct_int_1x1.
        if let Some(o) = out.first_mut() {
            *o = (coeffs[0].wrapping_add(4).wrapping_add(1024) >> 3).clamp(0, 255) as i16;
        }
        return;
    }
    let mut rows = [[0_i64; 8]; 8];
    for (v, row) in rows.iter_mut().enumerate().take(h) {
        for (x, r) in row.iter_mut().enumerate().take(w) {
            *r = (0..w).map(|u| basis(w, x, u) * i64::from(coeffs[v * 8 + u])).sum();
        }
    }
    for y in 0..h {
        let Some(line) = out.get_mut(y * stride..y * stride + w) else {
            return;
        };
        for (x, px) in line.iter_mut().enumerate() {
            let s: i64 = (0..h).map(|v| basis(h, y, v) * rows[v][x]).sum();
            *px = ((s + (128 << 28) + (1 << 27)) >> 28).clamp(0, 255) as i16;
        }
    }
}

/// Scaled decoding doesn't take an interleaved, vertically subsampled image to grayscale (its
/// rows are counted twice over, `coeff`); no PDF asks for that.
pub(crate) fn check_scalable<T: ZByteReaderTrait>(
    decoder: &JpegDecoder<T>
) -> Result<(), DecodeErrors> {
    if decoder.scale_shift > 0 && decoder.coeff != 1 {
        return Err(DecodeErrors::FormatStatic(
            "Scaled decoding of a subsampled image to grayscale is not supported"
        ));
    }
    Ok(())
}

impl<T: ZByteReaderTrait> JpegDecoder<T> {
    /// Decode at 1/`denom` of the image's size (1, 2, 4 or 8; libjpeg's `scale_denom`), each
    /// side rounded up ([`Self::output_dimensions`]). False, changing nothing, for another
    /// `denom`.
    pub fn set_scale_denom(&mut self, denom: usize) -> bool {
        if !matches!(denom, 1 | 2 | 4 | 8) {
            return false;
        }
        self.scale_shift = denom.trailing_zeros() as usize;
        true
    }

    /// The size the image decodes to: its own, or scaled ([`Self::set_scale_denom`]).
    #[must_use]
    pub fn output_dimensions(&self) -> Option<(usize, usize)> {
        let (width, height) = self.dimensions()?;
        let denom = 1 << self.scale_shift;
        Some((width.div_ceil(denom), height.div_ceil(denom)))
    }

    /// What a decode at 1/`denom` keeps of the image besides its output, in bytes: a
    /// progressive image's coefficients (128 bytes a block whole, 10 to 40 scaled), a baseline
    /// image's samples if its components come in separate scans, otherwise nothing.
    #[must_use]
    pub fn scaled_coefficients_len(&self, denom: usize) -> Option<usize> {
        if !self.headers_decoded || !matches!(denom, 1 | 2 | 4 | 8) {
            return None;
        }
        let shift = denom.trailing_zeros() as usize;
        if !self.is_progressive && usize::from(self.num_scans) >= self.components.len() {
            return Some(0);
        }
        let mut h_max = self.components.iter().map(|c| c.horizontal_sample).max()?;
        let mut v_max = self.components.iter().map(|c| c.vertical_sample).max()?;
        if self.input_colorspace == ColorSpace::Luma {
            (h_max, v_max) = (1, 1);
        }
        let (w, h) = (usize::from(self.info.width), usize::from(self.info.height));
        let n = if self.is_progressive {
            min(self.input_colorspace.num_components(), self.components.len())
        } else {
            self.components.len()
        };
        let mut len = 0_usize;
        for c in self.components.iter().take(n) {
            let (hs, vs) = if (h_max, v_max) == (1, 1) {
                (1, 1)
            } else {
                (c.horizontal_sample, c.vertical_sample)
            };
            let blocks = (w.div_ceil(8 * h_max) * hs).checked_mul(h.div_ceil(8 * v_max) * vs)?;
            let s = Shift::of(shift, (h_max, v_max), (hs, vs));
            let block = if self.is_progressive { s.block_len() } else { s.size().0 * s.size().1 };
            len = len.checked_add(blocks.checked_mul(block)?)?;
        }
        len.checked_mul(2)
    }

    /// Each component's [`Shift`] (once the components are set up).
    pub(crate) fn component_shifts(&self) -> [Shift; MAX_COMPONENTS] {
        let mut shifts = [Shift { h: self.scale_shift, v: self.scale_shift }; MAX_COMPONENTS];
        for (s, c) in shifts.iter_mut().zip(&self.components) {
            *s = Shift::of(
                self.scale_shift,
                (self.h_max, self.v_max),
                (c.horizontal_sample, c.vertical_sample)
            );
        }
        shifts
    }

    /// Writes MCU row `i` of a scaled decode: each output pixel takes its components' samples
    /// from their rows (a subsampled one's nearest, where it's still less dense), colour
    /// converted as at full size.
    pub(crate) fn post_process_scaled(
        &mut self, pixels: &mut [u8], i: usize, pixels_written: &mut usize
    ) -> Result<(), DecodeErrors> {
        let (out_w, out_h) = self
            .output_dimensions()
            .ok_or(DecodeErrors::FormatStatic("Headers not decoded"))?;
        let out_colorspace = self.options.jpeg_get_out_colorspace();
        let nc = out_colorspace.num_components();
        let (h_max, v_max) = if self.is_interleaved { (self.h_max, self.v_max) } else { (1, 1) };
        // An MCU's output pixels across and down.
        let (across, down) = (h_max * (8 >> self.scale_shift), v_max * (8 >> self.scale_shift));
        let shifts = self.component_shifts();
        let padded = out_w.next_multiple_of(16);
        let mut lines: [Vec<i16>; MAX_COMPONENTS] = core::array::from_fn(|_| vec![]);
        for (line, comp) in lines.iter_mut().zip(&self.components) {
            if comp.needed && !comp.raw_coeff.is_empty() {
                *line = vec![128; padded];
            }
        }
        for r in 0..down {
            let y = i * down + r;
            if y >= out_h {
                break;
            }
            for ((line, comp), s) in lines.iter_mut().zip(&self.components).zip(shifts) {
                if line.is_empty() {
                    continue;
                }
                let stride = comp.width_stride >> s.h;
                // The component's samples an MCU across and down.
                let (w, h) = s.size();
                let (c_across, c_down) = if self.is_interleaved {
                    (comp.horizontal_sample * w, comp.vertical_sample * h)
                } else {
                    (w, h)
                };
                let row = r * c_down / down;
                let src = comp
                    .raw_coeff
                    .get(row * stride..(row + 1) * stride)
                    .ok_or(DecodeErrors::FormatStatic("Invalid component dimensions"))?;
                for (x, d) in line[..out_w].iter_mut().enumerate() {
                    *d = src.get(x * c_across / across).copied().unwrap_or(128);
                }
            }
            let start = y * out_w * nc;
            let Some(out) = pixels.get_mut(start..start + out_w * nc) else {
                break;
            };
            let samples: [&[i16]; MAX_COMPONENTS] = [&lines[0], &lines[1], &lines[2], &lines[3]];
            color_convert(
                &samples,
                self.color_convert_16,
                self.input_colorspace,
                out_colorspace,
                out,
                out_w,
                padded
            )?;
            *pixels_written = start + out_w * nc;
        }
        Ok(())
    }

    /// `finish_progressive_decoding` for a scaled decode: each stored block's kept
    /// coefficients dequantized and taken through [`idct_scaled`] (or the full IDCT, for a
    /// component decoded whole), a block row at a time.
    pub(crate) fn finish_progressive_scaled(
        &mut self, block: &[Vec<i16>; MAX_COMPONENTS], pixels: &mut [u8]
    ) -> Result<(), DecodeErrors> {
        let shifts = self.component_shifts();
        let idct_full = self.idct_func;
        let mcu_height = if self.is_interleaved {
            self.mcu_y
        } else {
            usize::from(self.info.height).div_ceil(8)
        };
        let out_components = self.options.jpeg_get_out_colorspace().num_components();
        let all = matches!(self.input_colorspace, ColorSpace::YCCK | ColorSpace::CMYK);
        for ((pos, comp), s) in self.components.iter_mut().enumerate().zip(shifts) {
            comp.needed = min(out_components - 1, pos) == pos || all;
            comp.raw_coeff = if comp.needed {
                vec![0; (comp.width_stride >> s.h) * comp.vertical_sample * s.size().1]
            } else {
                vec![]
            };
        }
        let mut tmp = [0_i32; 64];
        let mut pixels_written = 0;
        for i in 0..mcu_height {
            for ((blocks, comp), s) in block.iter().zip(self.components.iter_mut()).zip(shifts) {
                if !comp.needed {
                    continue;
                }
                let ((w, h), len) = (s.size(), s.block_len());
                let step = blocks.len() / mcu_height;
                let row = blocks.get(i * step..(i + 1) * step).ok_or(INVALID)?;
                let (blocks_across, stride) = (comp.width_stride / 8, comp.width_stride >> s.h);
                for v in 0..comp.vertical_sample {
                    for j in 0..blocks_across {
                        let at = (v * blocks_across + j) * len;
                        let stored = row.get(at..at + len).ok_or(INVALID)?;
                        tmp.fill(0);
                        for y in 0..h {
                            for x in 0..w {
                                tmp[y * 8 + x] = i32::from(stored[y * w + x])
                                    * comp.quantization_table[y * 8 + x];
                            }
                        }
                        let out = comp
                            .raw_coeff
                            .get_mut(v * h * stride + j * w..)
                            .ok_or(INVALID)?;
                        if s.is_full() {
                            idct_full(&mut tmp, out, stride);
                        } else {
                            idct_scaled(&tmp, (w, h), out, stride);
                        }
                    }
                }
            }
            self.post_process_scaled(pixels, i, &mut pixels_written)?;
        }
        Ok(())
    }
}
