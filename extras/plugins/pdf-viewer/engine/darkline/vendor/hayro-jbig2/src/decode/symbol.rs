//! Symbol dictionary segment parsing and decoding (7.4.2, 6.5).

use alloc::vec;
use alloc::vec::Vec;

use crate::arithmetic_decoder::{ArithmeticDecoder, ArithmeticDecoderContext};
use crate::bitmap::{Bitmap, WORD_BITS};
use crate::decode::generic::{decode_bitmap_mmr, parse_adaptive_template_pixels};
use crate::decode::text::{
    DecodeContext, ReferenceCorner, TextRegionContexts, TextRegionFlags, TextRegionHeader,
    TextRegionHuffmanFlags, decode_with,
};
use crate::decode::{
    AdaptiveTemplatePixel, CombinationOperator, RefinementTemplate, RegionSegmentInfo, Template,
    parse_refinement_at_pixels,
};
use crate::decode::{generic, generic_refinement};
use crate::error::{
    DecodeError, HuffmanError, OverflowError, ParseError, Result, SymbolError, bail,
};
use crate::huffman_table::{HuffmanTable, StandardHuffmanTables};
use crate::integer_decoder::IntegerDecoder;
use crate::reader::Reader;

pub(crate) const MAX_SYMBOLS: u32 = 1 << 20;

/// Decode a symbol dictionary segment (7.4.2, 6.5).
pub(crate) fn decode(
    header: &SymbolDictionaryHeader<'_>,
    input_symbols: &[&Bitmap],
    referred_tables: &[HuffmanTable],
    standard_tables: &StandardHuffmanTables,
    input_contexts: Option<&RetainedContexts>,
) -> Result<SymbolDictionary> {
    let num_new_symbols = header.num_new_symbols;

    let mut ctx = SymbolDecodeContext {
        a_ctx: ArithmeticContext::new(header.data, header, input_contexts)?,
        h_ctx: HuffmanContext::new(header.data, header, referred_tables, standard_tables)?,
        symbols: Symbols::new(input_symbols, num_new_symbols as usize),
        symbol_widths: Vec::with_capacity(num_new_symbols as usize),
        height_class_first_symbol: 0,
        symbols_decoded_count: 0,
        total_width: 0,
        height_class_height: 0,
        header,
        standard_tables,
    };

    let read_height_class_delta = |ctx: &mut SymbolDecodeContext<'_>| {
        if ctx.header.flags.use_huffman {
            ctx.h_ctx
                .height_class_delta_table
                .decode(&mut ctx.h_ctx.reader)
        } else {
            Ok(ctx
                .a_ctx
                .height_class_delta_decoder
                .decode(&mut ctx.a_ctx.decoder))
        }
    };

    let read_symbol_width_delta = |ctx: &mut SymbolDecodeContext<'_>| {
        if ctx.header.flags.use_huffman {
            ctx.h_ctx
                .symbol_width_delta_table
                .decode(&mut ctx.h_ctx.reader)
        } else {
            Ok(ctx
                .a_ctx
                .symbol_width_delta_decoder
                .decode(&mut ctx.a_ctx.decoder))
        }
    };

    // Patched: a height class can end before its first symbol, which makes no progress; past the
    // end of the data that repeated until the height overflowed (34 s for 2400 bytes, found by
    // fuzzing). More empty height classes than symbols is a broken dictionary.
    let mut empty_height_classes: u32 = 0;

    while ctx.symbols_decoded_count < num_new_symbols {
        let height_class_delta =
            read_height_class_delta(&mut ctx)?.ok_or(SymbolError::UnexpectedOob)?;

        ctx.height_class_height = ctx
            .height_class_height
            .checked_add_signed(height_class_delta)
            .ok_or(OverflowError::BitmapDimension)?;

        let mut symbol_width: u32 = 0;
        ctx.total_width = 0;
        ctx.height_class_first_symbol = ctx.symbols_decoded_count;

        // "If the result of this decoding is OOB then all the symbols
        // in this height class have been decoded."
        while let Some(width_delta) = read_symbol_width_delta(&mut ctx)? {
            // Prevent infinite loop for invalid files.
            if ctx.symbols_decoded_count >= num_new_symbols {
                bail!(SymbolError::TooManySymbols);
            }

            symbol_width = symbol_width
                .checked_add_signed(width_delta)
                .ok_or(OverflowError::BitmapDimension)?;
            ctx.total_width = ctx
                .total_width
                .checked_add(symbol_width)
                .ok_or(OverflowError::BitmapDimension)?;

            match (ctx.header.flags.use_huffman, ctx.header.flags.use_refagg) {
                (false, false) => {
                    // Decode a single symbol using a simple generic decoding procedure,
                    // described in 6.5.8.1.
                    let mut region = Bitmap::new(symbol_width, ctx.height_class_height)?;
                    generic::decode_bitmap_arithmetic_coding(
                        &mut region,
                        &mut ctx.a_ctx.decoder,
                        &mut ctx.a_ctx.generic_region_contexts,
                        ctx.header.flags.template,
                        false,
                        &ctx.header.adaptive_template_pixels,
                    )?;

                    ctx.symbols.new.push(region);
                }
                (true, false) => {
                    // Decode a single symbol width. We don't actually decode the symbols
                    // yet, those will be decoded later on from the collective bitmap.
                    ctx.symbol_widths.push(symbol_width);
                }
                (_, true) => {
                    // Also decode a single symbol, but using refinement-aggregation.
                    // In this case, we can have both, huffman and arithmetic coding.
                    let symbol = decode_refinement_aggregation_bitmap(&mut ctx, symbol_width)?;

                    ctx.symbols.new.push(symbol);
                }
            }

            ctx.symbols_decoded_count += 1;
        }

        if ctx.symbols_decoded_count == ctx.height_class_first_symbol {
            empty_height_classes += 1;
            if empty_height_classes > num_new_symbols {
                bail!(SymbolError::UnexpectedOob);
            }
        }

        if ctx.header.flags.use_huffman && !ctx.header.flags.use_refagg {
            // In case we have huffman coding and no refinement-aggregation, we use
            // the previously decoded symbol widths to decode the collective bitmap
            // and extract the individual symbols from that bitmap.
            decode_height_class_collective_bitmap(&mut ctx)?;
        }
    }

    let exported = export_symbols(&mut ctx)?;

    let retained_contexts = if ctx.header.flags.bitmap_context_retained {
        Some(RetainedContexts {
            template: ctx.header.flags.template,
            refinement_template: ctx.header.flags.refinement_template,
            generic_region: ctx.a_ctx.generic_region_contexts,
            refinement_region: ctx.a_ctx.refinement_region_contexts,
        })
    } else {
        None
    };

    Ok(SymbolDictionary {
        exported_symbols: exported,
        retained_contexts,
    })
}

