//! Clean-room ISO 14739-1 PRC decoding.
//!
//! The entry point parses the container, inflates Globals, Tree and Tessellation
//! (never Geometry or ExtraGeometry), then walks the product-occurrence tree and
//! commits the meshes to the shared scene IR. A B-rep item with no tessellation
//! is a warning, not a failure.

pub mod bitstream;
pub mod brep;
pub mod container;
pub mod globals;
pub mod tess;
pub mod tree;

mod acof;

use crate::budget::{Budget, Limits};
use crate::error::{Error, Result};
use crate::math::{Aabb, Mat4, Vec3};
use crate::scene::{
    Bounds, Material, MeshAssembler, MeshPart, Node, NodeKind, Scene, TextureData, Topology,
    Vertex3D,
};
use rustc_hash::{FxHashMap, FxHashSet};

/// Decode a PRC stream into the shared scene.
pub fn decode_prc(
    bytes: &[u8],
    limits: &Limits,
    cancel: Option<&dyn Fn() -> bool>,
) -> Result<Scene> {
    if bytes.len() > limits.max_input {
        return Err(Error::limit("PRC input size"));
    }
    let mut budget = Budget::new(limits, cancel);
    let file = container::parse(bytes, limits, &mut budget)?;
    let mut globals = Vec::new();
    let mut trees = Vec::new();
    let mut tess = Vec::new();
    let mut uuids = Vec::new();
    for fs in &file.structures {
        budget.check_cancel()?;
        globals.push(globals::parse(
            &fs.globals,
            fs.authoring_version,
            limits,
            &mut budget,
            &fs.pictures,
            &file.header_pictures,
        )?);
        trees.push(tree::parse(
            &fs.tree,
            fs.authoring_version,
            limits,
            &mut budget,
        )?);
        tess.push(tess::parse(
            &fs.tess,
            fs.authoring_version,
            limits,
            &mut budget,
        )?);
        uuids.push(fs.uuid);
    }
    let model = tree::parse_model(&file.model, file.structures.len(), limits, &mut budget)?;

    let mut builder = Builder {
        scene: Scene::with_limits(*limits),
        globals: &globals,
        trees: &trees,
        tess: &tess,
        uuids: &uuids,
        limits,
        material_cache: FxHashMap::default(),
        texture_cache: FxHashMap::default(),
        brep_count: 0,
        unit: None,
    };
    for warning in globals.iter().flat_map(|g| g.warnings.iter()) {
        builder.scene.warnings.push(warning.clone());
    }

    let mut roots: Vec<(usize, u32)> = Vec::new();
    for root in model.roots.iter().filter(|root| root.active) {
        if let Some(fs) = uuids.iter().position(|uuid| *uuid == root.uuid)
            && let Some(tree) = trees.get(fs)
            && (root.index as usize) < tree.products.len()
        {
            roots.push((fs, root.index));
        }
    }
    if roots.is_empty() {
        for (fs, tree) in trees.iter().enumerate() {
            if let Some(root) = tree.root
                && (root as usize) < tree.products.len()
            {
                roots.push((fs, root));
            }
        }
    }

    let mut path = FxHashSet::default();
    for (fs, root) in roots {
        builder.expand(
            fs,
            root,
            None,
            Mat4::IDENTITY,
            None,
            0,
            &mut path,
            &mut budget,
        )?;
    }
    if builder.scene.nodes.is_empty() {
        builder
            .scene
            .warnings
            .push("the PRC tree has no reachable product occurrence".into());
    }
    if builder.brep_count > 0 {
        let count = builder.brep_count;
        builder.scene.warnings.push(format!(
            "{count} B-rep item(s) have no tessellation; exact geometry is not drawn"
        ));
    }
    builder.scene.units = if model.units_from_cad && model.units > 0.0 {
        model.units / 1000.0
    } else if let Some(mm) = builder.unit.filter(|mm| *mm > 0.0) {
        mm / 1000.0
    } else {
        1.0
    };
    builder.scene.bounds = world_bounds(&builder.scene, limits, &mut budget)?;
    builder.scene.rebuild_edges();
    let _ = model.order;
    Ok(builder.scene)
}

