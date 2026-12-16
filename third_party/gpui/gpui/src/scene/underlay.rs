use super::group::GroupNative;
use super::{
    DrawOrder, LiquidGlassRegion, PaintOperation, PaintedPath, Primitive, Quad, Scene, Shadow,
    SpriteAnimationId, VisualEffectRegion,
};
use crate::{BackgroundTag, Bounds, Corners, Point, Rgba, ScaledPixels, point};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Layer {
    Paint { covers: bool },
    Native { alpha: f32, covers: bool },
}

impl Scene {
    #[allow(missing_docs)]
    pub fn native_underlay(
        &self,
        below: Option<DrawOrder>,
        visible: Bounds<ScaledPixels>,
    ) -> Option<f32> {
        if visible.is_empty() || self.natives_beneath(below, visible).is_empty() {
            return Some(0.);
        }
        fold_underlay(
            Some(0.),
            self.underlay_steps(below, visible)
                .into_iter()
                .map(|(_, layer)| layer),
        )
    }

    #[allow(missing_docs)]
    pub fn native_underlay_over(
        &self,
        window_base: f32,
        below: Option<DrawOrder>,
        visible: Bounds<ScaledPixels>,
    ) -> Option<f32> {
        if visible.is_empty() {
            return Some(0.);
        }
        let window_base = if window_base.is_finite() {
            window_base.clamp(0., 1.)
        } else {
            0.
        };
        if window_base <= 0. {
            return self.native_underlay(below, visible);
        }
        fold_underlay(
            Some(window_base),
            self.underlay_steps(below, visible)
                .into_iter()
                .map(|(_, layer)| layer),
        )
    }

    /// The solid colour of the paint beneath a region drawn at `below`, and
    /// the bounds of the opaque quad it starts from, when an opaque quad
    /// covers the whole region and no native view is shown above that quad.
    /// Solid fills over the quad that cover the region are blended in. A quad
    /// painted as pieces, each clipped to part of it, counts once.
    pub fn paint_beneath(
        &self,
        below: DrawOrder,
        visible: Bounds<ScaledPixels>,
    ) -> Option<(Rgba, Bounds<ScaledPixels>)> {
        if visible.is_empty() {
            return None;
        }
        let mut fills = smallvec::SmallVec::<[Fill; 2]>::new();
        for quad in self.quads_beneath(Some(below)).iter().filter(|quad| {
            quad.order <= below
                && !is_invisible(quad)
                && clipped(quad.bounds, quad.content_mask.bounds).intersects(&visible)
        }) {
            match fills.iter_mut().find(|fill| {
                fill.order == quad.order
                    && fill.quad.bounds == quad.bounds
                    && fill.quad.background == quad.background
            }) {
                Some(fill) => {
                    fill.masks.push(quad.content_mask.bounds);
                    fill.radii = widest(fill.radii, quad.corner_radii);
                }
                None => fills.push(Fill {
                    order: quad.order,
                    quad,
                    radii: quad.corner_radii,
                    masks: smallvec::smallvec![quad.content_mask.bounds],
                }),
            }
        }
        fills.retain(|fill| {
            rounded_contains(fill.quad.bounds, fill.radii, visible)
                && covered_by(visible, &fill.masks)
        });
        fills.sort_by_key(|fill| fill.order);
        let base = fills.iter().rposition(|fill| {
            fill.quad.background.tag == BackgroundTag::Solid && fill.quad.background.solid.a >= 1.
        })?;
        let Fill {
            order: start_order,
            quad: start,
            masks,
            ..
        } = &fills[base];
        let shown_over = self
            .natives_beneath(Some(below), visible)
            .iter()
            .any(|(order, _)| order >= start_order);
        if shown_over {
            return None;
        }
        let mut color = Rgba::from(start.background.as_solid()?);
        for fill in &fills[base + 1..] {
            color = color.blend(Rgba::from(fill.quad.background.as_solid()?));
        }
        color.a = 1.;
        let shown = masks
            .iter()
            .fold(None::<Bounds<ScaledPixels>>, |union, mask| {
                Some(union.map_or(*mask, |union| union.union(mask)))
            })
            .map_or(start.bounds, |union| clipped(start.bounds, union));
        Some((color, shown))
    }

    #[cold]
    #[inline(never)]
    pub(super) fn uniform_paint_beneath(
        &self,
        below: DrawOrder,
        glass: &LiquidGlassRegion,
    ) -> Option<(Rgba, Bounds<ScaledPixels>)> {
        let visible = glass.visible_bounds();
        if visible.is_empty() {
            return None;
        }
        let mut quads = self
            .quads
            .iter()
            .enumerate()
            .filter(|(_, quad)| {
                quad.order <= below
                    && !is_invisible(quad)
                    && clipped(quad.bounds, quad.content_mask.bounds).intersects(&visible)
            })
            .collect::<Vec<_>>();
        quads.sort_by_key(|(index, quad)| (quad.order, *index));
        let base_at = quads.iter().rposition(|(_, quad)| {
            quad.background.tag == BackgroundTag::Solid
                && quad.background.solid.a >= 1.
                && fills_uniformly(quad, visible)
                && border_clear_of(quad, visible)
        })?;
        let base_quad = quads[base_at].1;
        let base = base_quad.order;
        let mut color = Rgba::from(base_quad.background.as_solid()?);
        for (_, quad) in &quads[base_at + 1..] {
            if !(fills_uniformly(quad, visible) && border_clear_of(quad, visible)) {
                return None;
            }
            color = color.blend(Rgba::from(quad.background.as_solid()?));
        }
        color.a = 1.;
        let within = |order: DrawOrder, bounds: Bounds<ScaledPixels>| {
            order <= below && bounds.intersects(&visible)
        };
        let reaches =
            |order: DrawOrder, bounds: Bounds<ScaledPixels>| order >= base && within(order, bounds);
        let mut owners = None;
        let shadows = self.shadows.iter().any(|shadow| {
            !shadow.color.is_transparent()
                && shadow.order > base
                && within(
                    shadow.order,
                    clipped(shadow.bounds, shadow.content_mask.bounds),
                )
                && !knockout_holds(shadow, glass)
                && !shadow.knocked_out_box().is_some_and(|knockout| {
                    let owners = owners.get_or_insert_with(|| self.shadow_owners());
                    owners.get(&shadow_key(shadow)).is_some_and(|owner| {
                        owner.is_some_and(|glass| drops_from_its_own_glass(shadow, knockout, glass))
                    })
                })
        });
        let natives = self
            .natives_beneath(Some(below), visible)
            .iter()
            .any(|(order, _)| *order >= base)
            || self.native_views.iter().any(|view| {
                view.order >= base
                    && view.order < below
                    && clipped(view.bounds, view.content_mask.bounds).intersects(&visible)
            })
            || self.native_holes.iter().any(|(order, hole)| {
                *order >= base && *order <= below && hole.intersects(&visible)
            });
        let paths = self.paths.iter().any(|path| {
            !path.paint.color.is_transparent()
                && reaches(
                    path.order,
                    clipped(path.bounds, path.paint.content_mask.bounds),
                )
        });
        let underlines = self.underlines.iter().any(|underline| {
            !underline.color.is_transparent()
                && reaches(
                    underline.order,
                    clipped(underline.bounds, underline.content_mask.bounds),
                )
        });
        let monochrome = self.monochrome_sprites.iter().any(|sprite| {
            let drawn = if sprite.animation == SpriteAnimationId::NONE {
                sprite.transformation.transform_bounds(sprite.bounds)
            } else {
                sprite.content_mask.bounds
            };
            !sprite.color.is_transparent()
                && reaches(sprite.order, clipped(drawn, sprite.content_mask.bounds))
        });
        let subpixel = self.subpixel_sprites.iter().any(|sprite| {
            !sprite.color.is_transparent()
                && reaches(
                    sprite.order,
                    clipped(
                        sprite.transformation.transform_bounds(sprite.bounds),
                        sprite.content_mask.bounds,
                    ),
                )
        });
        let polychrome = self.polychrome_sprites.iter().any(|sprite| {
            sprite.opacity > 0.
                && reaches(
                    sprite.order,
                    clipped(sprite.bounds, sprite.content_mask.bounds),
                )
        });
        let surfaces = self.surfaces.iter().any(|surface| {
            reaches(
                surface.order,
                clipped(surface.bounds, surface.content_mask.bounds),
            )
        });
        let groups = self.groups.iter().any(|group| {
            group.alpha > 0.
                && reaches(group.order, group.bounds)
                && group.content.borrow().paints_within(visible)
        });
        (!(shadows
            || natives
            || paths
            || underlines
            || monochrome
            || subpixel
            || polychrome
            || surfaces
            || groups))
            .then_some((
                color,
                clipped(base_quad.bounds, base_quad.content_mask.bounds),
            ))
    }

