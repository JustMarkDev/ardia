//! The PRC bit stream: MSB-first bits, the format's variable-length integers,
//! ACOF doubles, Huffman arrays and the compressed width/index arrays.
//!
//! Everything here is bounded by the section's byte length and by an element
//! cap passed at construction: a count read from the file is never used to
//! reserve before it is checked.

use super::acof::ACOF;
use crate::error::{Error, Result};
use std::sync::OnceLock;

/// How a `CharacterArray` learns whether it is Huffman coded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strategy {
    /// One strategy bit precedes the payload.
    Explicit,
    /// No bit; the caller knows (point reference arrays use `count > 3`).
    Implicit(bool),
}

/// A cursor over one uncompressed PRC section. Bit 7 of byte 0 is bit 0.
pub struct PrcBitReader<'a> {
    data: &'a [u8],
    bit: usize,
    end: usize,
    max_elements: usize,
    max_string: usize,
}

impl<'a> PrcBitReader<'a> {
    /// A reader over `data`, refusing arrays larger than `max_elements` and
    /// strings longer than `max_string`.
    pub fn new(data: &'a [u8], max_elements: usize, max_string: usize) -> Self {
        Self {
            data,
            bit: 0,
            end: data.len().saturating_mul(8),
            max_elements,
            max_string,
        }
    }

    /// Bits left in the section.
    pub fn remaining(&self) -> usize {
        self.end.saturating_sub(self.bit)
    }

    /// True when no bits are left.
    pub fn at_end(&self) -> bool {
        self.bit >= self.end
    }

    /// Bit offset from the start of the section (diagnostics).
    pub fn position(&self) -> usize {
        self.bit
    }

    /// Read one bit.
    pub fn read_bit(&mut self) -> Result<bool> {
        if self.bit >= self.end {
            return Err(Error::invalid("PRC bit stream ended"));
        }
        let byte = self.data[self.bit >> 3];
        let value = (byte >> (7 - (self.bit & 7))) & 1;
        self.bit += 1;
        Ok(value != 0)
    }

    /// Read `n` bits (at most 32), most significant first.
    pub fn read_bits(&mut self, n: u32) -> Result<u32> {
        if n > 32 {
            return Err(Error::invalid("PRC bit width"));
        }
        if self.remaining() < n as usize {
            return Err(Error::invalid("PRC bit stream ended"));
        }
        let mut out = 0u32;
        for _ in 0..n {
            out = (out << 1) | u32::from(self.read_bit()?);
        }
        Ok(out)
    }

    /// Skip `n` bits.
    pub fn skip_bits(&mut self, n: u64) -> Result<()> {
        if n > self.remaining() as u64 {
            return Err(Error::invalid("PRC bit stream ended"));
        }
        self.bit += n as usize;
        Ok(())
    }

    /// An 8-bit unsigned character.
    pub fn read_u8(&mut self) -> Result<u8> {
        Ok(self.read_bits(8)? as u8)
    }

    /// One Boolean.
    pub fn read_bool(&mut self) -> Result<bool> {
        self.read_bit()
    }

    /// `UnsignedInteger`: a continuation bit then one little-endian byte per
    /// group, low group first.
    pub fn read_u32(&mut self) -> Result<u32> {
        let mut value = 0u32;
        let mut count = 0u32;
        while self.read_bit()? {
            if count >= 4 {
                return Err(Error::invalid("PRC unsigned integer overflow"));
            }
            let byte = self.read_bits(8)?;
            value |= byte << (8 * count);
            count += 1;
        }
        Ok(value)
    }

    /// `Integer`: the same framing, sign-extended from the last byte.
    pub fn read_i32(&mut self) -> Result<i32> {
        let mut value = 0u32;
        let mut count = 0u32;
        while self.read_bit()? {
            if count >= 4 {
                return Err(Error::invalid("PRC integer overflow"));
            }
            let byte = self.read_bits(8)?;
            value |= byte << (8 * count);
            count += 1;
        }
        match count {
            0 => Ok(0),
            4 => Ok(value as i32),
            _ => {
                let shift = 32 - 8 * count;
                Ok(((value << shift) as i32) >> shift)
            }
        }
    }

