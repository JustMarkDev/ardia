//! The Tessellation section: PRC_TYPE_TESS_3D (172), TESS_Face (174),
//! TESS_3D_Wire (175) and TESS_3D_Compressed (173).
//!
//! All index arrays point at flat component offsets: positions and normals by
//! three, texture coordinates by two. A face's triangulated data holds counts
//! and group headers only; the tokens themselves live in the tessellation's
//! shared index array.

use super::bitstream::{PrcBitReader, Strategy};
use super::globals::{State, read_base, skip_user_data};
use crate::budget::{Budget, Limits};
use crate::error::{Error, Result};

/// One triangle or line corner.
#[derive(Clone, Copy, Debug, Default)]
pub struct Corner {
    /// Index into the mesh's positions.
    pub pos: u32,
    /// Index into the mesh's normals.
    pub normal: Option<u32>,
    /// Index into the mesh's texture coordinates.
    pub uv: Option<u32>,
    /// Per-corner straight sRGB RGBA.
    pub color: [u8; 4],
}

/// A decoded tessellation.
#[derive(Default)]
pub struct Mesh {
    /// Positions in object space.
    pub positions: Vec<[f64; 3]>,
    /// Stored normals, if the mesh has them.
    pub normals: Vec<[f64; 3]>,
    /// Texture coordinates.
    pub uvs: Vec<[f32; 2]>,
    /// Triangle corners.
    pub tris: Vec<[Corner; 3]>,
    /// Style wire index override per triangle.
    pub tri_style: Vec<Option<u32>>,
    /// Line corners, two per segment.
    pub lines: Vec<[Corner; 2]>,
}

/// One entry of the Tessellation section.
pub enum Tess {
    /// A triangle or line mesh.
    Mesh(Mesh),
    /// A tessellation this build parses but does not draw (markup).
    Empty,
}

const TRI: u32 = 0x0002;
const FAN: u32 = 0x0004;
const STRIP: u32 = 0x0008;
const TRI_ONE: u32 = 0x0020;
const FAN_ONE: u32 = 0x0040;
const STRIP_ONE: u32 = 0x0080;
const TRI_TEX: u32 = 0x0200;
const FAN_TEX: u32 = 0x0400;
const STRIP_TEX: u32 = 0x0800;
const TRI_ONE_TEX: u32 = 0x2000;
const FAN_ONE_TEX: u32 = 0x4000;
const STRIP_ONE_TEX: u32 = 0x8000;
const NORMAL_SINGLE: u32 = 0x4000_0000;
const POLYFACE: u32 = 0x0001 | 0x0010 | 0x0100 | 0x1000;

struct Face {
    line_attrs: Vec<u32>,
    used: u32,
    data: Vec<u32>,
    tex_k: u32,
    colors: Vec<[u8; 4]>,
}

