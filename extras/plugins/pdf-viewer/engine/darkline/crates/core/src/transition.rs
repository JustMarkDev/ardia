//! Page transitions (`/Trans`), presentation chrome (`/PageMode`) and the compositor math every
//! platform draws from.
//!
//! ISO 32000-2 12.4.4.1 Table 164: twelve styles, each a function of the normalised time
//! `t = (now - start) / D`. The core computes the frame; a platform only draws it, so the same
//! PDF looks the same on desktop, web, iOS and Android. Progress is linear: the standard defines
//! a duration, not an easing curve.

/// The `/S` styles of ISO 32000-2 Table 164. `Replace` (`/R`) is the default and a cut.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum TransitionStyle {
    Split,
    Blinds,
    Box,
    Wipe,
    Dissolve,
    Glitter,
    /// `/R`: no effect; `/D` is ignored.
    #[default]
    Replace,
    Fly,
    Push,
    Cover,
    Uncover,
    Fade,
}

impl TransitionStyle {
    /// The `/S` name, byte-exact (`Replace` is `/R`). Unknown names are a cut, never a timer.
    pub fn as_pdf_name(&self) -> &'static str {
        match self {
            Self::Split => "Split",
            Self::Blinds => "Blinds",
            Self::Box => "Box",
            Self::Wipe => "Wipe",
            Self::Dissolve => "Dissolve",
            Self::Glitter => "Glitter",
            Self::Replace => "R",
            Self::Fly => "Fly",
            Self::Push => "Push",
            Self::Cover => "Cover",
            Self::Uncover => "Uncover",
            Self::Fade => "Fade",
        }
    }

    /// Exact, case-sensitive, as PDF names are. An unknown or malformed name falls back to the
    /// table's own default, `R`.
    pub fn from_pdf_name(s: &str) -> Self {
        match s {
            "Split" => Self::Split,
            "Blinds" => Self::Blinds,
            "Box" => Self::Box,
            "Wipe" => Self::Wipe,
            "Dissolve" => Self::Dissolve,
            "Glitter" => Self::Glitter,
            "Fly" => Self::Fly,
            "Push" => Self::Push,
            "Cover" => Self::Cover,
            "Uncover" => Self::Uncover,
            "Fade" => Self::Fade,
            _ => Self::Replace,
        }
    }
}

/// `/Dm`: Split and Blinds only. `H` means horizontal lines, so a horizontal Split divides
/// top/bottom and a horizontal Blinds' slats open downward.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum TransitionDimension {
    #[default]
    Horizontal,
    Vertical,
}

impl TransitionDimension {
    pub fn as_pdf_name(&self) -> &'static str {
        match self {
            Self::Horizontal => "H",
            Self::Vertical => "V",
        }
    }
    pub fn from_pdf_name(s: &str) -> Self {
        if s == "V" { Self::Vertical } else { Self::Horizontal }
    }
}

/// `/M`: inward from the edges (`I`) or outward from the centre (`O`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum TransitionMotion {
    #[default]
    Inward,
    Outward,
}

impl TransitionMotion {
    pub fn as_pdf_name(&self) -> &'static str {
        match self {
            Self::Inward => "I",
            Self::Outward => "O",
        }
    }
    pub fn from_pdf_name(s: &str) -> Self {
        if s == "O" { Self::Outward } else { Self::Inward }
    }
}

/// `/Di`: degrees counterclockwise from left to right, one of 0, 90, 180, 270, 315; or `/None`,
/// which only Fly reads (a centre scale with no travel).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum TransitionDirection {
    Degrees(u16),
    None,
}

impl Default for TransitionDirection {
    fn default() -> Self {
        Self::Degrees(0)
    }
}

impl TransitionDirection {
    /// The degrees, when this is a direction. `None` has no angle.
    pub fn degrees(self) -> Option<u16> {
        match self {
            Self::Degrees(d) => Some(d),
            Self::None => None,
        }
    }

