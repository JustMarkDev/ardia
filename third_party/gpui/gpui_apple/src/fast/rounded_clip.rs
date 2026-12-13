//! Evaluate independent rounded padding edges directly in colour fragments.
//! Nested scopes append geometry and siblings restore the enclosing stack.
//! Children draw at the enclosing sprite's depth and inherit its clip stack.

use std::{mem, ptr::NonNull};

use anyhow::{Context as _, Result};
use gpui::{PolychromeSprite, Rgba, Scene};
use objc2::runtime::ProtocolObject;
use objc2_metal::{
    MTLBlendFactor, MTLDevice, MTLPixelFormat, MTLRenderCommandEncoder,
    MTLRenderPipelineColorAttachmentDescriptor, MTLResourceOptions,
};

use crate::metal_renderer::MetalRenderer;

pub(crate) use gpui::rounded_clip_group as group;

/// Geometry is copied into Metal's command stream, never retained in a shared
/// mutable texture. A stack remains valid when sibling scopes overlap.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Clip {
    bounds: [f32; 4],
    horizontal: [f32; 4],
    vertical: [f32; 4],
}

/// Scale the destination by the uncovered fraction of each native view pixel.
pub(crate) fn configure_native_hole_blend(
    label: &str,
    attachment: &MTLRenderPipelineColorAttachmentDescriptor,
) {
    if label == "native_views" {
        attachment.setSourceRGBBlendFactor(MTLBlendFactor::Zero);
        attachment.setSourceAlphaBlendFactor(MTLBlendFactor::Zero);
    }
}

pub(crate) fn default_mask(encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>) {
    let count = 0u32;
    let empty = [0f32; 12];
    // SAFETY: Both values are live for the call, which copies their bytes into
    // the fragment slots the injected clip parameters read.
    unsafe {
        encoder.setFragmentBytes_length_atIndex(NonNull::from(&count).cast(), 4, 29);
        encoder.setFragmentBytes_length_atIndex(NonNull::from(&empty).cast(), 48, 28);
    }
}

pub(crate) fn bind(
    encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
    clips: &[Clip],
    device: &ProtocolObject<dyn MTLDevice>,
) -> Result<()> {
    let count = clips.len() as u32;
    // SAFETY: `count` is live for the call, which copies its bytes.
    unsafe {
        encoder.setFragmentBytes_length_atIndex(NonNull::from(&count).cast(), 4, 29);
    }
    if !clips.is_empty() {
        let length = mem::size_of_val(clips);
        if length <= 4096 {
            // SAFETY: `clips` is live for the call, which copies its `length` bytes.
            unsafe {
                encoder.setFragmentBytes_length_atIndex(NonNull::from(clips).cast(), length, 28);
            }
        } else {
            // SAFETY: Metal copies `length` bytes of the live `clips` slice.
            let buffer = unsafe {
                device.newBufferWithBytes_length_options(
                    NonNull::from(clips).cast(),
                    length,
                    MTLResourceOptions::StorageModeShared,
                )
            };
            let buffer =
                buffer.with_context(|| format!("allocating {length} bytes for rounded clips"))?;
            // SAFETY: The buffer holds `clips.len()` clips from offset zero, and
            // the encoder retains it until the command buffer completes.
            unsafe {
                encoder.setFragmentBuffer_offset_atIndex(Some(&buffer), 0, 28);
            }
        }
    }
    Ok(())
}

pub(crate) fn child_scenes(scene: &Scene) -> impl Iterator<Item = &Scene> {
    scene.polychrome_sprites.iter().filter_map(move |sprite| {
        group(scene, sprite.tile.texture_id).and_then(|frame| frame.content.scene())
    })
}

pub(crate) fn has_child_groups(scene: &Scene) -> bool {
    child_scenes(scene).any(|child| !child.groups.is_empty() || has_child_groups(child))
}

pub(crate) fn raster_nested_tiles(
    renderer: &mut MetalRenderer,
    scene: &Scene,
    format: MTLPixelFormat,
) {
    for child in child_scenes(scene) {
        crate::fast::layers::raster::rasterize_tiles(renderer, child, format);
    }
}

pub(crate) fn vertical_radii(child: &Scene) -> Result<Rgba> {
    Ok(child
        .layers
        .frames
        .iter()
        .find(|frame| frame.key.0 == u32::MAX)
        .context("rounded clip geometry")?
        .background)
}

impl Clip {
    pub(crate) fn new(sprite: &PolychromeSprite, radii: Rgba) -> Self {
        let b = sprite.bounds;
        let r = sprite.corner_radii;
        Clip {
            bounds: [b.origin.x.0, b.origin.y.0, b.right().0, b.bottom().0],
            horizontal: [
                r.top_left.0,
                r.top_right.0,
                r.bottom_right.0,
                r.bottom_left.0,
            ],
            vertical: [radii.r, radii.g, radii.b, radii.a],
        }
    }
}
