//! The decoded scene: a flat, GPU-ready IR shared by the CPU rasteriser, the
//! wgpu renderer, the mobile FFI and the CLI.
//!
//! Geometry is one immutable vertex buffer with triangle, line and point index
//! buffers; node transforms stay on the nodes (instancing does not duplicate
//! vertices). `Vertex3D` is exactly 36 bytes with no padding, so
//! `bytemuck::cast_slice` uploads it with no copy on every backend.

use crate::budget::Limits;
use crate::camera::Projection;
use crate::error::{Error, Result};
use crate::math::{Mat3, Mat4, Vec3};
use bytemuck::{Pod, Zeroable};
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::atomic::{AtomicUsize, Ordering};

/// One vertex, 36 bytes, no padding. Positions and normals are `f32` in the
/// node's object space; the viewer subtracts the eye from each node's
/// translation, so a kilometre-scale model keeps sub-millimetre precision.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Vertex3D {
    /// Position.
    pub pos: [f32; 3],
    /// Unit normal.
    pub normal: [f32; 3],
    /// Texture coordinate 0.
    pub uv: [f32; 2],
    /// Straight (non-premultiplied) sRGB RGBA.
    pub color: [u8; 4],
}

const _: () = assert!(core::mem::size_of::<Vertex3D>() == 36);
const _: () = assert!(core::mem::align_of::<Vertex3D>() == 4);

/// The primitive a part draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Topology {
    /// Triangle list, three indices per triangle.
    Triangles,
    /// Line list, two indices per segment.
    Lines,
    /// Point list, one index per point.
    Points,
}

/// A drawable range in one of the scene's index buffers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeshPart {
    /// First index in the buffer selected by [`Self::topology`].
    pub first_index: u32,
    /// Number of indices.
    pub index_count: u32,
    /// Added to every index (always 0 in this decoder; kept for importers that
    /// share a vertex pool and use signed base offsets).
    pub base_vertex: i32,
    /// What the range draws.
    pub topology: Topology,
    /// Index into [`Scene::materials`], if any.
    pub material: Option<u32>,
    /// Index into [`Scene::nodes`].
    pub node: u32,
}

/// A surface material resolved from the U3D shader/material chain.
#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    /// Name in the file.
    pub name: String,
    /// RGBA diffuse, 0..1.
    pub diffuse: [f32; 4],
    /// RGB ambient.
    pub ambient: [f32; 3],
    /// RGB specular.
    pub specular: [f32; 3],
    /// RGB emissive.
    pub emissive: [f32; 3],
    /// Phong exponent (U3D reflectivity × 128).
    pub shininess: f32,
    /// Alpha, 0..1 (U3D material opacity).
    pub opacity: f32,
    /// Index into [`Scene::textures`].
    pub texture: Option<u32>,
    /// Use only the base colour (the shader has lighting disabled).
    pub unlit: bool,
}

impl Default for Material {
    fn default() -> Self {
        Self {
            name: String::new(),
            diffuse: [0.7, 0.7, 0.7, 1.0],
            ambient: [0.75, 0.75, 0.75],
            specular: [0.0, 0.0, 0.0],
            emissive: [0.0, 0.0, 0.0],
            shininess: 0.0,
            opacity: 1.0,
            texture: None,
            unlit: false,
        }
    }
}

/// A texture, stored as the encoded PNG/JPEG file the U3D stream carried.
/// Decoding is lazy: a scene opens without touching image bytes, and the first
/// draw pays for the pixels it needs.
#[derive(Clone, Debug, PartialEq)]
pub struct TextureData {
    /// Name in the file.
    pub name: String,
    /// Declared width.
    pub width: u32,
    /// Declared height.
    pub height: u32,
    /// U3D texture image type (0x0E RGB, 0x0F RGBA, ...).
    pub image_type: u8,
    /// Complete encoded PNG/JPEG bytes (continuations concatenated).
    pub encoded: Vec<u8>,
    /// The byte count the declaration asked for, when it was embedded.
    pub expected_bytes: Option<u64>,
}

/// A decoded RGBA8 image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextureImage {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Row-major RGBA8, `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

