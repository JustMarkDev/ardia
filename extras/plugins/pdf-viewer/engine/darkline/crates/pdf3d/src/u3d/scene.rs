//! U3D scene-graph declarations: nodes, modifier chains' resources, shaders,
//! materials, textures, lights and view resources. Continuation blocks are
//! handled in [`super`] after every declaration has been seen.

use crate::budget::{Budget, Limits};
use crate::error::{Error, Result};
use crate::math::{Mat4, Vec3};
use crate::u3d::blocks::{Block, Cursor};

/// A node's extra fields after name and parents.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum NodeTail {
    Group,
    Model {
        resource: String,
        visibility: u32,
    },
    Light {
        resource: String,
    },
    View {
        resource: String,
        attrs: u32,
        near: f32,
        far: f32,
        projection: ViewProjection,
        viewport: [f32; 4],
    },
}

/// A View Node's projection choice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ViewProjection {
    Perspective(f32),
    Orthographic(f32),
    Vector([f32; 3]),
}

/// A node declaration before the graph is expanded.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RawNode {
    pub name: String,
    pub parents: Vec<(String, Mat4)>,
    pub tail: NodeTail,
}

/// A Shading Modifier.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RawShading {
    pub name: String,
    pub chain_index: u32,
    pub attrs: u32,
    pub lists: Vec<Vec<String>>,
}

/// One texture layer bound by a Lit Texture Shader.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TextureBinding {
    pub name: String,
    pub intensity: f32,
    pub blend: u8,
    pub source: u8,
    pub constant: f32,
    pub mode: u8,
}

/// A Lit Texture Shader.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RawShader {
    pub name: String,
    pub attrs: u32,
    pub alpha_ref: f32,
    pub alpha_func: u32,
    pub blend: u32,
    pub pass_flags: u32,
    pub channels: u32,
    pub alpha_channels: u32,
    pub material: String,
    pub textures: Vec<TextureBinding>,
}

/// A Material Resource.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RawMaterial {
    pub name: String,
    pub attrs: u32,
    pub ambient: [f32; 3],
    pub diffuse: [f32; 3],
    pub specular: [f32; 3],
    pub emissive: [f32; 3],
    pub reflectivity: f32,
    pub opacity: f32,
}

/// One continuation image of a texture.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ContImage {
    pub compression: u8,
    pub channels: u8,
    pub attrs: u16,
    pub expected: Option<u64>,
    pub urls: Vec<String>,
    pub data: Vec<u8>,
}

/// A Texture Resource Declaration.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RawTexture {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub image_type: u8,
    pub images: Vec<ContImage>,
}

/// A Light Resource.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RawLight {
    pub name: String,
    pub attrs: u32,
    pub kind: u8,
    pub color: [f32; 4],
    pub attenuation: [f32; 3],
    pub spot_angle: f32,
    pub intensity: f32,
}

/// A View Resource.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RawViewResource {
    pub name: String,
    pub passes: Vec<ViewPass>,
}

/// One pass of a View Resource.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ViewPass {
    pub root: String,
    pub attrs: u32,
    pub fog_mode: u32,
    pub fog_color: [f32; 4],
    pub fog_near: f32,
    pub fog_far: f32,
}

