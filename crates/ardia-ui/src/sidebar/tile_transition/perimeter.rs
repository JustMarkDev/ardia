use std::f32::consts::{FRAC_PI_2, PI};

use gpui::{
    BorderStyle, Bounds, Corners, Edges, FillOptions, FillRule, Hsla, PathBuilder, PathStyle,
    Pixels, Point, Window, transparent_black,
};

use super::paint::{Phase, TileEffect};

pub const RING_FEATHER: f32 = 0.08;
pub const BAND_FEATHER: f32 = 0.14;
const RING_STEPS: usize = 6;
const BAND_STEPS: usize = 4;
const BAND_LAYERS: usize = 5;
const BAND_PEAK: f32 = 0.6;
const CORNER_SEGMENTS: usize = 8;
const FACING_SAMPLES: usize = 256;
const REFINE_STEPS: usize = 40;
const CORE_FROM: f32 = 0.45;
const CORE_CURVE: f32 = 1.4;
const BAND_BASE: f32 = 4.0;
const BAND_GROWTH: f32 = 18.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline {
    pub width: f32,
    pub height: f32,
    pub radius: f32,
}

impl Outline {
    pub fn new(width: f32, height: f32, radius: f32) -> Self {
        let (width, height) = (width.max(0.0), height.max(0.0));
        Outline {
            width,
            height,
            radius: radius.clamp(0.0, width.min(height) * 0.5),
        }
    }

    pub fn inset(self, by: f32) -> Self {
        Outline::new(
            self.width - 2.0 * by,
            self.height - 2.0 * by,
            self.radius - by,
        )
    }

    fn flats(&self) -> (f32, f32) {
        (
            (self.width - 2.0 * self.radius).max(0.0),
            (self.height - 2.0 * self.radius).max(0.0),
        )
    }

    pub fn length(&self) -> f32 {
        let (flat_w, flat_h) = self.flats();
        2.0 * (flat_w + flat_h) + 2.0 * PI * self.radius
    }

    fn locate(&self, s: f32) -> ([f32; 2], [f32; 2]) {
        let (flat_w, flat_h) = self.flats();
        let r = self.radius;
        let quarter = FRAC_PI_2 * r;
        let (hw, hh) = (self.width * 0.5, self.height * 0.5);
        let corner = |cx: f32, cy: f32, start: f32, along: f32| {
            let angle = start + if r > 0.0 { along / r } else { 0.0 };
            let normal = [angle.cos(), angle.sin()];
            ([cx + normal[0] * r, cy + normal[1] * r], normal)
        };
        let mut d = s.rem_euclid(1.0) * self.length();
        if d < flat_w {
            return ([-hw + r + d, -hh], [0.0, -1.0]);
        }
        d -= flat_w;
        if d < quarter {
            return corner(hw - r, -hh + r, -FRAC_PI_2, d);
        }
        d -= quarter;
        if d < flat_h {
            return ([hw, -hh + r + d], [1.0, 0.0]);
        }
        d -= flat_h;
        if d < quarter {
            return corner(hw - r, hh - r, 0.0, d);
        }
        d -= quarter;
        if d < flat_w {
            return ([hw - r - d, hh], [0.0, 1.0]);
        }
        d -= flat_w;
        if d < quarter {
            return corner(-hw + r, hh - r, FRAC_PI_2, d);
        }
        d -= quarter;
        if d < flat_h {
            return ([-hw, hh - r - d], [-1.0, 0.0]);
        }
        d -= flat_h;
        corner(-hw + r, -hh + r, PI, d.min(quarter))
    }

    pub fn point(&self, s: f32) -> [f32; 2] {
        self.locate(s).0
    }

    pub fn inward(&self, s: f32, depth: f32) -> [f32; 2] {
        let deepest = self.width.min(self.height) * 0.5;
        let inner = self.inset(depth.clamp(0.0, deepest));
        let core = [
            (inner.width * 0.5 - inner.radius).max(0.0),
            (inner.height * 0.5 - inner.radius).max(0.0),
        ];
        let ([x, y], [nx, ny]) = self.locate(s);
        [
            x.clamp(-core[0], core[0]) + nx * inner.radius,
            y.clamp(-core[1], core[1]) + ny * inner.radius,
        ]
    }

    pub fn contains(&self, at: [f32; 2], slack: f32) -> bool {
        let (hw, hh) = (self.width * 0.5, self.height * 0.5);
        let core = [hw - self.radius, hh - self.radius];
        let [x, y] = [at[0].abs(), at[1].abs()];
        if x > hw + slack || y > hh + slack {
            return false;
        }
        let over = [(x - core[0]).max(0.0), (y - core[1]).max(0.0)];
        over[0].hypot(over[1]) <= self.radius + slack
    }