impl TextureData {
    /// Decode the encoded image to RGBA8, checking the dimensions before any
    /// pixel allocation. A file may declare one size and carry another; the
    /// encoded header is authoritative, and the declared size is a hint.
    pub fn decode_rgba8(&self, limits: &Limits) -> Result<TextureImage> {
        if self.encoded.is_empty() {
            return Err(Error::invalid("texture has no image data"));
        }
        let image = if self
            .encoded
            .starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
        {
            decode_png(&self.encoded, limits)?
        } else if self.encoded.starts_with(&[0xFF, 0xD8]) {
            decode_jpeg(&self.encoded, limits)?
        } else {
            return Err(Error::unsupported("texture codec"));
        };
        let pixels = u64::from(image.width) * u64::from(image.height);
        if image.width == 0
            || image.height == 0
            || image.width > limits.max_texture_dim
            || image.height > limits.max_texture_dim
            || pixels > limits.max_texture_pixels
            || pixels.saturating_mul(4) > limits.max_texture_bytes
        {
            return Err(Error::limit("texture dimensions"));
        }
        Ok(image)
    }
}

fn check_texture_dims(width: u32, height: u32, limits: &Limits) -> Result<()> {
    let pixels = u64::from(width) * u64::from(height);
    if width == 0
        || height == 0
        || width > limits.max_texture_dim
        || height > limits.max_texture_dim
        || pixels > limits.max_texture_pixels
        || pixels.saturating_mul(4) > limits.max_texture_bytes
    {
        return Err(Error::limit("texture dimensions"));
    }
    Ok(())
}

fn decode_png(bytes: &[u8], limits: &Limits) -> Result<TextureImage> {
    use std::io::Cursor;

    if bytes.len() < 8 {
        return Err(Error::invalid("PNG signature"));
    }
    // IHDR is the first chunk: 8 signature + 4 length + 4 type + 13 data.
    if bytes.len() < 33 || &bytes[12..16] != b"IHDR" {
        return Err(Error::invalid("PNG header"));
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
    check_texture_dims(width, height, limits)?;

    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(bytes),
        png::Limits {
            // Keep a small scratch floor for the PNG crate's inflate/row state
            // when decoding a small image near the end of the scene's aggregate
            // texture budget; check_texture_dims and output_buffer_size above
            // and below enforce the exact remaining limits.max_texture_bytes.
            bytes: limits
                .max_texture_bytes
                .max(128 * 1024)
                .min(usize::MAX as u64) as usize,
        },
    );
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder
        .read_info()
        .map_err(|_| Error::invalid("PNG stream"))?;
    let info = reader.info();
    if info.width != width || info.height != height {
        return Err(Error::invalid("PNG dimensions disagree with IHDR"));
    }
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| Error::limit("PNG output size"))?;
    if size > (limits.max_texture_bytes.min(usize::MAX as u64) as usize) {
        return Err(Error::limit("PNG output size"));
    }
    let mut buf = vec![0u8; size];
    let frame = reader
        .next_frame(&mut buf)
        .map_err(|_| Error::invalid("PNG data"))?;
    let data = &buf[..frame.buffer_size()];
    let color = frame.color_type;
    let pixels = (width as usize) * (height as usize);
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(pixels.saturating_mul(4))
        .map_err(|_| Error::limit("texture allocation"))?;
    match color {
        png::ColorType::Rgba => rgba.extend_from_slice(data),
        png::ColorType::Rgb => {
            for px in data.as_chunks::<3>().0 {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for px in data.as_chunks::<2>().0 {
                rgba.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
        }
        png::ColorType::Grayscale => {
            for &g in data {
                rgba.extend_from_slice(&[g, g, g, 255]);
            }
        }
        png::ColorType::Indexed => {
            return Err(Error::unsupported("indexed PNG without expansion"));
        }
    }
    if rgba.len() != pixels * 4 {
        return Err(Error::invalid("PNG pixel count"));
    }
    Ok(TextureImage {
        width,
        height,
        rgba,
    })
}

fn decode_jpeg(bytes: &[u8], limits: &Limits) -> Result<TextureImage> {
    let mut decoder = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(bytes));
    decoder
        .decode_headers()
        .map_err(|_| Error::invalid("JPEG header"))?;
    let info = decoder
        .info()
        .ok_or_else(|| Error::invalid("JPEG header"))?;
    let (width, height) = (u32::from(info.width), u32::from(info.height));
    check_texture_dims(width, height, limits)?;
    let pixels = decoder.decode().map_err(|_| Error::invalid("JPEG data"))?;
    let expected = (width as usize) * (height as usize) * 3;
    let rgba = if pixels.len() == expected {
        let mut out = Vec::new();
        out.try_reserve_exact((width as usize) * (height as usize) * 4)
            .map_err(|_| Error::limit("texture allocation"))?;
        for px in pixels.as_chunks::<3>().0 {
            out.extend_from_slice(&[px[0], px[1], px[2], 255]);
        }
        out
    } else if pixels.len() == (width as usize) * (height as usize) {
        let mut out = Vec::new();
        out.try_reserve_exact(pixels.len() * 4)
            .map_err(|_| Error::limit("texture allocation"))?;
        for &g in &pixels {
            out.extend_from_slice(&[g, g, g, 255]);
        }
        out
    } else {
        return Err(Error::invalid("JPEG pixel count"));
    };
    Ok(TextureImage {
        width,
        height,
        rgba,
    })
}

