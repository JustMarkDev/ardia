//! The stateful viewer: views, `GoTo3DView`, orbit/pan/zoom, `/NA` overrides,
//! render modes, lighting, cross sections, and the two things a renderer needs:
//! camera-relative uniforms and a sorted draw list.
//!
//! No UI types and no clock: every method is a pure state transition, so the
//! same calls drive the desktop app, the CLI and the mobile FFI.

use crate::budget::Limits;
use crate::camera::{Camera, Clipping, Projection};
use crate::clip::CrossSection;
use crate::lighting::{DirLight, LightingScheme, RenderMode, ResolvedLights};
use crate::math::{Mat4, Vec3};
use crate::scene::{Bounds, Node, Scene, TextureImage, Topology};
use rustc_hash::FxHashMap;
use std::sync::Arc;

/// A resolved `/3DView` dictionary.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewSpec {
    /// `/XN` external name.
    pub name: String,
    /// `/IN` internal name; `GoTo3DView /V (name)` matches this first.
    pub internal_name: Option<String>,
    /// `/C2W`, or `None` for the artwork's own default camera.
    pub c2w: Option<[f64; 12]>,
    /// `/CO`, the orbit distance along camera +Z.
    pub co: Option<f64>,
    /// `/P`; `None` for the Table 305 default (P, FOV 90).
    pub projection: Option<Projection>,
    /// `/CS` near/far policy.
    pub clipping: Clipping,
    /// `/BG` colour.
    pub background: [f32; 3],
    /// The view names a `/BG`; without one the reader draws its own ground.
    pub has_background: bool,
    /// `/LS`; `None` for the artwork's lighting.
    pub lighting: Option<LightingScheme>,
    /// `/RM`; `None` for the artwork's render mode.
    pub render_mode: Option<RenderMode>,
    /// `/SA`; an empty vector explicitly removes cuts.
    pub cross_sections: Vec<CrossSection>,
    /// `/NA` node overrides, applied in array order.
    pub node_overrides: Vec<NodeOverride>,
    /// `/NR`: restore authored node state before applying the overrides.
    pub reset_nodes: bool,
}

impl ViewSpec {
    /// A view with the spec's defaults: white background, no cuts, no overrides.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            internal_name: None,
            c2w: None,
            co: None,
            projection: None,
            clipping: Clipping::Auto,
            background: [1.0, 1.0, 1.0],
            has_background: false,
            lighting: None,
            render_mode: None,
            cross_sections: Vec::new(),
            node_overrides: Vec::new(),
            reset_nodes: false,
        }
    }

    /// Set the camera-to-world array and orbit distance.
    pub fn with_camera(mut self, c2w: [f64; 12], co: Option<f64>) -> Self {
        self.c2w = Some(c2w);
        self.co = co;
        self
    }

    /// Set the projection.
    pub fn with_projection(mut self, projection: Projection) -> Self {
        self.projection = Some(projection);
        self
    }

    /// Add a node override.
    pub fn with_override(mut self, node: NodeOverride) -> Self {
        self.node_overrides.push(node);
        self
    }

    /// Add a cross section.
    pub fn with_cross_section(mut self, section: CrossSection) -> Self {
        self.cross_sections.push(section);
        self
    }
}

/// One `/NA` entry. Absent fields inherit from the parent node.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeOverride {
    /// `/N`.
    pub name: String,
    /// `/V`.
    pub visible: Option<bool>,
    /// `/O`, clamped to 0..1.
    pub opacity: Option<f32>,
    /// `/M`, the 12-number PDF transform relative to the parent.
    pub matrix: Option<[f64; 12]>,
}

impl NodeOverride {
    /// A visibility override.
    pub fn visible(name: impl Into<String>, visible: bool) -> Self {
        Self {
            name: name.into(),
            visible: Some(visible),
            opacity: None,
            matrix: None,
        }
    }

    /// An opacity override.
    pub fn opacity(name: impl Into<String>, opacity: f32) -> Self {
        Self {
            name: name.into(),
            visible: None,
            opacity: Some(opacity),
            matrix: None,
        }
    }
}