    fn quads_beneath(&self, below: Option<DrawOrder>) -> &[Quad] {
        if let Some(order) = below
            && self.quads.len() > 16
            && self.quads.last().is_some_and(|quad| quad.order > order)
            && self.quads.is_sorted_by_key(|quad| quad.order)
        {
            return &self.quads[..self.quads.partition_point(|quad| quad.order <= order)];
        }
        &self.quads
    }

    #[cold]
    #[inline(never)]
    pub(super) fn underlay_steps(
        &self,
        below: Option<DrawOrder>,
        visible: Bounds<ScaledPixels>,
    ) -> Vec<(DrawOrder, Layer)> {
        let mut layers = self.natives_beneath(below, visible);
        let paints_beneath = |order: DrawOrder| below.is_none_or(|below| order <= below);
        let mut paint = |order: DrawOrder, bounds: Bounds<ScaledPixels>, covers: bool| {
            if paints_beneath(order) && bounds.intersects(&visible) {
                layers.push((order, Layer::Paint { covers }));
            }
        };
        for quad in self.quads_beneath(below) {
            if paints_beneath(quad.order) && !is_invisible(quad) {
                paint(
                    quad.order,
                    clipped(quad.bounds, quad.content_mask.bounds),
                    covers(quad, visible),
                );
            }
        }
        for shadow in self
            .shadows
            .iter()
            .filter(|shadow| !paints_only_a_tail(shadow))
        {
            paint(
                shadow.order,
                clipped(shadow.bounds, shadow.content_mask.bounds),
                false,
            );
        }
        for path in &self.paths {
            paint(
                path.order,
                clipped(path.bounds, path.paint.content_mask.bounds),
                false,
            );
        }
        for underline in &self.underlines {
            paint(
                underline.order,
                clipped(underline.bounds, underline.content_mask.bounds),
                false,
            );
        }
        for sprite in &self.monochrome_sprites {
            let bounds = sprite.transformation.transform_bounds(sprite.bounds);
            paint(
                sprite.order,
                clipped(bounds, sprite.content_mask.bounds),
                false,
            );
        }
        for sprite in &self.subpixel_sprites {
            let bounds = sprite.transformation.transform_bounds(sprite.bounds);
            paint(
                sprite.order,
                clipped(bounds, sprite.content_mask.bounds),
                false,
            );
        }
        for sprite in &self.polychrome_sprites {
            paint(
                sprite.order,
                clipped(sprite.bounds, sprite.content_mask.bounds),
                false,
            );
        }
        for surface in &self.surfaces {
            paint(
                surface.order,
                clipped(surface.bounds, surface.content_mask.bounds),
                false,
            );
        }
        for group in self.groups.iter().filter(|group| group.alpha > 0.) {
            if group.content.borrow().paints_within(visible) {
                paint(group.order, group.bounds, false);
            }
        }
        layers.sort_by_key(|(order, layer)| (*order, matches!(layer, Layer::Native { .. })));
        layers
    }

    #[cold]
    #[inline(never)]
    pub(super) fn queued_underlay_steps(&self, visible: Bounds<ScaledPixels>) -> Vec<Layer> {
        let mut steps = Vec::new();
        let beneath_open = self.layer_stack.last().map_or(0, |open| open + 1);
        let ranges = self
            .pending_layers
            .iter()
            .take(beneath_open)
            .flat_map(|layer| layer.primitives.iter().cloned().flatten());
        for index in ranges {
            match &self.paint_operations[index] {
                PaintOperation::Primitive(Primitive::Quad(quad)) => {
                    if !is_invisible(quad)
                        && clipped(quad.bounds, quad.content_mask.bounds).intersects(&visible)
                    {
                        steps.push(Layer::Paint {
                            covers: covers(quad, visible),
                        });
                    }
                }
                PaintOperation::Primitive(Primitive::NativeView(view)) => {
                    let shown = clipped(view.bounds, view.content_mask.bounds);
                    if unit(view.opacity) > 0. && shown.intersects(&visible) {
                        steps.push(Layer::Native {
                            alpha: unit(view.opacity),
                            covers: encloses(shown, visible),
                        });
                    }
                }
                PaintOperation::Primitive(Primitive::Group(group)) => {
                    if group.alpha > 0. {
                        steps.extend(group_native_steps(&group.natives, visible));
                        if group.content.borrow().paints_within(visible) {
                            steps.push(Layer::Paint { covers: false });
                        }
                    }
                }
                PaintOperation::Primitive(Primitive::Shadow(shadow))
                    if paints_only_a_tail(shadow) => {}
                PaintOperation::Primitive(primitive) => {
                    if primitive.clipped_bounds().intersects(&visible) {
                        steps.push(Layer::Paint { covers: false });
                    }
                }
                PaintOperation::LiquidGlass(region) => {
                    if unit(region.alpha) > 0. && region.visible_bounds().intersects(&visible) {
                        steps.push(Layer::Native {
                            alpha: unit(region.alpha),
                            covers: region.shape_encloses(visible),
                        });
                    }
                }
                PaintOperation::VisualEffect(region) => {
                    if unit(region.alpha) > 0. && region.visible_bounds().intersects(&visible) {
                        steps.push(Layer::Native {
                            alpha: unit(region.alpha),
                            covers: region.shape_encloses(visible),
                        });
                    }
                }
                PaintOperation::StartLayer(_)
                | PaintOperation::EndLayer
                | PaintOperation::StartGroup(_)
                | PaintOperation::EndGroup
                | PaintOperation::FastRoundedClip(_) => {}
            }
        }
        steps
    }
}

type ShadowKey = ([u32; 9], u32, crate::Hsla);

fn shadow_key(shadow: &Shadow) -> ShadowKey {
    let bounds = shadow.bounds;
    let shape = shadow.shape_bounds;
    let key = [
        bounds.origin.x.0,
        bounds.origin.y.0,
        bounds.size.width.0,
        bounds.size.height.0,
        shape.origin.x.0,
        shape.origin.y.0,
        shape.size.width.0,
        shape.size.height.0,
        shadow.blur_radius.0,
    ]
    .map(|v| if v == 0. { 0 } else { v.to_bits() });
    (key, shadow.knockout, shadow.color)
}

impl Scene {
    fn shadow_owners(&self) -> collections::FxHashMap<ShadowKey, Option<&LiquidGlassRegion>> {
        let mut owners = collections::FxHashMap::default();
        let mut owner = None;
        for op in self.paint_operations.iter().rev() {
            match op {
                PaintOperation::Primitive(Primitive::Shadow(shadow)) => {
                    if shadow.knockout != 0 {
                        owners.insert(shadow_key(shadow), owner);
                    }
                }
                PaintOperation::LiquidGlass(glass) => owner = Some(glass),
                _ => owner = None,
            }
        }
        owners
    }
}

fn drops_from_its_own_glass(
    shadow: &Shadow,
    knockout: Bounds<ScaledPixels>,
    owner: &LiquidGlassRegion,
) -> bool {
    let quantum = knockout_quantum().0;
    let near = |a: ScaledPixels, b: ScaledPixels| (a.0 - b.0).abs() <= quantum;
    owner.triangle.is_none()
        && near(owner.bounds.left(), knockout.left())
        && near(owner.bounds.top(), knockout.top())
        && near(owner.bounds.right(), knockout.right())
        && near(owner.bounds.bottom(), knockout.bottom())
        && [
            shadow.shape_corner_radii.top_left,
            shadow.shape_corner_radii.top_right,
            shadow.shape_corner_radii.bottom_right,
            shadow.shape_corner_radii.bottom_left,
        ]
        .iter()
        .all(|radius| near(*radius, owner.corner_radius))
}

impl Scene {
    #[cold]
    #[inline(never)]
    pub(super) fn paints_within(&self, visible: Bounds<ScaledPixels>) -> bool {
        self.primitive_paint_within(visible, |_| true)
            || self
                .groups
                .iter()
                .any(|group| group.alpha > 0. && group.content.borrow().paints_within(visible))
    }

    #[allow(missing_docs)]
    pub fn paints_above(&self, order: DrawOrder, visible: Bounds<ScaledPixels>) -> bool {
        self.primitive_paint_within(visible, |other| other > order)
            || self.groups.iter().any(|group| {
                group.order > order
                    && group
                        .bounds
                        .intersect(&group.content_mask.bounds)
                        .intersects(&visible)
            })
    }