/// Parse a Group/Model/Light/View Node block.
pub(crate) fn parse_node(
    block: Block<'_>,
    kind: u32,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<RawNode> {
    let mut cursor = Cursor::new(block.data, limits.max_string);
    let name = cursor.string()?;
    let parent_count = cursor.u32()?;
    if parent_count > limits.max_nodes {
        return Err(Error::limit("parent count"));
    }
    let mut parents = Vec::new();
    parents
        .try_reserve_exact(parent_count as usize)
        .map_err(|_| Error::limit("parent allocation"))?;
    for _ in 0..parent_count {
        budget.tick_op()?;
        let parent = cursor.string()?;
        let mut m = [0.0f64; 16];
        for slot in &mut m {
            *slot = cursor.f32()? as f64;
        }
        if !m.iter().all(|v| v.is_finite() && v.abs() <= 1e6) {
            return Err(Error::invalid("non-finite node transform"));
        }
        // Column-major: the last row of a column-vector affine matrix is
        // (0,0,0,1), i.e. m[3], m[7], m[11] == 0 and m[15] == 1.
        if (m[3]).abs() > 1e-6
            || (m[7]).abs() > 1e-6
            || (m[11]).abs() > 1e-6
            || (m[15] - 1.0).abs() > 1e-6
        {
            return Err(Error::invalid("projective node transform"));
        }
        parents.push((parent, Mat4::from_cols_array(m)));
    }
    let tail = match kind {
        super::blocks::MODEL_NODE => {
            let resource = cursor.string()?;
            let visibility = cursor.u32()?;
            NodeTail::Model {
                resource,
                visibility,
            }
        }
        super::blocks::LIGHT_NODE => NodeTail::Light {
            resource: cursor.string()?,
        },
        super::blocks::VIEW_NODE => {
            let resource = cursor.string()?;
            let attrs = cursor.u32()?;
            let near = cursor.f32()?;
            let far = cursor.f32()?;
            let projection = match attrs & 0x6 {
                0 => ViewProjection::Perspective(cursor.f32()?),
                2 => ViewProjection::Orthographic(cursor.f32()?),
                _ => ViewProjection::Vector([cursor.f32()?, cursor.f32()?, cursor.f32()?]),
            };
            let viewport = [cursor.f32()?, cursor.f32()?, cursor.f32()?, cursor.f32()?];
            skip_backdrops(&mut cursor, budget, limits)?;
            skip_backdrops(&mut cursor, budget, limits)?;
            NodeTail::View {
                resource,
                attrs,
                near,
                far,
                projection,
                viewport,
            }
        }
        _ => NodeTail::Group,
    };
    Ok(RawNode {
        name,
        parents,
        tail,
    })
}

fn skip_backdrops(cursor: &mut Cursor<'_>, budget: &mut Budget<'_>, limits: &Limits) -> Result<()> {
    let count = cursor.u32()?;
    if count > limits.max_materials {
        return Err(Error::limit("backdrop count"));
    }
    for _ in 0..count {
        budget.tick_op()?;
        let _texture = cursor.string()?;
        for _ in 0..8 {
            cursor.f32()?;
        }
    }
    Ok(())
}

/// Parse a Shading Modifier.
pub(crate) fn parse_shading(
    block: Block<'_>,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<RawShading> {
    let mut cursor = Cursor::new(block.data, limits.max_string);
    let name = cursor.string()?;
    let chain_index = cursor.u32()?;
    let attrs = cursor.u32()?;
    let list_count = cursor.u32()?;
    if list_count > limits.max_materials {
        return Err(Error::limit("shader list count"));
    }
    let mut lists = Vec::new();
    lists
        .try_reserve_exact(list_count as usize)
        .map_err(|_| Error::limit("shader list allocation"))?;
    for _ in 0..list_count {
        budget.tick_op()?;
        let shader_count = cursor.u32()?;
        if shader_count > limits.max_materials {
            return Err(Error::limit("shader count"));
        }
        let mut list = Vec::new();
        list.try_reserve_exact(shader_count as usize)
            .map_err(|_| Error::limit("shader allocation"))?;
        for _ in 0..shader_count {
            list.push(cursor.string()?);
        }
        lists.push(list);
    }
    Ok(RawShading {
        name,
        chain_index,
        attrs,
        lists,
    })
}

/// Parse a Lit Texture Shader.
pub(crate) fn parse_shader(
    block: Block<'_>,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<RawShader> {
    let mut cursor = Cursor::new(block.data, limits.max_string);
    let name = cursor.string()?;
    let attrs = cursor.u32()?;
    let alpha_ref = cursor.f32()?;
    let alpha_func = cursor.u32()?;
    let blend = cursor.u32()?;
    let pass_flags = cursor.u32()?;
    let channels = cursor.u32()?;
    let alpha_channels = cursor.u32()?;
    let material = cursor.string()?;
    let active = (channels & 0xFF).count_ones();
    let mut textures = Vec::new();
    textures
        .try_reserve_exact(active as usize)
        .map_err(|_| Error::limit("texture binding allocation"))?;
    for bit in 0..8u32 {
        if channels & (1 << bit) == 0 {
            continue;
        }
        budget.tick_op()?;
        let texture = cursor.string()?;
        let intensity = cursor.f32()?;
        let blend_func = cursor.u8()?;
        let source = cursor.u8()?;
        let constant = cursor.f32()?;
        let mode = cursor.u8()?;
        // Two column-major 4×4 matrices (texture transform and wrap), then the
        // repeat mask. The matrices are not needed for the base colour but must
        // be consumed exactly.
        for _ in 0..32 {
            cursor.f32()?;
        }
        let _repeat = cursor.u8()?;
        textures.push(TextureBinding {
            name: texture,
            intensity,
            blend: blend_func,
            source,
            constant,
            mode,
        });
    }
    Ok(RawShader {
        name,
        attrs,
        alpha_ref,
        alpha_func,
        blend,
        pass_flags,
        channels,
        alpha_channels,
        material,
        textures,
    })
}

/// Parse a Material Resource.
pub(crate) fn parse_material(
    block: Block<'_>,
    limits: &Limits,
    _budget: &mut Budget<'_>,
) -> Result<RawMaterial> {
    let mut cursor = Cursor::new(block.data, limits.max_string);
    let name = cursor.string()?;
    let attrs = cursor.u32()?;
    let mut ambient = [0.0f32; 3];
    let mut diffuse = [0.0f32; 3];
    let mut specular = [0.0f32; 3];
    let mut emissive = [0.0f32; 3];
    for slot in &mut ambient {
        *slot = crate::math::clamp_finite(cursor.f32()? as f64, 0.0, 1.0, 0.0) as f32;
    }
    for slot in &mut diffuse {
        *slot = crate::math::clamp_finite(cursor.f32()? as f64, 0.0, 1.0, 0.0) as f32;
    }
    for slot in &mut specular {
        *slot = crate::math::clamp_finite(cursor.f32()? as f64, 0.0, 1.0, 0.0) as f32;
    }
    for slot in &mut emissive {
        *slot = crate::math::clamp_finite(cursor.f32()? as f64, 0.0, 1.0, 0.0) as f32;
    }
    let reflectivity = crate::math::clamp_finite(cursor.f32()? as f64, 0.0, 1.0, 0.0) as f32;
    let opacity = crate::math::clamp_finite(cursor.f32()? as f64, 0.0, 1.0, 1.0) as f32;
    Ok(RawMaterial {
        name,
        attrs,
        ambient,
        diffuse,
        specular,
        emissive,
        reflectivity,
        opacity,
    })
}

/// Parse a Texture Resource Declaration.
pub(crate) fn parse_texture(
    block: Block<'_>,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<RawTexture> {
    let mut cursor = Cursor::new(block.data, limits.max_string);
    let name = cursor.string()?;
    let height = cursor.u32()?;
    let width = cursor.u32()?;
    if width == 0
        || height == 0
        || width > limits.max_texture_dim
        || height > limits.max_texture_dim
        || u64::from(width) * u64::from(height) > limits.max_texture_pixels
    {
        return Err(Error::limit("texture dimensions"));
    }
    let image_type = cursor.u8()?;
    let count = cursor.u32()?;
    if count > 32 {
        return Err(Error::limit("texture continuation count"));
    }
    let mut images = Vec::new();
    images
        .try_reserve_exact(count as usize)
        .map_err(|_| Error::limit("texture allocation"))?;
    for _ in 0..count {
        budget.tick_op()?;
        let compression = cursor.u8()?;
        let channels = cursor.u8()?;
        let attrs = cursor.u16()?;
        let (expected, urls) = if attrs & 1 != 0 {
            let n = cursor.u32()?;
            if n > 64 {
                return Err(Error::limit("texture URL count"));
            }
            let mut urls = Vec::new();
            urls.try_reserve_exact(n as usize)
                .map_err(|_| Error::limit("texture URL allocation"))?;
            for _ in 0..n {
                urls.push(cursor.string()?);
            }
            (None, urls)
        } else {
            let n = cursor.u32()?;
            if u64::from(n) > limits.max_texture_encoded {
                return Err(Error::limit("texture byte count"));
            }
            (Some(u64::from(n)), Vec::new())
        };
        images.push(ContImage {
            compression,
            channels,
            attrs,
            expected,
            urls,
            data: Vec::new(),
        });
    }
    Ok(RawTexture {
        name,
        width,
        height,
        image_type,
        images,
    })
}

/// Parse a Light Resource.
pub(crate) fn parse_light(
    block: Block<'_>,
    limits: &Limits,
    _budget: &mut Budget<'_>,
) -> Result<RawLight> {
    let mut cursor = Cursor::new(block.data, limits.max_string);
    let name = cursor.string()?;
    let attrs = cursor.u32()?;
    let kind = cursor.u8()?;
    let mut color = [0.0f32; 4];
    for slot in &mut color {
        *slot = crate::math::clamp_finite(cursor.f32()? as f64, 0.0, 1.0, 0.0) as f32;
    }
    let mut attenuation = [0.0f32; 3];
    for slot in &mut attenuation {
        *slot = crate::math::clamp_finite(cursor.f32()? as f64, 0.0, 1e6, 0.0) as f32;
    }
    let spot_angle = crate::math::clamp_finite(cursor.f32()? as f64, 0.0, 180.0, 0.0) as f32;
    let intensity = crate::math::clamp_finite(cursor.f32()? as f64, -1e6, 1e6, 1.0) as f32;
    Ok(RawLight {
        name,
        attrs,
        kind,
        color,
        attenuation,
        spot_angle,
        intensity,
    })
}

/// Parse a View Resource.
pub(crate) fn parse_view_resource(
    block: Block<'_>,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<RawViewResource> {
    let mut cursor = Cursor::new(block.data, limits.max_string);
    let name = cursor.string()?;
    let count = cursor.u32()?;
    if count > 32 {
        return Err(Error::limit("view pass count"));
    }
    let mut passes = Vec::new();
    passes
        .try_reserve_exact(count as usize)
        .map_err(|_| Error::limit("view pass allocation"))?;
    for _ in 0..count {
        budget.tick_op()?;
        let root = cursor.string()?;
        let attrs = cursor.u32()?;
        let fog_mode = cursor.u32()?;
        let fog_color = [cursor.f32()?, cursor.f32()?, cursor.f32()?, cursor.f32()?];
        let fog_near = cursor.f32()?;
        let fog_far = cursor.f32()?;
        passes.push(ViewPass {
            root,
            attrs,
            fog_mode,
            fog_color,
            fog_near,
            fog_far,
        });
    }
    Ok(RawViewResource { name, passes })
}

/// The camera-to-world 12-number form of a U3D column-major matrix.
pub(crate) fn c2w_from_matrix(m: Mat4) -> [f64; 12] {
    [
        m.0[0], m.0[1], m.0[2], m.0[4], m.0[5], m.0[6], m.0[8], m.0[9], m.0[10], m.0[12], m.0[13],
        m.0[14],
    ]
}

/// The direction a light node points: its local +Z (a U3D gap; exporters use
/// the node transform).
pub(crate) fn light_direction(m: Mat4) -> Vec3 {
    m.transform_vector(Vec3::Z).normalize_or(Vec3::Z)
}
