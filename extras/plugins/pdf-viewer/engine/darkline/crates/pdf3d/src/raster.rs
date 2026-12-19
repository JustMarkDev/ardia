//! A compact, deterministic CPU Z-buffer rasteriser.
//!
//! It is the poster fallback (missing `/AP /N`, print, GPU off) and the reference
//! for pixel hashes across x86_64, arm64 and wasm32. Geometry goes through one
//! near-plane and cross-section clip, then an integer edge-function scan; the
//! only floating-point op that may round differently is `sqrt`, which IEEE-754
//! requires to be correctly rounded.
//!
//! Trade-offs kept deliberately: per-triangle painter order for transparency
//! (not OIT), bilinear textures without mipmaps, and no cross-section caps.

use crate::clip::CrossSection;
use crate::error::{Error, Result};
use crate::lighting::RenderMode;
use crate::math::{Mat4, Vec3};
use crate::raster_tables::{LINEAR_TO_SRGB8, SRGB_TO_LINEAR};
use crate::scene::{Material, Scene, TextureImage, Topology, Vertex3D};
use crate::viewer::Viewer3D;
use rustc_hash::FxHashSet;

/// The byte order written to the caller's buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    /// Straight RGBA8.
    Rgba8,
    /// RGB with an unused byte set to 255.
    Rgbx8,
    /// BGR with an unused byte set to 255.
    Bgrx8,
}

/// What one render covered, for logs and hash checks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderStats {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Pixels covered by at least one primitive.
    pub covered_pixels: u32,
    /// Triangles dropped as degenerate, clipped away or non-finite.
    pub dropped_triangles: u32,
    /// Depth samples that were NaN or infinite.
    pub non_finite_depth: u32,
    /// FNV-1a hash of the written bytes.
    pub hash: u64,
}

const MAX_DIM: u32 = 4096;

/// Rasterise the viewer's scene into `out`.
pub fn rasterize(
    viewer: &mut Viewer3D,
    width: u32,
    height: u32,
    format: PixelFormat,
    out: &mut [u8],
    stride: usize,
    cancel: Option<&dyn Fn() -> bool>,
) -> Result<RenderStats> {
    if width == 0 || height == 0 {
        return Err(Error::invalid("raster size"));
    }
    if width > MAX_DIM || height > MAX_DIM {
        return Err(Error::limit("raster size"));
    }
    let row = (width as usize)
        .checked_mul(4)
        .ok_or_else(|| Error::limit("raster stride"))?;
    if stride < row {
        return Err(Error::invalid("raster stride"));
    }
    let needed = stride
        .checked_mul(height as usize - 1)
        .and_then(|n| n.checked_add(row))
        .ok_or_else(|| Error::limit("raster buffer"))?;
    if out.len() < needed {
        return Err(Error::invalid("raster buffer"));
    }
    if let Some(cancel) = cancel
        && cancel()
    {
        return Err(Error::Cancelled);
    }

    viewer.set_viewport(f64::from(width), f64::from(height));
    let scene = viewer.scene().clone();
    let mode = viewer.render_mode();
    let mut batches = viewer.draw_batches();
    let camera = viewer.camera().clone();
    if mode.transparent() {
        let forward = camera.forward();
        batches.sort_unstable_by(|a, b| {
            let da = a.model_rel.translation_of().dot(forward);
            let db = b.model_rel.translation_of().dot(forward);
            db.partial_cmp(&da)
                .unwrap_or(core::cmp::Ordering::Equal)
                .then_with(|| a.sort_key.cmp(&b.sort_key))
        });
    }
    let projection = camera.projection_matrix(width as f64 / height as f64, &scene.bounds);
    let view = camera.view_rotation();
    let perspective = matches!(
        camera.projection,
        crate::camera::Projection::Perspective { .. }
    );
    let near = camera
        .near_far(width as f64 / height as f64, &scene.bounds, camera.clipping)
        .0;
    // Model matrices are camera-relative (the eye is folded out of every
    // translation), so a world-space /SA plane needs the eye term restored.
    let mut sections = viewer.cross_sections().to_vec();
    let eye = camera.eye();
    for section in &mut sections {
        section.offset += section.normal.dot(eye);
    }
    let uniforms = viewer.frame_uniforms();
    let mut lights: Vec<(Vec3, Vec3)> = Vec::new();
    for light in uniforms.lights.iter().take(uniforms.light_count as usize) {
        lights.push((
            Vec3::new(
                f64::from(light.direction[0]),
                f64::from(light.direction[1]),
                f64::from(light.direction[2]),
            ),
            Vec3::new(
                f64::from(light.color[0]),
                f64::from(light.color[1]),
                f64::from(light.color[2]),
            ),
        ));
    }
    let mut ambient = Vec3::new(
        f64::from(uniforms.ambient[0]),
        f64::from(uniforms.ambient[1]),
        f64::from(uniforms.ambient[2]),
    );
    if lights.is_empty() && ambient.length_sq() < 1e-12 {
        if viewer.lighting() == crate::lighting::LightingScheme::None {
            ambient = Vec3::ZERO;
        } else {
            ambient = Vec3::new(0.1, 0.1, 0.1);
            lights.push((camera.forward(), Vec3::new(0.8, 0.8, 0.9)));
        }
    }

    let background = viewer.background();
    let alpha = viewer.background_alpha();
    let unlit = viewer.lighting() == crate::lighting::LightingScheme::None
        || mode == RenderMode::Illustration;
    let bg = [
        srgb(background[0]),
        srgb(background[1]),
        srgb(background[2]),
    ];

    // Decode needed textures in deterministic material order and honour
    // cancellation before each decode so an interrupted poster render stops
    // before decoding further images.
    let mut needed_textures = Vec::new();
    let mut seen_textures = FxHashSet::default();
    for material in &scene.materials {
        if let Some(index) = material.texture
            && seen_textures.insert(index)
        {
            needed_textures.push(index);
        }
    }
    for index in needed_textures {
        if let Some(cancel) = cancel
            && cancel()
        {
            return Err(Error::Cancelled);
        }
        viewer.decode_texture(index);
    }
    let mut textures: Vec<Option<&TextureImage>> = Vec::with_capacity(scene.textures.len());
    for index in 0..scene.textures.len() {
        textures.push(viewer.texture_image(index as u32));
    }

    let mut frame = Frame::new(
        width,
        height,
        [bg[0] as f32, bg[1] as f32, bg[2] as f32],
        alpha,
    );

    let mut stats = RenderStats {
        width,
        height,
        ..RenderStats::default()
    };

    let needs_depth = mode == RenderMode::HiddenWireframe;
    if needs_depth {
        for batch in &batches {
            if batch.topology != Topology::Triangles {
                continue;
            }
            let material = batch
                .material
                .and_then(|index| scene.materials.get(index as usize));
            let opacity = batch.opacity;
            draw_batch(
                &mut frame,
                &scene,
                batch,
                &projection,
                &view,
                &sections,
                near,
                perspective,
                width,
                height,
                material,
                &textures,
                &lights,
                ambient,
                unlit,
                mode,
                false,
                true,
                opacity,
                cancel,
                &mut stats,
            )?;
        }
    }

    let bound_boxes = mode.bounding_boxes();
    if !bound_boxes {
        for batch in &batches {
            let material = batch
                .material
                .and_then(|index| scene.materials.get(index as usize));
            if batch.topology == Topology::Triangles && mode.faces() {
                draw_batch(
                    &mut frame,
                    &scene,
                    batch,
                    &projection,
                    &view,
                    &sections,
                    near,
                    perspective,
                    width,
                    height,
                    material,
                    &textures,
                    &lights,
                    ambient,
                    unlit,
                    mode,
                    !mode.transparent(),
                    false,
                    batch.opacity,
                    cancel,
                    &mut stats,
                )?;
            } else if batch.topology == Topology::Lines {
                draw_lines(
                    &mut frame,
                    &scene,
                    batch,
                    &projection,
                    &view,
                    near,
                    perspective,
                    width,
                    height,
                    material,
                    &lights,
                    ambient,
                    mode,
                    cancel,
                    &mut stats,
                )?;
            }
        }
    }

    if mode.edges() || bound_boxes {
        for batch in &batches {
            if bound_boxes {
                draw_boxes(
                    &mut frame,
                    &scene,
                    batch,
                    &projection,
                    &view,
                    near,
                    perspective,
                    width,
                    height,
                    mode,
                    cancel,
                    &mut stats,
                )?;
            } else if batch.topology == Topology::Triangles {
                draw_edges(
                    &mut frame,
                    &scene,
                    batch,
                    &projection,
                    &view,
                    near,
                    perspective,
                    width,
                    height,
                    mode,
                    cancel,
                    &mut stats,
                )?;
            }
        }
    }

    if mode.points() {
        for batch in &batches {
            if batch.topology == Topology::Points {
                let material = batch
                    .material
                    .and_then(|index| scene.materials.get(index as usize));
                draw_points(
                    &mut frame,
                    &scene,
                    batch,
                    &projection,
                    &view,
                    near,
                    perspective,
                    width,
                    height,
                    material,
                    &textures,
                    &lights,
                    ambient,
                    mode,
                    cancel,
                    &mut stats,
                )?;
            }
        }
    }

    stats.covered_pixels = frame.covered();
    frame.write(out, stride, format, &mut stats);
    Ok(stats)
}

