//! U3D geometry generators: CLOD mesh declaration, base mesh, progressive
//! resolution updates, line sets and point sets.
//!
//! The declaration blocks are literal little-endian. The continuation blocks are
//! read through [`ArithmeticDecoder`] from bit 0, so the literal prefix and the
//! arithmetic-coded face/update stream share one cursor and the initial-state
//! fast path does the right thing at the boundary.

use crate::budget::{Budget, Limits};
use crate::error::{Error, Result};
use crate::math::{Quat, Vec3};
use crate::u3d::bitstream::{ArithmeticDecoder, Context};
use crate::u3d::blocks::{Block, Cursor};
use rustc_hash::FxHashSet;

/// What a generator declaration produces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeneratorKind {
    /// Triangles.
    Mesh,
    /// Line segments.
    Lines,
    /// Points.
    Points,
}

/// One shading description: per-vertex attribute flags and texture layers.
#[derive(Clone, Debug, PartialEq)]
pub struct ShadingDesc {
    /// Bit 0 per-vertex diffuse, bit 1 per-vertex specular.
    pub attrs: u32,
    /// Components used per texture layer (1..=4).
    pub layers: Vec<u32>,
}

/// A CLOD/line/point declaration.
#[derive(Clone, Debug, PartialEq)]
pub struct GeneratorDecl {
    /// Name (the model resource name).
    pub name: String,
    /// Chain index (0 for the generator).
    pub chain_index: u32,
    /// What it generates.
    pub kind: GeneratorKind,
    /// No normal indices on corners.
    pub exclude_normals: bool,
    /// Maximum faces (or lines/points).
    pub max_faces: u32,
    /// Maximum positions.
    pub max_positions: u32,
    /// Maximum normals.
    pub max_normals: u32,
    /// Maximum diffuse colours.
    pub max_diffuse: u32,
    /// Maximum specular colours.
    pub max_specular: u32,
    /// Maximum texture coordinates.
    pub max_texcoords: u32,
    /// Shading descriptions.
    pub shadings: Vec<ShadingDesc>,
    /// Positions in the base mesh.
    pub min_res: u32,
    /// Positions in the final mesh.
    pub max_res: u32,
    /// Position inverse quantisation factor.
    pub pos_iq: f32,
    /// Normal inverse quantisation factor.
    pub norm_iq: f32,
    /// Texture coordinate inverse quantisation factor.
    pub tex_iq: f32,
    /// Diffuse inverse quantisation factor.
    pub diff_iq: f32,
    /// Specular inverse quantisation factor.
    pub spec_iq: f32,
    /// Normal merge crease parameter.
    pub crease: f32,
}

/// One triangle with per-corner attribute indices. `u32::MAX` means absent.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    /// Index into the declaration's shading list.
    pub shading: u32,
    /// Position indices.
    pub pos: [u32; 3],
    /// Normal indices.
    pub normal: [u32; 3],
    /// Diffuse colour indices.
    pub diffuse: [u32; 3],
    /// Specular colour indices.
    pub specular: [u32; 3],
    /// Texture coordinate indices, one array per layer.
    pub tex: Vec<[u32; 3]>,
}

/// One line segment.
#[derive(Clone, Debug, PartialEq)]
pub struct LinePrim {
    /// Shading index.
    pub shading: u32,
    /// Endpoint positions.
    pub pos: [u32; 2],
    /// Endpoint normals.
    pub normal: [u32; 2],
    /// Endpoint diffuse colours.
    pub diffuse: [u32; 2],
    /// Endpoint specular colours.
    pub specular: [u32; 2],
    /// Endpoint texture coordinates, one array per layer.
    pub tex: Vec<[u32; 2]>,
}

/// One point.
#[derive(Clone, Debug, PartialEq)]
pub struct PointPrim {
    /// Shading index.
    pub shading: u32,
    /// Position.
    pub pos: u32,
    /// Normal.
    pub normal: u32,
    /// Diffuse colour.
    pub diffuse: u32,
    /// Specular colour.
    pub specular: u32,
    /// Texture coordinates, one per layer.
    pub tex: Vec<u32>,
}

/// Decoded pools and primitives.
#[derive(Clone, Debug, Default)]
pub struct DecodedMesh {
    /// Positions.
    pub positions: Vec<Vec3>,
    /// Normals.
    pub normals: Vec<Vec3>,
    /// Diffuse colours (RGBA).
    pub diffuse: Vec<[f32; 4]>,
    /// Specular colours (RGBA).
    pub specular: Vec<[f32; 4]>,
    /// Texture coordinates (UVST).
    pub texcoords: Vec<[f32; 4]>,
    /// Triangles.
    pub faces: Vec<Face>,
    /// Lines.
    pub lines: Vec<LinePrim>,
    /// Points.
    pub points: Vec<PointPrim>,
    /// Shading descriptions copied from the declaration.
    pub shadings: Vec<ShadingDesc>,
    /// Position -> incident face indices.
    pub pos_faces: Vec<Vec<u32>>,
}

impl DecodedMesh {
    /// Rebuild the position-to-face adjacency after the base mesh.
    pub fn rebuild_adjacency(&mut self, budget: &mut Budget<'_>) -> Result<()> {
        // Security invariant (T04-001): faces are visited in strictly increasing
        // index order, so deduplicating only a face's three corners builds
        // adjacency in O(faces) instead of O(faces^2) Vec::contains scans on
        // degenerate (0,0,0) meshes, while charging Budget ops and polling cancel.
        budget.check_cancel()?;
        self.pos_faces.clear();
        self.pos_faces.resize(self.positions.len(), Vec::new());
        for (i, face) in self.faces.iter().enumerate() {
            budget.tick_op()?;
            let idx = i as u32;
            let [p0, p1, p2] = face.pos;
            if let Some(list) = self.pos_faces.get_mut(p0 as usize) {
                list.push(idx);
            }
            if p1 != p0
                && let Some(list) = self.pos_faces.get_mut(p1 as usize)
            {
                list.push(idx);
            }
            if p2 != p0
                && p2 != p1
                && let Some(list) = self.pos_faces.get_mut(p2 as usize)
            {
                list.push(idx);
            }
        }
        Ok(())
    }
}

