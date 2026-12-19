//! ECMA-363 block framing: the File Header, generic blocks, metadata and
//! Modifier Chains.
//!
//! Every block is `U32 type, U32 data size, U32 metadata size`, then the data,
//! 0–3 bytes of padding, the metadata and its padding. Sizes exclude padding.
//! Offsets are relative to byte 0 of the decoded U3D stream and every block
//! starts 4-byte aligned. Unknown blocks are skipped by size, never interpreted.

use crate::budget::{Budget, Limits};
use crate::error::{Error, Result};

/// The U3D File Header block type (bytes `55 33 44 00`).
pub const FILE_HEADER: u32 = 0x0044_3355;
/// A Modifier Chain.
pub const MODIFIER_CHAIN: u32 = 0xFFFF_FF14;
/// A Priority Update continuation.
pub const PRIORITY_UPDATE: u32 = 0xFFFF_FF15;
/// A new object type declaration.
pub const NEW_OBJECT_TYPE: u32 = 0xFFFF_FF16;
/// Group Node.
pub const GROUP_NODE: u32 = 0xFFFF_FF21;
/// Model Node.
pub const MODEL_NODE: u32 = 0xFFFF_FF22;
/// Light Node.
pub const LIGHT_NODE: u32 = 0xFFFF_FF23;
/// View Node.
pub const VIEW_NODE: u32 = 0xFFFF_FF24;
/// CLOD Mesh Declaration.
pub const CLOD_MESH: u32 = 0xFFFF_FF31;
/// Point Set Declaration.
pub const POINT_SET: u32 = 0xFFFF_FF36;
/// Line Set Declaration.
pub const LINE_SET: u32 = 0xFFFF_FF37;
/// CLOD Base Mesh continuation.
pub const CLOD_BASE: u32 = 0xFFFF_FF3B;
/// CLOD Progressive Mesh continuation.
pub const CLOD_PROGRESSIVE: u32 = 0xFFFF_FF3C;
/// Point Set continuation.
pub const POINT_CONT: u32 = 0xFFFF_FF3E;
/// Line Set continuation.
pub const LINE_CONT: u32 = 0xFFFF_FF3F;
/// Shading Modifier.
pub const SHADING_MODIFIER: u32 = 0xFFFF_FF45;
/// CLOD Modifier.
pub const CLOD_MODIFIER: u32 = 0xFFFF_FF46;
/// Light Resource.
pub const LIGHT_RESOURCE: u32 = 0xFFFF_FF51;
/// View Resource.
pub const VIEW_RESOURCE: u32 = 0xFFFF_FF52;
/// Lit Texture Shader.
pub const LIT_TEXTURE_SHADER: u32 = 0xFFFF_FF53;
/// Material Resource.
pub const MATERIAL_RESOURCE: u32 = 0xFFFF_FF54;
/// Texture Resource Declaration.
pub const TEXTURE_DECL: u32 = 0xFFFF_FF55;
/// Texture Resource continuation.
pub const TEXTURE_CONT: u32 = 0xFFFF_FF5C;

/// Pad to a 4-byte boundary.
pub const fn align4(n: usize) -> usize {
    (n + 3) & !3
}

/// Pad bytes after `n` stored bytes.
pub const fn pad4(n: usize) -> usize {
    (4 - (n & 3)) & 3
}

/// The File Header's fixed fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FileHeader {
    /// Format major version (0 for conforming encoders).
    pub major: i16,
    /// Format minor version.
    pub minor: i16,
    /// Profile bits: 0x2 extensible, 0x4 no compression, 0x8 defined units.
    pub profile: u32,
    /// Bytes in the declaration section, including this header and padding.
    pub declaration_size: u32,
    /// Declared file size; the actual decoded length is authoritative.
    pub file_size: u64,
    /// MIBenum character encoding (106 = UTF-8).
    pub encoding: u32,
    /// Metres per file unit (1.0 when absent).
    pub units: f64,
    /// Offset just past the header block.
    pub block_end: usize,
}

