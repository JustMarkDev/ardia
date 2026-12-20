use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use crate::hist::Histogram;
use crate::names::{FrameMetric, FrameSlot, InputKind};
use crate::trace;

use super::{
    Culprit, Deciding, ENABLED, LAST_ACTIVE_NS, began_in_period, began_this_period, current_period,
    note_done, note_last_input, now_ns, ns_at, offer_culprit, settle_opens,
};

pub const FRAME_BUDGET_US: u64 = 16_667;
const INPUT_LATENCY_CAP_NS: u64 = 250_000_000;
const PACE_WINDOW: usize = 8;
const MIN_REFRESH_US: u64 = 2_000;
const MAX_REFRESH_US: u64 = 50_000;
pub const LATENCY_BANDS_US: [u64; 4] = [16_667, 33_334, 50_000, 100_000];
pub const LATENCY_BAND_NAMES: [&str; 5] =
    ["under_17ms", "17_33ms", "33_50ms", "50_100ms", "over_100ms"];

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
    note_last_input(now);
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
    note_done(Culprit::Frame(slot), ns_at(frame.draw_start), end_ns);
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

pub(super) fn window_bytes() -> usize {
    MAX_WINDOWS * std::mem::size_of::<WindowEntry>()
}

#[cfg(test)]
pub(crate) fn pending_input_ns(window: u64) -> u64 {
    with_window(window, None, |entry| entry.input_ns).unwrap_or(0)
}

#[cfg(test)]
pub(super) fn clear_windows() {
    if let Ok(mut windows) = WINDOWS.lock() {
        windows.clear();
    }
}
