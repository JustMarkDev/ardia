use std::{mem, ptr::NonNull};

use anyhow::{Context as _, Result};
use gpui::{Bounds, PolychromeSprite, Rgba, ScaledPixels, Scene};
use objc2::runtime::ProtocolObject;
use objc2_metal::{
    MTLBlendFactor, MTLRenderCommandEncoder, MTLRenderPipelineColorAttachmentDescriptor,
};

pub(crate) use gpui::rounded_clip_group as group;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Clip {
    bounds: [f32; 4],
    horizontal: [f32; 4],
    vertical: [f32; 4],
}

pub(crate) fn configure_native_hole_blend(
    label: &str,
    attachment: &MTLRenderPipelineColorAttachmentDescriptor,
) {
    if label == "native_views" {
        attachment.setSourceRGBBlendFactor(MTLBlendFactor::Zero);
        attachment.setSourceAlphaBlendFactor(MTLBlendFactor::Zero);
    }
}

pub(crate) fn bind(
    encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
    clips: &[Clip],
    writer: &mut crate::metal_renderer::InstanceBufferWriter,
) -> Result<()> {
    let count = clips.len() as u32;
    unsafe {
        encoder.setFragmentBytes_length_atIndex(NonNull::from(&count).cast(), 4, 29);
    }
    if !clips.is_empty() {
        let length = mem::size_of_val(clips);
        if length <= 4096 {
            unsafe {
                encoder.setFragmentBytes_length_atIndex(NonNull::from(clips).cast(), length, 28);
            }
        } else {
            let binding = writer.write(clips)?;
            unsafe {
                encoder.setFragmentBuffer_offset_atIndex(
                    Some(&*binding.buffer),
                    binding.offset,
                    28,
                );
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

    #[inline(always)]
    pub(crate) fn safe_interior(&self) -> ClipSafeInterior {
        let [left, top, right, bottom] = self.bounds;
        if !(left.is_finite()
            && top.is_finite()
            && right.is_finite()
            && bottom.is_finite()
            && left < right
            && top < bottom
            && self.horizontal.iter().all(|v| v.is_finite())
            && self.vertical.iter().all(|v| v.is_finite()))
        {
            return ClipSafeInterior::ALWAYS_CLIP;
        }
        let corner_h = |i: usize| {
            if self.horizontal[i] > 0.0 && self.vertical[i] > 0.0 {
                self.horizontal[i]
            } else {
                0.0
            }
        };
        let corner_v = |i: usize| {
            if self.horizontal[i] > 0.0 && self.vertical[i] > 0.0 {
                self.vertical[i]
            } else {
                0.0
            }
        };
        let top_r = corner_v(0).max(corner_v(1));
        let bot_r = corner_v(2).max(corner_v(3));
        let left_r = corner_h(0).max(corner_h(3));
        let right_r = corner_h(1).max(corner_h(2));
        ClipSafeInterior {
            outer_left: left.ceil(),
            outer_top: top.ceil(),
            outer_right: right.floor(),
            outer_bottom: bottom.floor(),
            v_top: (top + top_r).ceil(),
            v_bottom: (bottom - bot_r).floor(),
            h_left: (left + left_r).ceil(),
            h_right: (right - right_r).floor(),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ClipSafeInterior {
    outer_left: f32,
    outer_top: f32,
    outer_right: f32,
    outer_bottom: f32,
    v_top: f32,
    v_bottom: f32,
    h_left: f32,
    h_right: f32,
}

impl ClipSafeInterior {
    const ALWAYS_CLIP: Self = Self {
        outer_left: f32::INFINITY,
        outer_top: f32::INFINITY,
        outer_right: f32::NEG_INFINITY,
        outer_bottom: f32::NEG_INFINITY,
        v_top: f32::INFINITY,
        v_bottom: f32::NEG_INFINITY,
        h_left: f32::INFINITY,
        h_right: f32::NEG_INFINITY,
    };

    #[inline(always)]
    pub(crate) fn needs_clip(
        &self,
        bounds: Bounds<ScaledPixels>,
        mask: Bounds<ScaledPixels>,
    ) -> bool {
        let x0 = bounds.origin.x.0.max(mask.origin.x.0);
        let y0 = bounds.origin.y.0.max(mask.origin.y.0);
        let x1 = (bounds.origin.x.0 + bounds.size.width.0).min(mask.origin.x.0 + mask.size.width.0);
        let y1 =
            (bounds.origin.y.0 + bounds.size.height.0).min(mask.origin.y.0 + mask.size.height.0);
        if x0 >= x1 || y0 >= y1 {
            return false;
        }
        if !(x0 >= self.outer_left
            && x1 <= self.outer_right
            && y0 >= self.outer_top
            && y1 <= self.outer_bottom)
        {
            return true;
        }
        if y0 >= self.v_top && y1 <= self.v_bottom {
            return false;
        }
        if x0 >= self.h_left && x1 <= self.h_right {
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<ScaledPixels> {
        Bounds::new(
            point(ScaledPixels(x), ScaledPixels(y)),
            size(ScaledPixels(w), ScaledPixels(h)),
        )
    }

    fn clip(bounds: [f32; 4], horizontal: [f32; 4], vertical: [f32; 4]) -> Clip {
        Clip {
            bounds,
            horizontal,
            vertical,
        }
    }

    #[test]
    fn safe_interior_skips_middle_bands_and_clips_corners() {
        let safe = clip([10.0, 20.0, 210.0, 320.0], [12.0; 4], [12.0; 4]).safe_interior();
        let full = rect(0.0, 0.0, 500.0, 500.0);

        assert!(!safe.needs_clip(rect(10.0, 32.0, 200.0, 276.0), full));
        assert!(!safe.needs_clip(rect(22.0, 20.0, 176.0, 300.0), full));

        assert!(safe.needs_clip(rect(10.0, 20.0, 20.0, 20.0), full));
        assert!(safe.needs_clip(rect(195.0, 20.0, 15.0, 20.0), full));
        assert!(safe.needs_clip(rect(195.0, 300.0, 15.0, 20.0), full));
        assert!(safe.needs_clip(rect(10.0, 300.0, 20.0, 20.0), full));

        assert!(safe.needs_clip(rect(9.5, 40.0, 100.0, 40.0), full));
        assert!(safe.needs_clip(rect(10.0, 40.0, 200.5, 40.0), full));
        assert!(!safe.needs_clip(rect(0.0, 40.0, 500.0, 40.0), rect(10.0, 32.0, 200.0, 200.0)));
    }

    #[test]
    fn safe_interior_handles_fractional_empty_and_non_finite_clips() {
        let full = rect(0.0, 0.0, 500.0, 500.0);

        let frac = clip([10.2, 20.4, 110.8, 120.6], [8.3; 4], [8.3; 4]).safe_interior();
        assert!(frac.needs_clip(rect(10.2, 30.0, 90.0, 50.0), full));
        assert!(!frac.needs_clip(rect(11.0, 29.0, 99.0, 83.0), full));
        assert!(frac.needs_clip(rect(11.0, 29.0, 99.5, 83.0), full));

        let empty_w = clip([10.0, 20.0, 10.0, 120.0], [0.0; 4], [0.0; 4]).safe_interior();
        assert!(empty_w.needs_clip(rect(10.0, 30.0, 5.0, 10.0), full));

        let inverted = clip([100.0, 20.0, 10.0, 120.0], [0.0; 4], [0.0; 4]).safe_interior();
        assert!(inverted.needs_clip(rect(20.0, 30.0, 10.0, 10.0), full));

        let nan_bound = clip([f32::NAN, 0.0, 100.0, 100.0], [0.0; 4], [0.0; 4]).safe_interior();
        assert!(nan_bound.needs_clip(rect(10.0, 10.0, 20.0, 20.0), full));

        let nan_radius = clip(
            [0.0, 0.0, 100.0, 100.0],
            [f32::NAN, 0.0, 0.0, 0.0],
            [8.0; 4],
        )
        .safe_interior();
        assert!(nan_radius.needs_clip(rect(10.0, 10.0, 20.0, 20.0), full));

        let inf_bound = clip([0.0, 0.0, f32::INFINITY, 100.0], [0.0; 4], [0.0; 4]).safe_interior();
        assert!(inf_bound.needs_clip(rect(10.0, 10.0, 20.0, 20.0), full));

        let oversized = clip([0.0, 0.0, 20.0, 20.0], [15.0; 4], [15.0; 4]).safe_interior();
        assert!(oversized.needs_clip(rect(5.0, 5.0, 10.0, 10.0), full));

        let normal = clip([0.0, 0.0, 100.0, 100.0], [10.0; 4], [10.0; 4]).safe_interior();
        assert!(!normal.needs_clip(rect(5.0, 5.0, 0.0, 10.0), full));
        assert!(!normal.needs_clip(rect(5.0, 5.0, 10.0, 10.0), rect(20.0, 20.0, 10.0, 10.0)));
        assert!(normal.needs_clip(
            rect(f32::NAN, 20.0, 10.0, 10.0),
            rect(f32::NAN, 20.0, 10.0, 10.0)
        ));
    }

    #[test]
    fn safe_interior_respects_asymmetric_corners() {
        let full = rect(0.0, 0.0, 500.0, 500.0);
        let top_left_only = clip(
            [0.0, 0.0, 100.0, 100.0],
            [12.0, 0.0, 0.0, 0.0],
            [12.0, 0.0, 0.0, 0.0],
        )
        .safe_interior();
        assert!(top_left_only.needs_clip(rect(0.0, 0.0, 12.0, 12.0), full));
        assert!(!top_left_only.needs_clip(rect(12.0, 0.0, 88.0, 12.0), full));
        assert!(!top_left_only.needs_clip(rect(0.0, 12.0, 100.0, 88.0), full));
    }
}
