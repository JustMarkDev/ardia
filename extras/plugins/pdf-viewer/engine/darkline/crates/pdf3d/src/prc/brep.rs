//! The exact-geometry seam.
//!
//! PRC can carry a B-rep body with no tessellation. The current decoder records
//! a scene warning for such items and keeps going; this trait is where a later
//! NURBS / trimmed-surface tessellator plugs in without touching the tree walk.
//! It is deliberately tiny: an item is either handled (returning a mesh) or not.

use super::tess::Mesh;
use crate::error::Result;

/// One exact body an RI pointed at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BrepItem {
    /// Topological context index in the Geometry section.
    pub context: u32,
    /// Body index inside that context.
    pub body: u32,
    /// Whether the body is closed.
    pub closed: bool,
}

/// A future exact-geometry tessellator.
pub trait BrepTessellator {
    /// Tessellate one body, or return None when this build cannot.
    fn tessellate(&mut self, item: &BrepItem) -> Result<Option<Mesh>>;
}

/// The default implementation: exact geometry is not tessellated in this build.
pub struct NoBrep;

impl BrepTessellator for NoBrep {
    fn tessellate(&mut self, _item: &BrepItem) -> Result<Option<Mesh>> {
        Ok(None)
    }
}