/// A convenience wrapper that allocates an RGBA8 buffer.
pub fn rasterize_rgba(
    viewer: &mut Viewer3D,
    width: u32,
    height: u32,
    cancel: Option<&dyn Fn() -> bool>,
) -> Result<(Vec<u8>, RenderStats)> {
    if width == 0 || height == 0 {
        return Err(Error::invalid("raster size"));
    }
    if width > MAX_DIM || height > MAX_DIM {
        return Err(Error::limit("raster size"));
    }
    let stride = (width as usize)
        .checked_mul(4)
        .ok_or_else(|| Error::limit("raster stride"))?;
    let len = stride
        .checked_mul(height as usize)
        .ok_or_else(|| Error::limit("raster buffer"))?;
    let mut out = vec![0u8; len];
    let stats = rasterize(
        viewer,
        width,
        height,
        PixelFormat::Rgba8,
        &mut out,
        stride,
        cancel,
    )?;
    Ok((out, stats))
}

struct Frame {
    width: i32,
    height: i32,
    color: Vec<[u8; 4]>,
    depth: Vec<f32>,
    covered: Vec<u8>,
}

impl Frame {
    fn new(width: u32, height: u32, background: [f32; 3], alpha: f32) -> Self {
        let alpha = alpha.clamp(0.0, 1.0);
        let color = premultiply(
            [
                f64::from(background[0]),
                f64::from(background[1]),
                f64::from(background[2]),
            ],
            f64::from(alpha),
        );
        Self {
            width: width as i32,
            height: height as i32,
            color: vec![color; (width as usize) * (height as usize)],
            depth: vec![0.0; (width as usize) * (height as usize)],
            covered: vec![0; (width as usize) * (height as usize)],
        }
    }

    fn covered(&self) -> u32 {
        self.covered.iter().filter(|&&value| value != 0).count() as u32
    }

    fn write(&self, out: &mut [u8], stride: usize, format: PixelFormat, stats: &mut RenderStats) {
        let mut hash = FNV_OFFSET;
        for y in 0..self.height as usize {
            let row = y * stride;
            for x in 0..self.width as usize {
                let pixel = self.color[y * self.width as usize + x];
                let (r, g, b, a) = unpremultiply(pixel);
                let at = row + x * 4;
                match format {
                    PixelFormat::Rgba8 => {
                        out[at] = r;
                        out[at + 1] = g;
                        out[at + 2] = b;
                        out[at + 3] = a;
                    }
                    PixelFormat::Rgbx8 => {
                        out[at] = r;
                        out[at + 1] = g;
                        out[at + 2] = b;
                        out[at + 3] = 255;
                    }
                    PixelFormat::Bgrx8 => {
                        out[at] = b;
                        out[at + 1] = g;
                        out[at + 2] = r;
                        out[at + 3] = 255;
                    }
                }
            }
            for byte in &out[row..row + self.width as usize * 4] {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(FNV_PRIME);
            }
        }
        stats.hash = hash;
    }
}

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

