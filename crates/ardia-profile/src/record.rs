pub use cadence::*;
pub use frames::*;
pub use hangs::*;
#[cfg(test)]
pub(crate) use test_support::*;

use std::cell::Cell;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{
    AtomicU8, AtomicU32, AtomicU64,
    Ordering::{Acquire, Relaxed, Release, SeqCst},
};
use std::time::{Duration, Instant};

use crate::hist::Histogram;
use crate::names::{FrameSlot, Span};
use crate::trace;

pub const ENABLED: bool = cfg!(feature = "enabled");
pub const CULPRIT_FLOOR_US: u64 = 8_000;
const OPEN_EXPIRY_NS: u64 = 60_000_000_000;
const NO_SPAN: u8 = u8::MAX;
const OFF_MAIN: u8 = u8::MAX - 1;
const MAX_LABELS: usize = 512;
const MAX_ACTIONS: usize = 32;

pub(crate) static SPANS: [Histogram; Span::COUNT] = [const { Histogram::new() }; Span::COUNT];
static PERIOD_LONGEST_STALL_US: AtomicU64 = AtomicU64::new(0);
static PERIOD_STARTED_NS: AtomicU64 = AtomicU64::new(0);
static PERIOD: AtomicU64 = AtomicU64::new(0);
const PERIOD_CLOSED: u32 = 1 << 31;
static PERIOD_WRITERS: AtomicU32 = AtomicU32::new(0);
static PERIOD_ROTATION: Mutex<()> = Mutex::new(());
static CURRENT_SPAN: AtomicU8 = AtomicU8::new(NO_SPAN);
static CULPRIT: AtomicU32 = AtomicU32::new(0);
static CULPRIT_US: AtomicU64 = AtomicU64::new(0);
static KEY_STARTED_NS: AtomicU64 = AtomicU64::new(0);
static KEY_PERIOD: AtomicU64 = AtomicU64::new(0);
pub(crate) static LAST_ACTIVE_NS: AtomicU64 = AtomicU64::new(0);
static LAST_DONE: AtomicU64 = AtomicU64::new(0);
static LAST_ACTION: AtomicU64 = AtomicU64::new(0);
static LAST_INPUT_NS: AtomicU64 = AtomicU64::new(0);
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
}

#[inline]
fn stamped(culprit: Culprit, at_ns: u64) -> u64 {
    let ms = u32::try_from(at_ns / 1_000_000).unwrap_or(u32::MAX);
    (u64::from(culprit.encode()) << 32) | u64::from(ms)
}

#[inline]
fn within_this_period(start_ns: u64, store: impl FnOnce()) {
    if let Some(_deciding) = Deciding::begin()
        && began_this_period(start_ns)
    {
        store();
    }
}

#[inline]
fn note_done(culprit: Culprit, start_ns: u64, end_ns: u64) {
    if on_main() {
        within_this_period(start_ns, || {
            LAST_DONE.store(stamped(culprit, end_ns), Relaxed);
        });
    }
}

#[inline]
fn note_last_action(culprit: Culprit, start_ns: u64, end_ns: u64) {
    within_this_period(start_ns, || {
        LAST_ACTION.store(stamped(culprit, end_ns), Relaxed);
    });
}

#[inline]
fn note_last_input(at_ns: u64) {
    within_this_period(at_ns, || LAST_INPUT_NS.store(at_ns, Relaxed));
}

fn forget_attribution() {
    LAST_DONE.store(0, Relaxed);
    LAST_ACTION.store(0, Relaxed);
    LAST_INPUT_NS.store(0, Relaxed);
}

