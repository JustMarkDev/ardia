use ardia_state::settings::PeekButtons;

use crate::content::peek_genie::GenieMesh;
use crate::content::peek_overlay::peek_geometry;
use crate::window::layout::Rect;

mod driver;
mod warp;

pub use driver::{DriveInput, PeekDriver, stage_input};
pub use warp::{Warp, WarpReach};

pub const OPEN_AT: f64 = 0.3;
pub const CLOSE_AT: f64 = -0.25;
pub const SPREAD_TO_TAB: f64 = 0.4;
pub const FULL_AT: f64 = 1.2;
pub const PROMOTED: f64 = SPREAD_TO_TAB * FULL_AT;
pub const READY_TIMEOUT: f64 = 0.15;
pub const FADE_SECONDS: f64 = 0.15;
pub const SCRIM_RESPONSE: f64 = 0.26;
pub const CLOSE_RESPONSE: f64 = 0.2;
pub const PROMOTE_RESPONSE: f64 = 0.22;
pub const SETTLE_RESPONSE: f64 = 0.2;
pub const START_SCALE: f64 = 0.12;
pub const SMALLEST_SCALE: f64 = 0.5;
pub const SOURCE_WIDTH: f32 = 28.0;
pub const SOURCE_HEIGHT: f32 = 18.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PeekSpring {
    pub value: f64,
    pub velocity: f64,
    pub target: f64,
    pub response: f64,
}

impl PeekSpring {
    pub const fn new(value: f64, response: f64) -> Self {
        PeekSpring {
            value,
            velocity: 0.0,
            target: value,
            response,
        }
    }

    pub fn aim(&mut self, target: f64, response: Option<f64>) {
        self.target = target;
        if let Some(response) = response {
            self.response = response;
        }
    }

    pub fn jump(&mut self, value: f64) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    pub fn step(&mut self, dt: f64) {
        if dt <= 0.0 || self.response <= 0.0 {
            return;
        }
        let w = 2.0 * std::f64::consts::PI / ardia_theme::plugin_style::response(self.response);
        let d0 = self.value - self.target;
        let v0 = self.velocity;
        let decay = (-w * dt).exp();
        let d = (d0 + (v0 + w * d0) * dt) * decay;
        self.velocity = (v0 - w * (v0 + w * d0) * dt) * decay;
        self.value = self.target + d;
    }

