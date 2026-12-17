use super::{DrawOrder, PaintNativeView, PaintOperation, Primitive, Scene};
use crate::{
    BackdropAppearance, BackdropGradients, BorderStyle, Bounds, ContentMask, Corners, GrainTexture,
    Point, Rgba, ScaledPixels, point,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use std::sync::Arc;

/// The material a [`VisualEffectRegion`] is drawn with, matching AppKit's
/// `NSVisualEffectMaterial`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum VisualEffectMaterial {
    /// The material of a window's titlebar.
    Titlebar,
    /// The material of selected content.
    Selection,
    /// The material of a menu.
    Menu,
    /// The material of a popover.
    Popover,
    /// The material of a sidebar.
    Sidebar,
    /// The material of a table's or list's header.
    HeaderView,
    /// The material of a sheet.
    Sheet,
    /// The material of a window's background.
    #[default]
    WindowBackground,
    /// The material of a heads-up display window.
    HudWindow,
    /// The material of full-screen modal interface.
    FullScreenUi,
    /// The material of a tooltip.
    ToolTip,
    /// The material of opaque content backgrounds.
    ContentBackground,
    /// The material shown beneath a window's background.
    UnderWindowBackground,
    /// The material shown beneath a document's pages.
    UnderPageBackground,
    /// Any `NSVisualEffectMaterial` by its raw value, passed to the platform
    /// unchanged. Where the platform doesn't keep the value, the heads-up
    /// display material is shown instead.
    Raw(i64),
}

impl VisualEffectMaterial {
    /// Every named material, in the order AppKit numbers them.
    pub const ALL: [Self; 14] = [
        Self::Titlebar,
        Self::Selection,
        Self::Menu,
        Self::Popover,
        Self::Sidebar,
        Self::HeaderView,
        Self::Sheet,
        Self::WindowBackground,
        Self::HudWindow,
        Self::FullScreenUi,
        Self::ToolTip,
        Self::ContentBackground,
        Self::UnderWindowBackground,
        Self::UnderPageBackground,
    ];
}

/// What a [`VisualEffectRegion`] blurs, matching AppKit's
/// `NSVisualEffectBlendingMode`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum VisualEffectBlending {
    /// Blurs what is behind the window, such as the desktop.
    #[default]
    BehindWindow,
    /// Blurs the window's own views beneath the region.
    WithinWindow,
}

/// Whether a [`VisualEffectRegion`] looks active, matching AppKit's
/// `NSVisualEffectState`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum VisualEffectState {
    /// Looks active while its window is key.
    #[default]
    FollowsWindowActiveState,
    /// Always looks active.
    Active,
    /// Always looks inactive.
    Inactive,
}

/// A film grain drawn over a [`VisualEffectLayers`] stack, from the same
/// tiles as the window backdrop's grain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GrainLayer {
    /// The pattern drawn.
    pub texture: GrainTexture,
    /// How opaque the grain is, from 0 to 1.
    pub intensity: f32,
    /// The seed the pattern is generated from.
    pub seed: u32,
}

/// Layers drawn inside a visual effect, above its material and beneath
/// everything painted after it, like the window backdrop's layers: a base
/// tint, then the gradients as one group at their opacity, then the grain.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VisualEffectLayers {
    /// A color filling the region over the material.
    pub tint: Option<Rgba>,
    /// Gradients drawn over the tint, in the unit space of the region.
    pub gradients: BackdropGradients,
    /// A grain drawn over the gradients.
    pub grain: Option<GrainLayer>,
    /// Whether the gradient colors are Display P3 values rather than sRGB.
    pub display_p3: bool,
}

impl VisualEffectLayers {
    /// Whether no layer is drawn.
    pub fn is_empty(&self) -> bool {
        self.tint.is_none_or(|tint| tint.a <= 0.)
            && self.gradients.is_empty()
            && self.grain.is_none_or(|grain| grain.intensity <= 0.)
    }
}

