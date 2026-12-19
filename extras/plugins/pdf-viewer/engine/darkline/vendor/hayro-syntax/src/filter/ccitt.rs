use crate::object::Dict;
use crate::object::dict::keys::{
    BLACK_IS_1, COLUMNS, ENCODED_BYTE_ALIGN, END_OF_BLOCK, END_OF_LINE, K, ROWS,
};
use crate::object::stream::{FilterResult, ImageColorSpace, ImageData, ImageDecodeParams};
use alloc::borrow::Cow;
use alloc::vec;
use alloc::vec::Vec;
use hayro_ccitt::{DecodeSettings, Decoder, DecoderContext, EncodingMode};

pub(crate) fn decode(
    data: &[u8],
    params: &Dict<'_>,
    image_params: &ImageDecodeParams,
) -> Option<FilterResult<'static>> {
    let k = params.get::<i32>(K).unwrap_or(0);

    let columns = params.get::<usize>(COLUMNS).unwrap_or(1728) as u32;
    // `Rows` should match the height of the image, but in case it doesn't,
    // the image height takes precedence (as in other viewers).
    let rows = if image_params.height > 0 {
        image_params.height
    } else {
        params.get::<u32>(ROWS).unwrap_or(0)
    };
    let output_len = (columns as usize).checked_mul(rows as usize)?;
    // Patched: an image that would decode to more than the limit is refused, and one of unknown
    // height grows to the limit and no further (16 bytes declared 57825 x 57825: 3.3 GB).
    let max = crate::max_decoded_len();
    // Without `/Rows` hayro-ccitt decodes until the data ends, each 1 bit of Group 4 another row:
    // it's asked for as many rows as fit in the limit, so it stops there too.
    let row_len = if image_params.is_indexed {
        (columns as usize).div_ceil(8)
    } else {
        columns as usize
    };
    let rows_to_decode = if rows > 0 {
        rows
    } else {
        u32::try_from(max / row_len.max(1))
            .unwrap_or(u32::MAX)
            .max(1)
    };

    let settings = DecodeSettings {
        columns,
        rows: rows_to_decode,
        end_of_block: params.get::<bool>(END_OF_BLOCK).unwrap_or(true),
        end_of_line: params.get::<bool>(END_OF_LINE).unwrap_or(false),
        rows_are_byte_aligned: params.get::<bool>(ENCODED_BYTE_ALIGN).unwrap_or(false),
        encoding: if k < 0 {
            EncodingMode::Group4
        } else if k == 0 {
            EncodingMode::Group3_1D
        } else {
            EncodingMode::Group3_2D
        },
        strict: false,
    };
    // The value that pixels which are white in the encoding are written as.
    let white: u8 = if params.get::<bool>(BLACK_IS_1).unwrap_or(false) {
        0x00
    } else {
        0xFF
    };

    // Patched: an image past the limit is decoded smaller, not refused: up to 16 times the rows
    // that fit unreduced (1 << 20 at most), so its work stays a multiple of the limit's.
    let rows_cap = u32::try_from((max / row_len.max(1)).saturating_mul(16))
        .unwrap_or(u32::MAX)
        .clamp(1, 1 << 20);
    let fits = rows == 0
        || row_len
            .checked_mul(rows as usize)
            .is_some_and(|len| len <= max);
    if !fits {
        return reduced(
            data,
            settings,
            white,
            image_params.is_indexed,
            rows,
            max,
            rows_cap,
        );
    }

    // Whenever possible (if we don't have an indexed color space), we convert
    // the data as 8-bit instead of 1-bit, so that it can be easier converted
    // into an RGBA8 image.

    let (decoded, bpc, decoded_rows) = if image_params.is_indexed {
        struct BitPackDecoder {
            output: Vec<u8>,
            columns: u32,
            stride: usize,
            white: u8,
            /// The bits of the last byte in a row that belong to the image.
            last_byte_mask: u8,
            decoded_rows: u32,
            max: usize,
        }

        impl Decoder for BitPackDecoder {
            fn push_row(&mut self, changes: &[u32]) {
                let start = self.decoded_rows as usize * self.stride;
                let end = start + self.stride;

                // If the number of rows is unknown, the output grows on demand.
                if self.output.len() < end {
                    if end > self.max {
                        return;
                    }
                    self.output.resize(end, self.white);
                }

                let row = &mut self.output[start..end];

                // The row is prefilled with white, so flipping the bits of a
                // span turns it black.
                for (start, end) in black_spans(changes, self.columns) {
                    let (first, last) = (start / 8, (end - 1) / 8);
                    let first_mask = 0xFF_u8 >> (start % 8);
                    let last_mask = 0xFF_u8 << (7 - (end - 1) % 8);

                    if first == last {
                        row[first] ^= first_mask & last_mask;
                    } else {
                        row[first] ^= first_mask;
                        fill_short(&mut row[first + 1..last], !self.white);
                        row[last] ^= last_mask;
                    }
                }

                if let Some(last) = row.last_mut() {
                    *last &= self.last_byte_mask;
                }

                self.decoded_rows += 1;
            }
        }

        let stride = (columns as usize).div_ceil(8);
        let mut decoder = BitPackDecoder {
            output: vec![white; stride.checked_mul(rows as usize)?],
            columns,
            stride,
            white,
            last_byte_mask: 0xFF_u8 << ((8 - columns % 8) % 8),
            decoded_rows: 0,
            max,
        };
        let mut context = DecoderContext::new(settings);
        let result = hayro_ccitt::decode(data, &mut decoder, &mut context);

        // If we decoded at least one row, let's be lenient and return what we got.
        // See also 0001763.pdf.
        if result.is_err() && decoder.decoded_rows == 0 {
            return None;
        }

        decoder
            .output
            .truncate(decoder.decoded_rows as usize * stride);

        (decoder.output, 1, decoder.decoded_rows)
    } else {
        struct Luma8Decoder {
            output: Vec<u8>,
            columns: u32,
            white: u8,
            decoded_rows: u32,
            max: usize,
        }

        impl Decoder for Luma8Decoder {
            fn push_row(&mut self, changes: &[u32]) {
                let start = self.decoded_rows as usize * self.columns as usize;
                let end = start + self.columns as usize;

                // If the number of rows is unknown, the output grows on demand.
                if self.output.len() < end {
                    if end > self.max {
                        return;
                    }
                    self.output.resize(end, self.white);
                }

                let row = &mut self.output[start..end];

                for (start, end) in black_spans(changes, self.columns) {
                    fill_short(&mut row[start..end], !self.white);
                }

                self.decoded_rows += 1;
            }
        }

        let mut decoder = Luma8Decoder {
            output: vec![white; output_len],
            columns,
            white,
            decoded_rows: 0,
            max,
        };
        let mut context = DecoderContext::new(settings);
        let result = hayro_ccitt::decode(data, &mut decoder, &mut context);

        if result.is_err() && decoder.decoded_rows == 0 {
            return None;
        }

        if result.is_err() || rows == 0 {
            decoder
                .output
                .truncate(decoder.decoded_rows as usize * columns as usize);
        }

        (decoder.output, 8, decoder.decoded_rows)
    };

    // Patched: an image of unknown height that filled the limit without ending is decoded
    // smaller, not cut off.
    if rows == 0 && decoded_rows == rows_to_decode {
        return reduced(
            data,
            settings,
            white,
            image_params.is_indexed,
            0,
            max,
            rows_cap,
        );
    }

    Some(FilterResult {
        data: Cow::Owned(decoded),
        image_data: Some(ImageData {
            alpha: None,
            color_space: Some(ImageColorSpace::Gray),
            bits_per_component: bpc,
            width: settings.columns,
            height: if rows == 0 { decoded_rows } else { rows },
        }),
    })
}