    /// A number snapped to the table's closed set (a real like 90.0 is legal; 45 is not) and to
    /// the nearest angle across 0/360, else 0.
    pub fn from_degrees(v: f32) -> Self {
        if !v.is_finite() {
            return Self::Degrees(0);
        }
        let d = v.rem_euclid(360.0);
        for c in [0.0_f32, 90.0, 180.0, 270.0, 315.0] {
            let raw = (d - c).abs();
            if raw.min(360.0 - raw) <= 0.5 {
                return Self::Degrees(c as u16);
            }
        }
        Self::Degrees(0)
    }

    /// 315 is a Glitter and diagonal-Wipe direction; travel styles treat it as 0.
    fn travel_degrees(self) -> u16 {
        match self {
            Self::Degrees(d @ (0 | 90 | 180 | 270)) => d,
            _ => 0,
        }
    }
}

/// The longest a hostile `/D` may run, and the shortest a moving style may.
pub const TRANSITION_MAX_SECS: f32 = 60.0;
pub const TRANSITION_MIN_SECS: f32 = 0.01;
/// The reduced-motion fade `DESIGN.md` asks for.
pub const REDUCED_FADE_MAX: f32 = 0.15;

fn duration_or_default(d: f32) -> f32 {
    if d.is_finite() && d > 0.0 { d.clamp(TRANSITION_MIN_SECS, TRANSITION_MAX_SECS) } else { 1.0 }
}

/// One page's transition dictionary, normalised but not applied to a style.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PageTransition {
    pub style: TransitionStyle,
    /// `/D`, seconds. `Replace` ignores it (its effective duration is 0).
    pub duration: f32,
    pub dimension: TransitionDimension,
    pub motion: TransitionMotion,
    pub direction: TransitionDirection,
    /// `/SS`, Fly's start/end scale.
    pub scale: f32,
    /// `/B`, Fly's opaque rectangular patch.
    pub opaque: bool,
}

impl Default for PageTransition {
    fn default() -> Self {
        Self {
            style: TransitionStyle::Replace,
            duration: 1.0,
            dimension: TransitionDimension::Horizontal,
            motion: TransitionMotion::Inward,
            direction: TransitionDirection::Degrees(0),
            scale: 1.0,
            opaque: false,
        }
    }
}

impl PageTransition {
    /// Clamped to what a viewer may play: finite durations in 0.01..=60 s, a positive finite
    /// `/SS`, a direction from the table, and `/None` only where it means something (Fly with a
    /// scale change; otherwise it is 0, and a Fly with `/SS 1` is a cut).
    pub fn normalized(&self) -> Self {
        let mut n = *self;
        n.duration = duration_or_default(n.duration);
        if !n.scale.is_finite() || n.scale <= 0.0 {
            n.scale = 1.0;
        }
        n.direction = match n.direction {
            TransitionDirection::Degrees(d) if matches!(d, 0 | 90 | 180 | 270 | 315) => TransitionDirection::Degrees(d),
            TransitionDirection::Degrees(_) => TransitionDirection::Degrees(0),
            TransitionDirection::None => TransitionDirection::None,
        };
        if n.style != TransitionStyle::Fly && n.direction == TransitionDirection::None {
            n.direction = TransitionDirection::Degrees(0);
        }
        if n.style == TransitionStyle::Fly {
            // 315 is not a Fly direction (Glitter and the diagonal Wipe read it): like /None it is
            // a centre scale, and with no scale change either is a cut.
            if n.direction == TransitionDirection::Degrees(315) {
                n.direction = TransitionDirection::None;
            }
            if n.direction == TransitionDirection::None && n.scale == 1.0 {
                // A cut has no direction: keep the fixed point (Degrees(0), not None) so a
                // second normalize() is a no-op.
                n.style = TransitionStyle::Replace;
                n.direction = TransitionDirection::Degrees(0);
            }
        }
        n
    }

    /// The duration the effect actually runs: 0 for `Replace`, else `/D` clamped. `/D` is not
    /// an easing curve, so callers sample it linearly.
    pub fn effective_duration(&self) -> f32 {
        if self.style == TransitionStyle::Replace { 0.0 } else { duration_or_default(self.duration) }
    }

