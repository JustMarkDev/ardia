//! Resource limits and the one place allocations are charged.
//!
//! Every count in a U3D file is attacker-controlled. The decoder never calls
//! `Vec::with_capacity(n)` with such a count: it checks the count against the
//! remaining byte budget and a per-array limit first, then reserves through
//! [`Budget::try_vec`], which uses `try_reserve_exact` so an honest count still
//! cannot abort the process when memory is short.

use crate::error::{Error, Result};
use core::mem::size_of;

/// Caps for one decode. The three profiles are deliberately generous enough for
/// real CAD exports (a 1M-triangle part, a 4096² texture) while keeping the
/// worst case bounded: every allocation is charged to one of these numbers, so a
/// file cannot pass one cap by spending in another phase.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// Bytes of the input stream itself.
    pub max_input: usize,
    /// Top-level blocks, and declarations nested in modifier chains.
    pub max_blocks: u32,
    /// Bytes in one block's Data section (the input is already sliced by the
    /// caller's PDF stream limit).
    pub max_block_bytes: u64,
    /// Nesting inside modifier chains.
    pub max_chain_depth: u16,
    /// Node declarations.
    pub max_nodes: u32,
    /// Node instances after multi-parent expansion.
    pub max_expanded_nodes: u32,
    /// Node tree depth after expansion.
    pub max_node_depth: u16,
    /// Bytes in one U3D string.
    pub max_string: usize,
    /// Vertices in the assembled scene.
    pub max_vertices: u64,
    /// Triangles in the assembled scene.
    pub max_triangles: u64,
    /// Triangle, line and point indices together.
    pub max_indices: u64,
    /// Parts (one per shading group) and instanced copies of them.
    pub max_parts: u32,
    /// Materials and shaders.
    pub max_materials: u32,
    /// Textures in one scene.
    pub max_textures: u32,
    /// One texture's width or height.
    pub max_texture_dim: u32,
    /// One texture's pixel count.
    pub max_texture_pixels: u64,
    /// Encoded or decoded texture bytes resident in one scene.
    pub max_texture_bytes: u64,
    /// Bytes for vertices, indices, materials and node records.
    pub max_scene_bytes: u64,
    /// Decoded bytes one zlib stream may produce (PRC in a later change; U3D's
    /// arithmetic stream is bounded by `max_symbols` instead).
    pub max_inflated: u64,
    /// Largest output:input ratio accepted for one zlib stream.
    pub max_inflate_ratio: u32,
    /// Arithmetic-coded symbols and other parser steps.
    pub max_ops: u64,
    /// Arithmetic-coded symbols alone (a subset of `max_ops`).
    pub max_symbols: u64,
    /// A single texture's compressed bytes (kept separate from the decoded cap
    /// so a small compressed image cannot exhaust the resident budget).
    pub max_texture_encoded: u64,
}

impl Limits {
    /// A desktop viewer: 64 MiB decoded, 2M vertices, 4M triangles.
    pub const DESKTOP: Self = Self {
        max_input: 256 << 20,
        max_blocks: 65_536,
        max_block_bytes: 32 << 20,
        max_chain_depth: 32,
        max_nodes: 65_536,
        max_expanded_nodes: 1_000_000,
        max_node_depth: 64,
        max_string: 65_535,
        max_vertices: 2_000_000,
        max_triangles: 4_000_000,
        max_indices: 12_000_000,
        max_parts: 65_536,
        max_materials: 16_384,
        max_textures: 1_024,
        max_texture_dim: 4_096,
        max_texture_pixels: 16_777_216,
        max_texture_bytes: 64 << 20,
        max_scene_bytes: 112 << 20,
        max_inflated: 512 << 20,
        max_inflate_ratio: 4_096,
        max_ops: 500_000_000,
        max_symbols: 64_000_000,
        max_texture_encoded: 16 << 20,
    };