/// The target of a `GoTo3DView` action (Table 216).
#[derive(Clone, Debug, PartialEq)]
pub enum GoTo3DViewTarget {
    /// `/D`: the annotation's default view.
    Default,
    /// `/F`.
    First,
    /// `/L`.
    Last,
    /// `/N`: next in `/VA`, or the default when the last view was not from `/VA`.
    Next,
    /// `/P`: previous in `/VA`, same default rule as [`Self::Next`].
    Prev,
    /// A 0-based index into `/VA`; out of range is a no-op.
    Index(usize),
    /// A text string matching `/IN`, falling back to `/XN`.
    Name(String),
    /// A view dictionary defined by the action itself; it is not added to `/VA`.
    Direct(Box<ViewSpec>),
}

/// Where the currently displayed camera came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LastView {
    Default,
    Va(usize),
    Direct,
}

#[derive(Clone, Debug)]
struct NodeState {
    visible: Option<bool>,
    opacity: Option<f32>,
    local: Mat4,
    world: Mat4,
    effective_visible: bool,
    effective_opacity: f32,
}

/// One draw call: a part, its node's camera-relative model matrix, and the
/// effective opacity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawBatch {
    /// Index into [`Scene::parts`].
    pub part: u32,
    /// Index into [`Scene::nodes`].
    pub node: u32,
    /// Material index.
    pub material: Option<u32>,
    /// First index in the topology's buffer.
    pub first_index: u32,
    /// Index count.
    pub index_count: u32,
    /// What the range draws.
    pub topology: Topology,
    /// Node world with the eye subtracted from its translation.
    pub model_rel: Mat4,
    /// Node opacity × material opacity.
    pub opacity: f32,
    /// Stable sort key: transparent bit, material, depth.
    pub sort_key: u64,
}

/// A light as a shader consumes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuLight {
    /// `xyz` direction, `w` unused.
    pub direction: [f32; 4],
    /// `rgb` colour, `w` unused.
    pub color: [f32; 4],
}

/// Everything a renderer needs for one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameUniforms {
    /// World-to-camera rotation (the eye is folded into each model matrix).
    pub view: [[f32; 4]; 4],
    /// Camera-to-clip.
    pub projection: [[f32; 4]; 4],
    /// `projection * view`.
    pub view_projection: [[f32; 4]; 4],
    /// Eye in world space.
    pub eye: [f32; 3],
    /// Near plane.
    pub near: f32,
    /// Far plane.
    pub far: f32,
    /// Ambient RGB.
    pub ambient: [f32; 3],
    /// Up to eight lights.
    pub lights: [GpuLight; 8],
    /// Number of valid lights.
    pub light_count: u32,
    /// Up to eight clip planes, `[nx, ny, nz, d]`.
    pub clip_planes: [[f32; 4]; 8],
    /// Number of valid clip planes.
    pub clip_count: u32,
    /// The file's camera frame was mirrored; the projection negates x.
    pub mirror_x: bool,
}

impl Default for FrameUniforms {
    fn default() -> Self {
        Self {
            view: Mat4::IDENTITY.to_cols_f32(),
            projection: Mat4::IDENTITY.to_cols_f32(),
            view_projection: Mat4::IDENTITY.to_cols_f32(),
            eye: [0.0; 3],
            near: 0.01,
            far: 1000.0,
            ambient: [0.0; 3],
            lights: [GpuLight {
                direction: [0.0, 0.0, 1.0, 0.0],
                color: [0.0; 4],
            }; 8],
            light_count: 0,
            clip_planes: [[0.0; 4]; 8],
            clip_count: 0,
            mirror_x: false,
        }
    }
}

#[derive(Clone, Debug)]
enum DecodedTexture {
    Pending,
    Ready(TextureImage),
    Failed,
}

/// A stateful 3D viewer.
pub struct Viewer3D {
    scene: Arc<Scene>,
    views: Vec<ViewSpec>,
    default_view: Option<usize>,
    last: LastView,
    camera: Camera,
    base_nodes: Vec<NodeState>,
    nodes: Vec<NodeState>,
    by_name: FxHashMap<String, Vec<u32>>,
    projection: Projection,
    clipping: Clipping,
    background: [f32; 3],
    has_background: bool,
    background_alpha: f32,
    decoded_textures: Vec<DecodedTexture>,
    texture_limits: Limits,
    decoded_texture_bytes: u64,
    render_mode: RenderMode,
    lighting: LightingScheme,
    resolved: ResolvedLights,
    cross_sections: Vec<CrossSection>,
    viewport: (f64, f64),
    camera_dirty: bool,
}