#[derive(Debug, Clone)]
pub(crate) struct RetainedContexts {
    pub(crate) template: Template,
    pub(crate) refinement_template: RefinementTemplate,
    pub(crate) generic_region: Vec<ArithmeticDecoderContext>,
    pub(crate) refinement_region: Vec<ArithmeticDecoderContext>,
}

/// A decoded symbol dictionary segment.
#[derive(Debug, Clone)]
pub(crate) struct SymbolDictionary {
    pub(crate) exported_symbols: Vec<Bitmap>,
    pub(crate) retained_contexts: Option<RetainedContexts>,
}

/// Decode a symbol bitmap using refinement/aggregate coding (6.5.8.2).
fn decode_refinement_aggregation_bitmap(
    ctx: &mut SymbolDecodeContext<'_>,
    symbol_width: u32,
) -> Result<Bitmap> {
    // 6.5.8.2.1 Number of symbol instances in the aggregation.
    let aggregation_instance_count = if ctx.header.flags.use_huffman {
        ctx.h_ctx
            .aggregation_instance_count_table
            .decode(&mut ctx.h_ctx.reader)?
    } else {
        ctx.a_ctx
            .aggregation_instance_count_decoder
            .decode(&mut ctx.a_ctx.decoder)
    }
    .ok_or(DecodeError::Symbol(SymbolError::UnexpectedOob))?;

    if aggregation_instance_count == 1 {
        decode_refinement_bitmap(ctx, symbol_width)
    } else if aggregation_instance_count > 1 {
        decode_aggregation_bitmap(ctx, symbol_width, aggregation_instance_count as u32)
    } else {
        Err(DecodeError::Symbol(SymbolError::Invalid))
    }
}

/// Decode a refinement bitmap symbol with a single aggregate (6.5.8.2).
fn decode_refinement_bitmap(
    ctx: &mut SymbolDecodeContext<'_>,
    symbol_width: u32,
) -> Result<Bitmap> {
    let use_huffman = ctx.header.flags.use_huffman;
    let mut symbol_code_length = 32 - (ctx.total_symbols() - 1).leading_zeros();

    let (symbol_id, refinement_x_offset, refinement_y_offset) = if use_huffman {
        // See 6.5.8.2.3, the value should be at least 1 if we use huffman coding.
        symbol_code_length = symbol_code_length.max(1);

        let symbol_id = ctx
            .h_ctx
            .reader
            .read_bits(symbol_code_length as u8)
            .ok_or(ParseError::UnexpectedEof)? as usize;

        let refinement_x_offset = ctx
            .standard_tables
            .table_o()
            .decode(&mut ctx.h_ctx.reader)?
            .ok_or(HuffmanError::UnexpectedOob)?;

        let refinement_y_offset = ctx
            .standard_tables
            .table_o()
            .decode(&mut ctx.h_ctx.reader)?
            .ok_or(HuffmanError::UnexpectedOob)?;

        (symbol_id, refinement_x_offset, refinement_y_offset)
    } else {
        // Note that the contexts should be reused across multiple
        // bitmaps in the same symbol dictionary.
        let contexts = ctx
            .a_ctx
            .text_region_contexts
            .get_or_insert_with(|| TextRegionContexts::new(symbol_code_length));

        let symbol_id = contexts.iaid.decode(&mut ctx.a_ctx.decoder) as usize;

        let refinement_x_offset = contexts
            .iardx
            .decode(&mut ctx.a_ctx.decoder)
            .ok_or(SymbolError::UnexpectedOob)?;

        let refinement_y_offset = contexts
            .iardy
            .decode(&mut ctx.a_ctx.decoder)
            .ok_or(SymbolError::UnexpectedOob)?;

        (symbol_id, refinement_x_offset, refinement_y_offset)
    };

    let reference_region = ctx.symbols.get(symbol_id).ok_or(SymbolError::OutOfRange)?;
    let mut region = Bitmap::new(symbol_width, ctx.height_class_height)?;

    if use_huffman {
        let bitmap_size = ctx
            .standard_tables
            .table_a()
            .decode(&mut ctx.h_ctx.reader)?
            .ok_or(HuffmanError::UnexpectedOob)? as usize;
        ctx.h_ctx.reader.align();

        let bitmap_data = ctx
            .h_ctx
            .reader
            .read_bytes(bitmap_size)
            .ok_or(ParseError::UnexpectedEof)?;

        let mut bitmap_decoder = ArithmeticDecoder::new(bitmap_data);

        generic_refinement::decode_bitmap(
            &mut bitmap_decoder,
            &mut ctx.a_ctx.refinement_region_contexts,
            &mut region,
            reference_region,
            refinement_x_offset,
            refinement_y_offset,
            ctx.header.flags.refinement_template,
            &ctx.header.refinement_at_pixels,
            false,
        )?;
    } else {
        generic_refinement::decode_bitmap(
            &mut ctx.a_ctx.decoder,
            &mut ctx.a_ctx.refinement_region_contexts,
            &mut region,
            reference_region,
            refinement_x_offset,
            refinement_y_offset,
            ctx.header.flags.refinement_template,
            &ctx.header.refinement_at_pixels,
            false,
        )?;
    }

    Ok(region)
}

