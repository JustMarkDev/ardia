//! The PRC container: the 43-byte start header, FileStructure descriptions,
//! the uncompressed picture blocks, and per-section zlib inflation.
//!
//! Only the frozen header bytes are read with plain little-endian loads; every
//! compressed section goes through `inflate_bounded` so its output is charged
//! and capped before it is allocated. Geometry and ExtraGeometry are validated
//! as offsets and never inflated: a tessellation-first viewer does not need them.

use crate::budget::{Budget, Limits, inflate_bounded};
use crate::error::{Error, Result};

/// One FileStructure's header and the three sections this decoder reads.
pub struct FileStructure {
    /// The FileStructure UUID, as four little-endian words.
    pub uuid: [u32; 4],
    /// The version fields from the FileStructure header (schema gates use this,
    /// not the file-level values).
    pub authoring_version: u32,
    /// Minimum reader version.
    pub min_version: u32,
    /// Embedded picture blocks from the FileStructure header.
    pub pictures: Vec<Vec<u8>>,
    /// Inflated schema + Globals section.
    pub globals: Vec<u8>,
    /// Inflated Tree section.
    pub tree: Vec<u8>,
    /// Inflated Tessellation section.
    pub tess: Vec<u8>,
}

/// A parsed PRC file: every FileStructure plus the shared model file.
pub struct PrcFile {
    /// File-level minimum reader version.
    pub min_version: u32,
    /// File-level authoring version.
    pub authoring_version: u32,
    /// FileStructures in physical order.
    pub structures: Vec<FileStructure>,
    /// Inflated ModelFileData section.
    pub model: Vec<u8>,
    /// Picture blocks carried by the file header itself (a rare fallback).
    pub header_pictures: Vec<Vec<u8>>,
}

struct Description {
    uuid: [u32; 4],
    offsets: Vec<u32>,
}

