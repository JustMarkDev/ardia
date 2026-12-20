use super::{
    Bounds, BufferBinding, Corners, DevicePixels, EncoderState, GlobalInputIndex,
    InstanceBufferWriter, MTLPrimitiveType, MTLRenderCommandEncoder, MTLTexture, MetalRenderer,
    PassUniforms, Pipelines, ProtocolObject, Result, Retained, ScaledPixels, Scene, SharedMetal,
    Size, UberTier,
};
use gpui::{
    AtlasTextureId, Background, Edges, Hsla, MonochromeSprite, PathPaint, PolychromeSprite, Quad,
    Shadow, TileCoord, TransformationMatrix, Underline,
};
use smallvec::SmallVec;
use std::ptr::{self, NonNull};

type Rect = Bounds<ScaledPixels>;
type Radii = Corners<ScaledPixels>;
type Color = [f32; 4];

const KIND_SOLID: u32 = 0;
const KIND_ROUNDED_SOLID: u32 = 1;
const KIND_SHAPE: u32 = 2;
const KIND_SHADOW: u32 = 3;
const KIND_WAVE: u32 = 4;
const KIND_MONO: u32 = 5;
const KIND_POLY: u32 = 6;
const KIND_ROUNDED_BORDER: u32 = 7;
pub(super) const FLAG_CLIPPED: u32 = 2048;

const TEXTURES: usize = 9;

#[cold]
#[inline(never)]
pub(super) fn hsla_to_rgba(color: Hsla) -> Color {
    if color.s == 0. {
        return [color.l, color.l, color.l, color.a];
    }
    let h = color.h * 6.;
    let c = (1. - (2. * color.l - 1.).abs()) * color.s;
    let m = color.l - c * 0.5;
    let x = c * (1. - (h - (h * 0.5).trunc() * 2. - 1.).abs()) + m;
    let high = c + m;
    match h.floor() as i32 {
        0 => [high, x, m, color.a],
        1 => [x, high, m, color.a],
        2 => [m, high, x, color.a],
        3 => [m, x, high, color.a],
        4 => [x, m, high, color.a],
        _ => [high, m, x, color.a],
    }
}

#[cold]
#[inline(never)]
fn hsla_bits_to_rgba(bits: [u64; 2]) -> Color {
    hsla_to_rgba(Hsla {
        h: f32::from_bits(bits[0] as u32),
        s: f32::from_bits((bits[0] >> 32) as u32),
        l: f32::from_bits(bits[1] as u32),
        a: f32::from_bits((bits[1] >> 32) as u32),
    })
}

#[inline(always)]
fn hsla_bits(color: Hsla) -> [u64; 2] {
    [
        (color.h.to_bits() as u64) | ((color.s.to_bits() as u64) << 32),
        (color.l.to_bits() as u64) | ((color.a.to_bits() as u64) << 32),
    ]
}

#[cfg(test)]
#[inline(always)]
fn background_solid_bits(bg: &Background) -> Option<[u64; 2]> {
    let base = ptr::from_ref(bg).cast::<u32>();
    unsafe {
        if base.read() == 0 {
            Some([
                base.add(2).cast::<u64>().read_unaligned(),
                base.add(4).cast::<u64>().read_unaligned(),
            ])
        } else {
            None
        }
    }
}

#[inline(always)]
fn f32_to_f16(v: f32) -> u16 {
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let mant = bits & 0x007f_ffff;
    if exp == 0xff {
        return sign | 0x7c00 | if mant != 0 { 0x0200 } else { 0 };
    }
    let new_exp = exp - 112;
    if new_exp <= 0 {
        if new_exp < -10 {
            return sign;
        }
        let m = (mant | 0x0080_0000) >> (1 - new_exp);
        let round = (m + 0x0000_0fff + ((m >> 13) & 1)) >> 13;
        return sign | (round as u16);
    }
    if new_exp >= 31 {
        return sign | 0x7bff;
    }
    let round_mant = mant + 0x0000_0fff + ((mant >> 13) & 1);
    let carry = (round_mant >> 23) as i32;
    let final_exp = new_exp + carry;
    if final_exp >= 31 {
        return sign | 0x7bff;
    }
    sign | ((final_exp as u16) << 10) | (((round_mant >> 13) & 0x03ff) as u16)
}

#[inline(always)]
fn f16_to_f32(h: u16) -> f32 {
    let sign = ((h as u32) & 0x8000) << 16;
    let exp = ((h >> 10) & 0x1f) as u32;
    let mant = (h & 0x03ff) as u32;
    let bits = if exp == 0 {
        if mant == 0 {
            sign
        } else {
            let shift = mant.leading_zeros() - 21;
            let norm_mant = (mant << shift) & 0x03ff;
            let norm_exp = 127 - 14 - shift;
            sign | (norm_exp << 23) | (norm_mant << 13)
        }
    } else if exp == 31 {
        sign | 0x7f80_0000 | (mant << 13)
    } else {
        sign | ((exp + 112) << 23) | (mant << 13)
    };
    f32::from_bits(bits)
}

#[inline(always)]
fn pack_f16_pair(a: f32, b: f32) -> u32 {
    (f32_to_f16(a) as u32) | ((f32_to_f16(b) as u32) << 16)
}

#[inline(always)]
fn pack_exact_f16_pair(a: f32, b: f32) -> Option<u32> {
    if !a.is_finite() || !b.is_finite() {
        return None;
    }
    let ha = f32_to_f16(a);
    let hb = f32_to_f16(b);
    if f16_to_f32(ha) == a && f16_to_f32(hb) == b {
        Some((ha as u32) | ((hb as u32) << 16))
    } else {
        None
    }
}

const HSLA_CACHE_LEN: usize = 256;

pub(crate) struct HslaCache {
    pub(super) last_key: [u64; 2],
    pub(super) last_val: Color,
    table: Box<[([u64; 2], Color)]>,
}

impl Default for HslaCache {
    fn default() -> Self {
        Self {
            last_key: [0; 2],
            last_val: [0.; 4],
            table: vec![([0; 2], [0.; 4]); HSLA_CACHE_LEN].into_boxed_slice(),
        }
    }
}

impl HslaCache {
    #[inline(always)]
    pub(super) fn rgba_table_bits_ref(&mut self, lo: u64, hi: u64) -> &Color {
        let idx = ((lo ^ hi.rotate_left(17)).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 56) as usize;
        let entry = unsafe { self.table.get_unchecked_mut(idx) };
        if entry.0[0] == lo && entry.0[1] == hi {
            return &entry.1;
        }
        let val = hsla_bits_to_rgba([lo, hi]);
        *entry = ([lo, hi], val);
        &entry.1
    }

    #[inline(always)]
    pub(super) fn rgba_table(&mut self, color: Hsla, bits: [u64; 2]) -> Color {
        let idx = ((bits[0] ^ bits[1].rotate_left(17)).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 56)
            as usize;
        let entry = unsafe { self.table.get_unchecked_mut(idx) };
        if entry.0 == bits {
            return entry.1;
        }
        let val = hsla_to_rgba(color);
        *entry = (bits, val);
        val
    }

    #[inline(always)]
    pub(super) fn rgba_keyed(&mut self, color: Hsla, bits: [u64; 2]) -> Color {
        if bits == self.last_key {
            return self.last_val;
        }
        let val = self.rgba_table(color, bits);
        self.last_key = bits;
        self.last_val = val;
        val
    }

