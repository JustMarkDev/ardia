use crate::{
    BorderStyle, Bounds, BoxShadow, Corners, Edges, Hsla, LiquidGlassRegion, LiquidGlassStyle,
    NativeGlassSurface, Path, PathBuilder, Pixels, Primitive, Rgba, ScaledPixels, Size, Window,
    WindowAppearance, WindowBackgroundAppearance, fill, hsla, linear_color_stop, linear_gradient,
    point, px, quad, transparent_black,
};

const IMPLICIT_ID: u64 = 1 << 63;

#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaintLiquidGlass {
    pub id: Option<u64>,
    pub bounds: Bounds<Pixels>,
    pub corner_radius: Pixels,
    pub tint: Option<Rgba>,
    pub style: LiquidGlassStyle,
    pub group_id: Option<u64>,
    /// The native glass view's alpha, from 0 to 1. Non-finite values mean 1.
    pub alpha: f32,
    /// The corners of a triangle, in the unit space of the bounds, outside
    /// which the glass is hidden. The corner radius is ignored when it is set.
    pub triangle: Option<[[f32; 2]; 3]>,
}

#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaintGlassSurface {
    pub id: Option<u64>,
    pub bounds: Bounds<Pixels>,
    pub corner_radius: Pixels,
    pub tint: Option<Rgba>,
    pub style: LiquidGlassStyle,
    pub alpha: Option<f32>,
}

#[allow(missing_docs)]
impl Window {
    pub fn liquid_glass_available(&self) -> bool {
        self.platform_window.liquid_glass_available()
    }

    pub fn composites_liquid_glass(&self) -> bool {
        self.platform_window.composites_liquid_glass()
            && self.platform_window.background_appearance() != WindowBackgroundAppearance::Opaque
    }

    pub fn paint_liquid_glass(&mut self, glass: PaintLiquidGlass) {
        self.invalidator.debug_assert_paint();
        let opacity = self.element_opacity();
        let alpha = native_glass_alpha(glass.alpha);
        if opacity.is_nan() || opacity <= 0. || alpha <= 0. || glass.bounds.is_empty() {
            return;
        }
        let triangle = glass.triangle.and_then(crate::unit_triangle);
        if glass.triangle.is_some() && triangle.is_none() {
            return;
        }
        let corner_radius = if triangle.is_some() {
            Pixels::ZERO
        } else {
            glass
                .corner_radius
                .max(Pixels::ZERO)
                .min(glass.bounds.size.width.min(glass.bounds.size.height) / 2.)
        };
        let frost = Frost {
            bounds: glass.bounds,
            corners: Corners::all(corner_radius),
            tint: glass.tint,
            style: glass.style,
            triangle,
        };
        if !self.composites_liquid_glass() {
            self.with_element_opacity(Some(alpha), |window| window.paint_frosted_glass(&frost));
            return;
        }
        let id = match glass.id {
            Some(id) => id & !IMPLICIT_ID,
            None => {
                let index = self.next_frame.scene.liquid_glass_paints() as u64 + 1;
                let scope = self.element_id_stack.hash().as_u64();
                IMPLICIT_ID | (scope ^ index.wrapping_mul(0x9e37_79b9_7f4a_7c15))
            }
        };
        let (bounds, content_mask, length_scale) = self.native_region_frame(glass.bounds);
        let region = LiquidGlassRegion {
            id,
            order: 0,
            bounds,
            content_mask,
            corner_radius: corner_radius.scale(self.scale_factor() * length_scale),
            tint: glass.tint,
            style: glass.style,
            group_id: if triangle.is_some() {
                None
            } else {
                glass.group_id
            },
            alpha: alpha * opacity.min(1.),
            triangle,
        };
        let rotates = self
            .next_frame
            .scene
            .paint_transform()
            .is_some_and(|transform| transform.map_axis_aligned(bounds).is_none());
        if alpha < 1. {
            let fallback = self.capture_frost(&frost, alpha, false);
            let group_frost = if rotates {
                self.capture_frost(&frost, alpha, true)
            } else {
                fallback.clone()
            };
            self.next_frame
                .scene
                .insert_liquid_glass_with_frosts(region, fallback, group_frost);
        } else {
            let group_frost = self.capture_frost(&frost, alpha, rotates);
            self.next_frame
                .scene
                .insert_liquid_glass_with_group_frost(region, group_frost);
        }
    }

