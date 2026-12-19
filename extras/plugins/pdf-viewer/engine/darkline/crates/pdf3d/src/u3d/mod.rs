//! U3D decoding: container walk, declarations, geometry, textures, nodes and
//! scene assembly.

pub mod bitstream;
pub mod blocks;
pub mod mesh;
pub mod scene;

use crate::budget::{Budget, Limits};
use crate::camera::{OrthoBinding, Projection};
use crate::error::{Error, Result};
use crate::math::{Aabb, Mat4, Vec3};
use crate::scene::{
    Bounds, EmbeddedView, LightInfo, Material, MeshAssembler, MeshPart, Node, NodeKind, Scene,
    TextureData, Topology, Vertex3D,
};
use blocks::{Block, Cursor, FileHeader};
use mesh::{DecodedMesh, GeneratorDecl, GeneratorKind};
use rustc_hash::FxHashMap;
use scene::{
    NodeTail, RawLight, RawMaterial, RawNode, RawShader, RawShading, RawTexture, RawViewResource,
    ViewProjection, c2w_from_matrix, light_direction, parse_light, parse_material, parse_node,
    parse_shader, parse_shading, parse_texture, parse_view_resource,
};

/// The U3D decoder's only entry point.
///
/// `cancel` is polled every few hundred parser steps; returning true yields
/// [`Error::Cancelled`]. The function never writes to disk, never opens a URL and
/// never spawns a thread.
pub fn decode_u3d(
    bytes: &[u8],
    limits: &Limits,
    cancel: Option<&dyn Fn() -> bool>,
) -> Result<Scene> {
    if bytes.len() > limits.max_input {
        return Err(Error::limit("input size"));
    }
    let mut budget = Budget::new(limits, cancel);
    let header = blocks::parse_file_header(bytes, limits, &mut budget)?;
    let blocks = collect_blocks(bytes, header.block_end, limits, &mut budget)?;

    let mut decls = Declarations::new();
    for block in blocks.iter().copied() {
        budget.check_cancel()?;
        match block.kind {
            blocks::MODIFIER_CHAIN => {
                let chain = blocks::parse_chain(block, limits, &mut budget, 0)?;
                for nested in chain.modifiers {
                    if nested.kind == blocks::MODIFIER_CHAIN {
                        return Err(Error::invalid("nested modifier chain"));
                    }
                    decls.declaration(nested, limits, &mut budget)?;
                }
            }
            blocks::PRIORITY_UPDATE | blocks::NEW_OBJECT_TYPE => {}
            blocks::CLOD_BASE
            | blocks::CLOD_PROGRESSIVE
            | blocks::LINE_CONT
            | blocks::POINT_CONT
            | blocks::TEXTURE_CONT => {}
            _ => decls.declaration(block, limits, &mut budget)?,
        }
    }
    for block in blocks.iter().copied() {
        match block.kind {
            blocks::CLOD_BASE => {
                decls.attach_continuation(block, ContinuationKind::Base, limits, &mut budget)?
            }
            blocks::CLOD_PROGRESSIVE => decls.attach_continuation(
                block,
                ContinuationKind::Progressive,
                limits,
                &mut budget,
            )?,
            blocks::LINE_CONT => {
                decls.attach_continuation(block, ContinuationKind::Line, limits, &mut budget)?
            }
            blocks::POINT_CONT => {
                decls.attach_continuation(block, ContinuationKind::Point, limits, &mut budget)?
            }
            blocks::TEXTURE_CONT => decls.attach_texture(block, limits, &mut budget)?,
            _ => {}
        }
    }

    decls.build(header, limits, &mut budget)
}

fn collect_blocks<'a>(
    bytes: &'a [u8],
    start: usize,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<Vec<Block<'a>>> {
    let mut blocks = Vec::new();
    let mut pos = start;
    while pos + 12 <= bytes.len() {
        if !pos.is_multiple_of(4) {
            return Err(Error::invalid("top-level block alignment"));
        }
        let (block, next) = blocks::parse_block(bytes, pos, bytes.len(), limits, budget)?;
        // Type 0 is the file terminator some writers append. It is not an
        // object: stop cleanly and ignore anything after it.
        if block.kind == 0 {
            return Ok(blocks);
        }
        blocks.push(block);
        if blocks.len() > limits.max_blocks as usize {
            return Err(Error::limit("block count"));
        }
        if next <= pos {
            return Err(Error::invalid("block made no progress"));
        }
        pos = next;
    }
    // Trailing bytes are allowed only if they are zero padding shorter than a
    // block header (some PDF writers append a newline or four zero bytes).
    if bytes[pos..].iter().any(|&b| b != 0) {
        return Err(Error::invalid("trailing bytes after the last block"));
    }
    Ok(blocks)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ContinuationKind {
    Base,
    Progressive,
    Line,
    Point,
}