/// What kind of scene-graph node this was in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    /// A group (no geometry of its own).
    Group,
    /// A model node that instances one model resource.
    Model,
    /// A light node.
    Light,
    /// A view node (an embedded camera).
    View,
}

/// One node instance, in depth-first order with `parent < index`.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    /// U3D Node block name (UTF-8); the key PDF `/N` matches.
    pub name: String,
    /// Parent instance, or `None` for a root.
    pub parent: Option<u32>,
    /// Local-to-parent transform.
    pub local: Mat4,
    /// Cached base world transform.
    pub world: Mat4,
    /// Inverse-transpose of `world`'s rotation, for normals.
    pub normal_matrix: Mat3,
    /// Authored visibility (model visibility is reduced to on/off here).
    pub visible: bool,
    /// Authored opacity, 0..1.
    pub opacity: f32,
    /// Parts instanced by this node.
    pub parts: Vec<u32>,
    /// The node type.
    pub kind: NodeKind,
}

/// An embedded camera from a U3D View node.
#[derive(Clone, Debug, PartialEq)]
pub struct EmbeddedView {
    /// Node name.
    pub name: String,
    /// View resource name.
    pub resource: String,
    /// Camera-to-world in the U3D scene's space, as the 12-number PDF form
    /// (camera right, up, forward, eye).
    pub c2w: [f64; 12],
    /// Near clip.
    pub near: f32,
    /// Far clip.
    pub far: f32,
    /// Projection from the view node, if it had one.
    pub projection: Option<Projection>,
}

/// A light from a U3D Light node and its resource.
#[derive(Clone, Debug, PartialEq)]
pub struct LightInfo {
    /// Light resource name.
    pub name: String,
    /// 0 ambient, 1 directional, 2 point, 3 spot.
    pub kind: u8,
    /// RGBA (alpha reserved).
    pub color: [f32; 4],
    /// Attenuation constant, linear, quadratic.
    pub attenuation: [f32; 3],
    /// Cone angle in degrees (a U3D gap: exporters use degrees).
    pub spot_angle: f32,
    /// Multiplier.
    pub intensity: f32,
    /// World position from the node.
    pub position: Vec3,
    /// World direction from the node (local +Z for directional/spot; a U3D gap).
    pub direction: Vec3,
}

/// Scene bounds plus the recentring offset used to keep `f32` vertex positions
/// precise at kilometre scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    /// Minimum corner.
    pub min: Vec3,
    /// Maximum corner.
    pub max: Vec3,
    /// Centre.
    pub center: Vec3,
    /// Half the diagonal: the radius of a sphere containing the box at any
    /// orientation, which is what auto-fit sizes the camera against.
    pub radius: f64,
    /// Centre subtracted from world coordinates by a renderer that wants
    /// origin-centred geometry; 0 for a scene that fits in `f32` comfortably.
    pub origin_offset: Vec3,
}

impl Default for Bounds {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl Bounds {
    /// An empty box.
    pub const EMPTY: Self = Self {
        min: Vec3::ZERO,
        max: Vec3::ZERO,
        center: Vec3::ZERO,
        radius: 0.0,
        origin_offset: Vec3::ZERO,
    };

    /// Bounds from an AABB.
    pub fn from_aabb(aabb: crate::math::Aabb) -> Self {
        if aabb.is_empty() {
            return Self::EMPTY;
        }
        let center = aabb.center();
        Self {
            min: aabb.min,
            max: aabb.max,
            center,
            radius: aabb.radius().max(1e-6),
            origin_offset: center,
        }
    }