impl FileHeader {
    /// `profile & 0x04`: every `[c…]` field is stored as its literal type.
    pub fn no_compression(&self) -> bool {
        self.profile & 0x04 != 0
    }

    /// `profile & 0x08`: a units scaling factor is present.
    pub fn has_units(&self) -> bool {
        self.profile & 0x08 != 0
    }
}

/// A generic block with slices into the input.
#[derive(Clone, Copy, Debug)]
pub struct Block<'a> {
    /// Block type.
    pub kind: u32,
    /// Data section, `DataSize` bytes.
    pub data: &'a [u8],
    /// Metadata section, `MetaDataSize` bytes.
    pub meta: &'a [u8],
    /// Offset of the block's first byte.
    pub start: usize,
    /// Offset just past the block (aligned).
    pub end: usize,
}

/// Parse the File Header. The magic must be at offset 0; a byte-swapped or PRC
/// stream is rejected rather than guessed at.
pub fn parse_file_header(
    bytes: &[u8],
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<FileHeader> {
    if bytes.len() < 12 {
        return Err(Error::invalid("file header truncated"));
    }
    let kind = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
    if kind != FILE_HEADER {
        if kind == 0x5533_4400 {
            return Err(Error::invalid("byte-swapped U3D stream"));
        }
        if bytes.starts_with(b"PRC") {
            return Err(Error::unsupported("PRC stream is not U3D"));
        }
        return Err(Error::invalid("not a U3D stream"));
    }
    let data_size = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as u64;
    let meta_size = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as u64;
    if data_size < 24 {
        return Err(Error::invalid("file header data size"));
    }
    if data_size > limits.max_block_bytes {
        return Err(Error::limit("file header data size"));
    }
    if data_size > u64::from(u32::MAX) {
        return Err(Error::limit("file header data size"));
    }
    let data_end = 12u64
        .checked_add(align4(data_size as usize) as u64)
        .ok_or_else(|| Error::limit("file header size"))?;
    let block_end = data_end
        .checked_add(align4(meta_size as usize) as u64)
        .ok_or_else(|| Error::limit("file header size"))?;
    if block_end > bytes.len() as u64 {
        return Err(Error::invalid("file header runs past the stream"));
    }
    budget.tick_op()?;

    let mut major = 0i16;
    let mut minor = 0i16;
    let mut profile = 0u32;
    let mut declaration_size = 0u32;
    let mut file_size = 0u64;
    let mut encoding = 106u32;
    if data_size >= 24 {
        major = i16::from_le_bytes(bytes[12..14].try_into().unwrap());
        minor = i16::from_le_bytes(bytes[14..16].try_into().unwrap());
        profile = u32::from_le_bytes(bytes[16..20].try_into().unwrap());
        declaration_size = u32::from_le_bytes(bytes[20..24].try_into().unwrap());
    }
    // The File Header's DataSize is 24 (or 32 with units); it excludes the
    // 12-byte block header. File Size and Character Encoding live in the last
    // 12 bytes of the 24-byte base payload.
    if data_size >= 24 {
        file_size = u64::from_le_bytes(bytes[24..32].try_into().unwrap());
        encoding = u32::from_le_bytes(bytes[32..36].try_into().unwrap());
    }
    let mut units = 1.0f64;
    if profile & 0x08 != 0 && data_size >= 32 && bytes.len() >= 44 {
        let value = f64::from_le_bytes(bytes[36..44].try_into().unwrap());
        if value.is_finite() && value > 0.0 && value <= 1e9 {
            units = value;
        }
    }
    let _ = declaration_size;
    let _ = file_size;
    let _ = encoding;
    let _ = (major, minor);
    budget.check_cancel()?;
    Ok(FileHeader {
        major,
        minor,
        profile,
        declaration_size,
        file_size,
        encoding,
        units,
        block_end: block_end as usize,
    })
}

/// Parse one block starting at `pos` (which must be 4-byte aligned and inside
/// `end`). Returns the block and the next offset.
pub fn parse_block<'a>(
    bytes: &'a [u8],
    pos: usize,
    end: usize,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<(Block<'a>, usize)> {
    if !pos.is_multiple_of(4) {
        return Err(Error::invalid("block is not 4-byte aligned"));
    }
    let header_end = pos
        .checked_add(12)
        .ok_or_else(|| Error::invalid("block offset"))?;
    if header_end > end || header_end > bytes.len() {
        return Err(Error::invalid("block header truncated"));
    }
    let kind = u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap());
    let data_size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
    let meta_size = u32::from_le_bytes(bytes[pos + 8..pos + 12].try_into().unwrap()) as usize;
    if data_size as u64 > limits.max_block_bytes {
        return Err(Error::limit("block data size"));
    }
    let data_start = header_end;
    let data_end = data_start
        .checked_add(align4(data_size))
        .ok_or_else(|| Error::limit("block data size"))?;
    let next = data_end
        .checked_add(align4(meta_size))
        .ok_or_else(|| Error::limit("block metadata size"))?;
    if data_end > end || next > end || next > bytes.len() {
        return Err(Error::invalid("block runs past its container"));
    }
    budget.tick_op()?;
    let block = Block {
        kind,
        data: &bytes[data_start..data_start + data_size],
        meta: &bytes[data_end..data_end + meta_size],
        start: pos,
        end: next,
    };
    Ok((block, next))
}