struct Declarations<'a> {
    nodes: Vec<RawNode>,
    node_index: FxHashMap<String, usize>,
    meshes: Vec<GeneratorDecl>,
    mesh_index: FxHashMap<(String, u32), usize>,
    shadings: Vec<RawShading>,
    shaders: Vec<RawShader>,
    shader_index: FxHashMap<String, usize>,
    materials: Vec<RawMaterial>,
    material_index: FxHashMap<String, usize>,
    textures: Vec<RawTexture>,
    texture_index: FxHashMap<String, usize>,
    lights: Vec<RawLight>,
    light_index: FxHashMap<String, usize>,
    views: Vec<RawViewResource>,
    view_index: FxHashMap<String, usize>,
    base: FxHashMap<(String, u32), Block<'a>>,
    progressive: FxHashMap<(String, u32), Vec<Block<'a>>>,
    line: FxHashMap<(String, u32), Block<'a>>,
    point: FxHashMap<(String, u32), Block<'a>>,
}

impl<'a> Declarations<'a> {
    fn new() -> Self {
        Self {
            nodes: Vec::new(),
            node_index: FxHashMap::default(),
            meshes: Vec::new(),
            mesh_index: FxHashMap::default(),
            shadings: Vec::new(),
            shaders: Vec::new(),
            shader_index: FxHashMap::default(),
            materials: Vec::new(),
            material_index: FxHashMap::default(),
            textures: Vec::new(),
            texture_index: FxHashMap::default(),
            lights: Vec::new(),
            light_index: FxHashMap::default(),
            views: Vec::new(),
            view_index: FxHashMap::default(),
            base: FxHashMap::default(),
            progressive: FxHashMap::default(),
            line: FxHashMap::default(),
            point: FxHashMap::default(),
        }
    }

    fn declaration(
        &mut self,
        block: Block<'a>,
        limits: &Limits,
        budget: &mut Budget<'_>,
    ) -> Result<()> {
        budget.tick_op()?;
        match block.kind {
            blocks::GROUP_NODE | blocks::MODEL_NODE | blocks::LIGHT_NODE | blocks::VIEW_NODE => {
                let node = parse_node(block, block.kind, limits, budget)?;
                if self.node_index.contains_key(&node.name) {
                    return Err(Error::invalid("duplicate node name"));
                }
                let index = self.nodes.len();
                self.nodes.push(node);
                self.node_index
                    .insert(self.nodes[index].name.clone(), index);
            }
            blocks::CLOD_MESH => {
                let decl = mesh::parse_mesh_decl(block, limits, budget)?;
                self.insert_mesh(decl)?;
            }
            blocks::LINE_SET => {
                let decl = mesh::parse_primitive_decl(block, GeneratorKind::Lines, limits, budget)?;
                self.insert_mesh(decl)?;
            }
            blocks::POINT_SET => {
                let decl =
                    mesh::parse_primitive_decl(block, GeneratorKind::Points, limits, budget)?;
                self.insert_mesh(decl)?;
            }
            blocks::SHADING_MODIFIER => {
                let shading = parse_shading(block, limits, budget)?;
                if self
                    .shadings
                    .iter()
                    .any(|s| s.name == shading.name && s.chain_index == shading.chain_index)
                {
                    return Err(Error::invalid("duplicate shading modifier"));
                }
                self.shadings.push(shading);
            }
            blocks::LIT_TEXTURE_SHADER => {
                let shader = parse_shader(block, limits, budget)?;
                if self.shader_index.contains_key(&shader.name) {
                    return Err(Error::invalid("duplicate shader"));
                }
                self.shader_index
                    .insert(shader.name.clone(), self.shaders.len());
                self.shaders.push(shader);
            }
            blocks::MATERIAL_RESOURCE => {
                let material = parse_material(block, limits, budget)?;
                if self.material_index.contains_key(&material.name) {
                    return Err(Error::invalid("duplicate material"));
                }
                self.material_index
                    .insert(material.name.clone(), self.materials.len());
                self.materials.push(material);
            }
            blocks::TEXTURE_DECL => {
                // Security invariant (T04-005): enforce limits.max_textures in
                // U3D declarations (matching PRC) so a file cannot queue
                // unbounded textures up to max_blocks.
                if self.textures.len() as u32 >= limits.max_textures {
                    return Err(Error::limit("texture count"));
                }
                let texture = parse_texture(block, limits, budget)?;
                if self.texture_index.contains_key(&texture.name) {
                    return Err(Error::invalid("duplicate texture"));
                }
                self.texture_index
                    .insert(texture.name.clone(), self.textures.len());
                self.textures.push(texture);
            }
            blocks::LIGHT_RESOURCE => {
                let light = parse_light(block, limits, budget)?;
                if self.light_index.contains_key(&light.name) {
                    return Err(Error::invalid("duplicate light resource"));
                }
                self.light_index
                    .insert(light.name.clone(), self.lights.len());
                self.lights.push(light);
            }
            blocks::VIEW_RESOURCE => {
                let view = parse_view_resource(block, limits, budget)?;
                if self.view_index.contains_key(&view.name) {
                    return Err(Error::invalid("duplicate view resource"));
                }
                self.view_index.insert(view.name.clone(), self.views.len());
                self.views.push(view);
            }
            _ => {}
        }
        Ok(())
    }

