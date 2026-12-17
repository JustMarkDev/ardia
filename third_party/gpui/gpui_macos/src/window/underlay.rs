use gpui::{
    Bounds, Corners, DrawOrder, LiquidGlassRegion, PaintNativeView, Point, Rgba, ScaledPixels,
    Scene, VisualEffectRegion,
};

type Shown = (
    Bounds<ScaledPixels>,
    Option<(Bounds<ScaledPixels>, [[f32; 2]; 3])>,
);

fn shows((visible, triangle): &Shown, at: &Point<ScaledPixels>) -> bool {
    visible.contains(at)
        && triangle.is_none_or(|(bounds, corners)| gpui::triangle_contains(bounds, corners, *at))
}

pub(super) struct Underlay<'a> {
    scene: &'a Scene,
    layers: Vec<(DrawOrder, Shown, f32)>,
    window_base: f32,
}

impl<'a> Underlay<'a> {
    pub(super) fn for_layout(scene: &'a Scene, window_base: impl FnOnce() -> f32) -> Self {
        if scene
            .liquid_glass_regions
            .iter()
            .all(|region| region.alpha >= 1.)
            && scene
                .visual_effect_regions
                .iter()
                .all(|region| region.alpha >= 1.)
            && scene.attached_native_views().all(|view| view.opacity >= 1.)
        {
            return Self {
                scene,
                layers: Vec::new(),
                window_base: 0.,
            };
        }
        Self::over_window(scene, window_base())
    }

    pub(super) fn adjusted_glass(&self) -> Option<Vec<LiquidGlassRegion>> {
        (!self.layers.is_empty()).then(|| self.glass(&self.scene.liquid_glass_regions))
    }

    pub(super) fn adjusted_effects(&self) -> Option<Vec<VisualEffectRegion>> {
        (!self.layers.is_empty()).then(|| self.effects(&self.scene.visual_effect_regions))
    }

    pub(super) fn over_window(scene: &'a Scene, window_base: f32) -> Self {
        let mut layers = scene
            .attached_native_views()
            .map(|view| {
                (
                    view.order,
                    (view.bounds.intersect(&view.content_mask.bounds), None),
                    view.opacity,
                )
            })
            .chain(scene.visual_effect_regions.iter().map(|region| {
                (
                    region.order,
                    (
                        region.visible_bounds(),
                        region.triangle.map(|corners| (region.bounds, corners)),
                    ),
                    region.alpha,
                )
            }))
            .chain(scene.liquid_glass_regions.iter().map(|region| {
                (
                    region.order,
                    (
                        region.visible_bounds(),
                        region.triangle.map(|corners| (region.bounds, corners)),
                    ),
                    region.alpha,
                )
            }))
            .collect::<Vec<_>>();
        layers.sort_by_key(|(order, ..)| *order);
        Self {
            scene,
            layers,
            window_base: unit(window_base),
        }
    }

    pub(super) fn view_alpha(
        &self,
        order: DrawOrder,
        visible: Bounds<ScaledPixels>,
        alpha: f32,
    ) -> f32 {
        let alpha = unit(alpha);
        if alpha <= 0. || alpha >= 1. {
            return alpha;
        }
        let beneath = self
            .scene
            .native_underlay_over(self.window_base, Some(order), visible)
            .unwrap_or_else(|| self.centre_coverage(order, visible));
        (alpha / (alpha + beneath - alpha * beneath)).clamp(0., 1.)
    }