#[derive(Clone, Copy)]
struct ClipVertex {
    world: Vec3,
    normal: Vec3,
    uv: [f32; 2],
    color: [u8; 4],
}

#[derive(Clone, Copy)]
struct ScreenVertex {
    x: i32,
    y: i32,
    invw: f32,
    depth: f32,
    lit: [f32; 3],
    alpha: f32,
}

#[allow(clippy::too_many_arguments)]
fn draw_batch(
    frame: &mut Frame,
    scene: &Scene,
    batch: &crate::viewer::DrawBatch,
    projection: &Mat4,
    view: &Mat4,
    sections: &[CrossSection],
    near: f64,
    perspective: bool,
    width: u32,
    height: u32,
    material: Option<&Material>,
    textures: &[Option<&TextureImage>],
    lights: &[(Vec3, Vec3)],
    ambient: Vec3,
    unlit: bool,
    mode: RenderMode,
    write_depth: bool,
    depth_only: bool,
    opacity: f32,
    cancel: Option<&dyn Fn() -> bool>,
    stats: &mut RenderStats,
) -> Result<()> {
    let opacity = if mode.transparent() && opacity >= 1.0 {
        0.5
    } else {
        opacity
    };
    let start = batch.first_index as usize;
    let end = start
        .saturating_add(batch.index_count as usize)
        .min(scene.triangle_indices.len());
    let mut count = 0u32;
    for tri in scene.triangle_indices[start..end].as_chunks::<3>().0 {
        count = count.wrapping_add(1);
        if count & 0xFF == 0
            && let Some(cancel) = cancel
            && cancel()
        {
            return Err(Error::Cancelled);
        }
        let Some(a) = scene.vertices.get(tri[0] as usize) else {
            stats.dropped_triangles += 1;
            continue;
        };
        let Some(b) = scene.vertices.get(tri[1] as usize) else {
            stats.dropped_triangles += 1;
            continue;
        };
        let Some(c) = scene.vertices.get(tri[2] as usize) else {
            stats.dropped_triangles += 1;
            continue;
        };
        let mut polygon = [
            vertex_clip(a, batch.model_rel),
            vertex_clip(b, batch.model_rel),
            vertex_clip(c, batch.model_rel),
            vertex_clip(a, batch.model_rel),
            vertex_clip(a, batch.model_rel),
            vertex_clip(a, batch.model_rel),
            vertex_clip(a, batch.model_rel),
            vertex_clip(a, batch.model_rel),
        ];
        let mut len = 3usize;
        for section in sections.iter().filter(|section| section.enabled) {
            let Some(plane) = section.plane() else {
                continue;
            };
            len = clip_polygon(&mut polygon, len, |point| plane.signed_distance(point));
            if len < 3 {
                break;
            }
        }
        if len < 3 {
            stats.dropped_triangles += 1;
            continue;
        }
        len = clip_near(&mut polygon, len, view, near);
        if len < 3 {
            stats.dropped_triangles += 1;
            continue;
        }
        let mut screen = [ScreenVertex {
            x: 0,
            y: 0,
            invw: 0.0,
            depth: 0.0,
            lit: [0.0; 3],
            alpha: 0.0,
        }; 8];
        let mut ok = true;
        for i in 0..len {
            let point = polygon[i];
            let Some(vertex) = project(
                &point,
                projection,
                view,
                width,
                height,
                perspective,
                material,
                textures,
                lights,
                ambient,
                unlit,
                opacity,
                stats,
            ) else {
                ok = false;
                break;
            };
            screen[i] = vertex;
        }
        if !ok {
            stats.dropped_triangles += 1;
            continue;
        }
        for i in 1..len - 1 {
            raster_triangle(
                frame,
                screen[0],
                screen[i],
                screen[i + 1],
                mode,
                write_depth,
                depth_only,
                cancel,
                stats,
            )?;
        }
    }
    let _ = scene;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn project(
    point: &ClipVertex,
    projection: &Mat4,
    view: &Mat4,
    width: u32,
    height: u32,
    perspective: bool,
    material: Option<&Material>,
    textures: &[Option<&TextureImage>],
    lights: &[(Vec3, Vec3)],
    ambient: Vec3,
    unlit: bool,
    opacity: f32,
    stats: &mut RenderStats,
) -> Option<ScreenVertex> {
    let camera = view.transform_point(point.world);
    let clip = projection.transform_point(camera);
    let w = projection.get(3, 0) * camera.x
        + projection.get(3, 1) * camera.y
        + projection.get(3, 2) * camera.z
        + projection.get(3, 3);
    if !w.is_finite() || w.abs() < 1e-12 {
        stats.non_finite_depth += 1;
        return None;
    }
    let invw = 1.0 / w;
    let ndc_x = clip.x * invw;
    let ndc_y = clip.y * invw;
    let ndc_z = clip.z * invw;
    let sx = (ndc_x * 0.5 + 0.5) * f64::from(width);
    let sy = (0.5 - ndc_y * 0.5) * f64::from(height);
    if !sx.is_finite() || !sy.is_finite() {
        stats.non_finite_depth += 1;
        return None;
    }
    let depth = if perspective { invw } else { 1.0 - ndc_z };
    if !depth.is_finite() {
        stats.non_finite_depth += 1;
        return None;
    }
    let x = (sx * 16.0).round().clamp(-1.0e8, 1.0e8) as i32;
    let y = (sy * 16.0).round().clamp(-1.0e8, 1.0e8) as i32;
    let (lit, alpha) = shade(material, point, textures, lights, ambient, unlit, opacity);
    Some(ScreenVertex {
        x,
        y,
        invw: if perspective { invw as f32 } else { 1.0 },
        depth: depth as f32,
        lit,
        alpha,
    })
}

#[allow(clippy::too_many_arguments)]
fn shade(
    material: Option<&Material>,
    point: &ClipVertex,
    textures: &[Option<&TextureImage>],
    lights: &[(Vec3, Vec3)],
    ambient: Vec3,
    unlit: bool,
    opacity: f32,
) -> ([f32; 3], f32) {
    let material = material.cloned().unwrap_or_default();
    let mut diffuse = Vec3::new(
        srgb(material.diffuse[0]),
        srgb(material.diffuse[1]),
        srgb(material.diffuse[2]),
    );
    let vertex = Vec3::new(
        srgb(f64::from(point.color[0]) / 255.0),
        srgb(f64::from(point.color[1]) / 255.0),
        srgb(f64::from(point.color[2]) / 255.0),
    );
    diffuse = Vec3::new(
        diffuse.x * vertex.x,
        diffuse.y * vertex.y,
        diffuse.z * vertex.z,
    );
    let mut alpha = opacity * f32::from(point.color[3]) / 255.0;
    if let Some(texture) = material
        .texture
        .and_then(|index| textures.get(index as usize))
        .and_then(|slot| *slot)
    {
        let texel = sample_texture(texture, point.uv);
        diffuse = Vec3::new(
            diffuse.x * texel[0],
            diffuse.y * texel[1],
            diffuse.z * texel[2],
        );
        alpha *= texel[3] as f32;
    }
    if !alpha.is_finite() {
        alpha = 1.0;
    }
    let mut lit = Vec3::new(
        srgb(material.emissive[0]),
        srgb(material.emissive[1]),
        srgb(material.emissive[2]),
    );
    if !unlit {
        let n = point.normal.normalize_or(Vec3::Y);
        let v = (-point.world).normalize_or(Vec3::Z);
        let mut term = ambient;
        let exponent = material.shininess.clamp(1.0, 256.0) as i32;
        let specular = Vec3::new(
            srgb(material.specular[0]),
            srgb(material.specular[1]),
            srgb(material.specular[2]),
        );
        for (direction, color) in lights {
            let l = -*direction;
            let diffuse_term = n.dot(l).abs().max(0.0);
            term += *color * diffuse_term;
            if exponent > 1 && diffuse_term > 0.0 {
                let h = (l + v).normalize_or(n);
                let spec = n.dot(h).max(0.0).powi(exponent);
                term += mul3(specular, *color * spec);
            }
        }
        lit += Vec3::new(diffuse.x * term.x, diffuse.y * term.y, diffuse.z * term.z);
    } else {
        lit += diffuse;
    }
    (
        [encode(lit.x), encode(lit.y), encode(lit.z)],
        alpha.clamp(0.0, 1.0),
    )
}

fn sample_texture(texture: &TextureImage, uv: [f32; 2]) -> [f64; 4] {
    if texture.width == 0 || texture.height == 0 {
        return [0.0, 0.0, 0.0, 0.0];
    }
    let u = f64::from(uv[0].clamp(0.0, 1.0)) * (f64::from(texture.width) - 1.0);
    let v = f64::from(uv[1].clamp(0.0, 1.0)) * (f64::from(texture.height) - 1.0);
    let x0 = u.floor() as usize;
    let y0 = v.floor() as usize;
    let x1 = (x0 + 1).min(texture.width as usize - 1);
    let y1 = (y0 + 1).min(texture.height as usize - 1);
    let tx = u - x0 as f64;
    let ty = v - y0 as f64;
    let at = |x: usize, y: usize| {
        let i = (y * texture.width as usize + x) * 4;
        [
            srgb(f64::from(texture.rgba[i]) / 255.0),
            srgb(f64::from(texture.rgba[i + 1]) / 255.0),
            srgb(f64::from(texture.rgba[i + 2]) / 255.0),
            f64::from(texture.rgba[i + 3]) / 255.0,
        ]
    };
    let a = at(x0, y0);
    let b = at(x1, y0);
    let c = at(x0, y1);
    let d = at(x1, y1);
    let top = [
        a[0] + (b[0] - a[0]) * tx,
        a[1] + (b[1] - a[1]) * tx,
        a[2] + (b[2] - a[2]) * tx,
        a[3] + (b[3] - a[3]) * tx,
    ];
    let bottom = [
        c[0] + (d[0] - c[0]) * tx,
        c[1] + (d[1] - c[1]) * tx,
        c[2] + (d[2] - c[2]) * tx,
        c[3] + (d[3] - c[3]) * tx,
    ];
    [
        top[0] + (bottom[0] - top[0]) * ty,
        top[1] + (bottom[1] - top[1]) * ty,
        top[2] + (bottom[2] - top[2]) * ty,
        top[3] + (bottom[3] - top[3]) * ty,
    ]
}

fn vertex_clip(vertex: &Vertex3D, model: Mat4) -> ClipVertex {
    ClipVertex {
        world: model.transform_point(Vec3::new(
            f64::from(vertex.pos[0]),
            f64::from(vertex.pos[1]),
            f64::from(vertex.pos[2]),
        )),
        normal: model
            .normal_matrix()
            .mul_vec3(Vec3::new(
                f64::from(vertex.normal[0]),
                f64::from(vertex.normal[1]),
                f64::from(vertex.normal[2]),
            ))
            .normalize_or(Vec3::Y),
        uv: vertex.uv,
        color: vertex.color,
    }
}

fn clip_polygon(
    polygon: &mut [ClipVertex; 8],
    len: usize,
    distance: impl Fn(Vec3) -> f64,
) -> usize {
    let mut out = [ClipVertex {
        world: Vec3::ZERO,
        normal: Vec3::Y,
        uv: [0.0; 2],
        color: [255; 4],
    }; 8];
    let mut count = 0usize;
    for i in 0..len {
        let a = polygon[i];
        let b = polygon[(i + 1) % len];
        let da = distance(a.world);
        let db = distance(b.world);
        if da <= 0.0 && count < 8 {
            out[count] = a;
            count += 1;
        }
        if (da <= 0.0) != (db <= 0.0) && count < 8 {
            let denom = da - db;
            if denom.abs() > 1e-18 {
                let t = da / denom;
                out[count] = lerp_clip(&a, &b, t);
                count += 1;
            }
        }
    }
    polygon[..count].copy_from_slice(&out[..count]);
    count
}

fn clip_near(polygon: &mut [ClipVertex; 8], len: usize, view: &Mat4, near: f64) -> usize {
    let mut out = [ClipVertex {
        world: Vec3::ZERO,
        normal: Vec3::Y,
        uv: [0.0; 2],
        color: [255; 4],
    }; 8];
    let mut count = 0usize;
    for i in 0..len {
        let a = polygon[i];
        let b = polygon[(i + 1) % len];
        let da = near - view.transform_point(a.world).z;
        let db = near - view.transform_point(b.world).z;
        if da <= 0.0 && count < 8 {
            out[count] = a;
            count += 1;
        }
        if (da <= 0.0) != (db <= 0.0) && count < 8 {
            let denom = da - db;
            if denom.abs() > 1e-18 {
                let t = da / denom;
                out[count] = lerp_clip(&a, &b, t);
                count += 1;
            }
        }
    }
    polygon[..count].copy_from_slice(&out[..count]);
    count
}

fn lerp_clip(a: &ClipVertex, b: &ClipVertex, t: f64) -> ClipVertex {
    ClipVertex {
        world: a.world.lerp(b.world, t),
        normal: a.normal.lerp(b.normal, t).normalize_or(Vec3::Y),
        uv: [
            a.uv[0] + (b.uv[0] - a.uv[0]) * t as f32,
            a.uv[1] + (b.uv[1] - a.uv[1]) * t as f32,
        ],
        color: [
            (f64::from(a.color[0]) + (f64::from(b.color[0]) - f64::from(a.color[0])) * t) as u8,
            (f64::from(a.color[1]) + (f64::from(b.color[1]) - f64::from(a.color[1])) * t) as u8,
            (f64::from(a.color[2]) + (f64::from(b.color[2]) - f64::from(a.color[2])) * t) as u8,
            (f64::from(a.color[3]) + (f64::from(b.color[3]) - f64::from(a.color[3])) * t) as u8,
        ],
    }
}

#[allow(clippy::too_many_arguments)]
fn raster_triangle(
    frame: &mut Frame,
    a: ScreenVertex,
    b: ScreenVertex,
    c: ScreenVertex,
    mode: RenderMode,
    write_depth: bool,
    depth_only: bool,
    cancel: Option<&dyn Fn() -> bool>,
    stats: &mut RenderStats,
) -> Result<()> {
    let area = edge(a, b, c);
    if area == 0 {
        stats.dropped_triangles += 1;
        return Ok(());
    }
    let (a, b, c) = if area < 0 { (a, c, b) } else { (a, b, c) };
    let area = area.abs();
    let min_x = (a.x.min(b.x).min(c.x) >> 4).clamp(0, frame.width - 1);
    let max_x = (a.x.max(b.x).max(c.x) >> 4).clamp(0, frame.width - 1);
    let min_y = (a.y.min(b.y).min(c.y) >> 4).clamp(0, frame.height - 1);
    let max_y = (a.y.max(b.y).max(c.y) >> 4).clamp(0, frame.height - 1);
    if min_x > max_x || min_y > max_y {
        stats.dropped_triangles += 1;
        return Ok(());
    }
    let i0 = f64::from(a.invw);
    let i1 = f64::from(b.invw);
    let i2 = f64::from(c.invw);

    let transparent = mode.transparent();
    let mut pixels = 0u32;
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let px = x * 16 + 8;
            let py = y * 16 + 8;
            let w0 = edge_xy(b, c, px, py);
            let w1 = edge_xy(c, a, px, py);
            let w2 = edge_xy(a, b, px, py);
            if w0 < 0 || w1 < 0 || w2 < 0 {
                continue;
            }
            let (wf0, wf1, wf2) = (w0 as f64, w1 as f64, w2 as f64);
            let denom = wf0 * i0 + wf1 * i1 + wf2 * i2;
            if denom <= 0.0 {
                continue;
            }
            let depth =
                (wf0 * f64::from(a.depth) + wf1 * f64::from(b.depth) + wf2 * f64::from(c.depth))
                    / area as f64;
            let depth = depth as f32;
            if !depth.is_finite() {
                stats.non_finite_depth += 1;
                continue;
            }
            let index = y as usize * frame.width as usize + x as usize;
            if depth <= frame.depth[index] {
                continue;
            }
            if depth_only {
                if write_depth {
                    frame.depth[index] = depth;
                }
                frame.covered[index] = 1;
                continue;
            }
            let inv = 1.0 / denom;
            let r = (wf0 * f64::from(a.lit[0]) * i0
                + wf1 * f64::from(b.lit[0]) * i1
                + wf2 * f64::from(c.lit[0]) * i2)
                * inv;
            let g = (wf0 * f64::from(a.lit[1]) * i0
                + wf1 * f64::from(b.lit[1]) * i1
                + wf2 * f64::from(c.lit[1]) * i2)
                * inv;
            let bl = (wf0 * f64::from(a.lit[2]) * i0
                + wf1 * f64::from(b.lit[2]) * i1
                + wf2 * f64::from(c.lit[2]) * i2)
                * inv;
            let alpha = (wf0 * f64::from(a.alpha) * i0
                + wf1 * f64::from(b.alpha) * i1
                + wf2 * f64::from(c.alpha) * i2)
                * inv;
            let src = [
                (r.clamp(0.0, 1.0) * 255.0).round() as u8,
                (g.clamp(0.0, 1.0) * 255.0).round() as u8,
                (bl.clamp(0.0, 1.0) * 255.0).round() as u8,
                (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
            ];
            if transparent {
                let src = premultiply_srgb(
                    [
                        f64::from(src[0]) / 255.0,
                        f64::from(src[1]) / 255.0,
                        f64::from(src[2]) / 255.0,
                    ],
                    f64::from(src[3]) / 255.0,
                );
                frame.color[index] = blend(frame.color[index], src);
            } else {
                frame.color[index] = [src[0], src[1], src[2], 255];
            }
            frame.covered[index] = 1;
            if write_depth {
                frame.depth[index] = depth;
            }
            pixels = pixels.wrapping_add(1);
            if pixels & 0xFFF == 0
                && let Some(cancel) = cancel
                && cancel()
            {
                return Err(Error::Cancelled);
            }
        }
    }
    Ok(())
}

