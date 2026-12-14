use std::cell::Cell;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{
    AtomicU8, AtomicU32, AtomicU64,
    Ordering::{Acquire, Relaxed, Release, SeqCst},
};
use std::time::{Duration, Instant};

use crate::freeze::{self, Stack};
use crate::hist::Histogram;
use crate::names::{FrameMetric, FrameSlot, InputKind, Span};
use crate::trace;

pub const ENABLED: bool = cfg!(feature = "enabled");
pub const FRAME_BUDGET_US: u64 = 16_667;
pub const STALL_FLOOR_US: u64 = 250_000;
pub const CULPRIT_FLOOR_US: u64 = 8_000;
const INPUT_LATENCY_CAP_NS: u64 = 250_000_000;
const PACE_WINDOW: usize = 8;
const MIN_REFRESH_US: u64 = 2_000;
const MAX_REFRESH_US: u64 = 50_000;
pub const LATENCY_BANDS_US: [u64; 4] = [16_667, 33_334, 50_000, 100_000];
pub const LATENCY_BAND_NAMES: [&str; 5] =
    ["under_17ms", "17_33ms", "33_50ms", "50_100ms", "over_100ms"];
const OPEN_EXPIRY_NS: u64 = 60_000_000_000;
const NO_SPAN: u8 = u8::MAX;
const OFF_MAIN: u8 = u8::MAX - 1;
const MAX_LABELS: usize = 512;
const MAX_ACTIONS: usize = 32;
const MAX_HANGS: usize = 16;
pub const MAX_HANG_EVENTS: usize = 5;
#[cfg(any(target_os = "macos", test))]
pub const MAX_STILL_BUSY_EVENTS: usize = 2;
pub const STALL_LIMITS_US: [u64; 5] = [500_000, 1_000_000, 2_000_000, 5_000_000, 10_000_000];
pub const STALL_NAMES: [&str; 6] = ["250_500ms", "500ms_1s", "1_2s", "2_5s", "5_10s", "over_10s"];

pub(crate) static SPANS: [Histogram; Span::COUNT] = [const { Histogram::new() }; Span::COUNT];
pub(crate) static FRAMES: [[Histogram; FrameMetric::COUNT]; FrameSlot::COUNT] =
    [const { [const { Histogram::new() }; FrameMetric::COUNT] }; FrameSlot::COUNT];

pub(crate) struct SlotStats {
    pub frames: AtomicU64,
    pub late: AtomicU64,
    pub dropped: AtomicU64,
}

impl SlotStats {
    const fn new() -> Self {
        Self {
            frames: AtomicU64::new(0),
            late: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
        }
    }
}

pub(crate) static SLOTS: [SlotStats; FrameSlot::COUNT] =
    [const { SlotStats::new() }; FrameSlot::COUNT];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameCounts {
    pub frames: u64,
    pub late: u64,
    pub dropped: u64,
}

impl FrameCounts {
    pub fn since(self, earlier: FrameCounts) -> FrameCounts {
        FrameCounts {
            frames: self.frames.saturating_sub(earlier.frames),
            late: self.late.saturating_sub(earlier.late),
            dropped: self.dropped.saturating_sub(earlier.dropped),
        }
    }
}

pub fn window_frame_counts(window: u64) -> FrameCounts {
    with_window(window, None, |entry| entry.counts).unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowFrameMark {
    window: u64,
    generation: Option<u64>,
    counts: FrameCounts,
}

pub fn window_frame_mark(window: u64) -> WindowFrameMark {
    let (generation, counts) = with_window(window, None, |entry| (entry.generation, entry.counts))
        .map_or((None, FrameCounts::default()), |(generation, counts)| {
            (Some(generation), counts)
        });
    WindowFrameMark {
        window,
        generation,
        counts,
    }
}

pub fn window_frames_since(mark: WindowFrameMark) -> Option<FrameCounts> {
    let generation = mark.generation?;
    with_window(mark.window, None, |entry| {
        (entry.generation == generation).then(|| entry.counts.since(mark.counts))
    })
    .flatten()
}

pub fn frame_counts(slot: FrameSlot) -> FrameCounts {
    let stats = &SLOTS[slot as usize];
    FrameCounts {
        frames: stats.frames.load(Relaxed),
        late: stats.late.load(Relaxed),
        dropped: stats.dropped.load(Relaxed),
    }
}

pub(crate) struct InputStats {
    pub late: AtomicU64,
    pub bands: [AtomicU64; LATENCY_BAND_NAMES.len()],
}

impl InputStats {
    const fn new() -> Self {
        Self {
            late: AtomicU64::new(0),
            bands: [const { AtomicU64::new(0) }; LATENCY_BAND_NAMES.len()],
        }
    }
}

pub(crate) static INPUTS: [[Histogram; InputKind::COUNT]; FrameSlot::COUNT] =
    [const { [const { Histogram::new() }; InputKind::COUNT] }; FrameSlot::COUNT];
pub(crate) static INPUT_STATS: [[InputStats; InputKind::COUNT]; FrameSlot::COUNT] =
    [const { [const { InputStats::new() }; InputKind::COUNT] }; FrameSlot::COUNT];
pub(crate) static STALLS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
pub(crate) static LONGEST_STALL_US: AtomicU64 = AtomicU64::new(0);
static PERIOD_LONGEST_STALL_US: AtomicU64 = AtomicU64::new(0);
static PERIOD_STARTED_NS: AtomicU64 = AtomicU64::new(0);
static PERIOD: AtomicU64 = AtomicU64::new(0);
const PERIOD_CLOSED: u32 = 1 << 31;
static PERIOD_WRITERS: AtomicU32 = AtomicU32::new(0);
static PERIOD_ROTATION: Mutex<()> = Mutex::new(());
pub(crate) static BUSY_SINCE_NS: AtomicU64 = AtomicU64::new(0);
#[cfg(any(target_os = "macos", test))]
static BUSY_PERIOD: AtomicU64 = AtomicU64::new(0);
static CURRENT_SPAN: AtomicU8 = AtomicU8::new(NO_SPAN);
static CULPRIT: AtomicU32 = AtomicU32::new(0);
static CULPRIT_US: AtomicU64 = AtomicU64::new(0);
static KEY_STARTED_NS: AtomicU64 = AtomicU64::new(0);
static KEY_PERIOD: AtomicU64 = AtomicU64::new(0);
pub(crate) static LAST_ACTIVE_NS: AtomicU64 = AtomicU64::new(0);
static INPUT_WAIT_NS: AtomicU64 = AtomicU64::new(0);
static ACTION_IN_FLIGHT: Mutex<Option<fn() -> &'static str>> = Mutex::new(None);
static BASE: OnceLock<Instant> = OnceLock::new();
#[cfg(test)]
static TEST_CLOCK_NS: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static ON_MAIN: Cell<bool> = const { Cell::new(false) };
}

