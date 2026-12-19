//! FileStructureGlobals: colours, pictures, textures, materials, styles and the
//! reference coordinate systems an RI's local transform points at.
//!
//! Colour and picture indices are biased the way real writers emit them: colour
//! slots are three doubles each (wire = 3*i + 1), every other array is one
//! entry per element (wire = i + 1, 0 = none).

use super::bitstream::PrcBitReader;
use crate::budget::{Budget, Limits};
use crate::error::{Error, Result};
use crate::math::Mat4;
use crate::scene::TextureData;

/// A picture after its block has been resolved to a PNG or JPEG file.
pub struct Picture {
    /// Encoded PNG/JPEG bytes, or None for a format this build cannot use.
    pub data: Option<TextureData>,
}

/// One material entry: a generic material or a texture application over one.
pub struct MatDef {
    /// True for a TextureApplication (711), false for a Material (702).
    pub textured: bool,
    /// The generic material this 711 wraps (index into materials).
    pub base: Option<usize>,
    /// Texture definition index for a 711 entry.
    pub texture: Option<usize>,
    /// Ambient RGB.
    pub ambient: [f32; 3],
    /// Diffuse RGB.
    pub diffuse: [f32; 3],
    /// Emissive RGB.
    pub emissive: [f32; 3],
    /// Specular RGB.
    pub specular: [f32; 3],
    /// OpenGL-style shininess exponent.
    pub shininess: f64,
    /// Ambient, diffuse, emissive and specular alpha.
    pub alphas: [f64; 4],
}

impl Default for MatDef {
    fn default() -> Self {
        Self {
            textured: false,
            base: None,
            texture: None,
            ambient: [0.75; 3],
            diffuse: [0.7; 3],
            emissive: [0.0; 3],
            specular: [0.0; 3],
            shininess: 0.0,
            alphas: [1.0; 4],
        }
    }
}

/// One texture definition, reduced to what a CPU sampler needs.
pub struct TextureDef {
    /// Picture index, if one was named.
    pub picture: Option<usize>,
    /// 1, 2 or 3 dimensions (only 2 is used by CAD).
    pub dimension: u8,
    /// U wrapping mode.
    pub wrap_s: i32,
    /// V wrapping mode.
    pub wrap_v: i32,
}

/// A style's paint: a flat colour or a material/texture chain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
    /// Straight sRGB RGBA.
    Color([f32; 4]),
    /// Index into the globals' materials.
    Material(usize),
}

/// One Style entity.
pub struct StyleDef {
    /// Colour or material.
    pub paint: Paint,
    /// Transparency, 0 (clear) to 255 (opaque).
    pub transparency: Option<u8>,
    /// Rendering flags: 0x1 special cull, 0x2 front, 0x4 back, 0x8 no light.
    pub rendering: u8,
    /// Line width in millimetres.
    pub line_width: f64,
}

/// The globals of one FileStructure.
pub struct Globals {
    /// Flat RGB colours.
    pub colors: Vec<[f32; 3]>,
    /// Pictures in declaration order.
    pub pictures: Vec<Picture>,
    /// Texture definitions.
    pub textures: Vec<TextureDef>,
    /// Materials, both 702 and 711 entries.
    pub materials: Vec<MatDef>,
    /// Styles.
    pub styles: Vec<StyleDef>,
    /// Reference coordinate systems (local transforms for RIs).
    pub coord_systems: Vec<Mat4>,
    /// Non-fatal problems, appended to the scene's warnings.
    pub warnings: Vec<String>,
}

#[derive(Clone, Copy)]
pub(crate) struct Graphics {
    pub(crate) style: Option<u32>,
    pub(crate) behavior: u16,
}

#[derive(Default)]
pub(crate) struct State {
    pub(crate) name: String,
    pub(crate) graphics: Option<Graphics>,
}