fn edge(a: ScreenVertex, b: ScreenVertex, c: ScreenVertex) -> i64 {
    edge_xy(a, b, c.x, c.y)
}

fn edge_xy(a: ScreenVertex, b: ScreenVertex, x: i32, y: i32) -> i64 {
    let ax = i64::from(a.x);
    let ay = i64::from(a.y);
    let bx = i64::from(b.x);
    let by = i64::from(b.y);
    (bx - ax) * (i64::from(y) - ay) - (by - ay) * (i64::from(x) - ax)
}

#[allow(clippy::too_many_arguments)]
fn draw_edges(
    frame: &mut Frame,
    scene: &Scene,
    batch: &crate::viewer::DrawBatch,
    projection: &Mat4,
    view: &Mat4,
    near: f64,
    perspective: bool,
    width: u32,
    height: u32,
    mode: RenderMode,
    cancel: Option<&dyn Fn() -> bool>,
    stats: &mut RenderStats,
) -> Result<()> {
    let start = batch.first_index as usize;
    let end = start
        .saturating_add(batch.index_count as usize)
        .min(scene.triangle_indices.len());
    let silhouette = matches!(
        mode,
        RenderMode::Illustration | RenderMode::SolidOutline | RenderMode::ShadedIllustration
    );
    let mut seen = FxHashSet::default();
    let mut count = 0u32;
    for tri in scene.triangle_indices[start..end].as_chunks::<3>().0 {
        count += 1;
        if count & 0xFF == 0
            && let Some(cancel) = cancel
            && cancel()
        {
            return Err(Error::Cancelled);
        }
        let Some(a) = scene.vertices.get(tri[0] as usize) else {
            continue;
        };
        let Some(b) = scene.vertices.get(tri[1] as usize) else {
            continue;
        };
        let Some(c) = scene.vertices.get(tri[2] as usize) else {
            continue;
        };
        let va = vertex_clip(a, batch.model_rel);
        let vb = vertex_clip(b, batch.model_rel);
        let vc = vertex_clip(c, batch.model_rel);
        let normal = (vb.world - va.world)
            .cross(vc.world - va.world)
            .normalize_or(Vec3::Y);
        let mut edges = [(0u32, 1u32, va, vb), (1, 2, vb, vc), (2, 0, vc, va)];
        if silhouette {
            let ids = [tri[0], tri[1], tri[2]];
            for edge in &mut edges {
                let key = if ids[edge.0 as usize] < ids[edge.1 as usize] {
                    (ids[edge.0 as usize], ids[edge.1 as usize])
                } else {
                    (ids[edge.1 as usize], ids[edge.0 as usize])
                };
                if !seen.insert(key) {
                    continue;
                }
                if edge_is_crease(scene, batch, ids, normal) {
                    draw_line(
                        frame,
                        edge.2,
                        edge.3,
                        projection,
                        view,
                        near,
                        perspective,
                        width,
                        height,
                        [0.0, 0.0, 0.0],
                        cancel,
                        stats,
                    )?;
                }
            }
        } else {
            for edge in edges {
                draw_line(
                    frame,
                    edge.2,
                    edge.3,
                    projection,
                    view,
                    near,
                    perspective,
                    width,
                    height,
                    [0.0, 0.0, 0.0],
                    cancel,
                    stats,
                )?;
            }
        }
    }
    Ok(())
}