#[inline]
pub fn base() -> Instant {
    *BASE.get_or_init(Instant::now)
}

#[inline]
pub(crate) fn clock_now() -> Instant {
    #[cfg(test)]
    {
        let frozen = TEST_CLOCK_NS.load(Relaxed);
        if frozen != 0 {
            return base() + Duration::from_nanos(frozen);
        }
    }
    Instant::now()
}

#[inline]
pub fn now_ns() -> u64 {
    ns_at(clock_now())
}

#[inline]
pub fn ns_at(at: Instant) -> u64 {
    u64::try_from(at.saturating_duration_since(base()).as_nanos())
        .unwrap_or(u64::MAX)
        .max(1)
}

pub fn mark_main_thread() {
    base();
    ON_MAIN.with(|on| on.set(true));
}

#[inline]
pub(crate) fn on_main() -> bool {
    ON_MAIN.with(Cell::get)
}

#[cfg(debug_assertions)]
#[inline]
pub(crate) fn on_main_for_alloc() -> bool {
    ON_MAIN.try_with(Cell::get).unwrap_or(false)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Culprit {
    Span(Span),
    Frame(FrameSlot),
    Label(u32),
}

impl Culprit {
    const SPAN: u32 = 1 << 16;
    const FRAME: u32 = 2 << 16;
    const LABEL: u32 = 3 << 16;

    fn encode(self) -> u32 {
        match self {
            Culprit::Span(span) => Self::SPAN | span as u32,
            Culprit::Frame(slot) => Self::FRAME | slot as u32,
            Culprit::Label(index) => Self::LABEL | index,
        }
    }

    #[cfg(any(target_os = "macos", test))]
    fn decode(raw: u32) -> Option<Self> {
        let low = raw & 0xffff;
        match raw & !0xffff {
            Self::SPAN => Span::from_index(low as usize).map(Culprit::Span),
            Self::FRAME => FrameSlot::from_index(low as usize).map(Culprit::Frame),
            Self::LABEL => Some(Culprit::Label(low)),
            _ => None,
        }
    }

    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn name(self) -> &'static str {
        match self {
            Culprit::Span(span) => span.name(),
            Culprit::Frame(slot) => slot.trace_name(FrameMetric::Frame),
            Culprit::Label(index) => label(index).unwrap_or("unknown"),
        }
    }
}

#[inline]
fn offer_culprit(culprit: Culprit, us: u64) {
    if us >= CULPRIT_FLOOR_US && on_main() && us > CULPRIT_US.load(Relaxed) {
        CULPRIT_US.store(us, Relaxed);
        CULPRIT.store(culprit.encode(), Relaxed);
    }
}

#[cfg(any(target_os = "macos", test))]
fn take_culprit() -> Option<Culprit> {
    CULPRIT_US.store(0, Relaxed);
    Culprit::decode(CULPRIT.swap(0, Relaxed))
}

static LABELS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

fn intern(name: &'static str) -> Option<u32> {
    let mut labels = LABELS.lock().ok()?;
    if let Some(index) = labels.iter().position(|known| *known == name) {
        return Some(index as u32);
    }
    if labels.len() >= MAX_LABELS {
        return None;
    }
    labels.push(name);
    Some(labels.len() as u32 - 1)
}

#[cfg(any(target_os = "macos", test))]
fn label(index: u32) -> Option<&'static str> {
    LABELS.lock().ok()?.get(index as usize).copied()
}

#[must_use = "a span measures until it is dropped"]
pub struct SpanGuard {
    span: Span,
    start: Option<Instant>,
    period: u64,
    previous: u8,
}

#[cfg_attr(debug_assertions, track_caller)]
#[inline]
pub fn span(span: Span) -> SpanGuard {
    #[cfg(debug_assertions)]
    if matches!(span, Span::ImageDecode | Span::FaviconDecode) {
        crate::strict::blocking(crate::strict::Blocking::ImageDecode);
    }
    if !ENABLED {
        return SpanGuard {
            span,
            start: None,
            period: 0,
            previous: OFF_MAIN,
        };
    }
    let previous = if on_main() {
        CURRENT_SPAN.swap(span as u8, Relaxed)
    } else {
        OFF_MAIN
    };
    let period = current_period();
    SpanGuard {
        span,
        start: Some(clock_now()),
        period,
        previous,
    }
}

impl SpanGuard {
    #[inline]
    fn finish_at(&mut self, start: Instant, end: Instant) {
        if self.previous != OFF_MAIN {
            CURRENT_SPAN.store(self.previous, Relaxed);
            let us = end.saturating_duration_since(start).as_micros() as u64;
            if us >= STALL_FLOOR_US {
                blocked_main(
                    ns_at(start),
                    ns_at(end),
                    us,
                    self.span.name(),
                    Some(self.period),
                );
            }
        }
        finish(self.span, start, end, Some(self.period), true);
    }

    #[cfg(test)]
    pub(crate) fn end_after(mut self, elapsed: Duration) {
        if let Some(start) = self.start.take() {
            self.finish_at(start, start + elapsed);
        }
    }
}