/// A Modifier Chain's header and nested declaration blocks.
#[derive(Clone, Debug)]
pub struct Chain<'a> {
    /// Chain name (also the name of every modifier in it).
    pub name: String,
    /// 0 node/instance, 1 model resource, 2 texture resource.
    pub kind: u32,
    /// Bit 0 bounding sphere, bit 1 AABB.
    pub attrs: u32,
    /// Nested declaration blocks, in file order.
    pub modifiers: Vec<Block<'a>>,
}

/// Parse a Modifier Chain block.
pub fn parse_chain<'a>(
    block: Block<'a>,
    limits: &Limits,
    budget: &mut Budget<'_>,
    depth: u16,
) -> Result<Chain<'a>> {
    if depth > limits.max_chain_depth {
        return Err(Error::limit("modifier chain depth"));
    }
    let data = block.data;
    let mut cursor = Cursor::new(data, limits.max_string);
    let name = cursor.string()?;
    let kind = cursor.u32()?;
    let attrs = cursor.u32()?;
    if attrs & 1 != 0 {
        for _ in 0..4 {
            cursor.f32()?;
        }
    }
    if attrs & 2 != 0 {
        for _ in 0..6 {
            cursor.f32()?;
        }
    }
    // Pad until the absolute block offset is 4-aligned. The block data starts
    // 4-aligned, so the cursor's relative position is the alignment.
    cursor.align4()?;
    let count = cursor.u32()? as usize;
    if count as u32 > limits.max_blocks {
        return Err(Error::limit("modifier count"));
    }
    let mut modifiers = Vec::new();
    modifiers
        .try_reserve_exact(count)
        .map_err(|_| Error::limit("modifier allocation"))?;
    let mut pos = cursor.pos();
    let end = data.len();
    for _ in 0..count {
        if !pos.is_multiple_of(4) {
            return Err(Error::invalid("nested block alignment"));
        }
        let (nested, next) = parse_block(data, pos, end, limits, budget)?;
        modifiers.push(nested);
        pos = next;
        if modifiers.len() > limits.max_blocks as usize {
            return Err(Error::limit("modifier count"));
        }
    }
    Ok(Chain {
        name,
        kind,
        attrs,
        modifiers,
    })
}

/// A metadata value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MetaValue {
    /// A text value.
    Text(String),
    /// A binary value.
    Binary(Vec<u8>),
}