    fn primitive_paint_within(
        &self,
        visible: Bounds<ScaledPixels>,
        accepts: impl Fn(DrawOrder) -> bool,
    ) -> bool {
        let shows = |bounds: Bounds<ScaledPixels>, mask: Bounds<ScaledPixels>| {
            clipped(bounds, mask).intersects(&visible)
        };
        self.quads.iter().any(|quad| {
            accepts(quad.order)
                && !is_invisible(quad)
                && shows(quad.bounds, quad.content_mask.bounds)
        }) || self
            .shadows
            .iter()
            .any(|shadow| accepts(shadow.order) && shows(shadow.bounds, shadow.content_mask.bounds))
            || self.paths.iter().any(|path| {
                accepts(path.order) && shows(path.bounds, path.paint.content_mask.bounds)
            })
            || self.underlines.iter().any(|underline| {
                accepts(underline.order) && shows(underline.bounds, underline.content_mask.bounds)
            })
            || self.monochrome_sprites.iter().any(|sprite| {
                accepts(sprite.order) && {
                    let drawn = if sprite.animation == super::SpriteAnimationId::NONE {
                        sprite.transformation.transform_bounds(sprite.bounds)
                    } else {
                        sprite.content_mask.bounds
                    };
                    shows(drawn, sprite.content_mask.bounds)
                }
            })
            || self.subpixel_sprites.iter().any(|sprite| {
                accepts(sprite.order)
                    && shows(
                        sprite.transformation.transform_bounds(sprite.bounds),
                        sprite.content_mask.bounds,
                    )
            })
            || self.polychrome_sprites.iter().any(|sprite| {
                accepts(sprite.order) && shows(sprite.bounds, sprite.content_mask.bounds)
            })
            || self.surfaces.iter().any(|surface| {
                accepts(surface.order) && shows(surface.bounds, surface.content_mask.bounds)
            })
    }
}

fn group_native_steps(natives: &[GroupNative], visible: Bounds<ScaledPixels>) -> Vec<Layer> {
    natives
        .iter()
        .filter_map(|native| {
            let (alpha, shown, covers) = match native {
                GroupNative::Glass(region) => (
                    region.alpha,
                    region.visible_bounds(),
                    region.shape_encloses(visible),
                ),
                GroupNative::Effect(region) => (
                    region.alpha,
                    region.visible_bounds(),
                    region.shape_encloses(visible),
                ),
                GroupNative::View(view) => {
                    let shown = clipped(view.bounds, view.content_mask.bounds);
                    (view.opacity, shown, encloses(shown, visible))
                }
            };
            (unit(alpha) > 0. && shown.intersects(&visible)).then_some(Layer::Native {
                alpha: unit(alpha),
                covers,
            })
        })
        .collect()
}

#[derive(Clone, Copy, Debug)]
pub(super) struct GlassShape {
    visible: Bounds<ScaledPixels>,
    outline: GlassOutline,
}

#[derive(Clone, Copy, Debug)]
enum GlassOutline {
    Rounded {
        bounds: Bounds<ScaledPixels>,
        radius: ScaledPixels,
    },
    Triangle([Point<f32>; 3]),
}

impl GlassShape {
    pub(super) fn of(region: &LiquidGlassRegion) -> Self {
        let bounds = region.bounds;
        let outline = match region.triangle {
            Some(corners) => GlassOutline::Triangle(corners.map(|[u, v]| {
                point(
                    bounds.origin.x.0 + bounds.size.width.0 * u,
                    bounds.origin.y.0 + bounds.size.height.0 * v,
                )
            })),
            None => GlassOutline::Rounded {
                bounds,
                radius: region.corner_radius,
            },
        };
        Self {
            visible: region.visible_bounds(),
            outline,
        }
    }

    fn boxed(&self) -> Bounds<ScaledPixels> {
        let outline = match self.outline {
            GlassOutline::Rounded { bounds, .. } => bounds,
            GlassOutline::Triangle(points) => {
                let xs = points.map(|p| p.x);
                let ys = points.map(|p| p.y);
                let min = |values: [f32; 3]| values.into_iter().fold(f32::INFINITY, f32::min);
                let max = |values: [f32; 3]| values.into_iter().fold(f32::NEG_INFINITY, f32::max);
                Bounds::from_corners(
                    point(ScaledPixels(min(xs)), ScaledPixels(min(ys))),
                    point(ScaledPixels(max(xs)), ScaledPixels(max(ys))),
                )
            }
        };
        outline.intersect(&self.visible)
    }

    fn touches(&self, area: Bounds<ScaledPixels>) -> bool {
        let area = area.intersect(&self.visible);
        if area.is_empty() {
            return false;
        }
        match self.outline {
            GlassOutline::Rounded { bounds, radius } => {
                rounded_touches(bounds, Corners::all(radius), area)
            }
            GlassOutline::Triangle(points) => triangle_touches(points, area),
        }
    }

    fn span_at(&self, y: f32) -> Option<(f32, f32)> {
        if !(self.visible.top().0 <= y && y <= self.visible.bottom().0) {
            return None;
        }
        let (from, to) = match self.outline {
            GlassOutline::Rounded { bounds, radius } => {
                let (top, bottom) = (bounds.top().0, bounds.bottom().0);
                if !(top <= y && y <= bottom) {
                    return None;
                }
                let [radius, ..] = clamped_radii(bounds, Corners::all(radius));
                let inset = corner_inset(radius, (y - top).min(bottom - y));
                (bounds.left().0 + inset, bounds.right().0 - inset)
            }
            GlassOutline::Triangle(points) => {
                let mut from = f32::INFINITY;
                let mut to = f32::NEG_INFINITY;
                for index in 0..3 {
                    let (a, b) = (points[index], points[(index + 1) % 3]);
                    if a.y == b.y {
                        if a.y == y {
                            from = from.min(a.x.min(b.x));
                            to = to.max(a.x.max(b.x));
                        }
                    } else if a.y.min(b.y) <= y && y <= a.y.max(b.y) {
                        let x = a.x + (y - a.y) * (b.x - a.x) / (b.y - a.y);
                        from = from.min(x);
                        to = to.max(x);
                    }
                }
                (from, to)
            }
        };
        let (from, to) = (
            from.max(self.visible.left().0),
            to.min(self.visible.right().0),
        );
        (from < to).then_some((from, to))
    }

    fn critical_heights(&self, heights: &mut Vec<f32>) {
        let held = self.boxed();
        heights.extend([held.top().0, held.bottom().0]);
        match self.outline {
            GlassOutline::Rounded { bounds, radius } => {
                let [radius, ..] = clamped_radii(bounds, Corners::all(radius));
                heights.extend([bounds.top().0 + radius, bounds.bottom().0 - radius]);
            }
            GlassOutline::Triangle(points) => heights.extend(points.map(|p| p.y)),
        }
    }

    fn overlaps(
        &self,
        mut heights: Vec<f32>,
        within: Bounds<ScaledPixels>,
        cost_per_sample: usize,
        painted: impl Fn(f32, &mut Vec<(f32, f32)>),
    ) -> bool {
        let held = self.boxed().intersect(&within);
        if held.is_empty() {
            return false;
        }
        let (top, bottom) = (held.top().0, held.bottom().0);
        heights.extend([top, bottom]);
        self.critical_heights(&mut heights);
        heights.retain(|y| y.is_finite() && top <= *y && *y <= bottom);
        heights.sort_by(f32::total_cmp);
        heights.dedup();
        let samples_in = |from: f32, to: f32| {
            ((to - from) * SAMPLES_PER_PIXEL)
                .ceil()
                .clamp(MIN_SAMPLES, MAX_SAMPLES) as usize
        };
        let work = heights
            .windows(2)
            .filter(|pair| pair[0] < pair[1])
            .map(|pair| samples_in(pair[0], pair[1]))
            .fold(0usize, usize::saturating_add)
            .saturating_mul(cost_per_sample.max(1));
        if work > PAINT_WORK_BUDGET {
            return true;
        }
        let mut spans = Vec::new();
        heights.windows(2).any(|pair| {
            let (from, to) = (pair[0], pair[1]);
            if !(from < to) {
                return false;
            }
            let samples = samples_in(from, to);
            (0..samples).any(|index| {
                let y = from + (to - from) * (index as f32 + 0.5) / samples as f32;
                let Some((left, right)) = self.span_at(y) else {
                    return false;
                };
                spans.clear();
                painted(y, &mut spans);
                spans
                    .iter()
                    .any(|(start, end)| start.max(left) < end.min(right))
            })
        })
    }
}

const SAMPLES_PER_PIXEL: f32 = 4.;
const MIN_SAMPLES: f32 = 8.;
const MAX_SAMPLES: f32 = 4096.;
const ANTIALIAS_THRESHOLD: f32 = 0.5;
const PAINT_WORK_BUDGET: usize = 1 << 20;

fn clamped_radii(shape: Bounds<ScaledPixels>, radii: Corners<ScaledPixels>) -> [f32; 4] {
    let half = (shape.size.width.0.min(shape.size.height.0) / 2.).max(0.);
    [
        radii.top_left,
        radii.top_right,
        radii.bottom_right,
        radii.bottom_left,
    ]
    .map(|radius| {
        if radius.0.is_finite() {
            radius.0.clamp(0., half)
        } else {
            0.
        }
    })
}

