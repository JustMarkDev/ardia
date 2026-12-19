use super::{DecodeContext, decode_context, fix_image_length, unpack_samples};
use crate::LumaData;
use crate::function::interpolate;
use crate::x_object::image::{ImageKind, ImageXObject};
use std::sync::LazyLock;

static BILEVEL_MASK_LUT: LazyLock<Box<[u64; 256]>> = LazyLock::new(|| {
    let mut lut = Box::new([0; 256]);
    for (byte, expanded) in lut.iter_mut().enumerate() {
        let mut pixels = [0; 8];
        for (bit, pixel) in pixels.iter_mut().enumerate() {
            *pixel = if byte & (0x80 >> bit) != 0 { 255 } else { 0 };
        }
        *expanded = u64::from_ne_bytes(pixels);
    }
    lut
});

/// A byte's bits as eight 0-or-1 bytes, most significant first.
static BILEVEL_ONE_LUT: LazyLock<Box<[u64; 256]>> = LazyLock::new(|| {
    let mut lut = Box::new([0; 256]);
    for (byte, expanded) in lut.iter_mut().enumerate() {
        let mut pixels = [0; 8];
        for (bit, pixel) in pixels.iter_mut().enumerate() {
            *pixel = u8::from(byte & (0x80 >> bit) != 0);
        }
        *expanded = u64::from_ne_bytes(pixels);
    }
    lut
});

pub(crate) struct DecodedMask {
    pub(crate) luma: LumaData,
    /// Where `luma` starts in the image (a window's top left; else 0, 0), in image pixels.
    pub(crate) origin: (u32, u32),
}

/// `window`: the part of the image wanted (`[x0, y0, x1, y1]`, image pixels), decoded alone where
/// the mask allows it (1 bit per pixel, its data the declared size); else the whole image.
pub(crate) fn decode_mask(
    obj: &ImageXObject<'_>,
    target_dimension: Option<(u32, u32)>,
    window: Option<[u32; 4]>,
) -> Option<DecodedMask> {
    let ctx = decode_context(obj, target_dimension)?;
    let width = ctx.width;
    let scale_factors = ctx.scale_factors;
    // Patched: a mask more than 2^26 columns wide (real ones are under 30 K) is reduced by
    // `wide_bilevel_mask`: `reduced_bilevel_mask`'s row buffers, a byte and a `u32` a column, were
    // 40 times the data of one a row high, and drawn whole the resampler plans for every column.
    if width > 1 << 26 {
        let invert = obj.kind == ImageKind::StencilMask;
        let luma = wide_bilevel_mask(&ctx, invert, target_dimension, obj.interpolate)?;
        return Some(DecodedMask { luma, origin: (0, 0) });
    }

    // Note: The semantics between "normal" soft masks (i.e. masks defined in
    // the graphics state or via `Mask`/`SMask` are inverted compared to
    // stencil masks (defined via `ImageMask`). The former match the semantics
    // of normal alpha images, where 0 stands for invisible and MAX stands for
    // fully opaque. For stencil masks, it's the other way around: 1 means the
    // paint is visible, while 0 means it's invisible.
    let invert = obj.kind == ImageKind::StencilMask;
    if let Some((luma, origin)) = bilevel_mask(&ctx, invert, target_dimension, window, obj.interpolate) {
        return Some(DecodedMask { luma, origin });
    }
    let (data, height) = decode_mask_data(ctx, invert)?;

    Some(DecodedMask {
        luma: LumaData {
            data,
            width,
            height,
            interpolate: obj.interpolate,
            scale_factors,
        },
        origin: (0, 0),
    })
}