    fn insert_mesh(&mut self, decl: GeneratorDecl) -> Result<()> {
        let key = (decl.name.clone(), decl.chain_index);
        if self.mesh_index.contains_key(&key) {
            return Err(Error::invalid("duplicate generator name"));
        }
        self.mesh_index.insert(key, self.meshes.len());
        self.meshes.push(decl);
        Ok(())
    }

    fn attach_continuation(
        &mut self,
        block: Block<'a>,
        kind: ContinuationKind,
        limits: &Limits,
        budget: &mut Budget<'_>,
    ) -> Result<()> {
        let mut cursor = Cursor::new(block.data, limits.max_string);
        let name = cursor.string()?;
        let chain = cursor.u32()?;
        let key = (name, chain);
        if !self.mesh_index.contains_key(&key) {
            // An orphan continuation is malformed; skip it rather than failing
            // the whole scene, because the declaration may be in an extension.
            return Ok(());
        }
        match kind {
            ContinuationKind::Base => {
                if self.base.insert(key, block).is_some() {
                    return Err(Error::invalid("duplicate base mesh"));
                }
            }
            ContinuationKind::Progressive => {
                self.progressive.entry(key).or_default().push(block);
            }
            ContinuationKind::Line => {
                if self.line.insert(key, block).is_some() {
                    return Err(Error::invalid("duplicate line set"));
                }
            }
            ContinuationKind::Point => {
                if self.point.insert(key, block).is_some() {
                    return Err(Error::invalid("duplicate point set"));
                }
            }
        }
        budget.tick_op()?;
        Ok(())
    }

    fn attach_texture(
        &mut self,
        block: Block<'a>,
        limits: &Limits,
        budget: &mut Budget<'_>,
    ) -> Result<()> {
        let mut cursor = Cursor::new(block.data, limits.max_string);
        let name = cursor.string()?;
        let index = cursor.u32()? as usize;
        let rest = cursor.rest();
        let Some(texture_index) = self.texture_index.get(&name).copied() else {
            return Ok(());
        };
        let Some(texture) = self.textures.get_mut(texture_index) else {
            return Ok(());
        };
        let Some(image) = texture.images.get_mut(index) else {
            return Ok(());
        };
        if image.attrs & 1 != 0 {
            // External file: denied by design, never opened.
            return Ok(());
        }
        if image.data.len().saturating_add(rest.len()) as u64 > limits.max_texture_encoded {
            return Err(Error::limit("encoded texture bytes"));
        }
        if let Some(expected) = image.expected
            && image.data.len().saturating_add(rest.len()) as u64 > expected
        {
            return Err(Error::invalid(
                "texture continuation overruns its byte count",
            ));
        }
        image.data.extend_from_slice(rest);
        budget.charge_bytes(rest.len() as u64)?;
        Ok(())
    }