struct Builder<'a> {
    scene: Scene,
    globals: &'a [globals::Globals],
    trees: &'a [tree::Tree],
    tess: &'a [Vec<tess::Tess>],
    uuids: &'a [[u32; 4]],
    limits: &'a Limits,
    material_cache: FxHashMap<(usize, u32), Option<u32>>,
    texture_cache: FxHashMap<(usize, usize), Option<u32>>,
    brep_count: u32,
    unit: Option<f64>,
}

impl Builder<'_> {
    #[allow(clippy::too_many_arguments)]
    fn expand(
        &mut self,
        fs: usize,
        occurrence: u32,
        parent: Option<u32>,
        parent_world: Mat4,
        inherited_style: Option<u32>,
        depth: u16,
        path: &mut FxHashSet<(usize, u32)>,
        budget: &mut Budget<'_>,
    ) -> Result<()> {
        if depth > self.limits.max_node_depth {
            return Err(Error::limit("PRC occurrence depth"));
        }
        if self.scene.nodes.len() as u64 >= u64::from(self.limits.max_expanded_nodes) {
            return Err(Error::limit("PRC occurrence count"));
        }
        if !path.insert((fs, occurrence)) {
            return Err(Error::invalid("PRC occurrence cycle"));
        }
        let result = self.expand_inner(
            fs,
            occurrence,
            parent,
            parent_world,
            inherited_style,
            depth,
            path,
            budget,
        );
        path.remove(&(fs, occurrence));
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn expand_inner(
        &mut self,
        fs: usize,
        occurrence: u32,
        parent: Option<u32>,
        parent_world: Mat4,
        inherited_style: Option<u32>,
        depth: u16,
        path: &mut FxHashSet<(usize, u32)>,
        budget: &mut Budget<'_>,
    ) -> Result<()> {
        budget.tick_op()?;
        let product = self
            .trees
            .get(fs)
            .and_then(|tree| tree.products.get(occurrence as usize))
            .ok_or_else(|| Error::invalid("PRC product occurrence"))?;
        let content = self.content_of(fs, occurrence)?;
        let content_product = self
            .trees
            .get(content.0)
            .and_then(|tree| tree.products.get(content.1 as usize))
            .ok_or_else(|| Error::invalid("PRC prototype occurrence"))?;

        let part = product
            .part
            .map(|index| (fs, index))
            .or_else(|| content_product.part.map(|index| (content.0, index)));
        let (sons, son_fs) = if !product.sons.is_empty() {
            (&product.sons, fs)
        } else {
            (&content_product.sons, content.0)
        };
        let name = if product.name.is_empty() {
            content_product.name.clone()
        } else {
            product.name.clone()
        };
        let style = product.style.or(content_product.style).or(inherited_style);
        if self.unit.is_none() {
            self.unit = product.unit.or(content_product.unit);
        }
        let local = product.transform.unwrap_or(Mat4::IDENTITY);
        let world = parent_world.mul(&local);
        if !world.is_finite() {
            return Err(Error::invalid("non-finite PRC occurrence transform"));
        }
        let authored_visible = if parent.is_none() {
            !product.suppressed && !product.removed
        } else {
            product.visible && !product.suppressed
        };
        let parent_visible = parent
            .and_then(|index| self.scene.nodes.get(index as usize))
            .is_none_or(|node| node.visible);
        let visible = authored_visible && parent_visible;
        let node_index = self.scene.nodes.len() as u32;
        self.scene.nodes.push(Node {
            name,
            parent,
            local,
            world,
            normal_matrix: world.normal_matrix(),
            visible,
            opacity: 1.0,
            parts: Vec::new(),
            kind: if part.is_some() {
                NodeKind::Model
            } else {
                NodeKind::Group
            },
        });

        if let Some((part_fs, part_index)) = part
            && let Some(part) = self
                .trees
                .get(part_fs)
                .and_then(|tree| tree.parts.get(part_index as usize))
            && part.visible
        {
            let part_style = part.style.or(style);
            for item in &part.items {
                self.add_item(
                    part_fs,
                    node_index,
                    item,
                    Mat4::IDENTITY,
                    part_style,
                    budget,
                )?;
            }
        }

        for &son in sons {
            self.expand(
                son_fs,
                son,
                Some(node_index),
                world,
                style,
                depth + 1,
                path,
                budget,
            )?;
        }
        Ok(())
    }

    fn content_of(&self, fs: usize, occurrence: u32) -> Result<(usize, u32)> {
        let mut seen = FxHashSet::default();
        let mut current = (fs, occurrence);
        for _ in 0..32 {
            let product = self
                .trees
                .get(current.0)
                .and_then(|tree| tree.products.get(current.1 as usize))
                .ok_or_else(|| Error::invalid("PRC occurrence content"))?;
            if product.part.is_some() || !product.sons.is_empty() {
                return Ok(current);
            }
            if !seen.insert(current) {
                return Err(Error::invalid("PRC prototype cycle"));
            }
            let next = if let Some(proto) = product.prototype {
                Some((self.fs_for(product.prototype_fs, current.0)?, proto))
            } else if let Some(external) = product.external {
                Some((self.fs_for(product.external_fs, current.0)?, external))
            } else {
                None
            };
            match next {
                Some(next) => current = next,
                None => return Ok(current),
            }
        }
        Err(Error::invalid("PRC prototype depth"))
    }

    fn fs_for(&self, uuid: Option<[u32; 4]>, fallback: usize) -> Result<usize> {
        let Some(uuid) = uuid else {
            return Ok(fallback);
        };
        Ok(self
            .uuids
            .iter()
            .position(|candidate| *candidate == uuid)
            .unwrap_or(fallback))
    }

    fn add_item(
        &mut self,
        fs: usize,
        node: u32,
        item: &tree::Ri,
        parent_local: Mat4,
        inherited_style: Option<u32>,
        budget: &mut Budget<'_>,
    ) -> Result<()> {
        if !item.visible {
            return Ok(());
        }
        let local = match item.local_cs {
            Some(index) => self
                .globals
                .get(fs)
                .and_then(|globals| globals.coord_systems.get(index as usize))
                .copied()
                .unwrap_or(Mat4::IDENTITY),
            None => Mat4::IDENTITY,
        };
        let transform = parent_local.mul(&local);
        let style = item.style.or(inherited_style);
        if let Some(index) = item.tess {
            let mesh = self
                .tess
                .get(fs)
                .and_then(|entries| entries.get(index as usize));
            if let Some(tess::Tess::Mesh(mesh)) = mesh {
                self.add_mesh(fs, node, mesh, transform, style, budget)?;
            }
        } else if item.brep.is_some() {
            self.brep_count = self.brep_count.saturating_add(1);
        }
        for child in &item.children {
            self.add_item(fs, node, child, transform, style, budget)?;
        }
        Ok(())
    }

    fn add_mesh(
        &mut self,
        fs: usize,
        node: u32,
        mesh: &tess::Mesh,
        transform: Mat4,
        inherited_style: Option<u32>,
        budget: &mut Budget<'_>,
    ) -> Result<()> {
        if !mesh.tris.is_empty() {
            let normal_matrix = transform.normal_matrix();
            let mut groups: FxHashMap<Option<u32>, MeshAssembler> = FxHashMap::default();
            for (index, corners) in mesh.tris.iter().enumerate() {
                budget.tick_op()?;
                let style = mesh
                    .tri_style
                    .get(index)
                    .copied()
                    .flatten()
                    .or(inherited_style);
                let material = self.style_material(fs, style, budget)?;
                let positions = corners.map(|corner| {
                    mesh.positions
                        .get(corner.pos as usize)
                        .copied()
                        .unwrap_or([0.0; 3])
                });
                let pa = transform.transform_point(Vec3::from_array(positions[0]));
                let pb = transform.transform_point(Vec3::from_array(positions[1]));
                let pc = transform.transform_point(Vec3::from_array(positions[2]));
                if !pa.is_finite() || !pb.is_finite() || !pc.is_finite() {
                    continue;
                }
                let geometric = crate::scene::triangle_normal(pa, pb, pc).unwrap_or(Vec3::Y);
                let mut vertices = [Vertex3D::default(); 3];
                for i in 0..3 {
                    let corner = &corners[i];
                    let normal = corner
                        .normal
                        .and_then(|index| mesh.normals.get(index as usize))
                        .map(|normal| {
                            normal_matrix
                                .mul_vec3(Vec3::from_array(*normal))
                                .normalize_or(geometric)
                        })
                        .unwrap_or(geometric);
                    let uv = corner
                        .uv
                        .and_then(|index| mesh.uvs.get(index as usize))
                        .copied()
                        .unwrap_or([0.0, 0.0]);
                    let position = [pa, pb, pc][i];
                    vertices[i] = Vertex3D {
                        pos: [position.x as f32, position.y as f32, position.z as f32],
                        normal: [normal.x as f32, normal.y as f32, normal.z as f32],
                        uv,
                        color: corner.color,
                    };
                }
                groups
                    .entry(material)
                    .or_default()
                    .triangle(vertices[0], vertices[1], vertices[2]);
            }
            let mut groups: Vec<(Option<u32>, MeshAssembler)> = groups.into_iter().collect();
            groups.sort_unstable_by_key(|(material, _)| *material);
            for (material, assembler) in groups {
                if assembler.vertices.is_empty() {
                    continue;
                }
                let first_vertex = self.scene.vertices.len() as u32;
                let first_index = self.scene.triangle_indices.len() as u32;
                self.scene.vertices.extend_from_slice(&assembler.vertices);
                self.scene
                    .triangle_indices
                    .extend(assembler.indices.iter().map(|i| i + first_vertex));
                let part = MeshPart {
                    first_index,
                    index_count: assembler.indices.len() as u32,
                    base_vertex: 0,
                    topology: Topology::Triangles,
                    material,
                    node,
                };
                self.push_part(node, part)?;
            }
            self.check_counts()?;
        }

        if !mesh.lines.is_empty() {
            let mut assembler = MeshAssembler::new();
            let normal_matrix = transform.normal_matrix();
            let _ = normal_matrix;
            for segment in &mesh.lines {
                let a = corner_vertex(mesh, &segment[0], transform);
                let b = corner_vertex(mesh, &segment[1], transform);
                let (Some(a), Some(b)) = (a, b) else {
                    continue;
                };
                let ia = assembler.vertex(a);
                let ib = assembler.vertex(b);
                assembler.indices.extend_from_slice(&[ia, ib]);
            }
            if !assembler.vertices.is_empty() {
                let material = self.style_material(fs, inherited_style, budget)?;
                let first_vertex = self.scene.vertices.len() as u32;
                let first_index = self.scene.line_indices.len() as u32;
                self.scene.vertices.extend_from_slice(&assembler.vertices);
                self.scene
                    .line_indices
                    .extend(assembler.indices.iter().map(|i| i + first_vertex));
                let part = MeshPart {
                    first_index,
                    index_count: assembler.indices.len() as u32,
                    base_vertex: 0,
                    topology: Topology::Lines,
                    material,
                    node,
                };
                self.push_part(node, part)?;
            }
            self.check_counts()?;
        }
        Ok(())
    }

    fn push_part(&mut self, node: u32, part: MeshPart) -> Result<()> {
        if self.scene.parts.len() as u32 >= self.limits.max_parts {
            return Err(Error::limit("PRC part count"));
        }
        let index = self.scene.parts.len() as u32;
        self.scene.parts.push(part);
        if let Some(node) = self.scene.nodes.get_mut(node as usize) {
            node.parts.push(index);
            node.kind = NodeKind::Model;
        }
        Ok(())
    }

    fn check_counts(&self) -> Result<()> {
        if self.scene.vertices.len() as u64 > self.limits.max_vertices {
            return Err(Error::limit("PRC vertex count"));
        }
        if (self.scene.triangle_indices.len() / 3) as u64 > self.limits.max_triangles {
            return Err(Error::limit("PRC triangle count"));
        }
        if self.scene.triangle_indices.len() as u64 > self.limits.max_indices {
            return Err(Error::limit("PRC index count"));
        }
        Ok(())
    }

    fn style_material(
        &mut self,
        fs: usize,
        style: Option<u32>,
        budget: &mut Budget<'_>,
    ) -> Result<Option<u32>> {
        let Some(wire) = style else {
            return Ok(None);
        };
        if let Some(cached) = self.material_cache.get(&(fs, wire)) {
            return Ok(*cached);
        }
        let Some(globals) = self.globals.get(fs) else {
            return Ok(None);
        };
        let Some(style) = globals.styles.get(wire as usize) else {
            return Ok(None);
        };
        if self.scene.materials.len() as u32 >= self.limits.max_materials {
            return Err(Error::limit("PRC material count"));
        }
        let mut material = Material::default();
        match style.paint {
            globals::Paint::Color(color) => {
                material.diffuse = color;
                material.ambient = [color[0] * 0.75, color[1] * 0.75, color[2] * 0.75];
            }
            globals::Paint::Material(index) => {
                if let Some(entry) = globals.materials.get(index) {
                    let base = entry
                        .base
                        .and_then(|base| globals.materials.get(base))
                        .unwrap_or(entry);
                    material.ambient = base.ambient;
                    material.diffuse = [
                        base.diffuse[0],
                        base.diffuse[1],
                        base.diffuse[2],
                        alpha_of(base.alphas[1]),
                    ];
                    material.specular = base.specular;
                    material.emissive = base.emissive;
                    material.shininess = base.shininess.clamp(1.0, 256.0) as f32;
                    material.opacity = alpha_of(base.alphas[1]);
                    material.texture = entry
                        .texture
                        .and_then(|texture| self.texture(fs, texture, budget));
                }
            }
        }
        if let Some(transparency) = style.transparency {
            material.opacity *= f32::from(transparency) / 255.0;
            material.diffuse[3] = material.opacity;
        }
        material.unlit = style.rendering & 0x8 != 0;
        let index = self.scene.materials.len() as u32;
        self.scene.materials.push(material);
        let result = Some(index);
        self.material_cache.insert((fs, wire), result);
        Ok(result)
    }

    fn texture(&mut self, fs: usize, texture: usize, budget: &mut Budget<'_>) -> Option<u32> {
        if let Some(cached) = self.texture_cache.get(&(fs, texture)) {
            return *cached;
        }
        let globals = self.globals.get(fs)?;
        let definition = globals.textures.get(texture)?;
        let picture = definition
            .picture
            .and_then(|index| globals.pictures.get(index))?;
        let data = picture.data.as_ref()?;
        if self.scene.textures.len() as u32 >= self.limits.max_textures {
            self.texture_cache.insert((fs, texture), None);
            return None;
        }
        if data.encoded.len() as u64 > self.limits.max_texture_encoded
            || budget.charge_bytes(data.encoded.len() as u64).is_err()
        {
            self.texture_cache.insert((fs, texture), None);
            return None;
        }
        let index = self.scene.textures.len() as u32;
        self.scene.textures.push(TextureData {
            name: data.name.clone(),
            width: data.width,
            height: data.height,
            image_type: data.image_type,
            encoded: data.encoded.clone(),
            expected_bytes: data.expected_bytes,
        });
        self.texture_cache.insert((fs, texture), Some(index));
        Some(index)
    }
}

