//! The U3D bitstream and the clause 10 arithmetic decoder.
//!
//! U3D packs bits **least significant bit of each byte first**, but the
//! arithmetic coder reads a 16-bit code word **most significant bit first**
//! (`first physical bit → bit 15`). [`ArithmeticDecoder`] keeps a 16-bit
//! `low`/`high` range, a lazily built `code` register, and one adaptive
//! histogram per dynamic context. Static contexts (`rBasePositionCount`, …) are
//! uniform over `0..R` and never adapt.
//!
//! "Uncompressed" fields are only literal while the coder is in its initial
//! state (`low = 0`, `high = 0xFFFF`, no code read). After the first real
//! symbol every U8 goes through static context R=256 with the byte's bits
//! reversed; the initial fast path exists only so the raw prefix of a block can
//! be read as ordinary bytes.

use crate::budget::Limits;
use crate::error::{Error, Result};
use rustc_hash::FxHashMap;

/// A bit reader over one block's Data section. Past the end it yields zero bits
/// (the reference encoder's flush relies on that); malformed data is caught by
/// the arithmetic range checks and the caller's count validation.
#[derive(Clone, Debug)]
pub struct BitReader<'a> {
    data: &'a [u8],
    bit: usize,
}

impl<'a> BitReader<'a> {
    /// A reader at bit 0 of `data`.
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, bit: 0 }
    }

    /// The next bit, LSB-first within each byte.
    pub fn read_bit(&mut self) -> u32 {
        let byte = self.bit >> 3;
        let off = self.bit & 7;
        let bit = if let Some(b) = self.data.get(byte) {
            (b >> off) & 1
        } else {
            0
        };
        self.bit += 1;
        u32::from(bit)
    }

    /// The next `n` bits (0..=32), first bit as the least significant.
    pub fn read_bits(&mut self, n: u32) -> u32 {
        let mut v = 0u32;
        for i in 0..n.min(32) {
            v |= self.read_bit() << i;
        }
        v
    }

    /// Bits consumed.
    pub fn bits_read(&self) -> usize {
        self.bit
    }

    /// Total bits in the block.
    pub fn bits_len(&self) -> usize {
        self.data.len() * 8
    }
}

/// One adaptive histogram: sorted `(symbol, frequency)` pairs, escape symbol 0
/// always present.
#[derive(Clone, Debug)]
struct Histogram {
    entries: Vec<(u32, u32)>,
}

impl Default for Histogram {
    fn default() -> Self {
        Self {
            entries: vec![(0, 1)],
        }
    }
}

impl Histogram {
    fn total(&self) -> u32 {
        self.entries.iter().map(|&(_, c)| c).sum()
    }

    fn find(&self, f: u32) -> Option<(u32, u32, u32)> {
        let mut cum = 0u32;
        for &(sym, freq) in &self.entries {
            let next = cum.checked_add(freq)?;
            if f < next {
                return (freq > 0).then_some((sym, cum, freq));
            }
            cum = next;
        }
        None
    }

    fn add(&mut self, sym: u32) {
        if sym > 0xFFFF {
            return;
        }
        if self.total() >= 0x1FFF {
            for (_, count) in &mut self.entries {
                *count >>= 1;
            }
            self.entries.retain(|&(s, c)| c > 0 || s == 0);
            if let Some((_, escape)) = self.entries.iter_mut().find(|(s, _)| *s == 0) {
                *escape += 1;
            } else {
                self.entries.push((0, 1));
                self.entries.sort_unstable_by_key(|&(s, _)| s);
            }
        }
        match self.entries.binary_search_by_key(&sym, |&(s, _)| s) {
            Ok(i) => self.entries[i].1 += 1,
            Err(i) => self.entries.insert(i, (sym, 1)),
        }
    }
}

/// A static or adaptive context. The numeric IDs are private to the decoder;
/// only the range (static) or the grammar's name (dynamic) matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Context {
    /// Uniform distribution over `0..range`; `range == 0` is the spec's zero
    /// context (one escape, then a raw value), `range == 1` consumes no bits.
    Static {
        /// Number of symbols.
        range: u32,
    },
    /// Adaptive histogram keyed by the grammar's private context ID.
    Dynamic {
        /// Context ID from the block grammar.
        id: u32,
    },
}

impl Context {
    /// A static context of range `range`.
    pub fn static_ctx(range: u32) -> Self {
        Self::Static { range }
    }

    /// A dynamic context with the grammar's private ID.
    pub fn dynamic(id: u32) -> Self {
        Self::Dynamic { id }
    }
}

/// The clause 10 decoder.
pub struct ArithmeticDecoder<'a> {
    bits: BitReader<'a>,
    high: u32,
    low: u32,
    code: Option<u32>,
    no_compression: bool,
    contexts: FxHashMap<u32, Histogram>,
    symbols: u64,
    max_symbols: u64,
    max_string: usize,
}