/// Parse a block's metadata key/value pairs. Metadata is never needed for
/// geometry, but it is bounded and exposed for inspection.
pub fn parse_metadata(
    meta: &[u8],
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<Vec<(String, MetaValue)>> {
    if meta.is_empty() {
        return Ok(Vec::new());
    }
    if meta.len() < 4 {
        return Err(Error::invalid("metadata truncated"));
    }
    let count = u32::from_le_bytes(meta[0..4].try_into().unwrap()) as usize;
    if count > (meta.len() - 4) / 6 || count as u32 > limits.max_blocks {
        return Err(Error::invalid("metadata count"));
    }
    let mut cursor = Cursor::new(&meta[4..], limits.max_string);
    let mut out = Vec::new();
    out.try_reserve_exact(count)
        .map_err(|_| Error::limit("metadata allocation"))?;
    for _ in 0..count {
        budget.tick_op()?;
        let attrs = cursor.u32()?;
        let key = cursor.string()?;
        let value = if attrs & 1 == 0 {
            MetaValue::Text(cursor.string()?)
        } else {
            let n = cursor.u32()? as usize;
            if n > cursor.remaining() {
                return Err(Error::invalid("metadata value"));
            }
            let bytes = cursor.bytes(n)?.to_vec();
            MetaValue::Binary(bytes)
        };
        out.push((key, value));
    }
    Ok(out)
}

/// A literal little-endian reader with checked bounds and a string cap.
#[derive(Clone, Debug)]
pub struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
    max_string: usize,
}

impl<'a> Cursor<'a> {
    /// A cursor at the start of `data`.
    pub fn new(data: &'a [u8], max_string: usize) -> Self {
        Self {
            data,
            pos: 0,
            max_string,
        }
    }

    /// Current offset.
    pub fn pos(&self) -> usize {
        self.pos
    }

    /// Bytes not yet consumed.
    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    /// Whether the cursor reached the end.
    pub fn is_eof(&self) -> bool {
        self.pos >= self.data.len()
    }

    fn need(&self, n: usize) -> Result<()> {
        if self
            .pos
            .checked_add(n)
            .is_none_or(|end| end > self.data.len())
        {
            return Err(Error::invalid("block data truncated"));
        }
        Ok(())
    }

    /// `n` raw bytes.
    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        self.need(n)?;
        let out = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(out)
    }

    /// Skip `n` bytes.
    pub fn skip(&mut self, n: usize) -> Result<()> {
        self.need(n)?;
        self.pos += n;
        Ok(())
    }

    /// Pad to the next 4-byte boundary.
    pub fn align4(&mut self) -> Result<()> {
        let pad = pad4(self.pos);
        self.skip(pad)
    }

    /// One byte.
    pub fn u8(&mut self) -> Result<u8> {
        self.need(1)?;
        let v = self.data[self.pos];
        self.pos += 1;
        Ok(v)
    }

    /// One U16.
    pub fn u16(&mut self) -> Result<u16> {
        let b = self.bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    /// One U32.
    pub fn u32(&mut self) -> Result<u32> {
        let b = self.bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// One U64.
    pub fn u64(&mut self) -> Result<u64> {
        let b = self.bytes(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    /// One I32.
    pub fn i32(&mut self) -> Result<i32> {
        Ok(self.u32()? as i32)
    }

    /// One I16.
    pub fn i16(&mut self) -> Result<i16> {
        Ok(self.u16()? as i16)
    }

    /// One F32.
    pub fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.u32()?))
    }

    /// One F64.
    pub fn f64(&mut self) -> Result<f64> {
        Ok(f64::from_bits(self.u64()?))
    }

    /// A U16-length-prefixed UTF-8 string.
    pub fn string(&mut self) -> Result<String> {
        let len = self.u16()? as usize;
        if len > self.max_string {
            return Err(Error::limit("string length"));
        }
        let bytes = self.bytes(len)?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }

    /// The rest of the data.
    pub fn rest(&mut self) -> &'a [u8] {
        let out = &self.data[self.pos..];
        self.pos = self.data.len();
        out
    }
}