fn corner_squares(
    shape: Bounds<ScaledPixels>,
    radii: [f32; 4],
) -> [(f32, Point<f32>, [f32; 4]); 4] {
    let (l, t, r, b) = (
        shape.left().0,
        shape.top().0,
        shape.right().0,
        shape.bottom().0,
    );
    let [tl, tr, br, bl] = radii;
    [
        (tl, point(l + tl, t + tl), [l, t, l + tl, t + tl]),
        (tr, point(r - tr, t + tr), [r - tr, t, r, t + tr]),
        (br, point(r - br, b - br), [r - br, b - br, r, b]),
        (bl, point(l + bl, b - bl), [l, b - bl, l + bl, b]),
    ]
}

fn rounded_touches(
    shape: Bounds<ScaledPixels>,
    radii: Corners<ScaledPixels>,
    area: Bounds<ScaledPixels>,
) -> bool {
    if !shape.intersects(&area) {
        return false;
    }
    let clipped = shape.intersect(&area);
    let (l, t, r, b) = (
        clipped.left().0,
        clipped.top().0,
        clipped.right().0,
        clipped.bottom().0,
    );
    for (radius, center, [sl, st, sr, sb]) in corner_squares(shape, clamped_radii(shape, radii)) {
        if radius > 0. && sl <= l && st <= t && r <= sr && b <= sb {
            let dx = center.x.clamp(l, r) - center.x;
            let dy = center.y.clamp(t, b) - center.y;
            return dx * dx + dy * dy < radius * radius;
        }
    }
    true
}

fn triangle_touches(points: [Point<f32>; 3], area: Bounds<ScaledPixels>) -> bool {
    let origin = points[0];
    let relative = |p: Point<f32>| point(p.x - origin.x, p.y - origin.y);
    let points = points.map(relative);
    let corners = [
        point(area.left().0, area.top().0),
        point(area.right().0, area.top().0),
        point(area.right().0, area.bottom().0),
        point(area.left().0, area.bottom().0),
    ]
    .map(relative);
    let edges = [0, 1, 2].map(|index| {
        let from = points[index];
        let to = points[(index + 1) % 3];
        point(from.y - to.y, to.x - from.x)
    });
    [point(1., 0.), point(0., 1.)]
        .into_iter()
        .chain(edges)
        .all(|axis: Point<f32>| {
            let project = |p: &Point<f32>| p.x * axis.x + p.y * axis.y;
            let range = |values: &mut dyn Iterator<Item = f32>| {
                values.fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), v| {
                    (lo.min(v), hi.max(v))
                })
            };
            let (glass_lo, glass_hi) = range(&mut points.iter().map(project));
            let (area_lo, area_hi) = range(&mut corners.iter().map(project));
            glass_lo.max(area_lo) < glass_hi.min(area_hi)
        })
}

fn corner_inset(radius: f32, depth: f32) -> f32 {
    if radius <= 0. || depth >= radius {
        return 0.;
    }
    let from_center = radius - depth.max(0.);
    radius - (radius * radius - from_center * from_center).max(0.).sqrt()
}

fn rect_span(area: Bounds<ScaledPixels>, y: f32) -> Option<(f32, f32)> {
    (area.top().0 <= y && y <= area.bottom().0 && area.left().0 < area.right().0)
        .then(|| (area.left().0, area.right().0))
}

fn quadrant_heights(
    shape: Bounds<ScaledPixels>,
    radii: Corners<ScaledPixels>,
    heights: &mut Vec<f32>,
) {
    let (top, bottom) = (shape.top().0, shape.bottom().0);
    let middle = (top + bottom) / 2.;
    heights.extend([top, bottom, middle]);
    for radius in [radii.top_left, radii.top_right] {
        heights.push(top + radius.0.max(0.));
    }
    for radius in [radii.bottom_left, radii.bottom_right] {
        heights.push(bottom - radius.0.max(0.));
    }
}

fn metal_rounded_span(
    shape: Bounds<ScaledPixels>,
    radii: Corners<ScaledPixels>,
    y: f32,
) -> Option<(f32, f32)> {
    let half = point(shape.size.width.0 / 2., shape.size.height.0 / 2.);
    let center = point(shape.origin.x.0 + half.x, shape.origin.y.0 + half.y);
    let from_middle = (y - center.y).abs();
    if !(half.x > 0. && from_middle < half.y) {
        return None;
    }
    let upper = y < center.y;
    let reach = |radius: ScaledPixels| {
        let radius = radius.0.max(0.);
        let corner = half.y - radius;
        if radius == 0. || from_middle <= corner {
            return half.x;
        }
        let depth = from_middle - corner;
        (half.x - radius + (radius * radius - depth * depth).max(0.).sqrt()).min(half.x)
    };
    let (left, right) = if upper {
        (reach(radii.top_left), reach(radii.top_right))
    } else {
        (reach(radii.bottom_left), reach(radii.bottom_right))
    };
    let (from, to) = (center.x - left.max(0.), center.x + right.max(0.));
    (from < to).then_some((from, to))
}

fn metal_opening_span(quad: &Quad, y: f32) -> Option<(f32, f32)> {
    let shape = quad.bounds;
    let half = point(shape.size.width.0 / 2., shape.size.height.0 / 2.);
    let center = point(shape.origin.x.0 + half.x, shape.origin.y.0 + half.y);
    let from_middle = (y - center.y).abs();
    let upper = y < center.y;
    let reduced = |width: ScaledPixels| {
        if width.0 == 0. {
            -ANTIALIAS_THRESHOLD
        } else {
            width.0
        }
    };
    let widths = quad.border_widths;
    let border_y = reduced(if upper { widths.top } else { widths.bottom });
    if from_middle > half.y - border_y {
        return None;
    }
    let reach = |radius: ScaledPixels, border_x: f32| {
        let radius = radius.0;
        let straight = half.x - border_x;
        let corner = half.y - radius;
        if !(from_middle > corner) {
            return straight;
        }
        let depth = from_middle - corner;
        let (radius_x, radius_y) = (radius - border_x, radius - border_y);
        let ellipse = if radius_x > 0. && radius_y > 0. && depth < radius_y {
            radius_x
                * (1. - (depth / radius_y) * (depth / radius_y))
                    .max(0.)
                    .sqrt()
        } else {
            0.
        };
        straight.min(half.x - radius + ellipse)
    };
    let (left, right) = if upper {
        (
            reach(quad.corner_radii.top_left, reduced(widths.left)),
            reach(quad.corner_radii.top_right, reduced(widths.right)),
        )
    } else {
        (
            reach(quad.corner_radii.bottom_left, reduced(widths.left)),
            reach(quad.corner_radii.bottom_right, reduced(widths.right)),
        )
    };
    if left <= 0. && right <= 0. {
        return None;
    }
    Some((center.x - left.max(0.), center.x + right.max(0.)))
}

fn clip_span(span: (f32, f32), mask: Bounds<ScaledPixels>, spans: &mut Vec<(f32, f32)>) {
    let (from, to) = (span.0.max(mask.left().0), span.1.min(mask.right().0));
    if from < to {
        spans.push((from, to));
    }
}

fn dash_layout(length: f32, width: f32) -> Option<(f32, f32)> {
    if !(width > 0. && length > 0.) {
        return None;
    }
    let dash = 2. / 3.;
    let velocity = (1. / 3.) / width;
    let max_t = length * velocity - dash;
    let period = if max_t >= 1. {
        max_t / max_t.floor()
    } else if max_t - dash > 0. {
        max_t
    } else {
        return None;
    };
    Some((period / velocity, dash / velocity))
}

fn dashed_at(position: f32, layout: Option<(f32, f32)>) -> bool {
    match layout {
        Some((period, dash)) => f64::from(position).rem_euclid(f64::from(period)) < f64::from(dash),
        None => true,
    }
}

const MAX_DASHES: f64 = 4096.;
const EXACT_DASH_EXTENT: f32 = 65536.;

fn dash_starts(
    from: f32,
    to: f32,
    origin: f32,
    period: f32,
    dash: f32,
) -> Option<impl Iterator<Item = (f32, f32)>> {
    let (from, to, origin, period) = (
        f64::from(from),
        f64::from(to),
        f64::from(origin),
        f64::from(period),
    );
    let first = ((from - origin) / period).floor();
    let count = ((to - origin) / period).ceil() - first + 1.;
    if !(count.is_finite() && (0. ..=MAX_DASHES).contains(&count)) {
        return None;
    }
    Some((0..count as usize).map(move |index| {
        let start = origin + (first + index as f64) * period;
        (start as f32, (start + f64::from(dash)) as f32)
    }))
}