    fn build(self, header: FileHeader, limits: &Limits, budget: &mut Budget<'_>) -> Result<Scene> {
        // 1. Decode every generator.
        let mut decoded: Vec<(GeneratorDecl, DecodedMesh)> = Vec::new();
        for decl in &self.meshes {
            budget.check_cancel()?;
            let key = (decl.name.clone(), decl.chain_index);
            let mesh = match decl.kind {
                GeneratorKind::Mesh => {
                    let mut mesh = if decl.min_res == 0 {
                        DecodedMesh {
                            shadings: decl.shadings.clone(),
                            ..DecodedMesh::default()
                        }
                    } else {
                        let Some(base) = self.base.get(&key).copied() else {
                            return Err(Error::invalid("missing CLOD base mesh"));
                        };
                        mesh::decode_base(decl, base, header.no_compression(), limits, budget)?
                    };
                    if let Some(blocks) = self.progressive.get(&key) {
                        for block in blocks {
                            mesh::decode_progressive(
                                decl,
                                *block,
                                &mut mesh,
                                header.no_compression(),
                                limits,
                                budget,
                            )?;
                        }
                    }
                    if mesh.positions.len() > decl.max_res as usize {
                        return Err(Error::limit("mesh resolution"));
                    }
                    mesh
                }
                GeneratorKind::Lines => {
                    let Some(block) = self.line.get(&key).copied() else {
                        return Err(Error::invalid("missing line set continuation"));
                    };
                    mesh::decode_lines(decl, block, header.no_compression(), limits, budget)?
                }
                GeneratorKind::Points => {
                    let Some(block) = self.point.get(&key).copied() else {
                        return Err(Error::invalid("missing point set continuation"));
                    };
                    mesh::decode_points(decl, block, header.no_compression(), limits, budget)?
                }
            };
            decoded.push((decl.clone(), mesh));
        }

        // 2. Textures and materials, then geometry.
        let mut scene = Scene::with_limits(*limits);
        scene.units = header.units;
        for texture in &self.textures {
            // Security invariant (T04-005): enforce limits.max_textures at
            // scene assembly too, matching the PRC builder.
            if scene.textures.len() as u32 >= limits.max_textures {
                return Err(Error::limit("texture count"));
            }
            let image = texture.images.iter().find(|i| !i.data.is_empty());
            let encoded = image.map(|i| i.data.clone()).unwrap_or_default();
            let expected = image.and_then(|i| i.expected);
            if encoded.len() as u64 > limits.max_texture_encoded {
                return Err(Error::limit("encoded texture bytes"));
            }
            scene.textures.push(TextureData {
                name: texture.name.clone(),
                width: texture.width,
                height: texture.height,
                image_type: texture.image_type,
                encoded,
                expected_bytes: expected,
            });
        }

        let mut material_cache: FxHashMap<String, u32> = FxHashMap::default();
        let mut geometry: Vec<MeshGeometry> = Vec::new();
        for (decl, mesh) in &decoded {
            budget.check_cancel()?;
            let mut geom = build_geometry(decl, mesh, &mut scene.vertices, budget, limits)?;
            let triangle_base = scene.triangle_indices.len() as u32;
            let line_base = scene.line_indices.len() as u32;
            let point_base = scene.point_indices.len() as u32;
            scene.triangle_indices.extend_from_slice(&geom.triangles);
            scene.line_indices.extend_from_slice(&geom.lines);
            scene.point_indices.extend_from_slice(&geom.points);
            for template in &mut geom.templates {
                template.first_index += match template.topology {
                    Topology::Triangles => triangle_base,
                    Topology::Lines => line_base,
                    Topology::Points => point_base,
                };
            }
            geometry.push(geom);
        }

        // 3. Node graph: reject cycles up front, then expand every instance.
        check_node_cycles(&self.nodes, &self.node_index, limits)?;
        let (roots, children) = build_children(&self.nodes, &self.node_index);
        let mut path = Vec::new();
        let mut expanded = 0u32;
        for (node, matrix) in roots {
            expand_node(
                node,
                matrix,
                Mat4::IDENTITY,
                None,
                0,
                &self,
                &decoded,
                &geometry,
                &children,
                &mut scene,
                &mut material_cache,
                &mut path,
                &mut expanded,
                limits,
                budget,
            )?;
        }
        if expanded == 0 && !self.nodes.is_empty() {
            scene.warnings.push("no node reaches the world".into());
        }

        // 4. Bounds and edges.
        scene.bounds = world_bounds(&scene, budget, limits)?;
        scene.rebuild_edges();
        Ok(scene)
    }
}

struct MeshGeometry {
    templates: Vec<Template>,
    triangles: Vec<u32>,
    lines: Vec<u32>,
    points: Vec<u32>,
}

#[derive(Clone, Copy)]
struct Template {
    first_index: u32,
    index_count: u32,
    topology: Topology,
    shading: u32,
}

fn group_by_shading(
    shadings: impl Iterator<Item = u32>,
    budget: &mut Budget<'_>,
) -> Result<Vec<(u32, Vec<usize>)>> {
    // Security invariant (T04-003): index shading groups in a hash map (O(1)
    // per primitive instead of scanning up to max_materials groups per face)
    // and charge Budget ops per primitive so op limits and cancel remain active.
    let mut by_shading: FxHashMap<u32, Vec<usize>> = FxHashMap::default();
    for (i, shading) in shadings.enumerate() {
        budget.tick_op()?;
        by_shading.entry(shading).or_default().push(i);
    }
    let mut groups: Vec<(u32, Vec<usize>)> = by_shading.into_iter().collect();
    groups.sort_unstable_by_key(|(s, _)| *s);
    Ok(groups)
}

