use crate::bit_reader::BitWriter;
use crate::object::Dict;
use crate::object::Stream;
use crate::object::dict::keys::JBIG2_GLOBALS;
use crate::object::stream::{FilterResult, ImageColorSpace, ImageData, ImageDecodeParams};
use alloc::borrow::Cow;
use alloc::vec;
use alloc::vec::Vec;

/// Decode JBIG2 data from a PDF stream.
///
/// The `params` dictionary may contain a `JBIG2Globals` entry pointing to
/// a stream with shared symbol dictionaries.
pub(crate) fn decode(
    data: &[u8],
    params: &Dict<'_>,
    image_params: &ImageDecodeParams,
) -> Option<FilterResult<'static>> {
    let globals = params
        .get::<Stream<'_>>(JBIG2_GLOBALS)
        .and_then(|g| g.decoded_data().ok());

    let settings = hayro_jbig2::DecodeSettings { strict: false };
    let globals = globals
        .map(|globals| hayro_jbig2::Globals::new(&globals, &settings))
        .transpose()
        .ok()?;
    let page = hayro_jbig2::Page::new_embedded(data, globals.as_ref(), &settings).ok()?;
    // Patched: a page that would decode to more than the limit (65535 x 65535 is 4.3 GB as bytes)
    // is decoded smaller, not refused, as long as hayro-jbig2's own page, a bit a pixel, fits.
    let (width, height) = (page.width() as usize, page.height() as usize);
    let row_len = if image_params.is_indexed {
        width.div_ceil(8)
    } else {
        width
    };
    let len = row_len.checked_mul(height)?;
    let max = crate::max_decoded_len();
    if len > max {
        if width.div_ceil(8).checked_mul(height)? > max {
            return None;
        }
        return reduced(&page, image_params.is_indexed, max);
    }

    // Whenever possible (if we don't have an indexed color space), we convert
    // the data as 8-bit instead of 1-bit, so that it can be easier converted
    // into an RGBA8 image.

    // We need to invert the color because JBIG2 uses black = 1 and
    // white = 0, but PDF uses the opposite.
    let (decoded, bpc) = if image_params.is_indexed {
        let mut packed = vec![0_u8; len];

        struct BitWriterDecoder<'a> {
            writer: BitWriter<'a>,
        }

        impl hayro_jbig2::Decoder for BitWriterDecoder<'_> {
            fn push_pixel(&mut self, black: bool) {
                let _ = self.writer.write(u32::from(!black));
            }

            fn push_pixel_chunk(&mut self, black: bool, chunk_count: u32) {
                let byte_value = if black { 0x00 } else { 0xFF };
                let _ = self.writer.fill_bytes(byte_value, chunk_count as usize);
            }

            fn next_line(&mut self) {
                // Images need to be padded to the byte boundary after each row.
                self.writer.align();
            }
        }

        let writer = BitWriter::new(&mut packed, 1)?;
        let mut decoder = BitWriterDecoder { writer };
        page.decode(&mut decoder).ok()?;

        (packed, 1)
    } else {
        struct Luma8Decoder {
            output: Vec<u8>,
            pos: usize,
        }

        impl hayro_jbig2::Decoder for Luma8Decoder {
            fn push_pixel(&mut self, black: bool) {
                if black {
                    self.output[self.pos] = 0x00;
                }

                self.pos += 1;
            }

            fn push_pixel_chunk(&mut self, black: bool, chunk_count: u32) {
                let count = chunk_count as usize * 8;

                if black {
                    self.output[self.pos..self.pos + count].fill(0x00);
                }

                self.pos += count;
            }

            fn next_line(&mut self) {}
        }

        let mut decoder = Luma8Decoder {
            output: vec![0xFF; len],
            pos: 0,
        };
        page.decode(&mut decoder).ok()?;

        (decoder.output, 8)
    };

    Some(FilterResult {
        data: Cow::Owned(decoded),
        image_data: Some(ImageData {
            alpha: None,
            color_space: Some(ImageColorSpace::Gray),
            bits_per_component: bpc,
            width: page.width(),
            height: page.height(),
        }),
    })
}

