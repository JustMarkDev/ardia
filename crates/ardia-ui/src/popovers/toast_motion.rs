use gpui::{Bounds, Hsla, PathBuilder, Pixels, Point, Window, point, px};

use crate::primitives::icons::{GlyphPiece, PlacedGlyph};

use crate::primitives::tokens::{Curve, duration, ease, opacity};

pub const ARRIVE_MS: f32 = duration::ms(duration::SLOW);
pub const ARRIVE_FADE_MS: f32 = duration::ms(duration::FAST);
pub const ARRIVE_DROP: f32 = 22.0;
pub const LEAVE_MS: i64 = duration::FAST.as_millis() as i64;
pub const LEAVE_RISE: f32 = 22.0;

pub const COPIED_CIRCLE_AT: f32 = 180.0;
pub const COPIED_CIRCLE_MS: f32 = duration::ms(duration::BASE);
pub const COPIED_DOTS_AT: f32 = 380.0;
pub const COPIED_DOTS_MS: f32 = duration::ms(duration::MEDIUM);
pub const COPIED_CHECK_AT: f32 = 420.0;
pub const COPIED_CHECK_MS: f32 = duration::ms(duration::MEDIUM);
pub const COPIED_DOTS: usize = 8;
pub const COPIED_SETTLED: f32 = 640.0;

pub const NEW_TAB_OUTLINE_AT: f32 = 80.0;
pub const NEW_TAB_OUTLINE_MS: f32 = duration::ms(duration::SLOW);
pub const NEW_TAB_BADGE_AT: f32 = 430.0;
pub const NEW_TAB_BADGE_MS: f32 = duration::ms(duration::MICRO);
pub const NEW_TAB_SPARKLES: usize = 7;
pub const NEW_TAB_SPARKLE_MS: f32 = duration::ms(duration::SLOWER);
pub const NEW_TAB_SETTLED: f32 = NEW_TAB_BADGE_AT + NEW_TAB_BADGE_MS + NEW_TAB_SPARKLE_MS;

pub const IDEA_BULB_AT: f32 = 60.0;
pub const IDEA_BULB_MS: f32 = duration::ms(duration::MEDIUM);
pub const IDEA_BULB_FROM: f32 = 0.6;
pub const IDEA_DIM: f32 = opacity::DIMMED;
pub const IDEA_LIGHT_AT: f32 = 300.0;
pub const IDEA_LIGHT_MS: f32 = duration::ms(duration::FAST);
pub const IDEA_RAYS: usize = 5;
pub const IDEA_RAYS_MS: f32 = duration::ms(duration::SLOW);
pub const IDEA_SETTLED: f32 = 600.0;
pub const IDEA_RAYS_AT: (f32, f32) = (0.0, -0.13);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub opacity: f32,
    pub dy: f32,
}

impl Pose {
    pub const REST: Pose = Pose {
        opacity: 1.0,
        dy: 0.0,
    };
}

fn progress(ms: f32, from: f32, span: f32) -> f32 {
    ((ms - from) / span).clamp(0.0, 1.0)
}

pub fn arrive(age_ms: f32) -> Pose {
    Pose {
        opacity: Curve::Enter.ease(progress(age_ms, 0.0, ARRIVE_FADE_MS)),
        dy: -ARRIVE_DROP * (1.0 - ease::out_quart(progress(age_ms, 0.0, ARRIVE_MS))),
    }
}