fn push_dashes(
    from: f32,
    to: f32,
    origin: f32,
    layout: Option<(f32, f32)>,
    visible: (f32, f32),
    mask: Bounds<ScaledPixels>,
    spans: &mut Vec<(f32, f32)>,
) {
    let (from, to) = (from.max(visible.0), to.min(visible.1));
    if !(from < to) {
        return;
    }
    let dashes = layout.and_then(|(period, dash)| dash_starts(from, to, origin, period, dash));
    let Some(dashes) = dashes else {
        clip_span((from, to), mask, spans);
        return;
    };
    for (start, end) in dashes {
        clip_span((start.max(from), end.min(to)), mask, spans);
    }
}

fn dashed_border(quad: &Quad) -> Option<(Option<(f32, f32)>, Option<(f32, f32)>)> {
    let radii = quad.corner_radii;
    let unrounded = [
        radii.top_left,
        radii.top_right,
        radii.bottom_right,
        radii.bottom_left,
    ]
    .iter()
    .all(|radius| radius.0 == 0.);
    let exact = [
        quad.bounds.left().0,
        quad.bounds.right().0,
        quad.bounds.top().0,
        quad.bounds.bottom().0,
    ]
    .iter()
    .all(|edge| edge.abs() < EXACT_DASH_EXTENT);
    if quad.border_style != super::BorderStyle::Dashed || !unrounded || !exact {
        return None;
    }
    let widths = quad.border_widths;
    Some((
        dash_layout(quad.bounds.size.width.0, widths.bottom.0.max(widths.top.0)),
        dash_layout(quad.bounds.size.height.0, widths.right.0.max(widths.left.0)),
    ))
}

fn push_border(
    quad: &Quad,
    dashes: Option<(Option<(f32, f32)>, Option<(f32, f32)>)>,
    border: (f32, f32),
    y: f32,
    visible: (f32, f32),
    spans: &mut Vec<(f32, f32)>,
) {
    let mask = quad.content_mask.bounds;
    let Some((across, down)) = dashes else {
        clip_span(border, mask, spans);
        return;
    };
    let half = point(
        quad.bounds.size.width.0 / 2.,
        quad.bounds.size.height.0 / 2.,
    );
    let center_x = quad.bounds.origin.x.0 + half.x;
    let center_y = quad.bounds.origin.y.0 + half.y;
    let reach = half.x + ((y - center_y).abs() - half.y);
    let (across_from, across_to) = (center_x - reach, center_x + reach);
    if dashed_at(y - quad.bounds.origin.y.0, down) {
        clip_span((border.0, border.1.min(across_from)), mask, spans);
        clip_span((border.0.max(across_to), border.1), mask, spans);
    }
    let (from, to) = (border.0.max(across_from), border.1.min(across_to));
    if from < to {
        push_dashes(
            from,
            to,
            quad.bounds.origin.x.0,
            across,
            visible,
            mask,
            spans,
        );
    }
}

fn quad_shows_on(quad: &Quad, glass: &GlassShape) -> bool {
    if is_invisible(quad) {
        return false;
    }
    let mask = quad.content_mask.bounds;
    let background = !quad.background.is_transparent();
    if background
        && quad.background.tag == BackgroundTag::Solid
        && quad.corner_radii == Corners::default()
    {
        return glass.touches(quad.bounds.intersect(&mask));
    }
    let dashes = if background {
        None
    } else {
        dashed_border(quad)
    };
    let mut heights = vec![mask.top().0, mask.bottom().0];
    quadrant_heights(quad.bounds, quad.corner_radii, &mut heights);
    let widths = quad.border_widths;
    heights.extend([
        quad.bounds.top().0 + widths.top.0,
        quad.bounds.bottom().0 - widths.bottom.0,
    ]);
    let held = glass.boxed();
    let mut cost = 1;
    let dashes = dashes.map(|(across, down)| {
        let top = mask.top().0.max(held.top().0).max(quad.bounds.top().0);
        let bottom = mask
            .bottom()
            .0
            .min(held.bottom().0)
            .min(quad.bounds.bottom().0);
        let down = down.and_then(|(period, dash)| {
            let starts = dash_starts(top, bottom, quad.bounds.origin.y.0, period, dash)?;
            heights.extend(starts.flat_map(|(start, end)| [start, end]));
            Some((period, dash))
        });
        if let Some((period, _)) = across {
            cost += (held.size.width.0 / period).ceil().clamp(0., MAX_SAMPLES) as usize + 2;
        }
        (across, down)
    });
    let within = quad.bounds.intersect(&mask);
    let visible = (
        mask.left().0.max(held.left().0),
        mask.right().0.min(held.right().0),
    );
    glass.overlaps(heights, within, cost, |y, spans| {
        if !(mask.top().0 <= y && y <= mask.bottom().0) {
            return;
        }
        let Some(outer) = metal_rounded_span(quad.bounds, quad.corner_radii, y) else {
            return;
        };
        if background {
            clip_span(outer, mask, spans);
            return;
        }
        match metal_opening_span(quad, y) {
            Some((open_from, open_to)) => {
                push_border(
                    quad,
                    dashes,
                    (outer.0, open_from.min(outer.1)),
                    y,
                    visible,
                    spans,
                );
                push_border(
                    quad,
                    dashes,
                    (open_to.max(outer.0), outer.1),
                    y,
                    visible,
                    spans,
                );
            }
            None => push_border(quad, dashes, outer, y, visible, spans),
        }
    })
}

fn path_shows_on(path: &PaintedPath, glass: &GlassShape) -> bool {
    let mask = path.paint.content_mask.bounds;
    let drawn = path.bounds.intersect(&mask);
    let Some(outline) = path.outline.as_deref() else {
        return glass.overlaps(Vec::new(), drawn, 1, |y, spans| {
            if let Some(span) = rect_span(drawn, y) {
                spans.push(span);
            }
        });
    };
    let held = glass.boxed().intersect(&drawn);
    if held.is_empty() {
        return false;
    }
    let curves = outline
        .iter()
        .filter(|curve| crate::reaches(curve, held.top().0, held.bottom().0, held.right().0))
        .collect::<Vec<_>>();
    let even_odd = path.paint.even_odd.as_bool();
    let mut heights = vec![mask.top().0, mask.bottom().0];
    heights.extend(curves.iter().flat_map(|curve| [curve.p0.y, curve.p1.y]));
    for x in [held.left().0, held.right().0] {
        crate::heights_at_x(&curves, x, &mut heights);
    }
    let scratch = std::cell::RefCell::new((Vec::new(), Vec::new()));
    glass.overlaps(heights, drawn, curves.len(), |y, spans| {
        if !(mask.top().0 <= y && y <= mask.bottom().0) {
            return;
        }
        let (crossings, filled) = &mut *scratch.borrow_mut();
        filled.clear();
        crate::filled_spans(&curves, even_odd, y, crossings, filled);
        for span in filled.iter() {
            clip_span(*span, mask, spans);
        }
    })
}

impl Scene {
    pub(super) fn shows_paint_on(&self, glass: &GlassShape) -> bool {
        self.paint_operations
            .iter()
            .any(|operation| match operation {
                PaintOperation::Primitive(primitive) => shows_on(primitive, glass),
                _ => false,
            })
    }

    pub(super) fn rests_glass_on_its_own_material(&self, region: &LiquidGlassRegion) -> bool {
        let visible = region.visible_bounds();
        if visible.is_empty() {
            return false;
        }
        let glass = GlassShape::of(region);
        for operation in self.paint_operations.iter().rev() {
            match operation {
                PaintOperation::VisualEffect(effect)
                    if effect.visible_bounds().intersects(&visible) =>
                {
                    return !(effect.alpha < 1.) && effect.shape_encloses(visible);
                }
                PaintOperation::LiquidGlass(other)
                    if other.visible_bounds().intersects(&visible) =>
                {
                    return false;
                }
                PaintOperation::Primitive(Primitive::NativeView(view))
                    if view.id != crate::NativeViewId::LIQUID_GLASS
                        && clipped(view.bounds, view.content_mask.bounds).intersects(&visible) =>
                {
                    return false;
                }
                PaintOperation::Primitive(Primitive::Group(group))
                    if group
                        .natives
                        .iter()
                        .any(|native| native.visible_bounds().intersects(&visible)) =>
                {
                    return false;
                }
                PaintOperation::Primitive(primitive) if shows_on(primitive, &glass) => {
                    return false;
                }
                _ => {}
            }
        }
        false
    }
}