    #[inline(always)]
    pub(super) fn rgba(&mut self, color: Hsla) -> Color {
        self.rgba_keyed(color, hsla_bits(color))
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Fill {
    first: Color,
    second: Color,
    angle: f32,
    start: f32,
    end: f32,
    flags: u32,
}

impl Fill {
    #[inline(always)]
    fn from_background(background: Background, cache: &mut HslaCache) -> Self {
        let (tag, space, solid, angle, [start, end]) = background.gpu_data();
        Self {
            first: cache.rgba(if tag == 1 { start.color } else { solid }),
            second: cache.rgba(end.color),
            angle,
            start: start.percentage,
            end: end.percentage,
            flags: tag | ((space as u32) << 8),
        }
    }
}

#[repr(C)]
pub(super) struct GpuPathPaint {
    bounds: Rect,
    mask: Rect,
    color: Fill,
    even_odd: u32,
    pad: [u32; 3],
}

impl GpuPathPaint {
    pub(super) fn from_path(paint: &PathPaint, cache: &mut HslaCache) -> Self {
        Self {
            bounds: paint.bounds,
            mask: paint.content_mask.bounds,
            color: Fill::from_background(paint.color, cache),
            even_odd: paint.even_odd.as_bool().into(),
            pad: [0; 3],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct UberQuad {
    bounds: Rect,
    mask: Rect,
    color: Color,
    kind_flags: u32,
    aux0: u32,
    aux1: u32,
    aux2: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ShapeExtra {
    radii: Radii,
    border_widths: Edges<ScaledPixels>,
    border_color: Color,
    fill_slot: u32,
    pad: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FillExtra {
    fill: Fill,
    pad: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ShadowExtra {
    shape_bounds: Rect,
    shape_radii: Radii,
    corner_radii: Radii,
    blur_radius: f32,
    pad: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct TransformExtra {
    transform: TransformationMatrix,
    pad: [u32; 10],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RadiiExtra {
    radii: Radii,
    pad: [u32; 12],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) union UberSlot {
    quad: UberQuad,
    shape: ShapeExtra,
    fill: FillExtra,
    shadow: ShadowExtra,
    transform: TransformExtra,
    radii: RadiiExtra,
}

const _: () = {
    assert!(size_of::<UberQuad>() == 64);
    assert!(size_of::<ShapeExtra>() == 64);
    assert!(size_of::<FillExtra>() == 64);
    assert!(size_of::<ShadowExtra>() == 64);
    assert!(size_of::<TransformExtra>() == 64);
    assert!(size_of::<RadiiExtra>() == 64);
    assert!(size_of::<UberSlot>() == 64);
    assert!(size_of::<Fill>() == 48);
    assert!(size_of::<GpuPathPaint>() == 96);
    assert!(size_of::<PassUniforms>() == 96);
    assert!(size_of::<Hsla>() == 16);
    assert!(size_of::<Background>() == 72);
    assert!(size_of::<Edges<ScaledPixels>>() == 16);
    assert!(size_of::<Radii>() == 16);
    assert!(size_of::<Rect>() == 16);
    assert!(std::mem::offset_of!(Quad, content_mask) == std::mem::offset_of!(Quad, bounds) + 16);
    assert!(std::mem::offset_of!(UberQuad, mask) == 16);
    assert!(std::mem::offset_of!(UberQuad, color) == 32);
    assert!(std::mem::offset_of!(UberQuad, kind_flags) == 48);
};

const ABS_MASK_U64: u64 = 0x7fff_ffff_7fff_ffff;

#[inline(always)]
fn is_zero_edges(e: Edges<ScaledPixels>) -> bool {
    let [a, b] = unsafe { ptr::read_unaligned(ptr::from_ref(&e).cast::<[u64; 2]>()) };
    ((a | b) & ABS_MASK_U64) == 0
}

#[inline(always)]
fn is_zero_corners(r: Radii) -> bool {
    let [a, b] = unsafe { ptr::read_unaligned(ptr::from_ref(&r).cast::<[u64; 2]>()) };
    ((a | b) & ABS_MASK_U64) == 0
}

#[cold]
#[inline(never)]
fn uniform_radius_slow(r: Radii) -> Option<f32> {
    let tl = r.top_left.0;
    if tl == r.top_right.0 && tl == r.bottom_right.0 && tl == r.bottom_left.0 {
        Some(tl)
    } else {
        None
    }
}

#[inline(always)]
fn uniform_radius(r: Radii) -> Option<f32> {
    let [a, b] = unsafe { ptr::read_unaligned(ptr::from_ref(&r).cast::<[u64; 2]>()) };
    if a == b && (a as u32) == (a >> 32) as u32 {
        Some(f32::from_bits(a as u32))
    } else {
        uniform_radius_slow(r)
    }
}

#[inline(always)]
fn uniform_border(e: Edges<ScaledPixels>) -> Option<f32> {
    let [a, b] = unsafe { ptr::read_unaligned(ptr::from_ref(&e).cast::<[u64; 2]>()) };
    if a == b && (a as u32) == (a >> 32) as u32 {
        Some(f32::from_bits(a as u32))
    } else {
        let t = e.top.0;
        if t == e.right.0 && t == e.bottom.0 && t == e.left.0 {
            Some(t)
        } else {
            None
        }
    }
}

#[inline(always)]
fn is_unit_transform(t: &TransformationMatrix) -> bool {
    t.rotation_scale[0][0] == 1.
        && t.rotation_scale[1][1] == 1.
        && ((t.rotation_scale[0][1].to_bits()
            | t.rotation_scale[1][0].to_bits()
            | t.translation[0].to_bits()
            | t.translation[1].to_bits())
            & 0x7fff_ffff)
            == 0
}

#[inline(always)]
fn pack_pair(a: i32, b: i32) -> u32 {
    ((a.max(0) as u32) & 0xffff) | (((b.max(0) as u32) & 0xffff) << 16)
}

#[inline(always)]
pub(super) fn fold_clear_background(
    scene: &Scene,
    viewport_size: Size<DevicePixels>,
    origin: [f32; 2],
    clipped: bool,
    is_mask: bool,
    cache: &mut HslaCache,
) -> Option<[f64; 4]> {
    if clipped || is_mask || origin != [0., 0.] || !scene.shadows.is_empty() {
        return None;
    }
    let first = scene.quads.first()?;
    let ord = first.order;
    if !is_zero_edges(first.border_widths)
        || (ord != 0
            && (scene.quads.get(1).is_some_and(|q| q.order < ord)
                || !scene.paths.is_empty()
                || scene.underlines.first().is_some_and(|u| u.order < ord)
                || scene
                    .monochrome_sprites
                    .first()
                    .is_some_and(|s| s.order < ord)
                || scene
                    .subpixel_sprites
                    .first()
                    .is_some_and(|s| s.order < ord)
                || scene
                    .polychrome_sprites
                    .first()
                    .is_some_and(|s| s.order < ord)
                || scene.groups.first().is_some_and(|g| g.order < ord)
                || scene.surfaces.first().is_some_and(|s| s.order < ord)
                || scene.native_views.first().is_some_and(|v| v.order < ord)))
    {
        return None;
    }
    if !is_zero_corners(first.corner_radii) {
        return None;
    }
    let color = first.background.as_solid()?;
    if color.a < 1. {
        return None;
    }
    let covered = first.bounds.intersect(&first.content_mask.bounds);
    if covered.origin.x.0 <= 0.
        && covered.origin.y.0 <= 0.
        && covered.right().0 >= viewport_size.width.0 as f32
        && covered.bottom().0 >= viewport_size.height.0 as f32
    {
        let c = cache.rgba(color);
        Some([c[0] as f64, c[1] as f64, c[2] as f64, 1.0])
    } else {
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TextureKey {
    Atlas(AtlasTextureId),
    Tile(gpui::LayerKey, TileCoord),
}

const TEXTURE_CACHE_SLOTS: usize = 8;

type CachedAtlasEntry = Option<(
    AtlasTextureId,
    Option<(Retained<ProtocolObject<dyn MTLTexture>>, [f32; 2])>,
)>;

pub(crate) struct AtlasTextureCache {
    generation: u64,
    len: usize,
    entries: [CachedAtlasEntry; TEXTURE_CACHE_SLOTS],
}

impl Default for AtlasTextureCache {
    fn default() -> Self {
        Self {
            generation: u64::MAX,
            len: 0,
            entries: Default::default(),
        }
    }
}

impl AtlasTextureCache {
    #[inline(always)]
    pub(super) fn sync(&mut self, generation: u64) {
        if self.generation != generation {
            self.clear();
            self.generation = generation;
        }
    }

    pub(crate) fn clear(&mut self) {
        for slot in &mut self.entries[..self.len] {
            *slot = None;
        }
        self.len = 0;
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.len
    }

    #[inline(always)]
    pub(super) fn get(
        &mut self,
        atlas: &crate::metal_atlas::MetalAtlas,
        id: AtlasTextureId,
    ) -> Option<(*const ProtocolObject<dyn MTLTexture>, [f32; 2])> {
        for i in 0..self.len {
            if let Some((cached_id, resolved)) = &self.entries[i]
                && *cached_id == id
            {
                let out = resolved
                    .as_ref()
                    .map(|(tex, inv)| (ptr::from_ref(&**tex), *inv));
                if i > 0 {
                    self.entries.swap(0, i);
                }
                return out;
            }
        }
        let fetched = atlas.metal_texture_with_size(id).map(|(tex, size)| {
            let inv = [1.0 / size.width.0 as f32, 1.0 / size.height.0 as f32];
            (tex, inv)
        });
        let out = fetched
            .as_ref()
            .map(|(tex, inv)| (ptr::from_ref(&**tex), *inv));
        let insert_at = if self.len < TEXTURE_CACHE_SLOTS {
            let idx = self.len;
            self.len += 1;
            idx
        } else {
            TEXTURE_CACHE_SLOTS - 1
        };
        self.entries[insert_at] = Some((id, fetched));
        if insert_at > 0 {
            self.entries.swap(0, insert_at);
        }
        out
    }
}

pub(super) struct Run<'a> {
    pipelines: &'a Pipelines,
    shared: &'static SharedMetal,
    tier: UberTier,
    clip_flag: u32,
    binding: Option<BufferBinding>,
    base_ptr: NonNull<UberSlot>,
    capacity: usize,
    start: usize,
    end: usize,
    keys: [Option<TextureKey>; TEXTURES],
    textures: [*const ProtocolObject<dyn MTLTexture>; TEXTURES],
    fallback: *const ProtocolObject<dyn MTLTexture>,
    uniforms: PassUniforms,
    extras: Vec<UberSlot>,
}

impl<'a> Run<'a> {
    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    pub(super) fn with_capacity(
        capacity: usize,
        clipped: bool,
        writer: &mut InstanceBufferWriter,
        pipelines: &'a Pipelines,
        shared: &'static SharedMetal,
        viewport_size: Size<DevicePixels>,
        origin: [f32; 2],
        mut extras: Vec<UberSlot>,
    ) -> Result<Self> {
        extras.clear();
        let (binding, base_ptr) = if capacity == 0 {
            (None, NonNull::dangling())
        } else {
            let (binding, slots) = writer.allocate::<UberSlot>(capacity)?;
            (Some(binding), unsafe {
                NonNull::new_unchecked(slots.as_mut_ptr().cast::<UberSlot>())
            })
        };
        let fallback_ptr = ptr::from_ref(&*shared.fallback_texture.0);
        let uniforms = PassUniforms {
            inv_viewport: [
                2.0 / viewport_size.width.0 as f32,
                -2.0 / viewport_size.height.0 as f32,
            ],
            pass_origin: origin,
            inv_tex_sizes: [[1.0, 1.0]; TEXTURES],
            extra_base: 0,
            pad: 0,
        };
        Ok(Self {
            pipelines,
            shared,
            tier: UberTier::Solid,
            clip_flag: if clipped { FLAG_CLIPPED } else { 0 },
            binding,
            base_ptr,
            capacity,
            start: 0,
            end: 0,
            keys: [None; TEXTURES],
            textures: [fallback_ptr; TEXTURES],
            fallback: fallback_ptr,
            uniforms,
            extras,
        })
    }

    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    pub(super) fn new(
        scene: &Scene,
        skip_first_quad: bool,
        can_draw_mono: bool,
        can_draw_poly: bool,
        clipped: bool,
        writer: &mut InstanceBufferWriter,
        pipelines: &'a Pipelines,
        shared: &'static SharedMetal,
        viewport_size: Size<DevicePixels>,
        origin: [f32; 2],
        extras: Vec<UberSlot>,
    ) -> Result<Self> {
        let quad_len = scene
            .quads
            .len()
            .saturating_sub(usize::from(skip_first_quad));
        let capacity = quad_len
            + scene.shadows.len()
            + scene.underlines.len()
            + if can_draw_mono {
                scene.monochrome_sprites.len()
            } else {
                0
            }
            + if can_draw_poly {
                scene.polychrome_sprites.len()
            } else {
                0
            };
        Self::with_capacity(
            capacity,
            clipped,
            writer,
            pipelines,
            shared,
            viewport_size,
            origin,
            extras,
        )
    }

    #[inline(always)]
    pub(super) fn set_clipped(&mut self, clipped: bool) {
        self.clip_flag = if clipped { FLAG_CLIPPED } else { 0 };
    }

    #[inline(always)]
    fn push_quad(&mut self, quad: UberQuad) {
        unsafe {
            self.base_ptr
                .as_ptr()
                .add(self.end)
                .write(UberSlot { quad });
        }
        self.end += 1;
    }

    #[inline(always)]
    fn push_extra(&mut self, slot: UberSlot) -> u32 {
        let index = self.extras.len() as u32;
        self.extras.push(slot);
        index
    }

    #[inline(always)]
    pub(super) fn flush_final(
        &mut self,
        writer: &mut InstanceBufferWriter,
        state: &mut EncoderState<'_>,
    ) -> Result<()> {
        if let Some(binding) = self.binding {
            writer.reclaim_tail(
                binding,
                self.capacity * size_of::<UberSlot>(),
                self.end * size_of::<UberSlot>(),
            );
            self.capacity = self.end;
        }
        self.flush(writer, state)
    }

    #[inline(always)]
    pub(super) fn flush(
        &mut self,
        writer: &mut InstanceBufferWriter,
        state: &mut EncoderState<'_>,
    ) -> Result<()> {
        if self.start == self.end {
            self.extras.clear();
            self.tier = UberTier::Solid;
            return Ok(());
        }
        let binding = self.binding.unwrap();
        let draw_count = self.end - self.start;
        let (draw_binding, draw_range, extra_base) = if self.extras.is_empty() {
            (binding, self.start..self.end, 0u32)
        } else if let Some(extra_base) =
            writer.append_same_buffer_slots(binding, self.extras.as_slice())
        {
            (binding, self.start..self.end, extra_base)
        } else {
            let total = draw_count + self.extras.len();
            let (new_binding, slots) = writer.allocate::<UberSlot>(total)?;
            let dst = slots.as_mut_ptr().cast::<UberSlot>();
            unsafe {
                ptr::copy_nonoverlapping(self.base_ptr.as_ptr().add(self.start), dst, draw_count);
                ptr::copy_nonoverlapping(
                    self.extras.as_ptr(),
                    dst.add(draw_count),
                    self.extras.len(),
                );
            }
            (new_binding, 0..draw_count, draw_count as u32)
        };
        self.extras.clear();

        let tier = self.tier;
        self.tier = UberTier::Solid;
        let pipeline = self.pipelines.uber_tier(self.shared, tier, state.clipped)?;
        state.pipeline(pipeline);
        match tier {
            UberTier::Solid => {
                state.solid_uniforms(&self.uniforms);
                state.vertex(2, draw_binding);
            }
            UberTier::Shape => {
                self.uniforms.extra_base = extra_base;
                state.uniforms(&self.uniforms);
                state.vertex(2, draw_binding);
                state.fragment(2, draw_binding);
            }
            UberTier::Full => {
                self.uniforms.extra_base = extra_base;
                state.uniforms(&self.uniforms);
                state.vertex(2, draw_binding);
                state.fragment(2, draw_binding);
                state.textures(&self.textures);
            }
        }
        #[cfg(test)]
        super::UBER_DRAWS.set(super::UBER_DRAWS.get() + 1);
        state.draw(draw_range);
        self.start = self.end;
        Ok(())
    }

    #[inline(always)]
    pub(super) fn finish(self, writer: &mut InstanceBufferWriter) -> Vec<UberSlot> {
        if let Some(binding) = self.binding {
            writer.reclaim_tail(
                binding,
                self.capacity * size_of::<UberSlot>(),
                self.end * size_of::<UberSlot>(),
            );
        }
        self.extras
    }

    pub(super) fn swap_extras(&mut self, other: &mut Vec<UberSlot>) {
        std::mem::swap(&mut self.extras, other);
    }

    #[inline]
    pub(super) fn texture(
        &mut self,
        renderer: &mut MetalRenderer,
        writer: &mut InstanceBufferWriter,
        state: &mut EncoderState<'_>,
        owned_textures: &mut SmallVec<[Retained<ProtocolObject<dyn MTLTexture>>; 4]>,
        key: TextureKey,
    ) -> Result<Option<u32>> {
        let first = match key {
            TextureKey::Atlas(id) if id.kind == gpui::AtlasTextureKind::Monochrome => 0,
            _ => 1,
        };
        let mut slot = first;
        while slot < TEXTURES {
            match self.keys[slot] {
                Some(previous) if previous == key => {
                    return Ok((self.textures[slot] != self.fallback).then_some(slot as u32));
                }
                None => break,
                _ => slot += 1,
            }
        }
        let resolved = match key {
            TextureKey::Atlas(id) => {
                if let Some((tex, size)) =
                    crate::fast::dynamic_textures::metal_texture_with_size(&renderer.device, id)
                {
                    let ptr = ptr::from_ref(&*tex);
                    let inv = [1.0 / size.width.0 as f32, 1.0 / size.height.0 as f32];
                    owned_textures.push(tex);
                    Some((ptr, inv))
                } else {
                    let hit = renderer.atlas_cache.get(&renderer.sprite_atlas, id);
                    if hit.is_some() {
                        renderer.sampled_atlas = true;
                    }
                    hit
                }
            }
            TextureKey::Tile(layer, tile) => {
                if let Some((tex, size)) = renderer.fast_layers.texture_with_size(layer, tile) {
                    let retained = objc2::Message::retain(tex);
                    let ptr = ptr::from_ref(&*retained);
                    let inv = [1.0 / size.width.0 as f32, 1.0 / size.height.0 as f32];
                    owned_textures.push(retained);
                    Some((ptr, inv))
                } else {
                    None
                }
            }
        };
        if slot == TEXTURES {
            self.flush(writer, state)?;
            self.keys = [None; TEXTURES];
            self.textures = [self.fallback; TEXTURES];
            slot = first;
        }
        self.keys[slot] = Some(key);
        if let Some((ptr, inv)) = resolved {
            self.textures[slot] = ptr;
            self.uniforms.inv_tex_sizes[slot] = inv;
            Ok(Some(slot as u32))
        } else {
            self.textures[slot] = self.fallback;
            Ok(None)
        }
    }

    #[inline(always)]
    fn write_quad_fast<const CLIP: u32>(
        quad: &Quad,
        dst: *mut UberSlot,
        extras: &mut Vec<UberSlot>,
        cache: &mut HslaCache,
        tier: &mut UberTier,
    ) -> *mut UberSlot {
        let [b0, b1] =
            unsafe { ptr::read_unaligned(ptr::from_ref(&quad.border_widths).cast::<[u64; 2]>()) };
        let no_border = ((b0 | b1) & ABS_MASK_U64) == 0;
        let bg_base = ptr::from_ref(&quad.background).cast::<u32>();
        if no_border && unsafe { bg_base.read() } == 0 {
            let [r0, r1] = unsafe {
                ptr::read_unaligned(ptr::from_ref(&quad.corner_radii).cast::<[u64; 2]>())
            };
            let tail0 = if ((r0 | r1) & ABS_MASK_U64) == 0 {
                (KIND_SOLID | CLIP) as u64
            } else if r0 == r1 && (r0 as u32) == (r0 >> 32) as u32 {
                ((KIND_ROUNDED_SOLID | ((quad.border_style as u32) << 8) | CLIP) as u64)
                    | ((r0 as u32 as u64) << 32)
            } else if let Some(r) = uniform_radius_slow(quad.corner_radii) {
                ((KIND_ROUNDED_SOLID | ((quad.border_style as u32) << 8) | CLIP) as u64)
                    | ((r.to_bits() as u64) << 32)
            } else {
                return Self::write_quad_bordered_or_shape(
                    quad, dst, extras, cache, tier, no_border, CLIP,
                );
            };
            unsafe {
                let lo = bg_base.add(2).cast::<u64>().read_unaligned();
                let hi = bg_base.add(4).cast::<u64>().read_unaligned();
                ptr::copy_nonoverlapping(
                    ptr::from_ref(&quad.bounds).cast::<u8>(),
                    dst.cast::<u8>(),
                    32,
                );
                let color_ref = cache.rgba_table_bits_ref(lo, hi);
                let tail = dst.cast::<u8>().add(32);
                ptr::copy_nonoverlapping(ptr::from_ref(color_ref).cast::<u8>(), tail, 16);
                tail.add(16).cast::<[u64; 2]>().write([tail0, 0]);
                return dst.add(1);
            }
        }
        Self::write_quad_bordered_or_shape(quad, dst, extras, cache, tier, no_border, CLIP)
    }

    #[cold]
    #[inline(never)]
    fn write_quad_bordered_or_shape(
        quad: &Quad,
        dst: *mut UberSlot,
        extras: &mut Vec<UberSlot>,
        cache: &mut HslaCache,
        tier: &mut UberTier,
        no_border: bool,
        clip_flag: u32,
    ) -> *mut UberSlot {
        let style = quad.border_style as u32;
        if !no_border
            && style != 1
            && let Some(solid_hsla) = quad.background.as_solid()
            && let Some(bw) = uniform_border(quad.border_widths)
            && bw > 0.0
            && let Some(r) = uniform_radius(quad.corner_radii)
            && r >= 0.0
            && let Some(aux0) = pack_exact_f16_pair(r, bw)
        {
            let color = cache.rgba(solid_hsla);
            let bc = cache.rgba(quad.border_color);
            if bc[0].is_finite() && bc[1].is_finite() && bc[2].is_finite() && bc[3].is_finite() {
                let aux1 = pack_f16_pair(bc[0], bc[1]);
                let aux2 = pack_f16_pair(bc[2], bc[3]);
                unsafe {
                    dst.write(UberSlot {
                        quad: UberQuad {
                            bounds: quad.bounds,
                            mask: quad.content_mask.bounds,
                            color,
                            kind_flags: KIND_ROUNDED_BORDER | (style << 8) | clip_flag,
                            aux0,
                            aux1,
                            aux2,
                        },
                    });
                    return dst.add(1);
                }
            }
        }
        if *tier == UberTier::Solid {
            *tier = UberTier::Shape;
        }
        let border_color = if no_border {
            [0.; 4]
        } else {
            cache.rgba(quad.border_color)
        };
        let (color, fill_slot, fill_flag) = if let Some(solid_hsla) = quad.background.as_solid() {
            (cache.rgba(solid_hsla), 0, 0)
        } else {
            let fill = Fill::from_background(quad.background, cache);
            let slot = extras.len() as u32;
            extras.push(UberSlot {
                fill: FillExtra { fill, pad: [0; 4] },
            });
            ([0.; 4], slot, 1024u32)
        };
        let shape_slot = extras.len() as u32;
        extras.push(UberSlot {
            shape: ShapeExtra {
                radii: quad.corner_radii,
                border_widths: quad.border_widths,
                border_color,
                fill_slot,
                pad: [0; 3],
            },
        });
        unsafe {
            dst.write(UberSlot {
                quad: UberQuad {
                    bounds: quad.bounds,
                    mask: quad.content_mask.bounds,
                    color,
                    kind_flags: KIND_SHAPE | (style << 8) | fill_flag | clip_flag,
                    aux0: shape_slot,
                    aux1: 0,
                    aux2: 0,
                },
            });
            dst.add(1)
        }
    }

    #[inline(always)]
    fn write_mono_fast(
        sprite: &MonochromeSprite,
        kind_unit: u32,
        dst: *mut UberSlot,
        extras: &mut Vec<UberSlot>,
        cache: &mut HslaCache,
        last_bits: &mut [u64; 2],
        last_rgba: &mut Color,
    ) -> *mut UberSlot {
        let bits = hsla_bits(sprite.color);
        let color = if bits == *last_bits {
            *last_rgba
        } else {
            let c = cache.rgba_table(sprite.color, bits);
            *last_bits = bits;
            *last_rgba = c;
            c
        };
        let tile = &sprite.tile.bounds;
        let aux0 = pack_pair(tile.origin.x.0, tile.origin.y.0);
        let aux1 = pack_pair(tile.size.width.0, tile.size.height.0);
        if is_unit_transform(&sprite.transformation) {
            unsafe {
                dst.write(UberSlot {
                    quad: UberQuad {
                        bounds: sprite.bounds,
                        mask: sprite.content_mask.bounds,
                        color,
                        kind_flags: kind_unit,
                        aux0,
                        aux1,
                        aux2: 0,
                    },
                });
                dst.add(1)
            }
        } else {
            let extra_idx = extras.len() as u32;
            extras.push(UberSlot {
                transform: TransformExtra {
                    transform: sprite.transformation,
                    pad: [0; 10],
                },
            });
            unsafe {
                dst.write(UberSlot {
                    quad: UberQuad {
                        bounds: sprite.bounds,
                        mask: sprite.content_mask.bounds,
                        color,
                        kind_flags: kind_unit | 256,
                        aux0,
                        aux1,
                        aux2: extra_idx,
                    },
                });
                dst.add(1)
            }
        }
    }

    #[inline(always)]
    fn write_poly_fast(
        sprite: &PolychromeSprite,
        tex_slot: u32,
        clip_flag: u32,
        dst: *mut UberSlot,
        extras: &mut Vec<UberSlot>,
    ) -> *mut UberSlot {
        let tile = &sprite.tile.bounds;
        let aux0 = pack_pair(tile.origin.x.0, tile.origin.y.0);
        let aux1 = pack_pair(tile.size.width.0, tile.size.height.0);
        let gray_flag = if sprite.grayscale.as_bool() { 256 } else { 0 };
        let (radii_flag, aux2) = if is_zero_corners(sprite.corner_radii) {
            (0, 0)
        } else if let Some(r) = uniform_radius(sprite.corner_radii) {
            (512, r.to_bits())
        } else {
            let slot = extras.len() as u32;
            extras.push(UberSlot {
                radii: RadiiExtra {
                    radii: sprite.corner_radii,
                    pad: [0; 12],
                },
            });
            (1024, slot)
        };
        unsafe {
            dst.write(UberSlot {
                quad: UberQuad {
                    bounds: sprite.bounds,
                    mask: sprite.content_mask.bounds,
                    color: [0., 0., 0., sprite.opacity],
                    kind_flags: KIND_POLY | (tex_slot << 4) | gray_flag | radii_flag | clip_flag,
                    aux0,
                    aux1,
                    aux2,
                },
            });
            dst.add(1)
        }
    }

    #[inline(never)]
    fn pack_quads_slice<const CLIP: u32>(
        quads: &[Quad],
        mut dst: *mut UberSlot,
        extras: &mut Vec<UberSlot>,
        cache: &mut HslaCache,
        tier: &mut UberTier,
    ) -> *mut UberSlot {
        let mut src = quads.as_ptr();
        let end = unsafe { src.add(quads.len()) };
        while src < end {
            let quad = unsafe { &*src };
            dst = Self::write_quad_fast::<CLIP>(quad, dst, extras, cache, tier);
            src = unsafe { src.add(1) };
        }
        dst
    }

    #[inline(never)]
    fn pack_quads_slice_clipped(
        quads: &[Quad],
        safe: crate::fast::rounded_clip::ClipSafeInterior,
        mut dst: *mut UberSlot,
        extras: &mut Vec<UberSlot>,
        cache: &mut HslaCache,
        tier: &mut UberTier,
    ) -> (*mut UberSlot, bool) {
        let mut any_clipped = false;
        let mut src = quads.as_ptr();
        let end = unsafe { src.add(quads.len()) };
        while src < end {
            let quad = unsafe { &*src };
            if safe.needs_clip(quad.bounds, quad.content_mask.bounds) {
                any_clipped = true;
                dst = Self::write_quad_fast::<FLAG_CLIPPED>(quad, dst, extras, cache, tier);
            } else {
                dst = Self::write_quad_fast::<0>(quad, dst, extras, cache, tier);
            }
            src = unsafe { src.add(1) };
        }
        (dst, any_clipped)
    }

    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    fn emit_direct_quads(
        encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
        writer: &mut InstanceBufferWriter,
        pipelines: &Pipelines,
        shared: &'static SharedMetal,
        viewport_size: Size<DevicePixels>,
        origin: [f32; 2],
        clipped: bool,
        tier: UberTier,
        binding: BufferBinding,
        base_ptr: *mut UberSlot,
        count: usize,
        extras: &mut Vec<UberSlot>,
    ) -> Result<()> {
        if count == 0 {
            extras.clear();
            return Ok(());
        }
        let inv_viewport = [
            2.0 / viewport_size.width.0 as f32,
            -2.0 / viewport_size.height.0 as f32,
        ];
        if tier == UberTier::Solid {
            let pipeline = pipelines.uber_tier(shared, UberTier::Solid, clipped)?;
            let solid_uniforms: [f32; 4] = [inv_viewport[0], inv_viewport[1], origin[0], origin[1]];
            encoder.setRenderPipelineState(pipeline);
            unsafe {
                encoder.setVertexBytes_length_atIndex(
                    NonNull::from(&solid_uniforms).cast(),
                    16,
                    GlobalInputIndex::ViewportSize as usize,
                );
                encoder.setVertexBuffer_offset_atIndex(Some(&*binding.buffer), binding.offset, 2);
                #[cfg(test)]
                super::UBER_DRAWS.set(super::UBER_DRAWS.get() + 1);
                encoder.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                    MTLPrimitiveType::TriangleStrip,
                    0,
                    4,
                    count,
                    0,
                );
            }
            return Ok(());
        }
        let (draw_binding, extra_base) = if extras.is_empty() {
            (binding, 0u32)
        } else if let Some(extra_base) = writer.append_same_buffer_slots(binding, extras.as_slice())
        {
            (binding, extra_base)
        } else {
            let total = count + extras.len();
            let (new_binding, slots) = writer.allocate::<UberSlot>(total)?;
            let dst = slots.as_mut_ptr().cast::<UberSlot>();
            unsafe {
                ptr::copy_nonoverlapping(base_ptr, dst, count);
                ptr::copy_nonoverlapping(extras.as_ptr(), dst.add(count), extras.len());
            }
            (new_binding, count as u32)
        };
        extras.clear();
        let pipeline = pipelines.uber_tier(shared, tier, clipped)?;
        let uniforms = PassUniforms {
            inv_viewport,
            pass_origin: origin,
            inv_tex_sizes: [[1.0, 1.0]; TEXTURES],
            extra_base,
            pad: 0,
        };
        encoder.setRenderPipelineState(pipeline);
        unsafe {
            encoder.setVertexBytes_length_atIndex(
                NonNull::from(&uniforms).cast(),
                size_of::<PassUniforms>(),
                GlobalInputIndex::ViewportSize as usize,
            );
            encoder.setVertexBuffer_offset_atIndex(
                Some(&*draw_binding.buffer),
                draw_binding.offset,
                2,
            );
            encoder.setFragmentBuffer_offset_atIndex(
                Some(&*draw_binding.buffer),
                draw_binding.offset,
                2,
            );
            #[cfg(test)]
            super::UBER_DRAWS.set(super::UBER_DRAWS.get() + 1);
            encoder.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                MTLPrimitiveType::TriangleStrip,
                0,
                4,
                count,
                0,
            );
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    pub(super) fn draw_quads_direct(
        quads: &[Quad],
        encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
        writer: &mut InstanceBufferWriter,
        pipelines: &Pipelines,
        shared: &'static SharedMetal,
        viewport_size: Size<DevicePixels>,
        origin: [f32; 2],
        cache: &mut HslaCache,
        extras: &mut Vec<UberSlot>,
    ) -> Result<()> {
        let count = quads.len();
        if count == 0 {
            return Ok(());
        }
        extras.clear();
        let (binding, slots) = writer.allocate::<UberSlot>(count)?;
        let base_ptr = slots.as_mut_ptr().cast::<UberSlot>();
        let mut tier = UberTier::Solid;
        Self::pack_quads_slice::<0>(quads, base_ptr, extras, cache, &mut tier);
        Self::emit_direct_quads(
            encoder,
            writer,
            pipelines,
            shared,
            viewport_size,
            origin,
            false,
            tier,
            binding,
            base_ptr,
            count,
            extras,
        )
    }

    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    pub(super) fn draw_single_clip_quads_direct(
        before: &[Quad],
        child: &[Quad],
        after: &[Quad],
        clip: crate::fast::rounded_clip::Clip,
        encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
        writer: &mut InstanceBufferWriter,
        pipelines: &Pipelines,
        shared: &'static SharedMetal,
        viewport_size: Size<DevicePixels>,
        origin: [f32; 2],
        cache: &mut HslaCache,
        extras: &mut Vec<UberSlot>,
    ) -> Result<()> {
        let count = before.len() + child.len() + after.len();
        if count == 0 {
            return Ok(());
        }
        extras.clear();
        let (binding, slots) = writer.allocate::<UberSlot>(count)?;
        let base_ptr = slots.as_mut_ptr().cast::<UberSlot>();
        let mut tier = UberTier::Solid;
        let dst = Self::pack_quads_slice::<0>(before, base_ptr, extras, cache, &mut tier);
        let (dst, needs_clip) = if origin == [0., 0.] {
            Self::pack_quads_slice_clipped(
                child,
                clip.safe_interior(),
                dst,
                extras,
                cache,
                &mut tier,
            )
        } else {
            (
                Self::pack_quads_slice::<FLAG_CLIPPED>(child, dst, extras, cache, &mut tier),
                true,
            )
        };
        Self::pack_quads_slice::<0>(after, dst, extras, cache, &mut tier);
        if needs_clip {
            let clips = [clip];
            crate::fast::rounded_clip::bind(encoder, &clips, writer)?;
        }
        Self::emit_direct_quads(
            encoder,
            writer,
            pipelines,
            shared,
            viewport_size,
            origin,
            needs_clip,
            tier,
            binding,
            base_ptr,
            count,
            extras,
        )
    }

    #[inline(always)]
    pub(super) fn quads_slice_with<const CLIP: u32>(
        &mut self,
        cache: &mut HslaCache,
        quads: &[Quad],
    ) {
        if quads.is_empty() {
            return;
        }
        let mut tier = self.tier;
        let base = self.base_ptr.as_ptr();
        let dst = Self::pack_quads_slice::<CLIP>(
            quads,
            unsafe { base.add(self.end) },
            &mut self.extras,
            cache,
            &mut tier,
        );
        self.tier = tier;
        self.end = unsafe { dst.offset_from(base) as usize };
    }

    #[inline(always)]
    pub(super) fn quads_only(
        &mut self,
        renderer: &mut MetalRenderer,
        scene: &Scene,
        skip_first_quad: bool,
    ) {
        let quads = if skip_first_quad && !scene.quads.is_empty() {
            &scene.quads[1..]
        } else {
            scene.quads.as_slice()
        };
        if self.clip_flag == 0 {
            self.quads_slice_with::<0>(&mut renderer.hsla_cache, quads);
        } else {
            self.quads_slice_with::<FLAG_CLIPPED>(&mut renderer.hsla_cache, quads);
        }
    }

    pub(super) fn quads_and_glyphs(
        &mut self,
        renderer: &mut MetalRenderer,
        writer: &mut InstanceBufferWriter,
        state: &mut EncoderState<'_>,
        owned_textures: &mut SmallVec<[Retained<ProtocolObject<dyn MTLTexture>>; 4]>,
        scene: &Scene,
        skip_first_quad: bool,
    ) -> Result<()> {
        if self.clip_flag == 0 {
            self.quads_and_glyphs_inner::<0>(
                renderer,
                writer,
                state,
                owned_textures,
                scene,
                skip_first_quad,
            )
        } else {
            self.quads_and_glyphs_inner::<FLAG_CLIPPED>(
                renderer,
                writer,
                state,
                owned_textures,
                scene,
                skip_first_quad,
            )
        }
    }

    fn quads_and_glyphs_inner<const CLIP: u32>(
        &mut self,
        renderer: &mut MetalRenderer,
        writer: &mut InstanceBufferWriter,
        state: &mut EncoderState<'_>,
        owned_textures: &mut SmallVec<[Retained<ProtocolObject<dyn MTLTexture>>; 4]>,
        scene: &Scene,
        skip_first_quad: bool,
    ) -> Result<()> {
        let quads = if skip_first_quad && !scene.quads.is_empty() {
            &scene.quads[1..]
        } else {
            scene.quads.as_slice()
        };
        let monos = scene.monochrome_sprites.as_slice();
        let mut q_idx = 0;
        let q_len = quads.len();
        let mut g_idx = 0;
        let g_len = monos.len();
        let mut last_bits = renderer.hsla_cache.last_key;
        let mut last_rgba = renderer.hsla_cache.last_val;
        let base = self.base_ptr.as_ptr();
        let mut dst = unsafe { base.add(self.end) };

        while g_idx < g_len {
            let tex_id = monos[g_idx].tile.texture_id;
            self.end = unsafe { dst.offset_from(base) as usize };
            let resolved = self.texture(
                renderer,
                writer,
                state,
                owned_textures,
                TextureKey::Atlas(tex_id),
            )?;
            dst = unsafe { base.add(self.end) };
            let Some(tex_slot) = resolved else {
                while g_idx < g_len && monos[g_idx].tile.texture_id == tex_id {
                    g_idx += 1;
                }
                continue;
            };
            self.tier = UberTier::Full;
            let kind_unit = KIND_MONO | (tex_slot << 4) | CLIP;
            while g_idx < g_len && monos[g_idx].tile.texture_id == tex_id {
                let g_order = monos[g_idx].order;
                while q_idx < q_len && quads[q_idx].order <= g_order {
                    dst = Self::write_quad_fast::<CLIP>(
                        &quads[q_idx],
                        dst,
                        &mut self.extras,
                        &mut renderer.hsla_cache,
                        &mut self.tier,
                    );
                    q_idx += 1;
                }
                let has_next_q = q_idx < q_len;
                let next_q_order = if has_next_q { quads[q_idx].order } else { 0 };
                while g_idx < g_len
                    && monos[g_idx].tile.texture_id == tex_id
                    && (!has_next_q || monos[g_idx].order < next_q_order)
                {
                    dst = Self::write_mono_fast(
                        &monos[g_idx],
                        kind_unit,
                        dst,
                        &mut self.extras,
                        &mut renderer.hsla_cache,
                        &mut last_bits,
                        &mut last_rgba,
                    );
                    g_idx += 1;
                }
            }
        }
        while q_idx < q_len {
            dst = Self::write_quad_fast::<CLIP>(
                &quads[q_idx],
                dst,
                &mut self.extras,
                &mut renderer.hsla_cache,
                &mut self.tier,
            );
            q_idx += 1;
        }
        renderer.hsla_cache.last_key = last_bits;
        renderer.hsla_cache.last_val = last_rgba;
        self.end = unsafe { dst.offset_from(base) as usize };
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn quads_and_sprites(
        &mut self,
        renderer: &mut MetalRenderer,
        writer: &mut InstanceBufferWriter,
        state: &mut EncoderState<'_>,
        owned_textures: &mut SmallVec<[Retained<ProtocolObject<dyn MTLTexture>>; 4]>,
        scene: &Scene,
        skip_first_quad: bool,
        can_draw_mono: bool,
        can_draw_poly: bool,
    ) -> Result<()> {
        if self.clip_flag == 0 {
            self.quads_and_sprites_inner::<0>(
                renderer,
                writer,
                state,
                owned_textures,
                scene,
                skip_first_quad,
                can_draw_mono,
                can_draw_poly,
            )
        } else {
            self.quads_and_sprites_inner::<FLAG_CLIPPED>(
                renderer,
                writer,
                state,
                owned_textures,
                scene,
                skip_first_quad,
                can_draw_mono,
                can_draw_poly,
            )
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn quads_and_sprites_inner<const CLIP: u32>(
        &mut self,
        renderer: &mut MetalRenderer,
        writer: &mut InstanceBufferWriter,
        state: &mut EncoderState<'_>,
        owned_textures: &mut SmallVec<[Retained<ProtocolObject<dyn MTLTexture>>; 4]>,
        scene: &Scene,
        skip_first_quad: bool,
        can_draw_mono: bool,
        can_draw_poly: bool,
    ) -> Result<()> {
        let quads = if skip_first_quad && !scene.quads.is_empty() {
            &scene.quads[1..]
        } else {
            scene.quads.as_slice()
        };
        let monos = if can_draw_mono {
            scene.monochrome_sprites.as_slice()
        } else {
            &[]
        };
        let polys = if can_draw_poly {
            scene.polychrome_sprites.as_slice()
        } else {
            &[]
        };
        let (mut qi, mut mi, mut pi) = (0, 0, 0);
        let (ql, ml, pl) = (quads.len(), monos.len(), polys.len());
        let mut last_mono_tex: Option<(AtlasTextureId, Option<u32>)> = None;
        let mut last_poly_tex: Option<(AtlasTextureId, Option<u32>)> = None;
        let mut last_bits = renderer.hsla_cache.last_key;
        let mut last_rgba = renderer.hsla_cache.last_val;
        let base = self.base_ptr.as_ptr();
        let mut dst = unsafe { base.add(self.end) };

        while qi < ql || mi < ml || pi < pl {
            let qo = if qi < ql { quads[qi].order } else { u32::MAX };
            let mo = if mi < ml { monos[mi].order } else { u32::MAX };
            let po = if pi < pl { polys[pi].order } else { u32::MAX };
            let order = qo.min(mo).min(po);

            while qi < ql && quads[qi].order == order {
                dst = Self::write_quad_fast::<CLIP>(
                    &quads[qi],
                    dst,
                    &mut self.extras,
                    &mut renderer.hsla_cache,
                    &mut self.tier,
                );
                qi += 1;
            }
            while mi < ml && monos[mi].order == order {
                let tex_id = monos[mi].tile.texture_id;
                let tex_slot = if let Some((cached, slot)) = last_mono_tex
                    && cached == tex_id
                {
                    slot
                } else {
                    self.end = unsafe { dst.offset_from(base) as usize };
                    let prev_start = self.start;
                    let resolved = self.texture(
                        renderer,
                        writer,
                        state,
                        owned_textures,
                        TextureKey::Atlas(tex_id),
                    )?;
                    dst = unsafe { base.add(self.end) };
                    if self.start != prev_start {
                        last_poly_tex = None;
                    }
                    last_mono_tex = Some((tex_id, resolved));
                    resolved
                };
                if let Some(tex_slot) = tex_slot {
                    self.tier = UberTier::Full;
                    let kind_unit = KIND_MONO | (tex_slot << 4) | CLIP;
                    while mi < ml && monos[mi].order == order && monos[mi].tile.texture_id == tex_id
                    {
                        dst = Self::write_mono_fast(
                            &monos[mi],
                            kind_unit,
                            dst,
                            &mut self.extras,
                            &mut renderer.hsla_cache,
                            &mut last_bits,
                            &mut last_rgba,
                        );
                        mi += 1;
                    }
                } else {
                    while mi < ml && monos[mi].order == order && monos[mi].tile.texture_id == tex_id
                    {
                        mi += 1;
                    }
                }
            }
            while pi < pl && polys[pi].order == order {
                let tex_id = polys[pi].tile.texture_id;
                let tex_slot = if let Some((cached, slot)) = last_poly_tex
                    && cached == tex_id
                {
                    slot
                } else {
                    self.end = unsafe { dst.offset_from(base) as usize };
                    let prev_start = self.start;
                    let resolved = self.texture(
                        renderer,
                        writer,
                        state,
                        owned_textures,
                        TextureKey::Atlas(tex_id),
                    )?;
                    dst = unsafe { base.add(self.end) };
                    if self.start != prev_start {
                        last_mono_tex = None;
                    }
                    last_poly_tex = Some((tex_id, resolved));
                    resolved
                };
                if let Some(tex_slot) = tex_slot {
                    self.tier = UberTier::Full;
                    while pi < pl && polys[pi].order == order && polys[pi].tile.texture_id == tex_id
                    {
                        dst = Self::write_poly_fast(
                            &polys[pi],
                            tex_slot,
                            CLIP,
                            dst,
                            &mut self.extras,
                        );
                        pi += 1;
                    }
                } else {
                    while pi < pl && polys[pi].order == order && polys[pi].tile.texture_id == tex_id
                    {
                        pi += 1;
                    }
                }
            }
        }
        renderer.hsla_cache.last_key = last_bits;
        renderer.hsla_cache.last_val = last_rgba;
        self.end = unsafe { dst.offset_from(base) as usize };
        Ok(())
    }

    #[inline(always)]
    pub(super) fn quad(&mut self, quad: &Quad, cache: &mut HslaCache) {
        let clip_flag = self.clip_flag;
        let no_border = is_zero_edges(quad.border_widths);
        if no_border && let Some(solid_hsla) = quad.background.as_solid() {
            if is_zero_corners(quad.corner_radii) {
                self.push_quad(UberQuad {
                    bounds: quad.bounds,
                    mask: quad.content_mask.bounds,
                    color: cache.rgba(solid_hsla),
                    kind_flags: KIND_SOLID | clip_flag,
                    aux0: 0,
                    aux1: 0,
                    aux2: 0,
                });
                return;
            }
            if let Some(r) = uniform_radius(quad.corner_radii) {
                self.push_quad(UberQuad {
                    bounds: quad.bounds,
                    mask: quad.content_mask.bounds,
                    color: cache.rgba(solid_hsla),
                    kind_flags: KIND_ROUNDED_SOLID | ((quad.border_style as u32) << 8) | clip_flag,
                    aux0: r.to_bits(),
                    aux1: 0,
                    aux2: 0,
                });
                return;
            }
        }
        if self.tier == UberTier::Solid {
            self.tier = UberTier::Shape;
        }
        let border_color = if no_border {
            [0.; 4]
        } else {
            cache.rgba(quad.border_color)
        };
        let (color, fill_slot, fill_flag) = if let Some(solid_hsla) = quad.background.as_solid() {
            (cache.rgba(solid_hsla), 0, 0)
        } else {
            let fill = Fill::from_background(quad.background, cache);
            let slot = self.push_extra(UberSlot {
                fill: FillExtra { fill, pad: [0; 4] },
            });
            ([0.; 4], slot, 1024u32)
        };
        let shape_slot = self.push_extra(UberSlot {
            shape: ShapeExtra {
                radii: quad.corner_radii,
                border_widths: quad.border_widths,
                border_color,
                fill_slot,
                pad: [0; 3],
            },
        });
        self.push_quad(UberQuad {
            bounds: quad.bounds,
            mask: quad.content_mask.bounds,
            color,
            kind_flags: KIND_SHAPE | ((quad.border_style as u32) << 8) | fill_flag | clip_flag,
            aux0: shape_slot,
            aux1: 0,
            aux2: 0,
        });
    }

    pub(super) fn shadow(&mut self, shadow: &Shadow, cache: &mut HslaCache) {
        if self.tier == UberTier::Solid {
            self.tier = UberTier::Shape;
        }
        let shadow_slot = self.push_extra(UberSlot {
            shadow: ShadowExtra {
                shape_bounds: shadow.shape_bounds,
                shape_radii: shadow.shape_corner_radii,
                corner_radii: shadow.corner_radii,
                blur_radius: shadow.blur_radius.0,
                pad: [0; 3],
            },
        });
        let inset_flag = if shadow.inset.as_bool() { 256 } else { 0 };
        self.push_quad(UberQuad {
            bounds: shadow.bounds,
            mask: shadow.content_mask.bounds,
            color: cache.rgba(shadow.color),
            kind_flags: KIND_SHADOW | inset_flag | self.clip_flag,
            aux0: shadow.knockout,
            aux1: shadow_slot,
            aux2: 0,
        });
    }

    pub(super) fn underline(&mut self, line: &Underline, cache: &mut HslaCache) {
        let color = cache.rgba(line.color);
        let clip_flag = self.clip_flag;
        if line.wavy.as_bool() {
            if self.tier == UberTier::Solid {
                self.tier = UberTier::Shape;
            }
            self.push_quad(UberQuad {
                bounds: line.bounds,
                mask: line.content_mask.bounds,
                color,
                kind_flags: KIND_WAVE | clip_flag,
                aux0: line.thickness.0.to_bits(),
                aux1: 0,
                aux2: 0,
            });
        } else {
            self.push_quad(UberQuad {
                bounds: line.bounds,
                mask: line.content_mask.bounds,
                color,
                kind_flags: KIND_SOLID | clip_flag,
                aux0: 0,
                aux1: 0,
                aux2: 0,
            });
        }
    }

    #[inline(always)]
    pub(super) fn mono(&mut self, sprite: &MonochromeSprite, tex_slot: u32, cache: &mut HslaCache) {
        self.tier = UberTier::Full;
        let tile = &sprite.tile.bounds;
        let aux0 = pack_pair(tile.origin.x.0, tile.origin.y.0);
        let aux1 = pack_pair(tile.size.width.0, tile.size.height.0);
        let (transform_flag, aux2) = if is_unit_transform(&sprite.transformation) {
            (0, 0)
        } else {
            let slot = self.push_extra(UberSlot {
                transform: TransformExtra {
                    transform: sprite.transformation,
                    pad: [0; 10],
                },
            });
            (256, slot)
        };
        self.push_quad(UberQuad {
            bounds: sprite.bounds,
            mask: sprite.content_mask.bounds,
            color: cache.rgba(sprite.color),
            kind_flags: KIND_MONO | (tex_slot << 4) | transform_flag | self.clip_flag,
            aux0,
            aux1,
            aux2,
        });
    }

    #[inline(always)]
    pub(super) fn poly(&mut self, sprite: &PolychromeSprite, tex_slot: u32) {
        self.tier = UberTier::Full;
        let tile = &sprite.tile.bounds;
        let aux0 = pack_pair(tile.origin.x.0, tile.origin.y.0);
        let aux1 = pack_pair(tile.size.width.0, tile.size.height.0);
        let gray_flag = if sprite.grayscale.as_bool() { 256 } else { 0 };
        let (radii_flag, aux2) = if is_zero_corners(sprite.corner_radii) {
            (0, 0)
        } else if let Some(r) = uniform_radius(sprite.corner_radii) {
            (512, r.to_bits())
        } else {
            let slot = self.push_extra(UberSlot {
                radii: RadiiExtra {
                    radii: sprite.corner_radii,
                    pad: [0; 12],
                },
            });
            (1024, slot)
        };
        self.push_quad(UberQuad {
            bounds: sprite.bounds,
            mask: sprite.content_mask.bounds,
            color: [0., 0., 0., sprite.opacity],
            kind_flags: KIND_POLY | (tex_slot << 4) | gray_flag | radii_flag | self.clip_flag,
            aux0,
            aux1,
            aux2,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_solid_bits_matches_as_solid() {
        let color = gpui::hsla(0.62, 0.35, 0.25, 0.85);
        let solid: Background = color.into();
        assert_eq!(
            background_solid_bits(&solid),
            solid.as_solid().map(hsla_bits)
        );
        let grad = gpui::linear_gradient(
            90.0,
            gpui::linear_color_stop(color, 0.0),
            gpui::linear_color_stop(gpui::hsla(0.1, 0.5, 0.5, 1.0), 1.0),
        );
        assert_eq!(background_solid_bits(&grad), None);
        let slash = gpui::pattern_slash(color, 2.0, 4.0);
        assert_eq!(background_solid_bits(&slash), None);
    }

    #[test]
    fn f16_helpers_round_trip_exact_and_subnormals() {
        for value in [0.0f32, 0.5, 1.0, 2.0, 6.0, 12.0, 64.0, 512.0, 2048.0] {
            let h = f32_to_f16(value);
            assert_eq!(f16_to_f32(h), value, "exact roundtrip for {value}");
        }
        assert!(pack_exact_f16_pair(12.0, 2.0).is_some());
        assert!(pack_exact_f16_pair(1.3333334, 1.0).is_none());
        for i in 0..=255 {
            let v = i as f32 / 255.0;
            let decoded = f16_to_f32(f32_to_f16(v));
            assert!(
                (decoded - v).abs() <= 0.0005,
                "precision for {v}: {decoded}"
            );
        }
    }
}