/// Parse the schema block and the Globals entity.
pub fn parse(
    bytes: &[u8],
    _authoring: u32,
    limits: &Limits,
    budget: &mut Budget<'_>,
    fs_pictures: &[Vec<u8>],
    header_pictures: &[Vec<u8>],
) -> Result<Globals> {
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
    if tag != 303 {
        return Err(Error::invalid("PRC globals tag"));
    }
    let mut state = State::default();
    let _name = read_base(&mut reader, &mut state, false, limits)?;

    let referenced = reader.read_u32()?;
    if referenced > 1024 {
        return Err(Error::limit("PRC referenced FileStructures"));
    }
    for _ in 0..referenced {
        let _uuid = reader.read_uuid()?;
    }
    let _chord = reader.read_double()?;
    let _angle = reader.read_double()?;

    read_fonts(&mut reader, limits, budget)?;

    let color_count = count(&mut reader, limits)?;
    let mut colors = alloc::<[f32; 3]>(color_count, "PRC colours")?;
    for _ in 0..color_count {
        budget.tick_op()?;
        let color = [
            reader.read_double()?,
            reader.read_double()?,
            reader.read_double()?,
        ];
        if !color.iter().all(|v| v.is_finite()) {
            return Err(Error::invalid("non-finite PRC colour"));
        }
        colors.push([
            color[0].clamp(0.0, 1.0) as f32,
            color[1].clamp(0.0, 1.0) as f32,
            color[2].clamp(0.0, 1.0) as f32,
        ]);
    }

    let mut globals = Globals {
        colors,
        pictures: Vec::new(),
        textures: Vec::new(),
        materials: Vec::new(),
        styles: Vec::new(),
        coord_systems: Vec::new(),
        warnings: Vec::new(),
    };

    let picture_count = count(&mut reader, limits)?;
    globals
        .pictures
        .try_reserve_exact(picture_count)
        .map_err(|_| Error::limit("PRC picture allocation"))?;
    for _ in 0..picture_count {
        budget.tick_op()?;
        globals.pictures.push(read_picture(
            &mut reader,
            &mut state,
            limits,
            budget,
            fs_pictures,
            header_pictures,
        )?);
    }

    let texture_count = count(&mut reader, limits)?;
    globals
        .textures
        .try_reserve_exact(texture_count)
        .map_err(|_| Error::limit("PRC texture allocation"))?;
    for _ in 0..texture_count {
        budget.tick_op()?;
        globals
            .textures
            .push(read_texture(&mut reader, &mut state, limits, budget)?);
    }

    let material_count = count(&mut reader, limits)?;
    globals
        .materials
        .try_reserve_exact(material_count)
        .map_err(|_| Error::limit("PRC material allocation"))?;
    for _ in 0..material_count {
        budget.tick_op()?;
        let material = read_material(&mut reader, &mut state, &globals.colors, limits)?;
        globals.materials.push(material);
    }

    let line_patterns = count(&mut reader, limits)?;
    for _ in 0..line_patterns {
        budget.tick_op()?;
        read_line_pattern(&mut reader, &mut state, limits)?;
    }

    let style_count = count(&mut reader, limits)?;
    globals
        .styles
        .try_reserve_exact(style_count)
        .map_err(|_| Error::limit("PRC style allocation"))?;
    for _ in 0..style_count {
        budget.tick_op()?;
        let style = read_style(&mut reader, &mut state, &globals, limits)?;
        globals.styles.push(style);
    }

    let fill_patterns = count(&mut reader, limits)?;
    for _ in 0..fill_patterns {
        budget.tick_op()?;
        read_fill_pattern(&mut reader, &mut state, limits, budget)?;
    }

    let coord_count = count(&mut reader, limits)?;
    globals
        .coord_systems
        .try_reserve_exact(coord_count)
        .map_err(|_| Error::limit("PRC coordinate system allocation"))?;
    for _ in 0..coord_count {
        budget.tick_op()?;
        let tag = reader.read_u32()?;
        if tag != 240 {
            return Err(Error::invalid("PRC coordinate system tag"));
        }
        let _name = read_graphics_named(&mut reader, &mut state, limits)?;
        let _local = reader.read_u32()?;
        let _tess = reader.read_u32()?;
        let matrix = read_transformation(&mut reader)?;
        skip_user_data(&mut reader)?;
        globals.coord_systems.push(matrix);
    }
    skip_user_data(&mut reader)?;
    Ok(globals)
}

fn read_fonts(
    reader: &mut PrcBitReader<'_>,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<()> {
    let _default = reader.read_string()?;
    let n = count(reader, limits)?;
    if n > 4096 {
        return Err(Error::limit("PRC font count"));
    }
    for _ in 0..n {
        budget.tick_op()?;
        let _name = reader.read_string()?;
        let _charset = reader.read_u32()?;
        let keys = count(reader, limits)?;
        for _ in 0..keys {
            let _size = reader.read_u32()?;
            let _attrs = reader.read_u8()?;
        }
    }
    Ok(())
}