#[cold]
#[inline(never)]
fn shows_on(primitive: &Primitive, glass: &GlassShape) -> bool {
    let bounds = primitive.clipped_bounds();
    if !glass.touches(bounds) {
        return match primitive {
            Primitive::MonochromeSprite(sprite) if sprite.animation != SpriteAnimationId::NONE => {
                !sprite.color.is_transparent() && glass.touches(sprite.content_mask.bounds)
            }
            _ => false,
        };
    }
    match primitive {
        Primitive::Quad(quad) => quad_shows_on(quad, glass),
        Primitive::Shadow(shadow) => !shadow.color.is_transparent() && !paints_only_a_tail(shadow),
        Primitive::Path(path) => !path.paint.color.is_transparent() && path_shows_on(path, glass),
        Primitive::Underline(underline) => !underline.color.is_transparent(),
        Primitive::MonochromeSprite(sprite) => !sprite.color.is_transparent(),
        Primitive::SubpixelSprite(sprite) => !sprite.color.is_transparent(),
        Primitive::PolychromeSprite(sprite) => sprite.opacity > 0.,
        Primitive::Surface(_) => true,
        Primitive::NativeView(_) => false,
        Primitive::Group(group) => group.alpha > 0. && group.content.borrow().shows_paint_on(glass),
    }
}

pub(super) fn fold_underlay(
    start: Option<f32>,
    steps: impl IntoIterator<Item = Layer>,
) -> Option<f32> {
    steps
        .into_iter()
        .fold(start, |beneath: Option<f32>, layer| {
            match (layer, beneath) {
                (Layer::Paint { covers: true }, _) => Some(0.),
                (
                    Layer::Native {
                        alpha,
                        covers: true,
                    },
                    Some(beneath),
                ) => Some(alpha + beneath * (1. - alpha)),
                (
                    Layer::Native {
                        alpha,
                        covers: true,
                    },
                    None,
                ) if alpha >= 1. => Some(1.),
                (Layer::Paint { covers: false }, Some(beneath)) if beneath <= 0. => Some(0.),
                _ => None,
            }
        })
}

impl Scene {
    fn natives_beneath(
        &self,
        below: Option<DrawOrder>,
        visible: Bounds<ScaledPixels>,
    ) -> Vec<(DrawOrder, Layer)> {
        let beneath = |order: DrawOrder| below.is_none_or(|below| order < below);
        let attached = self.attached_native_views().map(|view| {
            let shown = clipped(view.bounds, view.content_mask.bounds);
            (view.order, view.opacity, shown, encloses(shown, visible))
        });
        let glass = self.liquid_glass_regions.iter().map(|region| {
            let covers = region.shape_encloses(visible);
            (region.order, region.alpha, region.visible_bounds(), covers)
        });
        let effects = self.visual_effect_regions.iter().map(|region| {
            let covers = region.shape_encloses(visible);
            (region.order, region.alpha, region.visible_bounds(), covers)
        });
        attached
            .chain(glass)
            .chain(effects)
            .filter(|(order, alpha, shown, _)| {
                beneath(*order) && unit(*alpha) > 0. && shown.intersects(&visible)
            })
            .map(|(order, alpha, _, covers)| {
                (
                    order,
                    Layer::Native {
                        alpha: unit(alpha),
                        covers,
                    },
                )
            })
            .collect()
    }
}

impl LiquidGlassRegion {
    fn shape_encloses(&self, visible: Bounds<ScaledPixels>) -> bool {
        self.triangle.is_none()
            && encloses(self.content_mask, visible)
            && rounded_contains(self.bounds, Corners::all(self.corner_radius), visible)
    }
}

impl VisualEffectRegion {
    fn shape_encloses(&self, visible: Bounds<ScaledPixels>) -> bool {
        self.triangle.is_none()
            && encloses(self.content_mask, visible)
            && rounded_contains(self.bounds, self.corner_radii, visible)
    }
}

fn encloses(outer: Bounds<ScaledPixels>, inner: Bounds<ScaledPixels>) -> bool {
    outer.left() <= inner.left()
        && outer.top() <= inner.top()
        && inner.right() <= outer.right()
        && inner.bottom() <= outer.bottom()
}

struct Fill<'a> {
    order: DrawOrder,
    quad: &'a Quad,
    radii: Corners<ScaledPixels>,
    masks: smallvec::SmallVec<[Bounds<ScaledPixels>; 1]>,
}

fn widest(a: Corners<ScaledPixels>, b: Corners<ScaledPixels>) -> Corners<ScaledPixels> {
    Corners {
        top_left: a.top_left.max(b.top_left),
        top_right: a.top_right.max(b.top_right),
        bottom_right: a.bottom_right.max(b.bottom_right),
        bottom_left: a.bottom_left.max(b.bottom_left),
    }
}

fn covered_by(target: Bounds<ScaledPixels>, pieces: &[Bounds<ScaledPixels>]) -> bool {
    if pieces.iter().any(|piece| encloses(*piece, target)) {
        return true;
    }
    let mut left = vec![target];
    for piece in pieces {
        left = left
            .into_iter()
            .flat_map(|rest| outside(rest, *piece))
            .collect();
        if left.is_empty() {
            return true;
        }
    }
    left.iter()
        .all(|rest| rest.size.width.0 < 0.5 || rest.size.height.0 < 0.5)
}

pub(super) fn outside(
    rest: Bounds<ScaledPixels>,
    cut: Bounds<ScaledPixels>,
) -> Vec<Bounds<ScaledPixels>> {
    let overlap = rest.intersect(&cut);
    if overlap.is_empty() {
        return vec![rest];
    }
    let (left, top, right, bottom) = (rest.left(), rest.top(), rest.right(), rest.bottom());
    let side = |x0: ScaledPixels, y0: ScaledPixels, x1: ScaledPixels, y1: ScaledPixels| {
        Bounds::from_corners(point(x0, y0), point(x1, y1))
    };
    [
        side(left, top, right, overlap.top()),
        side(left, overlap.bottom(), right, bottom),
        side(left, overlap.top(), overlap.left(), overlap.bottom()),
        side(overlap.right(), overlap.top(), right, overlap.bottom()),
    ]
    .into_iter()
    .filter(|piece| !piece.is_empty())
    .collect()
}

fn paints_only_a_tail(shadow: &Shadow) -> bool {
    shadow.knocked_out_box().is_some()
}

fn clipped(bounds: Bounds<ScaledPixels>, mask: Bounds<ScaledPixels>) -> Bounds<ScaledPixels> {
    bounds.intersect(&mask)
}

fn knockout_quantum() -> ScaledPixels {
    ScaledPixels(1. / super::SHADOW_KNOCKOUT_UNITS_PER_PIXEL)
}

fn knockout_holds(shadow: &Shadow, glass: &LiquidGlassRegion) -> bool {
    let Some(knockout) = shadow.knocked_out_box() else {
        return false;
    };
    let knockout = knockout.dilate(knockout_quantum());
    let shape = glass.bounds;
    if shape.left() < knockout.left()
        || shape.top() < knockout.top()
        || shape.right() > knockout.right()
        || shape.bottom() > knockout.bottom()
    {
        return false;
    }
    let glass_radius = if glass.triangle.is_some() {
        0.
    } else {
        glass
            .corner_radius
            .0
            .clamp(0., shape.size.width.0.min(shape.size.height.0) / 2.)
    };
    let radii = shadow.shape_corner_radii;
    [
        (
            radii.top_left.0,
            knockout.left().0,
            knockout.top().0,
            shape.left().0,
            shape.top().0,
            1.,
            1.,
        ),
        (
            radii.top_right.0,
            knockout.right().0,
            knockout.top().0,
            shape.right().0,
            shape.top().0,
            -1.,
            1.,
        ),
        (
            radii.bottom_right.0,
            knockout.right().0,
            knockout.bottom().0,
            shape.right().0,
            shape.bottom().0,
            -1.,
            -1.,
        ),
        (
            radii.bottom_left.0,
            knockout.left().0,
            knockout.bottom().0,
            shape.left().0,
            shape.bottom().0,
            1.,
            -1.,
        ),
    ]
    .into_iter()
    .all(
        |(radius, outer_x, outer_y, inner_x, inner_y, toward_x, toward_y)| {
            let radius = radius.clamp(0., knockout.size.width.0.min(knockout.size.height.0) / 2.);
            if glass_radius >= radius {
                return true;
            }
            let center_x = outer_x + toward_x * radius;
            let center_y = outer_y + toward_y * radius;
            let corner_x = inner_x + toward_x * glass_radius;
            let corner_y = inner_y + toward_y * glass_radius;
            let in_corner =
                (corner_x - center_x) * toward_x < 0. && (corner_y - center_y) * toward_y < 0.;
            let reach = radius - glass_radius;
            !in_corner
                || (corner_x - center_x).powi(2) + (corner_y - center_y).powi(2) <= reach * reach
        },
    )
}

fn fills_uniformly(quad: &Quad, visible: Bounds<ScaledPixels>) -> bool {
    quad.background.tag == BackgroundTag::Solid
        && encloses(quad.content_mask.bounds, visible)
        && rounded_contains(quad.bounds, quad.corner_radii, visible)
}