/// Where the platform shows a system material, such as an
/// `NSVisualEffectView` on macOS, beneath the window's content.
///
/// Like a native view, the region erases what was painted before it and is
/// covered by what is painted after it.
#[derive(Clone, Debug, PartialEq)]
pub struct VisualEffectRegion {
    /// Identifies the region from frame to frame, so its platform view is reused.
    pub id: u64,
    /// The region's position among the scene's other primitives.
    pub order: DrawOrder,
    /// Where the region is laid out, before clipping.
    pub bounds: Bounds<ScaledPixels>,
    /// The clip applied to the region.
    pub content_mask: Bounds<ScaledPixels>,
    /// The radius of each corner, clamped to fit the bounds.
    pub corner_radii: Corners<ScaledPixels>,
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
    /// How opaque the region is, from 0 to 1, following element opacity.
    pub alpha: f32,
    /// The corners of a triangle, in the unit space of the bounds, outside
    /// which the material is hidden. Corner radii are ignored when it is set.
    pub triangle: Option<[[f32; 2]; 3]>,
}

impl VisualEffectRegion {
    /// The part of the region its content mask leaves visible.
    pub fn visible_bounds(&self) -> Bounds<ScaledPixels> {
        self.bounds.intersect(&self.content_mask)
    }

    /// Whether the content mask hides part of the region.
    pub fn is_clipped(&self) -> bool {
        self.visible_bounds() != self.bounds
    }
}

impl Scene {
    /// Adds a region where the platform shows a system material, in paint order.
    pub fn insert_visual_effect(&mut self, region: VisualEffectRegion) {
        self.insert_visual_effect_or(region, None);
    }