    /// A UTF-8 string; a zero present bit is the empty string.
    pub fn read_string(&mut self) -> Result<String> {
        if !self.read_bool()? {
            return Ok(String::new());
        }
        let len = self.read_u32()? as usize;
        if len > self.max_string || len.saturating_mul(8) > self.remaining() {
            return Err(Error::limit("PRC string length"));
        }
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(len)
            .map_err(|_| Error::limit("PRC string allocation"))?;
        for _ in 0..len {
            bytes.push(self.read_u8()?);
        }
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// `UnsignedIntegerWithVariableBitNumber(n)`.
    pub fn read_u32_var_bits(&mut self, n: u8) -> Result<u32> {
        if n == 0 {
            return Ok(0);
        }
        if n > 32 {
            return Err(Error::invalid("PRC variable bit width"));
        }
        self.read_bits(n as u32)
    }

    /// `IntegerWithVariableBitNumber(n)`: sign bit first (`1` is negative),
    /// then `n - 1` magnitude bits.
    pub fn read_i32_var_bits(&mut self, n: u8) -> Result<i64> {
        if n == 0 {
            return Ok(0);
        }
        if n > 32 {
            return Err(Error::invalid("PRC variable bit width"));
        }
        let negative = self.read_bit()?;
        let magnitude = if n == 1 {
            0
        } else {
            i64::from(self.read_bits(u32::from(n - 1))?)
        };
        Ok(if negative { -magnitude } else { magnitude })
    }

    /// `FloatAsBytes`: four bytes, least significant first.
    pub fn read_f32(&mut self) -> Result<f32> {
        let mut bits = 0u32;
        for i in 0..4 {
            bits |= u32::from(self.read_u8()?) << (8 * i);
        }
        Ok(f32::from_bits(bits))
    }

    /// A `Vector3d`.
    pub fn read_vec3(&mut self) -> Result<[f64; 3]> {
        Ok([
            self.read_double()?,
            self.read_double()?,
            self.read_double()?,
        ])
    }

    /// `CompressedUniqueId`: four unsigned integers.
    pub fn read_uuid(&mut self) -> Result<[u32; 4]> {
        Ok([
            self.read_u32()?,
            self.read_u32()?,
            self.read_u32()?,
            self.read_u32()?,
        ])
    }

    /// The ACOF compressed double (ISO 14739-1 11.17).
    pub fn read_double(&mut self) -> Result<f64> {
        let table = double_trie();
        let mut node = 0usize;
        let mut len = 0u8;
        loop {
            if len == 22 {
                return Err(Error::invalid("PRC double code"));
            }
            let bit = u32::from(self.read_bit()?);
            len += 1;
            let Some(next) = table.child(node, bit) else {
                return Err(Error::invalid("PRC double code"));
            };
            node = next;
            if table.leaf(node).is_some() {
                break;
            }
        }
        let Some(index) = table.leaf(node) else {
            return Err(Error::invalid("PRC double code"));
        };
        let entry = ACOF[index];
        if entry.len == 2 && entry.code == 1 {
            return Ok(0.0);
        }
        let negative = self.read_bit()?;
        if entry.ty == 0 {
            let value = f64::from_bits(entry.bits);
            return Ok(if negative { -value } else { value });
        }
        if !self.read_bit()? {
            let value = f64::from_bits(entry.bits);
            return Ok(if negative { -value } else { value });
        }
        let base = f64::from_bits(entry.bits);
        let signed = if negative { -base } else { base };
        let mut bytes = signed.to_bits().to_le_bytes();
        let nibble = self.read_bits(4)? as u8;
        bytes[6] = (bytes[6] & 0xF0) | nibble;
        let mut p = 5i32;
        while p >= 0 {
            if self.read_bit()? {
                bytes[p as usize] = self.read_u8()?;
            } else {
                let offset = self.read_bits(3)? as usize;
                match offset {
                    0 => {
                        let fill = bytes[p as usize + 1];
                        for slot in bytes.iter_mut().take(p as usize + 1) {
                            *slot = fill;
                        }
                        break;
                    }
                    6 => {
                        let fill = bytes[p as usize + 1];
                        for slot in bytes.iter_mut().take(p as usize + 1).skip(1) {
                            *slot = fill;
                        }
                        bytes[0] = self.read_u8()?;
                        break;
                    }
                    7 => return Err(Error::invalid("PRC double byte offset")),
                    _ => {
                        let source = p as usize + offset;
                        if source > 7 {
                            return Err(Error::invalid("PRC double byte offset"));
                        }
                        bytes[p as usize] = bytes[source];
                    }
                }
            }
            p -= 1;
        }
        Ok(f64::from_bits(u64::from_le_bytes(bytes)))
    }

    /// A `CharacterArray`: an optional strategy bit, then raw values or a
    /// Huffman table and its decoded values.
    pub fn read_character_array(&mut self, value_bits: u8, strategy: Strategy) -> Result<Vec<u8>> {
        let compressed = match strategy {
            Strategy::Explicit => self.read_bool()?,
            Strategy::Implicit(value) => value,
        };
        if !compressed {
            let value = self.read_u32()?;
            let n = self.check_count(value)?;
            let mut out = Vec::new();
            out.try_reserve_exact(n)
                .map_err(|_| Error::limit("PRC array allocation"))?;
            for _ in 0..n {
                out.push(self.read_bits(u32::from(value_bits))? as u8);
            }
            return Ok(out);
        }
        let table = self.read_huffman_table(value_bits)?;
        Ok(table
            .decode(self, table.count)?
            .into_iter()
            .map(|value| value as u8)
            .collect())
    }

    /// A `ShortArray`: raw 16-bit little-endian values or a Huffman table.
    pub fn read_short_array(&mut self, value_bits: u8) -> Result<Vec<u16>> {
        if !self.read_bool()? {
            let value = self.read_u32()?;
            let n = self.check_count(value)?;
            let mut out = Vec::new();
            out.try_reserve_exact(n)
                .map_err(|_| Error::limit("PRC array allocation"))?;
            for _ in 0..n {
                let low = self.read_u8()?;
                let high = self.read_u8()?;
                out.push(u16::from(low) | u16::from(high) << 8);
            }
            return Ok(out);
        }
        let table = self.read_huffman_table(value_bits)?;
        Ok(table
            .decode(self, table.count)?
            .into_iter()
            .map(|value| (value & 0xFFFF) as u16)
            .collect())
    }

    /// `CompressedIntegerArray`: width characters, then one signed variable-bit
    /// integer per element.
    pub fn read_compressed_int_array(&mut self) -> Result<Vec<i32>> {
        let widths = self.read_character_array(6, Strategy::Explicit)?;
        let mut out = Vec::new();
        out.try_reserve_exact(widths.len())
            .map_err(|_| Error::limit("PRC array allocation"))?;
        for width in widths {
            let value = self.read_i32_var_bits(width)?;
            if value < i64::from(i32::MIN) || value > i64::from(i32::MAX) {
                return Err(Error::invalid("PRC integer array value"));
            }
            out.push(value as i32);
        }
        Ok(out)
    }

    /// `CompressedIndiceArray`: widths are signed deltas, values are prefix
    /// sums.
    pub fn read_compressed_index_array(&mut self, strategy: Strategy) -> Result<Vec<i32>> {
        let widths = self.read_character_array(6, strategy)?;
        let mut out = Vec::new();
        out.try_reserve_exact(widths.len())
            .map_err(|_| Error::limit("PRC array allocation"))?;
        let mut width = 0i32;
        let mut value = 0i64;
        for (i, delta) in widths.into_iter().enumerate() {
            if i == 0 {
                width = i32::from(delta);
            } else {
                width += i32::from(delta as i8);
            }
            if !(0..=32).contains(&width) {
                return Err(Error::invalid("PRC index width"));
            }
            let step = self.read_i32_var_bits(width as u8)?;
            value = if i == 0 {
                step
            } else {
                value
                    .checked_add(step)
                    .ok_or_else(|| Error::invalid("PRC index overflow"))?
            };
            if value < i64::from(i32::MIN) || value > i64::from(i32::MAX) {
                return Err(Error::invalid("PRC index value"));
            }
            out.push(value as i32);
        }
        Ok(out)
    }

    /// `n` Booleans packed one bit each.
    pub fn read_bool_array(&mut self, n: usize) -> Result<Vec<bool>> {
        if n > self.max_elements {
            return Err(Error::limit("PRC boolean array"));
        }
        let mut out = Vec::new();
        out.try_reserve_exact(n)
            .map_err(|_| Error::limit("PRC array allocation"))?;
        for _ in 0..n {
            out.push(self.read_bit()?);
        }
        Ok(out)
    }

    fn check_count(&self, n: u32) -> Result<usize> {
        let n = n as usize;
        if n > self.max_elements {
            return Err(Error::limit("PRC array count"));
        }
        Ok(n)
    }

    fn read_huffman_table(&mut self, value_bits: u8) -> Result<Huffman> {
        let words = self.read_u32()?;
        let words_n = self.check_count(words)?;
        let mut words = Vec::new();
        words
            .try_reserve_exact(words_n)
            .map_err(|_| Error::limit("PRC Huffman allocation"))?;
        for _ in 0..words_n {
            words.push(self.read_u32()?);
        }
        let mut bits = WordBits {
            words: &words,
            bit: 0,
        };
        let leaves = bits.read(value_bits as u32 + 1)? as usize;
        let max_len = bits.read(8)? as u8;
        if leaves == 0 || leaves > 1 << (value_bits as u32) || max_len == 0 || max_len > 32 {
            return Err(Error::invalid("PRC Huffman table header"));
        }
        let mut root = vec![HuffmanNode {
            child: [-1, -1],
            leaf: None,
        }];
        for _ in 0..leaves {
            let value = bits.read(u32::from(value_bits))?;
            let len = bits.read(8)? as u8;
            if len == 0 || len > max_len {
                return Err(Error::invalid("PRC Huffman code length"));
            }
            let code = bits.read(u32::from(len))?;
            insert(&mut root, len, code, value)?;
        }
        let count = bits.read(32)? as usize;
        if count > self.max_elements {
            return Err(Error::limit("PRC Huffman value count"));
        }
        Ok(Huffman { root, count })
    }
}

struct WordBits<'a> {
    words: &'a [u32],
    bit: usize,
}