pub fn leave(since_deadline_ms: f32) -> Pose {
    let t = progress(since_deadline_ms, 0.0, LEAVE_MS as f32);
    Pose {
        opacity: 1.0 - t,
        dy: -LEAVE_RISE * ease::in_cubic(t),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconMotion {
    Copied,
    NewTab,
    Idea,
}

impl IconMotion {
    pub fn settled_ms(self) -> f32 {
        match self {
            IconMotion::Copied => COPIED_SETTLED,
            IconMotion::NewTab => NEW_TAB_SETTLED,
            IconMotion::Idea => IDEA_SETTLED,
        }
    }

    pub fn running(self, age_ms: f32) -> bool {
        age_ms < self.settled_ms()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CopiedFrame {
    pub circle: f32,
    pub check: f32,
    pub dots_out: f32,
    pub dots_alpha: f32,
}

pub fn copied_frame(age_ms: f32) -> CopiedFrame {
    let circle = ease::out_quad(progress(age_ms, COPIED_CIRCLE_AT, COPIED_CIRCLE_MS));
    let check = progress(age_ms, COPIED_CHECK_AT, COPIED_CHECK_MS);
    let burst = progress(age_ms, COPIED_DOTS_AT, COPIED_DOTS_MS);
    CopiedFrame {
        circle,
        check,
        dots_out: Curve::Enter.ease(burst),
        dots_alpha: burst_alpha(burst),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NewTabFrame {
    pub outline: f32,
    pub badge: f32,
    pub sparkles_out: f32,
    pub sparkles_alpha: f32,
}

pub fn new_tab_frame(age_ms: f32) -> NewTabFrame {
    let sparkle = progress(
        age_ms,
        NEW_TAB_BADGE_AT + NEW_TAB_BADGE_MS,
        NEW_TAB_SPARKLE_MS,
    );
    NewTabFrame {
        outline: Curve::Move.ease(progress(age_ms, NEW_TAB_OUTLINE_AT, NEW_TAB_OUTLINE_MS)),
        badge: ease::out_quart(progress(age_ms, NEW_TAB_BADGE_AT, NEW_TAB_BADGE_MS)),
        sparkles_out: Curve::Enter.ease(sparkle),
        sparkles_alpha: burst_alpha(sparkle),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IdeaFrame {
    pub bulb: f32,
    pub lit: f32,
    pub rays_out: f32,
    pub rays_alpha: f32,
}

impl IdeaFrame {
    pub fn opacity(&self) -> f32 {
        self.bulb * (IDEA_DIM + (1.0 - IDEA_DIM) * self.lit)
    }

    pub fn scale(&self) -> f32 {
        IDEA_BULB_FROM + (1.0 - IDEA_BULB_FROM) * self.bulb
    }
}

pub fn idea_frame(age_ms: f32) -> IdeaFrame {
    let rays = progress(age_ms, IDEA_LIGHT_AT, IDEA_RAYS_MS);
    IdeaFrame {
        bulb: ease::out_quart(progress(age_ms, IDEA_BULB_AT, IDEA_BULB_MS)),
        lit: Curve::Enter.ease(progress(age_ms, IDEA_LIGHT_AT, IDEA_LIGHT_MS)),
        rays_out: Curve::Enter.ease(rays),
        rays_alpha: burst_alpha(rays).powi(2),
    }
}

fn burst_alpha(t: f32) -> f32 {
    if t <= 0.0 || t >= 1.0 {
        return 0.0;
    }
    (1.0 - Curve::Exit.ease(t)) * (t * 6.0).min(1.0)
}

pub type Polyline = Vec<(f32, f32)>;

pub fn partial(points: &[(f32, f32)], fraction: f32) -> Polyline {
    let lengths: Vec<f32> = points
        .windows(2)
        .map(|pair| (pair[1].0 - pair[0].0).hypot(pair[1].1 - pair[0].1))
        .collect();
    let total: f32 = lengths.iter().sum();
    let mut left = total * fraction.clamp(0.0, 1.0);
    let mut out = Vec::with_capacity(points.len());
    let Some(first) = points.first() else {
        return out;
    };
    out.push(*first);
    for (pair, length) in points.windows(2).zip(lengths) {
        if left <= 0.0 {
            break;
        }
        if length <= left {
            out.push(pair[1]);
            left -= length;
        } else {
            let t = left / length;
            out.push((
                pair[0].0 + (pair[1].0 - pair[0].0) * t,
                pair[0].1 + (pair[1].1 - pair[0].1) * t,
            ));
            break;
        }
    }
    out
}

pub const COPIED_DISC: &str = "circle.fill";
pub const CHECK: [(f32, f32); 3] = [(-0.193, 0.027), (-0.063, 0.207), (0.18, -0.18)];
const CHECK_HOLE_X: (f32, f32) = (-0.32, 0.32);
pub const NEW_TAB_SPARKLE_AT: (f32, f32) = (0.47, -0.21);
const NEW_TAB_RING: f32 = 18.0 / 118.0;

pub fn copied_sweep_along(check: f32) -> f32 {
    let start = CHECK[0].0;
    let end = CHECK[CHECK.len() - 1].0;
    let tip = partial(&CHECK, check).last().map_or(start, |tip| tip.0);
    ((tip - start) / (end - start)).clamp(0.0, 1.0)
}

pub fn copied_sweep_offset(check: f32) -> f32 {
    let (from, to) = CHECK_HOLE_X;
    from + (to - from) * copied_sweep_along(check)
}

pub fn copied_sweep_edge(check: f32, (first, last): (usize, usize)) -> f32 {
    let from = first as f32 - 1.0;
    let to = last as f32 + 2.0;
    from + (to - from) * copied_sweep_along(check)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Region {
    pub fn span(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Region {
            x: left,
            y: top,
            w: (right - left).max(0.0),
            h: (bottom - top).max(0.0),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }
}

pub fn front_square(alpha: &[u8], wide: usize, high: usize) -> Option<Region> {
    if wide == 0 || high == 0 || alpha.len() != wide * high {
        return None;
    }
    let inked = |x: usize, y: usize| alpha[y * wide + x] > 0;
    let ink: Vec<(usize, usize)> = (0..high)
        .flat_map(|y| (0..wide).map(move |x| (x, y)))
        .filter(|&(x, y)| inked(x, y))
        .collect();
    let left = ink.iter().map(|p| p.0).min()?;
    let right = ink.iter().map(|p| p.0).max()? + 1;
    let bottom = ink.iter().map(|p| p.1).max()? + 1;
    let far = left + (right - left) * 17 / 20;
    let front_top = ink.iter().filter(|p| p.0 >= far).map(|p| p.1).min()?;
    let below_plus = front_top + (bottom - front_top) * 17 / 20;
    let front_left = ink
        .iter()
        .filter(|p| p.1 == below_plus)
        .map(|p| p.0)
        .min()?;
    Some(Region::span(
        front_left as f32,
        front_top as f32,
        right as f32,
        bottom as f32,
    ))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NewTabRegions {
    area: Region,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    ring: f32,
}

impl NewTabRegions {
    pub fn new(front: Region, area: Region) -> Option<Self> {
        let ring = (front.w * NEW_TAB_RING).round().max(1.0);
        if !(front.h >= ring && front.w >= 2.0 * ring) {
            return None;
        }
        Some(NewTabRegions {
            area,
            left: front.x,
            top: front.y,
            right: front.x + front.w,
            bottom: front.y + front.h,
            ring,
        })
    }

    pub fn outline(&self, fraction: f32) -> Vec<Region> {
        let (l, t, r, b, s) = (self.left, self.top, self.right, self.bottom, self.ring);
        let (x1, y1) = (self.area.x + self.area.w, self.area.y + self.area.h);
        let fraction = fraction.clamp(0.0, 1.0);
        let mid = l + ((r - l) / 2.0).floor();
        let half = mid - l;
        let side = b - s - t;
        let top_run = r - l - 2.0 * s;
        let clockwise = (fraction * (half + side)).round();
        let counter = (fraction * (half + side + top_run)).round();
        let right_end = if clockwise >= half {
            x1
        } else {
            mid + clockwise
        };
        let mut out = vec![
            Region::span(mid, b - s, right_end, y1),
            Region::span(mid - counter.min(half), b - s, mid, y1),
            Region::span(
                r - s,
                b - s - (clockwise - half).clamp(0.0, side),
                x1,
                b - s,
            ),
            Region::span(l, b - s - (counter - half).clamp(0.0, side), l + s, b - s),
            Region::span(
                l + s,
                t,
                l + s + (counter - half - side).clamp(0.0, top_run),
                t + s,
            ),
        ];
        out.retain(|region| !region.is_empty());
        out
    }

    pub fn inside(&self) -> Region {
        let s = self.ring;
        Region::span(self.left + s, self.top + s, self.right - s, self.bottom - s)
    }

    pub fn behind(&self) -> Vec<Region> {
        let (x0, y0) = (self.area.x, self.area.y);
        let (x1, y1) = (x0 + self.area.w, y0 + self.area.h);
        vec![
            Region::span(x0, y0, x1, self.top),
            Region::span(x0, self.top, self.left, y1),
        ]
    }
}

fn glyph_area(placed: &PlacedGlyph) -> Bounds<Pixels> {
    let pixel = px(1.0 / placed.scale_factor.max(1.0));
    placed.bounds.dilate(pixel)
}

fn piece(clip: Bounds<Pixels>, opacity: f32, scale: f32) -> GlyphPiece {
    GlyphPiece::of_own(clip, opacity, scale)
}

pub fn new_tab_pieces(placed: &PlacedGlyph, frame: NewTabFrame) -> Vec<GlyphPiece> {
    let area = glyph_area(placed);
    let front = placed.mask.as_deref().and_then(|mask| {
        front_square(
            &mask.alpha,
            mask.pixels_wide as usize,
            mask.pixels_high as usize,
        )
        .map(|front| (front, mask.pixels_wide as f32, mask.pixels_high as f32))
    });
    let regions = front.and_then(|(front, wide, high)| {
        NewTabRegions::new(front, Region::span(-1.0, -1.0, wide + 1.0, high + 1.0))
    });
    let Some(regions) = regions else {
        return vec![piece(area, frame.outline, 1.0)];
    };
    let scale = placed.scale_factor.max(f32::MIN_POSITIVE);
    let origin = placed.bounds.origin;
    let to_bounds = |region: Region| Bounds {
        origin: point(
            origin.x + px(region.x / scale),
            origin.y + px(region.y / scale),
        ),
        size: gpui::size(px(region.w / scale), px(region.h / scale)),
    };
    let mut pieces: Vec<GlyphPiece> = regions
        .outline(frame.outline)
        .into_iter()
        .map(|region| piece(to_bounds(region), 1.0, 1.0))
        .collect();
    if frame.badge > 0.0 {
        pieces.push(piece(to_bounds(regions.inside()), 1.0, frame.badge));
        pieces.extend(
            regions
                .behind()
                .into_iter()
                .map(|region| piece(to_bounds(region), frame.badge, 1.0)),
        );
    }
    pieces
}

pub fn sweep_column(edge_device_px: f32) -> (f32, f32) {
    let column = edge_device_px.floor();
    (column, edge_device_px - column)
}

pub fn copied_pieces(placed: &PlacedGlyph, frame: CopiedFrame) -> Vec<GlyphPiece> {
    let area = glyph_area(placed);
    if frame.check <= 0.0 {
        if frame.circle <= 0.0 {
            return Vec::new();
        }
        return vec![GlyphPiece {
            glyph: Some(COPIED_DISC),
            ..piece(area, 1.0, frame.circle)
        }];
    }
    let scale = placed.scale_factor.max(f32::MIN_POSITIVE);
    let edge = match placed
        .gained
        .as_ref()
        .and_then(|gained| gained.ink_columns())
    {
        Some(columns) => {
            f32::from(placed.bounds.origin.x) * scale + copied_sweep_edge(frame.check, columns)
        }
        None => {
            (f32::from(placed.bounds.center().x) + copied_sweep_offset(frame.check) * placed.point)
                * scale
        }
    };
    let (column, covered) = sweep_column(edge);
    let (column_left, column_right) = (px(column / scale), px((column + 1.0) / scale));
    let (top, bottom) = (area.origin.y, area.bottom_right().y);
    vec![
        piece(
            Bounds::from_corners(area.origin, point(column_left, bottom)),
            1.0,
            1.0,
        ),
        GlyphPiece {
            over: Some(1.0 - covered),
            ..piece(
                Bounds::from_corners(point(column_left, top), point(column_right, bottom)),
                1.0,
                1.0,
            )
        },
        GlyphPiece {
            glyph: Some(COPIED_DISC),
            ..piece(
                Bounds::from_corners(point(column_right, top), area.bottom_right()),
                1.0,
                1.0,
            )
        },
    ]
}

pub struct Canvas {
    pub centre: Point<Pixels>,
    pub unit: f32,
}

impl Canvas {
    pub fn new(bounds: Bounds<Pixels>, point_size: f32, box_size: f32) -> Self {
        let scale = f32::from(bounds.size.width) / box_size;
        Canvas {
            centre: bounds.center(),
            unit: point_size * scale,
        }
    }

    fn at(&self, (x, y): (f32, f32)) -> Point<Pixels> {
        point(
            self.centre.x + px(x * self.unit),
            self.centre.y + px(y * self.unit),
        )
    }

    fn disc(&self, window: &mut Window, centre: (f32, f32), radius: f32, color: Hsla) {
        if radius <= 0.0 || color.a <= 0.0 {
            return;
        }
        let r = radius * self.unit;
        let middle = self.at(centre);
        let mut path = PathBuilder::fill();
        path.move_to(point(middle.x + px(r), middle.y));
        path.arc_to(
            point(px(r), px(r)),
            px(0.0),
            false,
            true,
            point(middle.x - px(r), middle.y),
        );
        path.arc_to(
            point(px(r), px(r)),
            px(0.0),
            false,
            true,
            point(middle.x + px(r), middle.y),
        );
        path.close();
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }

    fn ring(&self, window: &mut Window, centre: (f32, f32), count: usize, at: Ring, color: Hsla) {
        if at.alpha <= 0.0 {
            return;
        }
        for index in 0..count {
            let angle = at.from_angle
                + (at.to_angle - at.from_angle) * index as f32 / (count.max(2) - 1) as f32;
            self.disc(
                window,
                (
                    centre.0 + at.radius * angle.cos(),
                    centre.1 + at.radius * angle.sin(),
                ),
                at.dot,
                color.opacity(at.alpha),
            );
        }
    }
}

#[derive(Clone, Copy)]
struct Ring {
    radius: f32,
    dot: f32,
    alpha: f32,
    from_angle: f32,
    to_angle: f32,
}

pub fn paint_copied_dots(window: &mut Window, canvas: &Canvas, age_ms: f32, ink: Hsla) {
    let frame = copied_frame(age_ms);
    let top = -std::f32::consts::FRAC_PI_2;
    canvas.ring(
        window,
        (0.0, 0.0),
        COPIED_DOTS,
        Ring {
            radius: 0.62 + 0.22 * frame.dots_out,
            dot: 0.045,
            alpha: frame.dots_alpha,
            from_angle: top,
            to_angle: top + std::f32::consts::TAU * (COPIED_DOTS - 1) as f32 / COPIED_DOTS as f32,
        },
        ink,
    );
}

pub fn paint_new_tab_sparkles(
    window: &mut Window,
    canvas: &Canvas,
    age_ms: f32,
    ink: Hsla,
    centre: (f32, f32),
) {
    let frame = new_tab_frame(age_ms);
    canvas.ring(
        window,
        centre,
        NEW_TAB_SPARKLES,
        Ring {
            radius: 0.12 + 0.3 * frame.sparkles_out,
            dot: 0.045,
            alpha: frame.sparkles_alpha,
            from_angle: -std::f32::consts::PI * 1.1,
            to_angle: std::f32::consts::PI * 0.35,
        },
        ink,
    );
}

pub fn paint_idea_rays(window: &mut Window, canvas: &Canvas, age_ms: f32, ink: Hsla) {
    let frame = idea_frame(age_ms);
    canvas.ring(
        window,
        IDEA_RAYS_AT,
        IDEA_RAYS,
        Ring {
            radius: 0.42 + 0.2 * frame.rays_out,
            dot: 0.045,
            alpha: frame.rays_alpha,
            from_angle: -std::f32::consts::PI * 0.9,
            to_angle: -std::f32::consts::PI * 0.1,
        },
        ink,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bulb_grows_in_dim_then_lights_up_and_throws_its_rays() {
        let start = idea_frame(0.0);
        assert_eq!(start.opacity(), 0.0);
        assert_eq!(start.scale(), IDEA_BULB_FROM);
        let grown = idea_frame(IDEA_LIGHT_AT);
        assert_eq!(grown.scale(), 1.0);
        assert!(
            (grown.opacity() - IDEA_DIM).abs() < 1e-6,
            "dim until it lights"
        );
        assert_eq!(grown.rays_alpha, 0.0);
        let lighting = idea_frame(IDEA_LIGHT_AT + IDEA_LIGHT_MS / 2.0);
        assert!(lighting.opacity() > IDEA_DIM && lighting.opacity() < 1.0);
        assert!(lighting.rays_alpha > 0.0, "the rays burst as it lights");
        let settled = idea_frame(IDEA_SETTLED);
        assert_eq!(settled.opacity(), 1.0);
        assert_eq!(settled.scale(), 1.0);
        assert_eq!(settled.rays_alpha, 0.0);
        let fading = idea_frame(IDEA_LIGHT_AT + IDEA_RAYS_MS - 2.0);
        assert!(
            fading.rays_alpha * 255.0 < 0.5,
            "the rays are gone before the bulb hands off to its glyph"
        );
        const { assert!(IDEA_LIGHT_AT + IDEA_RAYS_MS <= IDEA_SETTLED) };
        let mut previous = 0.0;
        for ms in 0..IDEA_SETTLED as i32 {
            let opacity = idea_frame(ms as f32).opacity();
            assert!(opacity >= previous, "never dims again at {ms} ms");
            previous = opacity;
        }
    }

    #[test]
    fn a_toast_drops_into_place_without_passing_it() {
        assert_eq!(arrive(0.0).opacity, 0.0);
        assert_eq!(arrive(0.0).dy, -ARRIVE_DROP);
        assert_eq!(arrive(ARRIVE_FADE_MS).opacity, 1.0);
        assert!(
            arrive(ARRIVE_FADE_MS).dy > -4.0,
            "near its slot by 100 ms, as Dia"
        );
        assert_eq!(arrive(ARRIVE_MS), Pose::REST);
        let mut previous = -ARRIVE_DROP;
        for ms in (0..=300).step_by(5) {
            let dy = arrive(ms as f32).dy;
            assert!(dy <= 0.0, "never past its slot at {ms} ms");
            assert!(dy >= previous, "never moves back up at {ms} ms");
            previous = dy;
        }
    }

    #[test]
    fn a_toast_rises_and_fades_out_in_a_hundred_milliseconds() {
        assert_eq!(leave(0.0), Pose::REST);
        let half = leave(50.0);
        assert!(half.opacity > 0.4 && half.opacity < 0.6);
        assert!(half.dy > -LEAVE_RISE / 2.0, "it speeds up as it goes");
        assert_eq!(
            leave(LEAVE_MS as f32),
            Pose {
                opacity: 0.0,
                dy: -LEAVE_RISE
            }
        );
    }

    #[test]
    fn the_copied_check_follows_dias_timing_and_hands_off_to_the_glyph() {
        assert_eq!(copied_frame(COPIED_CIRCLE_AT).circle, 0.0);
        assert_eq!(
            copied_frame(COPIED_CIRCLE_AT + COPIED_CIRCLE_MS).circle,
            1.0
        );
        assert_eq!(copied_frame(COPIED_CHECK_AT).check, 0.0);
        assert!(copied_frame(COPIED_DOTS_AT + 60.0).dots_alpha > 0.0);
        assert_eq!(
            copied_frame(COPIED_DOTS_AT + COPIED_DOTS_MS).dots_alpha,
            0.0
        );
        assert_eq!(copied_frame(COPIED_CHECK_AT + COPIED_CHECK_MS).check, 1.0);
        const { assert!(COPIED_CHECK_AT + COPIED_CHECK_MS <= COPIED_SETTLED) };
        const { assert!(COPIED_DOTS_AT + COPIED_DOTS_MS <= COPIED_SETTLED) };
        assert!(!IconMotion::Copied.running(COPIED_SETTLED));
        let mut previous = 0.0;
        for ms in (0..=700).step_by(5) {
            let circle = copied_frame(ms as f32).circle;
            assert!(
                circle <= 1.0 && circle >= previous,
                "no overshoot at {ms} ms"
            );
            previous = circle;
        }
    }

    #[test]
    fn the_copied_circle_grows_a_little_every_frame() {
        let frame = 1000.0 / 60.0;
        let mut previous = 0.0;
        let mut ms = COPIED_CIRCLE_AT;
        while ms <= COPIED_CIRCLE_AT + COPIED_CIRCLE_MS + frame {
            let circle = copied_frame(ms).circle;
            assert!(circle >= previous && circle <= 1.0);
            assert!(
                circle - previous <= 0.21,
                "no frame grows the circle by more than a fifth: {previous} to {circle} at {ms} ms"
            );
            previous = circle;
            ms += frame;
        }
        assert_eq!(previous, 1.0);
        const {
            assert!(
                COPIED_CIRCLE_MS >= 150.0
                    && COPIED_CIRCLE_MS <= 170.0
                    && COPIED_CIRCLE_AT + COPIED_CIRCLE_MS <= COPIED_DOTS_AT
            )
        };
    }

    #[test]
    fn the_check_takes_eight_frames_or_more_to_cross_its_hole_a_pixel_at_most_a_frame() {
        let hole = (4, 11);
        let frame = 1000.0 / 60.0;
        let edge = |ms: f32| copied_sweep_edge(copied_frame(ms).check, hole);
        assert_eq!(
            edge(COPIED_CHECK_AT),
            3.0,
            "it starts a pixel left of the hole"
        );
        assert_eq!(
            edge(COPIED_CHECK_AT + COPIED_CHECK_MS),
            13.0,
            "and ends a pixel past it"
        );
        for phase in 0..17 {
            let mut ms = COPIED_CHECK_AT - frame + phase as f32;
            let mut previous = edge(ms);
            let mut partly = 0;
            while ms <= COPIED_CHECK_AT + COPIED_CHECK_MS + frame {
                ms += frame;
                let now = edge(ms);
                assert!(
                    now - previous <= 1.0,
                    "the edge moves at most a pixel a frame: {previous} to {now} at {ms} ms"
                );
                if now > hole.0 as f32 && now < (hole.1 + 1) as f32 {
                    partly += 1;
                }
                previous = now;
            }
            assert!(
                partly >= 8,
                "the hole is partly shown for {partly} frames at phase {phase}"
            );
        }
        const { assert!(COPIED_CHECK_AT + COPIED_CHECK_MS <= COPIED_SETTLED) };
        assert_eq!(sweep_column(12.0), (12.0, 0.0));
        let (column, covered) = sweep_column(12.25);
        assert_eq!(column, 12.0);
        assert!((covered - 0.25).abs() < 1e-6);
    }

    #[test]
    fn the_new_tab_square_draws_on_then_its_plus_and_sparkles_arrive() {
        assert_eq!(new_tab_frame(NEW_TAB_OUTLINE_AT).outline, 0.0);
        assert_eq!(
            new_tab_frame(NEW_TAB_OUTLINE_AT + NEW_TAB_OUTLINE_MS).outline,
            1.0
        );
        assert_eq!(new_tab_frame(NEW_TAB_BADGE_AT - 1.0).badge, 0.0);
        assert_eq!(
            new_tab_frame(NEW_TAB_BADGE_AT + NEW_TAB_BADGE_MS).badge,
            1.0
        );
        assert!(new_tab_frame(NEW_TAB_BADGE_AT + NEW_TAB_BADGE_MS + 60.0).sparkles_alpha > 0.0);
        assert_eq!(new_tab_frame(NEW_TAB_SETTLED).sparkles_alpha, 0.0);
        assert!(!IconMotion::NewTab.running(NEW_TAB_SETTLED));
    }

    #[test]
    fn a_partial_stroke_stops_part_way_along_its_line() {
        let line = [(0.0, 0.0), (3.0, 0.0), (3.0, 4.0)];
        assert_eq!(partial(&line, 0.0), vec![(0.0, 0.0)]);
        assert_eq!(partial(&line, 1.0), line.to_vec());
        assert_eq!(
            partial(&line, 0.5),
            vec![(0.0, 0.0), (3.0, 0.0), (3.0, 0.5)]
        );
    }

    fn area(regions: &[Region]) -> f32 {
        regions.iter().map(|region| region.w * region.h).sum()
    }

    fn overlap(a: &Region, b: &Region) -> f32 {
        let w = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
        let h = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
        w.max(0.0) * h.max(0.0)
    }

    fn two_squares(
        wide: usize,
        high: usize,
        back: Region,
        front: Region,
        stroke: usize,
    ) -> Vec<u8> {
        let mut alpha = vec![0u8; wide * high];
        let mut ring = |square: Region| {
            let (x0, y0) = (square.x as usize, square.y as usize);
            let (x1, y1) = (
                (square.x + square.w) as usize,
                (square.y + square.h) as usize,
            );
            for y in y0..y1 {
                for x in x0..x1 {
                    if x < x0 + stroke || x + stroke >= x1 || y < y0 + stroke || y + stroke >= y1 {
                        alpha[y * wide + x] = 255;
                    }
                }
            }
        };
        ring(back);
        ring(front);
        alpha
    }

    #[test]
    fn the_front_square_is_found_in_the_glyphs_own_ink() {
        let back = Region::span(2.0, 1.0, 26.0, 25.0);
        let front = Region::span(9.0, 8.0, 38.0, 36.0);
        let alpha = two_squares(40, 37, back, front, 3);
        assert_eq!(front_square(&alpha, 40, 37), Some(front));
        assert_eq!(front_square(&[], 0, 0), None);
        assert_eq!(front_square(&[0; 4], 2, 2), None);
    }

    #[test]
    fn the_new_tab_regions_tile_the_glyph_on_whole_pixels() {
        for (front, glyph) in [
            (
                Region::span(5.0, 5.0, 18.0, 17.0),
                Region::span(-1.0, -1.0, 21.0, 19.0),
            ),
            (
                Region::span(11.0, 10.0, 36.0, 35.0),
                Region::span(-1.0, -1.0, 41.0, 37.0),
            ),
        ] {
            let regions = NewTabRegions::new(front, glyph).expect("a ring that fits");
            for fraction in [0.0, 0.3, 0.71, 1.0] {
                for region in regions.outline(fraction) {
                    for edge in [region.x, region.y, region.w, region.h] {
                        assert_eq!(edge, edge.round(), "{region:?} at {fraction}");
                    }
                }
            }
            let mut all = regions.outline(1.0);
            all.push(regions.inside());
            all.extend(regions.behind());
            assert!(
                (area(&all) - glyph.w * glyph.h).abs() < 1e-3,
                "the parts cover the glyph: {}",
                area(&all)
            );
            for (index, a) in all.iter().enumerate() {
                for b in &all[index + 1..] {
                    assert!(overlap(a, b) < 1e-4, "{a:?} overlaps {b:?}");
                }
            }
        }
    }

    #[test]
    fn a_front_square_too_shallow_for_its_ring_draws_whole_without_a_panic() {
        let alpha = vec![255u8; 13];
        let front = front_square(&alpha, 13, 1).expect("a front");
        assert_eq!(
            NewTabRegions::new(front, Region::span(-1.0, -1.0, 14.0, 2.0)),
            None,
            "a 13 x 1 front leaves no room for a two-pixel ring"
        );
        let narrow = Region::span(0.0, 0.0, 1.0, 20.0);
        assert_eq!(
            NewTabRegions::new(narrow, Region::span(-1.0, -1.0, 2.0, 21.0)),
            None,
            "a front narrower than two rings has no top run"
        );
        let placed = PlacedGlyph {
            bounds: Bounds {
                origin: point(px(0.0), px(0.0)),
                size: gpui::size(px(13.0), px(1.0)),
            },
            scale_factor: 1.0,
            point: 15.0,
            mask: Some(std::sync::Arc::new(
                crate::primitives::symbol_glyphs::SymbolMask {
                    pixels_wide: 13,
                    pixels_high: 1,
                    alpha,
                    width: 13.0,
                    height: 1.0,
                    ink_offset: (0.0, 0.0),
                },
            )),
            gained: None,
        };
        for step in 0..=20 {
            let age = step as f32 * 40.0;
            let pieces = new_tab_pieces(&placed, new_tab_frame(age));
            assert_eq!(
                pieces.len(),
                1,
                "the whole glyph, faded in with the outline"
            );
        }
    }

    #[test]
    fn the_new_tab_outline_grows_from_the_bottom_centre_to_the_top_right() {
        let front = Region::span(11.0, 10.0, 36.0, 35.0);
        let regions = NewTabRegions::new(front, Region::span(-1.0, -1.0, 41.0, 37.0))
            .expect("a ring that fits");
        assert!(regions.outline(0.0).is_empty());
        let mut previous = 0.0;
        for step in 1..=20 {
            let now = area(&regions.outline(step as f32 / 20.0));
            assert!(now > previous, "it only grows, at step {step}");
            previous = now;
        }
        let start = regions.outline(0.05);
        let highest = start.iter().map(|region| region.y).fold(f32::MAX, f32::min);
        assert!(highest >= 31.0, "it starts on the bottom edge: {start:?}");
        let inside = regions.inside();
        assert!(inside.x >= 14.0 && inside.x + inside.w <= 33.0);
        assert!(inside.y >= 13.0 && inside.y + inside.h <= 32.0);
    }

    #[test]
    fn the_copied_sweep_crosses_the_check_hole_left_to_right() {
        assert!(
            copied_sweep_offset(0.0) <= -0.233,
            "nothing of the hole shows yet"
        );
        assert!(copied_sweep_offset(1.0) >= 0.247, "all of the hole shows");
        let mut previous = copied_sweep_offset(0.0);
        for step in 1..=20 {
            let now = copied_sweep_offset(step as f32 / 20.0);
            assert!(now >= previous);
            previous = now;
        }
    }
}