    #[allow(missing_docs)]
    pub fn insert_visual_effect_with_fallback(
        &mut self,
        region: VisualEffectRegion,
        fallback: Vec<Primitive>,
    ) {
        self.insert_visual_effect_or(region, Some(fallback));
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn insert_visual_effect_or(
        &mut self,
        region: VisualEffectRegion,
        fallback: Option<Vec<Primitive>>,
    ) {
        if region.visible_bounds().is_empty() {
            return;
        }
        if let Some(fallback) = fallback.clone() {
            self.fallbacks.push((self.paint_operations.len(), fallback));
        }
        if !self.open_groups.is_empty() {
            let visible = region.visible_bounds();
            let beneath = self.fallback_beneath_group(region.alpha, visible, fallback.as_ref());
            let routed = region.clone();
            self.insert_native_into_group(beneath, |scene| {
                scene.insert_visual_effect_or(routed, None)
            });
        } else if let Some(&layer) = self.layer_stack.last()
            && let Some(layer) = self.pending_layers.get_mut(layer)
        {
            layer.bounds = layer.bounds.join(&region.visible_bounds());
            layer.has_native_view = true;
            let index = self.paint_operations.len();
            match layer.primitives.last_mut() {
                Some(range) if range.end == index => range.end += 1,
                _ => layer.primitives.push(index..index + 1),
            }
        } else {
            self.place_visual_effect(region.clone(), fallback);
        }
        self.paint_operations
            .push(PaintOperation::VisualEffect(region));
    }

    pub(super) fn place_visual_effect(
        &mut self,
        mut region: VisualEffectRegion,
        fallback: Option<Vec<Primitive>>,
    ) {
        if self.places_fallback(region.alpha, region.visible_bounds(), fallback) {
            return;
        }
        region.order = crate::fast::beyond_window::bands::order(
            self,
            region.visible_bounds(),
            self.paint_operations.len(),
        );
        let content_mask = ContentMask {
            bounds: region.content_mask,
        };
        let cutouts = match region.triangle {
            Some(corners) => triangle_cutouts(region.bounds, corners, region.visible_bounds()),
            None => rounded_cutouts(region.bounds, region.corner_radii, region.continuous),
        };
        for bounds in cutouts {
            if bounds.intersects(&region.content_mask) {
                self.native_views.push(PaintNativeView::cutout(
                    region.order,
                    bounds,
                    content_mask,
                    region.alpha,
                ));
            }
        }
        self.visual_effect_regions.push(region);
    }
}

/// Rectangles that together cover a rounded rectangle from inside, so that
/// erasing them leaves what was painted beyond its corners.
fn rounded_cutouts(
    bounds: Bounds<ScaledPixels>,
    corner_radii: Corners<ScaledPixels>,
    continuous: bool,
) -> SmallVec<[Bounds<ScaledPixels>; 32]> {
    let mut cutouts = SmallVec::new();
    if bounds.is_empty() {
        return cutouts;
    }
    let (left, top) = (bounds.left().0, bounds.top().0);
    let (right, bottom) = (bounds.right().0, bounds.bottom().0);
    let limit = (right - left).min(bottom - top) / 2.;
    let clamped = [
        corner_radii.top_left,
        corner_radii.top_right,
        corner_radii.bottom_right,
        corner_radii.bottom_left,
    ]
    .map(|corner| {
        if corner.0.is_nan() || corner.0 < 1. {
            0.
        } else {
            corner.0.min(limit)
        }
    });
    let largest = clamped.into_iter().fold(0., f32::max);
    let uniform = clamped
        .iter()
        .all(|corner| *corner == 0. || *corner == largest);
    let (extent, exponent) = if continuous && uniform {
        (
            BorderStyle::CONTINUOUS_EXTENT,
            BorderStyle::CONTINUOUS_EXPONENT,
        )
    } else {
        (1., 2.)
    };
    let [top_left, top_right, bottom_right, bottom_left] =
        clamped.map(|radius| (radius * extent).min(limit));
    let inset = |radius: f32, row: f32| {
        if row >= radius {
            0.
        } else {
            let distance = (radius - row) / radius;
            let reach = (1. - distance.powf(exponent)).max(0.).powf(1. / exponent);
            (radius - radius * reach).ceil()
        }
    };
    let bands = |first: f32, second: f32| {
        let depth = first.max(second);
        let mut bands: SmallVec<[(f32, f32, f32, f32); 16]> = SmallVec::new();
        for row in 0..depth.ceil() as u32 {
            let start = row as f32;
            let end = (start + 1.).min(depth);
            let insets = (inset(first, start), inset(second, start));
            match bands.last_mut() {
                Some(band) if (band.2, band.3) == insets => band.1 = end,
                _ => bands.push((start, end, insets.0, insets.1)),
            }
        }
        (depth, bands)
    };
    let mut push = |top: f32, bottom: f32, left_inset: f32, right_inset: f32| {
        if bottom > top && right - right_inset > left + left_inset {
            cutouts.push(Bounds::from_corners(
                point(ScaledPixels(left + left_inset), ScaledPixels(top)),
                point(ScaledPixels(right - right_inset), ScaledPixels(bottom)),
            ));
        }
    };
    let (top_depth, top_bands) = bands(top_left, top_right);
    let (bottom_depth, bottom_bands) = bands(bottom_left, bottom_right);
    for &(start, end, left_inset, right_inset) in &top_bands {
        push(top + start, top + end, left_inset, right_inset);
    }
    push(top + top_depth, bottom - bottom_depth, 0., 0.);
    for &(start, end, left_inset, right_inset) in bottom_bands.iter().rev() {
        push(bottom - end, bottom - start, left_inset, right_inset);
    }
    cutouts
}

/// The corners of a triangle in the unit space of a region, or `None` when
/// any corner is not finite or the triangle has no area. Corners outside the
/// region are pulled onto its edges, so the triangle never reaches beyond the
/// region's bounds.
pub fn unit_triangle(corners: [[f32; 2]; 3]) -> Option<[[f32; 2]; 3]> {
    if !corners.iter().flatten().all(|unit| unit.is_finite()) {
        return None;
    }
    let corners = corners.map(|corner| corner.map(|unit| unit.clamp(0., 1.)));
    let [[ax, ay], [bx, by], [cx, cy]] = corners;
    let area = (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
    (area.abs() > f32::EPSILON).then_some(corners)
}

const MAX_CUTOUT_ROWS: f32 = 16_384.;

/// Whether a point lies inside a triangle whose corners are given in the unit
/// space of `bounds`. A triangle with no area holds no point.
pub fn triangle_contains(
    bounds: Bounds<ScaledPixels>,
    corners: [[f32; 2]; 3],
    at: Point<ScaledPixels>,
) -> bool {
    let Some(corners) = unit_triangle(corners) else {
        return false;
    };
    let corners = corners.map(|[x, y]| {
        [
            bounds.origin.x.0 + x * bounds.size.width.0,
            bounds.origin.y.0 + y * bounds.size.height.0,
        ]
    });
    let side = |[ax, ay]: [f32; 2], [bx, by]: [f32; 2]| {
        (bx - ax) * (at.y.0 - ay) - (by - ay) * (at.x.0 - ax)
    };
    let sides = [
        side(corners[0], corners[1]),
        side(corners[1], corners[2]),
        side(corners[2], corners[0]),
    ];
    sides.iter().all(|side| *side >= 0.) || sides.iter().all(|side| *side <= 0.)
}

/// Rectangles, one band of device pixel rows each, that together cover the
/// part of a triangle inside `visible` from inside, so that erasing them
/// leaves what was painted beyond its edges.
pub(super) fn triangle_cutouts(
    bounds: Bounds<ScaledPixels>,
    corners: [[f32; 2]; 3],
    visible: Bounds<ScaledPixels>,
) -> SmallVec<[Bounds<ScaledPixels>; 32]> {
    let mut cutouts: SmallVec<[Bounds<ScaledPixels>; 32]> = SmallVec::new();
    let Some(corners) = unit_triangle(corners) else {
        return cutouts;
    };
    let visible = visible.intersect(&bounds);
    let finite = [
        visible.left().0,
        visible.right().0,
        visible.top().0,
        visible.bottom().0,
    ]
    .iter()
    .all(|edge| edge.is_finite());
    if bounds.is_empty() || visible.is_empty() || !finite {
        return cutouts;
    }
    let (left, top) = (bounds.left().0, bounds.top().0);
    let (width, height) = (bounds.size.width.0, bounds.size.height.0);
    let corners = corners.map(|[x, y]| [left + x * width, top + y * height]);
    let span_at = |y: f32| {
        (0..3)
            .filter_map(|index| {
                let [x0, y0] = corners[index];
                let [x1, y1] = corners[(index + 1) % 3];
                let crosses = y0 != y1 && y >= y0.min(y1) && y <= y0.max(y1);
                crosses.then(|| x0 + (x1 - x0) * (y - y0) / (y1 - y0))
            })
            .fold(None, |span: Option<(f32, f32)>, x| {
                Some(span.map_or((x, x), |(low, high)| (low.min(x), high.max(x))))
            })
    };
    let (first, last) = corners
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), [_, y]| {
            (low.min(*y), high.max(*y))
        });
    let (first, last) = (
        first.max(visible.top().0).ceil(),
        last.min(visible.bottom().0).floor(),
    );
    let rows = (last - first).clamp(0., MAX_CUTOUT_ROWS) as u32;
    for index in 0..rows {
        let row = first + index as f32;
        let (Some((top_low, top_high)), Some((bottom_low, bottom_high))) =
            (span_at(row), span_at(row + 1.))
        else {
            continue;
        };
        let (from, to) = (
            top_low.max(bottom_low).max(visible.left().0).ceil(),
            top_high.min(bottom_high).min(visible.right().0).floor(),
        );
        if to <= from {
            continue;
        }
        match cutouts.last_mut() {
            Some(band)
                if band.bottom().0 == row && band.left().0 == from && band.right().0 == to =>
            {
                band.size.height += ScaledPixels(1.);
            }
            _ => cutouts.push(Bounds::from_corners(
                point(ScaledPixels(from), ScaledPixels(row)),
                point(ScaledPixels(to), ScaledPixels(row + 1.)),
            )),
        }
    }
    cutouts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::size;