    fn centre_coverage(&self, order: DrawOrder, visible: Bounds<ScaledPixels>) -> f32 {
        let center = visible.center();
        let natives = self
            .layers
            .iter()
            .take_while(|(beneath, ..)| *beneath < order)
            .filter(|(_, shown, _)| shows(shown, &center));
        if self.window_base <= 0. {
            let kept = natives
                .map(|(.., opacity)| 1. - unit(*opacity))
                .product::<f32>();
            return 1. - kept;
        }
        let paint = self
            .scene
            .quads
            .iter()
            .filter(|quad| {
                quad.order <= order
                    && quad.content_mask.bounds.contains(&center)
                    && rounded_holds(quad.bounds, quad.corner_radii, center)
            })
            .filter_map(|quad| {
                let alpha = unit(quad.background.as_solid()?.a);
                (alpha > 0.).then_some((quad.order, false, alpha))
            });
        let mut steps = natives
            .map(|(beneath, _, opacity)| (*beneath, true, unit(*opacity)))
            .chain(paint)
            .collect::<Vec<_>>();
        steps.sort_by_key(|(beneath, native, _)| (*beneath, *native));
        steps
            .into_iter()
            .fold(self.window_base, |native_share, (_, native, alpha)| {
                if native {
                    alpha + native_share * (1. - alpha)
                } else {
                    native_share * (1. - alpha)
                }
            })
    }

    pub(super) fn glass(&self, regions: &[LiquidGlassRegion]) -> Vec<LiquidGlassRegion> {
        regions
            .iter()
            .map(|region| LiquidGlassRegion {
                alpha: self.view_alpha(region.order, region.visible_bounds(), region.alpha),
                ..*region
            })
            .collect()
    }

    pub(super) fn glass_backings(
        &self,
        regions: &[LiquidGlassRegion],
    ) -> Vec<(u64, Rgba, Bounds<ScaledPixels>)> {
        regions
            .iter()
            .filter_map(|region| {
                let (color, under) = self.scene.glass_backing(region)?;
                Some((region.id, color, under))
            })
            .collect()
    }

    pub(super) fn effects(&self, regions: &[VisualEffectRegion]) -> Vec<VisualEffectRegion> {
        regions
            .iter()
            .map(|region| VisualEffectRegion {
                alpha: self.view_alpha(region.order, region.visible_bounds(), region.alpha),
                ..region.clone()
            })
            .collect()
    }

    pub(super) fn native_view(&self, view: &PaintNativeView) -> PaintNativeView {
        PaintNativeView {
            opacity: self.view_alpha(
                view.order,
                view.bounds.intersect(&view.content_mask.bounds),
                view.opacity,
            ),
            ..*view
        }
    }
}

fn unit(value: f32) -> f32 {
    if value.is_nan() {
        1.
    } else {
        value.clamp(0., 1.)
    }
}