impl Viewer3D {
    /// A viewer on `scene`, with `views` as `/VA` and `default` as the resolved
    /// `/3DV` (or `None` for the artwork's camera).
    pub fn new(scene: Arc<Scene>, views: Vec<ViewSpec>, default: Option<usize>) -> Self {
        let base_nodes = scene
            .nodes
            .iter()
            .map(|n| NodeState {
                visible: Some(n.visible),
                opacity: None,
                local: n.local,
                world: n.world,
                effective_visible: n.visible,
                effective_opacity: 1.0,
            })
            .collect();
        let mut by_name: FxHashMap<String, Vec<u32>> = FxHashMap::default();
        for (i, node) in scene.nodes.iter().enumerate() {
            by_name.entry(node.name.clone()).or_default().push(i as u32);
        }
        let default_view = default.or_else(|| (!views.is_empty()).then_some(0));
        let texture_count = scene.textures.len();
        let texture_limits = *scene.limits();
        let mut viewer = Self {
            scene,
            views,
            default_view,
            last: LastView::Default,
            camera: Camera::fit(&Bounds::EMPTY, Projection::fit_default()),
            base_nodes,
            nodes: Vec::new(),
            by_name,
            projection: Projection::default(),
            clipping: Clipping::Auto,
            background: [1.0, 1.0, 1.0],
            has_background: false,
            background_alpha: 1.0,
            decoded_textures: vec![DecodedTexture::Pending; texture_count],
            texture_limits,
            decoded_texture_bytes: 0,
            render_mode: RenderMode::default(),
            lighting: LightingScheme::Artwork,
            resolved: LightingScheme::Artwork.resolve(),
            cross_sections: Vec::new(),
            viewport: (1280.0, 720.0),
            camera_dirty: false,
        };
        viewer.reset_nodes();
        if let Some(i) = viewer.default_view {
            viewer.apply_index(i, LastView::Va(i));
        } else {
            viewer.camera = Camera::fit(&viewer.scene.bounds, Projection::fit_default());
            viewer.projection = Projection::fit_default();
            viewer.recompute_worlds();
        }
        viewer
    }

    /// The scene.
    pub fn scene(&self) -> &Arc<Scene> {
        &self.scene
    }

    /// The views (`/VA`).
    pub fn views(&self) -> &[ViewSpec] {
        &self.views
    }

    /// The camera.
    pub fn camera(&self) -> &Camera {
        &self.camera
    }

    /// The current render mode.
    pub fn render_mode(&self) -> RenderMode {
        self.render_mode
    }

    /// The current lighting scheme.
    pub fn lighting(&self) -> LightingScheme {
        self.lighting
    }

    /// The current cross sections.
    pub fn cross_sections(&self) -> &[CrossSection] {
        &self.cross_sections
    }

    /// The current background colour.
    pub fn background(&self) -> [f32; 3] {
        self.background
    }

    /// Whether the current view names a `/BG`.
    pub fn background_is_set(&self) -> bool {
        self.has_background
    }

    /// The background's alpha: 1 for paper, 0 for a transparent poster.
    pub fn background_alpha(&self) -> f32 {
        self.background_alpha
    }

    /// Set the background alpha, clamped to 0..1.
    pub fn set_background_alpha(&mut self, alpha: f32) {
        if alpha.is_finite() {
            self.background_alpha = alpha.clamp(0.0, 1.0);
        }
    }

