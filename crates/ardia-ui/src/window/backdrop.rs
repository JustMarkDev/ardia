use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    BackdropGradient, BackdropGradients, BackdropLayerSpec, IntoElement, Pixels, Point,
    RenderImage, Rgba, Window,
};

use crate::primitives::theme_bridge::blend_backdrops;
use crate::window::backdrop_fallback::{FallbackBackdrop, GrainKey, GrainPaint, PanelFallback};
use crate::window::motion::Curve;

pub const CROSS_FADE: Duration = Duration::from_millis(ardia_theme::motion::PROFILE_SETTLE_MS);

const SWIPE_RASTER_LIMIT: usize = 32;

#[derive(Default)]
pub struct BackdropDriver {
    shown: Option<BackdropLayerSpec>,
    target: Option<BackdropLayerSpec>,
    fade: Option<(BackdropLayerSpec, BackdropGradients, Instant)>,
    lights: Option<Point<Pixels>>,
    size: Option<[f32; 4]>,
    gradients: BackdropGradients,
    gradients_shown: Option<BackdropGradients>,
    gradient_override: Option<BackdropGradients>,
    raster: Option<(FallbackRaster, Arc<RenderImage>)>,
    retired_swipe_rasters: Vec<Arc<RenderImage>>,
    grain: Option<(GrainKey, Arc<RenderImage>)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct FallbackRaster {
    backdrop: FallbackBackdrop,
    size: [u32; 2],
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp_rgba(a: Rgba, b: Rgba, t: f32) -> Rgba {
    Rgba {
        r: lerp(a.r, b.r, t),
        g: lerp(a.g, b.g, t),
        b: lerp(a.b, b.b, t),
        a: lerp(a.a, b.a, t),
    }
}

fn faded(gradient: &BackdropGradient, alpha: f32) -> BackdropGradient {
    BackdropGradient::new(
        gradient
            .colors()
            .iter()
            .zip(gradient.locations())
            .map(|(color, location)| {
                (
                    Rgba {
                        a: color.a * alpha,
                        ..*color
                    },
                    *location,
                )
            }),
        gradient.start_point(),
        gradient.end_point(),
    )
}

pub(crate) fn sample_gradient(gradient: &BackdropGradient, position: f32) -> Rgba {
    let stops = gradient.locations();
    let colors = gradient.colors();
    let upper = stops.partition_point(|&stop| stop < position);
    match upper {
        0 => colors.first().copied().unwrap_or_default(),
        i if i == stops.len() => colors[i - 1],
        i => {
            let start = stops[i - 1];
            let fraction = (position - start) / (stops[i] - start);
            lerp_rgba(colors[i - 1], colors[i], fraction)
        }
    }
}

fn is_uniform(gradient: &BackdropGradient) -> bool {
    gradient
        .colors()
        .windows(2)
        .all(|colors| colors[0] == colors[1])
}

fn gradient_axis(gradient: &BackdropGradient) -> [f32; 2] {
    let [start_x, start_y] = gradient.start_point();
    let [end_x, end_y] = gradient.end_point();
    [end_x - start_x, end_y - start_y]
}

fn align_gradient_axes(from: &mut BackdropGradient, to: &mut BackdropGradient) {
    let [from_x, from_y] = gradient_axis(from);
    let [to_x, to_y] = gradient_axis(to);
    if from_x * to_x + from_y * to_y >= 0.0 {
        return;
    }
    let reversed = if from.len() != to.len() && is_uniform(from) {
        from
    } else {
        to
    };
    *reversed = BackdropGradient::new(
        reversed
            .colors()
            .iter()
            .copied()
            .zip(reversed.locations())
            .rev()
            .map(|(color, location)| (color, 1.0 - location)),
        reversed.end_point(),
        reversed.start_point(),
    );
}

pub fn blend_gradient(
    from: Option<&BackdropGradient>,
    to: Option<&BackdropGradient>,
    t: f32,
) -> Option<BackdropGradient> {
    match (from, to) {
        (None, None) => None,
        (Some(from), None) => Some(faded(from, 1.0 - t)),
        (None, Some(to)) => Some(faded(to, t)),
        (Some(from), Some(to)) => {
            let (mut from, mut to) = (*from, *to);
            align_gradient_axes(&mut from, &mut to);
            Some(blend_aligned_gradients(&from, &to, t))
        }
    }
}

fn blend_aligned_gradients(
    from: &BackdropGradient,
    to: &BackdropGradient,
    t: f32,
) -> BackdropGradient {
    let different_stop_counts = from.len() != to.len();
    let (start, end) = if different_stop_counts && is_uniform(from) {
        (to.start_point(), to.end_point())
    } else if different_stop_counts && is_uniform(to) {
        (from.start_point(), from.end_point())
    } else {
        (
            std::array::from_fn(|i| lerp(from.start_point()[i], to.start_point()[i], t)),
            std::array::from_fn(|i| lerp(from.end_point()[i], to.end_point()[i], t)),
        )
    };
    if !different_stop_counts {
        BackdropGradient::new(
            from.colors()
                .iter()
                .zip(to.colors())
                .zip(from.locations().iter().zip(to.locations()))
                .map(|((a, b), (la, lb))| (lerp_rgba(*a, *b, t), lerp(*la, *lb, t))),
            start,
            end,
        )
    } else {
        let stops = if from.len() > to.len() { from } else { to }.locations();
        BackdropGradient::new(
            stops.iter().copied().map(|position| {
                (
                    lerp_rgba(
                        sample_gradient(from, position),
                        sample_gradient(to, position),
                        t,
                    ),
                    position,
                )
            }),
            start,
            end,
        )
    }
}

pub fn spec_gradient(spec: &BackdropLayerSpec, size: [f32; 2]) -> BackdropGradient {
    let (start, end) = crate::window::backdrop_fallback::spec_gradient_points(
        spec.gradient_angle,
        size[0],
        size[1],
    );
    BackdropGradient::new(
        [spec.top, spec.mid, spec.bottom]
            .into_iter()
            .zip(spec.gradient_stops),
        start,
        end,
    )
}

pub fn drawn_gradients(
    spec: &BackdropLayerSpec,
    gradients: &BackdropGradients,
    size: [f32; 2],
) -> BackdropGradients {
    match gradients.base {
        Some(_) => *gradients,
        None => BackdropGradients {
            base: Some(spec_gradient(spec, size)),
            ..*gradients
        },
    }
}

fn recolored(gradient: &BackdropGradient, recolor: impl Fn(Rgba) -> Rgba) -> BackdropGradient {
    BackdropGradient::new(
        gradient
            .colors()
            .iter()
            .zip(gradient.locations())
            .map(|(color, location)| (recolor(*color), *location)),
        gradient.start_point(),
        gradient.end_point(),
    )
}

fn premultiplied(gradient: &BackdropGradient, group: f32) -> BackdropGradient {
    recolored(gradient, |color| {
        let a = color.a * group;
        Rgba {
            r: color.r * a,
            g: color.g * a,
            b: color.b * a,
            a,
        }
    })
}

fn blend_premultiplied(
    from: Option<(&BackdropGradient, f32)>,
    to: Option<(&BackdropGradient, f32)>,
    t: f32,
    group: f32,
) -> Option<BackdropGradient> {
    let absent = |gradient: &BackdropGradient| (recolored(gradient, |c| Rgba { a: 0.0, ..c }), 0.0);
    let ((mut from, from_opacity), (mut to, to_opacity)) = match (from, to) {
        (None, None) => return None,
        (Some((from, opacity)), None) => ((*from, opacity), absent(from)),
        (None, Some((to, opacity))) => (absent(to), (*to, opacity)),
        (Some((from, f)), Some((to, o))) => ((*from, f), (*to, o)),
    };
    align_gradient_axes(&mut from, &mut to);
    let hue = blend_aligned_gradients(&from, &to, t);
    let weight = blend_aligned_gradients(
        &premultiplied(&from, from_opacity),
        &premultiplied(&to, to_opacity),
        t,
    );
    Some(BackdropGradient::new(
        hue.colors()
            .iter()
            .zip(weight.colors())
            .zip(hue.locations())
            .map(|((hue, weight), location)| {
                let color = if weight.a > f32::EPSILON && group > 0.0 {
                    Rgba {
                        r: weight.r / weight.a,
                        g: weight.g / weight.a,
                        b: weight.b / weight.a,
                        a: (weight.a / group).min(1.0),
                    }
                } else {
                    Rgba { a: 0.0, ..*hue }
                };
                (color, *location)
            }),
        hue.start_point(),
        hue.end_point(),
    ))
}

fn display_p3(color: Rgba) -> Rgba {
    use ardia_theme::color::RgbaColor;

    crate::primitives::theme_bridge::rgba(
        RgbaColor::new(color.r, color.g, color.b, color.a).srgb_to_display_p3(),
    )
}

fn look_in_display_p3(
    (spec, gradients): (&BackdropLayerSpec, &BackdropGradients),
) -> (BackdropLayerSpec, BackdropGradients) {
    if spec.display_p3 {
        return (*spec, *gradients);
    }
    (
        BackdropLayerSpec {
            top: display_p3(spec.top),
            mid: display_p3(spec.mid),
            bottom: display_p3(spec.bottom),
            display_p3: true,
            ..*spec
        },
        BackdropGradients {
            base: gradients.base.as_ref().map(|g| recolored(g, display_p3)),
            overlay: gradients.overlay.as_ref().map(|g| recolored(g, display_p3)),
            opacity: gradients.opacity,
        },
    )
}

pub fn blend_looks(
    from: (&BackdropLayerSpec, &BackdropGradients),
    to: (&BackdropLayerSpec, &BackdropGradients),
    t: f32,
    size: [f32; 2],
    color_managed: bool,
) -> (BackdropLayerSpec, BackdropGradients) {
    if t <= 0.0 {
        return (*from.0, *from.1);
    }
    if t >= 1.0 {
        return (*to.0, *to.1);
    }
    let (from, to) = if color_managed && from.0.display_p3 != to.0.display_p3 {
        (look_in_display_p3(from), look_in_display_p3(to))
    } else {
        ((*from.0, *from.1), (*to.0, *to.1))
    };
    (
        blend_backdrops(&from.0, &to.0, t),
        blend_look_gradients((&from.0, &from.1), (&to.0, &to.1), t, size),
    )
}

fn blend_look_gradients(
    from: (&BackdropLayerSpec, &BackdropGradients),
    to: (&BackdropLayerSpec, &BackdropGradients),
    t: f32,
    size: [f32; 2],
) -> BackdropGradients {
    if from.1.base.is_some() == to.1.base.is_some() {
        return blend_gradients(from.1, to.1, t);
    }
    let from = drawn_gradients(from.0, from.1, size);
    let to = drawn_gradients(to.0, to.1, size);
    let opacity = lerp(from.opacity, to.opacity, t);
    BackdropGradients {
        base: blend_premultiplied(
            from.base.as_ref().map(|g| (g, from.opacity)),
            to.base.as_ref().map(|g| (g, to.opacity)),
            t,
            opacity,
        ),
        overlay: blend_premultiplied(
            from.overlay.as_ref().map(|g| (g, from.opacity)),
            to.overlay.as_ref().map(|g| (g, to.opacity)),
            t,
            opacity,
        ),
        opacity,
    }
}

pub fn blend_gradients(
    from: &BackdropGradients,
    to: &BackdropGradients,
    t: f32,
) -> BackdropGradients {
    let t = t.clamp(0.0, 1.0);
    BackdropGradients {
        base: blend_gradient(from.base.as_ref(), to.base.as_ref(), t),
        overlay: blend_gradient(from.overlay.as_ref(), to.overlay.as_ref(), t),
        opacity: lerp(from.opacity, to.opacity, t),
    }
}

impl BackdropDriver {
    pub fn target(&self) -> Option<&BackdropLayerSpec> {
        self.target.as_ref()
    }

    pub fn shown(&self) -> Option<&BackdropLayerSpec> {
        self.shown.as_ref()
    }

    pub fn aim(&mut self, spec: BackdropLayerSpec, cross_fade: bool, now: Instant) {
        if self.target == Some(spec) {
            return;
        }
        self.fade = match (cross_fade, self.shown) {
            (true, Some(shown)) => {
                Some((shown, self.gradients_shown.unwrap_or(self.gradients), now))
            }
            _ => None,
        };
        self.target = Some(spec);
    }

    pub fn retarget(&mut self, spec: BackdropLayerSpec) {
        self.target = Some(spec);
    }

    pub fn aim_gradients(&mut self, gradients: BackdropGradients) {
        self.gradients = gradients;
    }

    pub fn override_gradients(&mut self, gradients: Option<BackdropGradients>) {
        self.gradient_override = gradients;
    }

    pub fn gradients_overridden(&self) -> bool {
        self.gradient_override.is_some()
    }

    pub fn gradients(&self) -> BackdropGradients {
        self.gradients
    }

    #[cfg(test)]
    pub fn gradients_shown(&self) -> Option<BackdropGradients> {
        self.gradients_shown
    }

    pub fn fit(&mut self, look: &crate::look::Look, window: &Window) {
        let viewport = window.viewport_size();
        let size = [f32::from(viewport.width), f32::from(viewport.height)];
        let frame = [size[0], size[1], size[0] / 2.0, size[1] / 2.0];
        if self.size != Some(frame) {
            let spec = look.backdrop_in(
                crate::window::looks_active(window),
                size,
                [frame[2], frame[3]],
            );
            self.resize(frame, spec);
        }
        self.aim_gradients(look.backdrop_gradients(size));
    }

    pub fn size(&self) -> Option<[f32; 4]> {
        self.size
    }

    fn frame_size(&self) -> [f32; 2] {
        self.size.map_or(
            crate::primitives::theme_bridge::NOMINAL_BACKDROP_SIZE,
            |[width, height, _, _]| [width, height],
        )
    }

    pub fn resize(&mut self, size: [f32; 4], spec: BackdropLayerSpec) {
        self.size = Some(size);
        self.target = Some(spec);
    }

    pub fn apply(&mut self, window: &mut Window, now: Instant) -> bool {
        let Some(target) = self.target else {
            return false;
        };
        let ((spec, gradients), running) = match self.fade {
            Some((from, from_gradients, start)) => {
                let t =
                    now.saturating_duration_since(start).as_secs_f32() / CROSS_FADE.as_secs_f32();
                if t >= 1.0 {
                    self.fade = None;
                    ((target, self.gradients), false)
                } else {
                    (
                        blend_looks(
                            (&from, &from_gradients),
                            (&target, &self.gradients),
                            Curve::EaseOut.apply(t),
                            self.frame_size(),
                            window.composites_visual_effects(),
                        ),
                        true,
                    )
                }
            }
            None => ((target, self.gradients), false),
        };
        let gradients = self.gradient_override.unwrap_or(gradients);
        let layer_changed = self.shown != Some(spec);
        let gradients_changed = self.gradients_shown != Some(gradients);
        match (layer_changed, gradients_changed) {
            (true, true) => window.set_backdrop_with_gradients(Some(spec), gradients),
            (true, false) => window.set_backdrop_layer(Some(spec)),
            (false, true) => window.set_backdrop_gradients(gradients),
            (false, false) => {}
        }
        self.shown = Some(spec);
        self.gradients_shown = Some(gradients);
        running
    }

    pub fn place_lights(&mut self, origin: Point<Pixels>, window: &mut Window) {
        if self.lights != Some(origin) {
            window.set_traffic_light_origin(origin);
            self.lights = Some(origin);
        }
    }

    pub fn place_frame_lights(&mut self, origin: Point<Pixels>, alpha: f32, window: &mut Window) {
        window.set_frame_traffic_lights(origin, alpha);
        self.lights = Some(origin);
    }

    pub fn lights(&self) -> Option<Point<Pixels>> {
        self.lights
    }

    pub fn fallback_backdrop(&self, window: &Window) -> Option<FallbackBackdrop> {
        if window.composites_visual_effects() {
            return None;
        }
        Some(FallbackBackdrop {
            spec: self.shown.or(self.target)?,
            gradients: self.gradients_shown.unwrap_or(self.gradients),
            active: crate::window::looks_active(window),
        })
    }

    pub fn fallback_image(&self) -> Option<&Arc<RenderImage>> {
        self.raster.as_ref().map(|(_, image)| image)
    }

    pub fn fallback_grain(&self) -> Option<(GrainKey, &Arc<RenderImage>)> {
        self.grain.as_ref().map(|(key, image)| (*key, image))
    }

    pub fn panel_fallback(&self, window: &Window) -> Option<PanelFallback> {
        let backdrop = self.fallback_backdrop(window)?;
        let image = Arc::clone(self.fallback_image()?);
        let wanted = backdrop.grain_key(window.scale_factor());
        let grain = self
            .grain
            .as_ref()
            .filter(|(key, _)| Some(*key) == wanted)
            .map(|(key, image)| GrainPaint {
                image: Arc::clone(image),
                points: key.texture.points(),
                opacity: backdrop.grain_opacity(),
            });
        Some(PanelFallback { image, grain })
    }

    pub fn fallback(&mut self, window: &mut Window) -> Option<impl IntoElement + use<>> {
        let backdrop = self.fallback_backdrop(window);
        if self.gradient_override.is_none() || backdrop.is_none() {
            self.flush_swipe_rasters(window);
        }
        let Some(backdrop) = backdrop else {
            self.retire_raster(None, window);
            self.retire_grain(None, window);
            return None;
        };
        let viewport = window.viewport_size();
        let size = [f32::from(viewport.width), f32::from(viewport.height)]
            .map(|side| side.round().max(1.0));
        let key = FallbackRaster {
            backdrop,
            size: size.map(|side| side as u32),
        };
        let image = match &self.raster {
            Some((shown, image)) if *shown == key => Arc::clone(image),
            _ => {
                let image = backdrop.image(size);
                self.retire_raster(Some((key, Arc::clone(&image))), window);
                image
            }
        };
        let grain = self.grain_paint(&backdrop, window);
        Some(crate::window::backdrop_fallback::element(image, grain))
    }

    fn grain_paint(
        &mut self,
        backdrop: &FallbackBackdrop,
        window: &mut Window,
    ) -> Option<GrainPaint> {
        let Some(key) = backdrop.grain_key(window.scale_factor()) else {
            self.retire_grain(None, window);
            return None;
        };
        let image = match &self.grain {
            Some((shown, image)) if *shown == key => Arc::clone(image),
            _ => {
                let image = crate::window::backdrop_fallback::grain_image(key);
                self.retire_grain(Some((key, Arc::clone(&image))), window);
                image
            }
        };
        Some(GrainPaint {
            image,
            points: key.texture.points(),
            opacity: backdrop.grain_opacity(),
        })
    }

    fn retire_raster(
        &mut self,
        next: Option<(FallbackRaster, Arc<RenderImage>)>,
        window: &mut Window,
    ) {
        let Some((_, stale)) = std::mem::replace(&mut self.raster, next) else {
            return;
        };
        if self.gradient_override.is_some() && self.raster.is_some() {
            self.retired_swipe_rasters.push(stale);
            if self.retired_swipe_rasters.len() == SWIPE_RASTER_LIMIT {
                self.flush_swipe_rasters(window);
            }
        } else {
            drop_next_frame([stale], window);
        }
    }

    fn flush_swipe_rasters(&mut self, window: &mut Window) {
        if !self.retired_swipe_rasters.is_empty() {
            drop_next_frame(std::mem::take(&mut self.retired_swipe_rasters), window);
        }
    }

    fn retire_grain(&mut self, next: Option<(GrainKey, Arc<RenderImage>)>, window: &mut Window) {
        let Some((_, stale)) = std::mem::replace(&mut self.grain, next) else {
            return;
        };
        drop_next_frame([stale], window);
    }
}

fn drop_next_frame(
    stale: impl IntoIterator<Item = Arc<RenderImage>> + 'static,
    window: &mut Window,
) {
    window.on_next_frame(move |window, _| {
        for image in stale {
            if let Err(error) = window.drop_image(image) {
                log::warn!("the old window backdrop could not be freed: {error:#}");
            }
        }
    });
}

#[cfg(test)]
mod gradient_tests {
    use super::*;

    fn stop(color: f32) -> BackdropGradient {
        BackdropGradient::even(
            &[
                Rgba {
                    r: color,
                    g: color,
                    b: color,
                    a: 1.0,
                },
                Rgba {
                    r: color,
                    g: 0.0,
                    b: 0.0,
                    a: 1.0,
                },
            ],
            [0.0, 0.0],
            [10.0, 10.0],
        )
    }

    #[test]
    fn gradients_blend_stop_by_stop() {
        let mixed = blend_gradient(Some(&stop(0.0)), Some(&stop(1.0)), 0.25).expect("both");
        assert!((mixed.colors()[0].r - 0.25).abs() < 1e-5);
        assert_eq!(mixed.len(), 2);
    }

    #[test]
    fn different_stop_counts_keep_their_color_at_the_midpoint() {
        let solid = stop(0.4).colors()[0];
        let from = BackdropGradient::even(&[solid, solid], [10.0, 10.0], [0.0, 0.0]);
        let to = BackdropGradient::even(
            &[
                stop(0.2).colors()[0],
                stop(0.6).colors()[0],
                stop(0.8).colors()[0],
            ],
            [0.0, 0.0],
            [10.0, 10.0],
        );
        let mixed = blend_gradient(Some(&from), Some(&to), 0.5).expect("both");
        assert_eq!(mixed.len(), to.len());
        assert_eq!(mixed.start_point(), to.start_point());
        assert_eq!(mixed.end_point(), to.end_point());
        assert!(mixed.colors().iter().all(|color| color.a == 1.0));
        assert!((mixed.colors()[1].r - 0.5).abs() < 1e-5);
    }

    #[test]
    fn the_same_gradient_on_a_reversed_axis_keeps_its_uneven_stops() {
        let stops = [
            (stop(0.2).colors()[0], 0.0),
            (stop(0.5).colors()[0], 0.25),
            (stop(0.9).colors()[0], 1.0),
        ];
        let reversed = [(stops[2].0, 0.0), (stops[1].0, 0.75), (stops[0].0, 1.0)];
        for (start, end) in [
            ([0.5, 0.0], [0.5, 1.0]),
            ([0.0, 0.5], [1.0, 0.5]),
            ([0.0, 0.0], [1.0, 1.0]),
            ([1.0, 0.0], [0.0, 1.0]),
        ] {
            let from = BackdropGradient::new(stops, start, end);
            let to = BackdropGradient::new(reversed, end, start);
            assert_eq!(blend_gradient(Some(&from), Some(&to), 0.5), Some(from));
            assert_eq!(blend_gradient(Some(&to), Some(&from), 0.5), Some(to));
        }
    }

    #[test]
    fn a_gradient_fades_out_toward_a_plain_backdrop() {
        let out = blend_gradient(Some(&stop(1.0)), None, 0.75).expect("from");
        assert!((out.colors()[0].a - 0.25).abs() < 1e-5);
        let incoming = blend_gradient(None, Some(&stop(1.0)), 0.4).expect("to");
        assert!((incoming.colors()[0].a - 0.4).abs() < 1e-5);
        assert!(blend_gradient(None, None, 0.5).is_none());
    }

    const WINDOW: [f32; 2] = [1512.0, 982.0];

    fn look(treatment: &ardia_theme::WindowTreatment) -> (BackdropLayerSpec, BackdropGradients) {
        (
            crate::primitives::theme_bridge::backdrop_spec_sized(
                treatment,
                true,
                WINDOW,
                [WINDOW[0] / 2.0, WINDOW[1] / 2.0],
            ),
            crate::primitives::theme_bridge::backdrop_gradients(treatment, WINDOW),
        )
    }

    fn inbuilt(color: ardia_theme::ProfileColor, dark: bool) -> ardia_theme::WindowTreatment {
        ardia_theme::Theme::preset(ardia_theme::ThemeFamily::Preset(color), dark).treatment()
    }

    fn custom(dark: bool, colors: [[f32; 3]; 3], angle: f32) -> ardia_theme::WindowTreatment {
        let mut treatment = inbuilt(ardia_theme::ProfileColor::Plum, dark);
        treatment.custom = Some(ardia_theme::CustomBackdrop {
            colors: colors
                .iter()
                .map(|[r, g, b]| ardia_theme::RgbaColor::new(*r, *g, *b, 1.0))
                .collect(),
            opacity: 0.72,
            base_alpha: 0.2,
            grain: 0.64,
            texture: ardia_theme::ThemeTexture::Grain,
            appearance: ardia_theme::ThemeMode::Auto,
            angle,
        });
        treatment
    }

    fn lightness(color: Rgba) -> f32 {
        0.2126 * color.r + 0.7152 * color.g + 0.0722 * color.b
    }

    fn lightness_of(look: &(BackdropLayerSpec, BackdropGradients), at: [f32; 2]) -> f32 {
        lightness(
            FallbackBackdrop {
                spec: look.0,
                gradients: look.1,
                active: true,
            }
            .color_at(at, WINDOW),
        )
    }

    fn shown_at(
        from: &(BackdropLayerSpec, BackdropGradients),
        to: &(BackdropLayerSpec, BackdropGradients),
        t: f32,
        at: [f32; 2],
    ) -> f32 {
        lightness_of(
            &blend_looks((&from.0, &from.1), (&to.0, &to.1), t, WINDOW, false),
            at,
        )
    }

    fn assert_smooth(
        name: &str,
        from: &(BackdropLayerSpec, BackdropGradients),
        to: &(BackdropLayerSpec, BackdropGradients),
    ) {
        const STEPS: usize = 120;
        const GRID: usize = 16;
        assert_eq!(
            blend_looks((&from.0, &from.1), (&to.0, &to.1), 0.0, WINDOW, false),
            *from,
            "{name}: starts on its own gradients"
        );
        assert_eq!(
            blend_looks((&from.0, &from.1), (&to.0, &to.1), 1.0, WINDOW, false),
            *to,
            "{name}: settles on its own gradients"
        );
        let (darkest, brightest) = (0..=GRID)
            .flat_map(|x| (0..=GRID).map(move |y| (x, y)))
            .map(|(x, y)| {
                [
                    WINDOW[0] * x as f32 / GRID as f32,
                    WINDOW[1] * y as f32 / GRID as f32,
                ]
            })
            .flat_map(|at| [lightness_of(from, at), lightness_of(to, at)])
            .fold((f32::MAX, f32::MIN), |(low, high), now| {
                (low.min(now), high.max(now))
            });
        for at in [
            [160.0, 120.0],
            [160.0, 860.0],
            [756.0, 491.0],
            [1400.0, 900.0],
        ] {
            let (start, end) = (lightness_of(from, at), lightness_of(to, at));
            let (low, high) = (start.min(end), start.max(end));
            let mut previous = start;
            for step in 1..=STEPS {
                let t = step as f32 / STEPS as f32;
                let now = shown_at(from, to, t, at);
                assert!(
                    now >= darkest - 0.005 && now <= brightest + 0.005,
                    "{name} {at:?} t={t}: lightness {now} leaves both looks' {darkest}..{brightest}"
                );
                assert!(
                    (now - previous).abs() <= (high - low) * 4.0 / STEPS as f32 + 0.004,
                    "{name} {at:?} t={t}: lightness jumps {previous} -> {now}"
                );
                previous = now;
            }
        }
    }

    #[test]
    fn switching_between_inbuilt_and_custom_themes_never_dips_or_snaps() {
        use ardia_theme::ProfileColor::{Blue, Green, Plum};
        let plum = [[0.47, 0.22, 0.45], [0.33, 0.17, 0.36], [0.6, 0.35, 0.55]];
        let teal = [[0.1, 0.45, 0.42], [0.2, 0.3, 0.5], [0.05, 0.2, 0.3]];
        for dark in [true, false] {
            let green = look(&inbuilt(Green, dark));
            let blue = look(&inbuilt(Blue, dark));
            let inbuilt_plum = look(&inbuilt(Plum, dark));
            let custom_plum = look(&custom(dark, plum, 135.0));
            let custom_teal = look(&custom(dark, teal, 135.0));
            assert!(green.1.base.is_none() && custom_plum.1.base.is_some());
            for (name, from, to) in [
                ("inbuilt -> custom", &green, &custom_plum),
                ("custom -> inbuilt", &custom_plum, &green),
                ("inbuilt plum -> custom plum", &inbuilt_plum, &custom_plum),
                ("custom -> custom", &custom_plum, &custom_teal),
                ("inbuilt -> inbuilt", &green, &blue),
            ] {
                assert_smooth(&format!("{name} dark={dark}"), from, to);
            }
        }
    }

    #[test]
    fn opposite_profile_theme_angles_keep_a_full_gradient_throughout_the_fade() {
        let axis_length = |gradient: BackdropGradient| {
            let [x, y] = gradient_axis(&gradient);
            x.hypot(y)
        };
        let plum = [[0.47, 0.22, 0.45], [0.33, 0.17, 0.36], [0.6, 0.35, 0.55]];
        let teal = [[0.1, 0.45, 0.42], [0.2, 0.3, 0.5], [0.05, 0.2, 0.3]];
        for dark in [true, false] {
            let preset = look(&inbuilt(ardia_theme::ProfileColor::Green, dark));
            let custom_up = look(&custom(dark, plum, 0.0));
            let custom_down = look(&custom(dark, teal, 180.0));
            for (name, from, to) in [
                ("preset -> custom", &preset, &custom_up),
                ("custom -> preset", &custom_up, &preset),
                ("custom 0° -> 180°", &custom_up, &custom_down),
                ("custom 180° -> 0°", &custom_down, &custom_up),
            ] {
                let endpoint_reach = |look: &(BackdropLayerSpec, BackdropGradients)| {
                    axis_length(drawn_gradients(&look.0, &look.1, WINDOW).base.unwrap())
                };
                let min_reach = endpoint_reach(from).min(endpoint_reach(to));
                for step in 1..120 {
                    let t = step as f32 / 120.0;
                    let (_, blend) =
                        blend_looks((&from.0, &from.1), (&to.0, &to.1), t, WINDOW, false);
                    assert!(
                        axis_length(blend.base.unwrap()) >= min_reach - 1e-5,
                        "{name} dark={dark} t={t}: the gradient axis shrank below both endpoints"
                    );
                }
                assert_smooth(&format!("{name} dark={dark}"), from, to);
            }
        }
    }

    #[test]
    fn a_mixed_native_gradient_preserves_each_endpoints_color_space() {
        let preset = look(&inbuilt(ardia_theme::ProfileColor::Green, true));
        let custom = look(&custom(true, [[0.6, 0.15, 0.45]; 3], 135.0));
        let (_, custom_p3) = look_in_display_p3((&custom.0, &custom.1));
        let expected = custom_p3.base.unwrap().colors()[0];
        assert_ne!(expected, custom.1.base.unwrap().colors()[0]);

        for (from, to, t) in [(&preset, &custom, 0.9999), (&custom, &preset, 0.0001)] {
            let (spec, gradients) =
                blend_looks((&from.0, &from.1), (&to.0, &to.1), t, WINDOW, true);
            assert!(spec.display_p3);
            let actual = gradients.base.unwrap().colors()[0];
            assert!((actual.r - expected.r).abs() < 0.001);
            assert!((actual.g - expected.g).abs() < 0.001);
            assert!((actual.b - expected.b).abs() < 0.001);
        }
    }
}