/// Decode an aggregation bitmap with more than one aggregate (6.5.8.2).
fn decode_aggregation_bitmap(
    ctx: &mut SymbolDecodeContext<'_>,
    symbol_width: u32,
    aggregation_instance_count: u32,
) -> Result<Bitmap> {
    let use_huffman = ctx.header.flags.use_huffman;

    // Concatenate input and new symbols.
    let mut all_symbols: Vec<&Bitmap> =
        Vec::with_capacity(ctx.symbols.input.len() + ctx.symbols.new.len());
    all_symbols.extend(ctx.symbols.input.iter().copied());
    for sym in &ctx.symbols.new {
        all_symbols.push(sym);
    }

    // Set all parameters according to Table 17.

    let symbol_code_length = 32 - (ctx.total_symbols() - 1).leading_zeros();

    let symbol_id_table = if use_huffman {
        if ctx.h_ctx.aggregation_symbol_codes.is_none() {
            ctx.h_ctx.aggregation_symbol_codes = Some(HuffmanTable::build_uniform(
                ctx.total_symbols(),
                symbol_code_length.max(1),
            )?);
        }

        ctx.h_ctx.aggregation_symbol_codes.clone()
    } else {
        None
    };

    let huffman_flags = if use_huffman {
        Some(TextRegionHuffmanFlags {
            first_s_table: 0,
            delta_s_table: 0,
            delta_t_table: 0,
            refinement_width_table: 1,
            refinement_height_table: 1,
            refinement_x_table: 1,
            refinement_y_table: 1,
            refinement_size_table: 0,
        })
    } else {
        None
    };

    let header = TextRegionHeader {
        region_info: RegionSegmentInfo {
            width: symbol_width,
            height: ctx.height_class_height,
            x_location: 0,
            y_location: 0,
            combination_operator: CombinationOperator::Or,
        },
        flags: TextRegionFlags {
            use_huffman,
            use_refinement: true,
            log_strip_size: 0,
            reference_corner: ReferenceCorner::TopLeft,
            transposed: false,
            combination_operator: CombinationOperator::Or,
            default_pixel: false,
            delta_s_offset: 0,
            refinement_template: ctx.header.flags.refinement_template,
        },
        huffman_flags,
        refinement_at_pixels: ctx.header.refinement_at_pixels.clone(),
        num_instances: aggregation_instance_count,
        symbol_id_table,
        segment_data_len: ctx.header.data.len(),
        data: &[], // Data comes from parent decoder context, not the header.
        strict: ctx.header.strict,
    };

    let decode_ctx = if use_huffman {
        DecodeContext::new_huffman(
            &mut ctx.h_ctx.reader,
            &header,
            &[],
            ctx.standard_tables,
            &mut ctx.a_ctx.refinement_region_contexts,
        )?
    } else {
        let contexts = ctx
            .a_ctx
            .text_region_contexts
            .get_or_insert_with(|| TextRegionContexts::new(symbol_code_length));

        DecodeContext::new_arithmetic(
            &mut ctx.a_ctx.decoder,
            contexts,
            &mut ctx.a_ctx.refinement_region_contexts,
        )
    };

    let mut bitmap = Bitmap::new_with(
        header.region_info.width,
        header.region_info.height,
        header.region_info.x_location,
        header.region_info.y_location,
        header.flags.default_pixel,
    )?;
    decode_with(decode_ctx, &all_symbols, &header, &mut bitmap)?;
    Ok(bitmap)
}

struct Symbols<'a> {
    input: &'a [&'a Bitmap],
    new: Vec<Bitmap>,
}

impl<'a> Symbols<'a> {
    fn new(input: &'a [&'a Bitmap], capacity: usize) -> Self {
        Self {
            input,
            new: Vec::with_capacity(capacity),
        }
    }

    fn input_count(&self) -> u32 {
        self.input.len() as u32
    }

    fn get(&self, index: usize) -> Option<&Bitmap> {
        if index < self.input.len() {
            Some(self.input[index])
        } else {
            self.new.get(index - self.input.len())
        }
    }
}

struct SymbolDecodeContext<'a> {
    header: &'a SymbolDictionaryHeader<'a>,
    a_ctx: ArithmeticContext<'a>,
    h_ctx: HuffmanContext<'a>,
    symbols: Symbols<'a>,
    standard_tables: &'a StandardHuffmanTables,
    symbol_widths: Vec<u32>,
    height_class_first_symbol: u32,
    symbols_decoded_count: u32,
    total_width: u32,
    height_class_height: u32,
}

impl SymbolDecodeContext<'_> {
    fn total_symbols(&self) -> u32 {
        self.symbols.input_count() + self.header.num_new_symbols
    }
}

struct ArithmeticContext<'a> {
    decoder: ArithmeticDecoder<'a>,
    /// `IADH`
    height_class_delta_decoder: IntegerDecoder,
    /// `IADW`
    symbol_width_delta_decoder: IntegerDecoder,
    /// `IAEX`
    export_run_length_decoder: IntegerDecoder,
    /// `IAAI`
    aggregation_instance_count_decoder: IntegerDecoder,
    generic_region_contexts: Vec<ArithmeticDecoderContext>,
    refinement_region_contexts: Vec<ArithmeticDecoderContext>,
    text_region_contexts: Option<TextRegionContexts>,
}

impl<'a> ArithmeticContext<'a> {
    fn new(
        data: &'a [u8],
        header: &SymbolDictionaryHeader<'_>,
        input_contexts: Option<&RetainedContexts>,
    ) -> Result<Self> {
        let decoder = ArithmeticDecoder::new(data);

        let height_class_delta_decoder = IntegerDecoder::new();
        let symbol_width_delta_decoder = IntegerDecoder::new();
        let export_run_length_decoder = IntegerDecoder::new();
        let aggregation_instance_count_decoder = IntegerDecoder::new();

        let (generic_region_contexts, refinement_region_contexts) =
            if header.flags.bitmap_context_used {
                let ctx = input_contexts.ok_or(SymbolError::Invalid)?;

                // "The values of [...] SDTEMPLATE, SDRTEMPLATE [...] must match the
                // corresponding values from the symbol dictionary whose context
                // values are being used." (7.4.2.2)
                if ctx.template != header.flags.template
                    || ctx.refinement_template != header.flags.refinement_template
                {
                    bail!(SymbolError::Invalid);
                }

                (ctx.generic_region.clone(), ctx.refinement_region.clone())
            } else {
                let template = header.flags.template;
                let num_contexts = 1 << template.context_bits();
                let refinement_template = header.flags.refinement_template;
                let num_refinement_contexts = 1 << refinement_template.context_bits();
                (
                    vec![ArithmeticDecoderContext::default(); num_contexts],
                    vec![ArithmeticDecoderContext::default(); num_refinement_contexts],
                )
            };

        Ok(Self {
            decoder,
            height_class_delta_decoder,
            symbol_width_delta_decoder,
            export_run_length_decoder,
            aggregation_instance_count_decoder,
            generic_region_contexts,
            refinement_region_contexts,
            text_region_contexts: None,
        })
    }
}

struct HuffmanContext<'a> {
    /// `SDHUFFDH`
    height_class_delta_table: &'a HuffmanTable,
    /// `SDHUFFDW`
    symbol_width_delta_table: &'a HuffmanTable,
    /// `SDHUFFBMSIZE`
    collective_bitmap_size_table: &'a HuffmanTable,
    /// `SDHUFFAGGINST`
    aggregation_instance_count_table: &'a HuffmanTable,
    export_run_length_table: &'a HuffmanTable,
    /// The symbol ID codes of aggregations (6.5.8.2.3), which are the same
    /// for all of them.
    aggregation_symbol_codes: Option<HuffmanTable>,
    reader: Reader<'a>,
}