    fn bounds(x: f32, y: f32, width: f32, height: f32) -> Bounds<ScaledPixels> {
        Bounds {
            origin: point(ScaledPixels(x), ScaledPixels(y)),
            size: size(ScaledPixels(width), ScaledPixels(height)),
        }
    }

    fn region(id: u64, x: f32) -> VisualEffectRegion {
        VisualEffectRegion {
            id,
            order: 0,
            bounds: bounds(x, 0., 10., 10.),
            content_mask: bounds(-100., -100., 400., 400.),
            continuous: false,
            corner_radii: Corners::default(),
            material: VisualEffectMaterial::Sidebar,
            blending: VisualEffectBlending::BehindWindow,
            state: VisualEffectState::FollowsWindowActiveState,
            emphasized: false,
            appearance: BackdropAppearance::System,
            layers: None,
            alpha: 1.,
            triangle: None,
        }
    }

    fn corners(
        top_left: f32,
        top_right: f32,
        bottom_right: f32,
        bottom_left: f32,
    ) -> Corners<ScaledPixels> {
        Corners {
            top_left: ScaledPixels(top_left),
            top_right: ScaledPixels(top_right),
            bottom_right: ScaledPixels(bottom_right),
            bottom_left: ScaledPixels(bottom_left),
        }
    }

