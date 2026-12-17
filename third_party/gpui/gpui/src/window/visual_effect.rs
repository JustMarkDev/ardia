use crate::{
    BackdropAppearance, Bounds, Corners, Pixels, VisualEffectBlending, VisualEffectLayers,
    VisualEffectMaterial, VisualEffectRegion, VisualEffectState, Window,
};
use std::sync::Arc;

const IMPLICIT_ID: u64 = 1 << 63;

/// A request to show a system material beneath the window's content, made
/// while painting.
#[derive(Clone, Debug, PartialEq)]
pub struct PaintVisualEffect {
    /// A stable identifier for the region, or `None` to derive one from the
    /// element painting it.
    pub id: Option<u64>,
    /// Where the material is shown.
    pub bounds: Bounds<Pixels>,
    /// The radius of each corner.
    pub corner_radii: Corners<Pixels>,
    /// Whether the corners follow the platform's continuous curve.
    pub continuous: bool,
    /// The material shown.
    pub material: VisualEffectMaterial,
    /// What the material blurs.
    pub blending: VisualEffectBlending,
    /// Whether the material looks active.
    pub state: VisualEffectState,
    /// Whether the material uses its emphasized look.
    pub emphasized: bool,
    /// The appearance the material is drawn in. `System` follows the window.
    pub appearance: BackdropAppearance,
    /// Layers drawn over the material, or `None` for the material alone.
    pub layers: Option<Arc<VisualEffectLayers>>,
    /// The corners of a triangle, in the unit space of the bounds, outside
    /// which the material is hidden. Corner radii are ignored when it is set.
    pub triangle: Option<[[f32; 2]; 3]>,
}

impl Default for PaintVisualEffect {
    fn default() -> Self {
        Self {
            id: None,
            bounds: Bounds::default(),
            corner_radii: Corners::default(),
            continuous: false,
            material: VisualEffectMaterial::default(),
            blending: VisualEffectBlending::default(),
            state: VisualEffectState::default(),
            emphasized: false,
            appearance: BackdropAppearance::System,
            layers: None,
            triangle: None,
        }
    }
}

impl Window {
    /// Whether the platform shows the system materials painted with
    /// [`Self::paint_visual_effect`].
    pub fn composites_visual_effects(&self) -> bool {
        self.platform_window.composites_visual_effects()
    }

    /// Shows a system material beneath the window's content within the given
    /// bounds, clipped to the current content mask. What is painted before it
    /// there is hidden and what is painted after it is drawn on top.
    ///
    /// Inside element opacity, the material fades with its element, showing
    /// what is behind the window's content rather than what the window painted
    /// beneath it. Nothing is shown while the element is fully transparent or
    /// where the platform has no system materials.
    pub fn paint_visual_effect(&mut self, effect: PaintVisualEffect) {
        self.invalidator.debug_assert_paint();
        let opacity = self.element_opacity();
        if opacity.is_nan() || opacity <= 0. || effect.bounds.is_empty() {
            return;
        }
        if !self.composites_visual_effects() {
            return;
        }
        let id = match effect.id {
            Some(id) => id & !IMPLICIT_ID,
            None => {
                let index = self.next_frame.scene.visual_effect_count() as u64 + 1;
                let scope = self.element_id_stack.hash().as_u64();
                IMPLICIT_ID | (scope ^ index.wrapping_mul(0x9e37_79b9_7f4a_7c15))
            }
        };
        let triangle = effect.triangle.and_then(crate::unit_triangle);
        if effect.triangle.is_some() && triangle.is_none() {
            return;
        }
        let (bounds, content_mask, length_scale) = self.native_region_frame(effect.bounds);
        let corners = Corners {
            top_left: effect.corner_radii.top_left.max(Pixels::ZERO),
            top_right: effect.corner_radii.top_right.max(Pixels::ZERO),
            bottom_right: effect.corner_radii.bottom_right.max(Pixels::ZERO),
            bottom_left: effect.corner_radii.bottom_left.max(Pixels::ZERO),
        }
        .clamp_radii_for_quad_size(effect.bounds.size);
        let corner_radii = corners.scale(self.scale_factor() * length_scale);
        let layers = effect.layers.filter(|layers| !layers.is_empty());
        let region = VisualEffectRegion {
            id,
            order: 0,
            bounds,
            content_mask,
            corner_radii,
            continuous: effect.continuous,
            material: effect.material,
            blending: effect.blending,
            state: effect.state,
            emphasized: effect.emphasized,
            appearance: effect.appearance,
            layers: layers.clone(),
            alpha: opacity.min(1.),
            triangle,
        };
        self.next_frame.scene.insert_visual_effect(region);
    }
}
