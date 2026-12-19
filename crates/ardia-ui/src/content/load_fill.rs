use std::time::{Duration, Instant};

use crate::primitives::gradient_fill::gradient_fill;
use crate::primitives::tokens::{duration, ease};
use crate::scale::px;
use crate::sidebar::motion_clock;
use gpui::{
    AnyElement, App, ElementId, Hsla, IntoElement, ParentElement, Styled, Window, div,
    prelude::FluentBuilder,
};

mod pulse;

pub use pulse::{
    PULSE_CALM, PULSE_LOW, PULSE_PERIOD, PULSE_QUIET, PULSE_STEP, Pulse, pulse_brightness,
    pulse_since,
};

pub const FLOOR: f32 = 0.1;
pub const TAIL: f32 = 120.0;
pub const CAP: f32 = 72.0;
pub const FRONT_SHARE: f32 = 0.4;
pub const TAIL_CEILING: f32 = 0.2;
pub const LINE: f32 = 1.5;
pub const TAIL_FADE: [f32; 6] = [1.0, 0.55, 0.38, 0.33, 0.3, 0.0];
pub const CAP_FADE: [f32; 10] = [1.0, 0.78, 0.59, 0.43, 0.3, 0.19, 0.11, 0.05, 0.01, 0.0];
pub const GLOW: [(f32, f32); 8] = [
    (0.0, 0.08),
    (0.07, 0.13),
    (0.45, 0.17),
    (0.65, 0.2),
    (0.78, 0.28),
    (0.87, 0.4),
    (0.94, 0.6),
    (1.0, 0.7),
];
pub const CORNER_TAPER: [f32; 5] = [0.09, 0.28, 0.52, 0.76, 0.96];
pub const LASTING_AFTER: Duration = duration::BASE;
pub const SHOW: Duration = duration::MEDIUM;
pub const PROGRESS: Duration = duration::SLOW;
pub const FINISH: Duration = duration::SLOWER;
pub const HOLD: Duration = duration::MEDIUM;
pub const HIDE: Duration = duration::SLOW;