fn border_clear_of(quad: &Quad, visible: Bounds<ScaledPixels>) -> bool {
    let border = quad.border_widths;
    if quad.border_color.is_transparent()
        || [border.top, border.right, border.bottom, border.left]
            .iter()
            .all(|width| width.0 <= 0.)
    {
        return true;
    }
    let inner = Bounds::from_corners(
        point(
            quad.bounds.left() + border.left,
            quad.bounds.top() + border.top,
        ),
        point(
            quad.bounds.right() - border.right,
            quad.bounds.bottom() - border.bottom,
        ),
    );
    !inner.is_empty() && rounded_contains(inner, quad.corner_radii, visible)
}

fn is_invisible(quad: &Quad) -> bool {
    let border = quad.border_widths;
    let no_border = quad.border_color.is_transparent()
        || [border.top, border.right, border.bottom, border.left]
            .iter()
            .all(|width| width.0 <= 0.);
    quad.background.is_transparent() && no_border
}

fn covers(quad: &Quad, visible: Bounds<ScaledPixels>) -> bool {
    quad.background.tag == BackgroundTag::Solid
        && quad.background.solid.a >= 1.
        && encloses(quad.content_mask.bounds, visible)
        && rounded_contains(quad.bounds, quad.corner_radii, visible)
}

fn rounded_contains(
    shape: Bounds<ScaledPixels>,
    radii: Corners<ScaledPixels>,
    inner: Bounds<ScaledPixels>,
) -> bool {
    encloses(shape, inner)
        && [
            inner.origin,
            point(inner.right(), inner.top()),
            point(inner.right(), inner.bottom()),
            point(inner.left(), inner.bottom()),
        ]
        .into_iter()
        .all(|corner| rounded_contains_point(shape, radii, corner))
}

fn rounded_contains_point(
    shape: Bounds<ScaledPixels>,
    radii: Corners<ScaledPixels>,
    at: Point<ScaledPixels>,
) -> bool {
    let (left, top, right, bottom) = (
        shape.left().0,
        shape.top().0,
        shape.right().0,
        shape.bottom().0,
    );
    let (x, y) = (at.x.0, at.y.0);
    [
        (
            radii.top_left.0,
            left + radii.top_left.0,
            top + radii.top_left.0,
            x < left + radii.top_left.0 && y < top + radii.top_left.0,
        ),
        (
            radii.top_right.0,
            right - radii.top_right.0,
            top + radii.top_right.0,
            x > right - radii.top_right.0 && y < top + radii.top_right.0,
        ),
        (
            radii.bottom_right.0,
            right - radii.bottom_right.0,
            bottom - radii.bottom_right.0,
            x > right - radii.bottom_right.0 && y > bottom - radii.bottom_right.0,
        ),
        (
            radii.bottom_left.0,
            left + radii.bottom_left.0,
            bottom - radii.bottom_left.0,
            x < left + radii.bottom_left.0 && y > bottom - radii.bottom_left.0,
        ),
    ]
    .into_iter()
    .all(|(radius, center_x, center_y, in_corner)| {
        !in_corner || (x - center_x).powi(2) + (y - center_y).powi(2) <= radius * radius
    })
}