    /// What is played, after normalising and after the platform's Reduce Motion preference:
    /// `Replace` stays a cut; every other style becomes a short fade with no travel, scale,
    /// clip sweep, dissolve or glitter band (DESIGN.md's Reduce Motion rule).
    pub fn effective(&self, reduced_motion: bool) -> Self {
        let n = self.normalized();
        if !reduced_motion || n.style == TransitionStyle::Replace {
            return n;
        }
        Self { style: TransitionStyle::Fade, duration: n.duration.min(REDUCED_FADE_MAX), ..n }
    }

    /// Milliseconds the effect runs, rounded.
    pub fn duration_ms(&self) -> u64 {
        (self.effective_duration() * 1000.0).round().max(0.0) as u64
    }
}

/// `/Dur` and `/Trans` of one page: what a presentation needs to know about it.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PagePresentation {
    /// The transition played *on arrival* at this page; `None` is a cut.
    pub transition: Option<PageTransition>,
    /// `/Dur`, seconds: the longest the page stays up before an automatic advance. `None` means
    /// no automatic advance (a present 0 is not the same as absent).
    pub duration: Option<f32>,
}

impl PagePresentation {
    pub fn is_empty(&self) -> bool {
        self.transition.is_none() && self.duration.is_none()
    }

    /// `/Dur` as a usable number of seconds, capped so a hostile value cannot overflow a timer.
    pub fn duration_secs(&self) -> Option<f32> {
        self.duration.filter(|d| d.is_finite() && *d >= 0.0).map(|d| d.min(86_400.0))
    }
}

/// The catalog's `/PageMode` (ISO 32000-2 Table 29).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum PageMode {
    #[default]
    UseNone,
    UseOutlines,
    UseThumbs,
    FullScreen,
    UseOC,
    UseAttachments,
}

impl PageMode {
    pub fn as_pdf_name(&self) -> &'static str {
        match self {
            Self::UseNone => "UseNone",
            Self::UseOutlines => "UseOutlines",
            Self::UseThumbs => "UseThumbs",
            Self::FullScreen => "FullScreen",
            Self::UseOC => "UseOC",
            Self::UseAttachments => "UseAttachments",
        }
    }
    pub fn from_pdf_name(s: &str) -> Self {
        match s {
            "UseOutlines" => Self::UseOutlines,
            "UseThumbs" => Self::UseThumbs,
            "FullScreen" => Self::FullScreen,
            "UseOC" => Self::UseOC,
            "UseAttachments" => Self::UseAttachments,
            _ => Self::UseNone,
        }
    }
}

/// `/ViewerPreferences /NonFullScreenPageMode` (Table 147): four values, no `FullScreen` and no
/// `UseAttachments`; anything else falls back to `UseNone`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum NonFullScreenPageMode {
    #[default]
    UseNone,
    UseOutlines,
    UseThumbs,
    UseOC,
}

impl NonFullScreenPageMode {
    pub fn as_pdf_name(&self) -> &'static str {
        match self {
            Self::UseNone => "UseNone",
            Self::UseOutlines => "UseOutlines",
            Self::UseThumbs => "UseThumbs",
            Self::UseOC => "UseOC",
        }
    }
    pub fn from_pdf_name(s: &str) -> Self {
        match s {
            "UseOutlines" => Self::UseOutlines,
            "UseThumbs" => Self::UseThumbs,
            "UseOC" => Self::UseOC,
            _ => Self::UseNone,
        }
    }
}

// ---- The frame descriptor: the only thing a platform draws ----

/// A stage-space rectangle, origin top-left, y down, in presentation points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(self) -> f32 {
        self.y + self.h
    }
    pub fn center(self) -> [f32; 2] {
        [self.x + self.w * 0.5, self.y + self.h * 0.5]
    }
    pub fn is_empty(self) -> bool {
        !(self.w > 0.0 && self.h > 0.0)
    }

    fn union(self, other: Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Self { x, y, w: self.right().max(other.right()) - x, h: self.bottom().max(other.bottom()) - y }
    }
}