    #[test]
    fn visual_effects_are_clipped_dropped_when_unseen_and_replayed() {
        let mut scene = Scene::default();
        let mut hidden = region(1, 0.);
        hidden.content_mask = bounds(50., 50., 10., 10.);
        scene.insert_visual_effect(hidden);
        let mut clipped = region(2, 0.);
        clipped.content_mask = bounds(4., 0., 100., 100.);
        scene.insert_visual_effect(clipped);
        scene.finish();
        assert_eq!(scene.visual_effect_regions.len(), 1);
        let shown = &scene.visual_effect_regions[0];
        assert_eq!(shown.id, 2);
        assert!(shown.is_clipped());
        assert_eq!(shown.visible_bounds(), bounds(4., 0., 6., 10.));
        assert_eq!(scene.attached_native_views().count(), 0);
        assert!(!scene.native_views.is_empty());

        let mut replayed = Scene::default();
        replayed.replay(0..scene.len(), &scene);
        replayed.finish();
        assert_eq!(replayed.visual_effect_regions, scene.visual_effect_regions);
        assert_eq!(replayed.native_views.len(), scene.native_views.len());
    }

    #[test]
    fn cutouts_carry_the_alpha_of_their_region() {
        let mut scene = Scene::default();
        let mut effect = region(1, 0.);
        effect.alpha = 0.3;
        effect.corner_radii = corners(4., 4., 4., 4.);
        scene.insert_visual_effect(effect);
        scene.insert_liquid_glass(crate::LiquidGlassRegion {
            id: 2,
            order: 0,
            bounds: bounds(40., 0., 20., 20.),
            content_mask: bounds(-100., -100., 400., 400.),
            corner_radius: ScaledPixels(6.),
            tint: None,
            style: crate::LiquidGlassStyle::Regular,
            group_id: None,
            alpha: 0.4,
            triangle: None,
        });
        scene.finish();
        let opacities = |region: Bounds<ScaledPixels>| {
            scene
                .native_views
                .iter()
                .filter(|cutout| cutout.bounds.intersects(&region))
                .map(|cutout| cutout.opacity)
                .collect::<Vec<_>>()
        };
        let effect_cutouts = opacities(scene.visual_effect_regions[0].bounds);
        let glass_cutouts = opacities(scene.liquid_glass_regions[0].bounds);
        assert!(!effect_cutouts.is_empty() && !glass_cutouts.is_empty());
        assert!(effect_cutouts.iter().all(|opacity| *opacity == 0.3));
        assert!(glass_cutouts.iter().all(|opacity| *opacity == 0.4));
    }

    #[test]
    fn visual_effects_stack_with_glass_and_native_views_in_paint_order() {
        let mut scene = Scene::default();
        scene.insert_visual_effect(region(1, 0.));
        scene.insert_liquid_glass(crate::LiquidGlassRegion {
            id: 2,
            order: 0,
            bounds: bounds(0., 0., 10., 10.),
            content_mask: bounds(-100., -100., 400., 400.),
            corner_radius: ScaledPixels(0.),
            tint: None,
            style: crate::LiquidGlassStyle::Regular,
            group_id: None,
            alpha: 1.,
            triangle: None,
        });
        scene.push_layer(Bounds::default());
        scene.insert_visual_effect(region(3, 0.));
        scene.pop_layer();
        scene.finish();
        let effects = &scene.visual_effect_regions;
        let glass = scene.liquid_glass_regions[0];
        assert_eq!(effects.len(), 2);
        assert!(effects[0].order < glass.order);
        assert!(effects[1].order > glass.order);
        assert_eq!(effects[1].id, 3);
    }