impl Drop for SpanGuard {
    #[inline]
    fn drop(&mut self) {
        let Some(start) = self.start.take() else {
            return;
        };
        self.finish_at(start, clock_now());
    }
}

#[inline]
fn current_period() -> u64 {
    PERIOD.load(Acquire)
}

#[inline]
fn began_this_period(start_ns: u64) -> bool {
    start_ns >= PERIOD_STARTED_NS.load(Relaxed)
}

struct Deciding;

impl Deciding {
    #[inline]
    fn begin() -> Option<Self> {
        if PERIOD_WRITERS.load(Relaxed) & PERIOD_CLOSED != 0 {
            return None;
        }
        if PERIOD_WRITERS.fetch_add(1, SeqCst) & PERIOD_CLOSED != 0 {
            PERIOD_WRITERS.fetch_sub(1, Release);
            return None;
        }
        Some(Deciding)
    }
}

impl Drop for Deciding {
    #[inline]
    fn drop(&mut self) {
        PERIOD_WRITERS.fetch_sub(1, Release);
    }
}

#[inline]
fn began_in_period(start_ns: u64, period: u64) -> bool {
    period == current_period() && began_this_period(start_ns)
}

#[inline]
fn in_period(start_ns: u64, period: Option<u64>) -> bool {
    match period {
        Some(period) => began_in_period(start_ns, period),
        None => began_this_period(start_ns),
    }
}

#[inline]
fn finish(span: Span, start: Instant, end: Instant, period: Option<u64>, claim_culprit: bool) {
    let elapsed = end.saturating_duration_since(start);
    if let Some(_deciding) = Deciding::begin()
        && in_period(ns_at(start), period)
    {
        SPANS[span as usize].record(elapsed);
    }
    if claim_culprit && span.is_main_work() {
        offer_culprit(Culprit::Span(span), elapsed.as_micros() as u64);
    }
    #[cfg(debug_assertions)]
    if on_main() {
        crate::strict::note_span(span.name(), ns_at(start), elapsed);
    }
    if trace::on() {
        trace::push(span.name(), ns_at(start), elapsed);
    }
}

#[inline]
pub fn record(span: Span, elapsed: Duration) {
    if !ENABLED {
        return;
    }
    let end = clock_now();
    let start = end.checked_sub(elapsed).unwrap_or(end);
    finish(span, start, end, None, true);
}

#[inline]
pub fn record_since(span: Span, start: Instant) {
    if !ENABLED {
        return;
    }
    finish(span, start, clock_now(), None, true);
}

#[inline]
pub fn record_latency_since(span: Span, start: Instant) {
    if !ENABLED {
        return;
    }
    finish(span, start, clock_now(), None, false);
}

pub fn current_span() -> Option<Span> {
    Span::from_index(CURRENT_SPAN.load(Relaxed) as usize)
}

#[must_use = "a command measures until it is dropped"]
pub struct CommandGuard {
    name: &'static str,
    span: SpanGuard,
}

pub fn command(name: &'static str) -> CommandGuard {
    CommandGuard {
        name,
        span: span(Span::Command),
    }
}

impl Drop for CommandGuard {
    fn drop(&mut self) {
        let Some(start) = self.span.start else {
            return;
        };
        let us = clock_now().saturating_duration_since(start).as_micros() as u64;
        if us >= CULPRIT_FLOOR_US {
            if let Some(index) = intern(self.name) {
                offer_culprit(Culprit::Label(index), us + 1);
            }
            note_action(self.name, us);
        }
    }
}

pub fn keystroke_began() {
    if ENABLED {
        KEY_PERIOD.store(current_period(), Relaxed);
        let now = now_ns();
        KEY_STARTED_NS.store(now, Relaxed);
        LAST_ACTIVE_NS.store(now, Relaxed);
    }
}