/// The most clip rectangles a frame needs: Blinds caps at 16, Box at 4, Split at 2, Wipe at 1.
pub const MAX_CLIPS: usize = 16;

/// Which page texture a layer draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerSource {
    Old,
    New,
}

/// How a layer's coverage is decided inside its clips.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaskMode {
    None,
    Dissolve,
    Glitter,
    DiagonalWipe,
}

/// One page layer: draw `source`'s texture into `rect`, translated by `offset`, scaled about the
/// rect's centre, at `opacity`, clipped to `clips`; the mask applies to the new page's layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayerPlan {
    pub source: LayerSource,
    pub rect: RectF,
    pub offset: [f32; 2],
    pub scale: f32,
    pub opacity: f32,
    pub clips: [RectF; MAX_CLIPS],
    pub clip_count: u8,
    pub mask: MaskMode,
}

/// Fixed-size output of [`TransitionPlan::sample`]: no allocation on the frame path.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TransitionFrame {
    /// Painted in order; `layers[1]` is over `layers[0]`.
    pub layers: [Option<LayerPlan>; 2],
    /// `t`, clamped to 0..=1.
    pub progress: f32,
    pub done: bool,
}

/// A deterministic reveal mask for Dissolve, Glitter and the diagonal Wipe: RG8 per cell, plus
/// the cells in the order they appear, so a CPU fallback copies only what changed.
pub struct TransitionMask {
    pub cols: u32,
    pub rows: u32,
    /// `R`: the random threshold, 0..=254 (255 is reserved so `t = 1` reveals everything).
    pub thresholds: Vec<u8>,
    /// `G`: the along-sweep coordinate, 0..=255.
    pub sweep: Vec<u8>,
    /// Cell indices (`row * cols + col`), sorted by the reveal time they have in `mode`.
    pub order: Vec<u32>,
    pub mode: MaskMode,
}

/// ISO 32000's "wide band", and the cell grid's bounds, kept here so no platform picks its own.
const GLITTER_BAND: f32 = 0.15;
const MASK_MIN_SIDE: u32 = 16;
const MASK_MAX_SIDE: u32 = 160;

fn splitmix32(mut x: u32) -> u32 {
    x = x.wrapping_add(0x9E37_79B9);
    x = (x ^ (x >> 16)).wrapping_mul(0x85EB_CA6B);
    x = (x ^ (x >> 13)).wrapping_mul(0xC2B2_AE35);
    x ^ (x >> 16)
}

/// The 0..=254 frame `t` at which a cell first shows, from its stored bytes. Split out so
/// `apply_delta_rgba` can binary-search the sorted order without a third buffer.
fn reveal_of(mode: MaskMode, threshold: u8, sweep: u8) -> u16 {
    match mode {
        MaskMode::Dissolve => u16::from(threshold),
        MaskMode::Glitter => {
            let s = f32::from(sweep) / 255.0;
            let r = f32::from(threshold) / 255.0;
            let t = (s + 2.0 * GLITTER_BAND * r) / (1.0 + 2.0 * GLITTER_BAND);
            (t * 254.0).round().clamp(0.0, 254.0) as u16
        }
        MaskMode::DiagonalWipe => (f32::from(sweep) / 255.0 * 254.0).round().clamp(0.0, 254.0) as u16,
        MaskMode::None => 0,
    }
}