    pub fn knots(&self) -> Vec<f32> {
        let (flat_w, flat_h) = self.flats();
        let quarter = FRAC_PI_2 * self.radius;
        let length = self.length().max(f32::EPSILON);
        let mut at = 0.0;
        let mut knots = Vec::with_capacity(4 * (CORNER_SEGMENTS + 1));
        for flat in [flat_w, flat_h, flat_w, flat_h] {
            at += flat;
            for step in 0..=CORNER_SEGMENTS {
                knots.push((at + quarter * step as f32 / CORNER_SEGMENTS as f32) / length);
            }
            at += quarter;
        }
        knots
    }

    pub fn params(&self, span: [f32; 2]) -> Vec<f32> {
        let mut params = vec![span[0]];
        for lap in span[0].floor() as i32..=span[1].floor() as i32 {
            for knot in self.knots() {
                let s = lap as f32 + knot;
                if s > span[0] && s < span[1] {
                    params.push(s);
                }
            }
        }
        params.push(span[1]);
        params
    }

    pub fn facing(&self, toward: [f32; 2]) -> f32 {
        let score = |s: f32| {
            let [x, y] = self.point(s);
            (x * toward[0] + y * toward[1]) / x.hypot(y).max(f32::EPSILON)
        };
        let step = 1.0 / FACING_SAMPLES as f32;
        let coarse = (0..FACING_SAMPLES)
            .map(|i| i as f32 * step)
            .max_by(|a, b| score(*a).total_cmp(&score(*b)))
            .unwrap_or(0.0);
        let (mut lo, mut hi) = (coarse - step, coarse + step);
        for _ in 0..REFINE_STEPS {
            let (a, b) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
            if score(a) < score(b) {
                lo = a;
            } else {
                hi = b;
            }
        }
        ((lo + hi) * 0.5).rem_euclid(1.0)
    }
}

pub fn arc_distance(s: f32, origin: f32) -> f32 {
    let d = (s - origin).rem_euclid(1.0);
    d.min(1.0 - d) * 2.0
}

pub fn lit(distance: f32, reach: f32, feather: f32) -> f32 {
    ((reach - distance) / feather).clamp(0.0, 1.0)
}

pub fn ramp(targets: &[f32]) -> Vec<f32> {
    (0..targets.len())
        .map(|at| {
            let outer = targets.get(at + 1).copied().unwrap_or(0.0);
            if 1.0 - outer <= 1e-6 {
                return 0.0;
            }
            (1.0 - (1.0 - targets[at]) / (1.0 - outer)).clamp(0.0, 1.0)
        })
        .collect()
}

pub fn spans(
    origin: f32,
    reach: f32,
    feather: f32,
    steps: usize,
    alpha: f32,
) -> Vec<([f32; 2], f32)> {
    let solid = ((reach - feather) * 0.5).max(0.0);
    if solid >= 0.5 {
        return vec![([0.0, 1.0], alpha)];
    }
    let end = (reach * 0.5).min(0.5);
    let halves: Vec<f32> = (0..=steps)
        .map(|step| solid + (end - solid) * step as f32 / steps.max(1) as f32)
        .collect();
    let targets: Vec<f32> = (0..=steps)
        .map(|step| match step {
            0 => alpha,
            _ => alpha * lit(halves[step - 1] + halves[step], reach, feather),
        })
        .collect();
    halves
        .into_iter()
        .zip(ramp(&targets))
        .filter(|(half, layer)| *half > 0.0 && *layer > 0.0)
        .map(|(half, layer)| {
            let span = if half >= 0.5 {
                [0.0, 1.0]
            } else {
                [origin - half, origin + half]
            };
            (span, layer)
        })
        .collect()
}

impl TileEffect {
    pub fn origin(&self, outline: &Outline) -> f32 {
        match self.phase {
            Phase::Fill => outline.facing([-self.u[0], -self.u[1]]),
            Phase::Drain => outline.facing(self.u),
        }
    }

    pub fn reach(&self, feather: f32) -> f32 {
        if self.directional() {
            self.presence() * (1.0 + feather)
        } else {
            1.0 + feather
        }
    }

    pub fn ring_lit(&self, outline: &Outline, s: f32) -> f32 {
        if !self.directional() {
            return self.presence();
        }
        lit(
            arc_distance(s, self.origin(outline)),
            self.reach(RING_FEATHER),
            RING_FEATHER,
        )
    }

    pub fn core(&self) -> f32 {
        if !self.directional() {
            return 1.0;
        }
        ((self.presence() - CORE_FROM) / (1.0 - CORE_FROM))
            .clamp(0.0, 1.0)
            .powf(CORE_CURVE)
    }