impl<'a> ArithmeticDecoder<'a> {
    /// A decoder over one block's Data section.
    pub fn new(data: &'a [u8], no_compression: bool, limits: &Limits) -> Self {
        Self {
            bits: BitReader::new(data),
            high: 0xFFFF,
            low: 0,
            code: None,
            no_compression,
            contexts: FxHashMap::default(),
            symbols: 0,
            max_symbols: limits.max_symbols,
            max_string: limits.max_string,
        }
    }

    /// True while no arithmetic symbol has been decoded: "uncompressed" fields
    /// are literal bytes on the wire.
    pub fn is_initial(&self) -> bool {
        self.code.is_none() && self.low == 0 && self.high == 0xFFFF
    }

    /// Symbols decoded so far.
    pub fn symbols(&self) -> u64 {
        self.symbols
    }

    /// Bits consumed so far (the look-ahead code word is included).
    pub fn bit_position(&self) -> usize {
        self.bits.bits_read()
    }

    fn ensure_code(&mut self) -> Result<()> {
        if self.code.is_none() {
            let mut code = 0u32;
            for _ in 0..16 {
                code = (code << 1) | self.bits.read_bit();
            }
            self.code = Some(code);
        }
        Ok(())
    }

    fn renorm(&mut self) -> Result<()> {
        let mut code = self
            .code
            .ok_or_else(|| Error::invalid("arithmetic code missing"))?;
        loop {
            if self.high < 0x8000 {
                // E1: nothing to subtract.
            } else if self.low >= 0x8000 {
                code = code.wrapping_sub(0x8000);
                self.low -= 0x8000;
                self.high -= 0x8000;
            } else if self.low >= 0x4000 && self.high < 0xC000 {
                code = code.wrapping_sub(0x4000);
                self.low -= 0x4000;
                self.high -= 0x4000;
            } else {
                break;
            }
            self.low <<= 1;
            self.high = (self.high << 1) | 1;
            code = (code << 1) | self.bits.read_bit();
        }
        self.code = Some(code);
        Ok(())
    }

    fn tick(&mut self) -> Result<()> {
        self.symbols = self.symbols.saturating_add(1);
        if self.symbols > self.max_symbols {
            return Err(Error::limit("arithmetic symbols"));
        }
        Ok(())
    }

    fn decode_static(&mut self, range: u32) -> Result<u32> {
        if range == 0 {
            return Err(Error::invalid("empty static context"));
        }
        if range == 1 {
            return Ok(0);
        }
        self.ensure_code()?;
        self.tick()?;
        let range_size = (self.high + 1).saturating_sub(self.low);
        let code = self.code.unwrap_or(0);
        if code < self.low || code > self.high || range_size == 0 {
            return Err(Error::invalid("arithmetic code outside range"));
        }
        let total = range as u64;
        let scaled = (total * u64::from(code - self.low + 1) - 1) / u64::from(range_size);
        if scaled >= total {
            return Err(Error::invalid("arithmetic symbol outside range"));
        }
        let value = scaled as u32;
        let cum = value as u64;
        let new_low = u64::from(self.low) + u64::from(range_size) * cum / total;
        let new_high = u64::from(self.low) + u64::from(range_size) * (cum + 1) / total - 1;
        if new_high < new_low || new_high > u64::from(self.high) {
            return Err(Error::invalid("arithmetic interval"));
        }
        self.low = new_low as u32;
        self.high = new_high as u32;
        self.renorm()?;
        Ok(value)
    }

    fn decode_dynamic(&mut self, id: u32) -> Result<u32> {
        let mut hist = self.contexts.remove(&id).unwrap_or_default();
        let total = hist.total();
        if total == 0 {
            self.contexts.insert(id, hist);
            return Err(Error::invalid("empty dynamic context"));
        }
        if total == 1 {
            // Only the escape exists; it costs no bits, but the histogram
            // still records it (the encoder does the same).
            hist.add(0);
            self.contexts.insert(id, hist);
            return Ok(0);
        }
        self.ensure_code()?;
        self.tick()?;
        let range = (self.high + 1).saturating_sub(self.low);
        let code = self.code.unwrap_or(0);
        if code < self.low || code > self.high || range == 0 {
            self.contexts.insert(id, hist);
            return Err(Error::invalid("arithmetic code outside range"));
        }
        let scaled = ((u64::from(total) * u64::from(code - self.low + 1)) - 1) / u64::from(range);
        if scaled >= u64::from(total) {
            self.contexts.insert(id, hist);
            return Err(Error::invalid("arithmetic symbol outside range"));
        }
        let Some((sym, cum, freq)) = hist.find(scaled as u32) else {
            self.contexts.insert(id, hist);
            return Err(Error::invalid("arithmetic symbol not found"));
        };
        let new_low = u64::from(self.low) + u64::from(range) * u64::from(cum) / u64::from(total);
        let new_high =
            u64::from(self.low) + u64::from(range) * u64::from(cum + freq) / u64::from(total) - 1;
        if new_high < new_low || new_high > u64::from(self.high) {
            self.contexts.insert(id, hist);
            return Err(Error::invalid("arithmetic interval"));
        }
        self.low = new_low as u32;
        self.high = new_high as u32;
        self.renorm()?;
        hist.add(sym);
        self.contexts.insert(id, hist);
        Ok(sym)
    }