impl TransitionMask {
    /// Build a mask for a `w` x `h` page. The cell grid is fine but bounded (16..=160 each way),
    /// so a 4K page costs a small texture and a phone builds it in well under a millisecond. The
    /// same page pair always gives the same pattern.
    fn build(w: f32, h: f32, mode: MaskMode, direction: u16, from_page: usize, to_page: usize) -> Self {
        let (w, h) = (w.max(1.0), h.max(1.0));
        let cell = 6.0_f32.max((w * h / 65_536.0).sqrt());
        let cols = ((w / cell).ceil() as u32).clamp(MASK_MIN_SIDE, MASK_MAX_SIDE);
        let rows = ((h / cell).ceil() as u32).clamp(MASK_MIN_SIDE, MASK_MAX_SIDE);
        let seed = 0x9E37_79B9 ^ (from_page as u32).wrapping_mul(0x85EB_CA6B) ^ (to_page as u32).wrapping_mul(0xC2B2_AE35);
        let n = (cols * rows) as usize;
        let mut thresholds = Vec::with_capacity(n);
        let mut sweep = Vec::with_capacity(n);
        for j in 0..rows {
            for i in 0..cols {
                let hash = splitmix32(seed ^ (j << 16) ^ i);
                let r = ((hash & 0xFFFF) as f32 / 65_536.0 * 255.0).round() as u32;
                let u = (i as f32 + 0.5) / cols as f32;
                let v = (j as f32 + 0.5) / rows as f32;
                let s = match direction {
                    90 => 1.0 - v,
                    180 => 1.0 - u,
                    270 => v,
                    315 => (u + v) * 0.5,
                    _ => u,
                };
                thresholds.push(r.min(254) as u8);
                sweep.push((s * 255.0).round().clamp(0.0, 255.0) as u8);
            }
        }
        let mut order: Vec<u32> = (0..n as u32).collect();
        order.sort_unstable_by_key(|&i| (reveal_of(mode, thresholds[i as usize], sweep[i as usize]), i));
        Self { cols, rows, thresholds, sweep, order, mode }
    }

    /// The RG8 cells, row-major, for a GPU shader: `R` threshold, `G` sweep.
    pub fn rg8_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.thresholds.len() * 2);
        for (&r, &g) in self.thresholds.iter().zip(&self.sweep) {
            out.push(r);
            out.push(g);
        }
        out
    }

    /// Copy the cells whose reveal frame lies in `(prev_t, next_t]` from `new_rgba` into
    /// `dst_rgba` (RGBA8, `width` x `height`). A CPU fallback paints a dissolve at 120 fps with
    /// no per-frame allocation: the cost is the cells that changed, not the page.
    pub fn apply_delta_rgba(&self, dst_rgba: &mut [u8], new_rgba: &[u8], width: u32, height: u32, prev_t: f32, next_t: f32) {
        let (w, h) = (width as usize, height as usize);
        if w == 0 || h == 0 || self.cols == 0 || self.rows == 0 {
            return;
        }
        let Some(len) = w.checked_mul(h).and_then(|n| n.checked_mul(4)) else { return };
        if dst_rgba.len() < len || new_rgba.len() < len || next_t.is_nan() {
            return;
        }
        // A cell shows once `t * 255 >= reveal`, so the delta is `(prev, next]` in that scale.
        let lo = if prev_t.is_nan() || prev_t <= 0.0 { 0 } else { ((prev_t * 255.0).floor() as u32).saturating_add(1) };
        let hi = if next_t >= 1.0 { 255 } else { ((next_t * 255.0).floor()).clamp(0.0, 255.0) as u32 };
        if hi < lo {
            return;
        }
        let start = self.order.partition_point(|&i| u32::from(reveal_of(self.mode, self.thresholds[i as usize], self.sweep[i as usize])) < lo);
        let stride = w * 4;
        for &idx in &self.order[start..] {
            if u32::from(reveal_of(self.mode, self.thresholds[idx as usize], self.sweep[idx as usize])) > hi {
                break;
            }
            let i = (idx % self.cols) as usize;
            let j = (idx / self.cols) as usize;
            let x0 = i * w / self.cols as usize;
            let x1 = (i + 1) * w / self.cols as usize;
            let y0 = j * h / self.rows as usize;
            let y1 = (j + 1) * h / self.rows as usize;
            for y in y0..y1 {
                let a = y * stride + x0 * 4;
                let b = y * stride + x1 * 4;
                dst_rgba[a..b].copy_from_slice(&new_rgba[a..b]);
            }
        }
    }
}