    #[test]
    fn rounded_cutouts_cover_each_corner_from_inside() {
        let frame = bounds(10., 20., 120., 80.);
        let radii = corners(24., 0., 8., 40.);
        let cutouts = rounded_cutouts(frame, radii, false);
        let inside = |x: f32, y: f32| {
            let (left, top, right, bottom) = (10., 20., 130., 100.);
            let corner = |radius: f32, cx: f32, cy: f32, in_x: bool, in_y: bool| {
                !(in_x && in_y) || (x - cx).powi(2) + (y - cy).powi(2) <= radius * radius + 1e-3
            };
            corner(24., left + 24., top + 24., x < left + 24., y < top + 24.)
                && corner(8., right - 8., bottom - 8., x > right - 8., y > bottom - 8.)
                && corner(
                    40.,
                    left + 40.,
                    bottom - 40.,
                    x < left + 40.,
                    y > bottom - 40.,
                )
        };
        let mut area = 0.;
        for cutout in &cutouts {
            for (x, y) in [
                (cutout.left().0, cutout.top().0),
                (cutout.right().0, cutout.top().0),
                (cutout.left().0, cutout.bottom().0),
                (cutout.right().0, cutout.bottom().0),
            ] {
                assert!(inside(x, y), "{cutout:?} leaves the rounded shape");
            }
            area += cutout.size.width.0 * cutout.size.height.0;
        }
        for (index, cutout) in cutouts.iter().enumerate() {
            for other in &cutouts[index + 1..] {
                assert!(cutout.intersect(other).is_empty());
            }
        }
        let corner_area = |radius: f32| (1. - std::f32::consts::PI / 4.) * radius * radius;
        let shape = 120. * 80. - corner_area(24.) - corner_area(8.) - corner_area(40.);
        assert!(area > shape * 0.97, "{area} of {shape}");
        assert!(area <= shape + 1e-3);

        assert_eq!(
            rounded_cutouts(frame, Corners::default(), false).as_slice(),
            [frame]
        );
        assert_eq!(
            rounded_cutouts(frame, corners(f32::NAN, 0.5, 0., 0.), false).as_slice(),
            [frame]
        );
        assert!(rounded_cutouts(bounds(0., 0., 0., 10.), radii, false).is_empty());
    }

    #[test]
    fn unequal_continuous_corners_cut_like_the_circular_mask_they_get() {
        let frame = bounds(0., 0., 200., 120.);
        let radii = corners(20., 8., 20., 0.);
        assert_eq!(
            rounded_cutouts(frame, radii, true),
            rounded_cutouts(frame, radii, false)
        );
    }

    #[test]
    fn continuous_cutouts_stay_inside_the_continuous_curve() {
        let frame = bounds(0., 0., 200., 120.);
        let radius = 20.;
        let reach = radius * BorderStyle::CONTINUOUS_EXTENT;
        let exponent = BorderStyle::CONTINUOUS_EXPONENT;
        let cutouts = rounded_cutouts(frame, corners(radius, radius, radius, radius), true);
        for cutout in &cutouts {
            for (x, y) in [
                (cutout.left().0, cutout.top().0),
                (200. - cutout.right().0, 120. - cutout.bottom().0),
            ] {
                let past = |edge: f32| ((reach - edge) / reach).max(0.).powf(exponent);
                assert!(
                    past(x) + past(y) <= 1. + 1e-3,
                    "{cutout:?} leaves the curve"
                );
            }
        }
        let area: f32 = cutouts
            .iter()
            .map(|cutout| cutout.size.width.0 * cutout.size.height.0)
            .sum();
        assert!(area > 200. * 120. * 0.97);
    }