pub type Stop = (f32, f32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Front {
    pub tail: f32,
    pub cap: f32,
}

pub fn front_of(width: f32) -> Front {
    let scale = (width * FRONT_SHARE / TAIL).clamp(0.0, 1.0);
    Front {
        tail: TAIL * scale,
        cap: CAP * scale,
    }
}

pub fn filled_at(progress: f32, width: f32) -> f32 {
    if width <= 0.0 {
        return FLOOR;
    }
    let tail = front_of(width).tail;
    FLOOR.max(progress.min(1.0 - tail / width))
}

pub fn fading_past(body: f32, front: f32, falloff: &[f32]) -> Vec<Stop> {
    let span = body + front;
    if span <= 0.0 || falloff.len() < 2 {
        return vec![(0.0, 1.0)];
    }
    let last = (falloff.len() - 1) as f32;
    std::iter::once((0.0, 1.0))
        .chain(
            falloff
                .iter()
                .enumerate()
                .map(|(i, alpha)| ((body + front * i as f32 / last) / span, *alpha)),
        )
        .collect()
}

pub const EDGE_GLOW_SAMPLES: usize = 12;

pub fn edge_glow_falloff(depth: f32) -> f32 {
    (1.0 - depth.clamp(0.0, 1.0)).powi(3)
}

pub fn edge_side_falloff(inward: f32) -> f32 {
    let x = inward.clamp(0.0, 1.0);
    let smooth = x * x * (3.0 - 2.0 * x);
    smooth * smooth
}

pub fn edge_glow(height: f32) -> Vec<Stop> {
    let line = if height > 0.0 {
        (LINE / height).min(1.0)
    } else {
        1.0
    };
    let peak = GLOW.last().map_or(0.0, |stop| stop.1);
    let samples = EDGE_GLOW_SAMPLES as f32;
    [(0.0, 1.0), (line, 1.0)]
        .into_iter()
        .chain((0..=EDGE_GLOW_SAMPLES).map(|i| {
            let depth = i as f32 / samples;
            (line + depth * (1.0 - line), peak * edge_glow_falloff(depth))
        }))
        .collect()
}

pub fn centred_fade(edge_share: f32) -> Vec<Stop> {
    let edge = edge_share.clamp(0.0, 0.5);
    let samples = EDGE_GLOW_SAMPLES as f32;
    let rising = (0..=EDGE_GLOW_SAMPLES).map(|i| {
        let inward = i as f32 / samples;
        (edge * inward, edge_side_falloff(inward))
    });
    let falling = (0..=EDGE_GLOW_SAMPLES).rev().map(|i| {
        let inward = i as f32 / samples;
        (1.0 - edge * inward, edge_side_falloff(inward))
    });
    rising.chain(falling).collect()
}

fn lined(glow: &[Stop], height: f32) -> Vec<Stop> {
    let line_top = if height > 0.0 {
        1.0 - LINE / height
    } else {
        1.0
    };
    glow.iter()
        .map(|(at, alpha)| (at * line_top, *alpha))
        .chain([(line_top, 1.0), (1.0, 1.0)])
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plate {
    pub glow: Vec<Stop>,
    pub fade: Vec<Stop>,
    pub extra: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plates {
    pub tail: Plate,
    pub cap: Plate,
    pub comet: Plate,
}

pub fn tail_part(glow: &[Stop]) -> Vec<Stop> {
    glow.iter()
        .map(|(at, a)| (*at, a.min(TAIL_CEILING)))
        .collect()
}

pub fn cap_part(glow: &[Stop]) -> Vec<Stop> {
    glow.iter()
        .map(|(at, a)| (*at, a - a.min(TAIL_CEILING)))
        .collect()
}

pub fn front_fade(plate: &Plate, width: f32, travel: f32, side: &[Stop]) -> Vec<Stop> {
    let plate_w = width + plate.extra;
    if width <= 0.0 || plate_w <= 0.0 {
        return vec![(0.0, 0.0), (1.0, 0.0)];
    }
    let mut at: Vec<f32> = plate
        .fade
        .iter()
        .map(|(x, _)| (travel + x * plate_w) / width)
        .chain(side.iter().map(|(x, _)| *x))
        .chain([0.0, 1.0])
        .filter(|x| x.is_finite())
        .map(|x| x.clamp(0.0, 1.0))
        .collect();
    at.sort_by(f32::total_cmp);
    at.dedup_by(|a, b| (*a - *b).abs() < 1e-5);
    at.into_iter()
        .map(|x| {
            (
                x,
                stop_at(&plate.fade, (x * width - travel) / plate_w) * stop_at(side, x),
            )
        })
        .collect()
}

pub fn plates(width: f32, height: f32) -> Plates {
    let front = front_of(width);
    let tail_glow = tail_part(&GLOW);
    let cap_glow = cap_part(&GLOW);
    let cap_fade = fading_past(width, front.cap, &CAP_FADE);
    let mut comet_fade = cap_fade.clone();
    if let Some(first) = comet_fade.first_mut() {
        *first = (0.0, 0.0);
    }
    Plates {
        tail: Plate {
            glow: tail_glow,
            fade: fading_past(width, front.tail, &TAIL_FADE),
            extra: front.tail,
        },
        cap: Plate {
            glow: lined(&cap_glow, height),
            fade: cap_fade,
            extra: front.cap,
        },
        comet: Plate {
            glow: lined(&GLOW, height),
            fade: comet_fade,
            extra: front.cap,
        },
    }
}

pub fn stop_at(stops: &[Stop], at: f32) -> f32 {
    let Some(first) = stops.first() else {
        return 0.0;
    };
    if at <= first.0 {
        return first.1;
    }
    for pair in stops.windows(2) {
        let ((a, va), (b, vb)) = (pair[0], pair[1]);
        if at <= b {
            return if b - a <= f32::EPSILON {
                vb
            } else {
                va + (vb - va) * (at - a) / (b - a)
            };
        }
    }
    stops.last().map_or(0.0, |last| last.1)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glide {
    from: f32,
    to: f32,
    start: Instant,
    delay: Duration,
    duration: Duration,
    exit: bool,
}

impl Glide {
    pub fn rest(value: f32, now: Instant) -> Self {
        Glide {
            from: value,
            to: value,
            start: now,
            delay: Duration::ZERO,
            duration: Duration::ZERO,
            exit: false,
        }
    }

    pub fn value(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.start);
        if elapsed < self.delay {
            return self.from;
        }
        if self.duration.is_zero() {
            return self.to;
        }
        let t = (elapsed - self.delay).as_secs_f32() / self.duration.as_secs_f32();
        let eased = if self.exit {
            ease::in_quad(t)
        } else {
            ease::out_cubic(t)
        };
        self.from + (self.to - self.from) * eased
    }

    pub fn running(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.start) < self.delay + self.duration
            && (self.to - self.from).abs() > f32::EPSILON
    }

    pub fn ends(&self) -> Instant {
        self.start + self.delay + self.duration
    }

    fn go(&mut self, to: f32, duration: Duration, delay: Duration, exit: bool, now: Instant) {
        *self = Glide {
            from: self.value(now),
            to,
            start: now,
            delay,
            duration,
            exit,
        };
    }

    fn set(&mut self, value: f32, now: Instant) {
        *self = Glide::rest(value, now);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Loading,
    Finishing,
}

#[derive(Clone, Debug)]
pub struct LoadFill {
    pub phase: Phase,
    loading_since: Option<Instant>,
    filled: Glide,
    opacity: Glide,
    comet: Glide,
    anchor: f32,
    progress: Option<f32>,
    waiting: Pulse,
    width: f32,
    shows: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoadFrame {
    pub filled: f32,
    pub opacity: f32,
    pub comet: f32,
}

impl LoadFill {
    pub fn new(now: Instant) -> Self {
        Self::counting(now, "loading_field_shows")
    }

    pub fn counting(now: Instant, shows: &'static str) -> Self {
        LoadFill {
            phase: Phase::Idle,
            loading_since: None,
            filled: Glide::rest(0.0, now),
            opacity: Glide::rest(0.0, now),
            comet: Glide::rest(0.0, now),
            anchor: 0.0,
            progress: None,
            waiting: Pulse::rest(now),
            width: 0.0,
            shows,
        }
    }

    fn show(&mut self, progress: f32, now: Instant, still: bool) {
        ardia_telemetry::counts::count(self.shows);
        if still || self.opacity.value(now) <= 0.0 {
            self.filled.set(0.0, now);
            self.comet.set(0.0, now);
        }
        self.comet.go(0.0, PROGRESS, Duration::ZERO, false, now);
        self.phase = Phase::Loading;
        self.opacity.go(1.0, SHOW, Duration::ZERO, false, now);
        self.anchor = progress;
        self.waiting.wait_from((!still).then_some(now), now);
        self.progress = None;
        self.refit(progress, now, still);
    }

    fn refit(&mut self, progress: f32, now: Instant, still: bool) {
        if self.width <= 0.0 {
            return;
        }
        let to = filled_at(progress, self.width);
        if self.progress == Some(progress) && (self.filled.to - to).abs() < 1e-4 {
            return;
        }
        self.progress = Some(progress);
        if still {
            self.filled.set(to, now);
        } else {
            self.filled.go(to, PROGRESS, Duration::ZERO, false, now);
        }
    }

    fn finish(&mut self, now: Instant, still: bool) {
        self.phase = Phase::Finishing;
        self.waiting.wait_from(None, now);
        self.progress = None;
        if still {
            self.filled.set(1.0, now);
            self.comet.set(1.0, now);
            self.opacity.go(0.0, HIDE, HOLD, true, now);
        } else {
            self.filled.go(1.0, FINISH, Duration::ZERO, false, now);
            self.comet.go(1.0, FINISH, Duration::ZERO, false, now);
            self.opacity.go(0.0, HIDE, FINISH + HOLD, true, now);
        }
    }

    pub fn sync(&mut self, loading: bool, progress: f32, width: f32, now: Instant, still: bool) {
        let resized = (self.width - width).abs() > 0.25;
        self.width = width;
        if loading {
            let since = *self.loading_since.get_or_insert(now);
            let lasting = now.saturating_duration_since(since) >= LASTING_AFTER;
            if lasting && self.phase != Phase::Loading {
                self.show(progress, now, still);
            } else if self.phase == Phase::Loading {
                if self.progress != Some(progress) {
                    if progress < self.anchor || progress - self.anchor >= PULSE_STEP {
                        self.anchor = progress;
                        self.waiting.wait_from((!still).then_some(now), now);
                    }
                    self.refit(progress, now, still);
                } else if resized {
                    self.progress = None;
                    self.refit(progress, now, still);
                }
                if still {
                    self.waiting = Pulse::rest(now);
                }
            }
        } else {
            self.loading_since = None;
            if self.phase == Phase::Loading {
                self.finish(now, still);
            }
        }
        if self.phase == Phase::Finishing && now >= self.opacity.ends() {
            self.phase = Phase::Idle;
        }
    }

    pub fn pulse(&self, now: Instant) -> f32 {
        self.waiting.value(now)
    }

    pub fn frame(&self, now: Instant) -> LoadFrame {
        let brightness = pulse_brightness(self.pulse(now));
        LoadFrame {
            filled: self.filled.value(now),
            opacity: self.opacity.value(now) * brightness,
            comet: self.comet.value(now),
        }
    }

    pub fn animating(&self, now: Instant) -> bool {
        match self.phase {
            Phase::Idle => self.loading_since.is_some(),
            Phase::Loading => true,
            Phase::Finishing => now < self.opacity.ends(),
        }
    }

    pub fn shown(&self, now: Instant) -> bool {
        self.phase != Phase::Idle || self.opacity.value(now) > 0.0
    }
}

pub fn rim_radius(width: f32, height: f32, radius: f32) -> f32 {
    radius.max(0.0).min(width / 2.0).min(height / 2.0)
}

fn drop_line(stops: &[Stop]) -> Vec<Stop> {
    stops[..stops.len().saturating_sub(2)].to_vec()
}

fn fade_at(plate: &Plate, width: f32, travel: f32, x: f32) -> f32 {
    let plate_w = width + plate.extra;
    if plate_w <= 0.0 {
        return 0.0;
    }
    stop_at(&plate.fade, (x - travel) / plate_w)
}

fn plate_layer(
    color: Hsla,
    glow: &[Stop],
    plate: &Plate,
    width: f32,
    travel: f32,
    corner: f32,
) -> gpui::Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(travel))
        .w(px(width + plate.extra))
        .child(
            gradient_fill(color, glow)
                .fade(&plate.fade)
                .rounded_within(-travel, width, corner),
        )
}

fn rim_layer(
    color: Hsla,
    plate: &Plate,
    width: f32,
    height: f32,
    corner: f32,
    travel: f32,
) -> gpui::Div {
    let mut rim = div().absolute().inset_0().child(
        div()
            .absolute()
            .left(px(corner))
            .right(px(corner))
            .bottom_0()
            .h(px(LINE))
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(travel - corner))
                    .w(px(width + plate.extra))
                    .child(gradient_fill(color, &[(0.0, 1.0), (1.0, 1.0)]).fade(&plate.fade)),
            ),
    );
    if corner <= 0.0 {
        return rim;
    }
    let slices = CORNER_TAPER.len() as f32;
    for right in [false, true] {
        let x = if right { width - corner } else { corner };
        let alpha = fade_at(plate, width, travel, x);
        if alpha <= 0.0 {
            continue;
        }
        let mut box_ = div()
            .absolute()
            .bottom_0()
            .size(px(corner))
            .overflow_hidden()
            .opacity(alpha);
        box_ = if right { box_.right_0() } else { box_.left_0() };
        for (i, taper) in CORNER_TAPER.iter().enumerate() {
            let top = corner * i as f32 / slices;
            let bottom = corner * (1.0 - (i as f32 + 1.0) / slices);
            let mut ring = div()
                .absolute()
                .bottom(px(-bottom))
                .w(px(width))
                .h(px(height))
                .rounded(px(corner))
                .border(px(LINE))
                .border_color(color);
            ring = if right { ring.right_0() } else { ring.left_0() };
            box_ = box_.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(top))
                    .bottom(px(bottom))
                    .opacity(*taper)
                    .overflow_hidden()
                    .child(ring),
            );
        }
        rim = rim.child(box_);
    }
    rim
}