fn layer(source: LayerSource, rect: RectF) -> LayerPlan {
    LayerPlan { source, rect, offset: [0.0, 0.0], scale: 1.0, opacity: 1.0, clips: [RectF::default(); MAX_CLIPS], clip_count: 0, mask: MaskMode::None }
}

fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF { x: x0.min(x1), y: y0.min(y1), w: (x1 - x0).abs(), h: (y1 - y0).abs() }
}

fn clipped(mut plan: LayerPlan, clips: &[RectF]) -> LayerPlan {
    for (dst, src) in plan.clips.iter_mut().zip(clips) {
        *dst = *src;
    }
    plan.clip_count = clips.len().min(MAX_CLIPS) as u8;
    plan
}

/// A transition fixed for one page pair and stage: immutable, built once, sampled per frame.
pub struct TransitionPlan {
    spec: PageTransition,
    old: RectF,
    new: RectF,
    canvas: RectF,
    /// Slats for Blinds: 8..=16, a compatibility constant, not a platform choice.
    blind_n: u8,
    duration_ms: u64,
    mask: Option<TransitionMask>,
}

impl TransitionPlan {
    #[allow(clippy::too_many_arguments, reason = "a plan needs the style, the Reduce Motion flag, the cell seed, the stage and both page placements")]
    pub fn new(spec: PageTransition, reduced_motion: bool, from_page: usize, to_page: usize, stage: [f32; 2], old_rect: RectF, new_rect: RectF) -> Self {
        let spec = spec.effective(reduced_motion);
        let old = old_rect;
        let new = new_rect;
        let union = old.union(new);
        // A plan with no placements (a caller that has not laid the pages out yet) still has a
        // canvas for travel: the stage.
        let stage_rect = RectF::new(0.0, 0.0, stage[0].max(0.0), stage[1].max(0.0));
        let canvas = if union.is_empty() { stage_rect } else { union };
        let extent = if spec.dimension == TransitionDimension::Vertical { new.w } else { new.h };
        let blind_n = (extent / 72.0).round().clamp(8.0, 16.0) as u8;
        let mask = match spec.style {
            TransitionStyle::Dissolve => Some(TransitionMask::build(new.w, new.h, MaskMode::Dissolve, 0, from_page, to_page)),
            TransitionStyle::Glitter => Some(TransitionMask::build(new.w, new.h, MaskMode::Glitter, spec.direction.degrees().unwrap_or(0), from_page, to_page)),
            TransitionStyle::Wipe if spec.direction.degrees() == Some(315) => Some(TransitionMask::build(new.w, new.h, MaskMode::DiagonalWipe, 315, from_page, to_page)),
            _ => None,
        };
        let duration_ms = spec.duration_ms();
        Self { spec, old, new, canvas, blind_n, duration_ms, mask }
    }

    /// Milliseconds until the transition is done: 0 for `Replace`.
    pub fn duration_ms(&self) -> u64 {
        self.duration_ms
    }

    /// The normalised style being played (a `Fly` with no travel and no scale is a `Replace`).
    pub fn style(&self) -> TransitionStyle {
        self.spec.style
    }

    /// The reveal mask, for Dissolve, Glitter and the diagonal Wipe.
    pub fn mask(&self) -> Option<&TransitionMask> {
        self.mask.as_ref()
    }

    /// The full-travel offset for a direction: the canvas edge the content comes from or goes to.
    fn travel(&self, degrees: u16) -> [f32; 2] {
        match degrees {
            0 => [self.canvas.w, 0.0],
            90 => [0.0, -self.canvas.h],
            180 => [-self.canvas.w, 0.0],
            270 => [0.0, self.canvas.h],
            _ => [0.0, 0.0],
        }
    }

    fn full(&self, source: LayerSource) -> LayerPlan {
        layer(source, if source == LayerSource::Old { self.old } else { self.new })
    }