fn rounded_holds(
    shape: Bounds<ScaledPixels>,
    radii: Corners<ScaledPixels>,
    at: Point<ScaledPixels>,
) -> bool {
    if !shape.contains(&at) {
        return false;
    }
    let (left, top, right, bottom) = (
        shape.left().0,
        shape.top().0,
        shape.right().0,
        shape.bottom().0,
    );
    let (x, y) = (at.x.0, at.y.0);
    [
        (radii.top_left.0, left, top, 1., 1.),
        (radii.top_right.0, right, top, -1., 1.),
        (radii.bottom_right.0, right, bottom, -1., -1.),
        (radii.bottom_left.0, left, bottom, 1., -1.),
    ]
    .into_iter()
    .all(|(radius, corner_x, corner_y, toward_x, toward_y)| {
        let radius = radius.max(0.);
        let centre_x = corner_x + toward_x * radius;
        let centre_y = corner_y + toward_y * radius;
        let outside_x = (x - centre_x) * toward_x < 0.;
        let outside_y = (y - centre_y) * toward_y < 0.;
        !(outside_x && outside_y)
            || (x - centre_x).powi(2) + (y - centre_y).powi(2) <= radius * radius
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{
        BackdropAppearance, BorderStyle, ContentMask, Corners, Edges, HitboxId, LiquidGlassStyle,
        NativeViewId, Primitive, Quad, VisualEffectBlending, VisualEffectMaterial,
        VisualEffectState, hsla, point, size, transparent_black,
    };
    use std::collections::BTreeMap;

    #[derive(Clone, Copy)]
    enum Kind {
        Paint(f32),
        Glass(f32),
        Effect(f32),
        Page,
    }

    #[derive(Clone, Copy)]
    struct Item {
        label: u32,
        kind: Kind,
        left: f32,
        right: f32,
    }

    fn item(label: u32, kind: Kind, left: f32, right: f32) -> Item {
        Item {
            label,
            kind,
            left,
            right,
        }
    }

    fn bounds(left: f32, right: f32) -> Bounds<ScaledPixels> {
        Bounds {
            origin: point(ScaledPixels(left), ScaledPixels(0.)),
            size: size(ScaledPixels(right - left), ScaledPixels(100.)),
        }
    }

    fn everywhere() -> ContentMask<ScaledPixels> {
        ContentMask {
            bounds: bounds(-1000., 4000.),
        }
    }

    fn quad(label: u32, alpha: f32, at: Bounds<ScaledPixels>) -> Quad {
        Quad {
            order: 0,
            border_style: BorderStyle::Solid,
            bounds: at,
            content_mask: everywhere(),
            background: hsla(0., 0., 0.5, alpha).into(),
            border_color: hsla(label as f32 / 1000., 0., 0., alpha),
            corner_radii: Corners::default(),
            border_widths: Edges::default(),
        }
    }

    fn scene_of(items: &[Item]) -> Scene {
        let mut scene = Scene::default();
        for item in items {
            let at = bounds(item.left, item.right);
            let fallback = |alpha| vec![Primitive::Quad(quad(item.label, alpha, at))];
            match item.kind {
                Kind::Paint(alpha) => scene.insert_primitive(quad(item.label, alpha, at)),
                Kind::Glass(alpha) => scene.insert_liquid_glass_with_fallback(
                    LiquidGlassRegion {
                        id: item.label.into(),
                        order: 0,
                        bounds: at,
                        content_mask: everywhere().bounds,
                        corner_radius: ScaledPixels(0.),
                        tint: None,
                        style: LiquidGlassStyle::Regular,
                        group_id: None,
                        alpha,
                        triangle: None,
                    },
                    fallback(alpha),
                ),
                Kind::Effect(alpha) => scene.insert_visual_effect_with_fallback(
                    VisualEffectRegion {
                        id: item.label.into(),
                        order: 0,
                        bounds: at,
                        content_mask: everywhere().bounds,
                        continuous: false,
                        corner_radii: Corners::default(),
                        material: VisualEffectMaterial::Sidebar,
                        blending: VisualEffectBlending::WithinWindow,
                        state: VisualEffectState::Active,
                        emphasized: false,
                        appearance: BackdropAppearance::System,
                        layers: None,
                        alpha,
                        triangle: None,
                    },
                    fallback(alpha),
                ),
                Kind::Page => scene.insert_primitive(PaintNativeView::new(
                    NativeViewId::for_test(item.label.into()),
                    HitboxId::placeholder(),
                    at,
                    everywhere(),
                    transparent_black(),
                )),
            }
        }
        scene.finish();
        scene
    }

    fn over(shares: &mut BTreeMap<u32, f32>, label: u32, alpha: f32) {
        shares.values_mut().for_each(|share| *share *= 1. - alpha);
        *shares.entry(label).or_default() += alpha;
    }

    fn wanted(items: &[Item], x: f32) -> BTreeMap<u32, f32> {
        let mut shares = BTreeMap::new();
        for item in items.iter().filter(|item| item.left <= x && x < item.right) {
            let alpha = match item.kind {
                Kind::Paint(alpha) | Kind::Glass(alpha) | Kind::Effect(alpha) => alpha,
                Kind::Page => 1.,
            };
            over(&mut shares, item.label, alpha);
        }
        shares
    }

    fn shown(scene: &Scene, x: f32) -> BTreeMap<u32, f32> {
        let at = point(ScaledPixels(x), ScaledPixels(50.));
        let hit = |bounds: &Bounds<ScaledPixels>| {
            bounds.left() <= at.x && at.x < bounds.right() && bounds.contains(&at)
        };
        let mut metal = Vec::new();
        for quad in scene.quads.iter().filter(|quad| hit(&quad.bounds)) {
            let label = (quad.border_color.h * 1000.).round() as u32;
            metal.push(((quad.order, 0), Some(label), quad.border_color.a));
        }
        for view in scene.native_views.iter().filter(|view| hit(&view.bounds)) {
            metal.push(((view.order, 1), None, view.opacity));
        }
        metal.sort_by_key(|(order, ..)| *order);
        let mut painted = BTreeMap::new();
        for (_, label, alpha) in metal {
            match label {
                Some(label) => over(&mut painted, label, alpha),
                None => painted.values_mut().for_each(|share| *share *= 1. - alpha),
            }
        }
        let erased = 1. - painted.values().sum::<f32>();
        let underlay = Underlay::over_window(scene, 1.);
        let mut views = Vec::new();
        for region in underlay.glass(&scene.liquid_glass_regions) {
            views.push((
                region.order,
                region.id as u32,
                region.alpha,
                region.visible_bounds(),
            ));
        }
        for region in underlay.effects(&scene.visual_effect_regions) {
            views.push((
                region.order,
                region.id as u32,
                region.alpha,
                region.visible_bounds(),
            ));
        }
        for view in scene.attached_native_views() {
            let label = (0..100)
                .find(|label| view.id == NativeViewId::for_test(*label))
                .unwrap() as u32;
            let placed = underlay.native_view(view);
            views.push((view.order, label, placed.opacity, view.bounds));
        }
        views.sort_by_key(|(order, ..)| *order);
        let mut native = BTreeMap::new();
        for (_, label, alpha, _) in views.into_iter().filter(|view| hit(&view.3)) {
            over(&mut native, label, alpha);
        }
        for (label, share) in native {
            *painted.entry(label).or_default() += erased * share;
        }
        painted
    }

    fn assert_composites(items: &[Item], samples: &[f32]) {
        let scene = scene_of(items);
        for &x in samples {
            let (wanted, shown) = (wanted(items, x), shown(&scene, x));
            let labels = wanted.keys().chain(shown.keys()).collect::<Vec<_>>();
            for label in labels {
                let (want, got) = (
                    wanted.get(label).copied().unwrap_or(0.),
                    shown.get(label).copied().unwrap_or(0.),
                );
                assert!(
                    (want - got).abs() < 1e-4,
                    "at x={x} layer {label} shows {got}, not {want}: shown {shown:?}, wanted {wanted:?}"
                );
            }
        }
    }

    fn fades() -> [f32; 3] {
        [0.25, 0.5, 0.8]
    }

    #[test]
    fn a_single_fading_material_over_gpui_content_shows_at_its_alpha() {
        for alpha in fades() {
            for material in [Kind::Glass(alpha), Kind::Effect(alpha)] {
                assert_composites(
                    &[
                        item(1, Kind::Paint(1.), 0., 400.),
                        item(2, material, 100., 300.),
                    ],
                    &[50., 150., 299.],
                );
            }
        }
    }

    #[test]
    fn a_fading_material_over_an_opaque_page_shows_the_page_beneath() {
        for alpha in fades() {
            let items = [
                item(1, Kind::Paint(1.), 0., 400.),
                item(2, Kind::Page, 0., 400.),
                item(3, Kind::Glass(alpha), 100., 300.),
            ];
            assert_composites(&items, &[50., 150.]);
            let scene = scene_of(&items);
            assert_eq!(scene.liquid_glass_regions.len(), 1, "it stays native");
        }
    }

    #[test]
    fn fading_materials_side_by_side_and_stacked_inside_each_other_stay_native() {
        for alpha in fades() {
            let items = [
                item(1, Kind::Paint(1.), 0., 600.),
                item(2, Kind::Effect(alpha), 0., 400.),
                item(3, Kind::Glass(0.5), 100., 300.),
                item(4, Kind::Glass(alpha), 150., 250.),
                item(5, Kind::Effect(alpha), 450., 550.),
            ];
            assert_composites(&items, &[50., 120., 200., 280., 350., 500.]);
            let scene = scene_of(&items);
            assert_eq!(scene.liquid_glass_regions.len(), 2);
            assert_eq!(scene.visual_effect_regions.len(), 2);
        }
    }

    #[test]
    fn a_fading_material_partly_over_another_shows_both_at_their_shares() {
        let items = [
            item(1, Kind::Paint(1.), 0., 400.),
            item(2, Kind::Effect(1.), 0., 80.),
            item(3, Kind::Glass(0.5), 60., 160.),
        ];
        assert_composites(&items, &[30., 70., 120.]);
    }

    #[test]
    fn an_opaque_quad_between_two_materials_hides_the_lower_one() {
        for alpha in fades() {
            let items = [
                item(1, Kind::Paint(1.), 0., 400.),
                item(2, Kind::Effect(1.), 0., 80.),
                item(3, Kind::Paint(1.), 0., 80.),
                item(4, Kind::Glass(alpha), 0., 80.),
            ];
            assert_composites(&items, &[40.]);
            let scene = scene_of(&items);
            assert_eq!(scene.liquid_glass_regions.len(), 1, "it stays native");
        }
    }

    #[test]
    fn partial_paint_between_two_materials_composites_exactly() {
        let items = [
            item(1, Kind::Paint(1.), 0., 400.),
            item(2, Kind::Effect(1.), 0., 200.),
            item(3, Kind::Paint(0.6), 50., 80.),
            item(4, Kind::Glass(0.5), 0., 200.),
        ];
        assert_composites(&items, &[20., 60., 150.]);
    }

    #[test]
    fn opaque_materials_stay_native_whatever_lies_beneath() {
        let items = [
            item(1, Kind::Paint(1.), 0., 400.),
            item(2, Kind::Effect(0.5), 0., 80.),
            item(3, Kind::Glass(1.), 60., 160.),
        ];
        assert_composites(&items, &[30., 70., 120.]);
        assert_eq!(scene_of(&items).liquid_glass_regions.len(), 1);
    }

    fn placed_alpha(items: &[Item], window_base: f32) -> f32 {
        let scene = scene_of(items);
        let underlay = Underlay::over_window(&scene, window_base);
        let placed = underlay.glass(&scene.liquid_glass_regions);
        assert_eq!(placed.len(), 1, "it stays native");
        placed[0].alpha
    }

    #[test]
    fn fading_glass_over_a_bare_transparent_window_keeps_its_alpha() {
        for alpha in fades() {
            let items = [item(1, Kind::Glass(alpha), 100., 300.)];
            assert_composites(&items, &[150., 299.]);
            assert!((placed_alpha(&items, 1.) - alpha).abs() < 1e-6);
            assert!((placed_alpha(&items, 0.) - 1.).abs() < 1e-6);
        }
    }

    #[test]
    fn fading_glass_over_translucent_paint_on_a_bare_window_composites_exactly() {
        for alpha in fades() {
            for paint in [0.17, 0.8] {
                let items = [
                    item(1, Kind::Paint(paint), 90., 310.),
                    item(2, Kind::Glass(alpha), 100., 300.),
                ];
                assert_composites(&items, &[150., 200., 299.]);
                let shown = alpha / (1. - paint * (1. - alpha));
                assert!((placed_alpha(&items, 1.) - shown).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn fading_glass_over_opaque_paint_in_a_transparent_window_is_unchanged() {
        for alpha in fades() {
            let items = [
                item(1, Kind::Paint(1.), 0., 400.),
                item(2, Kind::Glass(alpha), 100., 300.),
            ];
            assert_eq!(placed_alpha(&items, 1.), placed_alpha(&items, 0.));
        }
    }

    #[test]
    fn a_rounded_quads_empty_corner_is_not_paint_beneath() {
        let shape = Bounds {
            origin: point(ScaledPixels(0.), ScaledPixels(0.)),
            size: size(ScaledPixels(100.), ScaledPixels(100.)),
        };
        let radii = Corners::all(ScaledPixels(40.));
        let at = |x: f32, y: f32| point(ScaledPixels(x), ScaledPixels(y));
        assert!(rounded_holds(shape, radii, at(50., 50.)));
        assert!(rounded_holds(shape, radii, at(50., 1.)));
        assert!(!rounded_holds(shape, radii, at(3., 3.)));
        assert!(!rounded_holds(shape, radii, at(97., 97.)));
        assert!(rounded_holds(shape, radii, at(20., 20.)));
        assert!(!rounded_holds(shape, radii, at(150., 50.)));
        assert!(rounded_holds(shape, Corners::default(), at(0.5, 0.5)));
    }
}