fn edge_is_crease(
    scene: &Scene,
    batch: &crate::viewer::DrawBatch,
    ids: [u32; 3],
    normal: Vec3,
) -> bool {
    let start = batch.first_index as usize;
    let end = start
        .saturating_add(batch.index_count as usize)
        .min(scene.triangle_indices.len());
    let mut shared = 0u32;
    let mut other = Vec3::ZERO;
    for tri in scene.triangle_indices[start..end].as_chunks::<3>().0 {
        if ids.iter().filter(|id| tri.contains(id)).count() < 2 {
            continue;
        }
        let (Some(a), Some(b), Some(c)) = (
            scene.vertices.get(tri[0] as usize),
            scene.vertices.get(tri[1] as usize),
            scene.vertices.get(tri[2] as usize),
        ) else {
            continue;
        };
        let va = batch.model_rel.transform_point(Vec3::new(
            f64::from(a.pos[0]),
            f64::from(a.pos[1]),
            f64::from(a.pos[2]),
        ));
        let vb = batch.model_rel.transform_point(Vec3::new(
            f64::from(b.pos[0]),
            f64::from(b.pos[1]),
            f64::from(b.pos[2]),
        ));
        let vc = batch.model_rel.transform_point(Vec3::new(
            f64::from(c.pos[0]),
            f64::from(c.pos[1]),
            f64::from(c.pos[2]),
        ));
        other = (vb - va).cross(vc - va).normalize_or(Vec3::Y);
        shared += 1;
    }
    shared <= 1 || normal.dot(other) < 0.866_025_403_784
}