    /// A conservative sphere radius, never zero (auto-fit never divides by it).
    pub fn safe_radius(self) -> f64 {
        if self.radius.is_finite() && self.radius > 1e-9 {
            self.radius
        } else {
            1.0
        }
    }
}

/// The public scene. Creating one increments [`live_scenes`]; dropping it
/// decrements, so a leak tests catch (and the FFI can assert) is visible.
pub struct Scene {
    /// Vertices for every mesh in the scene.
    pub vertices: Vec<Vertex3D>,
    /// Triangle list.
    pub triangle_indices: Vec<u32>,
    /// Deduplicated triangle edges (wireframe).
    pub edge_indices: Vec<u32>,
    /// Triangle edges that are boundaries or crease edges (dihedral ≥ 30°).
    pub crease_indices: Vec<u32>,
    /// Line list.
    pub line_indices: Vec<u32>,
    /// Point list.
    pub point_indices: Vec<u32>,
    /// Drawable ranges.
    pub parts: Vec<MeshPart>,
    /// Materials.
    pub materials: Vec<Material>,
    /// Textures (encoded).
    pub textures: Vec<TextureData>,
    /// Flat depth-first node instances.
    pub nodes: Vec<Node>,
    /// Embedded cameras from U3D View nodes.
    pub views: Vec<EmbeddedView>,
    /// Lights from U3D Light nodes.
    pub lights: Vec<LightInfo>,
    /// Bounds of the world-space scene.
    pub bounds: Bounds,
    /// Metres per file unit (1.0 when the file does not define units).
    pub units: f64,
    /// Non-fatal repairs and skipped features.
    pub warnings: Vec<String>,
    /// The decode limits profile, propagated to Viewer3D texture decoding so
    /// mobile/test profiles keep their own resident texture cap.
    limits: Limits,
}

static LIVE_SCENES: AtomicUsize = AtomicUsize::new(0);

/// Scenes currently alive in this process. Used by tests and by the mobile FFI's
/// leak guards.
pub fn live_scenes() -> usize {
    LIVE_SCENES.load(Ordering::SeqCst)
}

impl Scene {
    pub(crate) fn with_limits(limits: Limits) -> Self {
        LIVE_SCENES.fetch_add(1, Ordering::SeqCst);
        Self {
            vertices: Vec::new(),
            triangle_indices: Vec::new(),
            edge_indices: Vec::new(),
            crease_indices: Vec::new(),
            line_indices: Vec::new(),
            point_indices: Vec::new(),
            parts: Vec::new(),
            materials: Vec::new(),
            textures: Vec::new(),
            nodes: Vec::new(),
            views: Vec::new(),
            lights: Vec::new(),
            bounds: Bounds::EMPTY,
            units: 1.0,
            warnings: Vec::new(),
            limits,
        }
    }

    /// The `Limits` profile this scene was decoded under.
    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Rebuild the deduplicated edge and crease lists from the triangle list.
    pub fn rebuild_edges(&mut self) {
        let (edges, creases) = edges_from_triangles(&self.triangle_indices, &self.vertices);
        self.edge_indices = edges;
        self.crease_indices = creases;
    }

    /// Total vertices.
    pub fn vertex_count(&self) -> usize {
        self.vertices.len()
    }

    /// Total triangles.
    pub fn triangle_count(&self) -> usize {
        self.triangle_indices.len() / 3
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        LIVE_SCENES.fetch_sub(1, Ordering::SeqCst);
    }
}

impl core::fmt::Debug for Scene {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Scene")
            .field("vertices", &self.vertices.len())
            .field("triangles", &self.triangle_indices.len())
            .field("parts", &self.parts.len())
            .field("materials", &self.materials.len())
            .field("textures", &self.textures.len())
            .field("nodes", &self.nodes.len())
            .field("bounds", &self.bounds)
            .finish()
    }
}

/// Geometry assembled before it is committed to a [`Scene`].
#[derive(Debug, Default)]
pub struct MeshAssembler {
    /// Vertices.
    pub vertices: Vec<Vertex3D>,
    /// Indices, three per triangle.
    pub indices: Vec<u32>,
    map: FxHashMap<VertexKey, u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct VertexKey([u32; 9]);

impl VertexKey {
    fn of(v: &Vertex3D) -> Self {
        let mut k = [0u32; 9];
        k[0] = v.pos[0].to_bits();
        k[1] = v.pos[1].to_bits();
        k[2] = v.pos[2].to_bits();
        k[3] = v.normal[0].to_bits();
        k[4] = v.normal[1].to_bits();
        k[5] = v.normal[2].to_bits();
        k[6] = v.uv[0].to_bits();
        k[7] = v.uv[1].to_bits();
        k[8] = u32::from_le_bytes(v.color);
        Self(k)
    }
}

impl MeshAssembler {
    /// A fresh assembler.
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert a vertex or return the existing identical one.
    pub fn vertex(&mut self, v: Vertex3D) -> u32 {
        let key = VertexKey::of(&v);
        if let Some(&i) = self.map.get(&key) {
            return i;
        }
        let i = self.vertices.len() as u32;
        self.vertices.push(v);
        self.map.insert(key, i);
        i
    }