impl WordBits<'_> {
    fn read(&mut self, n: u32) -> Result<u32> {
        if n > 32 || self.bit + n as usize > self.words.len() * 32 {
            return Err(Error::invalid("PRC Huffman table ended"));
        }
        let mut value = 0u32;
        for i in 0..n {
            let bit = (self.words[self.bit >> 5] >> (self.bit & 31)) & 1;
            value |= bit << i;
            self.bit += 1;
        }
        Ok(value)
    }
}

#[derive(Clone, Copy)]
struct HuffmanNode {
    child: [i32; 2],
    leaf: Option<u32>,
}

struct Huffman {
    root: Vec<HuffmanNode>,
    count: usize,
}

impl Huffman {
    fn decode(&self, reader: &mut PrcBitReader<'_>, count: usize) -> Result<Vec<u32>> {
        let mut out = Vec::new();
        out.try_reserve_exact(count)
            .map_err(|_| Error::limit("PRC Huffman allocation"))?;
        for _ in 0..count {
            let mut node = 0usize;
            let mut depth = 0u8;
            loop {
                if depth == 32 {
                    return Err(Error::invalid("PRC Huffman code"));
                }
                let bit = usize::from(reader.read_bit()?);
                let next = self.root[node].child[bit];
                if next < 0 {
                    return Err(Error::invalid("PRC Huffman code"));
                }
                node = next as usize;
                depth += 1;
                if let Some(value) = self.root[node].leaf {
                    out.push(value);
                    break;
                }
            }
        }
        Ok(out)
    }
}