fn layer_alphas(frame: LoadFrame) -> (f32, f32) {
    let opacity = frame.opacity.clamp(0.0, 1.0);
    let comet = frame.comet.clamp(0.0, 1.0);
    (opacity * (1.0 - comet), opacity * comet)
}

pub fn layers(frame: LoadFrame, color: Hsla, width: f32, height: f32, radius: f32) -> gpui::Div {
    let corner = rim_radius(width, height, radius);
    let shapes = plates(width, height);
    let travel = -width * (1.0 - frame.filled);
    let (steady_alpha, comet_alpha) = layer_alphas(frame);
    let steady_color = color.opacity(steady_alpha);
    let comet_color = color.opacity(comet_alpha);
    div()
        .absolute()
        .inset_0()
        .rounded(px(radius))
        .overflow_hidden()
        .when(steady_alpha > 0.0, |this| {
            this.child(plate_layer(
                steady_color,
                &shapes.tail.glow,
                &shapes.tail,
                width,
                travel,
                corner,
            ))
            .child(plate_layer(
                steady_color,
                &drop_line(&shapes.cap.glow),
                &shapes.cap,
                width,
                travel,
                corner,
            ))
        })
        .when(comet_alpha > 0.0, |this| {
            this.child(plate_layer(
                comet_color,
                &drop_line(&shapes.comet.glow),
                &shapes.comet,
                width,
                travel,
                corner,
            ))
        })
        .when(steady_alpha > 0.0, |this| {
            this.child(rim_layer(
                steady_color,
                &shapes.cap,
                width,
                height,
                corner,
                travel,
            ))
        })
        .when(comet_alpha > 0.0, |this| {
            this.child(rim_layer(
                comet_color,
                &shapes.comet,
                width,
                height,
                corner,
                travel,
            ))
        })
}