#[allow(clippy::too_many_arguments)]
fn draw_boxes(
    frame: &mut Frame,
    scene: &Scene,
    batch: &crate::viewer::DrawBatch,
    projection: &Mat4,
    view: &Mat4,
    near: f64,
    perspective: bool,
    width: u32,
    height: u32,
    mode: RenderMode,
    cancel: Option<&dyn Fn() -> bool>,
    stats: &mut RenderStats,
) -> Result<()> {
    let Some(node) = scene.nodes.get(batch.node as usize) else {
        return Ok(());
    };
    let mut aabb = crate::math::Aabb::EMPTY;
    for &part in &node.parts {
        let Some(part) = scene.parts.get(part as usize) else {
            continue;
        };
        let start = part.first_index as usize;
        let end = start
            .saturating_add(part.index_count as usize)
            .min(scene.triangle_indices.len());
        for &index in &scene.triangle_indices[start..end] {
            if let Some(vertex) = scene.vertices.get(index as usize) {
                let point = batch.model_rel.transform_point(Vec3::new(
                    f64::from(vertex.pos[0]),
                    f64::from(vertex.pos[1]),
                    f64::from(vertex.pos[2]),
                ));
                aabb.add_point(point);
            }
        }
    }
    if aabb.is_empty() {
        return Ok(());
    }
    let corners = aabb.corners();
    let edges = [
        (0, 1),
        (1, 3),
        (3, 2),
        (2, 0),
        (4, 5),
        (5, 7),
        (7, 6),
        (6, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];
    let color = [0.0, 0.0, 0.0];
    if mode.faces() {
        let faces = [
            [0, 1, 3, 2],
            [4, 6, 7, 5],
            [0, 4, 5, 1],
            [2, 3, 7, 6],
            [0, 2, 6, 4],
            [1, 5, 7, 3],
        ];
        for face in faces {
            let points = face.map(|index| ClipVertex {
                world: corners[index],
                normal: Vec3::Y,
                uv: [0.0; 2],
                color: [180, 180, 180, 255],
            });
            let mut screen = [ScreenVertex {
                x: 0,
                y: 0,
                invw: 0.0,
                depth: 0.0,
                lit: [0.0; 3],
                alpha: 0.0,
            }; 4];
            let mut ok = true;
            for (slot, point) in points.iter().enumerate() {
                screen[slot] = match project(
                    point,
                    projection,
                    view,
                    width,
                    height,
                    perspective,
                    None,
                    &[],
                    &[],
                    Vec3::ZERO,
                    true,
                    0.5,
                    stats,
                ) {
                    Some(vertex) => vertex,
                    None => {
                        ok = false;
                        break;
                    }
                };
            }
            if ok {
                raster_triangle(
                    frame, screen[0], screen[1], screen[2], mode, false, false, cancel, stats,
                )?;
                raster_triangle(
                    frame, screen[0], screen[2], screen[3], mode, false, false, cancel, stats,
                )?;
            }
        }
    }
    if mode.edges() {
        for (a, b) in edges {
            draw_line(
                frame,
                ClipVertex {
                    world: corners[a],
                    normal: Vec3::Y,
                    uv: [0.0; 2],
                    color: [0; 4],
                },
                ClipVertex {
                    world: corners[b],
                    normal: Vec3::Y,
                    uv: [0.0; 2],
                    color: [0; 4],
                },
                projection,
                view,
                near,
                perspective,
                width,
                height,
                color,
                cancel,
                stats,
            )?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_lines(
    frame: &mut Frame,
    scene: &Scene,
    batch: &crate::viewer::DrawBatch,
    projection: &Mat4,
    view: &Mat4,
    near: f64,
    perspective: bool,
    width: u32,
    height: u32,
    _material: Option<&Material>,
    _lights: &[(Vec3, Vec3)],
    _ambient: Vec3,
    _mode: RenderMode,
    cancel: Option<&dyn Fn() -> bool>,
    stats: &mut RenderStats,
) -> Result<()> {
    let start = batch.first_index as usize;
    let end = start
        .saturating_add(batch.index_count as usize)
        .min(scene.line_indices.len());
    for pair in scene.line_indices[start..end].as_chunks::<2>().0 {
        let (Some(a), Some(b)) = (
            scene.vertices.get(pair[0] as usize),
            scene.vertices.get(pair[1] as usize),
        ) else {
            continue;
        };
        let va = vertex_clip(a, batch.model_rel);
        let vb = vertex_clip(b, batch.model_rel);
        let color = [
            f32::from(a.color[0]) / 255.0,
            f32::from(a.color[1]) / 255.0,
            f32::from(a.color[2]) / 255.0,
        ];
        draw_line(
            frame,
            va,
            vb,
            projection,
            view,
            near,
            perspective,
            width,
            height,
            color,
            cancel,
            stats,
        )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_line(
    frame: &mut Frame,
    a: ClipVertex,
    b: ClipVertex,
    projection: &Mat4,
    view: &Mat4,
    near: f64,
    perspective: bool,
    width: u32,
    height: u32,
    color: [f32; 3],
    cancel: Option<&dyn Fn() -> bool>,
    stats: &mut RenderStats,
) -> Result<()> {
    let mut poly = [a, b, a, a, a, a, a, a];
    let len = clip_near(&mut poly, 2, view, near);
    if len < 2 {
        return Ok(());
    }
    let mut screen = [ScreenVertex {
        x: 0,
        y: 0,
        invw: 0.0,
        depth: 0.0,
        lit: [0.0; 3],
        alpha: 1.0,
    }; 8];
    let mut count = 0usize;
    for point in &poly[..len] {
        if let Some(vertex) = project(
            point,
            projection,
            view,
            width,
            height,
            perspective,
            None,
            &[],
            &[],
            Vec3::ZERO,
            true,
            1.0,
            stats,
        ) {
            screen[count] = vertex;
            count += 1;
        }
    }
    for pair in screen[..count].windows(2) {
        let a = pair[0];
        let b = pair[1];
        let dx = (b.x - a.x) as f64 / 16.0;
        let dy = (b.y - a.y) as f64 / 16.0;
        let steps = dx.abs().max(dy.abs()).ceil().max(1.0) as u32;
        for step in 0..=steps {
            let t = f64::from(step) / f64::from(steps);
            let px = (f64::from(a.x) + (f64::from(b.x) - f64::from(a.x)) * t) / 16.0;
            let py = (f64::from(a.y) + (f64::from(b.y) - f64::from(a.y)) * t) / 16.0;
            let x = px.floor() as i32;
            let y = py.floor() as i32;
            if x < 0 || y < 0 || x >= frame.width || y >= frame.height {
                continue;
            }
            let depth =
                (f64::from(a.depth) + (f64::from(b.depth) - f64::from(a.depth)) * t) as f32 - 1e-4;
            if !depth.is_finite() {
                stats.non_finite_depth += 1;
                continue;
            }
            let index = y as usize * frame.width as usize + x as usize;
            let biased = depth;
            if biased <= frame.depth[index] {
                continue;
            }
            let rgb = [
                (color[0].clamp(0.0, 1.0) * 255.0) as u8,
                (color[1].clamp(0.0, 1.0) * 255.0) as u8,
                (color[2].clamp(0.0, 1.0) * 255.0) as u8,
            ];
            frame.color[index] = [rgb[0], rgb[1], rgb[2], 255];
            frame.covered[index] = 1;
            frame.depth[index] = biased;
            if step & 0x3F == 0
                && let Some(cancel) = cancel
                && cancel()
            {
                return Err(Error::Cancelled);
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_points(
    frame: &mut Frame,
    scene: &Scene,
    batch: &crate::viewer::DrawBatch,
    projection: &Mat4,
    view: &Mat4,
    near: f64,
    perspective: bool,
    width: u32,
    height: u32,
    material: Option<&Material>,
    textures: &[Option<&TextureImage>],
    lights: &[(Vec3, Vec3)],
    ambient: Vec3,
    mode: RenderMode,
    cancel: Option<&dyn Fn() -> bool>,
    stats: &mut RenderStats,
) -> Result<()> {
    let start = batch.first_index as usize;
    let end = start
        .saturating_add(batch.index_count as usize)
        .min(scene.point_indices.len());
    for &index in &scene.point_indices[start..end] {
        let Some(vertex) = scene.vertices.get(index as usize) else {
            continue;
        };
        let point = vertex_clip(vertex, batch.model_rel);
        let Some(screen) = project(
            &point,
            projection,
            view,
            width,
            height,
            perspective,
            material,
            textures,
            lights,
            ambient,
            mode == RenderMode::Vertices,
            1.0,
            stats,
        ) else {
            continue;
        };
        let x = screen.x >> 4;
        let y = screen.y >> 4;
        for dy in -1..=1 {
            for dx in -1..=1 {
                let px = x + dx;
                let py = y + dy;
                if px < 0 || py < 0 || px >= frame.width || py >= frame.height {
                    continue;
                }
                let index = py as usize * frame.width as usize + px as usize;
                let depth = screen.depth - 1e-4;
                if depth <= frame.depth[index] {
                    continue;
                }
                frame.color[index] = [
                    (screen.lit[0].clamp(0.0, 1.0) * 255.0) as u8,
                    (screen.lit[1].clamp(0.0, 1.0) * 255.0) as u8,
                    (screen.lit[2].clamp(0.0, 1.0) * 255.0) as u8,
                    255,
                ];
                frame.covered[index] = 1;
                frame.depth[index] = depth;
            }
        }
        if let Some(cancel) = cancel
            && cancel()
        {
            return Err(Error::Cancelled);
        }
    }
    let _ = near;
    Ok(())
}

fn srgb(value: impl Into<f64>) -> f64 {
    let value = value.into();
    let index = (value.clamp(0.0, 1.0) * 255.0).round() as usize;
    f64::from(SRGB_TO_LINEAR[index.min(255)])
}

fn mul3(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x * b.x, a.y * b.y, a.z * b.z)
}

fn encode(value: f64) -> f32 {
    f32::from(srgb8(value)) / 255.0
}

fn srgb8(value: f64) -> u8 {
    let index = (value.clamp(0.0, 1.0) * 4095.0).round() as usize;
    LINEAR_TO_SRGB8[index.min(4095)]
}

fn premultiply(color: [f64; 3], alpha: f64) -> [u8; 4] {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    [
        (encode(color[0]) * f32::from(a)).round() as u8,
        (encode(color[1]) * f32::from(a)).round() as u8,
        (encode(color[2]) * f32::from(a)).round() as u8,
        a,
    ]
}

fn premultiply_srgb(color: [f64; 3], alpha: f64) -> [u8; 4] {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    let scale = f64::from(a) / 255.0;
    [
        (color[0].clamp(0.0, 1.0) * 255.0 * scale).round() as u8,
        (color[1].clamp(0.0, 1.0) * 255.0 * scale).round() as u8,
        (color[2].clamp(0.0, 1.0) * 255.0 * scale).round() as u8,
        a,
    ]
}

fn unpremultiply(pixel: [u8; 4]) -> (u8, u8, u8, u8) {
    let alpha = pixel[3];
    if alpha == 0 {
        return (0, 0, 0, 0);
    }
    let scale = 255.0 / f32::from(alpha);
    (
        (f32::from(pixel[0]) * scale).min(255.0).round() as u8,
        (f32::from(pixel[1]) * scale).min(255.0).round() as u8,
        (f32::from(pixel[2]) * scale).min(255.0).round() as u8,
        alpha,
    )
}

fn blend(dst: [u8; 4], src: [u8; 4]) -> [u8; 4] {
    let inverse = 255 - u16::from(src[3]);
    [
        (u16::from(src[0]) + u16::from(dst[0]) * inverse / 255).min(255) as u8,
        (u16::from(src[1]) + u16::from(dst[1]) * inverse / 255).min(255) as u8,
        (u16::from(src[2]) + u16::from(dst[2]) * inverse / 255).min(255) as u8,
        (u16::from(src[3]) + u16::from(dst[3]) * inverse / 255).min(255) as u8,
    ]
}