    /// A phone: 32 MiB decoded, 500k vertices, 1M triangles.
    pub const MOBILE: Self = Self {
        max_input: 128 << 20,
        max_blocks: 16_384,
        max_block_bytes: 16 << 20,
        max_chain_depth: 32,
        max_nodes: 16_384,
        max_expanded_nodes: 262_144,
        max_node_depth: 64,
        max_string: 65_535,
        max_vertices: 500_000,
        max_triangles: 1_000_000,
        max_indices: 3_000_000,
        max_parts: 16_384,
        max_materials: 4_096,
        max_textures: 256,
        max_texture_dim: 4_096,
        max_texture_pixels: 16_777_216,
        max_texture_bytes: 32 << 20,
        max_scene_bytes: 32 << 20,
        max_inflated: 256 << 20,
        max_inflate_ratio: 4_096,
        max_ops: 160_000_000,
        max_symbols: 16_000_000,
        max_texture_encoded: 8 << 20,
    };

    /// The integration tests' profile: everything a synthetic fixture needs,
    /// nothing a bomb can exploit.
    pub const TEST: Self = Self {
        max_input: 1 << 20,
        max_blocks: 4_096,
        max_block_bytes: 1 << 20,
        max_chain_depth: 16,
        max_nodes: 1_024,
        max_expanded_nodes: 4_096,
        max_node_depth: 32,
        max_string: 4_096,
        max_vertices: 100_000,
        max_triangles: 200_000,
        max_indices: 600_000,
        max_parts: 4_096,
        max_materials: 1_024,
        max_textures: 64,
        max_texture_dim: 1_024,
        max_texture_pixels: 1_048_576,
        max_texture_bytes: 4 << 20,
        max_scene_bytes: 16 << 20,
        max_inflated: 8 << 20,
        max_inflate_ratio: 4_096,
        max_ops: 8_000_000,
        max_symbols: 2_000_000,
        max_texture_encoded: 1 << 20,
    };
}

/// Byte and operation accounting for one decode. All charges are monotonic: a
/// scene keeps its arrays alive after decode, so releasing intermediate bytes
/// would hide the peak from the next phase.
pub struct Budget<'a> {
    limits: Limits,
    used: u64,
    peak: u64,
    ops: u64,
    cancel: Option<&'a dyn Fn() -> bool>,
}

impl<'a> Budget<'a> {
    /// A budget for one decode.
    pub fn new(limits: &Limits, cancel: Option<&'a dyn Fn() -> bool>) -> Self {
        Self {
            limits: *limits,
            used: 0,
            peak: 0,
            ops: 0,
            cancel,
        }
    }

    /// The limits this budget enforces.
    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Bytes charged so far.
    pub fn used(&self) -> u64 {
        self.used
    }

    /// The high-water mark of bytes charged.
    pub fn peak(&self) -> u64 {
        self.peak
    }

    /// Parser steps taken so far.
    pub fn ops(&self) -> u64 {
        self.ops
    }

    /// Charge `n` bytes against the scene budget.
    pub fn charge_bytes(&mut self, n: u64) -> Result<()> {
        let new = self
            .used
            .checked_add(n)
            .ok_or_else(|| Error::limit("byte budget overflow"))?;
        if new > self.limits.max_scene_bytes {
            return Err(Error::limit("scene byte budget"));
        }
        self.used = new;
        self.peak = self.peak.max(new);
        Ok(())
    }

    /// Reserve a vector of `n` `T`s after checking `n <= cap` and charging the
    /// real capacity. A file's count is never passed to `with_capacity`.
    pub fn try_vec<T>(&mut self, n: usize, cap: u64) -> Result<Vec<T>> {
        if n as u64 > cap {
            return Err(Error::limit("array count"));
        }
        let requested = (n as u64)
            .checked_mul(size_of::<T>() as u64)
            .ok_or_else(|| Error::limit("array size overflow"))?;
        self.charge_bytes(requested)?;
        let mut v: Vec<T> = Vec::new();
        v.try_reserve_exact(n)
            .map_err(|_| Error::limit("allocation failed"))?;
        let actual = v.capacity() as u64 * size_of::<T>() as u64;
        if actual > requested {
            self.charge_bytes(actual - requested)?;
        }
        Ok(v)
    }