/// Patched: `data` decoded `f` times smaller each way, for the smallest power of two `f` that
/// fits in `max` (`rows` 0 for an unknown height: decoded as far as fits, and smaller again if
/// that fills it). Each pixel is the share of its block that is white; an indexed image's, whose
/// values are palette indices, its block's first pixel. At most `rows_cap` rows are decoded: every
/// 1 bit of Group 4 can be another row, so a reduction that went on making room would decode
/// all of them.
fn reduced(
    data: &[u8],
    mut settings: DecodeSettings,
    white: u8,
    indexed: bool,
    rows: u32,
    max: usize,
    rows_cap: u32,
) -> Option<FilterResult<'static>> {
    let columns = settings.columns as usize;
    let mut f = 2_usize;
    loop {
        let width = columns.div_ceil(f);
        let stride = if indexed { width.div_ceil(8) } else { width };
        // Patched: the band's sums, a `u64` an output column, count against the limit with the
        // output (one row of 2 billion columns was 1 GB of output and 8 GB of sums).
        let sums = if indexed { 0 } else { width.checked_mul(8)? };
        if sums >= max {
            f = f.checked_mul(2)?;
            continue;
        }
        let max_rows = (max - sums) / stride.max(1);
        if rows > 0 {
            if (rows as usize).div_ceil(f) > max_rows {
                f = f.checked_mul(2)?;
                continue;
            }
            settings.rows = rows.min(rows_cap);
        } else {
            settings.rows = u32::try_from(max_rows.checked_mul(f)?)
                .unwrap_or(u32::MAX)
                .clamp(1, rows_cap);
        }
        let mut sink = Reducer {
            columns,
            f,
            white,
            indexed,
            width,
            stride,
            black: vec![0; if indexed { 0 } else { width }],
            rows: 0,
            output: Vec::new(),
        };
        let mut context = DecoderContext::new(settings);
        let result = hayro_ccitt::decode(data, &mut sink, &mut context);
        if result.is_err() && sink.rows == 0 {
            return None;
        }
        if rows == 0 && sink.rows == settings.rows && settings.rows < rows_cap {
            f = f.checked_mul(2)?;
            continue;
        }
        sink.flush();
        let height = if rows > 0 { rows } else { sink.rows }.div_ceil(f as u32);
        sink.output.resize(height as usize * stride, white);
        return Some(FilterResult {
            data: Cow::Owned(sink.output),
            image_data: Some(ImageData {
                alpha: None,
                color_space: Some(ImageColorSpace::Gray),
                bits_per_component: if indexed { 1 } else { 8 },
                width: width as u32,
                height,
            }),
        });
    }
}