fn unit(value: f32) -> f32 {
    if value.is_nan() {
        1.
    } else {
        value.clamp(0., 1.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BorderStyle, ContentMask, Edges, Hsla, LiquidGlassRegion, LiquidGlassStyle, hsla, size,
        transparent_black,
    };

    fn bounds(x: f32, width: f32) -> Bounds<ScaledPixels> {
        Bounds {
            origin: point(ScaledPixels(x), ScaledPixels(0.)),
            size: size(ScaledPixels(width), ScaledPixels(100.)),
        }
    }

    fn quad(at: Bounds<ScaledPixels>, color: Hsla) -> Quad {
        Quad {
            order: 0,
            border_style: BorderStyle::Solid,
            bounds: at,
            content_mask: ContentMask {
                bounds: bounds(-1000., 4000.),
            },
            background: color.into(),
            border_color: transparent_black(),
            corner_radii: Corners::default(),
            border_widths: Edges::default(),
        }
    }

    fn glass(id: u64, at: Bounds<ScaledPixels>, alpha: f32) -> LiquidGlassRegion {
        LiquidGlassRegion {
            id,
            order: 0,
            bounds: at,
            content_mask: bounds(-1000., 4000.),
            corner_radius: ScaledPixels(0.),
            tint: None,
            style: LiquidGlassStyle::Regular,
            group_id: None,
            alpha,
            triangle: None,
        }
    }

    fn underlay_of_last(scene: &Scene) -> Option<f32> {
        let region = scene.liquid_glass_regions.last().unwrap();
        scene.native_underlay(Some(region.order), region.visible_bounds())
    }

    #[test]
    fn an_opaque_quad_hides_an_earlier_partial_material_in_a_layer_and_on_replay() {
        let mut scene = Scene::default();
        let target = bounds(60., 100.);
        let first = glass(1, bounds(0., 80.), 1.);
        scene.insert_liquid_glass(first);
        scene.insert_primitive(quad(target, hsla(0., 0., 0., 1.)));
        let begin = scene.len();
        scene.push_layer(Bounds::default());
        scene.insert_liquid_glass_with_fallback(
            glass(2, target, 0.5),
            vec![quad(target, hsla(0., 0., 1., 0.5)).into()],
        );
        scene.pop_layer();
        let mut replayed = Scene::default();
        replayed.insert_liquid_glass(first);
        replayed.insert_primitive(quad(target, hsla(0., 0., 0., 1.)));
        replayed.replay(begin..scene.len(), &scene);
        assert_eq!(underlay_of_last(&scene), Some(0.));
        assert_eq!(underlay_of_last(&replayed), Some(0.));
        assert_eq!(scene.liquid_glass_regions.len(), 2);
        assert_eq!(replayed.liquid_glass_regions.len(), 2);
        assert_eq!(scene.quads.len(), 1);
        assert_eq!(replayed.quads.len(), 1);
    }

    #[test]
    fn replay_weighs_the_underlay_again_and_uses_the_stored_frost() {
        let mut scene = Scene::default();
        let target = bounds(60., 100.);
        let first = glass(1, bounds(0., 80.), 1.);
        scene.insert_liquid_glass(first);
        let begin = scene.len();
        scene.push_layer(Bounds::default());
        scene.insert_liquid_glass_with_fallback(
            glass(2, target, 0.5),
            vec![quad(target, hsla(0., 0., 1., 0.5)).into()],
        );
        scene.pop_layer();
        assert_eq!(scene.liquid_glass_regions.len(), 1);
        assert_eq!(scene.quads.len(), 1);
        let mut uncovered = Scene::default();
        uncovered.replay(begin..scene.len(), &scene);
        assert_eq!(uncovered.liquid_glass_regions.len(), 1);
        assert!(uncovered.quads.is_empty());
        let mut covered = Scene::default();
        covered.insert_liquid_glass(first);
        covered.replay(0..uncovered.len(), &uncovered);
        assert_eq!(covered.liquid_glass_regions.len(), 1);
        assert_eq!(covered.quads.len(), 1);
    }

    fn shadow_around(at: Bounds<ScaledPixels>, knocked_out: bool) -> Shadow {
        Shadow {
            order: 0,
            blur_radius: ScaledPixels(8.),
            bounds: Bounds {
                origin: point(
                    at.origin.x - ScaledPixels(24.),
                    at.origin.y - ScaledPixels(24.),
                ),
                size: size(
                    at.size.width + ScaledPixels(48.),
                    at.size.height + ScaledPixels(48.),
                ),
            },
            corner_radii: Corners::default(),
            content_mask: ContentMask {
                bounds: bounds(-1000., 4000.),
            },
            color: hsla(0., 0., 0., 0.2),
            shape_bounds: at,
            shape_corner_radii: Corners::default(),
            inset: false.into(),
            knockout: if knocked_out {
                Shadow::knockout_from_shape(point(ScaledPixels(0.), ScaledPixels(0.)))
            } else {
                0
            },
        }
    }

    #[test]
    fn an_outside_only_shadow_leaves_glass_over_a_material_native() {
        for (knocked_out, expected) in [(true, Some(1.)), (false, None)] {
            let mut scene = Scene::default();
            scene.insert_liquid_glass(glass(1, bounds(0., 400.), 1.));
            let left = bounds(20., 100.);
            let right = bounds(130., 100.);
            scene.insert_primitive(shadow_around(left, knocked_out));
            scene.insert_primitive(shadow_around(right, knocked_out));
            let alpha = 0.5;
            scene.insert_liquid_glass_with_fallback(
                glass(2, left, alpha),
                vec![quad(left, hsla(0., 0., 1., 0.5)).into()],
            );
            scene.insert_liquid_glass_with_fallback(
                glass(3, right, alpha),
                vec![quad(right, hsla(0., 0., 1., 0.5)).into()],
            );
            scene.finish();
            let native = scene.liquid_glass_regions.len() - 1;
            if knocked_out {
                assert_eq!(native, 2, "both tiles stay native glass");
                assert!(scene.quads.is_empty(), "no frost is painted");
            } else {
                assert_eq!(native, 0, "a shadow under the box mixes the coverage");
            }
            let left_order = scene
                .liquid_glass_regions
                .iter()
                .find(|region| region.id == 2)
                .map(|region| region.order);
            if let Some(order) = left_order {
                assert_eq!(scene.native_underlay(Some(order), left), expected);
            }
        }
    }

    #[test]
    fn glass_on_an_opaque_card_reads_the_card_colour_beneath_it() {
        let card = hsla(0., 0., 0.17, 1.);
        let card_bounds = bounds(0., 400.);
        let chip = bounds(40., 100.);
        let mut scene = Scene::default();
        scene.insert_primitive(quad(card_bounds, card));
        scene.insert_primitive(quad(chip, hsla(0., 0., 1., 0.)));
        scene.insert_liquid_glass(glass(1, chip, 0.5));
        let off_card = bounds(500., 100.);
        scene.insert_liquid_glass(glass(2, off_card, 0.5));
        scene.finish();
        let order = |id: u64| {
            scene
                .liquid_glass_regions
                .iter()
                .find(|region| region.id == id)
                .unwrap()
                .order
        };
        let (color, under) = scene.paint_beneath(order(1), chip).expect("the card");
        let expected = Rgba::from(card);
        assert!((color.r - expected.r).abs() < 1e-4 && (color.g - expected.g).abs() < 1e-4);
        assert_eq!(color.a, 1.);
        assert_eq!(under, card_bounds);
        assert_eq!(scene.paint_beneath(order(2), off_card), None);

        let mut tinted = Scene::default();
        tinted.insert_primitive(quad(card_bounds, card));
        tinted.insert_primitive(quad(bounds(20., 200.), hsla(0., 0., 1., 0.5)));
        tinted.insert_liquid_glass(glass(1, chip, 0.5));
        tinted.finish();
        let order = tinted.liquid_glass_regions[0].order;
        let (color, _) = tinted.paint_beneath(order, chip).expect("the card");
        let blended = Rgba::from(card).blend(Rgba::from(hsla(0., 0., 1., 0.5)));
        assert!((color.r - blended.r).abs() < 1e-4);

        let mut lifted = Scene::default();
        lifted.insert_primitive(quad(card_bounds, card));
        lifted.insert_liquid_glass(glass(1, bounds(0., 400.), 1.));
        lifted.insert_liquid_glass(glass(2, chip, 0.5));
        lifted.finish();
        let order = lifted
            .liquid_glass_regions
            .iter()
            .find(|region| region.id == 2)
            .unwrap()
            .order;
        assert_eq!(lifted.paint_beneath(order, chip), None);
    }

    #[test]
    fn a_fully_opaque_material_over_unknown_coverage_is_known_again() {
        let mut scene = Scene::default();
        scene.insert_liquid_glass(glass(1, bounds(0., 80.), 1.));
        scene.insert_liquid_glass(glass(2, bounds(60., 100.), 1.));
        scene.insert_liquid_glass(glass(3, bounds(60., 100.), 0.5));
        scene.finish();
        assert_eq!(underlay_of_last(&scene), Some(1.));
    }

    #[test]
    fn a_triangle_never_counts_as_covering_the_region_above_it() {
        let mut scene = Scene::default();
        let mut caret = glass(1, bounds(0., 400.), 1.);
        caret.triangle = Some([[0., 1.], [0.5, 0.], [1., 1.]]);
        scene.insert_liquid_glass(caret);
        scene.insert_liquid_glass(glass(2, bounds(0., 40.), 0.5));
        scene.finish();
        assert_eq!(
            underlay_of_last(&scene),
            None,
            "the corner above lies outside the triangle beneath it"
        );
    }

    #[test]
    fn coverage_beneath_is_exact_when_every_material_beneath_covers_the_region() {
        let mut scene = Scene::default();
        scene.insert_primitive(quad(bounds(0., 400.), hsla(0., 0., 0., 1.)));
        scene.insert_liquid_glass(glass(1, bounds(0., 400.), 0.4));
        scene.insert_liquid_glass(glass(2, bounds(100., 200.), 0.5));
        scene.finish();
        assert_eq!(underlay_of_last(&scene), Some(0.4));
    }

    #[test]
    fn coverage_beneath_is_unknown_for_a_material_that_partly_overlaps() {
        let mut scene = Scene::default();
        scene.insert_liquid_glass(glass(1, bounds(0., 80.), 1.));
        scene.insert_liquid_glass(glass(2, bounds(60., 100.), 0.5));
        scene.finish();
        assert_eq!(underlay_of_last(&scene), None);
    }

    #[test]
    fn opaque_paint_between_hides_the_materials_beneath_and_other_paint_mixes() {
        let mut scene = Scene::default();
        scene.insert_liquid_glass(glass(1, bounds(0., 80.), 1.));
        scene.insert_primitive(quad(bounds(0., 80.), hsla(0., 0., 0., 1.)));
        scene.insert_liquid_glass(glass(2, bounds(0., 80.), 0.5));
        scene.finish();
        assert_eq!(underlay_of_last(&scene), Some(0.));

        let mut scene = Scene::default();
        scene.insert_liquid_glass(glass(1, bounds(0., 80.), 1.));
        scene.insert_primitive(quad(bounds(10., 20.), hsla(0., 0., 0., 1.)));
        scene.insert_liquid_glass(glass(2, bounds(0., 80.), 0.5));
        scene.finish();
        assert_eq!(underlay_of_last(&scene), None);
    }

    #[test]
    fn paint_and_materials_beside_or_under_nothing_leave_the_coverage_alone() {
        let mut scene = Scene::default();
        scene.insert_primitive(quad(bounds(0., 30.), hsla(0., 0., 0., 0.5)));
        scene.insert_liquid_glass(glass(1, bounds(500., 80.), 1.));
        scene.insert_liquid_glass(glass(2, bounds(0., 80.), 0.5));
        scene.finish();
        assert_eq!(underlay_of_last(&scene), Some(0.));
    }

    #[test]
    fn a_rounded_material_covers_only_what_its_corners_leave() {
        let shape = bounds(0., 100.);
        let radii = Corners::all(ScaledPixels(20.));
        assert!(rounded_contains(
            shape,
            radii,
            Bounds {
                origin: point(ScaledPixels(10.), ScaledPixels(10.)),
                size: size(ScaledPixels(80.), ScaledPixels(80.)),
            }
        ));
        assert!(!rounded_contains(
            shape,
            radii,
            Bounds {
                origin: point(ScaledPixels(1.), ScaledPixels(1.)),
                size: size(ScaledPixels(98.), ScaledPixels(98.)),
            }
        ));
    }

    fn over_window_beneath_last(scene: &Scene, window_base: f32) -> Option<f32> {
        let region = scene.liquid_glass_regions.last().unwrap();
        scene.native_underlay_over(window_base, Some(region.order), region.visible_bounds())
    }

    #[test]
    fn a_bare_transparent_window_counts_as_native_beneath_its_glass() {
        let mut scene = Scene::default();
        scene.insert_liquid_glass(glass(1, bounds(60., 100.), 0.5));
        scene.finish();
        assert_eq!(underlay_of_last(&scene), Some(0.));
        assert_eq!(over_window_beneath_last(&scene, 0.), Some(0.));
        assert_eq!(over_window_beneath_last(&scene, 1.), Some(1.));
        assert_eq!(over_window_beneath_last(&scene, f32::NAN), Some(0.));
    }

    #[test]
    fn opaque_paint_over_a_transparent_window_hides_the_window_beneath_glass() {
        let mut scene = Scene::default();
        scene.insert_primitive(quad(bounds(0., 400.), hsla(0., 0., 0., 1.)));
        scene.insert_liquid_glass(glass(1, bounds(60., 100.), 0.5));
        scene.finish();
        assert_eq!(over_window_beneath_last(&scene, 1.), Some(0.));
        assert_eq!(
            over_window_beneath_last(&scene, 0.),
            underlay_of_last(&scene)
        );
    }

    #[test]
    fn a_window_base_of_zero_matches_native_underlay_everywhere() {
        let mut scene = Scene::default();
        scene.insert_liquid_glass(glass(1, bounds(0., 80.), 1.));
        scene.insert_primitive(quad(bounds(40., 60.), hsla(0., 0., 0., 0.4)));
        scene.insert_liquid_glass(glass(2, bounds(60., 100.), 0.5));
        scene.finish();
        assert_eq!(
            over_window_beneath_last(&scene, 0.),
            underlay_of_last(&scene)
        );
    }
}