fn insert(root: &mut Vec<HuffmanNode>, len: u8, code: u32, value: u32) -> Result<()> {
    let mut node = 0usize;
    for i in (0..len).rev() {
        if root[node].leaf.is_some() {
            return Err(Error::invalid("PRC Huffman prefix"));
        }
        let bit = ((code >> i) & 1) as usize;
        let next = root[node].child[bit];
        if next < 0 {
            root.push(HuffmanNode {
                child: [-1, -1],
                leaf: None,
            });
            let index = (root.len() - 1) as i32;
            root[node].child[bit] = index;
            node = index as usize;
        } else {
            node = next as usize;
        }
    }
    if root[node].leaf.is_some() || root[node].child != [-1, -1] {
        return Err(Error::invalid("PRC Huffman duplicate"));
    }
    root[node].leaf = Some(value);
    Ok(())
}

struct DoubleTrie {
    nodes: Vec<DoubleNode>,
}

#[derive(Clone, Copy)]
struct DoubleNode {
    child: [i32; 2],
    leaf: Option<u16>,
}

impl DoubleTrie {
    fn child(&self, node: usize, bit: u32) -> Option<usize> {
        let next = self.nodes.get(node)?.child[bit as usize];
        (next >= 0).then_some(next as usize)
    }

    fn leaf(&self, node: usize) -> Option<usize> {
        self.nodes.get(node)?.leaf.map(usize::from)
    }
}

fn double_trie() -> &'static DoubleTrie {
    static TRIE: OnceLock<DoubleTrie> = OnceLock::new();
    TRIE.get_or_init(|| {
        let mut nodes = vec![DoubleNode {
            child: [-1, -1],
            leaf: None,
        }];
        for (index, entry) in ACOF.iter().enumerate() {
            let mut node = 0usize;
            for i in (0..entry.len).rev() {
                if nodes[node].leaf.is_some() {
                    break;
                }
                let bit = ((entry.code >> i) & 1) as usize;
                let next = nodes[node].child[bit];
                if next < 0 {
                    nodes.push(DoubleNode {
                        child: [-1, -1],
                        leaf: None,
                    });
                    let new = (nodes.len() - 1) as i32;
                    nodes[node].child[bit] = new;
                    node = new as usize;
                } else {
                    node = next as usize;
                }
            }
            if nodes[node].leaf.is_none() {
                nodes[node].leaf = Some(index as u16);
            }
        }
        DoubleTrie { nodes }
    })
}