pub fn edge_layers(
    frame: LoadFrame,
    color: Hsla,
    width: f32,
    height: f32,
    side: &[Stop],
) -> gpui::Div {
    let shapes = plates(width, height);
    let travel = -width * (1.0 - frame.filled);
    let (steady_alpha, comet_alpha) = layer_alphas(frame);
    let glow = edge_glow(height);
    let layer = |stops: &[Stop], plate: &Plate, alpha: f32| {
        div().absolute().inset_0().child(
            gradient_fill(color.opacity(alpha), stops)
                .fade(&front_fade(plate, width, travel, side)),
        )
    };
    div()
        .absolute()
        .inset_0()
        .when(steady_alpha > 0.0, |this| {
            this.child(layer(&tail_part(&glow), &shapes.tail, steady_alpha))
                .child(layer(&cap_part(&glow), &shapes.cap, steady_alpha))
        })
        .when(comet_alpha > 0.0, |this| {
            this.child(layer(&glow, &shapes.comet, comet_alpha))
        })
}

#[derive(Clone, PartialEq)]
pub struct FieldLoadFill {
    pub id: ElementId,
    pub loading: bool,
    pub progress: f32,
    pub width: f32,
    pub height: f32,
    pub color: Hsla,
    pub radius: f32,
}

impl IntoElement for FieldLoadFill {
    type Element = crate::primitives::ambient::Isolated<FieldLoadFill>;