#[inline]
fn offer_culprit(culprit: Culprit, us: u64) {
    if us >= CULPRIT_FLOOR_US && on_main() && us > CULPRIT_US.load(Relaxed) {
        CULPRIT_US.store(us, Relaxed);
        CULPRIT.store(culprit.encode(), Relaxed);
    }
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
                if self.span.is_main_work() {
                    note_done(Culprit::Span(self.span), ns_at(start), ns_at(end));
                }
                hangs::blocked_main(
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
        note_done(Culprit::Span(span), ns_at(start), ns_at(end));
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
        let end = clock_now();
        let us = end.saturating_duration_since(start).as_micros() as u64;
        let index = intern(self.name);
        if let Some(index) = index {
            note_last_action(Culprit::Label(index), ns_at(start), ns_at(end));
        }
        if us >= CULPRIT_FLOOR_US {
            if let Some(index) = index {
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
        note_last_input(now);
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
    let end_ns = now_ns();
    let us = end_ns.saturating_sub(started) / 1_000;
    if let Some(_deciding) = Deciding::begin()
        && began_in_period(started, KEY_PERIOD.load(Relaxed))
    {
        SPANS[Span::KeyAction as usize].record_us(us);
    }
    note_action(name, us);
    let Some(index) = intern(name) else {
        return;
    };
    note_last_action(Culprit::Label(index), started, end_ns);
    note_done(Culprit::Label(index), started, end_ns);
    if us >= CULPRIT_FLOOR_US {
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

pub fn static_bytes() -> usize {
    std::mem::size_of_val(&SPANS)
        + std::mem::size_of_val(&FRAMES)
        + std::mem::size_of_val(&SLOTS)
        + std::mem::size_of_val(&INPUTS)
        + std::mem::size_of_val(&INPUT_STATS)
        + std::mem::size_of_val(&OPENS)
        + frames::window_bytes()
        + cadence::cadence_bytes()
        + std::mem::size_of::<[ActionRow; MAX_ACTIONS]>()
        + hangs::recent_bytes()
        + MAX_LABELS * std::mem::size_of::<&str>()
}

#[cfg(all(test, feature = "enabled"))]
mod tests {
    use super::*;
    use crate::hist::bucket_of;
    use crate::report::{FPS_EVENT, SLOW_FRAME_EVENT};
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

    const SIX: usize = 6;

    fn assert_at_most_six_in_any_minute(times: &[Duration]) {
        assert!(!times.is_empty());
        for window in times.windows(SIX + 1) {
            assert!(
                window[SIX] - window[0] >= Duration::from_secs(60),
                "{window:?}"
            );
        }
    }

    #[test]
    fn a_120_hz_animation_that_stutters_in_every_burst_reports_at_most_six_a_minute() {
        let _guard = crate::tests::GLOBALS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        reset_for_tests();
        let clock = freeze_clock(1_000_000);
        report_fps(true);
        let cadence = FrameCadence::new(FrameSlot::Main);
        let budget = Duration::from_nanos(8_333_333);
        let animate = |ticks: u32| {
            clock.advance(budget * ticks);
            cadence.submit(
                Some(budget),
                Some(FrameActivity::Animation),
                Duration::ZERO,
                None,
            );
        };
        animate(1);
        let started = clock.now();
        let (mut bursts, mut times) = (0, Vec::new());
        while clock.now() - started < Duration::from_secs(180) {
            animate(5);
            bursts += 1;
            for _ in 0..3 {
                animate(1);
            }
            for (name, _) in take_fps_events(0) {
                assert_eq!(name, FPS_EVENT);
                times.push(clock.now() - started);
            }
        }
        assert!(bursts > 2_000, "{bursts}");
        assert!((12..=18).contains(&times.len()), "{}", times.len());
        assert_at_most_six_in_any_minute(&times);
    }

    #[test]
    fn a_stream_of_over_budget_redraws_reports_at_most_six_slow_frames_a_minute() {
        let _guard = crate::tests::GLOBALS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        reset_for_tests();
        let clock = freeze_clock(1_000_000);
        report_fps(true);
        let cadence = FrameCadence::new(FrameSlot::Main);
        let budget = Duration::from_nanos(8_333_333);
        let started = clock.now();
        let (mut redraws, mut times) = (0, Vec::new());
        while clock.now() - started < Duration::from_secs(180) {
            let work = Duration::from_millis(40);
            cadence.submit_frame(
                Some(budget),
                FrameActivity::Click,
                false,
                None,
                (clock.now()..clock.advance(work), work),
                None,
            );
            redraws += 1;
            clock.advance(Duration::from_millis(110));
            for (name, _) in take_fps_events(0) {
                assert_eq!(name, SLOW_FRAME_EVENT);
                times.push(clock.now() - started);
            }
        }
        assert!(redraws > 1_000, "{redraws}");
        assert!((12..=18).contains(&times.len()), "{}", times.len());
        assert_at_most_six_in_any_minute(&times);
    }

    #[test]
    fn the_next_report_after_a_capped_stretch_says_how_many_incidents_it_left_out() {
        let _guard = crate::tests::GLOBALS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        reset_for_tests();
        let clock = freeze_clock(1_000_000);
        report_fps(true);
        let cadence = FrameCadence::new(FrameSlot::Main);
        let budget = Duration::from_nanos(8_333_333);
        let animate = |ticks: u32| {
            clock.advance(budget * ticks);
            cadence.submit(
                Some(budget),
                Some(FrameActivity::Animation),
                Duration::ZERO,
                None,
            );
        };
        let burst = || {
            animate(5);
            for _ in 0..3 {
                animate(1);
            }
            clock.advance(Duration::from_secs(3));
            animate(1);
            take_fps_events(0)
        };
        animate(1);
        let drops = (0..10).flat_map(|_| burst()).collect::<Vec<_>>();
        assert_eq!(drops.len(), SIX);
        assert!(
            drops
                .iter()
                .all(|(_, fields)| !fields.contains_key("skipped_reports"))
        );
        clock.advance(Duration::from_secs(60));
        animate(1);
        let after = burst();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].1["skipped_reports"], 4);
        let next = burst();
        assert_eq!(next.len(), 1);
        assert!(!next[0].1.contains_key("skipped_reports"));
        cadence.end_demand();
        let work = Duration::from_millis(40);
        cadence.submit_frame(
            Some(budget),
            FrameActivity::Click,
            false,
            None,
            (clock.now()..clock.advance(work), work),
            None,
        );
        let slow = take_fps_events(0);
        assert_eq!(slow.len(), 1);
        assert_eq!(slow[0].0, SLOW_FRAME_EVENT);
        assert!(!slow[0].1.contains_key("skipped_reports"));
    }
}