fn corner_vertex(mesh: &tess::Mesh, corner: &tess::Corner, transform: Mat4) -> Option<Vertex3D> {
    let position = mesh.positions.get(corner.pos as usize)?;
    let point = transform.transform_point(Vec3::from_array(*position));
    if !point.is_finite() {
        return None;
    }
    Some(Vertex3D {
        pos: [point.x as f32, point.y as f32, point.z as f32],
        normal: [0.0, 1.0, 0.0],
        uv: corner
            .uv
            .and_then(|index| mesh.uvs.get(index as usize))
            .copied()
            .unwrap_or([0.0, 0.0]),
        color: corner.color,
    })
}

fn alpha_of(value: f64) -> f32 {
    if !value.is_finite() || value <= 0.0 {
        1.0
    } else {
        value.min(1.0) as f32
    }
}

fn world_bounds(scene: &Scene, limits: &Limits, budget: &mut Budget<'_>) -> Result<Bounds> {
    let mut aabb = Aabb::EMPTY;
    for part in &scene.parts {
        let Some(node) = scene.nodes.get(part.node as usize) else {
            continue;
        };
        let (buffer, stride) = match part.topology {
            Topology::Triangles => (&scene.triangle_indices, 3usize),
            Topology::Lines => (&scene.line_indices, 2),
            Topology::Points => (&scene.point_indices, 1),
        };
        let start = part.first_index as usize;
        let end = start
            .saturating_add(part.index_count as usize)
            .min(buffer.len());
        for &index in &buffer[start..end] {
            if let Some(vertex) = scene.vertices.get(index as usize) {
                let point = Vec3::new(
                    vertex.pos[0] as f64,
                    vertex.pos[1] as f64,
                    vertex.pos[2] as f64,
                );
                aabb.add_point(node.world.transform_point(point));
            }
        }
        let _ = stride;
        budget.tick_ops(1)?;
        if aabb.radius() > 1e12 {
            return Err(Error::limit("PRC scene bounds"));
        }
    }
    let _ = limits;
    Ok(Bounds::from_aabb(aabb))
}