    fn add_dynamic(&mut self, id: u32, sym: u32) {
        let mut hist = self.contexts.remove(&id).unwrap_or_default();
        hist.add(sym);
        self.contexts.insert(id, hist);
    }

    /// One uncompressed U8. Literal while the coder is initial; static R=256
    /// with bit-reversed symbol order afterwards.
    pub fn read_u8(&mut self) -> Result<u8> {
        if self.no_compression || self.is_initial() {
            return Ok(self.bits.read_bits(8) as u8);
        }
        let value = self.decode_static(256)?;
        Ok(rev8(value as u8))
    }

    /// One uncompressed U16 (low byte first).
    pub fn read_u16(&mut self) -> Result<u16> {
        let lo = u16::from(self.read_u8()?);
        let hi = u16::from(self.read_u8()?);
        Ok(lo | (hi << 8))
    }

    /// One uncompressed U32 (low U16 first).
    pub fn read_u32(&mut self) -> Result<u32> {
        let lo = u32::from(self.read_u16()?);
        let hi = u32::from(self.read_u16()?);
        Ok(lo | (hi << 16))
    }

    /// One uncompressed U64 (low U32 first).
    pub fn read_u64(&mut self) -> Result<u64> {
        let lo = u64::from(self.read_u32()?);
        let hi = u64::from(self.read_u32()?);
        Ok(lo | (hi << 32))
    }

    /// One I32 bit pattern.
    pub fn read_i32(&mut self) -> Result<i32> {
        Ok(self.read_u32()? as i32)
    }

    /// One little-endian F32.
    pub fn read_f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.read_u32()?))
    }

    /// One little-endian F64.
    pub fn read_f64(&mut self) -> Result<f64> {
        Ok(f64::from_bits(self.read_u64()?))
    }

    /// A length-prefixed UTF-8 string.
    pub fn read_string(&mut self) -> Result<String> {
        let len = self.read_u16()? as usize;
        if len > self.max_string {
            return Err(Error::limit("string length"));
        }
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(len)
            .map_err(|_| Error::limit("string allocation"))?;
        for _ in 0..len {
            bytes.push(self.read_u8()?);
        }
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn read_escape_u32(&mut self) -> Result<u32> {
        self.read_u32()
    }

    /// A `[c…]` or `[r…]` U32.
    pub fn read_compressed_u32(&mut self, ctx: Context) -> Result<u32> {
        if self.no_compression {
            return self.read_u32();
        }
        match ctx {
            Context::Static { range } => {
                if range == 0 {
                    // The spec's cZero: a zero-bit escape followed by a raw U32.
                    return self.read_escape_u32();
                }
                if range > 0x3FFE {
                    return self.read_u32();
                }
                self.decode_static(range)
            }
            Context::Dynamic { id } => {
                let sym = self.decode_dynamic(id)?;
                if sym != 0 {
                    return Ok(sym - 1);
                }
                let value = self.read_u32()?;
                if value < 0x10000 {
                    self.add_dynamic(id, value + 1);
                }
                Ok(value)
            }
        }
    }

    /// A `[c…]` or `[r…]` U16.
    pub fn read_compressed_u16(&mut self, ctx: Context) -> Result<u16> {
        if self.no_compression {
            return self.read_u16();
        }
        match ctx {
            Context::Static { range } => {
                if range == 0 {
                    return self.read_u16();
                }
                if range > 0x3FFE {
                    return self.read_u16();
                }
                Ok(self.decode_static(range)? as u16)
            }
            Context::Dynamic { id } => {
                let sym = self.decode_dynamic(id)?;
                if sym != 0 {
                    return Ok((sym - 1) as u16);
                }
                let value = self.read_u16()?;
                self.add_dynamic(id, u32::from(value) + 1);
                Ok(value)
            }
        }
    }

    /// A `[c…]` or `[r…]` U8.
    pub fn read_compressed_u8(&mut self, ctx: Context) -> Result<u8> {
        if self.no_compression {
            return self.read_u8();
        }
        match ctx {
            Context::Static { range } => {
                if range == 0 {
                    return self.read_u8();
                }
                if range > 0x3FFE {
                    return self.read_u8();
                }
                Ok(self.decode_static(range)? as u8)
            }
            Context::Dynamic { id } => {
                let sym = self.decode_dynamic(id)?;
                if sym != 0 {
                    return Ok((sym - 1) as u8);
                }
                let value = self.read_u8()?;
                self.add_dynamic(id, u32::from(value) + 1);
                Ok(value)
            }
        }
    }
}

/// Reverse the bits of a byte (ECMA-363 Annex A's `SwapBits8`).
pub const fn rev8(v: u8) -> u8 {
    const T: [u8; 16] = [0, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15];
    (T[(v & 0x0F) as usize] << 4) | T[(v >> 4) as usize]
}