    /// Charge one parser step.
    pub fn tick_op(&mut self) -> Result<()> {
        self.ops = self
            .ops
            .checked_add(1)
            .ok_or_else(|| Error::limit("op budget"))?;
        if self.ops > self.limits.max_ops {
            return Err(Error::limit("op budget"));
        }
        if self.ops & 0x3FF == 0 {
            self.check_cancel()?;
        }
        Ok(())
    }

    /// Charge `n` parser steps.
    pub fn tick_ops(&mut self, n: u64) -> Result<()> {
        let new = self
            .ops
            .checked_add(n)
            .ok_or_else(|| Error::limit("op budget"))?;
        if new > self.limits.max_ops {
            return Err(Error::limit("op budget"));
        }
        self.ops = new;
        self.check_cancel()
    }

    /// Ask the caller's cancellation callback.
    pub fn check_cancel(&self) -> Result<()> {
        if let Some(cancel) = self.cancel
            && cancel()
        {
            return Err(Error::Cancelled);
        }
        Ok(())
    }
}

/// Inflate one zlib stream with a byte cap and an expansion-ratio cap, streaming
/// 64 KiB at a time so a bomb never becomes one large allocation. This is the
/// PRC section path in the next change; U3D's Data sections are arithmetic-coded,
/// not zlib, so nothing in this decoder inflates today.
pub fn inflate_bounded(src: &[u8], limits: &Limits, budget: &mut Budget<'_>) -> Result<Vec<u8>> {
    use flate2::{Decompress, FlushDecompress, Status};

    if src.len() < 2 {
        return Err(Error::invalid("zlib header truncated"));
    }
    let (cmf, flg) = (src[0], src[1]);
    if cmf & 0x0F != 8 {
        return Err(Error::invalid("zlib stream is not deflate"));
    }
    if cmf >> 4 > 7 {
        return Err(Error::invalid("zlib window is larger than 32 KiB"));
    }
    if (u16::from(cmf) << 8 | u16::from(flg)) % 31 != 0 {
        return Err(Error::invalid("zlib header check bits"));
    }
    if flg & 0x20 != 0 {
        return Err(Error::unsupported("zlib preset dictionary"));
    }

    let mut decoder = Decompress::new(true);
    let mut out = Vec::new();
    let mut chunk = [0u8; 64 * 1024];
    let mut in_pos = 0usize;
    let mut stalled = 0u32;
    let mut total = 0u64;

    loop {
        let before_in = decoder.total_in();
        let before_out = decoder.total_out();
        let status = decoder
            .decompress(&src[in_pos..], &mut chunk, FlushDecompress::None)
            .map_err(|_| Error::invalid("zlib stream"))?;
        let produced = (decoder.total_out() - before_out) as usize;
        in_pos = decoder.total_in() as usize;

        if produced > 0 {
            total = total
                .checked_add(produced as u64)
                .ok_or_else(|| Error::limit("inflate size"))?;
            let ratio_cap = u64::from(limits.max_inflate_ratio)
                .saturating_mul(src.len() as u64)
                .saturating_add(4096);
            if produced as u64 > limits.max_inflated
                || total > limits.max_inflated
                || total > ratio_cap
            {
                return Err(Error::limit("inflate budget"));
            }
            budget.charge_bytes(produced as u64)?;
            out.extend_from_slice(&chunk[..produced]);
        }

        match status {
            Status::StreamEnd => break,
            Status::Ok | Status::BufError => {}
        }

        if decoder.total_in() == before_in && decoder.total_out() == before_out {
            stalled += 1;
            if stalled >= 2 {
                return Err(Error::invalid("zlib stream makes no progress"));
            }
        } else {
            stalled = 0;
        }
        if in_pos >= src.len() && status != Status::StreamEnd {
            return Err(Error::invalid("zlib stream truncated"));
        }
        if in_pos > src.len() {
            return Err(Error::invalid("zlib input overrun"));
        }
    }

    let trailing = &src[in_pos.min(src.len())..];
    if trailing.len() > 3 || trailing.iter().any(|&b| b != 0) {
        return Err(Error::invalid("zlib trailing bytes"));
    }
    Ok(out)
}