impl<'a> HuffmanContext<'a> {
    fn new(
        data: &'a [u8],
        header: &SymbolDictionaryHeader<'_>,
        referred_tables: &'a [HuffmanTable],
        standard_tables: &'a StandardHuffmanTables,
    ) -> Result<Self> {
        let reader = Reader::new(data);

        let custom_count = [
            header.flags.delta_height_table == HuffmanTableSelection::UserSupplied,
            header.flags.delta_width_table == HuffmanTableSelection::UserSupplied,
            header.flags.collective_bitmap_size_table == HuffmanTableSelection::UserSupplied,
            header.flags.aggregate_instance_table == HuffmanTableSelection::UserSupplied,
        ]
        .into_iter()
        .filter(|x| *x)
        .count();

        if referred_tables.len() < custom_count {
            bail!(HuffmanError::MissingTables);
        }

        let mut custom_table_idx = 0;
        let mut get_custom = || -> &HuffmanTable {
            let table = &referred_tables[custom_table_idx];
            custom_table_idx += 1;
            table
        };

        // Select Huffman tables based on flags (7.4.2.1.6).
        let mut get_table = |selection: HuffmanTableSelection| -> &HuffmanTable {
            match selection {
                HuffmanTableSelection::TableB1 => standard_tables.table_a(),
                HuffmanTableSelection::TableB2 => standard_tables.table_b(),
                HuffmanTableSelection::TableB3 => standard_tables.table_c(),
                HuffmanTableSelection::TableB4 => standard_tables.table_d(),
                HuffmanTableSelection::TableB5 => standard_tables.table_e(),
                HuffmanTableSelection::UserSupplied => get_custom(),
            }
        };

        let height_class_delta_table = get_table(header.flags.delta_height_table);
        let symbol_width_delta_table = get_table(header.flags.delta_width_table);
        let collective_bitmap_size_table = get_table(header.flags.collective_bitmap_size_table);
        let aggregation_instance_count_table = get_table(header.flags.aggregate_instance_table);
        let export_run_length_table = get_table(HuffmanTableSelection::TableB1);

        Ok(Self {
            reader,
            height_class_delta_table,
            symbol_width_delta_table,
            collective_bitmap_size_table,
            aggregation_instance_count_table,
            export_run_length_table,
            aggregation_symbol_codes: None,
        })
    }
}

/// Decode a height class collective bitmap (6.5.9).
fn decode_height_class_collective_bitmap(ctx: &mut SymbolDecodeContext<'_>) -> Result<()> {
    let bitmap_size = ctx
        .h_ctx
        .collective_bitmap_size_table
        .decode(&mut ctx.h_ctx.reader)?
        .ok_or(HuffmanError::UnexpectedOob)?;
    let bitmap_size = u32::try_from(bitmap_size).map_err(|_| OverflowError::BitmapDimension)?;

    ctx.h_ctx.reader.align();

    let collective_bitmap = if bitmap_size == 0 {
        // Bitmap is stored uncompressed, so we basically just copy-paste
        // each byte. Rows are padded to the byte boundary.
        let row_bytes = ctx.total_width.div_ceil(8);

        let mut bitmap = Bitmap::new_wide(ctx.total_width, ctx.height_class_height)?;
        for y in 0..ctx.height_class_height {
            for byte_x in 0..row_bytes {
                let byte = ctx
                    .h_ctx
                    .reader
                    .read_byte()
                    .ok_or(ParseError::UnexpectedEof)?;
                for bit in 0..8 {
                    let x = byte_x * 8 + bit;
                    if x < ctx.total_width {
                        let pixel = (byte >> (7 - bit)) & 1;
                        bitmap.set_pixel(x, y, pixel);
                    }
                }
            }
        }
        bitmap
    } else {
        // Otherwise, we need to use MMR decoding.
        let bitmap_data = ctx
            .h_ctx
            .reader
            .read_bytes(bitmap_size as usize)
            .ok_or(ParseError::UnexpectedEof)?;

        let mut bitmap = Bitmap::new_wide(ctx.total_width, ctx.height_class_height)?;
        decode_bitmap_mmr(&mut bitmap, bitmap_data, ctx.header.strict)?;
        bitmap
    };

    // Finally, we simply chop up the collective bitmap into its constituent
    // symbols.
    let mut x_offset: u32 = 0;
    for symbol_idx in ctx.height_class_first_symbol..ctx.symbols_decoded_count {
        let symbol_width = ctx.symbol_widths[symbol_idx as usize];
        let mut symbol = Bitmap::new(symbol_width, ctx.height_class_height)?;

        for y in 0..ctx.height_class_height {
            let src_bit_offset = x_offset % WORD_BITS;
            let src_word_start = x_offset / WORD_BITS;
            let dest_row = (y * symbol.stride) as usize;

            for w in 0..symbol.stride {
                let sw = src_word_start + w;
                let src1 = collective_bitmap.get_word(y, sw);
                let word = if src_bit_offset == 0 {
                    src1
                } else {
                    let src2 = collective_bitmap.get_word(y, sw + 1);
                    (src1 << src_bit_offset) | (src2 >> (WORD_BITS - src_bit_offset))
                };
                symbol.data[dest_row + w as usize] = word;
            }

            // Clear trailing bits in the last word beyond `symbol_width`.
            let trailing = symbol_width % WORD_BITS;
            if trailing != 0 && symbol.stride > 0 {
                let last = dest_row + (symbol.stride - 1) as usize;
                symbol.data[last] &= !0 << (WORD_BITS - trailing);
            }
        }

        ctx.symbols.new.push(symbol);
        x_offset = x_offset
            .checked_add(symbol_width)
            .ok_or(OverflowError::Index)?;
    }

    Ok(())
}

/// Exported symbols (6.5.10).
fn export_symbols(ctx: &mut SymbolDecodeContext<'_>) -> Result<Vec<Bitmap>> {
    let total_symbols = ctx.total_symbols();

    let mut read_run_length = || -> Result<u32> {
        let value = if ctx.header.flags.use_huffman {
            ctx.h_ctx
                .export_run_length_table
                .decode(&mut ctx.h_ctx.reader)?
        } else {
            ctx.a_ctx
                .export_run_length_decoder
                .decode(&mut ctx.a_ctx.decoder)
        }
        .ok_or(HuffmanError::UnexpectedOob)?;

        u32::try_from(value).map_err(|_| HuffmanError::InvalidCode.into())
    };
    let mut exported = Vec::with_capacity(ctx.header.num_exported_symbols as usize);
    let mut index: u32 = 0;
    let mut should_export = false;

    while index < total_symbols {
        let run_length = read_run_length()?;

        let end_index = index.checked_add(run_length).ok_or(OverflowError::Index)?;
        if end_index > total_symbols {
            bail!(SymbolError::OutOfRange);
        }

        if should_export {
            for symbol_idx in index..end_index {
                let symbol = ctx
                    .symbols
                    .get(symbol_idx as usize)
                    .ok_or(SymbolError::OutOfRange)?
                    .clone();
                exported.push(symbol);
            }
        }

        index = end_index;
        should_export = !should_export;
    }

    if exported.len() != ctx.header.num_exported_symbols as usize {
        bail!(SymbolError::NoSymbols);
    }

    Ok(exported)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HuffmanTableSelection {
    TableB1,
    TableB2,
    TableB3,
    TableB4,
    TableB5,
    UserSupplied,
}

/// Parsed symbol dictionary segment flags (7.4.2.1.1).
#[derive(Debug, Clone)]
pub(crate) struct SymbolDictionaryFlags {
    pub(crate) use_huffman: bool,
    pub(crate) use_refagg: bool,
    pub(crate) delta_height_table: HuffmanTableSelection,
    pub(crate) delta_width_table: HuffmanTableSelection,
    pub(crate) collective_bitmap_size_table: HuffmanTableSelection,
    pub(crate) aggregate_instance_table: HuffmanTableSelection,
    pub(crate) bitmap_context_used: bool,
    pub(crate) bitmap_context_retained: bool,
    pub(crate) template: Template,
    pub(crate) refinement_template: RefinementTemplate,
}

/// Parsed symbol dictionary segment header (7.4.2.1).
#[derive(Debug, Clone)]
pub(crate) struct SymbolDictionaryHeader<'a> {
    pub(crate) flags: SymbolDictionaryFlags,
    pub(crate) adaptive_template_pixels: [AdaptiveTemplatePixel; 4],
    pub(crate) refinement_at_pixels: Vec<AdaptiveTemplatePixel>,
    pub(crate) num_exported_symbols: u32,
    pub(crate) num_new_symbols: u32,
    pub(crate) data: &'a [u8],
    pub(crate) strict: bool,
}