pub fn keystroke_handled(action: Option<&'static str>) {
    if !ENABLED {
        return;
    }
    let started = KEY_STARTED_NS.swap(0, Relaxed);
    let (Some(name), true) = (action, started != 0) else {
        return;
    };
    let us = now_ns().saturating_sub(started) / 1_000;
    if let Some(_deciding) = Deciding::begin()
        && began_in_period(started, KEY_PERIOD.load(Relaxed))
    {
        SPANS[Span::KeyAction as usize].record_us(us);
    }
    note_action(name, us);
    if us >= CULPRIT_FLOOR_US
        && let Some(index) = intern(name)
    {
        offer_culprit(Culprit::Label(index), us + 1);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ActionRow {
    pub name: &'static str,
    pub count: u64,
    pub total_us: u64,
    pub max_us: u64,
}

static ACTIONS: Mutex<[ActionRow; MAX_ACTIONS]> = Mutex::new(
    [ActionRow {
        name: "",
        count: 0,
        total_us: 0,
        max_us: 0,
    }; MAX_ACTIONS],
);

fn note_action(name: &'static str, us: u64) {
    let Ok(mut rows) = ACTIONS.lock() else {
        return;
    };
    if let Some(row) = rows.iter_mut().find(|row| row.name == name) {
        row.count += 1;
        row.total_us += us;
        row.max_us = row.max_us.max(us);
        return;
    }
    let Some(row) = rows
        .iter_mut()
        .min_by_key(|row| (row.count > 0, row.max_us))
    else {
        return;
    };
    if row.count == 0 || row.max_us < us {
        *row = ActionRow {
            name,
            count: 1,
            total_us: us,
            max_us: us,
        };
    }
}

pub fn actions() -> Vec<ActionRow> {
    let mut rows: Vec<ActionRow> = ACTIONS
        .lock()
        .map(|rows| rows.iter().copied().filter(|row| row.count > 0).collect())
        .unwrap_or_default();
    rows.sort_by_key(|row| std::cmp::Reverse(row.max_us));
    rows
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresentedFrame {
    pub draw_start: Instant,
    pub layout_start: Instant,
    pub layout: Duration,
    pub prepaint: Duration,
    pub paint: Duration,
    pub draw_end: Instant,
    pub submitted_at: Instant,
    pub target_presented_at: Option<Instant>,
}

impl PresentedFrame {
    pub fn prepaint_start(&self) -> Instant {
        self.layout_start
            .checked_add(self.layout)
            .unwrap_or(self.layout_start)
    }

    pub fn paint_start(&self) -> Instant {
        let start = self.prepaint_start();
        start.checked_add(self.prepaint).unwrap_or(start)
    }

    pub fn draw(&self) -> Duration {
        self.draw_end.saturating_duration_since(self.draw_start)
    }

    pub fn handoff(&self) -> Duration {
        self.submitted_at.saturating_duration_since(self.draw_end)
    }

    pub fn total(&self) -> Duration {
        self.submitted_at.saturating_duration_since(self.draw_start)
    }

    pub fn late(&self) -> bool {
        match self.target_presented_at {
            Some(target) => self.submitted_at > target,
            None => self.total().as_micros() as u64 >= FRAME_BUDGET_US,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct FramePacer {
    last_ns: u64,
    last_targeted: bool,
    chain: u32,
    intervals_us: [u32; PACE_WINDOW],
    next: usize,
}

impl FramePacer {
    pub fn dropped(&mut self, frame: &PresentedFrame) -> u64 {
        let targeted = frame.target_presented_at.is_some();
        let at = ns_at(frame.target_presented_at.unwrap_or(frame.submitted_at));
        let previous = std::mem::replace(&mut self.last_ns, at);
        let was_targeted = std::mem::replace(&mut self.last_targeted, targeted);
        if targeted != was_targeted || previous == 0 || at <= previous {
            self.chain = 0;
            return 0;
        }
        let interval_us = (at - previous) / 1_000;
        let refresh_us = if targeted {
            self.refresh_after(interval_us)
        } else {
            FRAME_BUDGET_US
        };
        if interval_us >= refresh_us * 6 {
            self.chain = 0;
            return 0;
        }
        self.chain = self.chain.saturating_add(1);
        if self.chain >= 3 && interval_us * 2 > refresh_us * 3 {
            ((interval_us + refresh_us / 2) / refresh_us).saturating_sub(1)
        } else {
            0
        }
    }

    pub fn refresh_us(&self) -> Option<u64> {
        self.intervals_us
            .iter()
            .copied()
            .filter(|us| *us != 0)
            .min()
            .map(u64::from)
    }

    fn refresh_after(&mut self, interval_us: u64) -> u64 {
        if (MIN_REFRESH_US..=MAX_REFRESH_US).contains(&interval_us) {
            self.intervals_us[self.next] = interval_us as u32;
            self.next = (self.next + 1) % PACE_WINDOW;
        }
        self.refresh_us().unwrap_or(FRAME_BUDGET_US)
    }
}

pub struct WindowFrames {
    slot: FrameSlot,
    window: u64,
    pacer: FramePacer,
}

impl WindowFrames {
    pub fn new(slot: FrameSlot, window: u64) -> Self {
        Self {
            slot,
            window,
            pacer: FramePacer::default(),
        }
    }

    pub fn slot(&self) -> FrameSlot {
        self.slot
    }

    pub fn presented(&mut self, frame: &PresentedFrame) {
        if !ENABLED {
            return;
        }
        let dropped = self.pacer.dropped(frame);
        record_frame(self.slot, self.window, frame, dropped);
        crate::strict::frame(self.slot, frame);
    }

    pub fn input_latency(&self, sample: &InputLatency) {
        record_input_latency(self.slot, sample);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputLatency {
    pub kind: InputKind,
    pub event_time: Instant,
    pub presented_time: Instant,
    pub late: Option<bool>,
}

impl InputLatency {
    pub fn latency(&self) -> Duration {
        self.presented_time
            .saturating_duration_since(self.event_time)
    }
}

pub fn latency_band(us: u64) -> usize {
    LATENCY_BANDS_US
        .iter()
        .position(|limit| us < *limit)
        .unwrap_or(LATENCY_BANDS_US.len())
}

pub fn record_input_latency(slot: FrameSlot, sample: &InputLatency) {
    if !ENABLED {
        return;
    }
    let latency = sample.latency();
    let us = u64::try_from(latency.as_micros()).unwrap_or(u64::MAX);
    let deciding = Deciding::begin();
    if deciding.is_some() && began_this_period(ns_at(sample.event_time)) {
        INPUTS[slot as usize][sample.kind as usize].record_us(us);
        let stats = &INPUT_STATS[slot as usize][sample.kind as usize];
        stats.bands[latency_band(us)].fetch_add(1, Relaxed);
        if sample.late == Some(true) {
            stats.late.fetch_add(1, Relaxed);
        }
    }
    drop(deciding);
    if trace::on() {
        trace::push(
            slot.input_trace_name(sample.kind),
            ns_at(sample.event_time),
            latency,
        );
    }
}

pub fn note_input(slot: FrameSlot, window: u64) {
    if !ENABLED || window == 0 {
        return;
    }
    let period = current_period();
    let now = now_ns();
    with_window(window, Some(slot), |entry| {
        if (entry.input_ns == 0 || entry.input_period < period) && period == current_period() {
            entry.input_ns = now;
            entry.input_period = period;
        }
    });
    LAST_ACTIVE_NS.store(now, Relaxed);
}

const MAX_WINDOWS: usize = 32;

struct WindowEntry {
    window: u64,
    slot: FrameSlot,
    input_ns: u64,
    input_period: u64,
    used_ns: u64,
    counts: FrameCounts,
    generation: u64,
}

static NEXT_WINDOW_GENERATION: AtomicU64 = AtomicU64::new(1);

static WINDOWS: Mutex<Vec<WindowEntry>> = Mutex::new(Vec::new());

fn with_window<R>(
    window: u64,
    slot: Option<FrameSlot>,
    use_entry: impl FnOnce(&mut WindowEntry) -> R,
) -> Option<R> {
    let mut windows = WINDOWS.lock().ok()?;
    let now = now_ns();
    let index = match windows.iter().position(|entry| entry.window == window) {
        Some(index) => index,
        None => {
            let slot = slot?;
            if windows.len() >= MAX_WINDOWS
                && let Some(oldest) = windows
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, entry)| entry.used_ns)
                    .map(|(index, _)| index)
            {
                windows.swap_remove(oldest);
            }
            windows.push(WindowEntry {
                window,
                slot,
                input_ns: 0,
                input_period: 0,
                used_ns: now,
                counts: FrameCounts::default(),
                generation: NEXT_WINDOW_GENERATION.fetch_add(1, Relaxed),
            });
            windows.len() - 1
        }
    };
    let entry = &mut windows[index];
    if let Some(slot) = slot {
        entry.slot = slot;
    }
    entry.used_ns = now;
    Some(use_entry(entry))
}

pub fn note_window_input(window: u64) {
    if !ENABLED || window == 0 {
        return;
    }
    if let Some(slot) = with_window(window, None, |entry| entry.slot) {
        note_input(slot, window);
    }
}

pub(crate) fn record_frame(slot: FrameSlot, window: u64, frame: &PresentedFrame, dropped: u64) {
    if !ENABLED {
        return;
    }
    let histograms = &FRAMES[slot as usize];
    let draw = frame.draw();
    let handoff = frame.handoff();
    let total = frame.total();
    let deciding = Deciding::begin();
    let frame_counted = deciding.is_some() && began_this_period(ns_at(frame.draw_start));
    if frame_counted {
        histograms[FrameMetric::Layout as usize].record(frame.layout);
        histograms[FrameMetric::Prepaint as usize].record(frame.prepaint);
        histograms[FrameMetric::Paint as usize].record(frame.paint);
        histograms[FrameMetric::Draw as usize].record(draw);
        histograms[FrameMetric::Handoff as usize].record(handoff);
        histograms[FrameMetric::Frame as usize].record(total);
        let stats = &SLOTS[slot as usize];
        stats.frames.fetch_add(1, Relaxed);
        if frame.late() {
            stats.late.fetch_add(1, Relaxed);
        }
        if dropped > 0 {
            stats.dropped.fetch_add(dropped, Relaxed);
        }
    }
    let total_us = total.as_micros() as u64;
    let end_ns = ns_at(frame.submitted_at);
    let (input, input_period) = if window == 0 {
        (0, 0)
    } else {
        with_window(window, Some(slot), |entry| {
            if frame_counted {
                entry.counts.frames += 1;
                entry.counts.late += u64::from(frame.late());
                entry.counts.dropped += dropped;
            }
            (std::mem::take(&mut entry.input_ns), entry.input_period)
        })
        .unwrap_or((0, 0))
    };
    let input_latency = (input != 0 && end_ns > input && end_ns - input <= INPUT_LATENCY_CAP_NS)
        .then(|| end_ns - input);
    if let Some(ns) = input_latency
        && deciding.is_some()
        && began_in_period(input, input_period)
    {
        histograms[FrameMetric::InputToFrame as usize].record_us(ns / 1_000);
    }
    LAST_ACTIVE_NS.store(end_ns, Relaxed);
    offer_culprit(Culprit::Frame(slot), total_us);
    settle_opens(window, end_ns, deciding.is_some());
    drop(deciding);
    if trace::on() {
        let draw_start = ns_at(frame.draw_start);
        trace::push(slot.trace_name(FrameMetric::Frame), draw_start, total);
        trace::push(slot.trace_name(FrameMetric::Draw), draw_start, draw);
        trace::push(
            slot.trace_name(FrameMetric::Layout),
            ns_at(frame.layout_start),
            frame.layout,
        );
        trace::push(
            slot.trace_name(FrameMetric::Prepaint),
            ns_at(frame.prepaint_start()),
            frame.prepaint,
        );
        trace::push(
            slot.trace_name(FrameMetric::Paint),
            ns_at(frame.paint_start()),
            frame.paint,
        );
        trace::push(
            slot.trace_name(FrameMetric::Handoff),
            ns_at(frame.draw_end),
            handoff,
        );
        if let Some(ns) = input_latency {
            trace::push(
                slot.trace_name(FrameMetric::InputToFrame),
                input,
                Duration::from_nanos(ns),
            );
        }
    }
}

struct PendingOpen {
    window: AtomicU64,
    started_ns: AtomicU64,
    period: AtomicU64,
    slot: AtomicU8,
}

static OPENS: [PendingOpen; 8] = [const {
    PendingOpen {
        window: AtomicU64::new(0),
        started_ns: AtomicU64::new(0),
        period: AtomicU64::new(0),
        slot: AtomicU8::new(0),
    }
}; 8];
static OPENS_LIVE: AtomicU32 = AtomicU32::new(0);

#[must_use = "say which window opened with Opening::opened"]
pub struct Opening {
    slot: FrameSlot,
    started_ns: u64,
    period: u64,
    span: SpanGuard,
}

pub fn window_opening(slot: FrameSlot) -> Opening {
    let span = span(slot.open_span());
    Opening {
        slot,
        started_ns: span.start.map_or(0, ns_at),
        period: span.period,
        span,
    }
}

impl Opening {
    pub fn opened(self, window: u64) {
        let Opening {
            slot,
            started_ns,
            period,
            span,
        } = self;
        drop(span);
        if !ENABLED || window == 0 {
            return;
        }
        for open in &OPENS {
            if open
                .window
                .compare_exchange(0, window, Relaxed, Relaxed)
                .is_ok()
            {
                open.started_ns.store(started_ns, Relaxed);
                open.period.store(period, Relaxed);
                open.slot.store(slot as u8, Relaxed);
                OPENS_LIVE.fetch_add(1, Relaxed);
                return;
            }
        }
    }
}

fn settle_opens(window: u64, end_ns: u64, admitted: bool) {
    if OPENS_LIVE.load(Relaxed) == 0 {
        return;
    }
    for open in &OPENS {
        let id = open.window.load(Relaxed);
        if id == 0 {
            continue;
        }
        let started = open.started_ns.load(Relaxed);
        let expired = end_ns.saturating_sub(started) > OPEN_EXPIRY_NS;
        if (id == window || expired)
            && open
                .window
                .compare_exchange(id, 0, Relaxed, Relaxed)
                .is_ok()
        {
            OPENS_LIVE.fetch_sub(1, Relaxed);
            if !expired && let Some(slot) = FrameSlot::from_index(open.slot.load(Relaxed) as usize)
            {
                let elapsed = Duration::from_nanos(end_ns.saturating_sub(started));
                if admitted && began_in_period(started, open.period.load(Relaxed)) {
                    SPANS[slot.first_frame_span() as usize].record(elapsed);
                }
                if trace::on() {
                    trace::push(slot.first_frame_span().name(), started, elapsed);
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hang {
    pub at_ns: u64,
    pub us: u64,
    pub culprit: &'static str,
    pub input_wait_us: u64,
    pub action_in_flight: &'static str,
    pub app_active: Option<bool>,
    pub samples: Option<u8>,
    pub stack: Stack,
    pub ongoing: bool,
}

impl Default for Hang {
    fn default() -> Self {
        Hang {
            at_ns: 0,
            us: 0,
            culprit: "",
            input_wait_us: 0,
            action_in_flight: "none",
            app_active: None,
            samples: None,
            stack: Stack::EMPTY,
            ongoing: false,
        }
    }
}

struct Hangs {
    recent: [Option<Hang>; MAX_HANGS],
    next: usize,
    total: u64,
    queued: Vec<Hang>,
    queued_ever: usize,
    #[cfg(any(target_os = "macos", test))]
    still_busy_queued_ever: usize,
}

static HANGS: Mutex<Hangs> = Mutex::new(Hangs {
    recent: [None; MAX_HANGS],
    next: 0,
    total: 0,
    queued: Vec::new(),
    queued_ever: 0,
    #[cfg(any(target_os = "macos", test))]
    still_busy_queued_ever: 0,
});

pub const HANG_EVENT_FLOOR_US: u64 = 400_000;

static REPORTED_UNTIL_NS: AtomicU64 = AtomicU64::new(0);

#[cold]
fn blocked_main(start_ns: u64, end_ns: u64, us: u64, name: &'static str, period: Option<u64>) {
    if start_ns < REPORTED_UNTIL_NS.load(Relaxed) {
        return;
    }
    REPORTED_UNTIL_NS.fetch_max(end_ns, Relaxed);
    stall(start_ns, us, name, period);
}

#[cfg(target_os = "macos")]
pub(crate) fn main_busy_began_now() {
    main_busy_began_reading(now_ns, |_| now_ns());
}

#[cfg(any(target_os = "macos", test))]
fn main_busy_began_reading(clock: impl FnOnce() -> u64, after: impl FnOnce(u64) -> u64) {
    let period = current_period();
    let at_ns = clock();
    INPUT_WAIT_NS.store(0, Relaxed);
    take_culprit();
    BUSY_PERIOD.store(period, Relaxed);
    BUSY_SINCE_NS.store(at_ns, SeqCst);
    freeze::busy_began(at_ns, after(at_ns));
}

#[cfg(test)]
pub(crate) fn main_busy_began(at_ns: u64) {
    main_busy_began_reading(|| at_ns, |at| at);
}

#[cfg(test)]
pub(crate) fn main_busy_began_while_a_period_begins() -> u64 {
    let mut began = 0;
    main_busy_began_reading(
        || {
            began = now_ns();
            period_began_at(began);
            began
        },
        |at| at,
    );
    began
}

pub fn input_waited(waited: Duration) {
    if !ENABLED || !on_main() || BUSY_SINCE_NS.load(Relaxed) == 0 {
        return;
    }
    let ns = u64::try_from(waited.as_nanos()).unwrap_or(u64::MAX);
    INPUT_WAIT_NS.fetch_max(ns, Relaxed);
}

pub fn set_action_in_flight(read: fn() -> &'static str) {
    if let Ok(mut slot) = ACTION_IN_FLIGHT.lock() {
        *slot = Some(read);
    }
}

fn action_in_flight() -> &'static str {
    ACTION_IN_FLIGHT
        .lock()
        .ok()
        .and_then(|slot| *slot)
        .map_or("none", |read| read())
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn main_busy_ended(at_ns: u64) {
    let since = BUSY_SINCE_NS.swap(0, SeqCst);
    std::sync::atomic::fence(Release);
    if since != 0 {
        freeze::busy_ended();
    }
    if since == 0 || at_ns <= since {
        take_culprit();
        return;
    }
    let us = (at_ns - since) / 1_000;
    let period = BUSY_PERIOD.load(Relaxed);
    if let Some(_deciding) = Deciding::begin()
        && began_in_period(since, period)
    {
        SPANS[Span::MainBusy as usize].record_us(us);
    }
    if us < STALL_FLOOR_US || since < REPORTED_UNTIL_NS.load(Relaxed) {
        if CULPRIT_US.load(Relaxed) != 0 {
            take_culprit();
        }
        return;
    }
    let culprit = take_culprit()
        .map(Culprit::name)
        .or_else(|| current_span().map(Span::name))
        .unwrap_or("unattributed");
    stall(since, us, culprit, Some(period));
}

#[cfg(test)]
pub(crate) fn note_stall(at_ns: u64, us: u64, culprit: &'static str) {
    stall(at_ns, us, culprit, None);
}

fn stall(at_ns: u64, us: u64, culprit: &'static str, period: Option<u64>) {
    let bucket = STALL_LIMITS_US
        .iter()
        .position(|limit| us < *limit)
        .unwrap_or(STALL_LIMITS_US.len());
    LONGEST_STALL_US.fetch_max(us, Relaxed);
    let eventful = us >= HANG_EVENT_FLOOR_US;
    let action_in_flight = if eventful { action_in_flight() } else { "none" };
    let captured = eventful.then(|| freeze::take(at_ns));
    let hang = Hang {
        at_ns,
        us,
        culprit,
        input_wait_us: INPUT_WAIT_NS.load(Relaxed) / 1_000,
        action_in_flight,
        app_active: captured.as_ref().and_then(|taken| taken.app_active),
        samples: captured.as_ref().and_then(|taken| taken.samples),
        stack: captured.map_or(Stack::EMPTY, |taken| taken.stack),
        ongoing: false,
    };
    if trace::on() {
        trace::push(culprit, at_ns, Duration::from_micros(us));
    }
    let deciding = Deciding::begin();
    let counted = deciding.is_some() && in_period(at_ns, period);
    if counted {
        STALLS[bucket].fetch_add(1, Relaxed);
        PERIOD_LONGEST_STALL_US.fetch_max(us, Relaxed);
    }
    let Ok(mut hangs) = HANGS.lock() else {
        return;
    };
    let slot = hangs.next;
    hangs.recent[slot] = Some(hang);
    hangs.next = (slot + 1) % MAX_HANGS;
    hangs.total += 1;
    let queued = counted && us >= HANG_EVENT_FLOOR_US && hangs.queued_ever < MAX_HANG_EVENTS;
    if queued {
        hangs.queued_ever += 1;
        hangs.queued.push(hang);
    }
    drop(hangs);
    drop(deciding);
    if queued {
        crate::wake_reporter();
    }
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn main_still_busy(since_ns: u64, now_ns: u64, captured: freeze::Captured) {
    let period = BUSY_PERIOD.load(Relaxed);
    let culprit = culprit_so_far();
    let input_wait_us = INPUT_WAIT_NS.load(Relaxed) / 1_000;
    std::sync::atomic::fence(Acquire);
    if BUSY_SINCE_NS.load(Relaxed) != since_ns {
        return;
    }
    let hang = Hang {
        at_ns: since_ns,
        us: now_ns.saturating_sub(since_ns) / 1_000,
        culprit,
        input_wait_us,
        action_in_flight: "none",
        app_active: captured.app_active,
        samples: captured.samples,
        stack: captured.stack,
        ongoing: true,
    };
    let Some(deciding) = Deciding::begin() else {
        return;
    };
    if !began_in_period(since_ns, period) {
        return;
    }
    let Ok(mut hangs) = HANGS.lock() else {
        return;
    };
    if hangs.still_busy_queued_ever >= MAX_STILL_BUSY_EVENTS {
        return;
    }
    hangs.still_busy_queued_ever += 1;
    hangs.queued.push(hang);
    drop(hangs);
    drop(deciding);
    crate::wake_reporter();
}

#[cfg(any(target_os = "macos", test))]
fn culprit_so_far() -> &'static str {
    Culprit::decode(CULPRIT.load(Relaxed))
        .map(Culprit::name)
        .or_else(|| current_span().map(Span::name))
        .unwrap_or("unattributed")
}

pub fn recent_hangs() -> Vec<Hang> {
    let Ok(hangs) = HANGS.lock() else {
        return Vec::new();
    };
    let mut list: Vec<Hang> = hangs.recent.iter().flatten().copied().collect();
    list.sort_by_key(|hang| std::cmp::Reverse(hang.at_ns));
    list
}

pub fn hang_total() -> u64 {
    HANGS.lock().map(|hangs| hangs.total).unwrap_or(0)
}

pub(crate) fn take_period_longest_stall() -> u64 {
    PERIOD_LONGEST_STALL_US.swap(0, Relaxed)
}

pub(crate) fn begin_period<T>(baseline: impl FnOnce() -> T) -> T {
    let _rotating = PERIOD_ROTATION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    PERIOD_WRITERS.fetch_or(PERIOD_CLOSED, SeqCst);
    while PERIOD_WRITERS.load(Acquire) & !PERIOD_CLOSED != 0 {
        std::thread::yield_now();
    }
    PERIOD_STARTED_NS.store(now_ns(), Relaxed);
    PERIOD.fetch_add(1, Release);
    if let Ok(mut hangs) = HANGS.lock() {
        hangs.queued.clear();
        hangs.queued_ever = 0;
        #[cfg(any(target_os = "macos", test))]
        {
            hangs.still_busy_queued_ever = 0;
        }
    }
    let baseline = baseline();
    PERIOD_WRITERS.fetch_and(!PERIOD_CLOSED, Release);
    baseline
}

pub(crate) fn take_queued_hangs() -> Vec<Hang> {
    HANGS
        .lock()
        .map(|mut hangs| std::mem::take(&mut hangs.queued))
        .unwrap_or_default()
}

pub fn main_busy_for() -> Option<Duration> {
    let since = BUSY_SINCE_NS.load(Relaxed);
    (since != 0).then(|| Duration::from_nanos(now_ns().saturating_sub(since)))
}

pub fn static_bytes() -> usize {
    std::mem::size_of_val(&SPANS)
        + std::mem::size_of_val(&FRAMES)
        + std::mem::size_of_val(&SLOTS)
        + std::mem::size_of_val(&INPUTS)
        + std::mem::size_of_val(&INPUT_STATS)
        + std::mem::size_of_val(&OPENS)
        + MAX_WINDOWS * std::mem::size_of::<WindowEntry>()
        + std::mem::size_of::<[ActionRow; MAX_ACTIONS]>()
        + std::mem::size_of::<[Option<Hang>; MAX_HANGS]>()
        + MAX_LABELS * std::mem::size_of::<&str>()
}

#[cfg(test)]
impl SpanGuard {
    pub(crate) fn began_ns(&self) -> u64 {
        self.start.map_or(0, ns_at)
    }
}

#[cfg(test)]
impl Opening {
    pub(crate) fn began_ns(&self) -> u64 {
        self.started_ns
    }
}

#[cfg(test)]
pub(crate) fn keystroke_began_ns() -> u64 {
    KEY_STARTED_NS.load(Relaxed)
}

#[cfg(test)]
pub(crate) fn pending_input_ns(window: u64) -> u64 {
    with_window(window, None, |entry| entry.input_ns).unwrap_or(0)
}

#[cfg(test)]
pub(crate) fn period_began_at(ns: u64) {
    PERIOD_STARTED_NS.store(ns, Relaxed);
    PERIOD.fetch_add(1, Release);
}

#[cfg(test)]
pub(crate) struct FrozenClock;

#[cfg(test)]
impl FrozenClock {
    pub(crate) fn now(&self) -> Instant {
        clock_now()
    }

    pub(crate) fn advance(&self, by: Duration) -> Instant {
        let delta = u64::try_from(by.as_nanos()).unwrap_or(u64::MAX);
        let _ = TEST_CLOCK_NS.try_update(Relaxed, Relaxed, |current| {
            Some(current.saturating_add(delta).max(1))
        });
        clock_now()
    }
}

#[cfg(test)]
impl Drop for FrozenClock {
    fn drop(&mut self) {
        TEST_CLOCK_NS.store(0, Relaxed);
    }
}

#[cfg(test)]
pub(crate) fn freeze_clock(at_ns: u64) -> FrozenClock {
    base();
    TEST_CLOCK_NS.store(at_ns.max(1), Relaxed);
    FrozenClock
}

#[cfg(test)]
pub(crate) fn has_culprit() -> bool {
    CULPRIT.load(Relaxed) != 0 || CULPRIT_US.load(Relaxed) != 0
}

#[cfg(test)]
pub(crate) fn reset_for_tests() {
    TEST_CLOCK_NS.store(0, Relaxed);
    for histogram in SPANS
        .iter()
        .chain(FRAMES.iter().flatten())
        .chain(INPUTS.iter().flatten())
    {
        histogram.reset();
    }
    for stats in &SLOTS {
        stats.frames.store(0, Relaxed);
        stats.late.store(0, Relaxed);
        stats.dropped.store(0, Relaxed);
    }
    if let Ok(mut windows) = WINDOWS.lock() {
        windows.clear();
    }
    for stats in INPUT_STATS.iter().flatten() {
        stats.late.store(0, Relaxed);
        for band in &stats.bands {
            band.store(0, Relaxed);
        }
    }
    for stall in &STALLS {
        stall.store(0, Relaxed);
    }
    LONGEST_STALL_US.store(0, Relaxed);
    PERIOD_LONGEST_STALL_US.store(0, Relaxed);
    PERIOD_STARTED_NS.store(0, Relaxed);
    PERIOD.store(0, Release);
    BUSY_SINCE_NS.store(0, Relaxed);
    BUSY_PERIOD.store(0, Relaxed);
    CURRENT_SPAN.store(NO_SPAN, Relaxed);
    take_culprit();
    KEY_STARTED_NS.store(0, Relaxed);
    KEY_PERIOD.store(0, Relaxed);
    LAST_ACTIVE_NS.store(0, Relaxed);
    REPORTED_UNTIL_NS.store(0, Relaxed);
    INPUT_WAIT_NS.store(0, Relaxed);
    ON_MAIN.with(|on| on.set(false));
    if let Ok(mut labels) = LABELS.lock() {
        labels.clear();
    }
    if let Ok(mut actions) = ACTIONS.lock() {
        *actions = [ActionRow::default(); MAX_ACTIONS];
    }
    for open in &OPENS {
        open.window.store(0, Relaxed);
        open.started_ns.store(0, Relaxed);
        open.period.store(0, Relaxed);
        open.slot.store(0, Relaxed);
    }
    OPENS_LIVE.store(0, Relaxed);
    if let Ok(mut slot) = ACTION_IN_FLIGHT.lock() {
        *slot = None;
    }
    if let Ok(mut hangs) = HANGS.lock() {
        hangs.recent = [None; MAX_HANGS];
        hangs.next = 0;
        hangs.total = 0;
        hangs.queued.clear();
        hangs.queued_ever = 0;
        hangs.still_busy_queued_ever = 0;
    }
    crate::freeze::reset_for_tests();
    crate::reset_telemetry_for_tests();
    #[cfg(debug_assertions)]
    crate::strict::reset_for_tests();
}

#[cfg(all(test, feature = "enabled"))]
mod tests {
    use super::*;
    use crate::hist::bucket_of;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    const EVEN_PERIOD_US: u64 = 1;
    const ODD_PERIOD_US: u64 = 1_000;

    fn stamp(period: u64) -> u64 {
        if period.is_multiple_of(2) {
            EVEN_PERIOD_US
        } else {
            ODD_PERIOD_US
        }
    }

    #[test]
    fn a_sample_counted_under_one_period_never_lands_in_another() {
        let _guard = crate::tests::GLOBALS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        reset_for_tests();
        let stop = Arc::new(AtomicBool::new(false));
        let writers: Vec<_> = (0..2)
            .map(|_| {
                let stop = stop.clone();
                std::thread::spawn(move || {
                    while !stop.load(Relaxed) {
                        let guard = span(Span::SessionSave);
                        let us = stamp(guard.period);
                        guard.end_after(Duration::from_micros(us));
                    }
                })
            })
            .collect();
        let histogram = &SPANS[Span::SessionSave as usize];
        let mut baseline = begin_period(|| histogram.snapshot());
        let mut mixed = 0;
        let mut switches = 0;
        while switches < 2_000 || histogram.count() < 100_000 {
            let period = current_period();
            let next = begin_period(|| histogram.snapshot());
            let other_period = bucket_of(stamp(period + 1));
            mixed += next.since(&baseline).buckets[other_period];
            baseline = next;
            switches += 1;
        }
        stop.store(true, Relaxed);
        for writer in writers {
            writer.join().unwrap();
        }
        assert_eq!(
            mixed, 0,
            "samples counted under one period landed in another"
        );
    }
}