    /// Override the `Limits` profile used when decoding textures in this viewer.
    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.texture_limits = limits;
        self
    }

    /// Total decoded RGBA8 texture bytes currently resident in this viewer.
    pub fn decoded_texture_bytes(&self) -> u64 {
        self.decoded_texture_bytes
    }

    /// Decode one texture once under the viewer's `Limits` profile. Aggregate
    /// decoded RGBA8 bytes across the scene stay within `max_texture_bytes`; a
    /// failed or over-budget image stays failed so it is not retried on every
    /// draw, and the material still renders with its diffuse colour.
    pub fn decode_texture(&mut self, index: u32) {
        let limits = self.texture_limits;
        self.decode_texture_with_limits(index, &limits);
    }

    /// Decode one texture once under an explicit `Limits` profile, enforcing
    /// `limits.max_texture_bytes` across all decoded textures in the scene.
    pub fn decode_texture_with_limits(&mut self, index: u32, limits: &Limits) {
        let Some(slot) = self.decoded_textures.get_mut(index as usize) else {
            return;
        };
        if !matches!(slot, DecodedTexture::Pending) {
            return;
        }
        // Security invariant (T04-005): enforce limits.max_texture_bytes as
        // the aggregate resident decoded-texture budget across the whole scene
        // (never hardcoded to DESKTOP), passing only the remaining bytes into
        // decode_rgba8 so oversized images fail at the header before allocation.
        let Some(remaining) = limits
            .max_texture_bytes
            .checked_sub(self.decoded_texture_bytes)
        else {
            *slot = DecodedTexture::Failed;
            return;
        };
        if remaining == 0 {
            *slot = DecodedTexture::Failed;
            return;
        }
        let Some(texture) = self.scene.textures.get(index as usize) else {
            *slot = DecodedTexture::Failed;
            return;
        };
        let remaining_limits = Limits {
            max_texture_bytes: remaining,
            ..*limits
        };
        match texture.decode_rgba8(&remaining_limits) {
            Ok(image) => {
                let bytes = image.rgba.len() as u64;
                if bytes <= remaining {
                    self.decoded_texture_bytes = self.decoded_texture_bytes.saturating_add(bytes);
                    *slot = DecodedTexture::Ready(image);
                } else {
                    *slot = DecodedTexture::Failed;
                }
            }
            Err(_) => {
                *slot = DecodedTexture::Failed;
            }
        }
    }

    /// A decoded texture, if it was decoded successfully.
    pub fn texture_image(&self, index: u32) -> Option<&TextureImage> {
        match self.decoded_textures.get(index as usize)? {
            DecodedTexture::Ready(image) => Some(image),
            DecodedTexture::Pending | DecodedTexture::Failed => None,
        }
    }

    /// The viewport size in pixels.
    pub fn viewport(&self) -> (f64, f64) {
        self.viewport
    }

    /// Set the viewport size in pixels.
    pub fn set_viewport(&mut self, width: f64, height: f64) {
        if width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0 {
            self.viewport = (width, height);
        }
    }

    /// The index of the applied `/VA` view, if any.
    pub fn current_view(&self) -> Option<usize> {
        if let LastView::Va(i) = self.last {
            Some(i)
        } else {
            None
        }
    }

    /// The camera-to-world array, exact while the camera is untouched.
    pub fn c2w(&self) -> [f64; 12] {
        self.camera.to_c2w()
    }

    /// Apply a `GoTo3DView` target and return the applied `/VA` index.
    pub fn goto_3d_view(&mut self, target: &GoTo3DViewTarget) -> Option<usize> {
        match target {
            GoTo3DViewTarget::Default => {
                self.apply_default();
                None
            }
            GoTo3DViewTarget::First => {
                if self.views.is_empty() {
                    None
                } else {
                    self.apply_index(0, LastView::Va(0));
                    Some(0)
                }
            }
            GoTo3DViewTarget::Last => {
                let i = self.views.len().checked_sub(1)?;
                self.apply_index(i, LastView::Va(i));
                Some(i)
            }
            GoTo3DViewTarget::Next => match self.last {
                LastView::Va(i) if !self.views.is_empty() => {
                    let j = (i + 1) % self.views.len();
                    self.apply_index(j, LastView::Va(j));
                    Some(j)
                }
                _ => {
                    self.apply_default();
                    None
                }
            },
            GoTo3DViewTarget::Prev => match self.last {
                LastView::Va(i) if !self.views.is_empty() => {
                    let j = (i + self.views.len() - 1) % self.views.len();
                    self.apply_index(j, LastView::Va(j));
                    Some(j)
                }
                _ => {
                    self.apply_default();
                    None
                }
            },
            GoTo3DViewTarget::Index(i) => {
                let i = *i;
                if i < self.views.len() {
                    self.apply_index(i, LastView::Va(i));
                    Some(i)
                } else {
                    None
                }
            }
            GoTo3DViewTarget::Name(name) => {
                let found = self
                    .views
                    .iter()
                    .position(|v| v.internal_name.as_deref().unwrap_or(&v.name) == name);
                if let Some(i) = found {
                    self.apply_index(i, LastView::Va(i));
                    Some(i)
                } else {
                    None
                }
            }
            GoTo3DViewTarget::Direct(view) => {
                let view = (**view).clone();
                self.apply_spec(&view, LastView::Direct);
                None
            }
        }
    }

    /// Reset to the default view and authored node state.
    pub fn reset(&mut self) {
        self.reset_nodes();
        self.cross_sections.clear();
        self.apply_default();
    }

    /// Reframe the whole scene.
    pub fn frame_all(&mut self) {
        self.camera.fit_bounds(&self.scene.bounds);
        self.projection = self.camera.projection;
        self.camera_dirty = true;
    }

    /// Orbit by radians.
    pub fn orbit(&mut self, dyaw_rad: f64, dpitch_rad: f64) {
        self.camera.orbit(dyaw_rad, dpitch_rad);
        self.camera_dirty = true;
    }

    /// Pan by pixels.
    pub fn pan(&mut self, dx_px: f64, dy_px: f64) {
        let (w, h) = self.viewport;
        self.camera.pan(dx_px, dy_px, w, h);
        self.camera_dirty = true;
    }

    /// Zoom by a factor (>1 closer).
    pub fn zoom(&mut self, factor: f64) {
        self.camera.zoom(factor);
        self.camera_dirty = true;
    }

    /// Replace the render mode.
    pub fn set_render_mode(&mut self, mode: RenderMode) {
        self.render_mode = mode;
    }

    /// Replace the lighting scheme.
    pub fn set_lighting(&mut self, scheme: LightingScheme) {
        self.lighting = scheme;
        self.resolved = scheme.resolve();
    }

    /// Replace the cross sections.
    pub fn set_cross_sections(&mut self, sections: Vec<CrossSection>) {
        self.cross_sections = sections;
    }

    /// Add a cross section.
    pub fn add_cross_section(&mut self, section: CrossSection) {
        self.cross_sections.push(section);
    }

    /// The effective opacity of a node.
    pub fn node_opacity(&self, node: u32) -> Option<f32> {
        self.nodes.get(node as usize).map(|n| n.effective_opacity)
    }

    /// The effective visibility of a node.
    pub fn node_visible(&self, node: u32) -> Option<bool> {
        self.nodes.get(node as usize).map(|n| n.effective_visible)
    }

    /// A node by its file name (the key `/NA /N` matches), first if names repeat.
    pub fn node_index(&self, name: &str) -> Option<u32> {
        self.by_name.get(name).and_then(|v| v.first().copied())
    }

    /// Show or hide a node; its children inherit it. A UI's eye toggle.
    pub fn set_node_visible(&mut self, node: u32, visible: bool) {
        if let Some(state) = self.nodes.get_mut(node as usize) {
            state.visible = Some(visible);
            self.recompute_worlds();
        }
    }

    /// A node's opacity, 0..1; its children inherit it. A UI's opacity slider.
    pub fn set_node_opacity(&mut self, node: u32, opacity: f32) {
        if let Some(state) = self.nodes.get_mut(node as usize)
            && opacity.is_finite()
        {
            state.opacity = Some(opacity.clamp(0.0, 1.0));
            self.recompute_worlds();
        }
    }

    /// The world matrix of a node.
    pub fn node_world(&self, node: u32) -> Option<Mat4> {
        self.nodes.get(node as usize).map(|n| n.world)
    }

    /// Camera-relative, sorted draw batches.
    pub fn draw_batches(&self) -> Vec<DrawBatch> {
        let eye = self.camera.eye();
        let transparent = self.render_mode.transparent();
        let mut out = Vec::new();
        for (node_index, node) in self.nodes.iter().enumerate() {
            if !node.effective_visible || node.effective_opacity <= 0.0 {
                continue;
            }
            let scene_node = match self.scene.nodes.get(node_index) {
                Some(n) => n,
                None => continue,
            };
            for &part_index in &scene_node.parts {
                let Some(part) = self.scene.parts.get(part_index as usize) else {
                    continue;
                };
                let material = part
                    .material
                    .and_then(|m| self.scene.materials.get(m as usize));
                let opacity = node.effective_opacity * material.map_or(1.0, |m| m.opacity);
                if opacity <= 0.0 {
                    continue;
                }
                let mut model_rel = node.world;
                let t = node.world.translation_of() - eye;
                model_rel.0[12] = t.x;
                model_rel.0[13] = t.y;
                model_rel.0[14] = t.z;
                let depth = (node.world.translation_of() - eye).dot(self.camera.forward());
                let depth_key = (depth.clamp(-1e9, 1e9) as i64 as u64) & 0xFFFF_FFFF;
                // Opaque: smaller depth first (early Z). Transparent: larger depth
                // first, so the far surface is blended before the near one.
                let depth_key = if transparent {
                    !depth_key & 0xFFFF_FFFF
                } else {
                    depth_key
                };
                let sort_key = (u64::from(transparent) << 63)
                    | (u64::from(part.material.unwrap_or(u32::MAX)) << 32)
                    | depth_key;
                out.push(DrawBatch {
                    part: part_index,
                    node: node_index as u32,
                    material: part.material,
                    first_index: part.first_index,
                    index_count: part.index_count,
                    topology: part.topology,
                    model_rel,
                    opacity,
                    sort_key: if transparent {
                        sort_key
                    } else {
                        sort_key & !(1 << 63)
                    },
                });
            }
        }
        out.sort_unstable_by_key(|b| b.sort_key);
        out
    }

    /// The frame's uniforms.
    pub fn frame_uniforms(&self) -> FrameUniforms {
        let (w, h) = self.viewport;
        let aspect = w / h.max(1e-6);
        let view = self.camera.view_rotation();
        let projection = self.camera.projection_matrix(aspect, &self.scene.bounds);
        let mut uniforms = FrameUniforms {
            view: view.to_cols_f32(),
            projection: projection.to_cols_f32(),
            view_projection: projection.mul(&view).to_cols_f32(),
            eye: self.camera.eye().to_array().map(|v| v as f32),
            near: self.camera.near as f32,
            far: self.camera.far as f32,
            mirror_x: self.camera.mirror_x,
            ..FrameUniforms::default()
        };
        let (near, far) = self
            .camera
            .near_far(aspect, &self.scene.bounds, self.clipping);
        uniforms.near = near as f32;
        uniforms.far = far as f32;
        let resolved = if self.resolved.from_artwork {
            let art = artwork_lights(&self.scene);
            if art.lights.is_empty() && art.ambient == Vec3::ZERO {
                LightingScheme::Cad.resolve().for_camera(&self.camera)
            } else {
                art
            }
        } else {
            self.resolved.for_camera(&self.camera)
        };
        uniforms.ambient = resolved.ambient.to_array().map(|v| v as f32);
        uniforms.light_count = resolved.lights.len().min(8) as u32;
        for (slot, light) in uniforms.lights.iter_mut().zip(resolved.lights.iter()) {
            *slot = GpuLight {
                direction: [
                    light.direction.x as f32,
                    light.direction.y as f32,
                    light.direction.z as f32,
                    0.0,
                ],
                color: [
                    light.color.x as f32,
                    light.color.y as f32,
                    light.color.z as f32,
                    0.0,
                ],
            };
        }
        uniforms.clip_count = self
            .cross_sections
            .iter()
            .filter(|s| s.enabled)
            .take(8)
            .count() as u32;
        for (slot, section) in uniforms
            .clip_planes
            .iter_mut()
            .zip(self.cross_sections.iter().filter(|s| s.enabled))
        {
            *slot = section.plane_vec4();
        }
        uniforms
    }

    fn reset_nodes(&mut self) {
        self.nodes = self.base_nodes.clone();
        self.recompute_worlds();
    }

    fn recompute_worlds(&mut self) {
        for i in 0..self.nodes.len() {
            let (parent_world, parent_visible, parent_opacity) = match self.scene.nodes[i].parent {
                Some(p) => {
                    let p = p as usize;
                    match self.nodes.get(p) {
                        Some(n) => (n.world, n.effective_visible, n.effective_opacity),
                        None => (Mat4::IDENTITY, true, 1.0),
                    }
                }
                None => (Mat4::IDENTITY, true, 1.0),
            };
            let local = self.nodes[i].local;
            let world = parent_world.mul(&local);
            let visible = parent_visible && self.nodes[i].visible.unwrap_or(true);
            let opacity = self.nodes[i]
                .opacity
                .unwrap_or(parent_opacity)
                .clamp(0.0, 1.0);
            self.nodes[i].world = world;
            self.nodes[i].effective_visible = visible;
            self.nodes[i].effective_opacity = opacity;
        }
        // Refresh the scene nodes' cached worlds too? The scene owns the base
        // transforms; the viewer keeps its own copies, so nothing to write back.
    }

    fn apply_default(&mut self) {
        if let Some(i) = self.default_view {
            self.apply_index(i, LastView::Default);
        } else {
            self.reset_nodes();
            self.cross_sections.clear();
            self.background = [1.0, 1.0, 1.0];
            self.has_background = false;
            self.background_alpha = 1.0;
            self.render_mode = RenderMode::default();
            self.lighting = LightingScheme::Artwork;
            self.resolved = self.lighting.resolve();
            self.camera = Camera::fit(&self.scene.bounds, Projection::fit_default());
            self.projection = Projection::fit_default();
            self.clipping = Clipping::Auto;
            self.last = LastView::Default;
            self.camera_dirty = false;
        }
    }

    fn apply_index(&mut self, index: usize, last: LastView) {
        if let Some(view) = self.views.get(index).cloned() {
            self.apply_spec(&view, last);
        }
    }

    fn apply_spec(&mut self, view: &ViewSpec, last: LastView) {
        if view.reset_nodes {
            self.reset_nodes();
        }
        for over in &view.node_overrides {
            self.apply_override(over);
        }
        self.recompute_worlds();

        if let Some(c2w) = view.c2w {
            self.camera = Camera::from_c2w(&c2w, view.co, &self.scene.bounds);
        } else {
            self.camera = Camera::fit(
                &self.scene.bounds,
                view.projection.unwrap_or(Projection::fit_default()),
            );
        }
        self.projection = view.projection.unwrap_or_default().sanitized();
        self.camera.projection = self.projection;
        self.clipping = view.clipping;
        self.camera.clipping = view.clipping;
        self.background = view.background.map(|c| c.clamp(0.0, 1.0));
        self.has_background = view.has_background;
        self.lighting = view.lighting.unwrap_or(LightingScheme::Artwork);
        self.resolved = self.lighting.resolve();
        self.render_mode = view.render_mode.unwrap_or(RenderMode::Solid);
        self.cross_sections = view.cross_sections.clone();
        self.last = last;
        self.camera_dirty = false;
    }

    fn apply_override(&mut self, over: &NodeOverride) {
        let Some(indices) = self.by_name.get(&over.name) else {
            return;
        };
        for &index in indices {
            let Some(state) = self.nodes.get_mut(index as usize) else {
                continue;
            };
            if let Some(visible) = over.visible {
                state.visible = Some(visible);
            }
            if let Some(opacity) = over.opacity {
                state.opacity = Some(opacity.clamp(0.0, 1.0));
            }
            if let Some(m) = over.matrix
                && let Some(mat) = mat4_from_pdf12(&m)
            {
                state.local = mat;
            }
        }
    }
}