    fn into_element(self) -> Self::Element {
        let style = gpui::StyleRefinement::default().absolute().inset_0();
        crate::primitives::ambient::isolated(self.id.clone(), style, self, draw_field_fill)
    }
}

fn draw_field_fill(field: &FieldLoadFill, window: &mut Window, cx: &mut App) -> AnyElement {
    let now = motion_clock::now();
    let still = cx.reduce_motion();
    let state = window.use_keyed_state(field.id.clone(), cx, |_, _| LoadFill::new(now));
    let (frame, shown, animating) = state.update(cx, |fill, _| {
        fill.sync(field.loading, field.progress, field.width, now, still);
        (fill.frame(now), fill.shown(now), fill.animating(now))
    });
    if animating {
        crate::primitives::ambient::frame(window, cx);
    }
    div()
        .size_full()
        .when(shown && frame.opacity > 0.0, |this| {
            this.child(layers(
                frame,
                field.color,
                field.width,
                field.height,
                field.radius,
            ))
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_front_shrinks_with_narrow_fields() {
        assert_eq!(
            front_of(1000.0),
            Front {
                tail: 120.0,
                cap: 72.0
            }
        );
        let narrow = front_of(150.0);
        assert!((narrow.tail - 60.0).abs() < 1e-4);
        assert!((narrow.cap - 36.0).abs() < 1e-4);
    }

    #[test]
    fn the_fill_keeps_its_floor_and_leaves_room_for_the_tail() {
        assert_eq!(filled_at(0.0, 600.0), FLOOR);
        assert!((filled_at(0.5, 600.0) - 0.5).abs() < 1e-6);
        assert!((filled_at(1.0, 600.0) - (1.0 - 120.0 / 600.0)).abs() < 1e-6);
        assert_eq!(filled_at(0.5, 0.0), FLOOR);
    }

    #[test]
    fn fades_run_full_over_the_body_then_fall_off_past_the_front() {
        let fade = fading_past(400.0, 120.0, &TAIL_FADE);
        assert_eq!(fade[0], (0.0, 1.0));
        assert!((fade[1].0 - 400.0 / 520.0).abs() < 1e-6);
        assert_eq!(fade.last().map(|s| s.1), Some(0.0));
        assert!((stop_at(&fade, 0.2) - 1.0).abs() < 1e-6);
        let plates = plates(400.0, 30.0);
        assert_eq!(plates.comet.fade[0], (0.0, 0.0));
        assert!((plates.tail.glow.last().unwrap().1 - TAIL_CEILING).abs() < 1e-6);
        let cap_glow = drop_line(&plates.cap.glow);
        assert!((cap_glow.last().unwrap().1 - 0.5).abs() < 1e-6);
        assert!((cap_glow.last().unwrap().0 - (1.0 - LINE / 30.0)).abs() < 1e-6);
        assert_eq!(plates.cap.glow.last(), Some(&(1.0, 1.0)));
    }

    #[test]
    fn short_loads_never_show_and_lasting_loads_fade_in_then_sweep_out() {
        let t0 = Instant::now();
        let mut fill = LoadFill::new(t0);
        fill.sync(true, 0.2, 500.0, t0, false);
        assert_eq!(fill.phase, Phase::Idle);
        fill.sync(false, 0.2, 500.0, t0 + Duration::from_millis(100), false);
        assert_eq!(fill.phase, Phase::Idle);
        assert!(!fill.shown(t0 + Duration::from_millis(100)));

        let start = t0 + Duration::from_millis(200);
        fill.sync(true, 0.3, 500.0, start, false);
        fill.sync(true, 0.3, 500.0, start + LASTING_AFTER, false);
        assert_eq!(fill.phase, Phase::Loading);
        let shown = start + LASTING_AFTER + SHOW;
        let frame = fill.frame(shown + PROGRESS);
        assert!((frame.opacity - 1.0).abs() < 1e-4);
        assert!((frame.filled - 0.3).abs() < 1e-4);
        assert_eq!(frame.comet, 0.0);

        let done = shown + Duration::from_millis(500);
        fill.sync(false, 1.0, 500.0, done, false);
        assert_eq!(fill.phase, Phase::Finishing);
        let swept = fill.frame(done + FINISH);
        assert!((swept.filled - 1.0).abs() < 1e-4 && (swept.comet - 1.0).abs() < 1e-4);
        assert!((swept.opacity - 1.0).abs() < 1e-4);
        let gone = done + FINISH + HOLD + HIDE;
        fill.sync(false, 1.0, 500.0, gone, false);
        assert_eq!(fill.phase, Phase::Idle);
        assert_eq!(fill.frame(gone).opacity, 0.0);
    }

    #[test]
    fn stalled_progress_starts_a_gentle_pulse() {
        let t0 = Instant::now();
        let mut fill = LoadFill::new(t0);
        fill.sync(true, 0.4, 500.0, t0, false);
        fill.sync(true, 0.4, 500.0, t0 + LASTING_AFTER, false);
        let quiet = t0 + LASTING_AFTER + PULSE_QUIET;
        assert_eq!(fill.pulse(quiet), 0.0);
        let peak = quiet + PULSE_PERIOD / 2;
        assert!((fill.pulse(peak) - 1.0).abs() < 1e-3);
        assert!((fill.frame(peak).opacity - PULSE_LOW).abs() < 1e-3);
        fill.sync(true, 0.5, 500.0, peak, false);
        let step = Duration::from_millis(8);
        let calming: Vec<f32> = (0..=40).map(|i| fill.pulse(peak + step * i)).collect();
        assert!((calming[0] - 1.0).abs() < 1e-3, "{calming:?}");
        assert!(
            calming
                .windows(2)
                .all(|w| w[1] <= w[0] + 1e-6 && w[0] - w[1] < 0.12),
            "new progress eases the pulse out from where it was, {calming:?}"
        );
        assert_eq!(fill.pulse(peak + PULSE_CALM), 0.0);
        let mut still = LoadFill::new(t0);
        still.sync(true, 0.4, 500.0, t0, true);
        still.sync(true, 0.4, 500.0, t0 + LASTING_AFTER, true);
        assert_eq!(still.pulse(t0 + Duration::from_secs(5)), 0.0);
    }

    #[test]
    fn a_load_that_starts_while_the_bar_still_shows_glides_back_from_where_it_is() {
        let t0 = Instant::now();
        let mut fill = LoadFill::new(t0);
        fill.sync(true, 0.3, 500.0, t0, false);
        fill.sync(true, 0.3, 500.0, t0 + LASTING_AFTER, false);
        let done = t0 + LASTING_AFTER + SHOW + PROGRESS;
        fill.sync(false, 1.0, 500.0, done, false);
        let again = done + FINISH + HOLD / 2;
        let full = fill.frame(again);
        assert!(
            full.opacity > 0.99 && (full.filled - 1.0).abs() < 1e-3,
            "{full:?}"
        );
        let step = Duration::from_millis(8);
        let frames: Vec<LoadFrame> = (0..=80)
            .map(|i| {
                let now = again + step * i;
                fill.sync(true, 0.1, 500.0, now, false);
                fill.frame(now)
            })
            .collect();
        assert_eq!(fill.phase, Phase::Loading);
        let largest = |pick: fn(&LoadFrame) -> f32| {
            frames
                .windows(2)
                .map(|w| (pick(&w[1]) - pick(&w[0])).abs())
                .fold(0.0, f32::max)
        };
        assert!(
            largest(|f| f.filled) < 0.1 && largest(|f| f.comet) < 0.1,
            "the bar glides from full back to the new load, {frames:?}"
        );
        assert!(largest(|f| f.opacity) < 0.1, "{frames:?}");
        let end = frames.last().expect("frames");
        assert!(
            (end.filled - 0.1).abs() < 1e-3 && end.comet == 0.0,
            "{end:?}"
        );
        assert!((end.opacity - 1.0).abs() < 1e-3, "{end:?}");
    }

    #[test]
    fn the_edge_glow_hangs_from_a_full_line_and_dies_out_well_before_its_bottom() {
        let height = 48.0;
        let stops = edge_glow(height);
        assert_eq!(stops[0], (0.0, 1.0));
        assert_eq!(stops[1], (LINE / height, 1.0));
        assert!((stops[2].1 - GLOW[GLOW.len() - 1].1).abs() < 1e-6);
        assert_eq!(stops.last(), Some(&(1.0, 0.0)));
        assert!(stops.windows(2).all(|pair| pair[0].0 <= pair[1].0));
        assert!(stops[2..].windows(2).all(|pair| pair[0].1 >= pair[1].1));
        for at in [0.75, 0.8, 0.9, 0.95] {
            assert!(stop_at(&stops, at) < 0.02, "alpha {at} too strong");
        }
        let tail = &stops[stops.len() - 2..];
        let slope_per_pt = (tail[0].1 - tail[1].1) / ((tail[1].0 - tail[0].0) * height);
        assert!(slope_per_pt < 0.001, "bottom slope {slope_per_pt}");
        assert_eq!(edge_glow(0.0)[1], (1.0, 1.0));
    }

    #[test]
    fn the_centred_fade_dies_out_softly_at_both_sides_and_is_full_in_the_middle() {
        let width = 280.0;
        let edge = 0.4;
        let fade = centred_fade(edge);
        assert_eq!(fade.first(), Some(&(0.0, 0.0)));
        assert_eq!(fade.last(), Some(&(1.0, 0.0)));
        assert!((stop_at(&fade, 0.5) - 1.0).abs() < 1e-6);
        assert!((stop_at(&fade, 0.2) - stop_at(&fade, 0.8)).abs() < 1e-5);
        assert!(fade.windows(2).all(|pair| pair[0].0 <= pair[1].0));
        for at in [0.03, 0.06, 0.94, 0.97] {
            assert!(stop_at(&fade, at) < 0.01, "side alpha at {at} too strong");
        }
        let outer = (fade[1].1 - fade[0].1) / ((fade[1].0 - fade[0].0) * width);
        assert!(outer < 0.001, "side slope {outer}");
    }

    #[test]
    fn the_edge_front_travels_with_the_fill_inside_the_softened_sides() {
        let width = 280.0;
        let side = centred_fade(0.4);
        let shapes = plates(width, 48.0);
        let lit = |filled: f32, at: f32| {
            stop_at(
                &front_fade(&shapes.cap, width, -width * (1.0 - filled), &side),
                at,
            )
        };
        assert!(lit(0.3, 0.6) < 0.05);
        assert!(lit(0.6, 0.6) > 0.5);
        assert!(lit(0.3, 0.45) < lit(0.6, 0.45));
        for filled in [0.1, 0.3, 0.6, 1.0] {
            let fade = front_fade(&shapes.cap, width, -width * (1.0 - filled), &side);
            assert_eq!(fade.first().map(|s| s.0), Some(0.0));
            assert_eq!(fade.last().map(|s| s.0), Some(1.0));
            assert!(fade.windows(2).all(|pair| pair[0].0 < pair[1].0));
            for at in [0.0, 0.03, 0.2, 0.5, 0.8, 0.97, 1.0] {
                assert!(stop_at(&fade, at) <= stop_at(&side, at) + 1e-5);
            }
        }
        let swept = front_fade(&shapes.comet, width, 0.0, &side);
        assert!(stop_at(&swept, 0.5) > 0.0);
        assert_eq!(stop_at(&swept, 0.0), 0.0);
        assert_eq!(
            front_fade(&shapes.cap, 0.0, 0.0, &side),
            vec![(0.0, 0.0), (1.0, 0.0)]
        );
    }

    #[test]
    fn the_tail_and_cap_parts_add_back_to_the_glow() {
        let glow = edge_glow(48.0);
        for ((tail, cap), whole) in tail_part(&glow).iter().zip(cap_part(&glow)).zip(&glow) {
            assert!(tail.1 <= TAIL_CEILING);
            assert!((tail.1 + cap.1 - whole.1).abs() < 1e-6);
        }
    }

    #[test]
    fn plates_drop_their_line_and_corners_fade_with_the_front() {
        assert_eq!(rim_radius(20.0, 30.0, 16.0), 10.0);
        let shapes = plates(400.0, 30.0);
        assert_eq!(drop_line(&shapes.cap.glow).len(), GLOW.len());
        assert!(fade_at(&shapes.cap, 400.0, 0.0, 8.0) > 0.99);
        assert_eq!(fade_at(&shapes.cap, 400.0, -1000.0, 8.0), 0.0);
    }

    fn render_quad_count(
        cx: &mut gpui::TestAppContext,
        width: f32,
        height: f32,
        build: impl Fn() -> gpui::Div + 'static,
    ) -> usize {
        use gpui::{AppContext as _, Context, Render};

        struct Host {
            width: f32,
            height: f32,
            build: Box<dyn Fn() -> gpui::Div>,
        }

        impl Render for Host {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                div()
                    .relative()
                    .w(gpui::px(self.width))
                    .h(gpui::px(self.height))
                    .child((self.build)())
            }
        }

        let handle = cx.add_window(|_, _| Host {
            width,
            height,
            build: Box::new(build),
        });
        cx.update_window(handle.into(), |_, window, _| {
            window.refresh();
        })
        .expect("window");
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, _| window.painted_quads().len())
            .expect("quads")
    }

    #[gpui::test]
    fn load_fill_layers_keep_quad_counts_bounded_across_phases(cx: &mut gpui::TestAppContext) {
        let color = gpui::hsla(0.8, 0.6, 0.5, 1.0);
        let hidden = render_quad_count(cx, 600.0, 30.0, move || {
            layers(
                LoadFrame {
                    filled: 0.55,
                    opacity: 0.0,
                    comet: 0.0,
                },
                color,
                600.0,
                30.0,
                8.0,
            )
        });
        assert_eq!(hidden, 0);

        let loading = render_quad_count(cx, 600.0, 30.0, move || {
            layers(
                LoadFrame {
                    filled: 0.55,
                    opacity: 1.0,
                    comet: 0.0,
                },
                color,
                600.0,
                30.0,
                8.0,
            )
        });
        assert!(
            loading > 0 && loading < 600,
            "loading emitted {loading} quads"
        );

        let finishing = render_quad_count(cx, 600.0, 30.0, move || {
            layers(
                LoadFrame {
                    filled: 0.72,
                    opacity: 1.0,
                    comet: 0.5,
                },
                color,
                600.0,
                30.0,
                8.0,
            )
        });
        assert!(
            finishing > 0 && finishing < 1100,
            "finishing emitted {finishing} quads"
        );

        let edge_hidden = render_quad_count(cx, 280.0, 48.0, move || {
            edge_layers(
                LoadFrame {
                    filled: 0.55,
                    opacity: 0.0,
                    comet: 0.0,
                },
                color,
                280.0,
                48.0,
                &centred_fade(0.4),
            )
        });
        assert_eq!(edge_hidden, 0);

        let edge_loading = render_quad_count(cx, 280.0, 48.0, move || {
            edge_layers(
                LoadFrame {
                    filled: 0.55,
                    opacity: 1.0,
                    comet: 0.0,
                },
                color,
                280.0,
                48.0,
                &centred_fade(0.4),
            )
        });
        assert!(
            edge_loading > 0 && edge_loading < 1400,
            "edge loading emitted {edge_loading} quads"
        );

        let edge_finishing = render_quad_count(cx, 280.0, 48.0, move || {
            edge_layers(
                LoadFrame {
                    filled: 0.72,
                    opacity: 1.0,
                    comet: 0.5,
                },
                color,
                280.0,
                48.0,
                &centred_fade(0.4),
            )
        });
        assert!(
            edge_finishing > 0 && edge_finishing < 2000,
            "edge finishing emitted {edge_finishing} quads"
        );
    }
}
