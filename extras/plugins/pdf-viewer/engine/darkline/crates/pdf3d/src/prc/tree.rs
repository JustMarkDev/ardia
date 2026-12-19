//! FileStructureTree and the ModelFile: parts, representation items, product
//! occurrences, prototypes, transforms and unit information.
//!
//! Product indices are the format's one unbiased array (sons are 0-based);
//! every other reference is +1 with 0 meaning none.

use super::bitstream::PrcBitReader;
use super::globals::{self, State, skip_user_data};
use crate::budget::{Budget, Limits};
use crate::error::{Error, Result};
use crate::math::Mat4;

/// A reference to an exact B-rep body that has no tessellation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BrepRef {
    /// Topological context index in the Geometry section.
    pub context: u32,
    /// Body index inside that context.
    pub body: u32,
    /// The body is closed.
    pub closed: bool,
}

/// One representation item, flattened where a Set nests.
pub struct Ri {
    /// The tessellation this item draws, if any.
    pub tess: Option<u32>,
    /// The local coordinate system this item uses, if any.
    pub local_cs: Option<u32>,
    /// The item's own style, if it wrote graphics.
    pub style: Option<u32>,
    /// Authored visibility.
    pub visible: bool,
    /// An exact body, when the item is a B-rep model.
    pub brep: Option<BrepRef>,
    /// Members of a Set.
    pub children: Vec<Ri>,
}

/// One part definition.
pub struct Part {
    /// Part name.
    pub name: String,
    /// The part's own style.
    pub style: Option<u32>,
    /// Authored visibility.
    pub visible: bool,
    /// Representation items.
    pub items: Vec<Ri>,
}

/// One product occurrence.
pub struct Product {
    /// Instance name.
    pub name: String,
    /// The occurrence's own style.
    pub style: Option<u32>,
    /// Authored visibility.
    pub visible: bool,
    /// Part index, if any.
    pub part: Option<u32>,
    /// Prototype occurrence index, if any.
    pub prototype: Option<u32>,
    /// The FileStructure the prototype lives in, when not this one.
    pub prototype_fs: Option<[u32; 4]>,
    /// External-data occurrence index, if any.
    pub external: Option<u32>,
    /// The FileStructure the external occurrence lives in.
    pub external_fs: Option<[u32; 4]>,
    /// Son occurrence indices (0-based).
    pub sons: Vec<u32>,
    /// PRC_PRODUCT_BEHAVIOUR_SUPPRESSED.
    pub suppressed: bool,
    /// The graphics record carried PRC_GRAPHICS_Removed.
    pub removed: bool,
    /// Millimetres per model unit, when the file states one.
    pub unit: Option<f64>,
    /// The occurrence's placement relative to its father.
    pub transform: Option<Mat4>,
}

/// The tree of one FileStructure.
pub struct Tree {
    /// Parts in declaration order.
    pub parts: Vec<Part>,
    /// Product occurrences in declaration order (sons before fathers).
    pub products: Vec<Product>,
    /// The FileStructure's root occurrence index.
    pub root: Option<u32>,
}

/// One root product occurrence from the model file.
pub struct RootRef {
    /// The FileStructure UUID.
    pub uuid: [u32; 4],
    /// The occurrence index inside that FileStructure.
    pub index: u32,
    /// Reserved: only the active root is shown.
    pub active: bool,
}

/// The shared ModelFileData section.
pub struct ModelFile {
    /// The model's units came from the CAD file.
    pub units_from_cad: bool,
    /// Millimetres per model unit.
    pub units: f64,
    /// Root occurrences.
    pub roots: Vec<RootRef>,
    /// Advisory in-memory FileStructure order.
    pub order: Vec<u32>,
}