    pub fn paint_glass_surface<R>(
        &mut self,
        surface: PaintGlassSurface,
        paint: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.invalidator.debug_assert_paint();
        let alpha = surface.alpha.map_or(1., native_glass_alpha);
        let corner_radius = surface
            .corner_radius
            .max(Pixels::ZERO)
            .min(surface.bounds.size.width.min(surface.bounds.size.height) / 2.);
        let (bounds, content_mask, length_scale) = self.native_region_frame(surface.bounds);
        let rotates = self
            .next_frame
            .scene
            .paint_transform()
            .is_some_and(|transform| transform.map_axis_aligned(bounds).is_none());
        let above = self.composites_liquid_glass()
            && self.platform_window.composites_opacity_groups()
            && self.element_opacity() >= 1.
            && alpha > 0.
            && !rotates
            && !bounds.intersect(&content_mask).is_empty()
            && !self.next_frame.scene.is_capturing()
            && self.next_frame.scene.allows_glass_surface();
        if !above {
            return self.with_opacity(surface.alpha, true, |window| {
                window.paint_liquid_glass(PaintLiquidGlass {
                    id: surface.id,
                    bounds: surface.bounds,
                    corner_radius,
                    tint: surface.tint,
                    style: surface.style,
                    group_id: None,
                    alpha: 1.,
                    triangle: None,
                });
                paint(window)
            });
        }
        let id = match surface.id {
            Some(id) => id & !IMPLICIT_ID,
            None => {
                let scope = self.element_id_stack.hash().as_u64();
                let index = self.next_frame.scene.glass_surface_count() as u64;
                IMPLICIT_ID | (scope ^ index.wrapping_mul(0x9e37_79b9_7f4a_7c15))
            }
        };
        self.next_frame.scene.push_glass_surface(
            NativeGlassSurface {
                id,
                bounds,
                content_mask,
                corner_radius: corner_radius.scale(self.scale_factor() * length_scale),
                style: surface.style,
                tint: surface.tint,
            },
            alpha,
        );
        let result = paint(self);
        self.next_frame.scene.pop_group();
        result
    }

    pub(crate) fn with_opacity_or_glass_surface<R>(
        &mut self,
        id: Option<u64>,
        style: &crate::Style,
        bounds: Bounds<Pixels>,
        paint: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let Some(glass) = style.glass_surface else {
            return self.with_opacity(style.opacity, style.opacity_group, paint);
        };
        let corners = style
            .corner_radii
            .to_pixels(self.current_rem_size())
            .clamp_radii_for_quad_size(bounds.size);
        let corner_radius = corners
            .top_left
            .max(corners.top_right)
            .max(corners.bottom_right)
            .max(corners.bottom_left);
        self.paint_glass_surface(
            PaintGlassSurface {
                id,
                bounds,
                corner_radius,
                tint: glass.tint.map(Rgba::from),
                style: glass.style,
                alpha: style.opacity,
            },
            paint,
        )
    }

    fn capture_frost(&mut self, frost: &Frost, alpha: f32, unrotated: bool) -> Vec<Primitive> {
        self.capture_fallback(|window| {
            let rotation = unrotated.then(|| window.next_frame.scene.set_paint_transform(None));
            window.with_element_opacity(Some(alpha), |window| window.paint_frosted_glass(frost));
            if let Some(rotation) = rotation {
                window.next_frame.scene.set_paint_transform(rotation);
            }
        })
    }

    pub(super) fn capture_fallback(&mut self, paint: impl FnOnce(&mut Self)) -> Vec<Primitive> {
        self.next_frame.scene.start_capture();
        paint(self);
        self.next_frame.scene.finish_capture()
    }

    pub(super) fn native_region_frame(
        &self,
        bounds: Bounds<Pixels>,
    ) -> (Bounds<ScaledPixels>, Bounds<ScaledPixels>, f32) {
        let bounds = self.snap_bounds(bounds);
        let content_mask = self.snapped_content_mask().bounds;
        let Some(transform) = self.next_frame.scene.paint_transform() else {
            return (bounds, content_mask, 1.);
        };
        match (
            transform.map_axis_aligned(bounds),
            transform.map_axis_aligned(content_mask),
        ) {
            (Some((mapped, length_scale)), Some((mapped_mask, _))) => (
                round_to_device_pixels(mapped),
                cover_device_pixels(mapped_mask).intersect(&transform.clip()),
                length_scale,
            ),
            _ => (bounds, content_mask, 1.),
        }
    }