    pub fn settled(&self, tolerance: f64) -> bool {
        (self.value - self.target).abs() <= tolerance && self.velocity.abs() <= tolerance * 20.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub s: f32,
    pub tx: f32,
    pub ty: f32,
}

impl Affine {
    pub const IDENTITY: Affine = Affine {
        s: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    pub fn mapping(from: Rect, to: Rect) -> Affine {
        let s = if from.w > 0.0 { to.w / from.w } else { 1.0 };
        Affine {
            s,
            tx: to.x - s * from.x,
            ty: to.y - s * from.y,
        }
    }

    pub fn scale_about(s: f32, c: [f32; 2]) -> Affine {
        Affine {
            s,
            tx: c[0] - s * c[0],
            ty: c[1] - s * c[1],
        }
    }

    pub fn apply(&self, r: Rect) -> Rect {
        Rect::new(
            self.s * r.x + self.tx,
            self.s * r.y + self.ty,
            self.s * r.w,
            self.s * r.h,
        )
    }

    pub fn then(&self, next: Affine) -> Affine {
        Affine {
            s: next.s * self.s,
            tx: next.s * self.tx + next.tx,
            ty: next.s * self.ty + next.ty,
        }
    }

    pub fn apply_point(&self, p: [f32; 2]) -> [f32; 2] {
        [self.s * p[0] + self.tx, self.s * p[1] + self.ty]
    }

    pub fn is_identity(&self) -> bool {
        (self.s - 1.0).abs() < 1e-6 && self.tx.abs() < 1e-4 && self.ty.abs() < 1e-4
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StageGeometry {
    pub width: f32,
    pub height: f32,
    pub page: Rect,
    pub tab: Rect,
    pub rest: Rect,
    pub card: Rect,
    pub source: Rect,
    pub rest_radius: f32,
    pub rest_bottom_radius: f32,
    pub tab_top_radius: f32,
    pub tab_bottom_radius: f32,
}

impl StageGeometry {
    pub fn valid(&self) -> bool {
        let finite =
            |r: Rect| r.x.is_finite() && r.y.is_finite() && r.w.is_finite() && r.h.is_finite();
        [self.page, self.tab, self.rest, self.card, self.source]
            .into_iter()
            .all(finite)
            && self.width > 0.0
            && self.height > 0.0
            && self.page.w > 0.0
            && self.page.h > 0.0
            && self.tab.w > 0.0
            && self.tab.h > 0.0
            && self.rest.w > 0.0
            && self.card.w > 0.0
            && self.card.h > 0.0
    }

    fn same_placement(&self, other: &StageGeometry) -> bool {
        let mut moved = *other;
        moved.page = self.page;
        moved == *self
    }
}

#[derive(Clone, Copy, Debug)]
pub struct StageInput {
    pub width: f32,
    pub height: f32,
    pub page_top: f32,
    pub inset: f32,
    pub radius: f32,
    pub buttons: PeekButtons,
    pub from: Option<[f32; 2]>,
    pub at_tab_size: bool,
}

fn clamp_low_first(v: f32, lo: f32, hi: f32) -> f32 {
    v.min(hi.max(lo)).max(lo)
}

pub fn concentric_with_card(radius: f32, inset: f32) -> f32 {
    radius
        .max(0.0)
        .max(crate::little_ardia::small_chrome::SMALL_WINDOW_RADIUS - inset.max(0.0))
}

pub fn stage_geometry(o: StageInput) -> StageGeometry {
    let fitted = peek_geometry(o.width, o.height, o.page_top, o.inset, o.buttons);
    let tab = Rect::new(0.0, o.page_top, o.width, (o.height - o.page_top).max(1.0));
    let card = fitted.card;
    let at = o
        .from
        .unwrap_or([card.x + card.w / 2.0, card.y + card.h / 2.0]);
    let source = Rect::new(
        clamp_low_first(at[0] - SOURCE_WIDTH / 2.0, 0.0, o.width - SOURCE_WIDTH),
        clamp_low_first(at[1] - SOURCE_HEIGHT / 2.0, 0.0, o.height - SOURCE_HEIGHT),
        SOURCE_WIDTH,
        SOURCE_HEIGHT,
    );
    StageGeometry {
        width: o.width,
        height: o.height,
        page: if o.at_tab_size { tab } else { fitted.rest },
        tab,
        rest: fitted.rest,
        card,
        source,
        rest_radius: o.radius,
        rest_bottom_radius: concentric_with_card(o.radius, o.inset),
        tab_top_radius: if o.page_top > 0.0 { 0.0 } else { o.radius },
        tab_bottom_radius: o.radius,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PeekFrame {
    pub card: Affine,
    pub page: Affine,
    pub card_alpha: f32,
    pub chrome_alpha: f32,
    pub scrim_alpha: f32,
    pub top_radius: f32,
    pub bottom_radius: f32,
    pub shown_page: Rect,
    pub mesh: Option<GenieMesh>,
}

impl Default for PeekFrame {
    fn default() -> Self {
        PeekFrame {
            card: Affine::IDENTITY,
            page: Affine::IDENTITY,
            card_alpha: 0.0,
            chrome_alpha: 1.0,
            scrim_alpha: 0.0,
            top_radius: 0.0,
            bottom_radius: 0.0,
            shown_page: Rect::default(),
            mesh: None,
        }
    }
}

impl PeekFrame {
    pub fn at_rest(g: &StageGeometry) -> PeekFrame {
        let page = Affine::mapping(g.page, g.rest);
        PeekFrame {
            card: Affine::IDENTITY,
            page,
            card_alpha: 1.0,
            chrome_alpha: 1.0,
            scrim_alpha: 1.0,
            top_radius: g.rest_radius,
            bottom_radius: g.rest_bottom_radius,
            shown_page: g.rest,
            mesh: None,
        }
    }

    pub fn shown_card(&self, g: &StageGeometry) -> Rect {
        self.card.apply(g.card)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeekPhase {
    Idle,
    Waiting,
    Entering,
    Open,
    Gesture,
    Settling,
    Closing,
    Promoting,
    Finished,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeekEntrance {
    Genie,
    Affine,
    Fade,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeekOutcome {
    Closed,
    Promoted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinchResult {
    Open,
    Close,
    Stay,
}

#[derive(Clone, Copy, Debug)]
struct Fade {
    from: f64,
    to: f64,
    start: f64,
}

#[derive(Clone, Debug)]
pub struct PeekMotion {
    phase: PeekPhase,
    entrance: PeekEntrance,
    pub reduce: bool,
    pub warp: Warp,
    animated_entrance: bool,
    geometry: Option<StageGeometry>,
    m: PeekSpring,
    presence: PeekSpring,
    fade: Fade,
    clock: f64,
    waiting_since: f64,
    gesture_base: f64,
    gesture_sample: (f64, f64),
    outcome: Option<PeekOutcome>,
    reported: bool,
}

impl Default for PeekMotion {
    fn default() -> Self {
        PeekMotion {
            phase: PeekPhase::Idle,
            entrance: PeekEntrance::Affine,
            reduce: false,
            warp: Warp::default(),
            animated_entrance: true,
            geometry: None,
            m: PeekSpring::new(0.0, SETTLE_RESPONSE),
            presence: PeekSpring::new(1.0, SCRIM_RESPONSE),
            fade: Fade {
                from: 1.0,
                to: 1.0,
                start: 0.0,
            },
            clock: 0.0,
            waiting_since: 0.0,
            gesture_base: 0.0,
            gesture_sample: (0.0, 0.0),
            outcome: None,
            reported: false,
        }
    }
}

fn unit(v: f64) -> f64 {
    if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) }
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

fn lerp_rect(a: Rect, b: Rect, t: f32) -> Rect {
    let l = |x: f32, y: f32| x + (y - x) * t;
    Rect::new(l(a.x, b.x), l(a.y, b.y), l(a.w, b.w), l(a.h, b.h))
}

fn centre(r: Rect) -> [f32; 2] {
    [r.x + r.w / 2.0, r.y + r.h / 2.0]
}

pub fn rubber(e: f64) -> f64 {
    let knee = 2.0 - FULL_AT;
    if e <= knee {
        return e;
    }
    let u = unit((e - knee) / (2.0 * (FULL_AT - 1.0)));
    knee + (1.0 - knee) * (2.0 * u - u * u)
}

impl PeekMotion {
    pub fn phase(&self) -> PeekPhase {
        self.phase
    }

    pub fn entrance(&self) -> PeekEntrance {
        self.entrance
    }

    pub fn geometry(&self) -> Option<&StageGeometry> {
        self.geometry.as_ref()
    }

    pub fn animating(&self) -> bool {
        self.chrome_fading()
            || matches!(
                self.phase,
                PeekPhase::Waiting
                    | PeekPhase::Entering
                    | PeekPhase::Gesture
                    | PeekPhase::Settling
                    | PeekPhase::Closing
                    | PeekPhase::Promoting
            )
    }

    pub fn mid_gesture(&self) -> bool {
        matches!(self.phase, PeekPhase::Gesture | PeekPhase::Settling)
    }

    pub fn terminal(&self) -> bool {
        matches!(
            self.phase,
            PeekPhase::Idle | PeekPhase::Closing | PeekPhase::Promoting | PeekPhase::Finished
        )
    }

    pub fn begin(&mut self, now: f64, animated: bool) {
        let (reduce, can_warp, rides) = (self.reduce, self.warp.can, self.warp.chrome_rides);
        *self = PeekMotion {
            reduce,
            warp: Warp {
                chrome_rides: rides,
                ..Warp::able(can_warp)
            },
            ..PeekMotion::default()
        };
        self.animated_entrance = animated;
        self.phase = PeekPhase::Waiting;
        self.entrance = if reduce {
            PeekEntrance::Fade
        } else if can_warp {
            PeekEntrance::Genie
        } else {
            PeekEntrance::Affine
        };
        self.fade = Fade {
            from: 1.0,
            to: 1.0,
            start: now,
        };
        self.waiting_since = now;
        self.clock = now;
    }

    pub fn set_geometry(&mut self, next: StageGeometry, now: f64) {
        if !next.valid() || self.geometry == Some(next) {
            return;
        }
        let previous = self.geometry.replace(next);
        let Some(previous) = previous else {
            return;
        };
        if next.same_placement(&previous) {
            return;
        }
        if self.phase == PeekPhase::Entering {
            ardia_telemetry::counts::count("peek_entrance_interrupts");
        }
        match self.phase {
            PeekPhase::Entering | PeekPhase::Gesture | PeekPhase::Settling => self.snap_open(now),
            PeekPhase::Closing => self.finish(PeekOutcome::Closed),
            PeekPhase::Promoting => self.finish(PeekOutcome::Promoted),
            _ => {}
        }
    }

    pub fn mark_ready(&mut self, now: f64) {
        if self.phase == PeekPhase::Waiting && self.geometry.is_some() {
            self.start_entrance(now);
        }
    }

    pub fn take_outcome(&mut self) -> Option<PeekOutcome> {
        if self.reported {
            return None;
        }
        let outcome = self.outcome?;
        self.reported = true;
        ardia_telemetry::counts::count(match outcome {
            PeekOutcome::Closed => "peek_closes",
            PeekOutcome::Promoted => "peek_promotes",
        });
        Some(outcome)
    }

    pub fn close(&mut self, now: f64) -> bool {
        self.close_showing(now, None)
    }

    pub fn close_showing(&mut self, now: f64, drawn: Option<PeekFrame>) -> bool {
        if self.terminal() {
            return false;
        }
        self.clock = now;
        if self.phase == PeekPhase::Waiting {
            self.finish(PeekOutcome::Closed);
            return true;
        }
        let shown = drawn.unwrap_or_else(|| self.frame(now));
        self.phase = PeekPhase::Closing;
        if self.reduce {
            self.fade = Fade {
                from: self.fade_value(now),
                to: 0.0,
                start: now,
            };
        } else if self.warp.can && self.geometry.is_some() {
            self.start_genie_close(&shown, now);
        } else {
            self.presence.aim(0.0, Some(CLOSE_RESPONSE));
            self.m.aim(self.m.value.min(0.0), Some(CLOSE_RESPONSE));
        }
        true
    }

    pub fn promote(&mut self, now: f64) -> bool {
        if self.terminal() {
            return false;
        }
        self.clock = now;
        if self.phase == PeekPhase::Waiting {
            self.entrance = PeekEntrance::Affine;
            self.presence.jump(if self.reduce { 1.0 } else { 0.0 });
        }
        self.end_warp(now);
        self.phase = PeekPhase::Promoting;
        if self.reduce {
            self.m.jump(PROMOTED);
            self.presence.jump(1.0);
            self.fade = Fade {
                from: 1.0,
                to: 1.0,
                start: now,
            };
        } else {
            self.m.aim(PROMOTED, Some(PROMOTE_RESPONSE));
            self.presence.aim(1.0, Some(PROMOTE_RESPONSE));
        }
        true
    }

    pub fn gesture_began(&mut self, now: f64) -> bool {
        self.end_warp(now);
        match self.phase {
            PeekPhase::Entering | PeekPhase::Open | PeekPhase::Settling => self.clock = now,
            PeekPhase::Gesture => {}
            _ => return false,
        }
        self.phase = PeekPhase::Gesture;
        self.gesture_base = self.m.value;
        self.m.aim(self.m.value, None);
        self.m.velocity = 0.0;
        self.gesture_sample = (now, self.m.value);
        true
    }

    pub fn gesture_changed(&mut self, total: f64, now: f64) {
        if self.phase != PeekPhase::Gesture || self.reduce {
            return;
        }
        let value = (self.gesture_base + total).clamp(-1.0, 1.2);
        let dt = now - self.gesture_sample.0;
        if dt > 0.001 {
            self.m.velocity = 0.6 * self.m.velocity + 0.4 * (value - self.gesture_sample.1) / dt;
        }
        self.m.value = value;
        self.m.target = value;
        self.gesture_sample = (now, value);
    }

    pub fn gesture_ended(&mut self, total: f64, cancelled: bool, now: f64) -> PinchResult {
        if self.phase != PeekPhase::Gesture {
            return PinchResult::Stay;
        }
        let value = self.gesture_base + total;
        let result = if cancelled {
            PinchResult::Stay
        } else if value >= OPEN_AT {
            PinchResult::Open
        } else if value <= CLOSE_AT {
            PinchResult::Close
        } else {
            PinchResult::Stay
        };
        match result {
            PinchResult::Open => {
                self.promote(now);
            }
            PinchResult::Close => {
                self.close(now);
            }
            PinchResult::Stay => {
                self.phase = PeekPhase::Settling;
                self.m.aim(0.0, Some(SETTLE_RESPONSE));
            }
        }
        result
    }

    pub fn advance(&mut self, now: f64) {
        let dt = (now - self.clock).max(0.0);
        self.clock = now;
        match self.phase {
            PeekPhase::Waiting => {
                if self.geometry.is_some() && now - self.waiting_since >= READY_TIMEOUT {
                    ardia_telemetry::counts::count("peek_ready_timeouts");
                    self.start_entrance(now);
                }
            }
            PeekPhase::Entering => match self.entrance {
                PeekEntrance::Genie => self.advance_genie_entrance(now),
                PeekEntrance::Affine => {
                    self.presence.step(dt);
                    if self.presence.settled(1e-3) {
                        self.snap_open(now);
                    }
                }
                PeekEntrance::Fade => {
                    if self.fade_value(now) >= 1.0 {
                        self.snap_open(now);
                    }
                }
            },
            PeekPhase::Gesture => self.presence.step(dt),
            PeekPhase::Settling => {
                self.presence.step(dt);
                self.m.step(dt);
                if self.m.settled(5e-4) && self.presence.settled(1e-3) {
                    self.snap_open(now);
                }
            }
            PeekPhase::Closing if self.warp.close.is_some() => self.advance_genie_close(now),
            PeekPhase::Closing => {
                self.m.step(dt);
                self.presence.step(dt);
                let done = if self.reduce {
                    self.fade_value(now) <= 0.0
                } else {
                    self.presence.value <= 0.02
                };
                if done {
                    self.finish(PeekOutcome::Closed);
                }
            }
            PeekPhase::Promoting => {
                if self.reduce {
                    if now - self.fade.start >= FADE_SECONDS {
                        self.finish(PeekOutcome::Promoted);
                    }
                } else {
                    self.m.step(dt);
                    self.presence.step(dt);
                    if self.m.settled(4e-4) && self.presence.settled(1e-3) {
                        self.m.jump(PROMOTED);
                        self.presence.jump(1.0);
                        self.finish(PeekOutcome::Promoted);
                    }
                }
            }
            _ => {}
        }
    }

    pub fn frame(&self, now: f64) -> PeekFrame {
        let Some(g) = self.geometry else {
            return PeekFrame::default();
        };
        let base = Affine::mapping(g.page, g.rest);
        let mut f = PeekFrame {
            top_radius: g.rest_radius,
            bottom_radius: g.rest_bottom_radius,
            ..PeekFrame::default()
        };
        if self.phase == PeekPhase::Finished && self.outcome == Some(PeekOutcome::Promoted) {
            f.card_alpha = 1.0;
            f.chrome_alpha = 0.0;
            f.top_radius = g.tab_top_radius;
            f.bottom_radius = g.tab_bottom_radius;
            f.page = Affine::mapping(g.page, g.tab);
            f.shown_page = g.tab;
            return f;
        }
        if matches!(self.phase, PeekPhase::Waiting | PeekPhase::Idle)
            || self.phase == PeekPhase::Finished
        {
            f.page = base;
            f.shown_page = g.rest;
            return f;
        }
        if let Some(warped) = self.warp_frame(&g, base, now, f) {
            return warped;
        }
        let mv = self.m.value;
        let e = if mv >= 0.0 {
            rubber(mv / SPREAD_TO_TAB)
        } else {
            0.0
        };
        let expand = if mv >= 0.0 {
            Affine::mapping(g.rest, lerp_rect(g.rest, g.tab, e as f32))
        } else {
            Affine::scale_about(SMALLEST_SCALE.max(1.0 + mv) as f32, centre(g.card))
        };
        let a = self.presence.value;
        let cs = centre(g.card);
        let ss = centre(g.source);
        let gs = lerp(START_SCALE, 1.0, a) as f32;
        let a32 = a as f32;
        let to = [ss[0] + (cs[0] - ss[0]) * a32, ss[1] + (cs[1] - ss[1]) * a32];
        let card = expand.then(Affine {
            s: gs,
            tx: to[0] - gs * cs[0],
            ty: to[1] - gs * cs[1],
        });
        f.card = card;
        f.page = base.then(card);
        f.shown_page = f.page.apply(g.page);
        let ec = unit(e);
        let presence_alpha = if a < 0.35 { a.max(0.0) / 0.35 } else { 1.0 };
        let pinch_alpha = if mv < 0.0 { unit(1.0 + 1.6 * mv) } else { 1.0 };
        let fv = self.fade_value(now);
        f.card_alpha = unit(presence_alpha * pinch_alpha * fv) as f32;
        f.chrome_alpha = unit((1.0 - 1.6 * ec) * self.chrome_in_value(now)) as f32;
        let scrim_pinch = if mv >= 0.0 {
            1.0 - ec
        } else {
            unit(1.0 + 2.0 * mv)
        };
        f.scrim_alpha = unit(unit(a) * scrim_pinch * fv) as f32;
        if self.reduce && self.phase == PeekPhase::Promoting {
            let p = unit((now - self.fade.start) / FADE_SECONDS);
            f.card_alpha = 1.0;
            f.chrome_alpha = 0.0;
            f.scrim_alpha = (1.0 - p) as f32;
        }
        f.top_radius = lerp(f64::from(g.rest_radius), f64::from(g.tab_top_radius), ec) as f32;
        f.bottom_radius = lerp(
            f64::from(g.rest_bottom_radius),
            f64::from(g.tab_bottom_radius),
            ec,
        ) as f32;
        f
    }

    fn start_entrance(&mut self, now: f64) {
        if !self.animated_entrance {
            self.snap_open(now);
            return;
        }
        self.phase = PeekPhase::Entering;
        ardia_telemetry::counts::count(if self.reduce {
            "peek_entrances_fade"
        } else if self.warp.can {
            "peek_entrances_genie"
        } else {
            "peek_entrances_affine"
        });
        if self.reduce {
            self.entrance = PeekEntrance::Fade;
            self.fade = Fade {
                from: 0.0,
                to: 1.0,
                start: now,
            };
        } else if self.warp.can {
            self.entrance = PeekEntrance::Genie;
            self.warp.start = now;
        } else {
            self.entrance = PeekEntrance::Affine;
            self.presence.jump(0.0);
            self.presence.aim(1.0, Some(SCRIM_RESPONSE));
        }
    }

    fn snap_open(&mut self, now: f64) {
        self.phase = PeekPhase::Open;
        self.m.jump(0.0);
        self.presence.jump(1.0);
        self.fade = Fade {
            from: 1.0,
            to: 1.0,
            start: now,
        };
    }

    fn finish(&mut self, outcome: PeekOutcome) {
        self.phase = PeekPhase::Finished;
        self.outcome = Some(outcome);
    }

    fn fade_value(&self, now: f64) -> f64 {
        let p = unit((now - self.fade.start) / FADE_SECONDS);
        lerp(self.fade.from, self.fade.to, p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::peek_genie::{self, GENIE_COLUMNS};
    use ardia_state::TabId;

    fn stage() -> StageGeometry {
        stage_geometry(StageInput {
            width: 1200.0,
            height: 800.0,
            page_top: 40.0,
            inset: 9.0,
            radius: 10.0,
            buttons: PeekButtons::Top,
            from: Some([200.0, 150.0]),
            at_tab_size: false,
        })
    }

    fn run_until(m: &mut PeekMotion, from: f64, to: f64) -> f64 {
        let mut t = from;
        while t < to {
            t += 1.0 / 120.0;
            m.advance(t);
        }
        t
    }

    #[test]
    fn the_spring_matches_the_old_critically_damped_step() {
        let mut s = PeekSpring::new(0.0, 0.26);
        s.aim(1.0, None);
        s.step(0.26);
        let w = 2.0 * std::f64::consts::PI / 0.26;
        let expected = 1.0 - (1.0 + w * 0.26) * (-w * 0.26_f64).exp();
        assert!((s.value - expected).abs() < 1e-9);
    }

    #[test]
    fn a_peek_waits_then_zooms_from_the_link_and_settles_open() {
        let mut m = PeekMotion::default();
        m.begin(0.0, true);
        m.set_geometry(stage(), 0.0);
        assert_eq!(m.frame(0.0).card_alpha, 0.0);
        m.advance(0.1);
        assert_eq!(m.phase(), PeekPhase::Waiting);
        m.advance(0.15);
        assert_eq!(m.phase(), PeekPhase::Entering);
        let start = m.frame(0.15);
        assert!((start.card.s - START_SCALE as f32).abs() < 1e-3);
        let shown = start.shown_card(&stage());
        let source = stage().source;
        assert!((shown.x + shown.w / 2.0 - (source.x + source.w / 2.0)).abs() < 0.5);
        let t = run_until(&mut m, 0.15, 0.4);
        let mid = m.frame(t);
        assert!(mid.card.s > 0.9 && mid.card.s < 1.0);
        run_until(&mut m, t, 1.5);
        assert_eq!(m.phase(), PeekPhase::Open);
        let open = m.frame(1.5);
        assert!(open.card.is_identity());
        assert_eq!(open.scrim_alpha, 1.0);
    }

    #[test]
    fn closing_shrinks_back_to_the_link_and_reports_closed_once() {
        let mut m = PeekMotion::default();
        m.begin(0.0, false);
        m.set_geometry(stage(), 0.0);
        m.mark_ready(0.0);
        assert_eq!(m.phase(), PeekPhase::Open);
        assert!(m.close(1.0));
        assert!(!m.close(1.01));
        let t = run_until(&mut m, 1.0, 1.1);
        let f = m.frame(t);
        assert!(f.card.s < 1.0 && f.scrim_alpha < 1.0);
        run_until(&mut m, t, 2.0);
        assert_eq!(m.take_outcome(), Some(PeekOutcome::Closed));
        assert_eq!(m.take_outcome(), None);
    }

    #[test]
    fn promoting_grows_the_card_onto_the_tab() {
        let g = stage();
        let mut m = PeekMotion::default();
        m.begin(0.0, false);
        m.set_geometry(g, 0.0);
        m.mark_ready(0.0);
        assert!(m.promote(1.0));
        run_until(&mut m, 1.0, 3.0);
        assert_eq!(m.take_outcome(), Some(PeekOutcome::Promoted));
        let f = m.frame(3.0);
        let page = f.page.apply(g.page);
        assert!((page.w - g.tab.w).abs() < 0.5 && (page.y - g.tab.y).abs() < 0.5);
    }

    #[test]
    fn a_pinch_follows_and_commits_past_the_old_thresholds() {
        let g = stage();
        let mut m = PeekMotion::default();
        m.begin(0.0, false);
        m.set_geometry(g, 0.0);
        m.mark_ready(0.0);
        assert!(m.gesture_began(1.0));
        m.gesture_changed(-0.2, 1.05);
        let f = m.frame(1.05);
        assert!((f.card.s - 0.8).abs() < 1e-3);
        assert!(f.card_alpha < 1.0);
        assert_eq!(m.gesture_ended(-0.1, false, 1.1), PinchResult::Stay);
        assert_eq!(m.phase(), PeekPhase::Settling);
        run_until(&mut m, 1.1, 2.0);
        assert_eq!(m.phase(), PeekPhase::Open);
        assert!(m.gesture_began(2.0));
        assert_eq!(m.gesture_ended(0.35, false, 2.1), PinchResult::Open);
        assert_eq!(m.phase(), PeekPhase::Promoting);
    }

    #[test]
    fn reduced_motion_fades_instead_of_zooming() {
        let mut m = PeekMotion {
            reduce: true,
            ..PeekMotion::default()
        };
        m.begin(0.0, true);
        m.set_geometry(stage(), 0.0);
        m.mark_ready(0.0);
        assert_eq!(m.entrance(), PeekEntrance::Fade);
        let half = m.frame(0.075);
        assert!(half.card.is_identity());
        assert!((half.card_alpha - 0.5).abs() < 0.01);
        m.advance(0.2);
        assert_eq!(m.phase(), PeekPhase::Open);
        assert!(m.close(1.0));
        m.advance(1.2);
        assert_eq!(m.take_outcome(), Some(PeekOutcome::Closed));
    }

    #[test]
    fn closing_while_waiting_finishes_at_once() {
        let mut m = PeekMotion::default();
        m.begin(0.0, true);
        m.set_geometry(stage(), 0.0);
        assert!(m.close(0.05));
        assert_eq!(m.take_outcome(), Some(PeekOutcome::Closed));
    }

    #[test]
    fn the_rubber_band_reaches_the_tab_at_full_spread() {
        assert_eq!(rubber(0.5), 0.5);
        assert!((rubber(PROMOTED / SPREAD_TO_TAB) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn the_driver_skips_the_entrance_for_a_peek_opened_out_of_sight() {
        let mut d = PeekDriver::default();
        let now = d.epoch;
        let peek = TabId::new("p");
        fn input<'a>(peek: Option<&'a TabId>, hidden: Option<&'a TabId>) -> DriveInput<'a> {
            DriveInput {
                peek,
                hidden_peek: hidden,
                ready: false,
                reduce: false,
                warp: WarpReach::Zoom,
                stage: Some(StageInput {
                    width: 1200.0,
                    height: 800.0,
                    page_top: 0.0,
                    inset: 9.0,
                    radius: 10.0,
                    buttons: PeekButtons::Top,
                    from: None,
                    at_tab_size: false,
                }),
            }
        }
        d.drive(input(None, Some(&peek)), now);
        d.drive(input(Some(&peek), None), now);
        d.drive(
            input(Some(&peek), None),
            now + std::time::Duration::from_millis(200),
        );
        assert_eq!(d.motion().phase(), PeekPhase::Open);
    }

    #[test]
    fn a_peek_taken_away_while_it_waits_stops_animating() {
        let mut d = PeekDriver::default();
        let now = d.epoch;
        let peek = TabId::new("p");
        fn input(peek: Option<&TabId>) -> DriveInput<'_> {
            DriveInput {
                peek,
                hidden_peek: None,
                ready: false,
                reduce: false,
                warp: WarpReach::Zoom,
                stage: None,
            }
        }
        d.drive(input(Some(&peek)), now);
        assert_eq!(d.motion().phase(), PeekPhase::Waiting);
        d.drive(input(None), now);
        assert!(!d.motion().animating());
    }

    fn warping_motion() -> PeekMotion {
        let mut m = PeekMotion {
            warp: Warp::able(true),
            ..PeekMotion::default()
        };
        m.begin(0.0, true);
        m.set_geometry(stage(), 0.0);
        m.mark_ready(0.0);
        m
    }

    fn max_gap(a: &GenieMesh, b: &GenieMesh) -> f32 {
        a.points
            .iter()
            .zip(b.points.iter())
            .map(|(p, q)| (p[0] - q[0]).abs().max((p[1] - q[1]).abs()))
            .fold(0.0, f32::max)
    }

    #[test]
    fn a_window_that_can_warp_opens_the_peek_with_a_genie_out_of_the_link() {
        let g = stage();
        let mut m = warping_motion();
        assert_eq!(m.phase(), PeekPhase::Entering);
        assert_eq!(m.entrance(), PeekEntrance::Genie);
        assert!(m.warping());
        let first = m.frame(0.0);
        let mesh = first.mesh.expect("the entrance is a mesh");
        let neck = peek_genie::neck(g.card, g.source);
        assert!(mesh.bounds().w <= neck.w + 1e-3 && mesh.bounds().h <= neck.h + 1e-3);
        assert_eq!(first.card_alpha, 1.0);
        assert_eq!(first.chrome_alpha, 0.0);
        assert!(first.card.is_identity());
        let t = run_until(&mut m, 0.0, 0.08);
        let mid = m.frame(t).mesh.expect("still warping");
        let top = mid.at(0, GENIE_COLUMNS)[0] - mid.at(0, 0)[0];
        let bottom =
            mid.at(peek_genie::GENIE_ROWS, GENIE_COLUMNS)[0] - mid.at(peek_genie::GENIE_ROWS, 0)[0];
        assert!(
            bottom > top + 1.0,
            "the rows far from the link lead: {top} {bottom}"
        );
        let t = run_until(&mut m, t, 0.55);
        assert_eq!(m.phase(), PeekPhase::Open);
        let landed = m.frame(t);
        assert!(landed.mesh.is_none());
        assert_eq!(
            landed.chrome_alpha, 1.0,
            "the chrome is whole as the Genie lands"
        );
        assert!(!m.animating(), "nothing fades in after the Genie");
    }

    #[test]
    fn the_card_chrome_reveals_while_the_genie_unfolds_and_is_whole_when_it_looks_flat() {
        let g = stage();
        let rest = peek_genie::rest_grid(g.card);
        let mut m = warping_motion();
        let (mut previous, mut revealed_while_moving) = (0.0f32, false);
        for step in 0..=120 {
            let t = f64::from(step) / 240.0;
            m.advance(t);
            let f = m.frame(t);
            let Some(mesh) = f.mesh else {
                assert_eq!(f.chrome_alpha, 1.0, "landed at {t}");
                break;
            };
            assert!(
                f.chrome_alpha >= previous,
                "the chrome never dims while opening ({t})"
            );
            previous = f.chrome_alpha;
            let off = max_gap(&mesh, &rest);
            if off > 5.0 && f.chrome_alpha > 0.05 {
                revealed_while_moving = true;
            }
            if off <= peek_genie::CHROME_FLUSH_PX {
                assert!(
                    f.chrome_alpha > 0.99,
                    "a flat card shows its chrome ({t}, {})",
                    f.chrome_alpha
                );
            }
            if off >= peek_genie::CHROME_REVEAL_PX {
                assert_eq!(
                    f.chrome_alpha, 0.0,
                    "no card frame floats around a page {off} px away ({t})"
                );
            }
        }
        assert!(
            revealed_while_moving,
            "the chrome begins revealing while the page still moves"
        );
    }

    #[test]
    fn closing_fades_the_chrome_over_its_first_moments_instead_of_cutting_it() {
        let mut m = warping_motion();
        let t = run_until(&mut m, 0.0, 1.0);
        assert_eq!(m.frame(t).chrome_alpha, 1.0);
        assert!(m.close(t));
        assert_eq!(
            m.frame(t).chrome_alpha,
            1.0,
            "the close starts from the whole chrome"
        );
        let mid = m
            .frame(t + peek_genie::CHROME_CLOSE_FADE / 2.0)
            .chrome_alpha;
        assert!(
            mid > 0.2 && mid < 0.8,
            "half way the chrome is half faded: {mid}"
        );
        assert_eq!(m.frame(t + peek_genie::CHROME_CLOSE_FADE).chrome_alpha, 0.0);
        let rest = peek_genie::rest_grid(stage().card);
        for held in [
            0.0,
            peek_genie::CHROME_CLOSE_FADE / 2.0,
            peek_genie::CHROME_CLOSE_FADE,
        ] {
            let mesh = m.frame(t + held).mesh.expect("the close warps");
            assert!(
                max_gap(&mesh, &rest) < 0.01,
                "the page holds flat until its chrome is gone ({held})"
            );
        }
        let folding = m.frame(t + peek_genie::CHROME_CLOSE_FADE + 0.02);
        assert!(max_gap(&folding.mesh.expect("folding"), &rest) > 1.0);
        assert_eq!(folding.chrome_alpha, 0.0);
        assert_eq!(
            m.frame(t + 2.0 / 60.0).chrome_alpha,
            0.0,
            "gone within two frames"
        );
    }

    #[test]
    fn landing_the_genie_early_keeps_the_chrome_where_it_was() {
        let mut m = warping_motion();
        let mut t = 0.0;
        while m.frame(t).chrome_alpha < 0.3 && t < 1.0 {
            t += 1.0 / 240.0;
            m.advance(t);
        }
        let shown = m.frame(t).chrome_alpha;
        assert!(shown > 0.0 && shown < 1.0, "mid reveal: {shown}");
        assert!(m.gesture_began(t));
        assert!((m.frame(t).chrome_alpha - shown).abs() < 0.01);
    }

    #[test]
    fn chrome_that_rides_the_mesh_stays_hidden_live_and_folds_with_the_page_at_once() {
        let rest = peek_genie::rest_grid(stage().card);
        let mut m = PeekMotion {
            warp: Warp {
                chrome_rides: true,
                ..Warp::able(true)
            },
            ..PeekMotion::default()
        };
        m.begin(0.0, true);
        m.set_geometry(stage(), 0.0);
        m.mark_ready(0.0);
        assert!(m.warp.chrome_rides, "a new Peek keeps riding");
        let mut t = 0.0;
        let mut warped = 0;
        while m.phase() == PeekPhase::Entering && t < 1.0 {
            let f = m.frame(t);
            assert!(f.mesh.is_some(), "the entrance warps at {t}");
            assert_eq!(f.chrome_alpha, 0.0, "no live chrome over the sheet at {t}");
            warped += 1;
            t += 1.0 / 120.0;
            m.advance(t);
        }
        assert!(warped > 10);
        let landed = m.frame(t);
        assert!(landed.mesh.is_none());
        assert_eq!(landed.chrome_alpha, 1.0, "the live chrome takes over whole");
        assert!(!m.animating());
        assert!(m.close(t));
        let first = m.frame(t);
        assert_eq!(first.chrome_alpha, 0.0, "the sheet carries the chrome away");
        assert!(max_gap(&first.mesh.expect("the close warps"), &rest) < 0.01);
        let folding = m.frame(t + 0.02);
        assert!(
            max_gap(&folding.mesh.expect("folding"), &rest) > 1.0,
            "nothing holds the fold back"
        );
        while m.phase() == PeekPhase::Closing && t < 3.0 {
            assert_eq!(m.frame(t).chrome_alpha, 0.0, "closing at {t}");
            t += 1.0 / 120.0;
            m.advance(t);
        }
        assert_eq!(m.phase(), PeekPhase::Finished);
    }

    #[test]
    fn a_window_that_cannot_warp_keeps_the_zoom() {
        let mut m = PeekMotion::default();
        m.begin(0.0, true);
        m.set_geometry(stage(), 0.0);
        m.mark_ready(0.0);
        assert_eq!(m.entrance(), PeekEntrance::Affine);
        assert!(m.frame(0.05).mesh.is_none());
        let mut reduced = PeekMotion {
            reduce: true,
            warp: Warp::able(true),
            ..PeekMotion::default()
        };
        reduced.begin(0.0, true);
        reduced.set_geometry(stage(), 0.0);
        reduced.mark_ready(0.0);
        assert_eq!(reduced.entrance(), PeekEntrance::Fade);
        assert!(reduced.frame(0.05).mesh.is_none());
    }

    #[test]
    fn closing_folds_the_card_back_into_the_link_without_a_jump() {
        let g = stage();
        let mut m = warping_motion();
        let t = run_until(&mut m, 0.0, 1.0);
        assert_eq!(m.phase(), PeekPhase::Open);
        assert!(m.close(t));
        assert!(m.warping());
        let first = m.frame(t).mesh.expect("the close is a mesh");
        assert!(max_gap(&first, &peek_genie::rest_grid(g.card)) < 0.01);
        let t2 = run_until(&mut m, t, t + 0.1);
        let mid = m.frame(t2);
        assert!(mid.mesh.is_some() && mid.scrim_alpha < 1.0);
        run_until(&mut m, t2, t + 0.6);
        assert_eq!(m.take_outcome(), Some(PeekOutcome::Closed));
        assert_eq!(m.take_outcome(), None);
    }

    #[test]
    fn closing_during_the_genie_starts_from_what_was_on_screen() {
        let mut m = warping_motion();
        let t = run_until(&mut m, 0.0, 0.07);
        let shown = m.frame(t).mesh.expect("warping");
        assert!(m.close(t));
        let first = m.frame(t).mesh.expect("closing warps");
        assert!(max_gap(&first, &shown) < 0.01);
        run_until(&mut m, t, t + 0.6);
        assert_eq!(m.take_outcome(), Some(PeekOutcome::Closed));
    }

    #[test]
    fn a_pinch_or_open_as_tab_during_the_genie_ends_the_warp() {
        let mut m = warping_motion();
        let t = run_until(&mut m, 0.0, 0.05);
        assert!(m.gesture_began(t));
        assert_eq!(m.phase(), PeekPhase::Gesture);
        assert!(m.frame(t).mesh.is_none());
        let mut p = warping_motion();
        let t = run_until(&mut p, 0.0, 0.05);
        assert!(p.promote(t));
        assert_eq!(p.phase(), PeekPhase::Promoting);
        assert!(p.frame(t).mesh.is_none());
    }

    #[test]
    fn losing_the_mesh_mid_motion_falls_back_to_the_zoom() {
        let mut m = warping_motion();
        let t = run_until(&mut m, 0.0, 0.05);
        m.warp.can = false;
        m.advance(t + 0.01);
        assert_eq!(m.entrance(), PeekEntrance::Affine);
        assert!(m.frame(t + 0.01).mesh.is_none());
        let mut c = warping_motion();
        let t = run_until(&mut c, 0.0, 1.0);
        assert!(c.close(t));
        c.warp.can = false;
        let t = run_until(&mut c, t, t + 0.02);
        assert!(c.frame(t).mesh.is_none());
        run_until(&mut c, t, t + 1.0);
        assert_eq!(c.take_outcome(), Some(PeekOutcome::Closed));
    }

    #[test]
    fn every_frame_of_open_and_close_keeps_the_mesh_finite_and_in_order() {
        for (x, y) in [
            (20.0, 20.0),
            (600.0, 400.0),
            (1180.0, 780.0),
            (40.0, 760.0),
            (1100.0, 60.0),
        ] {
            let mut m = PeekMotion {
                warp: Warp::able(true),
                ..PeekMotion::default()
            };
            m.begin(0.0, true);
            m.set_geometry(
                stage_geometry(StageInput {
                    width: 1200.0,
                    height: 800.0,
                    page_top: 40.0,
                    inset: 9.0,
                    radius: 10.0,
                    buttons: PeekButtons::Top,
                    from: Some([x, y]),
                    at_tab_size: false,
                }),
                0.0,
            );
            m.mark_ready(0.0);
            let mut previous: Option<GenieMesh> = None;
            for step in 1..=168 {
                let t = f64::from(step) / 120.0;
                if step == 84 {
                    assert!(m.close(t));
                }
                m.advance(t);
                let f = m.frame(t);
                if let Some(mesh) = f.mesh {
                    assert!(
                        mesh.points
                            .iter()
                            .all(|p| p[0].is_finite() && p[1].is_finite())
                    );
                    for r in 1..=peek_genie::GENIE_ROWS {
                        assert!(mesh.at(r, 0)[1] >= mesh.at(r - 1, 0)[1] - 1e-3);
                    }
                    if let Some(previous) = previous {
                        assert!(max_gap(&mesh, &previous) < 300.0, "({x}, {y}) jumps at {t}");
                    }
                    previous = Some(mesh);
                } else {
                    previous = None;
                }
                assert!((0.0..=1.0).contains(&f.card_alpha));
                assert!((0.0..=1.0).contains(&f.scrim_alpha));
            }
            assert_eq!(m.take_outcome(), Some(PeekOutcome::Closed), "({x}, {y})");
        }
    }

    #[test]
    fn a_close_from_mid_entrance_keeps_every_row_in_order() {
        let mut m = PeekMotion {
            warp: Warp::able(true),
            ..PeekMotion::default()
        };
        m.begin(0.0, true);
        m.set_geometry(
            stage_geometry(StageInput {
                width: 1200.0,
                height: 800.0,
                page_top: 40.0,
                inset: 9.0,
                radius: 10.0,
                buttons: PeekButtons::Top,
                from: Some([200.0, 219.0]),
                at_tab_size: false,
            }),
            0.0,
        );
        m.mark_ready(0.0);
        let t = run_until(&mut m, 0.0, 0.05);
        assert!(m.close(t));
        for step in 1..=72 {
            let now = t + f64::from(step) / 240.0;
            m.advance(now);
            let Some(mesh) = m.frame(now).mesh else {
                break;
            };
            for r in 1..=peek_genie::GENIE_ROWS {
                assert!(
                    mesh.at(r, 0)[1] >= mesh.at(r - 1, 0)[1],
                    "row {r} passes the one above it at {now}"
                );
            }
        }
    }

    #[test]
    fn a_genie_close_that_loses_the_mesh_keeps_the_chrome_hidden() {
        let mut m = warping_motion();
        let t = run_until(&mut m, 0.0, 1.0);
        assert!(m.close(t));
        m.warp.can = false;
        let mut now = t;
        for _ in 0..12 {
            now += 1.0 / 120.0;
            m.advance(now);
            if m.phase() == PeekPhase::Finished {
                break;
            }
            assert_eq!(m.frame(now).chrome_alpha, 0.0);
        }
    }

    #[test]
    fn a_close_starts_from_the_frame_last_drawn_not_one_never_shown() {
        let mut d = PeekDriver::default();
        let start = d.epoch;
        let peek = TabId::new("p");
        let input = |peek| DriveInput {
            peek: Some(peek),
            hidden_peek: None,
            ready: true,
            reduce: false,
            warp: WarpReach::Page,
            stage: Some(StageInput {
                width: 1200.0,
                height: 800.0,
                page_top: 40.0,
                inset: 9.0,
                radius: 10.0,
                buttons: PeekButtons::Top,
                from: Some([150.0, 120.0]),
                at_tab_size: false,
            }),
        };
        let ms = std::time::Duration::from_millis;
        d.drive(input(&peek), start);
        d.drive(input(&peek), start + ms(50));
        let drawn = d
            .frame()
            .and_then(|f| f.mesh)
            .expect("the entrance is drawn as a mesh");
        assert!(d.close(start + ms(80)));
        let t = d.secs(start + ms(80));
        let first = d.motion().frame(t).mesh.expect("the close warps");
        assert!(max_gap(&first, &drawn) < 0.01);
    }

    #[test]
    fn a_warp_keeps_the_chrome_it_started_with_whatever_the_shot_does_meanwhile() {
        let mut d = PeekDriver::default();
        let start = d.epoch;
        let peek = TabId::new("p");
        let input = |peek, warp| DriveInput {
            peek: Some(peek),
            hidden_peek: None,
            ready: true,
            reduce: false,
            warp,
            stage: Some(StageInput {
                width: 1200.0,
                height: 800.0,
                page_top: 40.0,
                inset: 9.0,
                radius: 10.0,
                buttons: PeekButtons::Top,
                from: Some([150.0, 120.0]),
                at_tab_size: false,
            }),
        };
        let ms = std::time::Duration::from_millis;
        d.drive(input(&peek, WarpReach::Card), start);
        assert!(d.motion().warping() && d.motion().warp.chrome_rides);
        d.drive(input(&peek, WarpReach::Page), start + ms(50));
        assert!(d.motion().warping());
        assert!(
            d.motion().warp.chrome_rides,
            "a stale shot can't end a ride mid warp"
        );
        assert_eq!(d.frame().map(|f| f.chrome_alpha), Some(0.0));
        d.drive(input(&peek, WarpReach::Page), start + ms(2000));
        d.drive(input(&peek, WarpReach::Page), start + ms(2016));
        assert!(!d.motion().warping());
        assert!(
            !d.motion().warp.chrome_rides,
            "at rest the ride follows the shot"
        );
        d.drive(input(&peek, WarpReach::Card), start + ms(2100));
        assert!(d.close(start + ms(2110)));
        d.drive(input(&peek, WarpReach::Page), start + ms(2130));
        assert!(d.motion().warping() && d.motion().warp.chrome_rides);
    }

    #[test]
    fn the_first_warp_frame_carries_a_fresh_chrome_sheet_light_or_dark_even_as_the_page_loads() {
        use crate::content::peek_card::{ChromeShot, ShotNeed, shot_key};
        use crate::content::peek_warp::peek_warp;
        use ardia_state::{ProfileId, WindowId};
        let card = crate::window::layout::Rect::new(0.0, 0.0, 1200.0, 800.0);
        for dark in [false, true] {
            let mut tab = ardia_state::tabs::Tab::new(
                TabId::new("p"),
                WindowId::new("w"),
                ProfileId::default_profile(),
                "https://example.org/",
                0,
            );
            tab.live.loading = true;
            let mut d = PeekDriver::default();
            let start = d.epoch;
            let mut sink = ChromeShot::default();
            let mut first_warp = None;
            for frame in 0..40u64 {
                if frame == 1 {
                    tab.live.loading = false;
                    tab.title = "Example Domain".into();
                }
                let key = shot_key(&tab, card, u64::from(dark), PeekButtons::Top, 2.0);
                let need = ShotNeed {
                    key: Some(key),
                    shot: sink.key,
                    has_image: sink.rides_for(&tab),
                    warping: d.motion().warping(),
                    opening: d.motion().phase() == PeekPhase::Waiting,
                    steady_for: 0.0,
                };
                let now = start + std::time::Duration::from_millis(frame * 16);
                d.drive(
                    DriveInput {
                        peek: Some(&tab.id),
                        hidden_peek: None,
                        ready: need.ready(),
                        reduce: false,
                        warp: WarpReach::of(true, need.rides()),
                        stage: Some(StageInput {
                            width: 1200.0,
                            height: 800.0,
                            page_top: 40.0,
                            inset: 9.0,
                            radius: 10.0,
                            buttons: PeekButtons::Top,
                            from: Some([900.0, 640.0]),
                            at_tab_size: false,
                        }),
                    },
                    now,
                );
                if first_warp.is_none() && d.motion().warping() {
                    first_warp = Some((
                        frame,
                        key,
                        d.motion().warp.chrome_rides,
                        d.frame().expect("a warp frame"),
                    ));
                }
                if let Some(wanted) = need.wanted() {
                    sink = ChromeShot {
                        key: wanted,
                        tab: tab.id.as_str().to_owned(),
                        image: Some(std::sync::Arc::new(image::RgbaImage::new(2, 2))),
                        bounds: card,
                    };
                }
            }
            let (frame, key, rides, warped) = first_warp.expect("the Peek opens");
            assert!(
                frame >= 2,
                "dark {dark}: opened before the loaded chrome was drawn"
            );
            assert_eq!(
                sink.key, key,
                "dark {dark}: the sheet is the chrome on screen"
            );
            assert!(rides, "dark {dark}: the first warp frame rides the sheet");
            assert_eq!(
                warped.chrome_alpha, 0.0,
                "dark {dark}: no live chrome over the sheet"
            );
            let warp = peek_warp(&warped, card, 40.0, dark, Some(&sink)).expect("frame one warps");
            assert!(
                warp.underlay.is_some(),
                "dark {dark}: frame one carries the chrome sheet"
            );
        }
    }
}