fn read_shadings(
    cursor: &mut Cursor<'_>,
    count: u32,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<Vec<ShadingDesc>> {
    if count > limits.max_materials {
        return Err(Error::limit("shading count"));
    }
    let mut out = Vec::new();
    out.try_reserve_exact(count as usize)
        .map_err(|_| Error::limit("shading allocation"))?;
    for _ in 0..count {
        budget.tick_op()?;
        let attrs = cursor.u32()?;
        let layers = cursor.u32()?;
        if layers > 32 {
            return Err(Error::limit("texture layer count"));
        }
        let mut dims = Vec::new();
        dims.try_reserve_exact(layers as usize)
            .map_err(|_| Error::limit("texture layer allocation"))?;
        for _ in 0..layers {
            let d = cursor.u32()?;
            if !(1..=4).contains(&d) {
                return Err(Error::invalid("texture coordinate dimensions"));
            }
            dims.push(d);
        }
        let _original = cursor.u32()?;
        out.push(ShadingDesc {
            attrs,
            layers: dims,
        });
    }
    Ok(out)
}

fn parse_resource_desc(
    cursor: &mut Cursor<'_>,
    reserved_params: bool,
    budget: &mut Budget<'_>,
    limits: &Limits,
) -> Result<(f32, f32, f32, f32, f32, f32)> {
    budget.tick_op()?;
    let _pos_quality = cursor.u32()?;
    let _normal_quality = cursor.u32()?;
    let _tex_quality = cursor.u32()?;
    let pos_iq = cursor.f32()?;
    let norm_iq = cursor.f32()?;
    let tex_iq = cursor.f32()?;
    let diff_iq = cursor.f32()?;
    let spec_iq = cursor.f32()?;
    // Several real exporters (the 100-byte declaration is common) stop right
    // after the five inverse-quantisation factors: no crease/update/tolerance
    // and no BoneCount. Read the tail only when it is actually present.
    let mut crease = 0.9;
    if cursor.remaining() < 12 {
        // Real exporters end the 100-byte declaration right after the five
        // inverse-quantisation factors: no crease/update/tolerance and no bones.
        return Ok((pos_iq, norm_iq, tex_iq, diff_iq, spec_iq, crease));
    }
    if reserved_params {
        let _r1 = cursor.u32()?;
        let _r2 = cursor.u32()?;
        let _r3 = cursor.u32()?;
        crease = 0.0;
    } else {
        crease = cursor.f32()?;
        let _update = cursor.f32()?;
        let _tolerance = cursor.f32()?;
    }
    skip_skeleton(cursor, budget, limits)?;
    Ok((pos_iq, norm_iq, tex_iq, diff_iq, spec_iq, crease))
}

fn skip_skeleton(cursor: &mut Cursor<'_>, budget: &mut Budget<'_>, limits: &Limits) -> Result<()> {
    if cursor.remaining() < 4 {
        // Older encoders omitted the bone count entirely.
        return Ok(());
    }
    let bone_count = cursor.u32()?;
    if bone_count > limits.max_nodes {
        return Err(Error::limit("bone count"));
    }
    if bone_count as usize > cursor.remaining() / 8 {
        return Err(Error::invalid("bone table truncated"));
    }
    for _ in 0..bone_count {
        budget.tick_op()?;
        let _name = cursor.string()?;
        let _parent = cursor.string()?;
        let attrs = cursor.u32()?;
        let _length = cursor.f32()?;
        for _ in 0..3 {
            cursor.f32()?;
        }
        for _ in 0..4 {
            cursor.f32()?;
        }
        if attrs & 1 != 0 {
            let _links = cursor.u32()?;
            let _link_length = cursor.f32()?;
        }
        if attrs & 2 != 0 {
            for _ in 0..8 {
                cursor.f32()?;
            }
        }
        for _ in 0..6 {
            cursor.f32()?;
        }
    }
    Ok(())
}

/// Parse a CLOD Mesh Declaration (`0xFFFFFF31`).
pub fn parse_mesh_decl(
    block: Block<'_>,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<GeneratorDecl> {
    let mut cursor = Cursor::new(block.data, limits.max_string);
    let name = cursor.string()?;
    let chain_index = cursor.u32()?;
    let mesh_attrs = cursor.u32()?;
    let max_faces = cursor.u32()?;
    let max_positions = cursor.u32()?;
    let max_normals = cursor.u32()?;
    let max_diffuse = cursor.u32()?;
    let max_specular = cursor.u32()?;
    let max_texcoords = cursor.u32()?;
    let shading_count = cursor.u32()?;
    let shadings = read_shadings(&mut cursor, shading_count, limits, budget)?;
    let min_res = cursor.u32()?;
    let max_res = cursor.u32()?;
    let (pos_iq, norm_iq, tex_iq, diff_iq, spec_iq, crease) =
        parse_resource_desc(&mut cursor, false, budget, limits)?;

    if max_faces as u64 > limits.max_triangles
        || max_positions as u64 > limits.max_vertices
        || max_normals as u64 > limits.max_vertices
        || max_texcoords as u64 > limits.max_vertices
        || max_res > max_positions
        || min_res > max_res
    {
        return Err(Error::limit("mesh declaration counts"));
    }
    Ok(GeneratorDecl {
        name,
        chain_index,
        kind: GeneratorKind::Mesh,
        exclude_normals: mesh_attrs & 1 != 0,
        max_faces,
        max_positions,
        max_normals,
        max_diffuse,
        max_specular,
        max_texcoords,
        shadings,
        min_res,
        max_res,
        pos_iq: finite_iq(pos_iq),
        norm_iq: finite_iq(norm_iq),
        tex_iq: finite_iq(tex_iq),
        diff_iq: finite_iq(diff_iq),
        spec_iq: finite_iq(spec_iq),
        crease,
    })
}

/// Parse a Line Set Declaration (`0xFFFFFF37`) or Point Set Declaration
/// (`0xFFFFFF36`).
pub fn parse_primitive_decl(
    block: Block<'_>,
    kind: GeneratorKind,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<GeneratorDecl> {
    let mut cursor = Cursor::new(block.data, limits.max_string);
    let name = cursor.string()?;
    let chain_index = cursor.u32()?;
    let _reserved = cursor.u32()?;
    let max_faces = cursor.u32()?;
    let max_positions = cursor.u32()?;
    let max_normals = cursor.u32()?;
    let max_diffuse = cursor.u32()?;
    let max_specular = cursor.u32()?;
    let max_texcoords = cursor.u32()?;
    let shading_count = cursor.u32()?;
    let shadings = read_shadings(&mut cursor, shading_count, limits, budget)?;
    let min_res = cursor.u32()?;
    let max_res = cursor.u32()?;
    let (pos_iq, norm_iq, tex_iq, diff_iq, spec_iq, _crease) =
        parse_resource_desc(&mut cursor, true, budget, limits)?;
    if max_faces as u64 > limits.max_triangles
        || max_positions as u64 > limits.max_vertices
        || max_res > max_positions
        || min_res > max_res
    {
        return Err(Error::limit("primitive declaration counts"));
    }
    Ok(GeneratorDecl {
        name,
        chain_index,
        kind,
        exclude_normals: false,
        max_faces,
        max_positions,
        max_normals,
        max_diffuse,
        max_specular,
        max_texcoords,
        shadings,
        min_res,
        max_res,
        pos_iq: finite_iq(pos_iq),
        norm_iq: finite_iq(norm_iq),
        tex_iq: finite_iq(tex_iq),
        diff_iq: finite_iq(diff_iq),
        spec_iq: finite_iq(spec_iq),
        crease: 0.0,
    })
}

fn finite_iq(v: f32) -> f32 {
    if v.is_finite() && v.abs() <= 1e9 {
        v
    } else {
        1.0
    }
}

fn read_vec3(dec: &mut ArithmeticDecoder<'_>) -> Result<Vec3> {
    let x = dec.read_f32()?;
    let y = dec.read_f32()?;
    let z = dec.read_f32()?;
    if !x.is_finite() || !y.is_finite() || !z.is_finite() {
        return Err(Error::invalid("non-finite position or normal"));
    }
    Ok(Vec3::new(x as f64, y as f64, z as f64))
}

fn read_color4(dec: &mut ArithmeticDecoder<'_>) -> Result<[f32; 4]> {
    let mut c = [0.0f32; 4];
    for slot in &mut c {
        let v = dec.read_f32()?;
        if !v.is_finite() {
            return Err(Error::invalid("non-finite colour"));
        }
        *slot = v.clamp(0.0, 1.0);
    }
    Ok(c)
}

fn read_tex4(dec: &mut ArithmeticDecoder<'_>) -> Result<[f32; 4]> {
    let mut t = [0.0f32; 4];
    for slot in &mut t {
        let v = dec.read_f32()?;
        if !v.is_finite() {
            return Err(Error::invalid("non-finite texture coordinate"));
        }
        *slot = v;
    }
    Ok(t)
}

fn static_ctx(range: u32) -> Context {
    Context::Static { range }
}

fn dyn_ctx(id: u32) -> Context {
    Context::Dynamic { id }
}

/// Decode a CLOD Base Mesh continuation (`0xFFFFFF3B`).
pub fn decode_base(
    decl: &GeneratorDecl,
    block: Block<'_>,
    no_compression: bool,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<DecodedMesh> {
    let mut dec = ArithmeticDecoder::new(block.data, no_compression, limits);
    let name = dec.read_string()?;
    let _chain_index = dec.read_u32()?;
    if name != decl.name {
        // A continuation whose name mismatches its declaration is an orphan.
        return Err(Error::invalid("base mesh name mismatch"));
    }
    let face_count = dec.read_u32()?;
    let pos_count = dec.read_u32()?;
    let normal_count = dec.read_u32()?;
    let diffuse_count = dec.read_u32()?;
    let specular_count = dec.read_u32()?;
    let tex_count = dec.read_u32()?;
    if face_count as u64 > u64::from(decl.max_faces)
        || face_count as u64 > limits.max_triangles
        || pos_count as u64 > u64::from(decl.max_positions)
        || pos_count as u64 > limits.max_vertices
        || normal_count as u64 > u64::from(decl.max_normals)
        || diffuse_count as u64 > u64::from(decl.max_diffuse)
        || specular_count as u64 > u64::from(decl.max_specular)
        || tex_count as u64 > u64::from(decl.max_texcoords)
    {
        return Err(Error::limit("base mesh counts"));
    }

    let mut out = DecodedMesh {
        shadings: decl.shadings.clone(),
        ..DecodedMesh::default()
    };
    out.positions = budget.try_vec(pos_count as usize, limits.max_vertices)?;
    out.normals = budget.try_vec(normal_count as usize, limits.max_vertices)?;
    out.diffuse = budget.try_vec(diffuse_count as usize, limits.max_vertices)?;
    out.specular = budget.try_vec(specular_count as usize, limits.max_vertices)?;
    out.texcoords = budget.try_vec(tex_count as usize, limits.max_vertices)?;
    out.faces = budget.try_vec(face_count as usize, limits.max_triangles)?;

    for _ in 0..pos_count {
        out.positions.push(read_vec3(&mut dec)?);
    }
    for _ in 0..normal_count {
        out.normals.push(read_vec3(&mut dec)?);
    }
    for _ in 0..diffuse_count {
        out.diffuse.push(read_color4(&mut dec)?);
    }
    for _ in 0..specular_count {
        out.specular.push(read_color4(&mut dec)?);
    }
    for _ in 0..tex_count {
        out.texcoords.push(read_tex4(&mut dec)?);
    }

    for _ in 0..face_count {
        budget.tick_op()?;
        let shading = dec.read_compressed_u32(dyn_ctx(1))?;
        let sd = decl
            .shadings
            .get(shading as usize)
            .ok_or_else(|| Error::invalid("shading index outside the declaration"))?;
        let mut face = Face {
            shading,
            pos: [0; 3],
            normal: [u32::MAX; 3],
            diffuse: [u32::MAX; 3],
            specular: [u32::MAX; 3],
            tex: Vec::new(),
        };
        face.tex = budget.try_vec(sd.layers.len(), 32)?;
        face.tex.resize(sd.layers.len(), [u32::MAX; 3]);
        for corner in 0..3 {
            let p = dec.read_compressed_u32(static_ctx(pos_count))?;
            if p >= pos_count {
                return Err(Error::invalid("position index outside the base mesh"));
            }
            face.pos[corner] = p;
            if !decl.exclude_normals {
                if normal_count == 0 {
                    return Err(Error::invalid("normal index with no normals"));
                }
                let n = dec.read_compressed_u32(static_ctx(normal_count))?;
                if n >= normal_count {
                    return Err(Error::invalid("normal index outside the base mesh"));
                }
                face.normal[corner] = n;
            }
            if sd.attrs & 1 != 0 {
                if diffuse_count == 0 {
                    return Err(Error::invalid("diffuse index with no colours"));
                }
                let d = dec.read_compressed_u32(static_ctx(diffuse_count))?;
                if d >= diffuse_count {
                    return Err(Error::invalid("diffuse index outside the base mesh"));
                }
                face.diffuse[corner] = d;
            }
            if sd.attrs & 2 != 0 {
                if specular_count == 0 {
                    return Err(Error::invalid("specular index with no colours"));
                }
                let s = dec.read_compressed_u32(static_ctx(specular_count))?;
                if s >= specular_count {
                    return Err(Error::invalid("specular index outside the base mesh"));
                }
                face.specular[corner] = s;
            }
            for (layer, _) in sd.layers.iter().enumerate() {
                if tex_count == 0 {
                    return Err(Error::invalid("texture index with no coordinates"));
                }
                let t = dec.read_compressed_u32(static_ctx(tex_count))?;
                if t >= tex_count {
                    return Err(Error::invalid("texture index outside the base mesh"));
                }
                face.tex[layer][corner] = t;
            }
        }
        out.faces.push(face);
    }
    out.rebuild_adjacency(budget)?;
    Ok(out)
}

fn unique_desc(mut v: Vec<u32>) -> Vec<u32> {
    v.sort_unstable_by(|a, b| b.cmp(a));
    v.dedup();
    v
}

fn faces_using(mesh: &DecodedMesh, split: u32) -> Vec<u32> {
    let mut v = mesh
        .pos_faces
        .get(split as usize)
        .cloned()
        .unwrap_or_default();
    v.sort_unstable_by(|a, b| b.cmp(a));
    v
}

fn local_positions(mesh: &DecodedMesh, split: u32) -> Vec<u32> {
    let mut out = Vec::new();
    for &f in mesh.pos_faces.get(split as usize).into_iter().flatten() {
        if let Some(face) = mesh.faces.get(f as usize) {
            for &p in &face.pos {
                if p != split {
                    out.push(p);
                }
            }
        }
    }
    unique_desc(out)
}

#[derive(Clone, Copy)]
enum Attr {
    Diffuse,
    Specular,
    Tex(usize),
}

fn local_attr(mesh: &DecodedMesh, split: u32, attr: Attr) -> Vec<u32> {
    let mut out = Vec::new();
    for &f in mesh.pos_faces.get(split as usize).into_iter().flatten() {
        let Some(face) = mesh.faces.get(f as usize) else {
            continue;
        };
        for corner in 0..3 {
            let idx = match attr {
                Attr::Diffuse => face.diffuse[corner],
                Attr::Specular => face.specular[corner],
                Attr::Tex(layer) => face.tex.get(layer).map_or(u32::MAX, |t| t[corner]),
            };
            if idx != u32::MAX {
                out.push(idx);
            }
        }
    }
    unique_desc(out)
}

fn average_attr(mesh: &DecodedMesh, split: u32, attr: Attr, _iq: f32) -> [f64; 4] {
    let indices = local_attr(mesh, split, attr);
    if indices.is_empty() {
        return [0.0; 4];
    }
    let mut sum = [0.0f64; 4];
    let mut n = 0.0;
    for idx in indices {
        let v = match attr {
            Attr::Diffuse => mesh
                .diffuse
                .get(idx as usize)
                .map(|c| [c[0] as f64, c[1] as f64, c[2] as f64, c[3] as f64]),
            Attr::Specular => mesh
                .specular
                .get(idx as usize)
                .map(|c| [c[0] as f64, c[1] as f64, c[2] as f64, c[3] as f64]),
            Attr::Tex(_) => mesh
                .texcoords
                .get(idx as usize)
                .map(|c| [c[0] as f64, c[1] as f64, c[2] as f64, c[3] as f64]),
        };
        if let Some(v) = v {
            for i in 0..4 {
                sum[i] += v[i];
            }
            n += 1.0;
        }
    }
    if n == 0.0 {
        [0.0; 4]
    } else {
        [sum[0] / n, sum[1] / n, sum[2] / n, sum[3] / n]
    }
}

/// The reference decoder's Stay/Move prediction (ECMA-363 9.6.1.3.4.7).
/// Returns 0 no guess, 1 predict move, 2 predict stay, 3 predict move from a
/// neighbour, 4 predict stay from a neighbour.
#[allow(clippy::if_same_then_else)]
fn predict_staymove(
    mesh: &DecodedMesh,
    face_index: u32,
    split: u32,
    left_thirds: &FxHashSet<u32>,
    right_thirds: &FxHashSet<u32>,
    move_positions: &FxHashSet<u32>,
    stay_positions: &FxHashSet<u32>,
) -> u32 {
    let Some(face) = mesh.faces.get(face_index as usize) else {
        return 0;
    };
    let p = face.pos;
    let pred = if p[0] == split {
        if right_thirds.contains(&p[1]) {
            1
        } else if right_thirds.contains(&p[2]) {
            2
        } else if left_thirds.contains(&p[1]) {
            2
        } else if left_thirds.contains(&p[2]) {
            1
        } else {
            0
        }
    } else if p[1] == split {
        if right_thirds.contains(&p[2]) {
            1
        } else if right_thirds.contains(&p[0]) {
            2
        } else if left_thirds.contains(&p[2]) {
            2
        } else if left_thirds.contains(&p[0]) {
            1
        } else {
            0
        }
    } else if p[2] == split {
        if right_thirds.contains(&p[0]) {
            1
        } else if right_thirds.contains(&p[1]) {
            2
        } else if left_thirds.contains(&p[0]) {
            2
        } else if left_thirds.contains(&p[1]) {
            1
        } else {
            0
        }
    } else {
        0
    };
    if pred != 0 {
        return pred;
    }
    if move_positions.contains(&p[0])
        || move_positions.contains(&p[1])
        || move_positions.contains(&p[2])
    {
        return 3;
    }
    if stay_positions.contains(&p[0])
        || stay_positions.contains(&p[1])
        || stay_positions.contains(&p[2])
    {
        return 4;
    }
    0
}

struct NewFace {
    shading: u32,
    orientation: u8,
    third: u32,
}

/// Decode a CLOD Progressive Mesh continuation (`0xFFFFFF3C`) into `mesh`.
pub fn decode_progressive(
    decl: &GeneratorDecl,
    block: Block<'_>,
    mesh: &mut DecodedMesh,
    no_compression: bool,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<()> {
    let mut dec = ArithmeticDecoder::new(block.data, no_compression, limits);
    let name = dec.read_string()?;
    let _chain_index = dec.read_u32()?;
    if name != decl.name {
        return Err(Error::invalid("progressive mesh name mismatch"));
    }
    let start = dec.read_u32()?;
    let end = dec.read_u32()?;
    if start as usize != mesh.positions.len() {
        return Err(Error::invalid("progressive mesh start resolution"));
    }
    if end < start || end > decl.max_res || end > decl.max_positions {
        return Err(Error::invalid("progressive mesh end resolution"));
    }

    // The duplicate flags refer to the most recently used value for a role,
    // across the whole continuation block (the reference decoder keeps these in
    // member fields).
    let mut last_diffuse = [0u32; 3];
    let mut last_specular = [0u32; 3];
    let max_layers = decl
        .shadings
        .iter()
        .map(|s| s.layers.len())
        .max()
        .unwrap_or(0);
    let mut last_tex = vec![[0u32; 3]; max_layers];

    for curr in start..end {
        budget.tick_op()?;
        let split = if curr == 0 {
            let v = dec.read_compressed_u32(static_ctx(0))?;
            if v != 0 {
                return Err(Error::invalid("zero-context split position"));
            }
            0
        } else {
            let v = dec.read_compressed_u32(static_ctx(curr))?;
            if v >= curr {
                return Err(Error::invalid("split position outside the mesh"));
            }
            v
        };

        // New colour and texture-coordinate entries.
        let new_diffuse_start = mesh.diffuse.len();
        let nd = dec.read_compressed_u16(dyn_ctx(0x63))? as usize;
        if nd > limits.max_vertices as usize {
            return Err(Error::limit("new diffuse colours"));
        }
        // Security invariant: anything sized by a file count is charged to the
        // Budget — Vec::push growth loops and scene assembly included.
        budget.charge_bytes((nd as u64).saturating_mul(std::mem::size_of::<[f32; 4]>() as u64))?;
        let diff_pred = if nd > 0 {
            average_attr(mesh, split, Attr::Diffuse, decl.diff_iq)
        } else {
            [0.0; 4]
        };
        for _ in 0..nd {
            budget.tick_op()?;
            let sign = dec.read_compressed_u8(dyn_ctx(0x64))?;
            let pred = diff_pred;
            let mut c = [0.0f32; 4];
            for (i, slot) in c.iter_mut().enumerate() {
                let d = dec.read_compressed_u32(dyn_ctx(0x3C + i as u32))?;
                let s = (sign >> i) & 1;
                let v = pred[i]
                    + if s == 0 { 1.0 } else { -1.0 } * f64::from(d) * f64::from(decl.diff_iq);
                if !v.is_finite() {
                    return Err(Error::invalid("non-finite colour"));
                }
                *slot = v.clamp(-1e6, 1e6) as f32;
            }
            mesh.diffuse.push(c);
        }

        let new_specular_start = mesh.specular.len();
        let ns = dec.read_compressed_u16(dyn_ctx(0x65))? as usize;
        if ns > limits.max_vertices as usize {
            return Err(Error::limit("new specular colours"));
        }
        budget.charge_bytes((ns as u64).saturating_mul(std::mem::size_of::<[f32; 4]>() as u64))?;
        let spec_pred = if ns > 0 {
            average_attr(mesh, split, Attr::Specular, decl.spec_iq)
        } else {
            [0.0; 4]
        };
        for _ in 0..ns {
            budget.tick_op()?;
            let sign = dec.read_compressed_u8(dyn_ctx(0x66))?;
            let pred = spec_pred;
            let mut c = [0.0f32; 4];
            for (i, slot) in c.iter_mut().enumerate() {
                let d = dec.read_compressed_u32(dyn_ctx(0x3C + i as u32))?;
                let s = (sign >> i) & 1;
                let v = pred[i]
                    + if s == 0 { 1.0 } else { -1.0 } * f64::from(d) * f64::from(decl.spec_iq);
                if !v.is_finite() {
                    return Err(Error::invalid("non-finite colour"));
                }
                *slot = v.clamp(-1e6, 1e6) as f32;
            }
            mesh.specular.push(c);
        }

        let new_tex_start = mesh.texcoords.len();
        let nt = dec.read_compressed_u16(dyn_ctx(0x7B))? as usize;
        if nt > limits.max_vertices as usize {
            return Err(Error::limit("new texture coordinates"));
        }
        budget.charge_bytes((nt as u64).saturating_mul(std::mem::size_of::<[f32; 4]>() as u64))?;
        let tex_pred = if nt > 0 {
            average_attr(mesh, split, Attr::Tex(0), decl.tex_iq)
        } else {
            [0.0; 4]
        };
        for _ in 0..nt {
            budget.tick_op()?;
            let sign = dec.read_compressed_u8(dyn_ctx(0x67))?;
            let pred = tex_pred;
            let mut t = [0.0f32; 4];
            for (i, slot) in t.iter_mut().enumerate() {
                let d = dec.read_compressed_u32(dyn_ctx(0x21 + i as u32))?;
                let s = (sign >> i) & 1;
                let v = pred[i]
                    + if s == 0 { 1.0 } else { -1.0 } * f64::from(d) * f64::from(decl.tex_iq);
                if !v.is_finite() {
                    return Err(Error::invalid("non-finite texture coordinate"));
                }
                *slot = v.clamp(-1e6, 1e6) as f32;
            }
            mesh.texcoords.push(t);
        }

        let new_face_count = dec.read_compressed_u32(dyn_ctx(0x01))? as usize;

        if new_face_count > 4096 {
            return Err(Error::invalid("new face count per update"));
        }
        if mesh.faces.len().saturating_add(new_face_count) as u64 > u64::from(decl.max_faces) {
            return Err(Error::limit("mesh face count"));
        }
        let mut local_pos = local_positions(mesh, split);
        budget.charge_bytes(
            (new_face_count as u64).saturating_mul(std::mem::size_of::<NewFace>() as u64),
        )?;
        let mut new_faces: Vec<NewFace> = Vec::new();
        new_faces
            .try_reserve_exact(new_face_count)
            .map_err(|_| Error::limit("new face allocation"))?;
        for _ in 0..new_face_count {
            budget.tick_op()?;
            // Progressive faces use uACContextShadingID = 65, unlike the base
            // mesh's uACContextBaseShadingID = 1.
            let shading = dec.read_compressed_u32(dyn_ctx(0x41))?;
            let sd = decl
                .shadings
                .get(shading as usize)
                .ok_or_else(|| Error::invalid("new face shading"))?;
            let orientation = dec.read_compressed_u8(dyn_ctx(0x02))?;
            if orientation != 1 && orientation != 2 {
                return Err(Error::invalid("face orientation"));
            }
            let third_type = dec.read_compressed_u8(dyn_ctx(0x03))?;
            let third = if third_type == 1 {
                let idx = dec.read_compressed_u32(dyn_ctx(0x04))? as usize;
                *local_pos
                    .get(idx)
                    .ok_or_else(|| Error::invalid("local third position"))?
            } else if third_type == 2 {
                let idx = dec.read_compressed_u32(static_ctx(curr))?;
                if idx >= curr {
                    return Err(Error::invalid("global third position"));
                }
                // Security invariant (T04-002): local_pos stays sorted
                // descending, so probe with binary search and charge Budget
                // ops for the linear shift on insert instead of re-sorting.
                if let Err(pos) = local_pos.binary_search_by(|a| idx.cmp(a)) {
                    budget.tick_ops((local_pos.len() as u64).saturating_add(1))?;
                    local_pos.insert(pos, idx);
                }
                idx
            } else {
                return Err(Error::invalid("third position type"));
            };
            if third == split {
                return Err(Error::invalid("face has duplicate positions"));
            }
            let _ = sd;
            new_faces.push(NewFace {
                shading,
                orientation,
                third,
            });
        }

        // Stay/move for the faces using the split position, descending face id.
        let old_faces = faces_using(mesh, split);
        let mut moves = Vec::new();
        moves
            .try_reserve_exact(old_faces.len())
            .map_err(|_| Error::limit("stay/move allocation"))?;
        // Security invariant (T04-002): track thirds and move/stay position sets
        // in hash sets (O(1) lookup/insert rather than O(old_faces^2) Vec scans)
        // and charge Budget ops per incident face so op limits and cancellation
        // remain reachable inside a single progressive update.
        let mut left_thirds: FxHashSet<u32> = FxHashSet::default();
        let mut right_thirds: FxHashSet<u32> = FxHashSet::default();
        for nf in &new_faces {
            if nf.orientation == 1 {
                left_thirds.insert(nf.third);
            } else {
                right_thirds.insert(nf.third);
            }
        }
        let mut move_positions: FxHashSet<u32> = FxHashSet::default();
        let mut stay_positions: FxHashSet<u32> = FxHashSet::default();
        for &f in &old_faces {
            budget.tick_op()?;
            let pred = predict_staymove(
                mesh,
                f,
                split,
                &left_thirds,
                &right_thirds,
                &move_positions,
                &stay_positions,
            );
            let v = dec.read_compressed_u8(dyn_ctx(0x0F + pred))?;
            let moved = v != 0;
            moves.push(moved);
            if let Some(face) = mesh.faces.get(f as usize) {
                let set = if moved {
                    &mut move_positions
                } else {
                    &mut stay_positions
                };
                for &p in &face.pos {
                    if p != split {
                        set.insert(p);
                    }
                }
            }
        }

        // Move-face info, in the same descending order.
        for (&f, &moved) in old_faces.iter().zip(moves.iter()) {
            budget.tick_op()?;
            if !moved {
                continue;
            }
            let sd = {
                let face = mesh
                    .faces
                    .get(f as usize)
                    .ok_or_else(|| Error::invalid("move face"))?;
                decl.shadings.get(face.shading as usize).cloned()
            };
            let Some(sd) = sd else {
                return Err(Error::invalid("move face shading"));
            };
            let split_corner = mesh.faces[f as usize].pos.iter().position(|&p| p == split);
            let Some(sc) = split_corner else { continue };
            if sd.attrs & 1 != 0 {
                let keep = dec.read_compressed_u8(dyn_ctx(0x68))?;
                if keep == 1 {
                    let ty = dec.read_compressed_u8(dyn_ctx(0x69))?;
                    let idx =
                        resolve_index(&mut dec, ty, Attr::Diffuse, split, mesh, new_diffuse_start)?;
                    mesh.faces[f as usize].diffuse[sc] = idx;
                }
            }
            if sd.attrs & 2 != 0 {
                let keep = dec.read_compressed_u8(dyn_ctx(0x6D))?;
                if keep == 1 {
                    let ty = dec.read_compressed_u8(dyn_ctx(0x6E))?;
                    let idx = resolve_index(
                        &mut dec,
                        ty,
                        Attr::Specular,
                        split,
                        mesh,
                        new_specular_start,
                    )?;
                    mesh.faces[f as usize].specular[sc] = idx;
                }
            }
            for layer in 0..sd.layers.len() {
                let keep = dec.read_compressed_u8(dyn_ctx(0x72))?;
                if keep == 1 {
                    let ty = dec.read_compressed_u8(dyn_ctx(0x73))?;
                    let idx =
                        resolve_index(&mut dec, ty, Attr::Tex(layer), split, mesh, new_tex_start)?;
                    if let Some(t) = mesh.faces[f as usize].tex.get_mut(layer) {
                        t[sc] = idx;
                    }
                }
            }
            for p in &mut mesh.faces[f as usize].pos {
                if *p == split {
                    *p = curr;
                }
            }
        }

        // New-face attribute info.
        type NewFaceAttrs = (
            Face,
            [Option<u32>; 3],
            [Option<u32>; 3],
            Vec<[Option<u32>; 3]>,
        );
        let mut new_attrs: Vec<NewFaceAttrs> = Vec::new();
        for nf in &new_faces {
            let sd = decl
                .shadings
                .get(nf.shading as usize)
                .ok_or_else(|| Error::invalid("new face shading"))?;
            let mut face = Face {
                shading: nf.shading,
                pos: [split, curr, nf.third],
                normal: [u32::MAX; 3],
                diffuse: [u32::MAX; 3],
                specular: [u32::MAX; 3],
                tex: Vec::new(),
            };
            if nf.orientation == 2 {
                face.pos = [curr, split, nf.third];
            }
            let mut diffuse = [None; 3];
            let mut specular = [None; 3];
            let mut tex: Vec<[Option<u32>; 3]> = budget.try_vec(sd.layers.len(), 32)?;
            tex.resize(sd.layers.len(), [None; 3]);
            if sd.attrs & 1 != 0 {
                read_new_face_attr(
                    &mut dec,
                    Attr::Diffuse,
                    split,
                    nf.third,
                    mesh,
                    &mut face,
                    &mut diffuse,
                    &mut last_diffuse,
                )?;
            }
            if sd.attrs & 2 != 0 {
                read_new_face_attr(
                    &mut dec,
                    Attr::Specular,
                    split,
                    nf.third,
                    mesh,
                    &mut face,
                    &mut specular,
                    &mut last_specular,
                )?;
            }
            for (layer, slot) in tex.iter_mut().enumerate() {
                read_new_face_attr(
                    &mut dec,
                    Attr::Tex(layer),
                    split,
                    nf.third,
                    mesh,
                    &mut face,
                    slot,
                    &mut last_tex[layer],
                )?;
            }
            new_attrs.push((face, diffuse, specular, tex));
        }

        // New position (index == curr).
        let signs = dec.read_compressed_u8(dyn_ctx(0x14))?;
        let dx = dec.read_compressed_u32(dyn_ctx(0x15))?;
        let dy = dec.read_compressed_u32(dyn_ctx(0x16))?;
        let dz = dec.read_compressed_u32(dyn_ctx(0x17))?;
        let pred = mesh
            .positions
            .get(split as usize)
            .copied()
            .unwrap_or(Vec3::ZERO);
        let q = f64::from(decl.pos_iq);
        let p = Vec3::new(
            pred.x + if (signs & 1) == 0 { 1.0 } else { -1.0 } * f64::from(dx) * q,
            pred.y + if (signs & 2) == 0 { 1.0 } else { -1.0 } * f64::from(dy) * q,
            pred.z + if (signs & 4) == 0 { 1.0 } else { -1.0 } * f64::from(dz) * q,
        );
        if !p.is_finite() || p.x.abs() > 1e9 || p.y.abs() > 1e9 || p.z.abs() > 1e9 {
            return Err(Error::invalid("new position out of range"));
        }
        budget.charge_bytes(std::mem::size_of::<Vec3>() as u64)?;
        mesh.positions.push(p);
        if mesh.positions.len() != curr as usize + 1 {
            return Err(Error::invalid(
                "resolution does not match the position count",
            ));
        }
        mesh.pos_faces.resize(mesh.positions.len(), Vec::new());

        // Commit the moved faces' position change in one linear pass (rather
        // than per-face retain, which is O(old_faces^2)) while preserving the
        // relative order of remaining entries in pos_faces[split].
        let mut moved_faces: FxHashSet<u32> = FxHashSet::default();
        for (&f, &moved) in old_faces.iter().zip(moves.iter()) {
            budget.tick_op()?;
            if moved {
                moved_faces.insert(f);
                mesh.pos_faces[curr as usize].push(f);
            }
        }
        if !moved_faces.is_empty() {
            mesh.pos_faces[split as usize].retain(|f| !moved_faces.contains(f));
        }
        for (face, diffuse, specular, tex) in new_attrs {
            budget.tick_op()?;
            let index = mesh.faces.len() as u32;
            let mut face = face;
            face.diffuse = diffuse.map(|v| v.unwrap_or(u32::MAX));
            face.specular = specular.map(|v| v.unwrap_or(u32::MAX));
            face.tex = tex
                .into_iter()
                .map(|t| t.map(|v| v.unwrap_or(u32::MAX)))
                .collect();
            let [p0, p1, p2] = face.pos;
            mesh.faces.push(face);
            // index is a brand-new face id, so deduplicating only the three
            // corners updates pos_faces in O(1) without scanning the list.
            if let Some(list) = mesh.pos_faces.get_mut(p0 as usize) {
                list.push(index);
            }
            if p1 != p0
                && let Some(list) = mesh.pos_faces.get_mut(p1 as usize)
            {
                list.push(index);
            }
            if p2 != p0
                && p2 != p1
                && let Some(list) = mesh.pos_faces.get_mut(p2 as usize)
            {
                list.push(index);
            }
        }

        // New normals, if the mesh carries them. The prediction merges face
        // normals; n == 1 (the common export) is the average.
        if !decl.exclude_normals {
            // The reference decoder's set J: every position used by a face that
            // now uses the new position (set I). With no faces at this update the
            // set is empty, so no New Normal Info is present at all (this is the
            // first update of a min-resolution-0 mesh).
            let mut neighbourhood: Vec<u32> = Vec::new();
            for &f in &mesh.pos_faces[curr as usize] {
                if let Some(face) = mesh.faces.get(f as usize) {
                    for &p in &face.pos {
                        neighbourhood.push(p);
                    }
                }
            }
            let neighbourhood = unique_desc(neighbourhood);
            for p in neighbourhood {
                let count = dec.read_compressed_u32(dyn_ctx(0x28))? as usize;
                if count > limits.max_vertices as usize {
                    return Err(Error::limit("new normal count"));
                }
                let predicted = predicted_normals(mesh, p, count, budget)?;
                let base = mesh.normals.len();
                budget.charge_bytes(
                    (predicted.len() as u64).saturating_mul(std::mem::size_of::<Vec3>() as u64),
                )?;
                for &pred in &predicted {
                    let signs = dec.read_compressed_u8(dyn_ctx(0x29))?;
                    let dx = dec.read_compressed_u32(dyn_ctx(0x2A))?;
                    let dy = dec.read_compressed_u32(dyn_ctx(0x2B))?;
                    let dz = dec.read_compressed_u32(dyn_ctx(0x2C))?;
                    let q = f64::from(decl.norm_iq);
                    // Normal signs: bit 0 is the quaternion W sign, 0x02/0x04/
                    // 0x08 are X/Y/Z (X, Y, Z in the reference decoder).
                    let vx = if signs & 0x02 == 0 { 1.0 } else { -1.0 } * f64::from(dx) * q;
                    let vy = if signs & 0x04 == 0 { 1.0 } else { -1.0 } * f64::from(dy) * q;
                    let vz = if signs & 0x08 == 0 { 1.0 } else { -1.0 } * f64::from(dz) * q;
                    let magnitude = (vx * vx + vy * vy + vz * vz).min(1.0);
                    let w = if signs & 0x01 != 0 {
                        -(1.0 - magnitude).sqrt()
                    } else {
                        (1.0 - magnitude).sqrt()
                    };
                    let qp = Quat {
                        w: 0.0,
                        x: pred.x,
                        y: pred.y,
                        z: pred.z,
                    };
                    let qd = Quat {
                        w,
                        x: vx,
                        y: vy,
                        z: vz,
                    };
                    let qr = qp.mul(qd);
                    let n = Vec3::new(qr.x, qr.y, qr.z).normalize_or(Vec3::Y);
                    if !n.is_finite() {
                        return Err(Error::invalid("non-finite normal"));
                    }
                    mesh.normals.push(n);
                }
                let faces = faces_using(mesh, p);
                for f in faces {
                    let idx = dec.read_compressed_u32(dyn_ctx(0x2D))? as usize;
                    if idx >= count {
                        return Err(Error::invalid("normal index outside the update"));
                    }
                    if let Some(face) = mesh.faces.get_mut(f as usize) {
                        for corner in 0..3 {
                            if face.pos[corner] == p {
                                face.normal[corner] = (base + idx) as u32;
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// The reference decoder's predicted normal array for one position:
/// start from face normals, pick the ones farthest apart until `count` are
/// present, then merge every face normal into its closest prediction.
///
/// `count` is the stream's count, which may exceed the incident-face count (the
/// reference decoder then repeats normals); it is not capped here, because the
/// symbols that follow are read per predicted normal. The work it buys is
/// charged to the budget instead.
fn predicted_normals(
    mesh: &DecodedMesh,
    p: u32,
    count: usize,
    budget: &mut Budget<'_>,
) -> Result<Vec<Vec3>> {
    if count == 0 {
        return Ok(Vec::new());
    }
    let cap = budget.limits().max_vertices;
    let mut face_normals = Vec::new();
    for &f in mesh.pos_faces.get(p as usize).into_iter().flatten() {
        let Some(face) = mesh.faces.get(f as usize) else {
            continue;
        };
        let pos = |i: usize| {
            mesh.positions
                .get(face.pos[i] as usize)
                .copied()
                .unwrap_or(Vec3::ZERO)
        };
        if let Some(n) = crate::scene::triangle_normal(pos(0), pos(1), pos(2)) {
            face_normals.push(n);
        }
    }
    if face_normals.is_empty() {
        let mut predicted = budget.try_vec::<Vec3>(count, cap)?;
        predicted.resize(count, Vec3::Y);
        return Ok(predicted);
    }
    let mut predicted = budget.try_vec::<Vec3>(count, cap)?;
    predicted.push(face_normals[0]);
    // Security invariant: every attacker-count-driven loop charges Budget ops
    // (and so cancellation); a declared count never buys unbounded CPU. Charge
    // the selection's real work (incident faces × predictions so far), so a
    // small incident-face count cannot hide the quadratic scan.
    while predicted.len() < count {
        budget.tick_ops(
            (face_normals.len() as u64)
                .saturating_mul(predicted.len() as u64)
                .saturating_add(1),
        )?;
        let mut best = 0usize;
        let mut best_distance = f64::INFINITY;
        for (i, &n) in face_normals.iter().enumerate() {
            let mut closest = -1.0f64;
            for &p in &predicted {
                closest = closest.max(n.dot(p));
            }
            if closest < best_distance {
                best_distance = closest;
                best = i;
            }
        }
        predicted.push(face_normals[best]);
    }
    let mut weights: Vec<u32> = budget.try_vec(count, cap)?;
    weights.resize(count, 0);
    budget.tick_ops(
        (face_normals.len() as u64)
            .saturating_mul(count as u64)
            .saturating_add(1),
    )?;
    for &n in &face_normals {
        let mut best = 0usize;
        let mut best_dot = -2.0f64;
        for (i, &p) in predicted.iter().enumerate() {
            let d = n.dot(p);
            if d > best_dot {
                best_dot = d;
                best = i;
            }
        }
        let w = f64::from(weights[best]);
        predicted[best] = (predicted[best] * w + n) * (1.0 / (w + 1.0));
        weights[best] = weights[best].saturating_add(1);
    }
    budget.tick_ops(count as u64)?;
    for n in &mut predicted {
        *n = n.normalize_or(Vec3::Y);
    }
    Ok(predicted)
}

fn resolve_index(
    dec: &mut ArithmeticDecoder<'_>,
    ty: u8,
    attr: Attr,
    split: u32,
    mesh: &DecodedMesh,
    new_start: usize,
) -> Result<u32> {
    let (local_ctx, global_ctx, new_ctx) = match attr {
        Attr::Diffuse => (0x6B, 0x6C, 0x6A),
        Attr::Specular => (0x70, 0x71, 0x6F),
        Attr::Tex(_) => (0x75, 0x76, 0x74),
    };
    let idx = match ty {
        1 => new_start as u32 + dec.read_compressed_u32(dyn_ctx(new_ctx))?,
        2 => {
            let i = dec.read_compressed_u32(dyn_ctx(local_ctx))? as usize;
            let list = local_attr(mesh, split, attr);
            *list
                .get(i)
                .ok_or_else(|| Error::invalid("local attribute index"))?
        }
        3 => dec.read_compressed_u32(dyn_ctx(global_ctx))?,
        _ => return Err(Error::invalid("attribute index type")),
    };
    let cap = match attr {
        Attr::Diffuse => mesh.diffuse.len(),
        Attr::Specular => mesh.specular.len(),
        Attr::Tex(_) => mesh.texcoords.len(),
    };
    if idx as usize >= cap {
        return Err(Error::invalid("attribute index outside the pool"));
    }
    Ok(idx)
}

#[allow(clippy::too_many_arguments)]
fn read_new_face_attr(
    dec: &mut ArithmeticDecoder<'_>,
    attr: Attr,
    split: u32,
    third: u32,
    mesh: &DecodedMesh,
    face: &mut Face,
    out: &mut [Option<u32>; 3],
    last: &mut [u32; 3],
) -> Result<()> {
    // Vertex colour: DupType 56, SplitType 55, local/global 119/120.
    // Texture: DupType 39, SplitType 29, local/global 121/122.
    let (dup_ctx, type_ctx, local_ctx, global_ctx) = match attr {
        Attr::Diffuse | Attr::Specular => (0x38, 0x37, 0x77, 0x78),
        Attr::Tex(_) => (0x27, 0x1D, 0x79, 0x7A),
    };
    let dup = dec.read_compressed_u8(dyn_ctx(dup_ctx))?;
    for role in 0..3 {
        let corner = match (face.pos, role) {
            (p, 0) if p[0] == split => 0,
            (p, 0) if p[1] == split => 1,
            (p, 1) if p[0] != split && p[0] != third => 0,
            (p, 1) if p[1] != split && p[1] != third => 1,
            (_, 2) => 2,
            _ => role,
        };
        let idx = if dup & (1 << role) != 0 {
            last[role]
        } else {
            let ty = dec.read_compressed_u8(dyn_ctx(type_ctx))?;
            let idx = match ty {
                2 => {
                    let i = dec.read_compressed_u32(dyn_ctx(local_ctx))? as usize;
                    let position = if role == 2 { third } else { split };
                    let list = local_attr(mesh, position, attr);
                    *list
                        .get(i)
                        .ok_or_else(|| Error::invalid("local new-face attribute"))?
                }
                3 => dec.read_compressed_u32(dyn_ctx(global_ctx))?,
                _ => return Err(Error::invalid("new-face attribute index type")),
            };
            let cap = match attr {
                Attr::Diffuse => mesh.diffuse.len(),
                Attr::Specular => mesh.specular.len(),
                Attr::Tex(_) => mesh.texcoords.len(),
            };
            if idx as usize >= cap {
                return Err(Error::invalid("new-face attribute outside the pool"));
            }
            last[role] = idx;
            idx
        };
        out[role] = Some(idx);
        match attr {
            Attr::Diffuse => face.diffuse[corner] = idx,
            Attr::Specular => face.specular[corner] = idx,
            Attr::Tex(layer) => {
                if let Some(t) = face.tex.get_mut(layer) {
                    t[corner] = idx;
                }
            }
        }
    }
    Ok(())
}

/// Decode a Line Set continuation (`0xFFFFFF3F`).
pub fn decode_lines(
    decl: &GeneratorDecl,
    block: Block<'_>,
    no_compression: bool,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<DecodedMesh> {
    let mut dec = ArithmeticDecoder::new(block.data, no_compression, limits);
    let name = dec.read_string()?;
    let _chain = dec.read_u32()?;
    if name != decl.name {
        return Err(Error::invalid("line set name mismatch"));
    }
    let start = dec.read_u32()?;
    let end = dec.read_u32()?;
    let mut out = DecodedMesh {
        shadings: decl.shadings.clone(),
        ..DecodedMesh::default()
    };
    if start != 0 || end < start || end > decl.max_res {
        return Err(Error::invalid("line set resolution"));
    }
    for curr in start..end {
        budget.tick_op()?;
        let split = if curr == 0 {
            dec.read_compressed_u32(static_ctx(1))?
        } else {
            let v = dec.read_compressed_u32(static_ctx(curr))?;
            if v >= curr {
                return Err(Error::invalid("line split position"));
            }
            v
        };
        read_new_position(&mut dec, &mut out, split, curr, decl.pos_iq, budget)?;
        let normals = read_new_normals(&mut dec, &mut out, decl.norm_iq, limits, budget)?;
        let _ = normals;
        let count = dec.read_compressed_u32(dyn_ctx(0x20))? as usize;
        if count > limits.max_triangles as usize {
            return Err(Error::limit("line count"));
        }
        if out.lines.len().saturating_add(count) as u64 > u64::from(decl.max_faces) {
            return Err(Error::limit("line set count"));
        }
        for _ in 0..count {
            let shading = dec.read_compressed_u32(dyn_ctx(1))?;
            let sd = decl
                .shadings
                .get(shading as usize)
                .ok_or_else(|| Error::invalid("line shading"))?;
            let first = dec.read_compressed_u32(static_ctx(curr))?;
            if first >= curr {
                return Err(Error::invalid("line first position"));
            }
            let n0 = dec.read_compressed_u32(dyn_ctx(0x2D))?;
            let n1 = dec.read_compressed_u32(dyn_ctx(0x2D))?;
            let mut line = LinePrim {
                shading,
                pos: [first, curr],
                normal: [n0, n1],
                diffuse: [u32::MAX; 2],
                specular: [u32::MAX; 2],
                tex: budget.try_vec(sd.layers.len(), 32)?,
            };
            line.tex.resize(sd.layers.len(), [u32::MAX; 2]);
            budget.charge_bytes(std::mem::size_of::<LinePrim>() as u64)?;
            out.lines.push(line);
        }
    }
    Ok(out)
}

/// Decode a Point Set continuation (`0xFFFFFF3E`).
pub fn decode_points(
    decl: &GeneratorDecl,
    block: Block<'_>,
    no_compression: bool,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<DecodedMesh> {
    let mut dec = ArithmeticDecoder::new(block.data, no_compression, limits);
    let name = dec.read_string()?;
    let _chain = dec.read_u32()?;
    if name != decl.name {
        return Err(Error::invalid("point set name mismatch"));
    }
    let start = dec.read_u32()?;
    let end = dec.read_u32()?;
    let mut out = DecodedMesh {
        shadings: decl.shadings.clone(),
        ..DecodedMesh::default()
    };
    if start != 0 || end < start || end > decl.max_res {
        return Err(Error::invalid("point set resolution"));
    }
    for curr in start..end {
        budget.tick_op()?;
        let split = if curr == 0 {
            dec.read_compressed_u32(static_ctx(1))?
        } else {
            let v = dec.read_compressed_u32(static_ctx(curr))?;
            if v >= curr {
                return Err(Error::invalid("point split position"));
            }
            v
        };
        read_new_position(&mut dec, &mut out, split, curr, decl.pos_iq, budget)?;
        let _ = read_new_normals(&mut dec, &mut out, decl.norm_iq, limits, budget)?;
        let count = dec.read_compressed_u32(dyn_ctx(0x20))? as usize;
        if count > limits.max_triangles as usize {
            return Err(Error::limit("point count"));
        }
        if out.points.len().saturating_add(count) as u64 > u64::from(decl.max_faces) {
            return Err(Error::limit("point set count"));
        }
        for _ in 0..count {
            let shading = dec.read_compressed_u32(dyn_ctx(1))?;
            let sd = decl
                .shadings
                .get(shading as usize)
                .ok_or_else(|| Error::invalid("point shading"))?;
            let normal = dec.read_compressed_u32(dyn_ctx(0x2D))?;
            let mut point = PointPrim {
                shading,
                pos: curr,
                normal,
                diffuse: u32::MAX,
                specular: u32::MAX,
                tex: budget.try_vec(sd.layers.len(), 32)?,
            };
            point.tex.resize(sd.layers.len(), u32::MAX);
            budget.charge_bytes(std::mem::size_of::<PointPrim>() as u64)?;
            out.points.push(point);
        }
    }
    Ok(out)
}

fn read_new_position(
    dec: &mut ArithmeticDecoder<'_>,
    mesh: &mut DecodedMesh,
    split: u32,
    curr: u32,
    iq: f32,
    budget: &mut Budget<'_>,
) -> Result<()> {
    let signs = dec.read_compressed_u8(dyn_ctx(0x14))?;
    let dx = dec.read_compressed_u32(dyn_ctx(0x15))?;
    let dy = dec.read_compressed_u32(dyn_ctx(0x16))?;
    let dz = dec.read_compressed_u32(dyn_ctx(0x17))?;
    let pred = mesh
        .positions
        .get(split as usize)
        .copied()
        .unwrap_or(Vec3::ZERO);
    let q = f64::from(iq);
    let p = Vec3::new(
        pred.x + if (signs & 1) == 0 { 1.0 } else { -1.0 } * f64::from(dx) * q,
        pred.y + if (signs & 2) == 0 { 1.0 } else { -1.0 } * f64::from(dy) * q,
        pred.z + if (signs & 4) == 0 { 1.0 } else { -1.0 } * f64::from(dz) * q,
    );
    if !p.is_finite() || p.x.abs() > 1e9 || p.y.abs() > 1e9 || p.z.abs() > 1e9 {
        return Err(Error::invalid("new position out of range"));
    }
    if mesh.positions.len() != curr as usize {
        return Err(Error::invalid("position resolution"));
    }
    budget.charge_bytes(std::mem::size_of::<Vec3>() as u64)?;
    mesh.positions.push(p);
    Ok(())
}

fn read_new_normals(
    dec: &mut ArithmeticDecoder<'_>,
    mesh: &mut DecodedMesh,
    iq: f32,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<usize> {
    let count = dec.read_compressed_u32(dyn_ctx(0x28))? as usize;
    if count > limits.max_vertices as usize {
        return Err(Error::limit("normal count"));
    }
    budget.charge_bytes((count as u64).saturating_mul(std::mem::size_of::<Vec3>() as u64))?;
    let base = mesh.normals.len();
    for _ in 0..count {
        let sign = dec.read_compressed_u8(dyn_ctx(0x29))?;
        let dx = dec.read_compressed_u32(dyn_ctx(0x2A))?;
        let dy = dec.read_compressed_u32(dyn_ctx(0x2B))?;
        let dz = dec.read_compressed_u32(dyn_ctx(0x2C))?;
        let q = f64::from(iq);
        let n = Vec3::new(
            if (sign & 1) == 0 { 1.0 } else { -1.0 } * f64::from(dx) * q,
            if (sign & 2) == 0 { 1.0 } else { -1.0 } * f64::from(dy) * q,
            if (sign & 4) == 0 { 1.0 } else { -1.0 } * f64::from(dz) * q,
        );
        if !n.is_finite() {
            return Err(Error::invalid("non-finite normal"));
        }
        mesh.normals.push(n);
    }
    Ok(mesh.normals.len() - base)
}