/// Parse the Tessellation section.
pub fn parse(
    bytes: &[u8],
    authoring: u32,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<Vec<Tess>> {
    let mut reader = PrcBitReader::new(
        bytes,
        limits.max_indices.min(usize::MAX as u64) as usize,
        limits.max_string,
    );
    let tag = reader.read_u32()?;
    if tag != 305 {
        return Err(Error::invalid("PRC tessellation tag"));
    }
    let mut state = State::default();
    let _name = read_base(&mut reader, &mut state, false, limits)?;
    let count = count(&mut reader, limits)?;
    let mut out = Vec::new();
    out.try_reserve_exact(count)
        .map_err(|_| Error::limit("PRC tessellation allocation"))?;
    for _ in 0..count {
        budget.tick_op()?;
        let tag = reader.read_u32()?;
        out.push(match tag {
            172 => Tess::Mesh(parse_mesh(&mut reader, authoring, limits, budget)?),
            173 => Tess::Mesh(parse_compressed(&mut reader, authoring, limits, budget)?),
            175 => Tess::Mesh(parse_wire(&mut reader, limits, budget)?),
            176 => Tess::Empty,
            _ => return Err(Error::unsupported("PRC tessellation type")),
        });
    }
    skip_user_data(&mut reader)?;
    Ok(out)
}

fn parse_mesh(
    reader: &mut PrcBitReader<'_>,
    authoring: u32,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<Mesh> {
    let _calculated = reader.read_bool()?;
    let coordinate_count = count(reader, limits)?;
    if coordinate_count % 3 != 0 || (coordinate_count / 3) as u64 > limits.max_vertices {
        return Err(Error::limit("PRC coordinates"));
    }
    let mut positions = Vec::new();
    positions
        .try_reserve_exact(coordinate_count / 3)
        .map_err(|_| Error::limit("PRC position allocation"))?;
    for _ in 0..coordinate_count / 3 {
        budget.tick_op()?;
        let p = reader.read_vec3()?;
        if !p.iter().all(|v| v.is_finite()) {
            return Err(Error::invalid("non-finite PRC coordinate"));
        }
        positions.push(p);
    }
    let _has_faces = reader.read_bool()?;
    if authoring >= 7039 {
        let _has_loops = reader.read_bool()?;
    }
    let mut must_recalculate = false;
    if authoring >= 7047 {
        must_recalculate = reader.read_bool()?;
        if must_recalculate {
            let _flags = reader.read_u8()?;
            let _crease = reader.read_double()?;
        }
    }
    let normal_count = count(reader, limits)?;
    if normal_count % 3 != 0 || (normal_count / 3) as u64 > limits.max_vertices {
        return Err(Error::limit("PRC normals"));
    }
    let mut normals = Vec::new();
    normals
        .try_reserve_exact(normal_count / 3)
        .map_err(|_| Error::limit("PRC normal allocation"))?;
    for _ in 0..normal_count / 3 {
        budget.tick_op()?;
        let n = reader.read_vec3()?;
        if !n.iter().all(|v| v.is_finite()) {
            return Err(Error::invalid("non-finite PRC normal"));
        }
        normals.push(n);
    }
    let wire_count = count(reader, limits)?;
    for _ in 0..wire_count {
        let _ = reader.read_u32()?;
    }
    let tri_count = count(reader, limits)?;
    let mut indices = Vec::new();
    indices
        .try_reserve_exact(tri_count)
        .map_err(|_| Error::limit("PRC index allocation"))?;
    for _ in 0..tri_count {
        indices.push(reader.read_u32()?);
    }
    let face_count = count(reader, limits)?;
    let mut faces = Vec::new();
    faces
        .try_reserve_exact(face_count)
        .map_err(|_| Error::limit("PRC face allocation"))?;
    for _ in 0..face_count {
        budget.tick_op()?;
        faces.push(parse_face(reader, limits, budget)?);
    }
    let uv_count = count(reader, limits)?;
    if uv_count % 2 != 0 || (uv_count / 2) as u64 > limits.max_indices {
        return Err(Error::limit("PRC texture coordinates"));
    }
    let mut uvs = Vec::new();
    uvs.try_reserve_exact(uv_count / 2)
        .map_err(|_| Error::limit("PRC texture allocation"))?;
    for _ in 0..uv_count / 2 {
        let u = reader.read_double()?;
        let v = reader.read_double()?;
        if !u.is_finite() || !v.is_finite() {
            return Err(Error::invalid("non-finite PRC texture coordinate"));
        }
        uvs.push([u as f32, v as f32]);
    }

    let mut mesh = Mesh {
        positions,
        normals,
        uvs,
        tris: Vec::new(),
        tri_style: Vec::new(),
        lines: Vec::new(),
    };
    let normals_present = !mesh.normals.is_empty() && !must_recalculate;
    let mut cursor = 0usize;
    let mut color_cursor = 0usize;
    for face in &faces {
        if face.used & POLYFACE != 0 {
            return Err(Error::unsupported("PRC polyface tessellation"));
        }
        if face.used & !(0xFFFF | NORMAL_SINGLE) != 0 {
            return Err(Error::invalid("PRC face flags"));
        }
        decode_face(
            face,
            &mut indices,
            &mut cursor,
            &mut color_cursor,
            normals_present,
            &mut mesh,
            limits,
        )?;
    }
    if cursor > indices.len() {
        return Err(Error::invalid("PRC face consumes past the index array"));
    }
    Ok(mesh)
}

fn parse_face(
    reader: &mut PrcBitReader<'_>,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<Face> {
    let tag = reader.read_u32()?;
    if tag != 174 {
        return Err(Error::invalid("PRC face tag"));
    }
    let attr_count = count(reader, limits)?;
    let mut line_attrs = Vec::new();
    line_attrs
        .try_reserve_exact(attr_count)
        .map_err(|_| Error::limit("PRC line attribute allocation"))?;
    for _ in 0..attr_count {
        line_attrs.push(reader.read_u32()?);
    }
    let _start_wire = reader.read_u32()?;
    let wire_sizes = count(reader, limits)?;
    for _ in 0..wire_sizes {
        let _ = reader.read_u32()?;
    }
    let used = reader.read_u32()?;
    let _start_tri = reader.read_u32()?;
    let data_count = count(reader, limits)?;
    let mut data = Vec::new();
    data.try_reserve_exact(data_count)
        .map_err(|_| Error::limit("PRC face data allocation"))?;
    for _ in 0..data_count {
        data.push(reader.read_u32()?);
    }
    let tex_k = reader.read_u32()?;
    let has_colors = reader.read_bool()?;
    let colors = if has_colors {
        let corners = face_corners(used, &data, limits, budget)?;
        read_colors(reader, corners, false, budget)?
    } else {
        Vec::new()
    };
    if !line_attrs.is_empty() {
        let _behavior = reader.read_u32()?;
    }
    budget.tick_op()?;
    Ok(Face {
        line_attrs,
        used,
        data,
        tex_k,
        colors,
    })
}

fn read_colors(
    reader: &mut PrcBitReader<'_>,
    count: usize,
    segment: bool,
    budget: &mut Budget<'_>,
) -> Result<Vec<[u8; 4]>> {
    let rgba = reader.read_bool()?;
    if segment {
        let _segment = reader.read_bool()?;
    }
    let optimized = reader.read_bool()?;
    if optimized {
        return Err(Error::unsupported("PRC optimized vertex colours"));
    }
    // Security invariant (T04-004): charge face colour bytes to the monotonic
    // scene Budget before reserving, and tick ops/cancel per colour entry.
    let mut out: Vec<[u8; 4]> = budget.try_vec(count, budget.limits().max_indices)?;
    let mut current = [255u8; 4];
    for i in 0..count {
        budget.tick_op()?;
        if i == 0 || !reader.read_bool()? {
            current[0] = reader.read_u8()?;
            current[1] = reader.read_u8()?;
            current[2] = reader.read_u8()?;
            current[3] = if rgba { reader.read_u8()? } else { 255 };
        }
        out.push(current);
    }
    Ok(out)
}

fn face_corners(
    used: u32,
    data: &[u32],
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<usize> {
    // Security invariant (T04-004): cap both each group/fan/strip count and
    // the cumulative summed corner count at limits.max_indices with checked
    // arithmetic before read_colors reserves memory.
    let mut cursor = 0usize;
    let mut corners = 0u64;
    let groups = [
        (TRI, false),
        (FAN, false),
        (STRIP, false),
        (TRI_ONE, false),
        (FAN_ONE, false),
        (STRIP_ONE, false),
        (TRI_TEX, false),
        (FAN_TEX, false),
        (STRIP_TEX, false),
        (TRI_ONE_TEX, false),
        (FAN_ONE_TEX, false),
        (STRIP_ONE_TEX, false),
    ];
    for (bit, _) in groups {
        if used & bit == 0 {
            continue;
        }
        let count = *data
            .get(cursor)
            .ok_or_else(|| Error::invalid("PRC face data ended"))? as usize;
        cursor += 1;
        if count as u64 > limits.max_indices {
            return Err(Error::limit("PRC face group count"));
        }
        match bit {
            TRI | TRI_ONE | TRI_TEX | TRI_ONE_TEX => {
                let added = (count as u64)
                    .checked_mul(3)
                    .ok_or_else(|| Error::limit("PRC face corner count"))?;
                corners = corners
                    .checked_add(added)
                    .ok_or_else(|| Error::limit("PRC face corner count"))?;
                if corners > limits.max_indices {
                    return Err(Error::limit("PRC face corner count"));
                }
            }
            _ => {
                for _ in 0..count {
                    budget.tick_op()?;
                    let n = u64::from(
                        *data
                            .get(cursor)
                            .ok_or_else(|| Error::invalid("PRC face data ended"))?,
                    );
                    cursor += 1;
                    if n > limits.max_indices {
                        return Err(Error::limit("PRC face group count"));
                    }
                    corners = corners
                        .checked_add(n)
                        .ok_or_else(|| Error::limit("PRC face corner count"))?;
                    if corners > limits.max_indices {
                        return Err(Error::limit("PRC face corner count"));
                    }
                }
            }
        }
    }
    usize::try_from(corners).map_err(|_| Error::limit("PRC face corner count"))
}

fn decode_face(
    face: &Face,
    indices: &mut [u32],
    cursor: &mut usize,
    color_cursor: &mut usize,
    normals_present: bool,
    mesh: &mut Mesh,
    limits: &Limits,
) -> Result<()> {
    let style = face.line_attrs.first().and_then(|wire| wire.checked_sub(1));
    let h = normals_present;
    let single = face.used & NORMAL_SINGLE != 0;
    let mut data = 0usize;

    for (bit, textured) in [
        (TRI, false),
        (FAN, false),
        (STRIP, false),
        (TRI_ONE, false),
        (FAN_ONE, false),
        (STRIP_ONE, false),
        (TRI_TEX, true),
        (FAN_TEX, true),
        (STRIP_TEX, true),
        (TRI_ONE_TEX, true),
        (FAN_ONE_TEX, true),
        (STRIP_ONE_TEX, true),
    ] {
        if face.used & bit == 0 {
            continue;
        }
        let k = if textured { face.tex_k.max(1) } else { 0 };
        let count = *face
            .data
            .get(data)
            .ok_or_else(|| Error::invalid("PRC face data ended"))? as usize;
        data += 1;
        if count as u64 > limits.max_indices {
            return Err(Error::limit("PRC face group count"));
        }
        match bit {
            TRI | TRI_TEX => {
                for _ in 0..count {
                    let mut corners = [Corner::default(); 3];
                    for corner in &mut corners {
                        let normal = read_normal(indices, cursor, mesh, h)?;
                        *corner =
                            read_corner(face, indices, cursor, mesh, k, normal, color_cursor)?;
                    }
                    push_triangle(mesh, corners, style);
                }
            }
            FAN | FAN_TEX | STRIP | STRIP_TEX => {
                for _ in 0..count {
                    let n = *face
                        .data
                        .get(data)
                        .ok_or_else(|| Error::invalid("PRC face data ended"))?
                        as usize;
                    data += 1;
                    if n < 3 || n as u64 > limits.max_indices {
                        return Err(Error::invalid("PRC fan or strip length"));
                    }
                    let points = read_points(
                        face,
                        indices,
                        cursor,
                        mesh,
                        n,
                        k,
                        color_cursor,
                        h,
                        false,
                        None,
                        limits,
                    )?;
                    emit_strip_or_fan(mesh, &points, style, matches!(bit, FAN | FAN_TEX));
                }
            }
            TRI_ONE | TRI_ONE_TEX => {
                let shared = if h && single {
                    read_normal(indices, cursor, mesh, true)?
                } else {
                    None
                };
                for _ in 0..count {
                    let normal = if h && !single {
                        read_normal(indices, cursor, mesh, true)?
                    } else {
                        shared
                    };
                    let mut corners = [Corner::default(); 3];
                    for corner in &mut corners {
                        *corner =
                            read_corner(face, indices, cursor, mesh, k, normal, color_cursor)?;
                    }
                    push_triangle(mesh, corners, style);
                }
            }
            FAN_ONE | FAN_ONE_TEX | STRIP_ONE | STRIP_ONE_TEX => {
                let shared = if h && single {
                    read_normal(indices, cursor, mesh, true)?
                } else {
                    None
                };
                for _ in 0..count {
                    let n = (*face
                        .data
                        .get(data)
                        .ok_or_else(|| Error::invalid("PRC face data ended"))?
                        & 0x3FFF_FFFF) as usize;
                    data += 1;
                    if n < 3 || n as u64 > limits.max_indices {
                        return Err(Error::invalid("PRC fan or strip length"));
                    }
                    let points = read_points(
                        face,
                        indices,
                        cursor,
                        mesh,
                        n,
                        k,
                        color_cursor,
                        h,
                        !single,
                        shared,
                        limits,
                    )?;
                    emit_strip_or_fan(mesh, &points, style, matches!(bit, FAN_ONE | FAN_ONE_TEX));
                }
            }
            _ => return Err(Error::unsupported("PRC tessellation group")),
        }
    }
    if data != face.data.len() {
        return Err(Error::invalid("PRC face data count"));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn read_points(
    face: &Face,
    indices: &[u32],
    cursor: &mut usize,
    mesh: &Mesh,
    n: usize,
    uv_count: u32,
    color_cursor: &mut usize,
    normals_present: bool,
    normal_per_corner: bool,
    shared: Option<u32>,
    limits: &Limits,
) -> Result<Vec<Corner>> {
    if n as u64 > limits.max_indices {
        return Err(Error::limit("PRC fan allocation"));
    }
    let mut points = Vec::new();
    points
        .try_reserve_exact(n)
        .map_err(|_| Error::limit("PRC fan allocation"))?;
    for _ in 0..n {
        let normal = if normal_per_corner {
            read_normal(indices, cursor, mesh, normals_present)?
        } else {
            shared
        };
        points.push(read_corner(
            face,
            indices,
            cursor,
            mesh,
            uv_count,
            normal,
            color_cursor,
        )?);
    }
    Ok(points)
}

fn read_corner(
    face: &Face,
    indices: &[u32],
    cursor: &mut usize,
    mesh: &Mesh,
    uv_count: u32,
    normal: Option<u32>,
    color_cursor: &mut usize,
) -> Result<Corner> {
    let uv = if uv_count > 0 {
        let value = *indices
            .get(*cursor)
            .ok_or_else(|| Error::invalid("PRC face index ended"))?;
        *cursor += 1;
        if value % 2 != 0 || (value / 2) as usize >= mesh.uvs.len() {
            return Err(Error::invalid("PRC texture index"));
        }
        for _ in 1..uv_count {
            let _extra = *indices
                .get(*cursor)
                .ok_or_else(|| Error::invalid("PRC face index ended"))?;
            *cursor += 1;
        }
        Some(value / 2)
    } else {
        None
    };
    let position = *indices
        .get(*cursor)
        .ok_or_else(|| Error::invalid("PRC face index ended"))?;
    *cursor += 1;
    if position % 3 != 0 || (position / 3) as usize >= mesh.positions.len() {
        return Err(Error::invalid("PRC position index"));
    }
    let color = if face.colors.is_empty() {
        [255u8; 4]
    } else {
        let color = *face
            .colors
            .get(*color_cursor)
            .ok_or_else(|| Error::invalid("PRC face colour ended"))?;
        *color_cursor += 1;
        color
    };
    Ok(Corner {
        pos: position / 3,
        normal,
        uv,
        color,
    })
}

fn emit_strip_or_fan(mesh: &mut Mesh, points: &[Corner], style: Option<u32>, fan: bool) {
    if fan {
        for i in 1..points.len() - 1 {
            push_triangle(mesh, [points[0], points[i], points[i + 1]], style);
        }
    } else {
        for i in 0..points.len() - 2 {
            let corners = if i % 2 == 0 {
                [points[i], points[i + 1], points[i + 2]]
            } else {
                [points[i + 1], points[i], points[i + 2]]
            };
            push_triangle(mesh, corners, style);
        }
    }
}

fn read_normal(
    indices: &[u32],
    cursor: &mut usize,
    mesh: &Mesh,
    present: bool,
) -> Result<Option<u32>> {
    if !present {
        return Ok(None);
    }
    let value = *indices
        .get(*cursor)
        .ok_or_else(|| Error::invalid("PRC face index ended"))?;
    *cursor += 1;
    if value % 3 != 0 || (value / 3) as usize >= mesh.normals.len() {
        return Err(Error::invalid("PRC normal index"));
    }
    Ok(Some(value / 3))
}

fn push_triangle(mesh: &mut Mesh, mut corners: [Corner; 3], style: Option<u32>) {
    let p = |c: &Corner| {
        mesh.positions
            .get(c.pos as usize)
            .copied()
            .unwrap_or([0.0; 3])
    };
    let a = p(&corners[0]);
    let b = p(&corners[1]);
    let c = p(&corners[2]);
    let geometric = cross3(sub3(b, a), sub3(c, a));
    if let Some(index) = corners[0].normal
        && let Some(normal) = mesh.normals.get(index as usize)
        && dot3(geometric, *normal) < 0.0
    {
        corners.swap(1, 2);
    }
    mesh.tris.push(corners);
    mesh.tri_style.push(style);
}

fn parse_wire(
    reader: &mut PrcBitReader<'_>,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<Mesh> {
    let _calculated = reader.read_bool()?;
    let coordinate_count = count(reader, limits)?;
    if coordinate_count % 3 != 0 || (coordinate_count / 3) as u64 > limits.max_vertices {
        return Err(Error::limit("PRC wire coordinates"));
    }
    let mut positions = Vec::new();
    positions
        .try_reserve_exact(coordinate_count / 3)
        .map_err(|_| Error::limit("PRC position allocation"))?;
    for _ in 0..coordinate_count / 3 {
        budget.tick_op()?;
        let p = reader.read_vec3()?;
        if !p.iter().all(|v| v.is_finite()) {
            return Err(Error::invalid("non-finite PRC coordinate"));
        }
        positions.push(p);
    }
    let index_count = count(reader, limits)?;
    let mut wire = Vec::new();
    wire.try_reserve_exact(index_count)
        .map_err(|_| Error::limit("PRC wire allocation"))?;
    for _ in 0..index_count {
        wire.push(reader.read_u32()?);
    }

    let mut polylines: Vec<(Vec<u32>, u32)> = Vec::new();
    if wire.is_empty() {
        let all: Vec<u32> = (0..positions.len() as u32).collect();
        polylines.push((all, 0));
    } else {
        let mut pos = 0usize;
        while pos < wire.len() {
            let header = wire[pos];
            pos += 1;
            let n = (header & 0x0FFF_FFFF) as usize;
            if n == 0 || pos + n > wire.len() {
                return Err(Error::invalid("PRC wire header"));
            }
            let mut line = Vec::new();
            line.try_reserve_exact(n)
                .map_err(|_| Error::limit("PRC wire allocation"))?;
            for _ in 0..n {
                let index = wire[pos];
                pos += 1;
                if index % 3 != 0 || (index / 3) as usize >= positions.len() {
                    return Err(Error::invalid("PRC wire point index"));
                }
                line.push(index / 3);
            }
            polylines.push((line, header));
        }
    }

    let mut point_count = 0usize;
    let mut segment_count = 0usize;
    for (i, (line, header)) in polylines.iter().enumerate() {
        point_count += line.len();
        segment_count += line.len().saturating_sub(1);
        if header & 0x1000_0000 != 0 && line.len() > 2 {
            segment_count += 1;
        }
        if header & 0x2000_0000 != 0 && i > 0 && !line.is_empty() {
            segment_count += 1;
        }
    }

    let has_colors = reader.read_bool()?;
    let (colors, segment_colors) = if has_colors {
        read_wire_colors(reader, point_count, segment_count)?
    } else {
        (Vec::new(), false)
    };

    let mut mesh = Mesh {
        positions,
        normals: Vec::new(),
        uvs: Vec::new(),
        tris: Vec::new(),
        tri_style: Vec::new(),
        lines: Vec::new(),
    };
    let color_of_point =
        |colors: &[[u8; 4]], index: usize| colors.get(index).copied().unwrap_or([255; 4]);
    let mut point_cursor = 0usize;
    let mut segment_cursor = 0usize;
    let mut previous_last: Option<(u32, usize)> = None;
    for (i, (line, header)) in polylines.iter().enumerate() {
        if header & 0x2000_0000 != 0
            && i > 0
            && let (Some((previous, previous_point)), Some(&first)) = (previous_last, line.first())
        {
            let color = if segment_colors {
                let color = colors.get(segment_cursor).copied().unwrap_or([255; 4]);
                segment_cursor += 1;
                color
            } else {
                color_of_point(&colors, previous_point)
            };
            mesh.lines.push([
                Corner {
                    pos: previous,
                    color,
                    ..Corner::default()
                },
                Corner {
                    pos: first,
                    color,
                    ..Corner::default()
                },
            ]);
        }
        for (local, pair) in line.windows(2).enumerate() {
            let color = if segment_colors {
                let color = colors.get(segment_cursor).copied().unwrap_or([255; 4]);
                segment_cursor += 1;
                color
            } else {
                color_of_point(&colors, point_cursor + local)
            };
            mesh.lines.push([
                Corner {
                    pos: pair[0],
                    color,
                    ..Corner::default()
                },
                Corner {
                    pos: pair[1],
                    color,
                    ..Corner::default()
                },
            ]);
        }
        if header & 0x1000_0000 != 0 && line.len() > 2 {
            let color = if segment_colors {
                let color = colors.get(segment_cursor).copied().unwrap_or([255; 4]);
                segment_cursor += 1;
                color
            } else {
                color_of_point(&colors, point_cursor + line.len() - 1)
            };
            mesh.lines.push([
                Corner {
                    pos: *line.last().unwrap_or(&0),
                    color,
                    ..Corner::default()
                },
                Corner {
                    pos: line[0],
                    color,
                    ..Corner::default()
                },
            ]);
        }
        point_cursor += line.len();
        previous_last = line.last().map(|&point| (point, point_cursor - 1));
    }
    Ok(mesh)
}

fn read_wire_colors(
    reader: &mut PrcBitReader<'_>,
    points: usize,
    segments: usize,
) -> Result<(Vec<[u8; 4]>, bool)> {
    let rgba = reader.read_bool()?;
    let segment = reader.read_bool()?;
    let optimized = reader.read_bool()?;
    if optimized {
        return Err(Error::unsupported("PRC optimized vertex colours"));
    }
    let count = if segment { segments } else { points };
    let mut out = Vec::new();
    out.try_reserve_exact(count)
        .map_err(|_| Error::limit("PRC colour allocation"))?;
    let mut current = [255u8; 4];
    for i in 0..count {
        if i == 0 || !reader.read_bool()? {
            current[0] = reader.read_u8()?;
            current[1] = reader.read_u8()?;
            current[2] = reader.read_u8()?;
            current[3] = if rgba { reader.read_u8()? } else { 255 };
        }
        out.push(current);
    }
    Ok((out, segment))
}

fn parse_compressed(
    reader: &mut PrcBitReader<'_>,
    authoring: u32,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<Mesh> {
    let _calculated = reader.read_bool()?;
    let has_faces = reader.read_bool()?;
    let tolerance = reader.read_double()?;
    if !tolerance.is_finite() || tolerance <= 0.0 {
        return Err(Error::invalid("PRC compressed tolerance"));
    }
    let origin = if authoring >= 7031 {
        [
            reader.read_f32()? as f64,
            reader.read_f32()? as f64,
            reader.read_f32()? as f64,
        ]
    } else {
        [0.0; 3]
    };
    if !origin.iter().all(|v| v.is_finite()) {
        return Err(Error::invalid("non-finite PRC origin"));
    }
    let point_array = reader.read_compressed_int_array()?;
    if point_array.len() as u64 > limits.max_vertices.saturating_mul(3) {
        return Err(Error::limit("PRC compressed points"));
    }
    if point_array.len() % 3 != 0 {
        return Err(Error::invalid("PRC compressed point array"));
    }
    let statuses = reader.read_character_array(2, Strategy::Explicit)?;
    let faces = reader.read_compressed_index_array(Strategy::Explicit)?;
    let triangles = faces.len();
    if statuses.len() != triangles && statuses.len() != triangles.saturating_mul(3) {
        return Err(Error::invalid("PRC compressed edge status count"));
    }
    let reference_size = count(reader, limits)?;
    let is_reference = reader.read_bool_array(reference_size)?;
    let reference = reader.read_compressed_index_array(Strategy::Implicit(reference_size > 3))?;
    if reference.len() != reference_size {
        return Err(Error::invalid("PRC compressed reference count"));
    }
    let must_recalculate = reader.read_bool()?;
    if must_recalculate {
        let _reversed = reader.read_bool_array(triangles)?;
        let _crease = reader.read_double()?;
        let _flags = reader.read_u8()?;
    } else {
        let bits = reader.read_u8()?;
        if bits >= 16 {
            return Err(Error::invalid("PRC normal angle bits"));
        }
        let _normal_bits = reader.read_u32()?;
        reader.skip_bits(u64::from(_normal_bits))?;
        let _angles = reader.read_short_array(bits)?;
        let face_count = faces
            .iter()
            .copied()
            .max()
            .filter(|_| has_faces)
            .map_or(1usize, |f| f as usize + 1);
        let _planar = reader.read_bool_array(face_count)?;
    }
    let is_point_color = reader.read_bool()?;
    let face_count = faces
        .iter()
        .copied()
        .max()
        .filter(|_| has_faces)
        .map_or(1usize, |f| f as usize + 1);
    if face_count as u64 > limits.max_parts as u64 {
        return Err(Error::limit("PRC compressed face count"));
    }
    let color_on_face = if is_point_color {
        Some(reader.read_bool_array(face_count)?)
    } else {
        None
    };
    let colors = if is_point_color {
        reader.read_character_array(8, Strategy::Explicit)?
    } else {
        Vec::new()
    };
    let multiple_attrs = reader.read_bool()?;
    if multiple_attrs {
        let _on_face = reader.read_bool_array(face_count)?;
    }
    let line_attrs = reader.read_short_array(16)?;
    let no_texture = reader.read_bool()?;
    if !no_texture {
        return Err(Error::unsupported("PRC compressed texture parameters"));
    }
    let _all_faces_texture = reader.read_bool()?;
    let has_behaviors = reader.read_bool()?;
    if has_behaviors {
        let _behaviors = reader.read_character_array(8, Strategy::Explicit)?;
    }

    if triangles == 0 {
        return Ok(Mesh::default());
    }

    let mut mesh = Mesh::default();
    let mut point_pos: Vec<[f64; 3]> = Vec::new();
    let mut point_cursor = 0usize;
    let mut ref_cursor = 0usize;
    let mut color_cursor = 0usize;
    let color_on_face = color_on_face.unwrap_or_default();
    let mut entering: Option<(usize, usize, usize)> = None;
    let mut stack: Vec<(usize, usize, usize)> = Vec::new();
    let mut t = 0usize;
    while t < triangles {
        let edge = statuses[t] & 0x3;
        let face = faces[t].max(0) as usize;
        let (a, b, c);
        if let Some((x, y, w)) = entering.take() {
            if ref_cursor + 1 > reference_size {
                return Err(Error::invalid("PRC compressed references ended"));
            }
            let is_ref = is_reference[ref_cursor];
            let value = reference[ref_cursor];
            ref_cursor += 1;
            let apex = if is_ref {
                let index = usize::try_from(value)
                    .map_err(|_| Error::invalid("PRC compressed reference"))?;
                *point_pos
                    .get(index)
                    .ok_or_else(|| Error::invalid("PRC compressed reference"))?
            } else {
                let q = next_triple(&point_array, &mut point_cursor)?;
                reconstruct(&point_pos, x, y, w, q, tolerance)?
            };
            if !apex.iter().all(|v| v.is_finite()) {
                return Err(Error::invalid("non-finite PRC apex"));
            }
            if is_ref {
                c = usize::try_from(value)
                    .map_err(|_| Error::invalid("PRC compressed reference"))?;
            } else {
                c = point_pos.len();
                point_pos.push(apex);
            }
            a = x;
            b = y;
        } else {
            if ref_cursor + 3 > reference_size {
                return Err(Error::invalid("PRC compressed references ended"));
            }
            if is_reference[ref_cursor..ref_cursor + 3]
                .iter()
                .any(|&value| value)
            {
                return Err(Error::invalid("PRC compressed seed reference"));
            }
            ref_cursor += 3;
            let q0 = next_triple(&point_array, &mut point_cursor)?;
            let q1 = next_triple(&point_array, &mut point_cursor)?;
            let q2 = next_triple(&point_array, &mut point_cursor)?;
            let p0 = add(origin, scale_i(q0, tolerance));
            let p1 = add(p0, scale_i(q1, tolerance));
            let mid = [
                (p0[0] + p1[0]) * 0.5,
                (p0[1] + p1[1]) * 0.5,
                (p0[2] + p1[2]) * 0.5,
            ];
            let p2 = add(mid, scale_i(q2, tolerance));
            if !p0
                .iter()
                .chain(p1.iter())
                .chain(p2.iter())
                .all(|v| v.is_finite())
            {
                return Err(Error::invalid("non-finite PRC seed"));
            }
            a = point_pos.len();
            point_pos.push(p0);
            b = point_pos.len();
            point_pos.push(p1);
            c = point_pos.len();
            point_pos.push(p2);
        }
        let mut corners = [
            Corner {
                pos: a as u32,
                ..Corner::default()
            },
            Corner {
                pos: b as u32,
                ..Corner::default()
            },
            Corner {
                pos: c as u32,
                ..Corner::default()
            },
        ];
        let colored = color_on_face.get(face).copied().unwrap_or(false);
        if colored {
            for corner in &mut corners {
                if color_cursor + 5 > colors.len() {
                    return Err(Error::invalid("PRC compressed colours ended"));
                }
                let format = colors[color_cursor];
                let r = colors[color_cursor + 1];
                let g = colors[color_cursor + 2];
                let b = colors[color_cursor + 3];
                let alpha = colors[color_cursor + 4];
                color_cursor += 5;
                corner.color = [r, g, b, if format == 0 { 255 } else { alpha }];
            }
        }
        let style = line_style(&line_attrs, t, face, triangles);
        mesh.tris.push(corners);
        mesh.tri_style.push(style);

        let left = (b, c, a);
        let right = (c, a, b);
        if edge & 0x2 != 0 {
            entering = Some(left);
            if edge & 0x1 != 0 {
                stack.push(right);
            }
        } else if edge & 0x1 != 0 {
            stack.push(right);
            entering = stack.pop();
        } else {
            entering = stack.pop();
        }
        t += 1;
    }
    if ref_cursor != reference_size {
        return Err(Error::invalid("PRC compressed reference size"));
    }
    if point_cursor != point_array.len() {
        return Err(Error::invalid("PRC compressed point size"));
    }
    mesh.positions = point_pos;
    let _ = budget;
    Ok(mesh)
}

fn line_style(attrs: &[u16], triangle: usize, face: usize, triangles: usize) -> Option<u32> {
    if attrs.is_empty() {
        return None;
    }
    let wire = if attrs.len() >= triangles {
        attrs.get(triangle).copied().unwrap_or(0)
    } else {
        attrs.get(face).copied().unwrap_or(0)
    };
    u32::from(wire).checked_sub(1)
}

fn next_triple(points: &[i32], cursor: &mut usize) -> Result<[i32; 3]> {
    let a = *points
        .get(*cursor)
        .ok_or_else(|| Error::invalid("PRC compressed point array ended"))?;
    let b = *points
        .get(*cursor + 1)
        .ok_or_else(|| Error::invalid("PRC compressed point array ended"))?;
    let c = *points
        .get(*cursor + 2)
        .ok_or_else(|| Error::invalid("PRC compressed point array ended"))?;
    *cursor += 3;
    Ok([a, b, c])
}

fn reconstruct(
    points: &[[f64; 3]],
    a: usize,
    b: usize,
    w: usize,
    q: [i32; 3],
    tolerance: f64,
) -> Result<[f64; 3]> {
    let (p, qv) = if a < b { (a, b) } else { (b, a) };
    let pa = *points
        .get(p)
        .ok_or_else(|| Error::invalid("PRC compressed edge"))?;
    let pb = *points
        .get(qv)
        .ok_or_else(|| Error::invalid("PRC compressed edge"))?;
    let pw = *points
        .get(w)
        .ok_or_else(|| Error::invalid("PRC compressed neighbour"))?;
    let o = [
        (pa[0] + pb[0]) * 0.5,
        (pa[1] + pb[1]) * 0.5,
        (pa[2] + pb[2]) * 0.5,
    ];
    let x =
        unitize(sub3(pb, pa)).ok_or_else(|| Error::invalid("PRC compressed degenerate edge"))?;
    let ztemp = sub3(pw, o);
    let (y, z) = match unitize(cross3(ztemp, x)) {
        Some(z) => {
            let y = unitize(cross3(z, x)).ok_or_else(|| Error::invalid("PRC compressed basis"))?;
            (y, z)
        }
        None => make_ortho(x),
    };
    if !y.iter().chain(z.iter()).all(|v| v.is_finite()) {
        return Err(Error::invalid("PRC compressed basis"));
    }
    let d = [
        f64::from(q[0]) * tolerance,
        f64::from(q[1]) * tolerance,
        f64::from(q[2]) * tolerance,
    ];
    let mut apex = add(o, scale(x, d[0]));
    apex = sub3(apex, scale(y, d[1]));
    apex = sub3(apex, scale(z, d[2]));
    if !apex.iter().all(|v| v.is_finite()) {
        return Err(Error::invalid("non-finite PRC apex"));
    }
    Ok(apex)
}

fn make_ortho(x: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let axis = if x[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let projection = dot3(axis, x);
    let y = unitize([
        axis[0] - x[0] * projection,
        axis[1] - x[1] * projection,
        axis[2] - x[2] * projection,
    ])
    .unwrap_or([0.0, 1.0, 0.0]);
    let z = unitize(cross3(x, y)).unwrap_or([0.0, 0.0, 1.0]);
    (y, z)
}

fn unitize(v: [f64; 3]) -> Option<[f64; 3]> {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if !length.is_finite() || length < 1e-12 {
        return None;
    }
    Some([v[0] / length, v[1] / length, v[2] / length])
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(v: [f64; 3], s: f64) -> [f64; 3] {
    [v[0] * s, v[1] * s, v[2] * s]
}

fn scale_i(v: [i32; 3], s: f64) -> [f64; 3] {
    [
        f64::from(v[0]) * s,
        f64::from(v[1]) * s,
        f64::from(v[2]) * s,
    ]
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn count(reader: &mut PrcBitReader<'_>, limits: &Limits) -> Result<usize> {
    let n = reader.read_u32()? as usize;
    if n as u64 > limits.max_indices {
        return Err(Error::limit("PRC array count"));
    }
    Ok(n)
}