    pub(super) fn paint_frosted_glass(&mut self, glass: &Frost) {
        let dark = matches!(
            self.appearance,
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let look = FrostedLook::new(dark, glass.style);
        let bounds = glass.bounds;
        let corners = glass.corners;
        if let Some(triangle) = glass.triangle {
            let at = |[x, y]: [f32; 2]| {
                point(
                    bounds.origin.x + bounds.size.width * x,
                    bounds.origin.y + bounds.size.height * y,
                )
            };
            let shape = || {
                let mut shape = PathBuilder::fill();
                shape.move_to(at(triangle[0]));
                shape.line_to(at(triangle[1]));
                shape.line_to(at(triangle[2]));
                shape.close();
                shape.build()
            };
            if let Ok(path) = shape() {
                self.paint_path(
                    path,
                    linear_gradient(
                        180.,
                        linear_color_stop(look.top, 0.),
                        linear_color_stop(look.bottom, 1.),
                    ),
                );
            }
            if let Some(tint) = glass.tint
                && let Ok(path) = shape()
            {
                self.paint_path(path, Hsla::from(tint));
            }
            return;
        }
        self.paint_quad(quad(
            bounds,
            corners,
            linear_gradient(
                180.,
                linear_color_stop(look.top, 0.),
                linear_color_stop(look.bottom, 1.),
            ),
            Edges::default(),
            transparent_black(),
            BorderStyle::Solid,
        ));
        if let Some(tint) = glass.tint {
            self.paint_quad(fill(bounds, Hsla::from(tint)).corner_radii(corners));
        }
        self.paint_inset_shadows(
            bounds,
            corners,
            &[BoxShadow {
                color: look.glow,
                offset: point(px(0.), px(1.)),
                blur_radius: px(1.),
                spread_radius: px(0.),
                inset: true,
            }],
        );
        if let Ok(rim) = rim_path(bounds, corners) {
            self.paint_path(
                rim,
                linear_gradient(
                    135.,
                    linear_color_stop(look.rim_start, 0.),
                    linear_color_stop(look.rim_end, 1.),
                ),
            );
        }
    }
}

fn round_to_device_pixels(bounds: Bounds<ScaledPixels>) -> Bounds<ScaledPixels> {
    let left = bounds.left().0.round();
    let top = bounds.top().0.round();
    Bounds::from_corners(
        point(ScaledPixels(left), ScaledPixels(top)),
        point(
            ScaledPixels(bounds.right().0.round().max(left)),
            ScaledPixels(bounds.bottom().0.round().max(top)),
        ),
    )
}

fn cover_device_pixels(bounds: Bounds<ScaledPixels>) -> Bounds<ScaledPixels> {
    if bounds.is_empty() {
        return Bounds {
            origin: bounds.origin,
            size: Size::default(),
        };
    }
    let left = bounds.left().0.floor();
    let top = bounds.top().0.floor();
    Bounds::from_corners(
        point(ScaledPixels(left), ScaledPixels(top)),
        point(
            ScaledPixels(bounds.right().0.ceil().max(left)),
            ScaledPixels(bounds.bottom().0.ceil().max(top)),
        ),
    )
}

fn native_glass_alpha(alpha: f32) -> f32 {
    if alpha.is_finite() {
        alpha.clamp(0., 1.)
    } else {
        1.
    }
}

pub(super) struct Frost {
    pub(super) bounds: Bounds<Pixels>,
    pub(super) corners: Corners<Pixels>,
    pub(super) tint: Option<Rgba>,
    pub(super) style: LiquidGlassStyle,
    pub(super) triangle: Option<[[f32; 2]; 3]>,
}

struct FrostedLook {
    top: Hsla,
    bottom: Hsla,
    rim_start: Hsla,
    rim_end: Hsla,
    glow: Hsla,
}

impl FrostedLook {
    fn new(dark: bool, style: LiquidGlassStyle) -> Self {
        let white = |alpha| hsla(0., 0., 1., alpha);
        let frost = match style {
            LiquidGlassStyle::Regular | LiquidGlassStyle::InteractiveRegular => 1.,
            LiquidGlassStyle::Clear | LiquidGlassStyle::InteractiveClear => 0.5,
        };
        if dark {
            Self {
                top: white(0.16 * frost),
                bottom: white(0.07 * frost),
                rim_start: white(0.46),
                rim_end: white(0.06),
                glow: white(0.14 * frost),
            }
        } else {
            Self {
                top: white(0.68 * frost),
                bottom: white(0.46 * frost),
                rim_start: white(0.95),
                rim_end: hsla(0., 0., 0., 0.1),
                glow: white(0.6 * frost),
            }
        }
    }
}

fn rim_path(bounds: Bounds<Pixels>, corners: Corners<Pixels>) -> anyhow::Result<Path> {
    let inset = px(0.5);
    let (left, top) = (bounds.left() + inset, bounds.top() + inset);
    let (right, bottom) = (bounds.right() - inset, bounds.bottom() - inset);
    let inner = |radius: Pixels| (radius - inset).max(Pixels::ZERO);
    let (top_left, top_right) = (inner(corners.top_left), inner(corners.top_right));
    let (bottom_right, bottom_left) = (inner(corners.bottom_right), inner(corners.bottom_left));
    let radii = |radius: Pixels| point(radius, radius);
    let mut builder = PathBuilder::stroke(px(1.));
    builder.move_to(point(left + top_left, top));
    builder.line_to(point(right - top_right, top));
    builder.arc_to(
        radii(top_right),
        px(0.),
        false,
        true,
        point(right, top + top_right),
    );
    builder.line_to(point(right, bottom - bottom_right));
    builder.arc_to(
        radii(bottom_right),
        px(0.),
        false,
        true,
        point(right - bottom_right, bottom),
    );
    builder.line_to(point(left + bottom_left, bottom));
    builder.arc_to(
        radii(bottom_left),
        px(0.),
        false,
        true,
        point(left, bottom - bottom_left),
    );
    builder.line_to(point(left, top + top_left));
    builder.arc_to(
        radii(top_left),
        px(0.),
        false,
        true,
        point(left + top_left, top),
    );
    builder.close();
    builder.build()
}