fn build_geometry(
    decl: &GeneratorDecl,
    mesh: &DecodedMesh,
    vertices: &mut Vec<Vertex3D>,
    budget: &mut Budget<'_>,
    limits: &Limits,
) -> Result<MeshGeometry> {
    let mut triangles = Vec::new();
    let mut lines = Vec::new();
    let mut points = Vec::new();
    let mut templates = Vec::new();

    match decl.kind {
        GeneratorKind::Mesh => {
            let groups = group_by_shading(mesh.faces.iter().map(|f| f.shading), budget)?;
            for (shading, faces) in groups {
                let sd = decl
                    .shadings
                    .get(shading as usize)
                    .ok_or_else(|| Error::invalid("shading group outside the declaration"))?;
                let mut assembler = MeshAssembler::new();
                for &fi in &faces {
                    budget.tick_op()?;
                    let face = &mesh.faces[fi];
                    let flat = flat_normal(mesh, face);
                    let mut corners = [Vertex3D::default(); 3];
                    for corner in 0..3 {
                        let pos = mesh
                            .positions
                            .get(face.pos[corner] as usize)
                            .ok_or_else(|| Error::invalid("face position outside the pool"))?;
                        let normal = if face.normal[corner] != u32::MAX {
                            mesh.normals
                                .get(face.normal[corner] as usize)
                                .map(|n| n.normalize_or(flat))
                                .ok_or_else(|| Error::invalid("face normal outside the pool"))?
                        } else {
                            flat
                        };
                        let uv = if let Some(layer) = face.tex.first() {
                            let idx = layer[corner];
                            if idx == u32::MAX {
                                [0.0, 0.0]
                            } else {
                                let t = mesh.texcoords.get(idx as usize).ok_or_else(|| {
                                    Error::invalid("texture coordinate outside the pool")
                                })?;
                                [t[0], t[1]]
                            }
                        } else {
                            [0.0, 0.0]
                        };
                        let color = if face.diffuse[corner] != u32::MAX {
                            let c = mesh
                                .diffuse
                                .get(face.diffuse[corner] as usize)
                                .ok_or_else(|| Error::invalid("diffuse colour outside the pool"))?;
                            [
                                (c[0].clamp(0.0, 1.0) * 255.0) as u8,
                                (c[1].clamp(0.0, 1.0) * 255.0) as u8,
                                (c[2].clamp(0.0, 1.0) * 255.0) as u8,
                                (c[3].clamp(0.0, 1.0) * 255.0) as u8,
                            ]
                        } else {
                            [255; 4]
                        };
                        let _ = sd;
                        corners[corner] = Vertex3D {
                            pos: [pos.x as f32, pos.y as f32, pos.z as f32],
                            normal: [normal.x as f32, normal.y as f32, normal.z as f32],
                            uv,
                            color,
                        };
                    }
                    assembler.triangle(corners[0], corners[1], corners[2]);
                }
                if assembler.vertices.is_empty() {
                    continue;
                }
                let first_vertex = vertices.len() as u32;
                let first_index = triangles.len() as u32;
                vertices.extend_from_slice(&assembler.vertices);
                triangles.extend(assembler.indices.iter().map(|i| i + first_vertex));
                if vertices.len() as u64 > limits.max_vertices {
                    return Err(Error::limit("vertex count"));
                }
                if triangles.len() as u64 > limits.max_indices {
                    return Err(Error::limit("triangle index count"));
                }
                templates.push(Template {
                    first_index,
                    index_count: assembler.indices.len() as u32,
                    topology: Topology::Triangles,
                    shading,
                });
            }
        }
        GeneratorKind::Lines => {
            let groups = group_by_shading(mesh.lines.iter().map(|l| l.shading), budget)?;
            for (shading, group) in groups {
                let mut assembler = MeshAssembler::new();
                for &li in &group {
                    budget.tick_op()?;
                    let line = &mesh.lines[li];
                    let mut idx = [0u32; 2];
                    for (end, slot) in idx.iter_mut().enumerate() {
                        let pos = mesh
                            .positions
                            .get(line.pos[end] as usize)
                            .ok_or_else(|| Error::invalid("line position outside the pool"))?;
                        let normal = if line.normal[end] != u32::MAX {
                            mesh.normals
                                .get(line.normal[end] as usize)
                                .copied()
                                .unwrap_or(Vec3::Y)
                        } else {
                            Vec3::Y
                        };
                        let v = Vertex3D {
                            pos: [pos.x as f32, pos.y as f32, pos.z as f32],
                            normal: [
                                normal.normalize_or(Vec3::Y).x as f32,
                                normal.normalize_or(Vec3::Y).y as f32,
                                normal.normalize_or(Vec3::Y).z as f32,
                            ],
                            uv: [0.0, 0.0],
                            color: [255; 4],
                        };
                        *slot = assembler.vertex(v);
                    }
                    assembler.indices.extend_from_slice(&idx);
                }
                let first_vertex = vertices.len() as u32;
                let first_index = lines.len() as u32;
                vertices.extend_from_slice(&assembler.vertices);
                lines.extend(assembler.indices.iter().map(|i| i + first_vertex));
                // Security invariant: anything sized by a file count is charged to
                // the Budget — Vec::push growth loops and scene assembly included.
                if vertices.len() as u64 > limits.max_vertices {
                    return Err(Error::limit("vertex count"));
                }
                if lines.len() as u64 > limits.max_indices {
                    return Err(Error::limit("line index count"));
                }
                templates.push(Template {
                    first_index,
                    index_count: assembler.indices.len() as u32,
                    topology: Topology::Lines,
                    shading,
                });
            }
        }
        GeneratorKind::Points => {
            let groups = group_by_shading(mesh.points.iter().map(|p| p.shading), budget)?;
            for (shading, group) in groups {
                let mut assembler = MeshAssembler::new();
                for &pi in &group {
                    budget.tick_op()?;
                    let point = &mesh.points[pi];
                    let pos = mesh
                        .positions
                        .get(point.pos as usize)
                        .ok_or_else(|| Error::invalid("point position outside the pool"))?;
                    let normal = mesh
                        .normals
                        .get(point.normal as usize)
                        .copied()
                        .unwrap_or(Vec3::Y)
                        .normalize_or(Vec3::Y);
                    let v = Vertex3D {
                        pos: [pos.x as f32, pos.y as f32, pos.z as f32],
                        normal: [normal.x as f32, normal.y as f32, normal.z as f32],
                        uv: [0.0, 0.0],
                        color: [255; 4],
                    };
                    let index = assembler.vertex(v);
                    assembler.indices.push(index);
                }
                let first_vertex = vertices.len() as u32;
                let first_index = points.len() as u32;
                vertices.extend_from_slice(&assembler.vertices);
                points.extend(assembler.indices.iter().map(|i| i + first_vertex));
                if vertices.len() as u64 > limits.max_vertices {
                    return Err(Error::limit("vertex count"));
                }
                if points.len() as u64 > limits.max_indices {
                    return Err(Error::limit("point index count"));
                }
                templates.push(Template {
                    first_index,
                    index_count: assembler.indices.len() as u32,
                    topology: Topology::Points,
                    shading,
                });
            }
        }
    }
    Ok(MeshGeometry {
        templates,
        triangles,
        lines,
        points,
    })
}