/// Parse a FileStructureTree section.
pub fn parse(
    bytes: &[u8],
    authoring: u32,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<Tree> {
    let mut reader = PrcBitReader::new(
        bytes,
        limits.max_indices.min(usize::MAX as u64) as usize,
        limits.max_string,
    );
    let tag = reader.read_u32()?;
    if tag != 304 {
        return Err(Error::invalid("PRC tree tag"));
    }
    let mut state = State::default();
    let _name = globals::read_base(&mut reader, &mut state, false, limits)?;

    let part_count = count(&mut reader, limits)?;
    let mut parts = Vec::new();
    parts
        .try_reserve_exact(part_count)
        .map_err(|_| Error::limit("PRC part allocation"))?;
    for _ in 0..part_count {
        budget.tick_op()?;
        parts.push(parse_part(
            &mut reader,
            authoring,
            limits,
            budget,
            &mut state,
        )?);
    }

    let product_count = count(&mut reader, limits)?;
    let mut products = Vec::new();
    products
        .try_reserve_exact(product_count)
        .map_err(|_| Error::limit("PRC product allocation"))?;
    for _ in 0..product_count {
        budget.tick_op()?;
        products.push(parse_product(
            &mut reader,
            authoring,
            limits,
            budget,
            &mut state,
        )?);
    }

    let tag = reader.read_u32()?;
    if tag != 302 {
        return Err(Error::invalid("PRC FileStructure tag"));
    }
    let _name = globals::read_base(&mut reader, &mut state, false, limits)?;
    let _next = reader.read_u32()?;
    let root = reader.read_u32()?;
    let root = root.checked_sub(1);
    skip_user_data(&mut reader)?;
    Ok(Tree {
        parts,
        products,
        root,
    })
}

fn parse_part(
    reader: &mut PrcBitReader<'_>,
    authoring: u32,
    limits: &Limits,
    budget: &mut Budget<'_>,
    state: &mut State,
) -> Result<Part> {
    let tag = reader.read_u32()?;
    if tag != 311 {
        return Err(Error::invalid("PRC part tag"));
    }
    let (name, style, _behavior, visible) = globals::read_graphics_named(reader, state, limits)?;
    for _ in 0..6 {
        let value = reader.read_double()?;
        if !value.is_finite() {
            return Err(Error::invalid("non-finite PRC part bounds"));
        }
    }
    let item_count = count(reader, limits)?;
    let mut items = Vec::new();
    items
        .try_reserve_exact(item_count)
        .map_err(|_| Error::limit("PRC part item allocation"))?;
    for _ in 0..item_count {
        budget.tick_op()?;
        items.push(parse_ri(reader, limits, budget, state, 0)?);
    }
    skip_markup_data(reader)?;
    let view_count = count(reader, limits)?;
    for _ in 0..view_count {
        budget.tick_op()?;
        let _ = parse_view(reader, authoring, limits, budget, state)?;
    }
    let _ = authoring;
    skip_user_data(reader)?;
    Ok(Part {
        name,
        style,
        visible,
        items,
    })
}

fn parse_ri(
    reader: &mut PrcBitReader<'_>,
    limits: &Limits,
    budget: &mut Budget<'_>,
    state: &mut State,
    depth: u16,
) -> Result<Ri> {
    if depth > 32 {
        return Err(Error::limit("PRC representation depth"));
    }
    let tag = reader.read_u32()?;
    let (_name, style, _behavior, visible) = globals::read_graphics_named(reader, state, limits)?;
    let local_cs = reader.read_u32()?;
    let tess = reader.read_u32()?;
    let local_cs = local_cs.checked_sub(1);
    let tess = tess.checked_sub(1);
    let mut ri = Ri {
        tess,
        local_cs,
        style,
        visible,
        brep: None,
        children: Vec::new(),
    };
    match tag {
        230 | 231 => {}
        232 => {
            let has_body = reader.read_bool()?;
            let (context, body) = if has_body {
                (reader.read_u32()?, reader.read_u32()?)
            } else {
                (0, 0)
            };
            let closed = reader.read_bool()?;
            ri.brep = Some(BrepRef {
                context: context.saturating_sub(1),
                body: body.saturating_sub(1),
                closed,
            });
        }
        233 => {
            let has_body = reader.read_bool()?;
            if has_body {
                let _context = reader.read_u32()?;
                let _body = reader.read_u32()?;
            }
        }
        234 => {
            if reader.read_bool()? {
                let _origin = reader.read_vec3()?;
            }
            let _direction = reader.read_vec3()?;
        }
        235 => {
            let has_body = reader.read_bool()?;
            if has_body {
                let _context = reader.read_u32()?;
                let _body = reader.read_u32()?;
            }
        }
        236 => {
            let n = count(reader, limits)?;
            for _ in 0..n {
                budget.tick_op()?;
                let _ = reader.read_vec3()?;
            }
        }
        237 => {
            let _closed = reader.read_bool()?;
        }
        238 => {}
        239 => {
            let n = count(reader, limits)?;
            ri.children
                .try_reserve_exact(n)
                .map_err(|_| Error::limit("PRC set allocation"))?;
            for _ in 0..n {
                budget.tick_op()?;
                ri.children
                    .push(parse_ri(reader, limits, budget, state, depth + 1)?);
            }
        }
        240 => {
            let _matrix = globals::read_transformation(reader)?;
        }
        _ => return Err(Error::unsupported("PRC representation item")),
    }
    skip_user_data(reader)?;
    Ok(ri)
}

fn parse_product(
    reader: &mut PrcBitReader<'_>,
    authoring: u32,
    limits: &Limits,
    budget: &mut Budget<'_>,
    state: &mut State,
) -> Result<Product> {
    let tag = reader.read_u32()?;
    if tag != 310 {
        return Err(Error::invalid("PRC product tag"));
    }
    let (name, style, graphics_behavior, visible) =
        globals::read_graphics_named(reader, state, limits)?;
    let part = reader.read_u32()?;
    let prototype = reader.read_u32()?;
    let prototype_fs = if prototype != 0 && !reader.read_bool()? {
        Some(reader.read_uuid()?)
    } else {
        None
    };
    let external = reader.read_u32()?;
    let external_fs = if external != 0 && !reader.read_bool()? {
        Some(reader.read_uuid()?)
    } else {
        None
    };
    let son_count = count(reader, limits)?;
    let mut sons = Vec::new();
    sons.try_reserve_exact(son_count)
        .map_err(|_| Error::limit("PRC son allocation"))?;
    for _ in 0..son_count {
        sons.push(reader.read_u32()?);
    }
    let behavior = reader.read_u8()?;
    let _unit_from_cad = reader.read_bool()?;
    let unit = reader.read_double()?;
    let unit = if unit.is_finite() && unit > 0.0 {
        Some(unit)
    } else {
        None
    };
    let _flags = reader.read_u8()?;
    let _load_status = reader.read_i32()?;
    let transform = if reader.read_bool()? {
        Some(globals::read_transformation(reader)?)
    } else {
        None
    };
    let references = count(reader, limits)?;
    for _ in 0..references {
        budget.tick_op()?;
        skip_entity_reference(reader, limits, state)?;
    }
    skip_markup_data(reader)?;
    let views = count(reader, limits)?;
    for _ in 0..views {
        budget.tick_op()?;
        let _ = parse_view(reader, authoring, limits, budget, state)?;
    }
    if reader.read_bool()? {
        return Err(Error::unsupported("PRC entity filter"));
    }
    let display_filters = count(reader, limits)?;
    if display_filters != 0 {
        return Err(Error::unsupported("PRC display filters"));
    }
    let scene_parameters = count(reader, limits)?;
    if scene_parameters != 0 {
        return Err(Error::unsupported("PRC scene display parameters"));
    }
    let _ = (authoring, budget);
    skip_user_data(reader)?;
    Ok(Product {
        name,
        style,
        visible,
        part: part.checked_sub(1),
        prototype: prototype.checked_sub(1),
        prototype_fs,
        external: external.checked_sub(1),
        external_fs,
        sons,
        suppressed: behavior & 0x01 != 0,
        removed: graphics_behavior & 0x2000 != 0,
        unit,
        transform,
    })
}

fn skip_entity_reference(
    reader: &mut PrcBitReader<'_>,
    limits: &Limits,
    state: &mut State,
) -> Result<()> {
    let (_name, _style, _behavior, _visible) = globals::read_graphics_named(reader, state, limits)?;
    let _local = reader.read_u32()?;
    if reader.read_bool()? {
        let tag = reader.read_u32()?;
        if tag != 205 && tag != 206 {
            return Err(Error::invalid("PRC entity reference tag"));
        }
        let _kind = reader.read_u32()?;
        if !reader.read_bool()? {
            let _uuid = reader.read_uuid()?;
        }
        let _unique = reader.read_u32()?;
    }
    Ok(())
}

fn parse_view(
    reader: &mut PrcBitReader<'_>,
    authoring: u32,
    limits: &Limits,
    budget: &mut Budget<'_>,
    state: &mut State,
) -> Result<String> {
    let tag = reader.read_u32()?;
    if tag != 501 {
        return Err(Error::invalid("PRC view tag"));
    }
    let (name, _style, _behavior, _visible) = globals::read_graphics_named(reader, state, limits)?;
    let annotations = count(reader, limits)?;
    for _ in 0..annotations {
        budget.tick_op()?;
        parse_reference(reader)?;
    }
    parse_surface_plane(reader, limits, state)?;
    if authoring >= 7046 && reader.read_bool()? {
        return Err(Error::unsupported("PRC scene display parameters"));
    }
    if authoring >= 7309 {
        let _annotation_view = reader.read_bool()?;
    }
    if authoring >= 8016 {
        let _default_view = reader.read_bool()?;
        let _direction = reader.read_bool()?;
        let linked = count(reader, limits)?;
        for _ in 0..linked {
            budget.tick_op()?;
            parse_reference(reader)?;
        }
        let filters = count(reader, limits)?;
        if filters != 0 {
            return Err(Error::unsupported("PRC view display filters"));
        }
    }
    skip_user_data(reader)?;
    Ok(name)
}

fn parse_reference(reader: &mut PrcBitReader<'_>) -> Result<()> {
    let tag = reader.read_u32()?;
    if tag != 205 {
        return Err(Error::invalid("PRC reference tag"));
    }
    let _reference_type = reader.read_u32()?;
    if !reader.read_bool()? {
        let _uuid = reader.read_uuid()?;
    }
    let _unique = reader.read_u32()?;
    Ok(())
}

fn parse_surface_plane(
    reader: &mut PrcBitReader<'_>,
    limits: &Limits,
    state: &mut State,
) -> Result<()> {
    let tag = reader.read_u32()?;
    if tag != 86 {
        return Err(Error::invalid("PRC annotation plane tag"));
    }
    if reader.read_bool()? {
        globals::skip_attribute_data(reader, limits)?;
        if !reader.read_bool()? {
            state.name = reader.read_string()?;
        }
        let _identifier = reader.read_u32()?;
    }
    let _extend = reader.read_u32()?;
    let _placement = globals::read_transformation(reader)?;
    let _swap = reader.read_bool()?;
    for _ in 0..4 {
        let _domain = reader.read_double()?;
    }
    for _ in 0..4 {
        let _uv = reader.read_double()?;
    }
    for _ in 0..4 {
        let _plane = reader.read_double()?;
    }
    Ok(())
}

fn skip_markup_data(reader: &mut PrcBitReader<'_>) -> Result<()> {
    let linked = reader.read_u32()?;
    let leaders = reader.read_u32()?;
    let markups = reader.read_u32()?;
    let annotations = reader.read_u32()?;
    if linked != 0 || leaders != 0 || markups != 0 || annotations != 0 {
        return Err(Error::unsupported("PRC markups"));
    }
    Ok(())
}

/// Parse the shared ModelFileData section.
pub fn parse_model(
    bytes: &[u8],
    file_structures: usize,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<ModelFile> {
    let mut reader = PrcBitReader::new(
        bytes,
        limits.max_indices.min(usize::MAX as u64) as usize,
        limits.max_string,
    );
    let schema = reader.read_u32()?;
    if schema != 0 {
        return Err(Error::unsupported("PRC schema extension"));
    }
    let tag = reader.read_u32()?;
    if tag != 301 {
        return Err(Error::invalid("PRC model tag"));
    }
    let mut state = State::default();
    let _name = globals::read_base(&mut reader, &mut state, false, limits)?;
    let units_from_cad = reader.read_bool()?;
    let units = if units_from_cad {
        reader.read_double()?
    } else {
        1.0
    };
    if !units.is_finite() || units < 0.0 {
        return Err(Error::invalid("PRC model units"));
    }
    let root_count = count(&mut reader, limits)?;
    let mut roots = Vec::new();
    roots
        .try_reserve_exact(root_count)
        .map_err(|_| Error::limit("PRC root allocation"))?;
    for _ in 0..root_count {
        budget.tick_op()?;
        let uuid = reader.read_uuid()?;
        let index = reader.read_u32()?;
        let active = reader.read_bool()?;
        roots.push(RootRef {
            uuid,
            index: index.saturating_sub(1),
            active,
        });
    }
    let mut order = Vec::new();
    order
        .try_reserve_exact(file_structures)
        .map_err(|_| Error::limit("PRC order allocation"))?;
    for _ in 0..file_structures {
        order.push(reader.read_u32()?);
    }
    skip_user_data(&mut reader)?;
    Ok(ModelFile {
        units_from_cad,
        units,
        roots,
        order,
    })
}

fn count(reader: &mut PrcBitReader<'_>, limits: &Limits) -> Result<usize> {
    let n = reader.read_u32()? as usize;
    if n as u64 > limits.max_indices {
        return Err(Error::limit("PRC array count"));
    }
    Ok(n)
}