/// A 1-bit mask decoded from its packed bits straight to what's drawn: only `window`'s rows and
/// columns (a tile of a zoomed-in map), box-filtered to about the drawn size where that's at most
/// half the image's (each pixel the share of its source pixels that are set). Expanding the whole
/// image to a byte per pixel took width x height bytes (a 24765x29060 map stencil: 720 MB) and
/// resampling it most of a tile's time. `None` keeps the full decode; else the data and where it
/// starts in the image.
fn bilevel_mask(
    ctx: &DecodeContext<'_>,
    invert: bool,
    target: Option<(u32, u32)>,
    window: Option<[u32; 4]>,
    interpolate: bool,
) -> Option<(LumaData, (u32, u32))> {
    let (width, height) = (ctx.width as usize, ctx.height as usize);
    let (tw, th) = target.unwrap_or((ctx.width, ctx.height));
    let (fx, fy) = (width / (tw.max(1) as usize), height / (th.max(1) as usize));
    let (fx, fy) = (fx.max(1), fy.max(1));
    // A window only where the data is the image's declared size (its pixels are the window's).
    let window = window.filter(|_| ctx.scale_factors == (1.0, 1.0));
    if (window.is_none() && fx * fy < 4) || ctx.bits_per_component != 1 || ctx.color_space.num_components() != 1 {
        return None;
    }
    let default_decode = ctx.color_space.default_decode_arr(1.0);
    let inverted_default = ctx.color_space.inverted_default_decode_arr(1.0);
    let flipped = if ctx.decode_arr.as_slice() == default_decode.as_slice() {
        false
    } else if ctx.decode_arr.as_slice() == inverted_default.as_slice() {
        true
    } else {
        return None;
    };
    // A set bit is 255 in the expanded mask unless inverted.
    let set_is_on = !(invert ^ flipped);
    let row_bytes = width.div_ceil(8);
    let data = ctx.decoded.data.as_ref();
    let rows = (data.len() / row_bytes).min(height);
    let [x0, y0, x1, y1] = window.map_or([0, 0, width, rows], |w| w.map(|v| v as usize));
    let (x1, y1) = (x1.min(width), y1.min(rows));
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    let (ww, wh) = (x1 - x0, y1 - y0);
    // The packed bytes holding the window's columns, and where its first column is in them.
    let (b0, b1) = (x0 / 8, x1.div_ceil(8));
    let skip = x0 - b0 * 8;
    let (ow, oh) = (ww.div_ceil(fx), wh.div_ceil(fy));
    let mut out = Vec::with_capacity(ow * oh);
    // One source row expanded to a 0 or 1 per pixel (the expansion's lookup table, into a
    // buffer reused for every row), added into per-column sums; each `fy` rows the sums go to
    // the output row in groups of `fx`. Plain slice loops, which vectorise: the same speed at any
    // reduction, where splitting bytes across output pixels wasn't.
    let lut = &**BILEVEL_ONE_LUT;
    let mut expanded = vec![0u8; (b1 - b0) * 8];
    let mut sums = vec![0u32; ww];
    for oy in 0..oh {
        sums.fill(0);
        let (r0, r1) = (y0 + oy * fy, (y0 + (oy + 1) * fy).min(y1));
        for row in data.chunks(row_bytes).skip(r0).take(r1 - r0) {
            for (dst, &byte) in expanded.chunks_exact_mut(8).zip(&row[b0..b1]) {
                dst.copy_from_slice(&lut[byte as usize].to_ne_bytes());
            }
            for (sum, &bit) in sums.iter_mut().zip(&expanded[skip..skip + ww]) {
                *sum += bit as u32;
            }
        }
        // In u64: a cell of more than 16843009 pixels overflowed u32.
        let cell_h = (r1 - r0) as u64;
        for group in sums.chunks(fx) {
            let set: u64 = group.iter().map(|&s| u64::from(s)).sum();
            let cell = group.len() as u64 * cell_h;
            let on = if set_is_on { set } else { cell - set };
            out.push(((on * 255 + cell / 2) / cell) as u8);
        }
    }
    let luma = LumaData {
        data: out,
        width: ow as u32,
        height: oh as u32,
        interpolate,
        scale_factors: (ctx.scale_factors.0 * ww as f32 / ow as f32, ctx.scale_factors.1 * wh as f32 / oh as f32),
    };
    Some((luma, (x0 as u32, y0 as u32)))
}

fn decode_mask_data(mut ctx: DecodeContext<'_>, invert: bool) -> Option<(Vec<u8>, u32)> {
    let default_decode = ctx
        .color_space
        .default_decode_arr(ctx.bits_per_component as f32);
    let inverted_default = ctx
        .color_space
        .inverted_default_decode_arr(ctx.bits_per_component as f32);

    let bilevel_fast_path = ctx.bits_per_component == 1
        && ctx.color_space.num_components() == 1
        && (ctx.decode_arr.as_slice() == default_decode.as_slice()
            || ctx.decode_arr.as_slice() == inverted_default.as_slice());
    let fast_path = ctx.bits_per_component == 8
        && (ctx.decode_arr.as_slice() == default_decode.as_slice()
            || ctx.decode_arr.as_slice() == inverted_default.as_slice());

    let mut data = if bilevel_fast_path {
        decode_bilevel_mask_data(
            &ctx,
            invert ^ (ctx.decode_arr.as_slice() == inverted_default.as_slice()),
        )?
    } else if fast_path {
        let mut decoded = ctx.decoded.data;
        let should_invert = invert ^ (ctx.decode_arr.as_slice() == inverted_default.as_slice());
        if should_invert {
            for byte in decoded.to_mut() {
                *byte = 255 - *byte;
            }
        }

        decoded.into_owned()
    } else {
        let num_components = ctx.color_space.num_components() as usize;
        let components = unpack_samples(
            &ctx.decoded.data,
            ctx.width,
            ctx.height,
            num_components,
            ctx.bits_per_component,
        )?;

        let source_max = 2.0_f32.powi(ctx.bits_per_component as i32) - 1.0;
        let mut decoded = Vec::with_capacity(components.len());

        for pixel in components.chunks(num_components) {
            for (component, (decode_min, decode_max)) in pixel.iter().zip(&ctx.decode_arr) {
                let value =
                    interpolate(*component as f32, 0.0, source_max, *decode_min, *decode_max);
                let value = if invert { 1.0 - value } else { value };
                decoded.push((value * 255.0 + 0.5) as u8);
            }
        }

        decoded
    };

    fix_image_length(
        &mut data,
        ctx.width,
        &mut ctx.height,
        0,
        ctx.color_space.num_components() as usize,
    )?;

    Some((data, ctx.height))
}