fn flat_normal(mesh: &DecodedMesh, face: &mesh::Face) -> Vec3 {
    let p = |i: usize| {
        mesh.positions
            .get(face.pos[i] as usize)
            .copied()
            .unwrap_or(Vec3::ZERO)
    };
    crate::scene::triangle_normal(p(0), p(1), p(2)).unwrap_or(Vec3::Y)
}

fn build_material(
    decl: &GeneratorDecl,
    shading: u32,
    shading_name: &str,
    decls: &Declarations<'_>,
    materials: &mut Vec<Material>,
    cache: &mut FxHashMap<String, u32>,
    limits: &Limits,
) -> Result<u32> {
    // A Shading Modifier may live on the node's chain (node-level override) or
    // on the model-resource chain. The caller passes the name to try first.
    let shader_for = |name: &str| {
        decls
            .shadings
            .iter()
            .find(|s| s.name == name)
            .and_then(|s| s.lists.get(shading as usize))
            .and_then(|list| list.first())
            .cloned()
    };
    let shader_name = shader_for(shading_name).or_else(|| shader_for(&decl.name));
    let key = shader_name
        .clone()
        .unwrap_or_else(|| format!("default:{}", decl.name));
    if let Some(&index) = cache.get(&key) {
        return Ok(index);
    }
    if materials.len() as u32 >= limits.max_materials {
        return Err(Error::limit("material count"));
    }
    let shader = shader_name
        .as_deref()
        .and_then(|name| decls.shader_index.get(name))
        .and_then(|&i| decls.shaders.get(i));
    let mut material = Material {
        name: decl.name.clone(),
        ..Material::default()
    };
    if let Some(shader) = shader {
        material.name = shader.name.clone();
        // Exporters (IDTF, Innerscene) commonly write ShadingAttributes = 0 for
        // their default lit material. ISO 32000 /LS is what decides lighting at
        // display time; only /LS /None is unlit (the rasteriser applies that).
        material.unlit = false;
        if let Some(&mi) = decls.material_index.get(&shader.material)
            && let Some(raw) = decls.materials.get(mi)
        {
            material.name = raw.name.clone();
            material.ambient = raw.ambient;
            material.diffuse = [raw.diffuse[0], raw.diffuse[1], raw.diffuse[2], raw.opacity];
            material.specular = raw.specular;
            material.emissive = raw.emissive;
            material.shininess = raw.reflectivity * 128.0;
            material.opacity = raw.opacity;
        }
        if let Some(binding) = shader.textures.first()
            && let Some(&ti) = decls.texture_index.get(&binding.name)
        {
            material.texture = Some(ti as u32);
        }
    }
    let index = materials.len() as u32;
    materials.push(material);
    cache.insert(key, index);
    Ok(index)
}