fn read_picture(
    reader: &mut PrcBitReader<'_>,
    state: &mut State,
    limits: &Limits,
    budget: &mut Budget<'_>,
    fs_pictures: &[Vec<u8>],
    header_pictures: &[Vec<u8>],
) -> Result<Picture> {
    let tag = reader.read_u32()?;
    if tag != 703 {
        return Err(Error::invalid("PRC picture tag"));
    }
    let _name = read_base(reader, state, false, limits)?;
    let format = reader.read_i32()?;
    let index = reader.read_u32()?;
    let width = reader.read_u32()?;
    let height = reader.read_u32()?;
    let block = if index == 0 {
        None
    } else {
        let i = (index - 1) as usize;
        fs_pictures.get(i).or_else(|| header_pictures.get(i))
    };
    let Some(block) = block else {
        return Ok(Picture { data: None });
    };
    let data = match format {
        0 | 1 => Some(TextureData {
            name: String::new(),
            width,
            height,
            image_type: format as u8,
            encoded: block.clone(),
            expected_bytes: None,
        }),
        2..=5 => {
            let components = match format {
                2 => 3usize,
                3 => 4,
                4 => 1,
                _ => 2,
            };
            let expected = (width as usize)
                .checked_mul(height as usize)
                .and_then(|p| p.checked_mul(components))
                .ok_or_else(|| Error::limit("PRC picture dimensions"))?;
            if width == 0
                || height == 0
                || width > limits.max_texture_dim
                || height > limits.max_texture_dim
                || expected as u64 > limits.max_texture_bytes
            {
                return Err(Error::limit("PRC picture dimensions"));
            }
            let inflated = match crate::budget::inflate_bounded(block, limits, budget) {
                Ok(raw) => raw,
                Err(_) if block.len() == expected => block.clone(),
                Err(error) => return Err(error),
            };
            if inflated.len() != expected {
                return Ok(Picture { data: None });
            }
            match raw_png(width, height, components, &inflated) {
                Ok(encoded) => Some(TextureData {
                    name: String::new(),
                    width,
                    height,
                    image_type: 0x0f,
                    encoded,
                    expected_bytes: None,
                }),
                Err(_) => None,
            }
        }
        _ => None,
    };
    Ok(Picture { data })
}

fn raw_to_rgba(width: u32, height: u32, components: usize, raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for y in (0..height as usize).rev() {
        for x in 0..width as usize {
            let i = (y * width as usize + x) * components;
            let (r, g, b, a) = match components {
                3 => (raw[i], raw[i + 1], raw[i + 2], 255),
                4 => (raw[i], raw[i + 1], raw[i + 2], raw[i + 3]),
                1 => (raw[i], raw[i], raw[i], 255),
                _ => (raw[i], raw[i], raw[i], raw[i + 1]),
            };
            out.extend_from_slice(&[r, g, b, a]);
        }
    }
    out
}

fn raw_png(width: u32, height: u32, components: usize, raw: &[u8]) -> Result<Vec<u8>> {
    let rgba = raw_to_rgba(width, height, components, raw);
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|_| Error::invalid("PRC picture PNG header"))?;
        writer
            .write_image_data(&rgba)
            .map_err(|_| Error::invalid("PRC picture PNG data"))?;
    }
    Ok(out)
}