fn decode_bilevel_mask_data(ctx: &DecodeContext<'_>, should_invert: bool) -> Option<Vec<u8>> {
    let width = ctx.width as usize;
    let height = ctx.height as usize;
    let row_bytes = width.div_ceil(8);
    let data = ctx.decoded.data.as_ref();

    // Patched: bound the expanded mask buffer by both the available rows and the decode limit so
    // a tiny 1-bit mask declaring huge dimensions doesn't reserve `width * height`.
    let rows = if row_bytes == 0 || data.is_empty() {
        0
    } else {
        data.len().div_ceil(row_bytes).min(height)
    };
    let capacity = width.checked_mul(rows)?;
    if capacity > hayro_syntax::max_decoded_len() {
        return None;
    }

    let xor_mask = if should_invert { u64::MAX } else { 0 };
    let full_bytes = width / 8;
    let tail_bits = width % 8;
    let lut = &**BILEVEL_MASK_LUT;
    let mut out = Vec::with_capacity(capacity);
    // To avoid repeatedly calling `extend`, which turns out to be very
    // expensive.
    let mut buffer = [[0; 8]; 32];

    for row in data.chunks(row_bytes).take(height) {
        for chunk in row[..row.len().min(full_bytes)].chunks(buffer.len()) {
            for (expanded, &byte) in buffer.iter_mut().zip(chunk) {
                *expanded = (lut[byte as usize] ^ xor_mask).to_ne_bytes();
            }
            out.extend_from_slice(buffer[..chunk.len()].as_flattened());
        }

        if tail_bits != 0 && row.len() > full_bytes {
            let expanded = (lut[row[full_bytes] as usize] ^ xor_mask).to_ne_bytes();
            out.extend_from_slice(&expanded[..tail_bits]);
        }
    }
    Some(out)
}

/// A 1-bit mask too wide for `reduced_bilevel_mask`'s row buffers, reduced to (about) `target`
/// (2^16 columns without one): each output pixel the share of its source pixels that are set,
/// counted from the packed bits a byte at a time, so it takes a sum per output column.
fn wide_bilevel_mask(
    ctx: &DecodeContext<'_>,
    invert: bool,
    target: Option<(u32, u32)>,
    interpolate: bool,
) -> Option<LumaData> {
    if ctx.bits_per_component != 1 || ctx.color_space.num_components() != 1 {
        return None;
    }
    let default_decode = ctx.color_space.default_decode_arr(1.0);
    let inverted_default = ctx.color_space.inverted_default_decode_arr(1.0);
    let flipped = if ctx.decode_arr.as_slice() == default_decode.as_slice() {
        false
    } else if ctx.decode_arr.as_slice() == inverted_default.as_slice() {
        true
    } else {
        return None;
    };
    let set_is_on = !(invert ^ flipped);
    let (width, height) = (ctx.width as usize, ctx.height as usize);
    let (tw, th) = target.unwrap_or((1 << 16, ctx.height));
    let fx = width.div_ceil(tw.max(1) as usize).max(1);
    let fy = (height / th.max(1) as usize).max(1);
    let row_bytes = width.div_ceil(8);
    let data = ctx.decoded.data.as_ref();
    let rows = (data.len() / row_bytes).min(height);
    if rows == 0 {
        return None;
    }
    let (ow, oh) = (width.div_ceil(fx), rows.div_ceil(fy));
    let mut sums = vec![0_u64; ow];
    let mut out = Vec::with_capacity(ow * oh);
    for oy in 0..oh {
        sums.fill(0);
        let (y0, y1) = (oy * fy, ((oy + 1) * fy).min(rows));
        for row in data.chunks(row_bytes).skip(y0).take(y1 - y0) {
            for (j, sum) in sums.iter_mut().enumerate() {
                *sum += set_bits(row, j * fx, ((j + 1) * fx).min(width));
            }
        }
        for (j, &set) in sums.iter().enumerate() {
            let cell = (((j + 1) * fx).min(width) - j * fx) as u64 * (y1 - y0) as u64;
            let on = if set_is_on { set } else { cell - set };
            out.push(((on * 255 + cell / 2) / cell) as u8);
        }
    }
    Some(LumaData {
        data: out,
        width: ow as u32,
        height: oh as u32,
        interpolate,
        scale_factors: (
            ctx.scale_factors.0 * width as f32 / ow as f32,
            ctx.scale_factors.1 * rows as f32 / oh as f32,
        ),
    })
}

/// The set bits of `row` (most significant first) from bit `start` up to `end`.
fn set_bits(row: &[u8], start: usize, end: usize) -> u64 {
    let mut count = 0;
    let mut bit = start;
    while bit < end {
        let (byte, offset) = (bit / 8, bit % 8);
        let take = (8 - offset).min(end - bit);
        let mask = (0xFF_u8 >> offset) & (0xFF_u8 << (8 - offset - take));
        count += u64::from((row[byte] & mask).count_ones());
        bit += take;
    }
    count
}