/// Parse the container and inflate the sections this build uses.
pub fn parse(bytes: &[u8], limits: &Limits, budget: &mut Budget<'_>) -> Result<PrcFile> {
    if bytes.len() > limits.max_input {
        return Err(Error::limit("PRC input size"));
    }
    if bytes.len() < 47 {
        return Err(Error::invalid("PRC header truncated"));
    }
    if &bytes[0..3] != b"PRC" {
        return Err(Error::invalid("PRC magic"));
    }
    let min_version = le_u32(bytes, 3)?;
    let authoring_version = le_u32(bytes, 7)?;
    if min_version > 10001 {
        return Err(Error::unsupported("PRC reader version"));
    }
    let count = le_u32(bytes, 43)?;
    if count == 0 || count > 1024 {
        return Err(Error::limit("PRC FileStructure count"));
    }
    let mut pos = 47usize;
    let mut descs = Vec::new();
    descs
        .try_reserve_exact(count as usize)
        .map_err(|_| Error::limit("PRC FileStructure allocation"))?;
    for _ in 0..count {
        budget.tick_op()?;
        let uuid = le_uuid(bytes, pos)?;
        pos += 16;
        let _reserved = le_u32(bytes, pos)?;
        pos += 4;
        let section_count = le_u32(bytes, pos)?;
        pos += 4;
        if section_count > 64 {
            return Err(Error::limit("PRC section count"));
        }
        let mut offsets = Vec::new();
        offsets
            .try_reserve_exact(section_count as usize)
            .map_err(|_| Error::limit("PRC section offset allocation"))?;
        for _ in 0..section_count {
            offsets.push(le_u32(bytes, pos)?);
            pos += 4;
        }
        descs.push(Description { uuid, offsets });
    }
    let model_start = le_u32(bytes, pos)? as usize;
    pos += 4;
    let model_end = le_u32(bytes, pos)? as usize;
    pos += 4;
    let file_count = le_u32(bytes, pos)? as usize;
    pos += 4;
    if model_start > model_end || model_end > bytes.len() || model_start < pos || model_start < 47 {
        return Err(Error::invalid("PRC model section bounds"));
    }
    let header_pictures = read_blocks(bytes, &mut pos, file_count, model_start, limits, budget)?;

    let mut structures = Vec::new();
    structures
        .try_reserve_exact(descs.len())
        .map_err(|_| Error::limit("PRC FileStructure allocation"))?;
    for desc in descs {
        budget.tick_op()?;
        let offsets = &desc.offsets;
        if offsets.len() < 4 {
            return Err(Error::unsupported("PRC FileStructure sections"));
        }
        if offsets[0] < 47 || offsets[0] as usize >= model_start {
            return Err(Error::invalid("PRC FileStructure offset"));
        }
        for pair in offsets.windows(2) {
            if pair[0] > pair[1] || pair[1] as usize > model_start {
                return Err(Error::invalid("PRC section offsets"));
            }
        }
        if *offsets.last().unwrap_or(&0) as usize > model_start {
            return Err(Error::invalid("PRC section offset past the model"));
        }

        let header = &bytes[offsets[0] as usize..];
        if header.len() < 47 || &header[0..3] != b"PRC" {
            return Err(Error::invalid("PRC FileStructure header"));
        }
        let fs_min = le_u32(header, 3)?;
        let fs_authoring = le_u32(header, 7)?;
        let fs_uuid = le_uuid(header, 11)?;
        if fs_uuid != desc.uuid {
            return Err(Error::invalid("PRC FileStructure UUID mismatch"));
        }
        let pictures_count = le_u32(header, 43)? as usize;
        let mut header_pos = 47usize;
        let header_end = offsets.get(1).copied().unwrap_or(model_start as u32) as usize;
        let pictures = read_blocks(
            header,
            &mut header_pos,
            pictures_count,
            header
                .len()
                .min(header_end.saturating_sub(offsets[0] as usize)),
            limits,
            budget,
        )?;

        let end_of = |index: usize| -> Result<usize> {
            let next = offsets
                .get(index + 1)
                .copied()
                .unwrap_or(model_start as u32) as usize;
            if next < offsets[index] as usize || next > model_start {
                return Err(Error::invalid("PRC section extents"));
            }
            Ok(next)
        };
        let mut section = |index: usize| -> Result<Vec<u8>> {
            let start = offsets[index] as usize;
            let end = end_of(index)?;
            if start == end {
                return Ok(Vec::new());
            }
            inflate_bounded(&bytes[start..end], limits, budget)
        };
        let globals = section(1)?;
        let tree = section(2)?;
        let tess = section(3)?;
        if globals.is_empty() || tree.is_empty() || tess.is_empty() {
            return Err(Error::invalid("PRC FileStructure is missing a section"));
        }
        structures.push(FileStructure {
            uuid: desc.uuid,
            authoring_version: fs_authoring,
            min_version: fs_min,
            pictures,
            globals,
            tree,
            tess,
        });
    }

    if model_start == model_end {
        return Err(Error::invalid("PRC model file is empty"));
    }
    let model = inflate_bounded(&bytes[model_start..model_end], limits, budget)?;
    Ok(PrcFile {
        min_version,
        authoring_version,
        structures,
        model,
        header_pictures,
    })
}

fn read_blocks(
    bytes: &[u8],
    pos: &mut usize,
    count: usize,
    end: usize,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<Vec<Vec<u8>>> {
    if count > 4096 {
        return Err(Error::limit("PRC picture count"));
    }
    let mut out = Vec::new();
    out.try_reserve_exact(count)
        .map_err(|_| Error::limit("PRC picture allocation"))?;
    for _ in 0..count {
        budget.tick_op()?;
        if *pos + 4 > end {
            return Err(Error::invalid("PRC picture block header"));
        }
        let size = le_u32(bytes, *pos)? as usize;
        *pos += 4;
        if size > end.saturating_sub(*pos) || size as u64 > limits.max_texture_encoded {
            return Err(Error::limit("PRC picture block size"));
        }
        let block = bytes[*pos..*pos + size].to_vec();
        budget.charge_bytes(size as u64)?;
        *pos += size;
        out.push(block);
    }
    Ok(out)
}

fn le_u32(bytes: &[u8], offset: usize) -> Result<u32> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| Error::invalid("PRC file ended"))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn le_uuid(bytes: &[u8], offset: usize) -> Result<[u32; 4]> {
    Ok([
        le_u32(bytes, offset)?,
        le_u32(bytes, offset + 4)?,
        le_u32(bytes, offset + 8)?,
        le_u32(bytes, offset + 12)?,
    ])
}