fn check_node_cycles(
    nodes: &[RawNode],
    index: &FxHashMap<String, usize>,
    limits: &Limits,
) -> Result<()> {
    fn visit(
        i: usize,
        nodes: &[RawNode],
        index: &FxHashMap<String, usize>,
        colors: &mut [u8],
        limits: &Limits,
        depth: u16,
    ) -> Result<()> {
        if depth > limits.max_node_depth {
            return Err(Error::limit("node depth"));
        }
        match colors[i] {
            1 => return Err(Error::invalid("cycle in the node graph")),
            2 => return Ok(()),
            _ => {}
        }
        colors[i] = 1;
        for (parent, _) in &nodes[i].parents {
            if let Some(&pi) = index.get(parent) {
                visit(pi, nodes, index, colors, limits, depth + 1)?;
            }
        }
        colors[i] = 2;
        Ok(())
    }
    let mut colors = vec![0u8; nodes.len()];
    for i in 0..nodes.len() {
        visit(i, nodes, index, &mut colors, limits, 0)?;
    }
    Ok(())
}

type NodeInstance = (usize, Mat4);

fn build_children(
    nodes: &[RawNode],
    index: &FxHashMap<String, usize>,
) -> (Vec<NodeInstance>, Vec<Vec<NodeInstance>>) {
    let mut roots = Vec::new();
    let mut children = vec![Vec::new(); nodes.len()];
    for (i, node) in nodes.iter().enumerate() {
        for (parent, matrix) in &node.parents {
            // Compare literally: some exporters write "<NULL>" rather than the
            // empty string as the world/root parent name.
            if parent.is_empty() || parent == "<NULL>" {
                roots.push((i, *matrix));
            } else if let Some(&pi) = index.get(parent) {
                children[pi].push((i, *matrix));
            }
        }
    }
    (roots, children)
}