fn read_texture(
    reader: &mut PrcBitReader<'_>,
    state: &mut State,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<TextureDef> {
    let tag = reader.read_u32()?;
    if tag != 712 {
        return Err(Error::invalid("PRC texture tag"));
    }
    let _name = read_base(reader, state, true, limits)?;
    let picture = reader.read_u32()?;
    let dimension = reader.read_u8()?;
    let mapping = reader.read_i32()?;
    if mapping == 3 {
        let _operator = reader.read_i32()?;
        if reader.read_bool()? {
            let _ = read_transformation(reader)?;
        }
    }
    let _attributes = reader.read_u32()?;
    let intensities = count(reader, limits)?;
    for _ in 0..intensities {
        let _ = reader.read_double()?;
    }
    let components = count(reader, limits)?;
    for _ in 0..components {
        let _ = reader.read_u8()?;
    }
    let function = reader.read_i32()?;
    if function == 3 {
        for _ in 0..4 {
            let _ = reader.read_double()?;
        }
    }
    let blend_src = reader.read_i32()?;
    if blend_src != 0 {
        let _ = reader.read_i32()?;
    }
    let blend_alpha = reader.read_i32()?;
    if blend_alpha != 0 {
        let _ = reader.read_i32()?;
    }
    let mode = reader.read_u8()?;
    if mode & 0x2 != 0 {
        let _test = reader.read_i32()?;
        let _reference = reader.read_double()?;
    }
    let wrap_s = reader.read_i32()?;
    let mut wrap_v = wrap_s;
    if dimension > 1 {
        wrap_v = reader.read_i32()?;
    }
    if dimension > 2 {
        let _wrap_r = reader.read_i32()?;
    }
    if reader.read_bool()? {
        let tag = reader.read_u32()?;
        if tag != 713 {
            return Err(Error::invalid("PRC texture transformation tag"));
        }
        let _invert_s = reader.read_bool()?;
        let _invert_t = reader.read_bool()?;
        if reader.read_bool()? {
            return Err(Error::unsupported("PRC 2D texture transformation"));
        }
    }
    budget.tick_op()?;
    Ok(TextureDef {
        picture: picture.checked_sub(1).map(|i| i as usize),
        dimension,
        wrap_s,
        wrap_v,
    })
}

fn read_material(
    reader: &mut PrcBitReader<'_>,
    state: &mut State,
    colors: &[[f32; 3]],
    limits: &Limits,
) -> Result<MatDef> {
    let tag = reader.read_u32()?;
    let _name = read_base(reader, state, true, limits)?;
    if tag == 711 {
        let base = reader.read_u32()?;
        let texture = reader.read_u32()?;
        let _next = reader.read_u32()?;
        let _uv = reader.read_u32()?;
        return Ok(MatDef {
            textured: true,
            base: base.checked_sub(1).map(|i| i as usize),
            texture: texture.checked_sub(1).map(|i| i as usize),
            ..MatDef::default()
        });
    }
    if tag != 702 {
        return Err(Error::invalid("PRC material tag"));
    }
    let ambient = reader.read_u32()?;
    let diffuse = reader.read_u32()?;
    let emissive = reader.read_u32()?;
    let specular = reader.read_u32()?;
    let shininess = reader.read_double()?;
    let alphas = [
        reader.read_double()?,
        reader.read_double()?,
        reader.read_double()?,
        reader.read_double()?,
    ];
    let mut material = MatDef {
        shininess,
        alphas,
        ..MatDef::default()
    };
    if let Some(c) = color_at(colors, ambient) {
        material.ambient = c;
    }
    if let Some(c) = color_at(colors, diffuse) {
        material.diffuse = c;
    }
    if let Some(c) = color_at(colors, emissive) {
        material.emissive = c;
    }
    if let Some(c) = color_at(colors, specular) {
        material.specular = c;
    }
    Ok(material)
}

fn read_line_pattern(
    reader: &mut PrcBitReader<'_>,
    state: &mut State,
    limits: &Limits,
) -> Result<()> {
    let tag = reader.read_u32()?;
    if tag != 721 {
        return Err(Error::invalid("PRC line pattern tag"));
    }
    let _name = read_base(reader, state, true, limits)?;
    let n = count(reader, limits)?;
    for _ in 0..n {
        let _ = reader.read_double()?;
    }
    let _start = reader.read_double()?;
    let _real = reader.read_bool()?;
    Ok(())
}

fn read_style(
    reader: &mut PrcBitReader<'_>,
    state: &mut State,
    globals: &Globals,
    limits: &Limits,
) -> Result<StyleDef> {
    let tag = reader.read_u32()?;
    if tag != 701 {
        return Err(Error::invalid("PRC style tag"));
    }
    let _name = read_base(reader, state, true, limits)?;
    let line_width = reader.read_double()?;
    let _vpicture = reader.read_bool()?;
    let _pattern = reader.read_u32()?;
    let is_material = reader.read_bool()?;
    let index = reader.read_u32()?;
    let transparency = if reader.read_bool()? {
        Some(reader.read_u8()?)
    } else {
        None
    };
    let rendering = if reader.read_bool()? {
        reader.read_u8()?
    } else {
        0
    };
    if reader.read_bool()? {
        let _ = reader.read_u8()?;
    }
    if reader.read_bool()? {
        let _ = reader.read_u8()?;
    }
    let paint = if is_material {
        if index == 0 || index as usize > globals.materials.len() {
            Paint::Color([0.7, 0.7, 0.7, 1.0])
        } else {
            Paint::Material((index - 1) as usize)
        }
    } else {
        let rgb = color_at(&globals.colors, index).unwrap_or([0.0; 3]);
        let alpha = transparency.map_or(1.0, |t| f32::from(t) / 255.0);
        Paint::Color([rgb[0], rgb[1], rgb[2], alpha])
    };
    Ok(StyleDef {
        paint,
        transparency,
        rendering,
        line_width,
    })
}

fn read_fill_pattern(
    reader: &mut PrcBitReader<'_>,
    state: &mut State,
    limits: &Limits,
    budget: &mut Budget<'_>,
) -> Result<()> {
    let tag = reader.read_u32()?;
    match tag {
        723 => {
            let _name = read_base(reader, state, true, limits)?;
            let _next = reader.read_u32()?;
            let _pitch = reader.read_double()?;
            let _offset = reader.read_bool()?;
            let _color = reader.read_i32()?;
        }
        724 => {
            let _name = read_base(reader, state, true, limits)?;
            let _next = reader.read_u32()?;
            let n = count(reader, limits)?;
            for _ in 0..n {
                budget.tick_op()?;
                for _ in 0..4 {
                    let _ = reader.read_double()?;
                }
                let _angle = reader.read_double()?;
                let _style = reader.read_u32()?;
            }
        }
        725 => {
            let _name = read_base(reader, state, true, limits)?;
            let _next = reader.read_u32()?;
            let _material = reader.read_bool()?;
            let _index = reader.read_i32()?;
        }
        726 => return Err(Error::unsupported("PRC VPicture fill pattern")),
        _ => return Err(Error::unsupported("PRC fill pattern")),
    }
    Ok(())
}

pub(crate) fn read_base(
    reader: &mut PrcBitReader<'_>,
    state: &mut State,
    referenceable: bool,
    limits: &Limits,
) -> Result<String> {
    let attributes = reader.read_u32()?;
    for _ in 0..attributes {
        skip_attribute(reader, limits)?;
    }
    let name = if reader.read_bool()? {
        state.name.clone()
    } else {
        let name = reader.read_string()?;
        state.name = name.clone();
        name
    };
    if referenceable {
        let _nonpersistent = reader.read_u32()?;
        let _cad = reader.read_u32()?;
        let _unique = reader.read_u32()?;
    }
    Ok(name)
}

/// Skip an entity's `AttributeData` array.
pub(crate) fn skip_attribute_data(reader: &mut PrcBitReader<'_>, limits: &Limits) -> Result<()> {
    let attributes = reader.read_u32()?;
    for _ in 0..attributes {
        skip_attribute(reader, limits)?;
    }
    Ok(())
}

fn skip_attribute(reader: &mut PrcBitReader<'_>, limits: &Limits) -> Result<()> {
    let tag = reader.read_u32()?;
    if tag != 201 {
        return Err(Error::invalid("PRC attribute tag"));
    }
    let _title = read_attribute_entry(reader, limits)?;
    let keys = count(reader, limits)?;
    for _ in 0..keys {
        let _key = read_attribute_entry(reader, limits)?;
        let kind = reader.read_u32()?;
        match kind {
            0 => {}
            1 => {
                let _ = reader.read_i32()?;
            }
            2 => {
                let _ = reader.read_double()?;
            }
            3 => {
                let _ = reader.read_u32()?;
            }
            4 => {
                let _ = reader.read_string()?;
            }
            5 => {
                let _ = reader.read_u32()?;
                let _ = reader.read_u32()?;
            }
            _ => return Err(Error::invalid("PRC attribute type")),
        }
    }
    Ok(())
}

fn read_attribute_entry(reader: &mut PrcBitReader<'_>, _limits: &Limits) -> Result<String> {
    if reader.read_bool()? {
        let _id = reader.read_u32()?;
        Ok(String::new())
    } else {
        reader.read_string()
    }
}

/// The graphics content of a referenceable, graphics-bearing entity, with its name.
pub(crate) fn read_graphics_named(
    reader: &mut PrcBitReader<'_>,
    state: &mut State,
    limits: &Limits,
) -> Result<(String, Option<u32>, u16, bool)> {
    let name = read_base(reader, state, true, limits)?;
    let same = reader.read_bool()?;
    let graphics = if same {
        state.graphics.unwrap_or(Graphics {
            style: None,
            behavior: 0x0001,
        })
    } else {
        let _layer = reader.read_u32()?;
        let style = reader.read_u32()?;
        let low = reader.read_u8()?;
        let high = reader.read_u8()?;
        let graphics = Graphics {
            style: style.checked_sub(1),
            behavior: u16::from(low) | u16::from(high) << 8,
        };
        state.graphics = Some(graphics);
        graphics
    };
    let visible = graphics.behavior & 0x2000 == 0;
    Ok((name, graphics.style, graphics.behavior, visible))
}

/// A Transformation (General 207 or Cartesian 202), in column-major form.
pub(crate) fn read_transformation(reader: &mut PrcBitReader<'_>) -> Result<Mat4> {
    let tag = reader.read_u32()?;
    if tag == 207 {
        let mut m = [0.0f64; 16];
        for slot in &mut m {
            *slot = reader.read_double()?;
        }
        if !m.iter().all(|v| v.is_finite()) {
            return Err(Error::invalid("non-finite PRC transform"));
        }
        return Ok(Mat4::from_cols_array(m));
    }
    if tag != 202 {
        return Err(Error::invalid("PRC transformation tag"));
    }
    let behavior = reader.read_u8()?;
    let mut m = Mat4::IDENTITY;
    if behavior & 0x01 != 0 {
        let t = reader.read_vec3()?;
        m.0[12] = t[0];
        m.0[13] = t[1];
        m.0[14] = t[2];
    }
    if behavior & 0x20 != 0 {
        let x = reader.read_vec3()?;
        let y = reader.read_vec3()?;
        let z = reader.read_vec3()?;
        set_columns(&mut m, x, y, z);
    } else if behavior & 0x02 != 0 {
        let x = reader.read_vec3()?;
        let y = reader.read_vec3()?;
        let z = if behavior & 0x04 != 0 {
            cross(y, x)
        } else {
            cross(x, y)
        };
        set_columns(&mut m, x, y, z);
    }
    if behavior & 0x10 != 0 {
        let s = reader.read_vec3()?;
        scale_columns(&mut m, s);
    } else if behavior & 0x08 != 0 {
        let s = reader.read_double()?;
        scale_columns(&mut m, [s, s, s]);
    }
    if behavior & 0x40 != 0 {
        for i in 0..4 {
            m.0[3 + i * 4] = reader.read_double()?;
        }
    }
    if !m.is_finite() {
        return Err(Error::invalid("non-finite PRC transform"));
    }
    Ok(m)
}

fn set_columns(m: &mut Mat4, x: [f64; 3], y: [f64; 3], z: [f64; 3]) {
    for (i, column) in [x, y, z].into_iter().enumerate() {
        m.0[i * 4] = column[0];
        m.0[i * 4 + 1] = column[1];
        m.0[i * 4 + 2] = column[2];
    }
}

fn scale_columns(m: &mut Mat4, s: [f64; 3]) {
    for c in 0..3 {
        m.0[c * 4] *= s[0];
        m.0[c * 4 + 1] *= s[1];
        m.0[c * 4 + 2] *= s[2];
    }
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Skip a UserData field: a bit count and that many bits.
pub(crate) fn skip_user_data(reader: &mut PrcBitReader<'_>) -> Result<()> {
    let bits = reader.read_u32()?;
    reader.skip_bits(u64::from(bits))
}

fn count(reader: &mut PrcBitReader<'_>, limits: &Limits) -> Result<usize> {
    let n = reader.read_u32()? as usize;
    if n as u64 > limits.max_indices {
        return Err(Error::limit("PRC array count"));
    }
    Ok(n)
}

fn alloc<T>(n: usize, what: &'static str) -> Result<Vec<T>> {
    let mut out = Vec::new();
    out.try_reserve_exact(n).map_err(|_| Error::limit(what))?;
    Ok(out)
}

fn color_at(colors: &[[f32; 3]], wire: u32) -> Option<[f32; 3]> {
    if wire == 0 {
        return None;
    }
    let index = (wire - 1) as usize;
    if index.is_multiple_of(3) && index / 3 < colors.len() {
        return colors.get(index / 3).copied();
    }
    colors.get(index).copied()
}