/// Parse a symbol dictionary segment header (7.4.2.1).
pub(crate) fn parse<'a>(
    reader: &mut Reader<'a>,
    strict: bool,
) -> Result<SymbolDictionaryHeader<'a>> {
    let flags_word = reader.read_u16().ok_or(ParseError::UnexpectedEof)?;
    let use_huffman = flags_word & 0x0001 != 0;
    let use_refagg = flags_word & 0x0002 != 0;

    let delta_height_table = match (flags_word >> 2) & 0x03 {
        0 => HuffmanTableSelection::TableB4,
        1 => HuffmanTableSelection::TableB5,
        3 => HuffmanTableSelection::UserSupplied,
        _ => bail!(HuffmanError::InvalidSelection),
    };

    let delta_width_table = match (flags_word >> 4) & 0x03 {
        0 => HuffmanTableSelection::TableB2,
        1 => HuffmanTableSelection::TableB3,
        3 => HuffmanTableSelection::UserSupplied,
        _ => bail!(HuffmanError::InvalidSelection),
    };

    let collective_bitmap_size_table = if flags_word & 0x0040 != 0 {
        HuffmanTableSelection::UserSupplied
    } else {
        HuffmanTableSelection::TableB1
    };

    let aggregate_instance_table = if flags_word & 0x0080 != 0 {
        HuffmanTableSelection::UserSupplied
    } else {
        HuffmanTableSelection::TableB1
    };

    let bitmap_context_used = flags_word & 0x0100 != 0;
    let bitmap_context_retained = flags_word & 0x0200 != 0;
    let template = Template::from_byte((flags_word >> 10) as u8);
    let refinement_template = RefinementTemplate::from_byte((flags_word >> 12) as u8);

    let flags = SymbolDictionaryFlags {
        use_huffman,
        use_refagg,
        delta_height_table,
        delta_width_table,
        collective_bitmap_size_table,
        aggregate_instance_table,
        bitmap_context_used,
        bitmap_context_retained,
        template,
        refinement_template,
    };

    let at_pixels = if !use_huffman {
        parse_adaptive_template_pixels(reader, template)?
    } else {
        // Unused.
        [AdaptiveTemplatePixel::default(); 4]
    };

    let refinement_at_pixels = if use_refagg && refinement_template == RefinementTemplate::Template0
    {
        parse_refinement_at_pixels(reader)?
    } else {
        Vec::new()
    };
    let num_exported_symbols = reader.read_u32().ok_or(ParseError::UnexpectedEof)?;
    let num_new_symbols = reader.read_u32().ok_or(ParseError::UnexpectedEof)?;

    if num_exported_symbols > MAX_SYMBOLS || num_new_symbols > MAX_SYMBOLS {
        bail!(OverflowError::SymbolCount)
    }

    let data = reader.tail().ok_or(ParseError::UnexpectedEof)?;

    Ok(SymbolDictionaryHeader {
        flags,
        adaptive_template_pixels: at_pixels,
        refinement_at_pixels,
        num_exported_symbols,
        num_new_symbols,
        data,
        strict,
    })
}

#[cfg(all(test, feature = "std"))]
mod height_class_tests {
    use crate::{DecodeSettings, Decoder, Page};