/// Patched: `page` decoded `f` times smaller each way, for the smallest power of two `f` that
/// fits in `max`: each pixel the share of its block that's white; an indexed image's, whose
/// values are palette indices, its block's first pixel.
fn reduced(
    page: &hayro_jbig2::Page<'_>,
    indexed: bool,
    max: usize,
) -> Option<FilterResult<'static>> {
    let (columns, rows) = (page.width() as usize, page.height() as usize);
    let mut f = 2_usize;
    let (width, height, stride) = loop {
        let (width, height) = (columns.div_ceil(f), rows.div_ceil(f));
        let stride = if indexed { width.div_ceil(8) } else { width };
        if stride.checked_mul(height)? <= max {
            break (width, height, stride);
        }
        f = f.checked_mul(2)?;
    };
    let mut sink = Reducer {
        f,
        columns,
        indexed,
        width,
        x: 0,
        y: 0,
        black: vec![0; if indexed { 0 } else { width }],
        row: vec![0xFF; if indexed { stride } else { 0 }],
        output: Vec::with_capacity(stride * height),
    };
    page.decode(&mut sink).ok()?;
    if !sink.y.is_multiple_of(f) {
        sink.flush(sink.y % f);
    }
    sink.output.resize(stride * height, 0xFF);

    Some(FilterResult {
        data: Cow::Owned(sink.output),
        image_data: Some(ImageData {
            alpha: None,
            color_space: Some(ImageColorSpace::Gray),
            bits_per_component: if indexed { 1 } else { 8 },
            width: width as u32,
            height: height as u32,
        }),
    })
}

/// The pixels of a JBIG2 page reduced `f` times each way (`reduced`).
struct Reducer {
    f: usize,
    columns: usize,
    indexed: bool,
    width: usize,
    x: usize,
    y: usize,
    /// Per output column, the black pixels of the rows of the band so far.
    black: Vec<u64>,
    /// An indexed image's sampled row, a bit a pixel (1 white).
    row: Vec<u8>,
    output: Vec<u8>,
}

impl Reducer {
    fn pixels(&mut self, black: bool, count: usize) {
        let end = (self.x + count).min(self.columns);
        if black && self.x < end {
            let f = self.f;
            if self.indexed {
                if self.y.is_multiple_of(f) {
                    for j in self.x.div_ceil(f)..end.div_ceil(f) {
                        self.row[j / 8] &= !(0x80 >> (j % 8));
                    }
                }
            } else {
                let mut x = self.x;
                while x < end {
                    let j = x / f;
                    let next = ((j + 1) * f).min(end);
                    self.black[j] += (next - x) as u64;
                    x = next;
                }
            }
        }
        self.x += count;
    }

    /// The band so far as an output row.
    fn flush(&mut self, band: usize) {
        if self.indexed {
            if let Some(last) = self.row.last_mut() {
                *last &= 0xFF_u8 << ((8 - self.width % 8) % 8);
            }
            self.output.extend_from_slice(&self.row);
            self.row.fill(0xFF);
            return;
        }
        for (j, b) in self.black.iter_mut().enumerate() {
            let n = ((((j + 1) * self.f).min(self.columns) - j * self.f) * band) as u64;
            self.output.push((((n - *b) * 255 + n / 2) / n) as u8);
            *b = 0;
        }
    }
}

impl hayro_jbig2::Decoder for Reducer {
    fn push_pixel(&mut self, black: bool) {
        self.pixels(black, 1);
    }

    fn push_pixel_chunk(&mut self, black: bool, chunk_count: u32) {
        self.pixels(black, chunk_count as usize * 8);
    }

    fn next_line(&mut self) {
        self.x = 0;
        self.y += 1;
        if self.y.is_multiple_of(self.f) {
            self.flush(self.f);
        }
    }
}