    fn frame(layers: [Option<LayerPlan>; 2], progress: f32, done: bool) -> TransitionFrame {
        TransitionFrame { layers, progress, done }
    }

    /// The frame at progress `t`. `t <= 0` is the old page alone; `t >= 1` the new page alone;
    /// `Replace` is the new page at any `t`.
    pub fn sample(&self, t: f32) -> TransitionFrame {
        let style = self.spec.style;
        let old = self.full(LayerSource::Old);
        let new = self.full(LayerSource::New);
        if style == TransitionStyle::Replace {
            return Self::frame([None, Some(new)], 1.0, true);
        }
        let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
        if t <= 0.0 {
            return Self::frame([Some(old), None], 0.0, false);
        }
        if t >= 1.0 {
            return Self::frame([None, Some(new)], 1.0, true);
        }
        let (nx, ny, nw, nh) = (self.new.x, self.new.y, self.new.w, self.new.h);
        let h = t * 0.5;
        match style {
            // Guarded by the early return above; a cut at any t.
            TransitionStyle::Replace => Self::frame([None, Some(new)], 1.0, true),
            TransitionStyle::Fade => {
                // The old page stays opaque; the new one fades in over it (crossfading both
                // against a black surround darkens the middle).
                let q = (t * 255.0).round() / 255.0;
                Self::frame([Some(old), Some(LayerPlan { opacity: q, ..new })], t, false)
            }
            TransitionStyle::Split => {
                // Two bands from the edges, or one from the centre; no allocation on the frame path.
                let mut clips = [RectF::default(); MAX_CLIPS];
                let count = match (self.spec.dimension, self.spec.motion) {
                    (TransitionDimension::Horizontal, TransitionMotion::Inward) => {
                        clips[0] = rect(nx, ny, nx + nw, ny + h * nh);
                        clips[1] = rect(nx, ny + nh - h * nh, nx + nw, ny + nh);
                        2
                    }
                    (TransitionDimension::Horizontal, TransitionMotion::Outward) => {
                        clips[0] = rect(nx, ny + (0.5 - h) * nh, nx + nw, ny + nh - (0.5 - h) * nh);
                        1
                    }
                    (TransitionDimension::Vertical, TransitionMotion::Inward) => {
                        clips[0] = rect(nx, ny, nx + h * nw, ny + nh);
                        clips[1] = rect(nx + nw - h * nw, ny, nx + nw, ny + nh);
                        2
                    }
                    (TransitionDimension::Vertical, TransitionMotion::Outward) => {
                        clips[0] = rect(nx + (0.5 - h) * nw, ny, nx + nw - (0.5 - h) * nw, ny + nh);
                        1
                    }
                };
                let mut plan = new;
                plan.clips = clips;
                plan.clip_count = count;
                Self::frame([Some(old), Some(plan)], t, false)
            }
            TransitionStyle::Blinds => {
                let n = f32::from(self.blind_n);
                let mut clips = [RectF::default(); MAX_CLIPS];
                for (k, slot) in clips.iter_mut().enumerate().take(self.blind_n as usize) {
                    *slot = match self.spec.dimension {
                        TransitionDimension::Horizontal => {
                            let y0 = ny + k as f32 * nh / n;
                            rect(nx, y0, nx + nw, y0 + t * nh / n)
                        }
                        TransitionDimension::Vertical => {
                            let x0 = nx + k as f32 * nw / n;
                            rect(x0, ny, x0 + t * nw / n, ny + nh)
                        }
                    };
                }
                let mut plan = new;
                plan.clips = clips;
                plan.clip_count = self.blind_n;
                Self::frame([Some(old), Some(plan)], t, false)
            }
            TransitionStyle::Box => {
                let mut clips = [RectF::default(); MAX_CLIPS];
                let count = match self.spec.motion {
                    TransitionMotion::Inward => {
                        clips[0] = rect(nx, ny, nx + nw, ny + h * nh);
                        clips[1] = rect(nx, ny + nh - h * nh, nx + nw, ny + nh);
                        clips[2] = rect(nx, ny + h * nh, nx + h * nw, ny + nh - h * nh);
                        clips[3] = rect(nx + nw - h * nw, ny + h * nh, nx + nw, ny + nh - h * nh);
                        4
                    }
                    TransitionMotion::Outward => {
                        clips[0] = rect(nx + (0.5 - h) * nw, ny + (0.5 - h) * nh, nx + nw - (0.5 - h) * nw, ny + nh - (0.5 - h) * nh);
                        1
                    }
                };
                let mut plan = new;
                plan.clips = clips;
                plan.clip_count = count;
                Self::frame([Some(old), Some(plan)], t, false)
            }
            TransitionStyle::Wipe => {
                if self.spec.direction.degrees() == Some(315) {
                    return Self::frame([Some(old), Some(LayerPlan { mask: MaskMode::DiagonalWipe, ..new })], t, false);
                }
                let clip = match self.spec.direction.degrees().unwrap_or(0) {
                    90 => rect(nx, ny + nh - t * nh, nx + nw, ny + nh),
                    180 => rect(nx + nw - t * nw, ny, nx + nw, ny + nh),
                    270 => rect(nx, ny, nx + nw, ny + t * nh),
                    _ => rect(nx, ny, nx + t * nw, ny + nh),
                };
                Self::frame([Some(old), Some(clipped(new, &[clip]))], t, false)
            }
            TransitionStyle::Dissolve => Self::frame([Some(old), Some(LayerPlan { mask: MaskMode::Dissolve, ..new })], t, false),
            TransitionStyle::Glitter => Self::frame([Some(old), Some(LayerPlan { mask: MaskMode::Glitter, ..new })], t, false),
            TransitionStyle::Fly => {
                // `/Di /None` is a centre zoom with no travel at all (the one style that reads it).
                let travel = match self.spec.direction {
                    TransitionDirection::None => [0.0, 0.0],
                    TransitionDirection::Degrees(d) => self.travel(if d == 315 { 0 } else { d }),
                };
                let ss = self.spec.scale;
                match self.spec.motion {
                    // The new page flies in as the old one stays (inward): scale `SS -> 1`,
                    // offset `-D -> 0`.
                    TransitionMotion::Inward => {
                        let scale = ss + (1.0 - ss) * t;
                        let offset = [travel[0] * (t - 1.0), travel[1] * (t - 1.0)];
                        Self::frame([Some(old), Some(LayerPlan { offset, scale, ..new })], t, false)
                    }
                    // The old page flies out over the new one (outward): `1 -> SS`, `0 -> D`.
                    TransitionMotion::Outward => {
                        let scale = 1.0 + (ss - 1.0) * t;
                        let offset = [travel[0] * t, travel[1] * t];
                        Self::frame([Some(new), Some(LayerPlan { offset, scale, ..old })], t, false)
                    }
                }
            }
            TransitionStyle::Push => {
                let d = self.travel(self.spec.direction.travel_degrees());
                let old = LayerPlan { offset: [d[0] * t, d[1] * t], ..old };
                let new = LayerPlan { offset: [d[0] * (t - 1.0), d[1] * (t - 1.0)], ..new };
                let canvas = self.canvas;
                Self::frame([Some(clipped(old, &[canvas])), Some(clipped(new, &[canvas]))], t, false)
            }
            TransitionStyle::Cover => {
                let d = self.travel(self.spec.direction.travel_degrees());
                let new = LayerPlan { offset: [d[0] * (t - 1.0), d[1] * (t - 1.0)], ..new };
                let canvas = self.canvas;
                Self::frame([Some(old), Some(clipped(new, &[canvas]))], t, false)
            }
            TransitionStyle::Uncover => {
                let d = self.travel(self.spec.direction.travel_degrees());
                let old = LayerPlan { offset: [d[0] * t, d[1] * t], ..old };
                let canvas = self.canvas;
                // The new page is already in place under the old one, which slides off over it.
                Self::frame([Some(new), Some(clipped(old, &[canvas]))], t, false)
            }
        }
    }
}