#[allow(clippy::too_many_arguments)]
fn expand_node(
    decl_index: usize,
    local: Mat4,
    parent_world: Mat4,
    parent_scene: Option<u32>,
    depth: u16,
    decls: &Declarations<'_>,
    decoded: &[(GeneratorDecl, DecodedMesh)],
    geometry: &[MeshGeometry],
    children: &[Vec<(usize, Mat4)>],
    scene: &mut Scene,
    material_cache: &mut FxHashMap<String, u32>,
    path: &mut Vec<usize>,
    expanded: &mut u32,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<()> {
    if depth > limits.max_node_depth || path.contains(&decl_index) {
        return Err(Error::invalid("node graph depth or cycle"));
    }
    *expanded = expanded.saturating_add(1);
    if *expanded > limits.max_expanded_nodes {
        return Err(Error::limit("expanded nodes"));
    }
    budget.tick_op()?;
    let raw = decls
        .nodes
        .get(decl_index)
        .ok_or_else(|| Error::invalid("node declaration"))?;
    let world = parent_world.mul(&local);
    if !world.is_finite() {
        return Err(Error::invalid("non-finite node world transform"));
    }
    let (kind, visible) = match &raw.tail {
        NodeTail::Group => (NodeKind::Group, true),
        NodeTail::Model { visibility, .. } => (NodeKind::Model, *visibility != 0),
        NodeTail::Light { .. } => (NodeKind::Light, true),
        NodeTail::View { .. } => (NodeKind::View, true),
    };
    let scene_index = scene.nodes.len() as u32;
    if scene_index >= limits.max_expanded_nodes {
        return Err(Error::limit("scene node count"));
    }
    scene.nodes.push(Node {
        name: raw.name.clone(),
        parent: parent_scene,
        local,
        world,
        normal_matrix: world.normal_matrix(),
        visible,
        opacity: 1.0,
        parts: Vec::new(),
        kind,
    });

    if let NodeTail::Model { resource, .. } = &raw.tail {
        if let Some(mesh_index) = decls
            .mesh_index
            .get(&(resource.clone(), 0))
            .copied()
            .or_else(|| {
                decls
                    .mesh_index
                    .iter()
                    .find(|((name, _), _)| name == resource)
                    .map(|(_, &i)| i)
            })
            && let Some(geom) = geometry.get(mesh_index)
        {
            // A Shading Modifier on the node's own chain overrides the model
            // resource's material for every part this node instances; the
            // resource chain is the fallback.
            let Some(mesh_decl) = decoded.get(mesh_index).map(|(d, _)| d) else {
                return Err(Error::invalid("model resource has no declaration"));
            };
            for &template in &geom.templates {
                if scene.parts.len() as u32 >= limits.max_parts {
                    return Err(Error::limit("part count"));
                }
                let material = Some(build_material(
                    mesh_decl,
                    template.shading,
                    &raw.name,
                    decls,
                    &mut scene.materials,
                    material_cache,
                    limits,
                )?);
                let part_index = scene.parts.len() as u32;
                scene.parts.push(MeshPart {
                    first_index: template.first_index,
                    index_count: template.index_count,
                    base_vertex: 0,
                    topology: template.topology,
                    material,
                    node: scene_index,
                });
                if let Some(node) = scene.nodes.get_mut(scene_index as usize) {
                    node.parts.push(part_index);
                }
            }
        }
        let _ = decoded;
    }

    if let NodeTail::View {
        resource,
        near,
        far,
        projection,
        ..
    } = &raw.tail
    {
        let projection = match projection {
            ViewProjection::Perspective(fov) => Some(Projection::Perspective {
                fov_deg: f64::from(*fov),
                binding: OrthoBinding::Width,
            }),
            ViewProjection::Orthographic(height) => Some(Projection::Orthographic {
                scale: if *height > 1e-6 {
                    1.0 / f64::from(*height)
                } else {
                    1.0
                },
            }),
            ViewProjection::Vector(_) => None,
        };
        scene.views.push(EmbeddedView {
            name: raw.name.clone(),
            resource: resource.clone(),
            c2w: c2w_from_matrix(world),
            near: *near,
            far: *far,
            projection,
        });
    }

    if let NodeTail::Light { resource } = &raw.tail
        && let Some(&li) = decls.light_index.get(resource)
        && let Some(light) = decls.lights.get(li)
    {
        scene.lights.push(LightInfo {
            name: light.name.clone(),
            kind: light.kind,
            color: light.color,
            attenuation: light.attenuation,
            spot_angle: light.spot_angle,
            intensity: light.intensity,
            position: world.translation_of(),
            direction: light_direction(world),
        });
    }

    path.push(decl_index);
    for &(child, child_local) in &children[decl_index] {
        expand_node(
            child,
            child_local,
            world,
            Some(scene_index),
            depth + 1,
            decls,
            decoded,
            geometry,
            children,
            scene,
            material_cache,
            path,
            expanded,
            limits,
            budget,
        )?;
    }
    path.pop();
    Ok(())
}

fn world_bounds(scene: &Scene, budget: &mut Budget<'_>, limits: &Limits) -> Result<Bounds> {
    let mut aabb = Aabb::EMPTY;
    for part in &scene.parts {
        let Some(node) = scene.nodes.get(part.node as usize) else {
            continue;
        };
        let world = node.world;
        let (buffer, stride) = match part.topology {
            Topology::Triangles => (&scene.triangle_indices, 3),
            Topology::Lines => (&scene.line_indices, 2),
            Topology::Points => (&scene.point_indices, 1),
        };
        let start = part.first_index as usize;
        let end = start
            .saturating_add(part.index_count as usize)
            .min(buffer.len());
        for &i in &buffer[start..end] {
            if let Some(v) = scene.vertices.get(i as usize) {
                let p = Vec3::new(v.pos[0] as f64, v.pos[1] as f64, v.pos[2] as f64);
                aabb.add_point(world.transform_point(p));
            }
        }
        let _ = stride;
        budget.tick_ops(1)?;
        if aabb.radius() > 1e12 {
            return Err(Error::limit("scene bounds"));
        }
    }
    let _ = limits;
    Ok(Bounds::from_aabb(aabb))
}