    fn origin_on(&self, outline: &Outline) -> f32 {
        if self.directional() {
            self.origin(outline)
        } else {
            0.0
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Band {
    pub depth: f32,
    pub span: [f32; 2],
    pub color: Hsla,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub outline: Outline,
    pub width: f32,
    pub span: [f32; 2],
    pub color: Hsla,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub core: Hsla,
    pub bands: Vec<Band>,
    pub strokes: Vec<Stroke>,
}

pub fn plan(fx: &TileEffect, outline: Outline, unit: f32, fade: f32) -> Plan {
    let wash = fx.tint(fx.from.wash, fx.to.wash);
    let core = fx.core();
    let mut bands = Vec::new();
    let band = (1.0 - core) * fade;
    if fx.directional() && band > 0.001 {
        let thick = (BAND_BASE + BAND_GROWTH * fx.presence()) * unit;
        let origin = fx.origin_on(&outline);
        let depth: Vec<f32> = (0..BAND_LAYERS)
            .map(|layer| wash.a * BAND_PEAK * band * (1.0 - layer as f32 / BAND_LAYERS as f32))
            .collect();
        for (layer, alpha) in ramp(&depth).into_iter().enumerate() {
            let reach = fx.reach(BAND_FEATHER);
            for (span, shade) in spans(origin, reach, BAND_FEATHER, BAND_STEPS, alpha) {
                bands.push(Band {
                    depth: thick * (layer + 1) as f32 / BAND_LAYERS as f32,
                    span,
                    color: wash.alpha(shade),
                });
            }
        }
    }
    let mut strokes = Vec::new();
    let edges = [
        (fx.edge(|look| look.ring), 0.0),
        (fx.edge(|look| look.inner), 0.5),
    ];
    for (edge, inset) in edges {
        if let Some((from, to, width)) = edge {
            let width = width * unit;
            let traced = outline.inset(inset * unit + width * 0.5);
            let color = fx.tint(from, to);
            let reach = fx.reach(RING_FEATHER);
            let origin = fx.origin_on(&traced);
            for (span, shade) in spans(origin, reach, RING_FEATHER, RING_STEPS, color.a) {
                strokes.push(Stroke {
                    outline: traced,
                    width,
                    span,
                    color: color.alpha(shade),
                });
            }
        }
    }
    Plan {
        core: wash.opacity(core * fade),
        bands,
        strokes,
    }
}

pub fn band_polygon(outline: &Outline, band: &Band) -> (Vec<[f32; 2]>, Vec<[f32; 2]>) {
    let params = outline.params(band.span);
    let outer = params.iter().map(|s| outline.point(*s)).collect();
    let inner = params
        .iter()
        .rev()
        .map(|s| outline.inward(*s, band.depth))
        .collect();
    (outer, inner)
}

struct Canvas {
    center: [f32; 2],
}

impl Canvas {
    fn at(&self, [x, y]: [f32; 2]) -> Point<Pixels> {
        gpui::point(gpui::px(self.center[0] + x), gpui::px(self.center[1] + y))
    }

    fn band(&self, outline: &Outline, band: &Band, window: &mut Window) {
        if band.color.a <= 0.001 || band.span[1] <= band.span[0] {
            return;
        }
        let (outer, inner) = band_polygon(outline, band);
        let mut path = PathBuilder::fill();
        path.style = PathStyle::Fill(FillOptions {
            fill_rule: FillRule::NonZero,
        });
        let closed = band.span[1] - band.span[0] >= 1.0;
        let contour = |points: &[[f32; 2]], path: &mut PathBuilder| {
            if let Some(first) = points.first() {
                path.move_to(self.at(*first));
            }
            for point in &points[1..] {
                path.line_to(self.at(*point));
            }
        };
        if closed {
            contour(&outer, &mut path);
            path.close();
            contour(&inner, &mut path);
            path.close();
        } else {
            let ring: Vec<[f32; 2]> = outer.into_iter().chain(inner).collect();
            contour(&ring, &mut path);
            path.close();
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, band.color);
        }
    }

    fn stroke(&self, stroke: &Stroke, window: &mut Window) {
        if stroke.color.a <= 0.001 || stroke.span[1] <= stroke.span[0] || stroke.width <= 0.0 {
            return;
        }
        let params = stroke.outline.params(stroke.span);
        let mut path = PathBuilder::stroke(gpui::px(stroke.width));
        path.move_to(self.at(stroke.outline.point(params[0])));
        for s in &params[1..] {
            path.line_to(self.at(stroke.outline.point(*s)));
        }
        if stroke.span[1] - stroke.span[0] >= 1.0 {
            path.close();
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, stroke.color);
        }
    }
}

pub fn paint(fx: &TileEffect, bounds: Bounds<Pixels>, radius: f32, fade: f32, window: &mut Window) {
    let unit = f32::from(crate::scale::px(1.0));
    let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let canvas = Canvas {
        center: [
            f32::from(bounds.origin.x) + w * 0.5,
            f32::from(bounds.origin.y) + h * 0.5,
        ],
    };
    let outline = Outline::new(w, h, radius * unit);
    let plan = plan(fx, outline, unit, fade);
    if plan.core.a > 0.001 {
        window.paint_quad(gpui::quad(
            bounds,
            Corners::all(gpui::px(outline.radius)),
            plan.core,
            Edges::default(),
            transparent_black(),
            BorderStyle::Solid,
        ));
    }
    for band in &plan.bands {
        canvas.band(&outline, band, window);
    }
    for stroke in &plan.strokes {
        canvas.stroke(stroke, window);
    }
}