    /// Add a triangle, returning its three indices.
    pub fn triangle(&mut self, a: Vertex3D, b: Vertex3D, c: Vertex3D) -> [u32; 3] {
        let ia = self.vertex(a);
        let ib = self.vertex(b);
        let ic = self.vertex(c);
        self.indices.extend_from_slice(&[ia, ib, ic]);
        [ia, ib, ic]
    }
}

/// The unit normal of a triangle, or `None` when it is degenerate.
pub fn triangle_normal(a: Vec3, b: Vec3, c: Vec3) -> Option<Vec3> {
    (b - a).cross(c - a).try_normalize()
}

/// Deduplicated edges (two indices per edge) and the boundary/crease subset.
/// Two triangles sharing an edge and meeting at less than 30° are smooth; a
/// boundary edge is always a crease.
pub fn edges_from_triangles(indices: &[u32], vertices: &[Vertex3D]) -> (Vec<u32>, Vec<u32>) {
    // Weld by position bits, not by index: the vertex buffer duplicates a
    // corner per face (flat normals), but a wireframe must share the edge where
    // two faces meet at the same two positions.
    let mut all: Vec<(u32, u32)> = Vec::new();
    let mut seen: FxHashSet<([u32; 3], [u32; 3])> = FxHashSet::default();
    // Position edge -> (first face normal, boundary or crease, face count).
    type PosEdge = ([u32; 3], [u32; 3]);
    type EdgeInfo = (Vec3, bool, u32);
    let mut face_edges: FxHashMap<PosEdge, EdgeInfo> = FxHashMap::default();
    let cos_crease = 30.0f64.to_radians().cos();

    for tri in indices.as_chunks::<3>().0 {
        let (a, b, c) = (tri[0], tri[1], tri[2]);
        let (Some(va), Some(vb), Some(vc)) = (
            vertices.get(a as usize),
            vertices.get(b as usize),
            vertices.get(c as usize),
        ) else {
            continue;
        };
        let pa = Vec3::new(va.pos[0] as f64, va.pos[1] as f64, va.pos[2] as f64);
        let pb = Vec3::new(vb.pos[0] as f64, vb.pos[1] as f64, vb.pos[2] as f64);
        let pc = Vec3::new(vc.pos[0] as f64, vc.pos[1] as f64, vc.pos[2] as f64);
        let normal = triangle_normal(pa, pb, pc).unwrap_or(Vec3::Z);
        let corners = [a, b, c];
        for i in 0..3 {
            let (x, y) = (corners[i], corners[(i + 1) % 3]);
            let (Some(vx), Some(vy)) = (vertices.get(x as usize), vertices.get(y as usize)) else {
                continue;
            };
            let px = [
                vx.pos[0].to_bits(),
                vx.pos[1].to_bits(),
                vx.pos[2].to_bits(),
            ];
            let py = [
                vy.pos[0].to_bits(),
                vy.pos[1].to_bits(),
                vy.pos[2].to_bits(),
            ];
            let key = if px <= py { (px, py) } else { (py, px) };
            if seen.insert(key) {
                all.push((x, y));
            }
            match face_edges.get_mut(&key) {
                None => {
                    face_edges.insert(key, (normal, false, 1));
                }
                Some((first, crease, count)) => {
                    *count = count.saturating_add(1);
                    if !*crease && first.dot(normal) < cos_crease {
                        *crease = true;
                    }
                }
            }
        }
    }

    let mut edges = Vec::with_capacity(all.len() * 2);
    let mut creases = Vec::new();
    for (a, b) in all {
        edges.push(a);
        edges.push(b);
        if face_edges
            .get(&edge_key(vertices, a, b))
            .is_some_and(|(_, crease, count)| *crease || *count == 1)
        {
            creases.push(a);
            creases.push(b);
        }
    }
    (edges, creases)
}

fn edge_key(vertices: &[Vertex3D], a: u32, b: u32) -> ([u32; 3], [u32; 3]) {
    let key = |i: u32| {
        vertices.get(i as usize).map_or([0; 3], |v| {
            [v.pos[0].to_bits(), v.pos[1].to_bits(), v.pos[2].to_bits()]
        })
    };
    let (pa, pb) = (key(a), key(b));
    if pa <= pb { (pa, pb) } else { (pb, pa) }
}

/// Append `src` vertices to `dst`, returning the index offset.
pub fn append_vertices(dst: &mut Vec<Vertex3D>, src: &[Vertex3D]) -> u32 {
    let offset = dst.len() as u32;
    dst.extend_from_slice(src);
    offset
}

/// Append global indices, adding `offset` to each.
pub fn append_indices(dst: &mut Vec<u32>, src: &[u32], offset: u32) {
    dst.extend(src.iter().map(|i| i.saturating_add(offset)));
}