    #[test]
    fn a_triangular_region_erases_only_inside_its_triangle() {
        let mut scene = Scene::default();
        let mut caret = region(1, 0.);
        caret.bounds = bounds(10., 20., 40., 18.);
        caret.corner_radii = corners(8., 8., 8., 8.);
        caret.triangle = Some([[0., 1.], [0.5, 0.], [1., 1.]]);
        scene.insert_visual_effect(caret);
        scene.finish();
        let cutouts = scene
            .native_views
            .iter()
            .map(|view| view.bounds)
            .collect::<Vec<_>>();
        let inside = |x: f32, y: f32| {
            let half = (y - 20.) / 18. * 20.;
            y >= 20. && y <= 38. && (x - 30.).abs() <= half + 0.001
        };
        assert!(!cutouts.is_empty());
        let mut area = 0.;
        for cutout in &cutouts {
            for (x, y) in [
                (cutout.left().0, cutout.top().0),
                (cutout.right().0, cutout.top().0),
                (cutout.left().0, cutout.bottom().0),
                (cutout.right().0, cutout.bottom().0),
            ] {
                assert!(inside(x, y), "{cutout:?} leaves the triangle");
            }
            area += cutout.size.width.0 * cutout.size.height.0;
        }
        assert!(
            area >= 40. * 18. / 2. - 40.,
            "the cutouts cover the triangle but for its stepped edges: {area}"
        );
    }

    #[test]
    fn a_triangle_with_corners_beyond_its_region_stays_inside_the_region() {
        let caret = bounds(10., 20., 40., 18.);
        let cutouts = triangle_cutouts(caret, [[-1., 1.], [0.5, 0.], [2., 1.]], caret);
        assert!(!cutouts.is_empty());
        for cutout in &cutouts {
            assert!(
                cutout.left().0 >= 10. && cutout.right().0 <= 50.,
                "{cutout:?} leaves the region"
            );
            assert!(cutout.top().0 >= 20. && cutout.bottom().0 <= 38.);
        }
        assert_eq!(
            unit_triangle([[-1., 1.], [0.5, 0.], [2., 1.]]),
            Some([[0., 1.], [0.5, 0.], [1., 1.]])
        );
        assert_eq!(unit_triangle([[f32::NAN, 1.], [0.5, 0.], [1., 1.]]), None);
        assert_eq!(
            unit_triangle([[2., 2.], [3., 2.], [2., 3.]]),
            None,
            "corners clamped onto one point leave no triangle"
        );
        assert_eq!(unit_triangle([[0., 0.], [0.5, 0.5], [1., 1.]]), None);
    }

    #[test]
    fn a_huge_region_seen_whole_stops_at_the_row_cap() {
        let huge = bounds(0., 0., 100_000., 100_000.);
        let cutouts = triangle_cutouts(huge, [[0., 1.], [0.5, 0.], [1., 1.]], huge);
        let last = cutouts.last().expect("cutouts");
        assert!(
            last.bottom().0 <= MAX_CUTOUT_ROWS,
            "rows stop at the cap: {last:?}"
        );
    }

    #[test]
    fn a_huge_triangle_is_cut_only_where_it_is_seen() {
        let huge = bounds(0., -1e30, 40., 2e30);
        let seen = bounds(0., 0., 40., 18.);
        let cutouts = triangle_cutouts(huge, [[0., 1.], [0.5, 0.], [1., 1.]], seen);
        assert!(cutouts.len() <= 18);
        for cutout in &cutouts {
            assert!(cutout.top().0 >= 0. && cutout.bottom().0 <= 18.);
        }
    }

    #[test]
    fn a_point_is_inside_a_triangle_only_between_its_edges() {
        let caret = bounds(0., 0., 40., 20.);
        let up = [[0., 1.], [0.5, 0.], [1., 1.]];
        assert!(triangle_contains(
            caret,
            up,
            point(ScaledPixels(20.), ScaledPixels(15.))
        ));
        assert!(!triangle_contains(
            caret,
            up,
            point(ScaledPixels(2.), ScaledPixels(2.))
        ));
        assert!(!triangle_contains(
            caret,
            up,
            point(ScaledPixels(38.), ScaledPixels(2.))
        ));
        let centre = point(ScaledPixels(20.), ScaledPixels(10.));
        assert!(
            !triangle_contains(caret, [[1., 1.]; 3], centre),
            "a triangle squeezed to a point holds nothing"
        );
        assert!(
            !triangle_contains(caret, [[0., 0.], [0.5, 0.5], [1., 1.]], centre),
            "a triangle flattened to a line holds nothing"
        );
    }
}