/// The rows of a fax image reduced `f` times each way (`reduced`).
struct Reducer {
    columns: usize,
    f: usize,
    white: u8,
    indexed: bool,
    width: usize,
    stride: usize,
    /// Per output column, the black pixels of the rows of the band so far.
    black: Vec<u64>,
    rows: u32,
    output: Vec<u8>,
}

impl Reducer {
    /// The band so far as an output row (a byte a pixel).
    fn flush(&mut self) {
        let band = self.rows as usize % self.f;
        let band = if band == 0 { self.f } else { band };
        if self.indexed
            || self.rows == 0
            || self.output.len() / self.stride == (self.rows as usize).div_ceil(self.f)
        {
            return;
        }
        let (white, black) = (u64::from(self.white), u64::from(!self.white));
        for (j, b) in self.black.iter_mut().enumerate() {
            let cell = ((j + 1) * self.f).min(self.columns) - j * self.f;
            let n = (cell * band) as u64;
            let b64 = *b;
            self.output
                .push(((b64 * black + (n - b64) * white + n / 2) / n) as u8);
            *b = 0;
        }
    }
}

impl Decoder for Reducer {
    fn push_row(&mut self, changes: &[u32]) {
        let f = self.f;
        if self.indexed {
            // A block's first row, sampled at each block's first column.
            if (self.rows as usize).is_multiple_of(f) {
                let start = self.output.len();
                self.output.resize(start + self.stride, self.white);
                let row = &mut self.output[start..];
                for (s, e) in black_spans(changes, self.columns as u32) {
                    for j in s.div_ceil(f)..e.div_ceil(f) {
                        row[j / 8] ^= 0x80 >> (j % 8);
                    }
                }
                if let Some(last) = row.last_mut() {
                    *last &= 0xFF_u8 << ((8 - self.width % 8) % 8);
                }
            }
        } else {
            for (s, e) in black_spans(changes, self.columns as u32) {
                let mut x = s;
                while x < e {
                    let j = x / f;
                    let end = ((j + 1) * f).min(e);
                    self.black[j] += (end - x) as u64;
                    x = end;
                }
            }
            if self.rows as usize % f == f - 1 {
                self.rows += 1;
                self.flush();
                return;
            }
        }
        self.rows += 1;
    }
}

fn black_spans(changes: &[u32], columns: u32) -> impl Iterator<Item = (usize, usize)> + '_ {
    changes.chunks(2).map(move |span| {
        let end = span.get(1).copied().unwrap_or(columns);
        (span[0] as usize, end as usize)
    })
}

#[inline(always)]
fn fill_short<T: Copy>(slice: &mut [T], value: T) {
    let len = slice.len();

    // Most spans are short, and for them a `memset` call costs more than the
    // stores themselves. Overlapping fixed-size stores cover every length up
    // to 32.
    match len {
        0 => {}
        1..4 => {
            slice[0] = value;
            slice[len / 2] = value;
            slice[len - 1] = value;
        }
        4..8 => {
            slice[..4].copy_from_slice(&[value; 4]);
            slice[len - 4..].copy_from_slice(&[value; 4]);
        }
        8..16 => {
            slice[..8].copy_from_slice(&[value; 8]);
            slice[len - 8..].copy_from_slice(&[value; 8]);
        }
        16..=32 => {
            slice[..16].copy_from_slice(&[value; 16]);
            slice[len - 16..].copy_from_slice(&[value; 16]);
        }
        _ => slice.fill(value),
    }
}

#[cfg(test)]
mod tests {
    use super::decode;
    use crate::object::FromBytes;
    use crate::object::dict::Dict;
    use crate::object::stream::ImageDecodeParams;

    #[test]
    fn issue1258() {
        let params = Dict::from_bytes(b"<< /K 0 /Columns 8 /Rows 1 >>").unwrap();

        let decoded = decode(&[0x35, 0x14], &params, &ImageDecodeParams::default()).unwrap();

        assert_eq!(decoded.data.as_ref(), &[0; 8]);
        assert_eq!(decoded.image_data.unwrap().height, 1);
    }

    #[test]
    fn unknown_rows() {
        let params = Dict::from_bytes(b"<< /K 0 /Columns 8 >>").unwrap();

        let decoded = decode(&[0x35, 0x14], &params, &ImageDecodeParams::default()).unwrap();
        assert_eq!(decoded.data.as_ref(), &[0; 8]);
        assert_eq!(decoded.image_data.unwrap().height, 1);

        let image_params = ImageDecodeParams {
            is_indexed: true,
            ..Default::default()
        };
        let decoded = decode(&[0x35, 0x14], &params, &image_params).unwrap();
        assert_eq!(decoded.data.as_ref(), &[0]);
        assert_eq!(decoded.image_data.unwrap().height, 1);
    }
}