fn artwork_lights(scene: &Scene) -> ResolvedLights {
    let mut out = ResolvedLights {
        ambient: Vec3::ZERO,
        lights: Vec::new(),
        from_artwork: false,
    };
    for light in &scene.lights {
        let intensity = f64::from(light.intensity);
        let color = Vec3::new(
            f64::from(light.color[0]),
            f64::from(light.color[1]),
            f64::from(light.color[2]),
        ) * intensity;
        if light.kind == 0 {
            out.ambient += color;
        } else if out.lights.len() < 8 {
            out.lights.push(DirLight {
                direction: light.direction,
                color,
                camera_attached: false,
            });
        }
    }
    out
}

fn mat4_from_pdf12(m: &[f64; 12]) -> Option<Mat4> {
    if !m.iter().all(|v| v.is_finite()) {
        return None;
    }
    Some(Mat4::from_cols(
        Vec3::new(m[0], m[1], m[2]),
        Vec3::new(m[3], m[4], m[5]),
        Vec3::new(m[6], m[7], m[8]),
        Vec3::new(m[9], m[10], m[11]),
    ))
}

/// The world-space AABB of one node's part range, for bounding-box render modes.
pub fn node_bounds(scene: &Scene, node: &Node) -> Option<crate::math::Aabb> {
    let mut out = crate::math::Aabb::EMPTY;
    for &part_index in &node.parts {
        let part = scene.parts.get(part_index as usize)?;
        let indices = match part.topology {
            Topology::Triangles => &scene.triangle_indices,
            Topology::Lines => &scene.line_indices,
            Topology::Points => &scene.point_indices,
        };
        let start = part.first_index as usize;
        let end = start
            .saturating_add(part.index_count as usize)
            .min(indices.len());
        for &i in &indices[start..end] {
            if let Some(v) = scene.vertices.get(i as usize) {
                out.add_point(Vec3::new(v.pos[0] as f64, v.pos[1] as f64, v.pos[2] as f64));
            }
        }
    }
    if out.is_empty() { None } else { Some(out) }
}