    /// A page information segment and a symbol dictionary (2400 bytes), from a /JBIG2Decode
    /// stream found by fuzzing.
    const EMPTY_HEIGHT_CLASSES: &[u8] = b"\
        \x00\x00\x00\x00\x30\x00\x01\x00\x00\x00\x13\x00\x00\x07\xc3\x00\x00\x0b\x29\x01\x00\x00\x00\x00\
        \x00\x00\x90\x01\x00\x00\x00\x00\x00\x01\x00\x01\x01\x00\x00\x09\x37\x08\x00\x02\xff\x00\x00\x00\
        \x97\x00\x00\x00\x97\x91\x37\xaf\x67\x63\x86\x00\x91\xf9\xbb\xd5\xc5\x26\x35\xfd\x66\xd7\x6a\xd9\
        \xfa\x69\x57\xe8\xc6\xa3\x58\x10\x61\xe5\x56\x71\x06\x00\x0b\x34\x97\x16\x08\x62\x86\xf7\xbe\x63\
        \x8a\x73\xc8\x5e\x6e\xcf\xe7\x47\x0b\x94\x57\x42\x61\xea\xf0\x9c\x56\x21\x6b\xc9\x6c\xd4\x9c\xee\
        \x9e\xec\xcd\xa9\xe1\xa5\x63\x46\x45\x56\x79\xb3\xa3\xe8\x35\xb6\x86\xc8\x95\x28\x67\x3b\xdc\x3b\
        \x7a\xe1\xda\xd0\x40\x02\xe1\x60\x24\xb3\x82\x8f\xe0\x41\x7c\x6f\x57\xc3\x55\xec\xb6\x16\xf7\xd0\
        \xff\x09\xf2\xb7\xdb\xfa\x65\x19\x59\xb9\x0e\xc5\x60\x3e\xb8\x53\xb0\x82\x43\x1e\x84\x6d\xba\x27\
        \xb0\x95\xc7\x62\xcd\x64\x48\x3d\xbb\x79\xcf\xad\xa4\xf7\xde\xbc\x15\xa5\x48\x37\x9b\xb5\x1b\x92\
        \x23\x5a\x3e\x57\xa4\x1d\xec\xaf\xbe\x8f\xa3\xdb\x41\x94\xfe\x61\x3c\x20\x72\x65\x43\xb6\xd6\x48\
        \xab\xd5\xbe\x55\x51\x36\x59\xe2\x97\x3d\xfe\x33\x4b\xa2\x63\x5c\x8f\x91\xa8\xad\x73\xb9\xff\x17\
        \xe8\x1f\xf9\x95\x57\xd3\xe0\xb2\x0a\xfe\xa9\x9c\xfe\x3d\x7b\x54\x77\xe5\x7c\x9e\x9b\x9d\xbb\xfa\
        \x28\xb8\x97\xb3\x76\x39\xd1\x3a\x84\x3e\x06\x10\x80\xfc\xaf\xa3\xac\x3e\x2d\xeb\x1f\xbd\xde\x7e\
        \x5e\xd8\x00\xc5\x06\x31\x54\x02\x7b\xb0\x1a\x8b\x92\xf1\xf2\x56\x8c\x60\xcb\x55\x9a\xc8\x76\xe0\
        \x3d\x5e\x3f\x23\x5e\x85\x82\x9e\x3a\x50\x7d\x2a\x70\x15\xab\x19\xdd\x19\xc4\xbb\xc0\x5b\x6f\x18\
        \x03\x12\x94\xbc\xd6\x61\xd6\xd8\x8c\x86\x72\x9e\x27\x9b\xa3\x90\xb5\xf4\xdf\xe2\xc0\x83\xd7\x53\
        \x6a\x94\x59\xea\xb7\x8c\x11\x1a\x46\x8b\x2f\x64\x01\xb6\x75\xa0\x56\xcb\x34\x58\x62\x42\x3a\xdc\
        \x99\xde\xea\x4a\xe7\xd4\x21\x09\x56\xa7\x6e\x33\xf2\x8b\x03\x74\x2d\x1f\xdc\x30\x7a\x24\xcd\xc3\
        \x3c\x01\x54\x63\x88\x55\x4c\xed\xa4\xef\x61\xb2\x2d\x35\x94\x73\xd1\x04\x87\x81\x5e\x94\xca\xd3\
        \xcf\x45\x2b\xb9\x8c\x0b\x38\xc9\xda\x41\x07\xfb\xd5\x9f\x14\xf2\x72\xa5\x0a\x42\xd1\x8b\x2a\x22\
        \x7c\xaa\x63\x8a\xd3\x04\xc2\x47\xb7\xf2\x69\xbf\xfa\xf3\xe4\x13\x1f\xd0\x42\x00\x54\xc9\xa4\x7c\
        \x00\x3b\xda\x5e\xf4\x68\x22\xc4\xe4\xfb\xcc\x2e\x57\x30\xc9\xe7\x54\x07\x58\x69\x8d\x5d\x3f\x5e\
        \x01\xce\xde\xbc\xbe\xd0\xae\xc2\xf5\x72\xcc\x3e\x85\xd2\xca\x56\x2e\x1f\x7d\x63\x82\x4e\x21\x96\
        \xb3\xbc\xf5\x7b\xca\x12\x92\x34\xbd\x03\xfd\x11\x26\x89\xdf\x70\x59\xc3\x1f\x65\x6d\x22\xf7\x92\
        \x11\x58\x2f\x7e\xc8\x53\xaf\x4b\x63\xdc\x5b\xef\x3a\x2a\xd6\x87\x7f\xf0\xf7\x57\x98\xa1\xd7\xb3\
        \x1e\xfe\xb8\x12\x03\x39\x28\x07\x3c\x85\x63\x6c\x9a\x8a\xe4\x4c\xf5\x3b\xe9\x95\x7b\x41\xa7\x0a\
        \x30\x17\x45\x0b\x0a\x85\xb2\xe2\x8f\x54\xe2\x9b\xc1\xd7\xe8\x93\x0c\x5e\x44\x5e\x0f\x94\xbf\xad\
        \x38\x08\x26\x86\xaf\xad\xef\x1a\x39\x2c\x9a\x98\x13\x96\xcd\x73\x86\x0c\x1a\x15\xae\x25\xc2\x50\
        \x4b\xa0\xa1\xd6\x26\x81\x61\xe3\x88\x44\x6c\xbf\x7b\x70\xea\xa6\x99\x20\x21\x36\x55\xfa\xdc\xab\
        \x4d\x07\xe3\x4c\xad\x2e\xbe\x16\xc2\x89\x0a\x48\x01\xea\x2d\x4a\xaa\x94\x56\x5e\x1c\xad\x15\x96\
        \xef\x50\x9c\x22\xb7\x62\xaa\xed\x19\xd7\x66\x87\x4c\x36\x6d\x26\x39\x03\x1e\x62\x5a\xd5\x52\x1b\
        \x55\x77\xe4\x81\x16\x5a\x5b\x1e\x41\x91\x7e\x1e\xd1\x85\xbc\x9c\x9a\x27\x60\x09\xa3\x70\x99\x00\
        \xee\x65\x60\xc9\xef\xbd\x03\xa5\xfd\x5b\x9f\x12\x85\xea\x11\x7c\xb0\xfb\x4c\x55\xe4\x55\xb7\x08\
        \xd3\xe0\x3d\x77\x10\x68\xca\xf2\x2c\x98\x48\x69\x06\x78\x03\xf1\x48\x3e\x54\x0c\xa5\x24\xd5\x9f\
        \xc5\xf1\x8e\xc9\xcb\x3b\x9f\x9b\x87\xa1\xac\xcd\xa7\x75\xbe\x32\xb4\x08\x4e\x7c\x14\xb8\xba\x23\
        \xda\x82\xbb\x0a\xa0\x13\x43\x0c\xea\x5a\x14\xcb\x84\x45\xa8\xec\x59\x46\x5f\xc3\x1a\x28\xee\x55\
        \xa1\xd5\xb4\x9f\xf3\x29\xe0\x72\x48\xc3\x27\x39\x37\x1c\x35\xca\xf1\x72\xc1\x12\xb1\xb7\xe2\x87\
        \x5b\x0d\xf6\xa3\x01\xdb\xb1\x49\x0a\x22\x6c\x2c\x3c\xec\xe3\x2d\x21\xd5\xfe\xd2\xbc\x81\xff\x2a\
        \xae\xfb\xa5\x4c\xb3\x4e\x12\x55\xd7\xd7\x08\x16\x5e\xfc\x59\x27\xf2\xc2\x4e\xb6\xd4\x0e\x33\x75\
        \x23\xf0\x85\x8c\x77\x5f\xa4\xdd\xf0\xae\x7a\x4f\x07\x58\xe7\xcd\x55\xb8\xbe\x2a\xc3\x0d\xae\x6f\
        \x6b\x9d\xb1\x80\x15\xc9\x5f\x06\xed\x91\xca\xd3\xf9\x31\x2d\xd0\xac\xdb\xba\x7a\xac\xc1\xb9\x59\
        \x6e\xb0\xec\x0d\x6c\xef\xce\x3e\x3e\xed\x0e\x52\xb8\xad\xe2\x5d\xf1\x43\x21\x8c\x8d\x16\x7e\x01\
        \x40\xa1\xfd\x80\x28\xf8\xfc\x4f\xe1\xf6\xe2\x54\x50\x3b\x0b\x26\x22\xf0\x22\x28\xd3\x2c\x89\xf0\
        \x86\x80\x30\x90\x2a\xe7\xfc\xe2\xd3\xb2\xde\xc9\x0d\xcd\x95\x38\x18\x31\xb3\x0a\x8a\xeb\xf7\xb8\
        \xa0\x20\xbb\x65\xfd\x9d\xec\xa9\xd6\x6f\xf8\xab\xb4\xd2\xea\x52\x96\x9d\x8d\x1a\x89\x34\xcf\xc3\
        \xea\x8d\x51\x9a\x47\x69\x8a\x0d\x20\xb9\x28\xcc\x8b\x9f\xb5\x13\xe4\x14\xed\x2c\x38\x90\xb7\x7c\
        \x8b\xb0\x20\x58\xc6\xbe\x7f\x23\x52\xb2\x51\x4d\xd9\x21\x48\x45\x76\xf9\x85\x78\x19\x36\x2e\xbf\
        \x56\xa1\xc5\x2b\x73\xa5\xe1\xbc\xdf\x1f\xff\x37\x08\x41\x25\x1d\x75\x41\xc9\x6a\x6f\x95\x47\xde\
        \xd7\x16\x77\x81\xa6\xf2\x3d\x0d\x92\x1a\x60\x65\x7a\x2a\x71\xa3\x91\xf0\x8d\x97\x47\x79\x25\x29\
        \xbc\xc1\x1e\xb3\x5c\xb5\xaf\xc8\x1c\x42\x7f\x85\x2a\xbe\x07\x1a\xf5\xa7\x03\x3d\xde\xa2\xca\x3f\
        \x31\x18\xfc\x48\x1d\x0e\xe3\x51\xb4\x45\xe5\xf5\x58\x33\x9e\x01\x8f\x22\xdb\x50\x31\x8c\x32\x16\
        \xf7\xb3\x2d\x54\x92\x48\x0b\x51\x5d\x70\x7c\xc6\x47\xf1\x01\x8d\xda\x36\xa9\x73\xda\x6b\x0a\xc9\
        \xc4\xf7\x6c\x63\xef\xff\x4a\x87\x22\xea\xe5\x03\x18\xd0\xba\x8c\x2e\xf6\xb2\xf0\x17\x50\x63\xda\
        \x0d\x2c\x89\xf3\xa6\x1b\xca\x68\x06\x19\xd2\xef\xf9\x91\x1d\x7a\x01\x82\x2a\x8d\xfc\xd0\x64\x89\
        \x30\x57\x4e\x1e\xa9\xab\x44\x17\x82\x3c\x96\xef\xc1\x61\x48\x76\x09\x07\x64\x7f\x79\x72\x06\x6f\
        \xda\xc5\xd2\xd9\x63\x0b\x50\x78\xcd\x57\x76\xff\x0a\x4f\x58\x34\xac\x12\x88\x4c\x57\xe1\x22\xc1\
        \xf9\x75\xdd\x54\x38\xf7\x1c\xa0\x35\x0a\x15\x0d\x67\x4f\x8a\x21\x43\x62\x3a\x5e\x20\xb8\x25\xa4\
        \x0b\xfd\xf8\x84\x92\x95\x6b\x9d\x37\xcf\x70\x02\x3a\xdd\xe7\xc2\xed\x0c\x2c\xda\xf1\xee\x73\x95\
        \x47\x89\x70\xb2\x5d\xe6\xc0\x25\xff\x19\x1c\x57\x7f\xec\xa9\x6d\xdb\xa0\x54\xc1\x01\xde\xf7\x17\
        \xcb\x23\x21\x36\x12\x85\xbc\x27\xcf\x32\x31\xe6\x2d\xbe\xff\x4b\x8f\x5b\x4b\xcf\x7d\xf3\x3d\x93\
        \xf8\xbd\x1f\x10\xdc\x94\xdd\x82\x36\x70\x70\x0b\xe3\xe4\x3e\x22\x58\xe6\x4b\x27\x3f\x9d\xc9\x35\
        \xc3\x21\x22\x89\x4b\xb7\x8e\x3a\x76\xa9\x59\x13\xc3\x90\x9f\x43\xc0\x79\x89\xd1\x5e\x32\xef\xbd\
        \xd0\x17\xb2\xa9\x4b\x78\xc1\xd2\xc5\x5d\x2b\x0a\x59\xc9\x75\xb0\xf6\x94\xaa\x09\x8a\xab\x2c\x1f\
        \xde\xab\x51\x3a\x77\x97\xbe\x10\x02\x4c\xbb\x68\xcd\x80\xf7\x7b\xc7\xd9\x09\x1a\x11\x30\x5a\xfe\
        \x70\x07\x0e\x60\x15\xbc\x03\xf5\xda\xf9\x91\x12\xad\xea\x68\x64\x3b\x29\xa3\xe2\x0f\x22\xbb\x16\
        \x0a\x37\xb0\x24\x79\xf2\x54\xe4\x19\x92\x47\x26\x74\x64\xf8\x23\x6a\xcb\x70\x58\xbb\xe1\xf6\x6d\
        \x73\x86\xf3\xff\x71\x42\x1f\x7a\x40\xba\x5e\xca\x5b\x26\x92\x52\x43\xfb\xe8\xc2\xf6\x9d\x3a\x5b\
        \x30\x5e\x10\xf2\x1d\x06\x4b\x5a\xa7\xa5\xfb\xed\xea\x7e\x02\x23\x6f\x88\x6c\xbc\x19\x70\xed\x27\
        \xe8\xff\x4c\x03\xbe\x78\x72\xaf\x80\x5f\x51\x56\x3e\x62\x80\x5e\xc0\x8c\x07\xcc\xa2\x6a\x5d\x5a\
        \x35\x53\x00\x76\xef\x12\x44\xa1\xa1\xa9\x8c\xbf\xf9\x3d\x47\x83\x3b\xb9\x38\x8b\xbd\x5f\x1e\x2a\
        \x77\x7d\x6b\x45\x0f\x1f\xcc\xf9\xab\xd8\xa6\x8f\x69\x1a\x08\x97\x8b\xee\x1e\xd4\xaa\x27\x01\xea\
        \xe2\x66\xce\x0e\x1c\xd3\x96\x91\x3c\x68\x57\xc9\x5c\xc3\x9b\xf4\x75\x04\x10\xc6\x30\xb9\xc1\x81\
        \xac\xcc\xa7\xbe\x1f\x6e\xf0\x00\x57\x8c\xc0\xf3\xdc\x73\x71\x3d\xde\x17\x00\x30\x76\x0d\x34\x4e\
        \x29\x74\x02\xc6\x8d\xb4\x71\xf4\x80\x49\xf9\xb7\xff\x2f\xc3\x1d\x1c\x98\xe3\x5f\x09\x67\xaa\xd8\
        \x17\xa5\x05\xb4\x66\x36\xa4\x71\xfa\xd9\x31\x07\xff\x07\x7b\xcb\x3a\x39\x45\x08\x8c\x40\x20\xa9\
        \xff\x16\xdc\x2a\x65\x88\x19\xbd\xf5\x32\x80\xbc\xd5\xa5\x36\xf1\x66\x9d\xc9\x0e\xac\xbf\x7e\x7d\
        \xe5\x77\xd5\x3f\x99\xc0\x22\x66\xb2\xea\x9e\x5c\x25\x50\x7b\x82\x4f\x13\x66\xbd\x99\x50\x16\x6f\
        \x31\x22\x74\xb6\x9e\x4c\x4b\x0c\x9c\x72\x6c\xff\x32\x97\xa4\x4c\xdb\xe8\xec\xce\x2d\x7e\x0c\x9b\
        \x76\x29\x91\x73\xef\x3f\x17\x98\xc5\x0f\xf0\x8c\x09\x82\x22\xb3\xd4\x09\x6f\x07\x58\x13\xf9\x78\
        \x17\xe7\x74\x7f\x12\x8a\x0a\xa9\x20\x5e\x6d\x40\xa0\x10\x86\x59\x4d\x42\xc1\x20\x11\x97\x83\xac\
        \xd4\x5e\xd5\x0d\x66\xdd\xa2\xdb\x51\xf6\x3e\xe2\xcb\x5f\xf1\x70\xa5\xa1\x43\x15\xcc\x6d\x6c\x5a\
        \x65\xfc\xe4\xe7\x43\x61\xe2\x6c\xea\xf8\x63\x46\xef\x7c\xd3\x31\xf3\x8f\x64\x91\x7f\x58\xf9\x4a\
        \x1f\x90\xd8\x3f\x49\x81\x9f\x18\x14\x61\xcb\xf7\xdb\x35\x07\x1a\x5e\xde\x4d\x33\x07\xe7\x3f\x28\
        \xc5\xf1\xe5\xc0\xd9\x31\x5b\x6c\x07\x3a\x81\xde\x8c\xc5\x88\x56\xd3\xd6\xf8\x24\x87\xb7\xae\xdb\
        \xa1\x40\x2d\x0a\x9d\x89\x41\x16\x83\x54\xd2\x13\x44\xeb\x55\x5e\x21\xe3\xc8\xee\x0f\xed\x2f\x41\
        \x81\x81\xac\x0a\xde\xb7\x3b\x9a\xe4\x32\xbc\xa9\xee\x6b\xbc\x85\xf9\x73\x26\xa3\x83\xc8\x5b\x1f\
        \x02\x08\x94\x20\xb8\x7f\xc3\x51\xb5\x74\x42\xaa\xf3\x74\xbc\xee\x14\xb8\x6c\x52\x8e\xff\x0d\x1d\
        \x8d\x69\x44\x1d\xa0\x7d\xd7\x5a\x28\x7c\x87\x1e\xa0\xfd\x48\x65\x5a\xba\x91\x96\x5f\x17\xf7\x19\
        \x20\x50\x23\x95\x64\x0f\x8c\x1e\xf5\x02\xed\x2d\x81\x26\x7b\x95\x26\xa5\x64\x38\xd1\x31\x45\x79\
        \x53\x66\xca\xda\x11\x7c\xe7\x2d\x62\x97\xac\xe6\x3f\x41\x90\xea\x11\x45\xb3\x8f\xfe\xba\x06\xdb\
        \x38\x28\xbd\xcd\x3b\x68\xea\xe8\x23\x29\x2f\x4f\x75\xff\x19\x11\x45\x2b\x36\xda\x15\xb3\xf2\x2b\
        \x56\xc7\xc3\x00\x79\x06\xc0\x83\xbe\x5e\x14\x42\x43\xa5\x95\x52\xb0\xc5\xcc\x6d\xd2\xb5\xf7\x0d\
        \x71\x89\x0e\x67\xe5\x70\xfe\x68\x6f\x47\xfc\xf2\x7f\xd6\xc4\xde\x5a\x06\xad\x01\x8f\xb8\x39\x86\
        \x1c\x22\x75\x6a\x37\x39\x4a\x25\xcc\x22\xc0\x4f\x1a\xca\xc8\xa6\x29\x7c\xf2\x0a\x3a\x52\x9f\x14\
        \x15\xb4\xee\xce\xf7\xc2\x24\x3e\xd5\xc5\x9d\x66\x44\x03\x7a\x38\x87\x17\x80\xbf\xd0\x28\x0b\xeb\
        \xd1\xfb\x13\x0c\x9b\xeb\xb9\xb4\xef\xc1\xa0\x3a\xc0\x69\x81\xe5\x5a\x50\xd6\x00\x9d\x44\x25\xb5\
        \xaf\x35\xb4\x09\xa1\xf3\x41\x6c\xac\x9b\xdd\xc1\x93\x8a\x4b\x43\x55\x39\x78\x42\xdb\x35\xbe\x59\
        \x43\x9a\xf3\x00\xe0\x93\xec\x07\x95\x92\xab\x1c\x95\xa8\x57\x5f\xc0\xb9\x72\x1d\xaf\x2c\x63\xf6\
        \xc5\xc6\x8d\xaa\x9b\xfd\xb1\x50\x36\x1f\xb8\x5c\x05\x4b\xec\x2c\xcd\x93\x2f\xef\x09\x73\xf0\x1c\
        \xc3\xfe\x52\xb1\x53\xe6\x77\x67\xa2\x17\xdb\x09\xe7\x7f\xac\x47\xab\x6b\x26\x0b\x8b\xa7\xff\xac\
    ";

    struct Discard;

    impl Decoder for Discard {
        fn push_pixel(&mut self, _black: bool) {}
        fn push_pixel_chunk(&mut self, _black: bool, _chunk_count: u32) {}
        fn next_line(&mut self) {}
    }

    // Past the end of its data the dictionary's height classes each ended before their first
    // symbol, and the next began: 34 s, until the height overflowed.
    #[test]
    fn height_classes_without_symbols() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let settings = DecodeSettings { strict: false };
            let page = Page::new_embedded(EMPTY_HEIGHT_CLASSES, None, &settings).unwrap();
            let _ = tx.send(page.decode(&mut Discard).is_err());
        });
        let done = rx.recv_timeout(std::time::Duration::from_secs(10));
        assert_eq!(done, Ok(true), "still decoding after 10 s");
    }
}
